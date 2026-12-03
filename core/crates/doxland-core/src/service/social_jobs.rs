use std::sync::Mutex;
use std::time::{Duration, Instant};

use doxland_seal::client::KeydState;
use doxland_seal::proto::Status;
use doxland_seal::{Domain, Principal};
use doxland_store::PasteId;
use doxland_store::live::PickOutcome;
use doxland_store::social::{SimilarBatch, SimilaritySig};
use zeroize::Zeroizing;

use crate::jobs::Failure;
use crate::service::{now, traced};
use crate::state::AppState;

pub const SYNC_BUDGET: Duration = Duration::from_secs(2);
pub const FANOUT_BUDGET: i64 = 1000;
pub const SIMILAR_BATCH: i64 = 50;
pub const BADGE_BATCH: i64 = 200;
pub const STATS_BATCH: i64 = 200;
pub const PRUNE_BUDGET: Duration = Duration::from_secs(30);
pub const REWRAP_BATCH: i64 = 256;
pub const REWRAP_BUDGET: Duration = Duration::from_secs(30);
pub const REWRAP_BACKOFF_MAX: Duration = Duration::from_mins(5);
pub const REINDEX_BATCH: i64 = 200;
pub const REINDEX_BUDGET: Duration = Duration::from_secs(8);

static REWRAP_PAUSE: Mutex<Pause> = Mutex::new(Pause {
    until: None,
    failures: 0,
});

struct Pause {
    until: Option<Instant>,
    failures: u32,
}

impl Pause {
    fn active(&self, at: Instant) -> bool {
        self.until.is_some_and(|until| at < until)
    }

    fn back_off(&mut self, at: Instant) {
        self.failures = self.failures.saturating_add(1);
        let factor = 1u32 << self.failures.min(8);
        let wait = Duration::from_secs(5)
            .saturating_mul(factor)
            .min(REWRAP_BACKOFF_MAX);
        self.until = Some(at + wait);
    }

    fn clear(&mut self) {
        self.until = None;
        self.failures = 0;
    }
}

fn pause() -> std::sync::MutexGuard<'static, Pause> {
    REWRAP_PAUSE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn timed(job: &'static str, started: Instant) {
    metrics::histogram!("doxland_core_social_job_seconds", "job" => job)
        .record(started.elapsed().as_secs_f64());
}

pub async fn discovery_sync(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st)
        .discovery_sync(SYNC_BUDGET)
        .await
        .map_err(|_| Failure("discovery_failed"))?;
    metrics::gauge!("doxland_core_discovery_lag_seconds").set(f64::from(
        i32::try_from(report.lag_seconds).unwrap_or(i32::MAX),
    ));
    if report.more {
        crate::jobs::again(st, crate::jobs::Kind::DiscoverySync).await;
    }
    if report.gap {
        tracing::warn!(
            code = "discovery_gap",
            "discovery walked every public paste after a feed gap"
        );
    }
    if report.added > 0 || report.removed > 0 {
        tracing::info!(
            code = "discovery_sync",
            added = report.added,
            removed = report.removed,
            evaluated = report.evaluated
        );
    }
    timed("discovery.sync", started);
    Ok(())
}

pub async fn fanout(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let sent = traced(st)
        .fanout_following(FANOUT_BUDGET)
        .await
        .map_err(|_| Failure("fanout_failed"))?;
    if sent >= u64::try_from(FANOUT_BUDGET).unwrap_or(u64::MAX) {
        crate::jobs::again(st, crate::jobs::Kind::SocialFanout).await;
    }
    if sent > 0 {
        tracing::info!(code = "social_fanout", sent);
    }
    timed("social.fanout", started);
    Ok(())
}

async fn signature(
    st: &AppState,
    key: &doxland_seal::similar::SimilarKey,
    version: i16,
    id: &PasteId,
) -> Result<Option<SimilaritySig>, Failure> {
    let store = traced(st);
    if !store
        .is_discoverable(id)
        .await
        .map_err(|_| Failure("similar_failed"))?
    {
        return Ok(None);
    }
    let read = match store.read_paste_content(id).await {
        Ok(read) => read,
        Err(doxland_store::StoreError::NotFound | doxland_store::StoreError::Gone(_)) => {
            return Ok(None);
        }
        Err(_) => return Err(Failure("similar_failed")),
    };
    let text = Zeroizing::new(read.content);
    Ok(key.signature(&text).map(|signature| SimilaritySig {
        version,
        sig: signature.to_bytes(),
        bands: key.bands(&signature),
    }))
}

pub async fn similar_index(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let key = traced(st)
        .keys()
        .similar(0)
        .await
        .map_err(|_| Failure("keys_unavailable"))?;
    let version = i16::try_from(key.version()).map_err(|_| Failure("similar_version"))?;
    let store = traced(st);
    let batch: SimilarBatch = store
        .similar_pending(version, SIMILAR_BATCH)
        .await
        .map_err(|_| Failure("similar_failed"))?;
    let mut signatures = Vec::with_capacity(batch.ids.len());
    for id in &batch.ids {
        signatures.push((id.clone(), signature(st, &key, version, id).await?));
    }
    let stored = store
        .store_similarity(&batch, &signatures)
        .await
        .map_err(|_| Failure("similar_failed"))?;
    if batch.ids.len() >= usize::try_from(SIMILAR_BATCH).unwrap_or(usize::MAX) {
        crate::jobs::again(st, crate::jobs::Kind::SimilarIndex).await;
    }
    if stored > 0 {
        tracing::info!(code = "similar_index", stored);
    }
    timed("similar.index", started);
    Ok(())
}

pub async fn best_compute(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let frozen = traced(st)
        .freeze_weeks(now())
        .await
        .map_err(|_| Failure("best_failed"))?;
    if frozen > 0 {
        tracing::info!(code = "weekly_best_frozen", weeks = frozen);
    }
    timed("best.compute", started);
    Ok(())
}

pub async fn contest_tick(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let at = now();
    let store = traced(st);
    let due = store
        .contest_tick(at)
        .await
        .map_err(|_| Failure("contest_failed"))?;
    for week in due {
        let sealer = store
            .vote_sealer(week)
            .await
            .map_err(|_| Failure("keys_unavailable"))?;
        if store
            .finalize_contest(week, &sealer, at)
            .await
            .map_err(|_| Failure("contest_failed"))?
        {
            tracing::info!(code = "contest_final");
        }
    }
    timed("contest.tick", started);
    Ok(())
}

pub async fn badges_award(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let awarded = traced(st)
        .award_badges(BADGE_BATCH)
        .await
        .map_err(|_| Failure("badges_failed"))?;
    if awarded > 0 {
        tracing::info!(code = "badges_awarded", awarded);
    }
    timed("badges.award", started);
    Ok(())
}

pub async fn stats_users(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    traced(st)
        .refresh_user_stats(STATS_BATCH)
        .await
        .map_err(|_| Failure("stats_failed"))?;
    timed("stats.users", started);
    Ok(())
}

pub async fn notify_prune(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st)
        .prune_social(now(), Instant::now() + PRUNE_BUDGET)
        .await
        .map_err(|_| Failure("prune_failed"))?;
    if report.truncated {
        tracing::warn!(
            code = "social_prune_truncated",
            "social retention continues on the next run"
        );
    }
    timed("notify.prune", started);
    Ok(())
}

pub async fn today_pick(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let outcome = traced(st).live().pick(now()).await.map_err(|error| {
        tracing::warn!(
            code = "today_pick_failed",
            kind = error.kind(),
            "paste of the day failed"
        );
        Failure("today_pick_failed")
    })?;
    let label = match outcome {
        PickOutcome::Picked(_) => "picked",
        PickOutcome::Nothing => "nothing",
        PickOutcome::Exists => "exists",
        PickOutcome::Early => "early",
    };
    if matches!(label, "picked" | "nothing") {
        tracing::info!(code = "today_pick", outcome = label);
        metrics::counter!("doxland_core_today_picks_total", "outcome" => label).increment(1);
    }
    timed("today.pick", started);
    Ok(())
}

fn core_domains() -> impl Iterator<Item = Domain> {
    Domain::KNOWN
        .into_iter()
        .filter(|domain| domain.principal() == Some(Principal::Core))
}

async fn report_usage(st: &AppState, current: u32) -> Result<(), Failure> {
    let held = traced(st)
        .held_keys(current)
        .await
        .map_err(|_| Failure("rewrap_failed"))?;
    let keyd = st.store.keys().keyd();
    let mut remaining = 0u64;
    for generation in 1..current {
        for domain in core_domains() {
            let rows = held
                .iter()
                .find(|row| row.generation == generation && row.domain == domain)
                .map_or(0, |row| row.rows);
            remaining = remaining.saturating_add(rows);
            match keyd.gen_usage(generation, domain, rows).await {
                Ok(()) => {}
                Err(doxland_seal::client::KeydError::Status(
                    Status::UnknownGeneration | Status::RetiredGeneration,
                )) => break,
                Err(_) => return Err(Failure("keys_unavailable")),
            }
        }
    }
    metrics::gauge!("doxland_keys_rewrap_remaining", "service" => "core")
        .set(f64::from(u32::try_from(remaining).unwrap_or(u32::MAX)));
    Ok(())
}

pub async fn keys_rewrap(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    if pause().active(started) {
        return Ok(());
    }
    let keyd = st.store.keys().keyd();
    let current = keyd.snapshot().current_gen;
    if keyd.state() != KeydState::Unsealed || current == 0 {
        metrics::counter!("doxland_keys_rewrap_total", "service" => "core", "result" => "paused")
            .increment(1);
        return Ok(());
    }
    let until = started + REWRAP_BUDGET;
    let mut after = None;
    while Instant::now() < until {
        let Ok(done) = traced(st)
            .rewrap_keys(current, after.as_ref(), REWRAP_BATCH)
            .await
        else {
            pause().back_off(Instant::now());
            return Err(Failure("rewrap_failed"));
        };
        for (result, rows) in [
            ("moved", done.moved),
            ("skipped", done.skipped),
            ("failed", done.failed),
        ] {
            metrics::counter!("doxland_keys_rewrap_total", "service" => "core", "result" => result)
                .increment(rows);
        }
        if done.busy {
            pause().back_off(Instant::now());
            metrics::counter!("doxland_keys_rewrap_total", "service" => "core", "result" => "busy")
                .increment(1);
            break;
        }
        pause().clear();
        match done.last {
            Some(last) => after = Some(last),
            None => break,
        }
    }
    report_usage(st, current).await?;
    timed("keys.rewrap", started);
    Ok(())
}

pub async fn search_reindex(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let until = started + REINDEX_BUDGET;
    let mut version = 0;
    while Instant::now() < until {
        let done = traced(st)
            .reindex_search(REINDEX_BATCH, until)
            .await
            .map_err(|error| {
                tracing::warn!(
                    code = "search_reindex_failed",
                    kind = error.kind(),
                    "search reindex failed"
                );
                Failure("search_reindex_failed")
            })?;
        version = done.version;
        for (result, rows) in [
            ("rewritten", done.rewritten),
            ("removed", done.removed),
            ("skipped", done.skipped),
        ] {
            metrics::counter!("doxland_core_search_reindex_total", "result" => result)
                .increment(rows);
        }
        if done.selected == 0 || done.rewritten + done.removed == 0 {
            break;
        }
    }
    let versions = traced(st)
        .search_versions()
        .await
        .map_err(|_| Failure("search_reindex_failed"))?;
    for (found, rows) in &versions {
        metrics::gauge!("doxland_core_search_versions", "version" => found.to_string())
            .set(f64::from(u32::try_from(*rows).unwrap_or(u32::MAX)));
    }
    if version > 1 && versions.iter().all(|(found, _)| *found >= version) {
        metrics::gauge!("doxland_core_search_versions", "version" => (version - 1).to_string())
            .set(0.0);
    }
    timed("search.reindex", started);
    Ok(())
}
