use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doxland_intel::{self as engine, Block, Document, Request, Summary, View, limits};
use doxland_store::{
    BacklogCursor, BlobHash, Degraded, Dir, IntelApply, IntelObservations, IntelRow, IntelStats,
    Kind, Lang, LineEndings, PasteId, Script, SearchConfig, StoreError,
};
use serde_json::value::RawValue;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::keys;
use crate::scope;
use crate::service::{changed, traced};
use crate::state::AppState;

pub const SYNC_BYTES: usize = 262_144;
pub const ANALYSIS_BUDGET: Duration = Duration::from_millis(50);
pub const PERMIT_WAIT: Duration = Duration::from_secs(1);
pub const HIGHLIGHT_BUDGET: Duration = Duration::from_millis(1500);
pub const BUDGET_RESERVE: Duration = Duration::from_millis(100);
pub const PAGE: Bounds = Bounds {
    lines: 10_000,
    bytes: 1_048_576,
};
pub const EMBED: Bounds = Bounds {
    lines: 1_000,
    bytes: 262_144,
};
pub const BACKFILL_PASTES: usize = 200;
pub const BACKFILL_PAGE: u32 = 50;
pub const BACKFILL_BUDGET: Duration = Duration::from_secs(8);
pub const SKIPS_REMEMBERED: usize = 1_000;
const SEARCH_PREFIX_CHARS: usize = 65_536;
const CACHE_MAX_BYTES: usize = 1024 * 1024;
const CACHE_TTL_SECS: u64 = 3600;
const CACHE_DECOMPRESS_CAP: usize = 8 * 1024 * 1024;
const CACHE_LEVEL: i32 = 3;
const TEXT: &str = "text";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub lines: u32,
    pub bytes: u32,
}

impl Bounds {
    fn holds(self, content: &str) -> bool {
        let lines =
            content.bytes().filter(|b| *b == b'\n').count() + usize::from(!content.ends_with('\n'));
        content.len() <= usize::try_from(self.bytes).unwrap_or(usize::MAX)
            && lines <= usize::try_from(self.lines).unwrap_or(usize::MAX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Create,
    Edit,
    View,
    Embed,
    Backfill,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Create => "create",
            Source::Edit => "edit",
            Source::View => "view",
            Source::Embed => "embed",
            Source::Backfill => "backfill",
        }
    }
}

#[derive(Debug)]
pub struct Slots {
    analysis: Arc<Semaphore>,
    highlight: Arc<Semaphore>,
    backfill: Arc<Semaphore>,
    skipped: Mutex<HashSet<PasteId>>,
}

impl Default for Slots {
    fn default() -> Slots {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Slots::new((cores / 2).max(2), (cores / 2).clamp(1, 4))
    }
}

impl Slots {
    pub fn new(analysis: usize, highlight: usize) -> Slots {
        Slots {
            analysis: Arc::new(Semaphore::new(analysis)),
            highlight: Arc::new(Semaphore::new(highlight)),
            backfill: Arc::new(Semaphore::new(1)),
            skipped: Mutex::new(HashSet::new()),
        }
    }

    fn first_skip(&self, id: &PasteId) -> bool {
        let Ok(mut skipped) = self.skipped.lock() else {
            return true;
        };
        if skipped.contains(id) {
            return false;
        }
        if skipped.len() >= SKIPS_REMEMBERED {
            skipped.clear();
        }
        skipped.insert(id.clone());
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub row: IntelRow,
    pub search_config: SearchConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Summarized {
    Ready(Analysis),
    Deferred,
}

fn record(source: Source, result: &'static str) {
    metrics::counter!("doxland_core_intel_total", "source" => source.as_str(), "result" => result)
        .increment(1);
}

fn degraded(reason: &'static str) {
    metrics::counter!("doxland_core_intel_degraded_total", "reason" => reason).increment(1);
    tracing::info!(kind = "intel_degraded", reason, "content engine degraded");
}

fn seconds(phase: &'static str, started: Instant) {
    metrics::histogram!("doxland_core_intel_seconds", "phase" => phase)
        .record(started.elapsed().as_secs_f64());
}

pub fn assigned(kind: Kind) {
    metrics::counter!("doxland_core_intel_kinds_total", "kind" => kind.as_str()).increment(1);
}

fn budget_cancel(budget: Duration) -> impl FnMut() -> bool + Send + 'static {
    let deadline = Instant::now() + budget;
    move || Instant::now() >= deadline
}

pub fn search_config(lang: Lang) -> SearchConfig {
    engine::Lang::parse(lang.as_str())
        .and_then(|lang| SearchConfig::parse(engine::search_config(lang)).ok())
        .unwrap_or(SearchConfig::Simple)
}

pub fn row_of(summary: &Summary) -> Option<IntelRow> {
    let stats = summary.stats;
    let seen = summary.observations;
    Some(IntelRow {
        engine: engine::ENGINE,
        kind: Kind::parse(summary.kind.as_str()).ok()?,
        confidence: summary.confidence,
        lang: Lang::parse(summary.lang.as_str()).ok()?,
        lang_confidence: summary.lang_confidence,
        script: Script::parse(summary.script.as_str()).ok()?,
        dir: Dir::parse(summary.dir.as_str()).ok()?,
        code_lang: summary.code_lang.to_owned(),
        stats: IntelStats {
            bytes: stats.bytes,
            chars: stats.chars,
            words: stats.words,
            lines: stats.lines,
            cjk_chars: stats.cjk_chars,
            reading_seconds: stats.reading_seconds,
        },
        observations: IntelObservations {
            bom: seen.bom,
            line_endings: LineEndings::parse(seen.line_endings.as_str()).ok()?,
            final_newline: seen.final_newline,
            tabs: seen.tabs,
            trailing_spaces: seen.trailing_spaces,
            invisible: seen.invisible,
            invisible_line: seen.invisible_line,
            bidi: seen.bidi,
            bidi_line: seen.bidi_line,
            controls: seen.controls,
            controls_line: seen.controls_line,
        },
        degraded: summary
            .degraded
            .map(|reason| Degraded::parse(reason.as_str()))
            .transpose()
            .ok()?,
    })
}

fn analysis_of(row: IntelRow) -> Analysis {
    Analysis {
        search_config: search_config(row.lang),
        row,
    }
}

pub fn syntax_of(row: Option<&IntelRow>) -> (String, bool) {
    match row {
        Some(row) => (row.code_lang.clone(), row.code_lang != TEXT),
        None => (TEXT.to_owned(), false),
    }
}

async fn permit(slots: &Arc<Semaphore>, wait: Duration) -> Option<OwnedSemaphorePermit> {
    if wait.is_zero() {
        return Arc::clone(slots).try_acquire_owned().ok();
    }
    tokio::time::timeout(wait, Arc::clone(slots).acquire_owned())
        .await
        .ok()?
        .ok()
}

async fn run_summary(
    permit: OwnedSemaphorePermit,
    title: &str,
    content: Arc<str>,
) -> Option<Summary> {
    let title = title.to_owned();
    tokio::task::spawn_blocking(move || {
        let summary = engine::summarize(&content, &title, &mut budget_cancel(ANALYSIS_BUDGET));
        drop(permit);
        summary
    })
    .await
    .ok()
}

pub fn lookup_hash(content: &str) -> Option<BlobHash> {
    (content.len() <= SYNC_BYTES).then(|| BlobHash::of(content.as_bytes()))
}

pub async fn cached_row(st: &AppState, content: &str) -> Option<IntelRow> {
    let hash = lookup_hash(content)?;
    traced(st)
        .blob_intel(&hash, engine::ENGINE)
        .await
        .ok()
        .flatten()
}

pub async fn summarize(
    st: &AppState,
    source: Source,
    title: &str,
    content: &str,
    cached: Option<IntelRow>,
) -> Summarized {
    if content.len() > SYNC_BYTES {
        record(source, "deferred");
        return Summarized::Deferred;
    }
    if let Some(row) = cached {
        record(source, "cached");
        return Summarized::Ready(analysis_of(row));
    }
    let Some(permit) = permit(&st.intel.analysis, scope::bounded(PERMIT_WAIT)).await else {
        tracing::info!(
            kind = "intel_no_slot",
            source = source.as_str(),
            "no analysis slot, analysis deferred"
        );
        degraded("slots");
        record(source, "deferred");
        return Summarized::Deferred;
    };
    let started = Instant::now();
    let summary = run_summary(permit, title, Arc::from(content)).await;
    seconds("summarize", started);
    if summary
        .as_ref()
        .is_some_and(|summary| summary.degraded == Some(engine::Degraded::Time))
    {
        degraded("time");
    }
    let Some(row) = summary
        .as_ref()
        .filter(|summary| summary.degraded != Some(engine::Degraded::Time))
        .and_then(row_of)
    else {
        record(source, "deferred");
        return Summarized::Deferred;
    };
    if let Some(reason) = row.degraded {
        degraded(reason.as_str());
        record(source, "degraded");
    } else {
        record(source, "ok");
    }
    Summarized::Ready(analysis_of(row))
}

#[derive(Debug, Clone, Copy)]
pub struct Shown<'a> {
    pub source: Source,
    pub blob: Option<BlobHash>,
    pub content: &'a Arc<str>,
    pub title: &'a str,
    pub view: View,
    pub syntax: Option<&'a str>,
    pub bounds: Bounds,
    pub cacheable: bool,
}

impl Shown<'_> {
    fn code_syntax(&self) -> Option<&str> {
        self.syntax
            .filter(|_| self.view == View::Code)
            .and_then(|id| engine::language(id).map(|language| language.id))
    }

    fn cache_key(&self) -> Option<String> {
        let blob = self.blob.filter(|_| self.cacheable)?;
        if self.bounds != PAGE && !self.bounds.holds(self.content) {
            return None;
        }
        Some(document_key(
            &blob,
            self.view,
            self.code_syntax(),
            engine::title_hint(self.title),
        ))
    }
}

pub fn document_key(
    blob: &BlobHash,
    view: View,
    syntax: Option<&str>,
    hint: Option<&str>,
) -> String {
    format!(
        "doc:{}:{}:{}:{}:{}",
        blob.to_hex(),
        view.as_str(),
        syntax.unwrap_or("-"),
        hint.unwrap_or("-"),
        engine::ENGINE
    )
}

#[derive(Debug)]
pub struct Rendered {
    pub view: View,
    pub json: Box<RawValue>,
    pub truncated: bool,
    pub degraded: Option<engine::Degraded>,
}

fn cache_result(result: &'static str) {
    metrics::counter!("doxland_core_intel_cache_total", "result" => result).increment(1);
}

enum Cached {
    Hit(Document, String),
    Miss,
    Corrupt,
    Unavailable,
}

fn unpack(bytes: &[u8]) -> Cached {
    let Ok(json) = zstd::bulk::decompress(bytes, CACHE_DECOMPRESS_CAP) else {
        return Cached::Corrupt;
    };
    let Ok(json) = String::from_utf8(json) else {
        return Cached::Corrupt;
    };
    match Document::from_json(&json) {
        Ok(document) => Cached::Hit(document, json),
        Err(_) => Cached::Corrupt,
    }
}

async fn cached_document(st: &AppState, key: &str) -> Cached {
    let bytes = match st.valkey.get_bytes("doc_get", key).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Cached::Miss,
        Err(_) => return Cached::Unavailable,
    };
    let Some(packed) = keys::open_cached(
        st.store.keys(),
        keys::DOC_FAMILY,
        key,
        &bytes,
        CACHE_MAX_BYTES,
    )
    .await
    else {
        return Cached::Corrupt;
    };
    tokio::task::spawn_blocking(move || unpack(&packed))
        .await
        .unwrap_or(Cached::Corrupt)
}

async fn store_cached(st: &AppState, key: &str, json: &str) {
    let packed = zstd::bulk::compress(json.as_bytes(), CACHE_LEVEL)
        .ok()
        .filter(|packed| packed.len() <= CACHE_MAX_BYTES);
    let sealed = match packed {
        Some(packed) => keys::seal_cached(st.store.keys(), keys::DOC_FAMILY, key, &packed).await,
        None => None,
    };
    if let Some(packed) = sealed
        && st
            .valkey
            .set_bytes_ex("doc_set", key, &packed, CACHE_TTL_SECS)
            .await
            .is_err()
    {
        tracing::warn!(kind = "intel_cache_write", "document cache unavailable");
    }
}

fn highlightable(document: &Document) -> bool {
    document.blocks.iter().any(|block| match block {
        Block::Code(code) => code.lang != TEXT,
        Block::Data(data) => !data.format.tabular(),
        _ => false,
    })
}

pub fn highlight_budget() -> Duration {
    scope::remaining().map_or(HIGHLIGHT_BUDGET, |left| {
        left.saturating_sub(BUDGET_RESERVE).min(HIGHLIGHT_BUDGET)
    })
}

#[derive(Clone)]
struct Owned {
    content: Arc<str>,
    title: String,
    syntax: Option<String>,
    view: View,
    bounds: Bounds,
}

impl Owned {
    fn request(&self) -> Request<'_> {
        Request {
            content: &self.content,
            title: &self.title,
            view: self.view,
            syntax: self.syntax.as_deref(),
            max_lines: self.bounds.lines,
            max_bytes: self.bounds.bytes,
        }
    }
}

async fn plain_document(owned: Owned) -> Document {
    tokio::task::spawn_blocking(move || engine::plain(&owned.request()))
        .await
        .unwrap_or_else(|_| empty_plain())
}

fn empty_plain() -> Document {
    engine::plain(&Request {
        content: "",
        title: "",
        view: View::Text,
        syntax: None,
        max_lines: 1,
        max_bytes: 1,
    })
}

async fn analysed(st: &AppState, owned: Owned) -> Document {
    let Some(permit) = permit(&st.intel.analysis, scope::bounded(PERMIT_WAIT)).await else {
        tracing::info!(
            kind = "intel_no_slot",
            "no analysis slot, document served plain"
        );
        return plain_document(owned).await;
    };
    let started = Instant::now();
    let spare = owned.clone();
    let document = tokio::task::spawn_blocking(move || {
        let document = engine::analyze(&owned.request(), &mut budget_cancel(ANALYSIS_BUDGET));
        drop(permit);
        document
    })
    .await;
    seconds("analyze", started);
    match document {
        Ok(document) => document,
        Err(_) => plain_document(spare).await,
    }
}

async fn highlighted(st: &AppState, document: Document) -> Option<(Document, bool)> {
    if !highlightable(&document) {
        return Some((document, true));
    }
    let budget = highlight_budget();
    let started = Instant::now();
    let Some(permit) = permit(&st.intel.highlight, budget).await else {
        metrics::counter!("doxland_core_highlight_fallbacks_total", "reason" => "busy")
            .increment(1);
        return Some((document, false));
    };
    let left = budget.saturating_sub(started.elapsed());
    let job = tokio::task::spawn_blocking(move || {
        let mut document = document;
        let outcome = engine::highlight(&mut document, &mut budget_cancel(left));
        drop(permit);
        (document, outcome)
    })
    .await;
    let elapsed = started.elapsed().as_secs_f64();
    metrics::histogram!("doxland_core_highlight_seconds").record(elapsed);
    metrics::histogram!("doxland_core_intel_seconds", "phase" => "highlight").record(elapsed);
    let (document, outcome) = job.ok()?;
    let complete = match outcome.fallback {
        Some(reason) => {
            metrics::counter!(
                "doxland_core_highlight_fallbacks_total",
                "reason" => reason.as_str()
            )
            .increment(1);
            reason != engine::HighlightFallback::Budget
        }
        None => true,
    };
    Some((document, complete))
}

fn degraded_label(reason: engine::Degraded) -> &'static str {
    match reason {
        engine::Degraded::Plain => "slots",
        other => other.as_str(),
    }
}

fn raw(json: String) -> Option<Box<RawValue>> {
    (json.len() <= limits::DOCUMENT_JSON_MAX)
        .then(|| RawValue::from_string(json).ok())
        .flatten()
}

pub async fn document(st: &AppState, shown: Shown<'_>) -> Rendered {
    let key = shown.cache_key().map(|key| st.valkey.key(&key));
    let usable = key.is_some() && st.valkey.is_up();
    if let Some(key) = key.as_deref().filter(|_| usable) {
        match cached_document(st, key).await {
            Cached::Hit(document, json) => {
                if let Some(json) = raw(json) {
                    cache_result("hit");
                    record(shown.source, "cached");
                    return Rendered {
                        view: shown.view,
                        json,
                        truncated: document.truncated,
                        degraded: document.degraded,
                    };
                }
                cache_result("corrupt");
            }
            Cached::Miss => cache_result("miss"),
            Cached::Unavailable => cache_result("unavailable"),
            Cached::Corrupt => {
                cache_result("corrupt");
                tracing::warn!(
                    kind = "intel_cache_corrupt",
                    "corrupt document cache entry dropped"
                );
                if st.valkey.delete("doc_del", key).await.is_err() {
                    tracing::warn!(kind = "intel_cache_write", "document cache unavailable");
                }
            }
        }
    } else {
        cache_result("bypass");
    }
    let inputs = Owned {
        content: Arc::clone(shown.content),
        title: shown.title.to_owned(),
        syntax: shown.code_syntax().map(str::to_owned),
        view: shown.view,
        bounds: shown.bounds,
    };
    let analysed = analysed(st, inputs.clone()).await;
    let (document, complete) = match highlighted(st, analysed).await {
        Some(done) => done,
        None => (plain_document(inputs.clone()).await, false),
    };
    match document.degraded {
        Some(reason) => {
            degraded(degraded_label(reason));
            record(shown.source, "degraded");
        }
        None => record(shown.source, "ok"),
    }
    let keep = complete
        && !matches!(
            document.degraded,
            Some(engine::Degraded::Time | engine::Degraded::Plain)
        );
    let json = document.to_json();
    if let (true, true, Some(key)) = (keep, usable, key.as_deref()) {
        store_cached(st, key, &json).await;
    }
    if let Some(json) = raw(json) {
        return Rendered {
            view: shown.view,
            json,
            truncated: document.truncated,
            degraded: document.degraded,
        };
    }
    let fallback = plain_document(inputs).await;
    Rendered {
        view: shown.view,
        json: raw(fallback.to_json()).unwrap_or_default(),
        truncated: fallback.truncated,
        degraded: fallback.degraded,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackfillReport {
    pub handled: u32,
    pub applied: u32,
    pub stale: u32,
    pub corrupt: u32,
    pub cached: u32,
    pub backlog: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackfillFailed;

fn backfilled(result: &'static str) {
    metrics::counter!("doxland_core_intel_backfill_total", "result" => result).increment(1);
}

fn search_prefix(content: &str) -> &str {
    match content.char_indices().nth(SEARCH_PREFIX_CHARS) {
        Some((at, _)) => &content[..at],
        None => content,
    }
}

async fn backfill_row(
    st: &AppState,
    title: &str,
    content: &Arc<str>,
) -> Result<Option<IntelRow>, BackfillFailed> {
    let permit = permit(&st.intel.backfill, BACKFILL_BUDGET)
        .await
        .ok_or(BackfillFailed)?;
    let started = Instant::now();
    let summary = run_summary(permit, title, Arc::clone(content)).await;
    seconds("summarize", started);
    let Some(row) = summary.as_ref().and_then(row_of) else {
        return Ok(None);
    };
    match row.degraded {
        Some(reason) => {
            degraded(reason.as_str());
            record(Source::Backfill, "degraded");
        }
        None => record(Source::Backfill, "ok"),
    }
    Ok(Some(row))
}

fn skip(st: &AppState, id: &PasteId, report: &mut BackfillReport) {
    report.corrupt += 1;
    backfilled("corrupt");
    if st.intel.first_skip(id) {
        tracing::warn!(
            kind = "intel_backfill_skip",
            "paste skipped by the intel backfill, it cannot be read or analysed"
        );
    }
}

async fn backfill_one(
    st: &AppState,
    item: &doxland_store::BacklogItem,
    report: &mut BackfillReport,
) -> Result<(), BackfillFailed> {
    let store = traced(st);
    let content: Arc<str> = match store.read_blob(&item.paste_id, &item.blob_hash).await {
        Ok(blob) => Arc::from(blob.content),
        Err(StoreError::CorruptBlob | StoreError::NotFound | StoreError::Blob(_)) => {
            skip(st, &item.paste_id, report);
            return Ok(());
        }
        Err(_) => return Err(BackfillFailed),
    };
    let cached = store
        .blob_intel(&item.blob_hash, engine::ENGINE)
        .await
        .map_err(|_| BackfillFailed)?;
    let from_cache = cached.is_some();
    let row = if let Some(row) = cached {
        record(Source::Backfill, "cached");
        row
    } else {
        let Some(row) = backfill_row(st, &item.title, &content).await? else {
            skip(st, &item.paste_id, report);
            return Ok(());
        };
        row
    };
    let applied = store
        .apply_intel(
            &item.paste_id,
            &item.blob_hash,
            &row,
            search_config(row.lang),
            search_prefix(&content),
        )
        .await
        .map_err(|_| BackfillFailed)?;
    match applied {
        IntelApply::Applied => {
            changed(st, &item.paste_id).await;
            assigned(row.kind);
            if from_cache {
                report.cached += 1;
                backfilled("cached");
            } else {
                report.applied += 1;
                backfilled("applied");
            }
        }
        IntelApply::Stale => {
            report.stale += 1;
            backfilled("stale");
        }
    }
    Ok(())
}

impl BackfillReport {
    fn analysed(&self) -> usize {
        usize::try_from(self.handled - self.corrupt).unwrap_or(usize::MAX)
    }
}

pub async fn backfill(st: &AppState) -> Result<BackfillReport, BackfillFailed> {
    let started = Instant::now();
    let mut report = BackfillReport::default();
    let mut after: Option<BacklogCursor> = None;
    let open = |report: &BackfillReport| {
        report.analysed() < BACKFILL_PASTES && started.elapsed() < BACKFILL_BUDGET
    };
    'pages: while open(&report) {
        let page = traced(st)
            .intel_backlog(engine::ENGINE, after.as_ref(), BACKFILL_PAGE)
            .await
            .map_err(|_| BackfillFailed)?;
        if page.is_empty() {
            break;
        }
        for item in &page {
            if !open(&report) {
                break 'pages;
            }
            report.handled += 1;
            after = Some(item.cursor());
            backfill_one(st, item, &mut report).await?;
        }
    }
    report.backlog = traced(st)
        .intel_backlog_count(engine::ENGINE)
        .await
        .map_err(|_| BackfillFailed)?;
    metrics::gauge!("doxland_core_intel_backlog")
        .set(u32::try_from(report.backlog).map_or(f64::MAX, f64::from));
    if !open(&report) && report.backlog > 0 {
        crate::jobs::again(st, crate::jobs::Kind::IntelBackfill).await;
    }
    if report.handled > 0 {
        tracing::info!(
            kind = "intel_backfill",
            handled = report.handled,
            applied = report.applied,
            stale = report.stale,
            corrupt = report.corrupt,
            cached = report.cached,
            backlog = report.backlog,
            "intel backfill run"
        );
    }
    Ok(report)
}

pub async fn warm() {
    let warmed = tokio::task::spawn_blocking(|| {
        let mut document = engine::analyze(
            &Request {
                content: "fn main() {}\n",
                title: "warm.rs",
                view: View::Code,
                syntax: Some("rust"),
                max_lines: 1,
                max_bytes: 64,
            },
            &mut || false,
        );
        engine::highlight(&mut document, &mut || false).blocks
    })
    .await;
    if warmed.is_err() {
        tracing::warn!(kind = "intel_warm", "content engine warm-up failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_value_maps_onto_the_store_lists() {
        for lang in [
            "ar", "bn", "cs", "de", "en", "es", "fa", "fil", "fr", "hi", "id", "it", "ja", "ko",
            "ms", "nl", "pl", "pt-BR", "ro", "ru", "sw", "th", "tr", "uk", "ur", "vi", "zh-CN",
            "und",
        ] {
            let stored = Lang::parse(lang).unwrap();
            let theirs = engine::Lang::parse(lang).unwrap();
            assert_eq!(
                search_config(stored).as_str(),
                engine::search_config(theirs),
                "{lang}"
            );
        }
        for kind in Kind::ALL {
            assert_eq!(
                engine::Kind::parse(kind.as_str()).map(engine::Kind::as_str),
                Some(kind.as_str())
            );
        }
        for script in Script::ALL {
            assert!(engine::Script::parse(script.as_str()).is_some(), "{script}");
        }
        for dir in Dir::ALL {
            assert!(engine::Dir::parse(dir.as_str()).is_some());
        }
        for reason in Degraded::ALL {
            assert!(engine::Degraded::parse(reason.as_str()).is_some());
        }
        for endings in LineEndings::ALL {
            assert!(engine::LineEndings::parse(endings.as_str()).is_some());
        }
        assert_eq!(search_config(Lang::En), SearchConfig::English);
        assert_eq!(search_config(Lang::Ja), SearchConfig::Simple);
        assert_eq!(search_config(Lang::Und), SearchConfig::Simple);
    }

    #[test]
    fn summaries_convert_into_valid_rows() {
        let summary = engine::summarize(
            "the importer stops at row two\n\ndef load(path):\n    return open(path)\n",
            "notes",
            &mut || false,
        );
        let row = row_of(&summary).unwrap();
        assert_eq!(row.engine, engine::ENGINE);
        assert_eq!(row.kind.as_str(), summary.kind.as_str());
        assert_eq!(row.stats.lines, summary.stats.lines);
        let (syntax, detected) = syntax_of(Some(&row));
        assert_eq!(detected, syntax != "text");
        assert_eq!(syntax_of(None), ("text".to_owned(), false));
    }

    #[test]
    fn cache_keys_bind_blob_view_syntax_hint_and_engine() {
        let blob = BlobHash::of(b"x");
        let key = document_key(&blob, View::Code, Some("rust"), Some("rust"));
        assert_eq!(
            key,
            format!("doc:{}:code:rust:rust:{}", blob.to_hex(), engine::ENGINE)
        );
        assert_eq!(
            document_key(&blob, View::Auto, None, None),
            format!("doc:{}:auto:-:-:{}", blob.to_hex(), engine::ENGINE)
        );
        let content: Arc<str> = Arc::from("one\ntwo\n");
        let shown = Shown {
            source: Source::View,
            blob: Some(blob),
            content: &content,
            title: "main.rs",
            view: View::Auto,
            syntax: Some("python"),
            bounds: PAGE,
            cacheable: true,
        };
        assert_eq!(
            shown.cache_key().unwrap(),
            document_key(&blob, View::Auto, None, Some("rust"))
        );
        let code = Shown {
            view: View::Code,
            ..shown
        };
        assert!(code.cache_key().unwrap().contains(":code:python:rust:"));
        let unknown = Shown {
            syntax: Some("klingon"),
            ..code
        };
        assert!(unknown.cache_key().unwrap().contains(":code:-:rust:"));
        assert!(
            Shown {
                cacheable: false,
                ..shown
            }
            .cache_key()
            .is_none()
        );
        assert!(
            Shown {
                blob: None,
                ..shown
            }
            .cache_key()
            .is_none()
        );
        assert_eq!(
            Shown {
                bounds: EMBED,
                ..shown
            }
            .cache_key(),
            shown.cache_key()
        );
        let long: Arc<str> = Arc::from("x\n".repeat(1_001));
        assert!(
            Shown {
                bounds: EMBED,
                content: &long,
                ..shown
            }
            .cache_key()
            .is_none()
        );
    }

    #[test]
    fn corrupt_or_forged_cache_entries_are_refused() {
        let document = engine::analyze(
            &Request {
                content: "hello world\n",
                title: "",
                view: View::Auto,
                syntax: None,
                max_lines: PAGE.lines,
                max_bytes: PAGE.bytes,
            },
            &mut || false,
        );
        let json = document.to_json();
        let packed = zstd::bulk::compress(json.as_bytes(), CACHE_LEVEL).unwrap();
        assert!(
            matches!(unpack(&packed), Cached::Hit(found, text) if found == document && text == json)
        );
        assert!(matches!(unpack(b"not zstd"), Cached::Corrupt));
        let forged = json.replacen("\"kind\":\"text\"", "\"kind\":\"person\"", 1);
        assert!(matches!(
            unpack(&zstd::bulk::compress(forged.as_bytes(), CACHE_LEVEL).unwrap()),
            Cached::Corrupt
        ));
        let extra = json.replacen('{', "{\"html\":\"<b>\",", 1);
        assert!(matches!(
            unpack(&zstd::bulk::compress(extra.as_bytes(), CACHE_LEVEL).unwrap()),
            Cached::Corrupt
        ));
        let spaced = json.replacen(',', ", ", 1);
        assert!(matches!(
            unpack(&zstd::bulk::compress(spaced.as_bytes(), CACHE_LEVEL).unwrap()),
            Cached::Corrupt
        ));
        let bomb =
            zstd::bulk::compress(&vec![b' '; CACHE_DECOMPRESS_CAP + 1], CACHE_LEVEL).unwrap();
        assert!(matches!(unpack(&bomb), Cached::Corrupt));
    }

    #[test]
    fn search_prefixes_stop_at_a_character_boundary() {
        assert_eq!(search_prefix("ab"), "ab");
        let long = "é".repeat(SEARCH_PREFIX_CHARS + 3);
        assert_eq!(search_prefix(&long).chars().count(), SEARCH_PREFIX_CHARS);
    }

    #[test]
    fn bounds_count_lines_and_bytes() {
        assert!(EMBED.holds("x\n"));
        assert!(EMBED.holds(&"x\n".repeat(1_000)));
        assert!(!EMBED.holds(&"x\n".repeat(1_001)));
        assert!(!EMBED.holds(&"x".repeat(262_145)));
        assert!(PAGE.holds(&"x".repeat(262_145)));
    }

    #[tokio::test]
    async fn skips_are_remembered_once_per_paste_and_bounded() {
        let slots = Slots::new(2, 1);
        let id = PasteId::parse("Ab3dE5gH9jK1").unwrap();
        assert!(slots.first_skip(&id));
        assert!(!slots.first_skip(&id));
        for _ in 0..SKIPS_REMEMBERED {
            slots.first_skip(&PasteId::generate());
        }
        assert!(slots.skipped.lock().unwrap().len() <= SKIPS_REMEMBERED);
        let busy = Arc::new(Semaphore::new(0));
        assert!(permit(&busy, Duration::ZERO).await.is_none());
        assert!(permit(&busy, Duration::from_millis(5)).await.is_none());
        assert!(permit(&slots.backfill, Duration::ZERO).await.is_some());
    }
}
