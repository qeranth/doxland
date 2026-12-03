use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use doxland_store::{BlobHash, PasteId, PasteMeta, PasteStatus, Visibility};
use moka::Expiry;
use moka::future::Cache;
use redis::streams::StreamReadReply;
use time::OffsetDateTime;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::error::ApiError;
use crate::scope::unix_millis;
use crate::valkey::{EVENTS_STREAM, Valkey};

pub const ENTRY_MAX_BYTES: usize = 2 * 1024 * 1024 + 16 * 1024;
pub const META_TTL: Duration = Duration::from_secs(30);
pub const FRESH_FOR: Duration = Duration::from_secs(10);
pub const TAIL_BLOCK_MS: u64 = 5000;
pub const TAIL_COUNT: usize = 512;
const EPOCH_SHARDS: usize = 1024;
const META_OVERHEAD: usize = 512;
const BLOB_OVERHEAD: usize = 128;
const RECONNECT_MIN: Duration = Duration::from_millis(250);
const RECONNECT_MAX: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Blob,
    Meta,
}

impl Tier {
    fn as_str(self) -> &'static str {
        match self {
            Tier::Blob => "blob",
            Tier::Meta => "meta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Local,
    Stream,
    Flush,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Reason::Local => "local",
            Reason::Stream => "stream",
            Reason::Flush => "flush",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobEntry {
    pub content: Arc<str>,
    pub frame: Bytes,
}

impl BlobEntry {
    pub fn new(content: String, frame: Vec<u8>) -> BlobEntry {
        BlobEntry {
            content: Arc::from(content),
            frame: Bytes::from(frame),
        }
    }

    pub fn weight(&self) -> usize {
        self.content.len() + self.frame.len() + BLOB_OVERHEAD
    }
}

#[derive(Debug)]
struct MetaEntry {
    meta: PasteMeta,
    generation: u64,
    epoch: u64,
}

fn meta_weight(meta: &PasteMeta) -> usize {
    META_OVERHEAD
        + meta.title.len()
        + meta.syntax.len()
        + meta
            .owner_name
            .as_ref()
            .map_or(0, |name| name.as_str().len())
}

pub fn cacheable(meta: &PasteMeta, at: OffsetDateTime) -> bool {
    meta.status == PasteStatus::Active
        && matches!(meta.visibility, Visibility::Public | Visibility::Unlisted)
        && !meta.ephemeral()
        && meta.consumed_at.is_none()
        && meta.expires_at.is_none_or(|exp| exp > at)
}

pub fn meta_lifetime(meta: &PasteMeta, at: OffsetDateTime) -> Duration {
    meta.expires_at.map_or(META_TTL, |exp| {
        let left = exp - at;
        if left.is_positive() {
            Duration::try_from(left).map_or(META_TTL, |left| left.min(META_TTL))
        } else {
            Duration::ZERO
        }
    })
}

struct MetaExpiry;

impl Expiry<String, Arc<MetaEntry>> for MetaExpiry {
    fn expire_after_create(
        &self,
        _key: &String,
        value: &Arc<MetaEntry>,
        _created_at: Instant,
    ) -> Option<Duration> {
        Some(meta_lifetime(&value.meta, OffsetDateTime::now_utc()))
    }
}

enum Miss<T> {
    Failed(ApiError),
    Skipped(T),
}

fn record(tier: Tier, result: &'static str) {
    metrics::counter!("doxland_core_cache_requests_total", "tier" => tier.as_str(), "result" => result)
        .increment(1);
}

pub struct HotCache {
    blobs: Option<Cache<[u8; 32], Arc<BlobEntry>>>,
    metas: Option<Cache<String, Arc<MetaEntry>>>,
    epochs: Box<[AtomicU64]>,
    hasher: RandomState,
    generation: AtomicU64,
    fresh_until_ms: AtomicU64,
    flushed: AtomicBool,
    started: Instant,
}

impl std::fmt::Debug for HotCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HotCache")
            .field("blobs", &self.blobs.as_ref().map(Cache::entry_count))
            .field("metas", &self.metas.as_ref().map(Cache::entry_count))
            .field("live", &self.meta_live())
            .finish_non_exhaustive()
    }
}

fn weight_u32(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

impl HotCache {
    pub fn new(total_mb: u32) -> HotCache {
        let total = u64::from(total_mb) * 1024 * 1024;
        let (blobs, metas) = if total == 0 {
            (None, None)
        } else {
            let meta_budget = (total / 16).clamp(256 * 1024, total / 2);
            let blob_budget = total - meta_budget;
            let blobs = Cache::builder()
                .max_capacity(blob_budget)
                .weigher(|_: &[u8; 32], entry: &Arc<BlobEntry>| weight_u32(entry.weight()))
                .build();
            let metas = Cache::builder()
                .max_capacity(meta_budget)
                .weigher(|key: &String, entry: &Arc<MetaEntry>| {
                    weight_u32(key.len() + meta_weight(&entry.meta))
                })
                .expire_after(MetaExpiry)
                .build();
            (Some(blobs), Some(metas))
        };
        HotCache {
            blobs,
            metas,
            epochs: (0..EPOCH_SHARDS).map(|_| AtomicU64::new(0)).collect(),
            hasher: RandomState::new(),
            generation: AtomicU64::new(0),
            fresh_until_ms: AtomicU64::new(0),
            flushed: AtomicBool::new(true),
            started: Instant::now(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.blobs.is_some()
    }

    pub fn meta_capable(&self) -> bool {
        self.metas.is_some()
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn epoch_slot(&self, id: &str) -> &AtomicU64 {
        let index = usize::try_from(self.hasher.hash_one(id) % EPOCH_SHARDS as u64).unwrap_or(0);
        &self.epochs[index]
    }

    pub fn mark_fresh(&self) {
        let until = self
            .now_ms()
            .saturating_add(u64::try_from(FRESH_FOR.as_millis()).unwrap_or(u64::MAX));
        self.fresh_until_ms.store(until, Ordering::Release);
        self.flushed.store(false, Ordering::Release);
    }

    pub fn mark_stale(&self) {
        self.fresh_until_ms.store(0, Ordering::Release);
        self.flush_metas();
    }

    pub fn meta_live(&self) -> bool {
        self.metas.is_some() && self.now_ms() < self.fresh_until_ms.load(Ordering::Acquire)
    }

    fn flush_metas(&self) {
        if self.flushed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Some(metas) = &self.metas {
            metas.invalidate_all();
        }
        metrics::counter!("doxland_core_cache_invalidations_total", "reason" => Reason::Flush.as_str())
            .increment(1);
    }

    pub async fn invalidate(&self, id: &PasteId, reason: Reason) {
        self.epoch_slot(id.as_str()).fetch_add(1, Ordering::AcqRel);
        if let Some(metas) = &self.metas {
            metas.invalidate(id.as_str()).await;
        }
        metrics::counter!("doxland_core_cache_invalidations_total", "reason" => reason.as_str())
            .increment(1);
    }

    pub async fn meta<L, F>(&self, id: &PasteId, load: L) -> Result<PasteMeta, ApiError>
    where
        L: Fn() -> F,
        F: Future<Output = Result<PasteMeta, ApiError>>,
    {
        let Some(metas) = &self.metas else {
            record(Tier::Meta, "bypass");
            return load().await;
        };
        if !self.meta_live() {
            self.flush_metas();
            record(Tier::Meta, "bypass");
            return load().await;
        }
        let key = id.as_str().to_owned();
        let slot = self.epoch_slot(&key);
        let generation = self.generation.load(Ordering::Acquire);
        let epoch = slot.load(Ordering::Acquire);
        let loaded_here = AtomicBool::new(false);
        let outcome = metas
            .try_get_with(key.clone(), async {
                loaded_here.store(true, Ordering::Release);
                let meta = load().await.map_err(Miss::Failed)?;
                if cacheable(&meta, OffsetDateTime::now_utc()) {
                    Ok(Arc::new(MetaEntry {
                        meta,
                        generation,
                        epoch,
                    }))
                } else {
                    Err(Miss::Skipped(meta))
                }
            })
            .await;
        let miss = loaded_here.load(Ordering::Acquire);
        match outcome {
            Ok(entry) => {
                let current = entry.generation == self.generation.load(Ordering::Acquire)
                    && entry.epoch == slot.load(Ordering::Acquire);
                if current && cacheable(&entry.meta, OffsetDateTime::now_utc()) {
                    record(Tier::Meta, if miss { "miss" } else { "hit" });
                    Ok(entry.meta.clone())
                } else {
                    metas.invalidate(&key).await;
                    record(Tier::Meta, "miss");
                    load().await
                }
            }
            Err(shared) => match shared.as_ref() {
                Miss::Failed(error) => {
                    record(Tier::Meta, "miss");
                    Err(error.clone())
                }
                Miss::Skipped(meta) => {
                    record(Tier::Meta, "bypass");
                    Ok(meta.clone())
                }
            },
        }
    }

    pub async fn blob<F>(&self, hash: &BlobHash, load: F) -> Result<Arc<BlobEntry>, ApiError>
    where
        F: Future<Output = Result<BlobEntry, ApiError>>,
    {
        let Some(blobs) = &self.blobs else {
            record(Tier::Blob, "bypass");
            return load.await.map(Arc::new);
        };
        let loaded_here = AtomicBool::new(false);
        let outcome = blobs
            .try_get_with(hash.0, async {
                loaded_here.store(true, Ordering::Release);
                let entry = Arc::new(load.await.map_err(Miss::Failed)?);
                if entry.weight() > ENTRY_MAX_BYTES {
                    Err(Miss::Skipped(entry))
                } else {
                    Ok(entry)
                }
            })
            .await;
        let miss = loaded_here.load(Ordering::Acquire);
        match outcome {
            Ok(entry) => {
                record(Tier::Blob, if miss { "miss" } else { "hit" });
                Ok(entry)
            }
            Err(shared) => match shared.as_ref() {
                Miss::Failed(error) => {
                    record(Tier::Blob, "miss");
                    Err(error.clone())
                }
                Miss::Skipped(entry) => {
                    record(Tier::Blob, "bypass");
                    Ok(Arc::clone(entry))
                }
            },
        }
    }

    pub fn report(&self) {
        for (tier, entries, weight) in [
            (
                Tier::Blob,
                self.blobs.as_ref().map_or(0, Cache::entry_count),
                self.blobs.as_ref().map_or(0, Cache::weighted_size),
            ),
            (
                Tier::Meta,
                self.metas.as_ref().map_or(0, Cache::entry_count),
                self.metas.as_ref().map_or(0, Cache::weighted_size),
            ),
        ] {
            metrics::gauge!("doxland_core_cache_entries", "tier" => tier.as_str())
                .set(u32::try_from(entries).map_or(f64::MAX, f64::from));
            metrics::gauge!("doxland_core_cache_weight_bytes", "tier" => tier.as_str())
                .set(u32::try_from(weight).map_or(f64::MAX, f64::from));
        }
    }

    pub async fn sync(&self) {
        if let Some(blobs) = &self.blobs {
            blobs.run_pending_tasks().await;
        }
        if let Some(metas) = &self.metas {
            metas.run_pending_tasks().await;
        }
    }
}

fn entry_time_ms(id: &str) -> Option<u64> {
    let (ms, seq) = id.split_once('-')?;
    let digits =
        |part: &str| (1..=20).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    (digits(ms) && digits(seq))
        .then(|| ms.parse::<u64>().ok())
        .flatten()
}

pub async fn apply(cache: &HotCache, reply: &StreamReadReply) -> (Option<String>, Option<u64>) {
    let mut last = None;
    let mut newest_ms = None;
    for stream in &reply.keys {
        for entry in &stream.ids {
            last = Some(entry.id.clone());
            newest_ms = entry_time_ms(&entry.id).or(newest_ms);
            let kind: Option<String> = entry.get("type");
            let paste: Option<String> = entry.get("paste_id");
            let relevant = matches!(kind.as_deref(), Some("paste.updated" | "paste.deleted"));
            if let (true, Some(Ok(id))) = (relevant, paste.as_deref().map(PasteId::parse)) {
                cache.invalidate(&id, Reason::Stream).await;
            }
        }
    }
    (last, newest_ms)
}

async fn tail_once(
    valkey: &Valkey,
    cache: &HotCache,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    let Ok(mut conn) = valkey.blocking_connection().await else {
        return false;
    };
    let mut last = "$".to_owned();
    loop {
        let mut cmd = redis::cmd("XREAD");
        cmd.arg("COUNT")
            .arg(TAIL_COUNT)
            .arg("BLOCK")
            .arg(TAIL_BLOCK_MS)
            .arg("STREAMS")
            .arg(EVENTS_STREAM)
            .arg(&last);
        let reply = tokio::select! {
            reply = cmd.query_async::<Option<StreamReadReply>>(&mut conn) => reply,
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return true;
                }
                continue;
            }
        };
        match reply {
            Ok(None) => cache.mark_fresh(),
            Ok(Some(reply)) => {
                let count: usize = reply.keys.iter().map(|key| key.ids.len()).sum();
                let (newest, newest_ms) = apply(cache, &reply).await;
                if let Some(id) = newest {
                    last = id;
                }
                let behind = newest_ms.is_some_and(|ms| {
                    unix_millis(SystemTime::now()).saturating_sub(ms)
                        > u64::try_from(FRESH_FOR.as_millis()).unwrap_or(u64::MAX)
                });
                if behind && count >= TAIL_COUNT {
                    tracing::warn!(kind = "cache_tail_lag", "event stream tail is lagging");
                    cache.mark_stale();
                } else {
                    cache.mark_fresh();
                }
            }
            Err(error) => {
                metrics::counter!("doxland_core_valkey_errors_total", "op" => "xread").increment(1);
                let code: Option<String> = error.code().map(|c| {
                    c.chars()
                        .filter(char::is_ascii_uppercase)
                        .take(16)
                        .collect()
                });
                tracing::warn!(
                    kind = "cache_tail",
                    code = code.as_deref(),
                    "event stream tail lost"
                );
                cache.mark_stale();
                return false;
            }
        }
    }
}

pub fn spawn_tailer(
    valkey: Valkey,
    cache: Arc<HotCache>,
    mut shutdown: watch::Receiver<bool>,
) -> Option<JoinHandle<()>> {
    if !cache.meta_capable() {
        return None;
    }
    Some(tokio::spawn(async move {
        let mut delay = RECONNECT_MIN;
        loop {
            let started = Instant::now();
            if tail_once(&valkey, &cache, &mut shutdown).await {
                break;
            }
            cache.mark_stale();
            if started.elapsed() > RECONNECT_MAX {
                delay = RECONNECT_MIN;
            }
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
            delay = (delay * 2).min(RECONNECT_MAX);
        }
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;

    use redis::streams::{StreamId, StreamKey};
    use time::macros::datetime;

    use super::*;

    #[test]
    fn stream_ids_give_their_time_only_when_both_parts_are_digits() {
        assert_eq!(entry_time_ms("1730000000000-0"), Some(1_730_000_000_000));
        assert_eq!(entry_time_ms("18446744073709551615-7"), Some(u64::MAX));
        for malformed in [
            "",
            "-",
            "17-",
            "-0",
            "1730000000000",
            "+17-0",
            "17-+0",
            "17 -0",
            "1x-0",
            "18446744073709551616-0",
            "123456789012345678901-0",
            "17-123456789012345678901",
        ] {
            assert_eq!(entry_time_ms(malformed), None, "{malformed}");
        }
    }

    fn meta(id: &str, visibility: Visibility) -> PasteMeta {
        PasteMeta {
            id: PasteId::parse(id).unwrap(),
            owner_id: None,
            owner_name: None,
            title: "t".to_owned(),
            syntax: "text".to_owned(),
            display: doxland_store::Display::Auto,
            kind: None,
            lang: None,
            dir: None,
            visibility,
            status: PasteStatus::Active,
            tombstone_reason: None,
            encrypted: false,
            burn_after_read: false,
            has_password: false,
            comments_enabled: true,
            size_bytes: 1,
            line_count: 1,
            views: 0,
            comment_count: 0,
            pinned: false,
            blob_hash: Some(BlobHash::of(b"x")),
            created_at: datetime!(2026-10-31 09:00:00 UTC),
            expires_at: None,
            status_changed_at: None,
            revision: 1,
            updated_at: None,
            revision_changes: vec![doxland_store::RevisionChange::Created],
            revision_message: String::new(),
            revision_e2e: None,
            syntax_detected: false,
            forked_from: None,
            fork_source: None,
            max_views: None,
            views_consumed: 0,
            consumed_at: None,
            purpose: None,
            e2e_root: None,
            photo_count: 0,
        }
    }

    fn live(mb: u32) -> Arc<HotCache> {
        let cache = Arc::new(HotCache::new(mb));
        cache.mark_fresh();
        cache
    }

    async fn counted(
        cache: &HotCache,
        calls: &AtomicUsize,
        value: &PasteMeta,
        pause: Duration,
    ) -> Result<PasteMeta, ApiError> {
        cache
            .meta(&value.id, || async {
                calls.fetch_add(1, Ordering::AcqRel);
                tokio::time::sleep(pause).await;
                Ok(value.clone())
            })
            .await
    }

    #[test]
    fn only_live_public_or_unlisted_pastes_are_cacheable() {
        let at = datetime!(2026-10-31 10:00:00 UTC);
        assert!(cacheable(&meta("Ab3dE5gH9jK1", Visibility::Public), at));
        assert!(cacheable(&meta("Ab3dE5gH9jK1", Visibility::Unlisted), at));
        assert!(!cacheable(&meta("Ab3dE5gH9jK1", Visibility::Private), at));
        for change in [
            |m: &mut PasteMeta| m.burn_after_read = true,
            |m: &mut PasteMeta| m.status = PasteStatus::Hidden,
            |m: &mut PasteMeta| m.status = PasteStatus::Removed,
            |m: &mut PasteMeta| m.status = PasteStatus::Deleted,
            |m: &mut PasteMeta| m.expires_at = Some(datetime!(2026-10-31 10:00:00 UTC)),
        ] {
            let mut value = meta("Ab3dE5gH9jK1", Visibility::Public);
            change(&mut value);
            assert!(!cacheable(&value, at));
        }
    }

    #[test]
    fn lifetimes_never_outlive_the_paste() {
        let at = datetime!(2026-10-31 10:00:00 UTC);
        let mut value = meta("Ab3dE5gH9jK1", Visibility::Public);
        assert_eq!(meta_lifetime(&value, at), META_TTL);
        value.expires_at = Some(at + time::Duration::seconds(5));
        assert_eq!(meta_lifetime(&value, at), Duration::from_secs(5));
        value.expires_at = Some(at - time::Duration::seconds(5));
        assert_eq!(meta_lifetime(&value, at), Duration::ZERO);
        value.expires_at = Some(at + time::Duration::days(3));
        assert_eq!(meta_lifetime(&value, at), META_TTL);
    }

    #[tokio::test]
    async fn concurrent_misses_share_one_load() {
        let cache = live(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let value = meta("Ab3dE5gH9jK1", Visibility::Public);
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..32 {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let value = value.clone();
            tasks.spawn(
                async move { counted(&cache, &calls, &value, Duration::from_millis(50)).await },
            );
        }
        while let Some(result) = tasks.join_next().await {
            assert_eq!(result.unwrap().unwrap().id, value.id);
        }
        assert_eq!(calls.load(Ordering::Acquire), 1);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 1);
    }

    #[tokio::test]
    async fn errors_reach_every_waiter_and_are_never_cached() {
        let cache = live(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let id = PasteId::parse("Ab3dE5gH9jK1").unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..8 {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let id = id.clone();
            tasks.spawn(async move {
                cache
                    .meta(&id, || async {
                        calls.fetch_add(1, Ordering::AcqRel);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Err(ApiError::service_unavailable())
                    })
                    .await
            });
        }
        while let Some(result) = tasks.join_next().await {
            assert_eq!(result.unwrap().unwrap_err().code(), "service_unavailable");
        }
        assert_eq!(calls.load(Ordering::Acquire), 1);
        let value = meta("Ab3dE5gH9jK1", Visibility::Public);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 2);
    }

    #[tokio::test]
    async fn uncacheable_pastes_are_never_stored() {
        let cache = live(16);
        let calls = AtomicUsize::new(0);
        let value = meta("Ab3dE5gH9jK1", Visibility::Private);
        for expected in 1..=3 {
            let got = counted(&cache, &calls, &value, Duration::ZERO)
                .await
                .unwrap();
            assert_eq!(got.visibility, Visibility::Private);
            assert_eq!(calls.load(Ordering::Acquire), expected);
        }
    }

    #[tokio::test]
    async fn an_invalidation_during_a_load_keeps_the_old_value_out() {
        let cache = live(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let value = meta("Ab3dE5gH9jK1", Visibility::Public);
        let slow = {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let value = value.clone();
            tokio::spawn(async move {
                counted(&cache, &calls, &value, Duration::from_millis(100)).await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        cache.invalidate(&value.id, Reason::Local).await;
        let loaded = slow.await.unwrap().unwrap();
        assert_eq!(loaded.id, value.id);
        assert!(calls.load(Ordering::Acquire) >= 2);
        let settled = calls.load(Ordering::Acquire);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        let after = calls.load(Ordering::Acquire);
        assert!(after <= settled + 1);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), after);
    }

    #[tokio::test]
    async fn invalidation_and_flushes_force_a_reload() {
        let cache = live(16);
        let calls = AtomicUsize::new(0);
        let value = meta("Ab3dE5gH9jK1", Visibility::Public);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 1);
        cache.invalidate(&value.id, Reason::Local).await;
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 2);
        cache.mark_stale();
        assert!(!cache.meta_live());
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 4);
        cache.mark_fresh();
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 5);
    }

    #[tokio::test]
    async fn a_disabled_cache_always_loads() {
        let cache = HotCache::new(0);
        cache.mark_fresh();
        assert!(!cache.enabled());
        assert!(!cache.meta_live());
        let calls = AtomicUsize::new(0);
        let value = meta("Ab3dE5gH9jK1", Visibility::Public);
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        counted(&cache, &calls, &value, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 2);
        let blob = cache
            .blob(&BlobHash::of(b"x"), async {
                Ok(BlobEntry::new("x".to_owned(), vec![1]))
            })
            .await
            .unwrap();
        assert_eq!(&*blob.content, "x");
    }

    #[tokio::test]
    async fn blobs_coalesce_and_oversized_ones_are_not_admitted() {
        let cache = Arc::new(HotCache::new(16));
        let calls = Arc::new(AtomicUsize::new(0));
        let hash = BlobHash::of(b"content");
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..16 {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            tasks.spawn(async move {
                cache
                    .blob(&hash, async {
                        calls.fetch_add(1, Ordering::AcqRel);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Ok(BlobEntry::new("content".to_owned(), vec![0; 4]))
                    })
                    .await
            });
        }
        while let Some(result) = tasks.join_next().await {
            assert_eq!(&*result.unwrap().unwrap().content, "content");
        }
        assert_eq!(calls.load(Ordering::Acquire), 1);
        let huge = BlobHash::of(b"huge");
        let large = || async {
            calls.fetch_add(1, Ordering::AcqRel);
            Ok(BlobEntry::new("y".repeat(ENTRY_MAX_BYTES), Vec::new()))
        };
        cache.blob(&huge, large()).await.unwrap();
        cache.blob(&huge, large()).await.unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 3);
    }

    #[tokio::test]
    async fn stream_entries_invalidate_updated_and_deleted_pastes() {
        let cache = live(16);
        let calls = AtomicUsize::new(0);
        let updated = meta("Ab3dE5gH9jK1", Visibility::Public);
        let created = meta("Ab3dE5gH9jK2", Visibility::Public);
        for value in [&updated, &created] {
            counted(&cache, &calls, value, Duration::ZERO)
                .await
                .unwrap();
        }
        let entry = |id: &str, kind: &str, paste: &str| StreamId {
            id: id.to_owned(),
            map: HashMap::from([
                (
                    "type".to_owned(),
                    redis::Value::BulkString(kind.as_bytes().to_vec()),
                ),
                (
                    "paste_id".to_owned(),
                    redis::Value::BulkString(paste.as_bytes().to_vec()),
                ),
            ]),
            milliseconds_elapsed_from_delivery: None,
            delivered_count: None,
        };
        let reply = StreamReadReply {
            keys: vec![StreamKey {
                key: EVENTS_STREAM.to_owned(),
                ids: vec![
                    entry("1793426600000-0", "paste.created", "Ab3dE5gH9jK2"),
                    entry("1793426600001-0", "paste.updated", "Ab3dE5gH9jK1"),
                    entry("1793426600002-0", "paste.deleted", "not-a-paste-id"),
                ],
            }],
        };
        let (last, newest) = apply(&cache, &reply).await;
        assert_eq!(last.as_deref(), Some("1793426600002-0"));
        assert_eq!(newest, Some(1_793_426_600_002));
        counted(&cache, &calls, &updated, Duration::ZERO)
            .await
            .unwrap();
        counted(&cache, &calls, &created, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Acquire), 3);
    }
}
