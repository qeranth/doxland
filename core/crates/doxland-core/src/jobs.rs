use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use doxland_store::{
    ClaimedJob, Completion, JobSignal, JobState, OutboxEvent, PasteId, ScheduleTick, Wake,
};
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::MissedTickBehavior;
use tracing::Instrument;

use crate::crypto::random_bytes;
use crate::scope::{self, Scope};
use crate::service::{social_jobs, traced, trending};
use crate::state::AppState;
use crate::telemetry;
use crate::timefmt;
use crate::trace::{self, AttrValue, FinishedSpan, SpanContext, SpanKind};

pub const MAX_RUNNING: usize = 4;
pub const FALLBACK_POLL: Duration = Duration::from_secs(10);
pub const REAP_EVERY: Duration = Duration::from_secs(30);
pub const GAUGES_EVERY: Duration = Duration::from_secs(30);
pub const UPKEEP_EVERY: Duration = Duration::from_secs(5);
pub const SCHEDULE_WAIT_MIN: Duration = Duration::from_millis(200);
pub const SCHEDULE_WAIT_MAX: Duration = Duration::from_mins(1);
pub const SCHEDULE_SLACK: Duration = Duration::from_millis(50);
pub const SCHEDULE_RETRY: Duration = Duration::from_secs(1);
pub const CLAIM_RETRY: Duration = Duration::from_secs(1);
pub const LISTEN_RETRY_MIN: Duration = Duration::from_secs(1);
pub const LISTEN_RETRY_MAX: Duration = Duration::from_secs(30);
pub const DEFAULT_LEASE: Duration = Duration::from_mins(1);
pub const STOP_GRACE: Duration = Duration::from_secs(5);
pub const BACKOFF_MAX: Duration = Duration::from_mins(10);
pub const JOB_BUDGET: Duration = Duration::from_hours(1);
const SEAL_RUN_BUDGET: Duration = Duration::from_secs(8);
const SEAL_BATCH: u32 = 50;
const OUTBOX_BATCH: u32 = 100;
const OUTBOX_ROUNDS: usize = 50;
const VIEWS_CHUNK: usize = 1000;
const OWNER_HOST_MAX: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    ViewsFlush,
    OutboxRelay,
    RetentionRun,
    BlobsGc,
    TrendingCompute,
    StatsRollup,
    IntelBackfill,
    DiscoverySync,
    SocialFanout,
    SimilarIndex,
    BestCompute,
    ContestTick,
    BadgesAward,
    StatsUsers,
    NotifyPrune,
    SealMigrate,
    MediaProcess,
    MediaExpire,
    MediaQuota,
    DmPrune,
    CrewSweep,
    LivePrune,
    TodayPick,
    KeysRewrap,
    SearchReindex,
    FriendsPrune,
    GroupsPrune,
}

impl Kind {
    pub const ALL: [Kind; 27] = [
        Kind::ViewsFlush,
        Kind::OutboxRelay,
        Kind::RetentionRun,
        Kind::BlobsGc,
        Kind::TrendingCompute,
        Kind::StatsRollup,
        Kind::IntelBackfill,
        Kind::DiscoverySync,
        Kind::SocialFanout,
        Kind::SimilarIndex,
        Kind::BestCompute,
        Kind::ContestTick,
        Kind::BadgesAward,
        Kind::StatsUsers,
        Kind::NotifyPrune,
        Kind::SealMigrate,
        Kind::MediaProcess,
        Kind::MediaExpire,
        Kind::MediaQuota,
        Kind::DmPrune,
        Kind::CrewSweep,
        Kind::LivePrune,
        Kind::TodayPick,
        Kind::KeysRewrap,
        Kind::SearchReindex,
        Kind::FriendsPrune,
        Kind::GroupsPrune,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ViewsFlush => "views.flush",
            Kind::OutboxRelay => "outbox.relay",
            Kind::RetentionRun => "retention.run",
            Kind::BlobsGc => "blobs.gc",
            Kind::TrendingCompute => "trending.compute",
            Kind::StatsRollup => "stats.rollup",
            Kind::IntelBackfill => "intel.backfill",
            Kind::DiscoverySync => "discovery.sync",
            Kind::SocialFanout => "social.fanout",
            Kind::SimilarIndex => "similar.index",
            Kind::BestCompute => "best.compute",
            Kind::ContestTick => "contest.tick",
            Kind::BadgesAward => "badges.award",
            Kind::StatsUsers => "stats.users",
            Kind::NotifyPrune => "notify.prune",
            Kind::SealMigrate => "seal.migrate",
            Kind::MediaProcess => "media.process",
            Kind::MediaExpire => "media.expire",
            Kind::MediaQuota => "media.quota",
            Kind::DmPrune => "dm.prune",
            Kind::CrewSweep => "crew.sweep",
            Kind::LivePrune => "live.prune",
            Kind::TodayPick => "today.pick",
            Kind::KeysRewrap => "keys.rewrap",
            Kind::SearchReindex => "search.reindex",
            Kind::FriendsPrune => "friends.prune",
            Kind::GroupsPrune => "groups.prune",
        }
    }

    pub fn parse(value: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure(pub &'static str);

pub fn backoff(attempts: i32) -> Duration {
    let exponent = u32::try_from(attempts.saturating_sub(1).clamp(0, 30)).unwrap_or(30);
    let full = Duration::from_secs(1u64 << exponent).min(BACKOFF_MAX);
    let half = full / 2;
    let span_ms = u64::try_from(full.saturating_sub(half).as_millis()).unwrap_or(0);
    let draw = u64::from_be_bytes(random_bytes::<8>()) % (span_ms + 1);
    half + Duration::from_millis(draw)
}

pub fn owner_id() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host: String = host
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        .take(OWNER_HOST_MAX)
        .collect();
    let host = if host.is_empty() {
        "core".to_owned()
    } else {
        host
    };
    format!(
        "{host}:{}:{}",
        std::process::id(),
        hex::encode(random_bytes::<4>())
    )
}

pub async fn execute(st: &AppState, kind: Kind) -> Result<(), Failure> {
    match kind {
        Kind::ViewsFlush => flush_views(st).await,
        Kind::OutboxRelay => relay_outbox(st).await,
        Kind::RetentionRun => retention(st).await,
        Kind::BlobsGc => collect_blobs(st).await,
        Kind::TrendingCompute => compute_trending(st).await,
        Kind::StatsRollup => rollup_stats(st).await,
        Kind::IntelBackfill => crate::intel::backfill(st)
            .await
            .map(|_| ())
            .map_err(|_| Failure("intel_failed")),
        Kind::DiscoverySync => social_jobs::discovery_sync(st).await,
        Kind::SocialFanout => social_jobs::fanout(st).await,
        Kind::SimilarIndex => social_jobs::similar_index(st).await,
        Kind::BestCompute => social_jobs::best_compute(st).await,
        Kind::ContestTick => social_jobs::contest_tick(st).await,
        Kind::BadgesAward => social_jobs::badges_award(st).await,
        Kind::StatsUsers => social_jobs::stats_users(st).await,
        Kind::NotifyPrune => social_jobs::notify_prune(st).await,
        Kind::SealMigrate => seal_legacy(st).await,
        Kind::MediaProcess => crate::media::jobs::process(st).await,
        Kind::MediaExpire => crate::media::jobs::expire(st).await,
        Kind::MediaQuota => crate::media::jobs::quota(st).await,
        Kind::DmPrune => crate::dm::jobs::prune(st).await,
        Kind::CrewSweep => crate::crews::jobs::sweep(st).await,
        Kind::LivePrune => crate::live::jobs::prune(st).await,
        Kind::TodayPick => social_jobs::today_pick(st).await,
        Kind::KeysRewrap => social_jobs::keys_rewrap(st).await,
        Kind::SearchReindex => social_jobs::search_reindex(st).await,
        Kind::FriendsPrune => crate::friends::jobs::prune(st).await,
        Kind::GroupsPrune => crate::groups::jobs::prune(st).await,
    }
}

async fn compute_trending(st: &AppState) -> Result<(), Failure> {
    let report = traced(st)
        .compute_trending()
        .await
        .map_err(|_| Failure("trending_failed"))?;
    metrics::gauge!("doxland_core_trending_ranked")
        .set(f64::from(u32::try_from(report.ranked).unwrap_or(u32::MAX)));
    Ok(())
}

async fn rollup_stats(st: &AppState) -> Result<(), Failure> {
    let report = traced(st)
        .rollup_stats()
        .await
        .map_err(|_| Failure("stats_failed"))?;
    tracing::debug!(days = report.days, "statistics rolled up");
    Ok(())
}

async fn flush_uniques(st: &AppState) -> Result<(), Failure> {
    let pending = st.valkey.key(trending::PENDING);
    let entries = st
        .valkey
        .drain_hash(&pending)
        .await
        .map_err(|_| Failure("valkey_unavailable"))?;
    if entries.is_empty() {
        return Ok(());
    }
    let (uniques, dropped) =
        trending::parse_pending(entries, time::OffsetDateTime::now_utc().date());
    if dropped > 0 {
        tracing::warn!(
            kind = "uniques_malformed",
            dropped,
            "malformed or stale pending unique entries dropped"
        );
    }
    if uniques.is_empty() || traced(st).add_uniques(&uniques).await.is_ok() {
        return Ok(());
    }
    let rest: Vec<(String, i64)> = uniques
        .iter()
        .map(|(id, day, n)| {
            (
                format!("{}|{}", trending::day_key(*day), id.as_str()),
                i64::from(*n),
            )
        })
        .collect();
    if st.valkey.restore_hash(&pending, &rest).await.is_err() {
        tracing::error!(
            kind = "uniques_restore",
            entries = rest.len(),
            "pending unique viewer counts lost"
        );
    }
    Err(Failure("database_unavailable"))
}

fn parse_views(entries: Vec<(String, i64)>) -> (Vec<(PasteId, i64)>, usize) {
    let mut dropped = 0;
    let mut views = Vec::with_capacity(entries.len());
    for (id, count) in entries {
        match PasteId::parse(&id) {
            Ok(id) if count > 0 => views.push((id, count)),
            _ => dropped += 1,
        }
    }
    (views, dropped)
}

pub async fn flush_views(st: &AppState) -> Result<(), Failure> {
    let counted = flush_counts(st).await;
    let tracked = flush_uniques(st).await;
    counted.and(tracked)
}

async fn flush_counts(st: &AppState) -> Result<(), Failure> {
    let pending = st.valkey.key("views:pending");
    let entries = st
        .valkey
        .drain_hash(&pending)
        .await
        .map_err(|_| Failure("valkey_unavailable"))?;
    let (views, dropped) = parse_views(entries);
    if dropped > 0 {
        tracing::warn!(
            kind = "views_malformed",
            dropped,
            "malformed pending view entries dropped"
        );
    }
    let today = time::OffsetDateTime::now_utc().date();
    for (index, chunk) in views.chunks(VIEWS_CHUNK).enumerate() {
        if traced(st).add_views(chunk, today).await.is_ok() {
            let added: i64 = chunk.iter().map(|(_, n)| *n).fold(0, i64::saturating_add);
            metrics::counter!("doxland_core_views_flushed_total")
                .increment(u64::try_from(added).unwrap_or(0));
            continue;
        }
        let rest: Vec<(String, i64)> = views[index * VIEWS_CHUNK..]
            .iter()
            .map(|(id, n)| (id.as_str().to_owned(), *n))
            .collect();
        if st.valkey.restore_hash(&pending, &rest).await.is_err() {
            metrics::counter!("doxland_core_views_lost_total")
                .increment(u64::try_from(rest.len()).unwrap_or(u64::MAX));
            tracing::error!(
                kind = "views_restore",
                pastes = rest.len(),
                "pending view counts lost"
            );
        } else {
            tracing::warn!(
                kind = "views_flush",
                pastes = rest.len(),
                "view flush failed, counts restored"
            );
        }
        return Err(Failure("database_unavailable"));
    }
    Ok(())
}

pub fn event_fields(event: &OutboxEvent) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("type", event.event_type.as_str().to_owned()),
        ("v", "1".to_owned()),
        ("paste_id", event.paste_id.as_str().to_owned()),
        ("at", timefmt::seconds(event.created_at)),
        ("outbox_id", event.id.to_string()),
        ("data", event.payload.to_string()),
    ];
    if let Some(parent) = event
        .traceparent
        .as_deref()
        .filter(|value| trace::parse_traceparent(value).is_some())
    {
        fields.push(("traceparent", parent.to_owned()));
    }
    fields
}

pub async fn relay_outbox(st: &AppState) -> Result<(), Failure> {
    for _ in 0..OUTBOX_ROUNDS {
        let events = st
            .store
            .claim_outbox(OUTBOX_BATCH)
            .await
            .map_err(|_| Failure("database_unavailable"))?;
        metrics::gauge!("doxland_core_outbox_pending")
            .set(u32::try_from(events.len()).map_or(f64::MAX, f64::from));
        if events.is_empty() {
            return Ok(());
        }
        let owned: Vec<Vec<(&'static str, String)>> = events.iter().map(event_fields).collect();
        let borrowed: Vec<Vec<(&str, &str)>> = owned
            .iter()
            .map(|fields| fields.iter().map(|(k, v)| (*k, v.as_str())).collect())
            .collect();
        st.valkey
            .publish_events(&borrowed)
            .await
            .map_err(|_| Failure("valkey_unavailable"))?;
        let ids: Vec<i64> = events.iter().map(|event| event.id).collect();
        st.store
            .mark_outbox_published(&ids)
            .await
            .map_err(|_| Failure("database_unavailable"))?;
        metrics::counter!("doxland_core_outbox_published_total")
            .increment(u64::try_from(ids.len()).unwrap_or(u64::MAX));
        if events.len() < usize::try_from(OUTBOX_BATCH).unwrap_or(usize::MAX) {
            return Ok(());
        }
    }
    again(st, Kind::OutboxRelay).await;
    Ok(())
}

async fn retention(st: &AppState) -> Result<(), Failure> {
    let report = traced(st)
        .run_retention(time::OffsetDateTime::now_utc(), doxland_intel::ENGINE)
        .await
        .map_err(|_| Failure("retention_failed"))?;
    for (step, rows) in [
        ("expire", report.expired),
        ("purge_removed", report.removed_purged),
        ("drop_tombstones", report.tombstones_deleted),
        ("creator_ips", report.creator_ips_cleared),
        ("outbox", report.outbox_deleted),
        ("reports", report.reports_deleted),
        ("flags", report.flags_deleted),
        ("views", report.view_days_deleted),
        ("idempotency_keys", report.idempotency_keys_deleted),
        ("jobs", report.jobs_deleted),
        ("comment_counts", report.comment_counts_fixed),
        ("consumed", report.consumed),
        ("uniques", report.uniques_deleted),
        ("stats", report.stats_deleted),
        ("notes", report.notes_deleted),
        ("review_tokens", report.review_tokens_cleared),
        ("intel_stale", report.intel_stale),
    ] {
        metrics::counter!("doxland_core_retention_rows_total", "step" => step).increment(rows);
    }
    if report.truncated {
        metrics::counter!("doxland_core_retention_truncated_total").increment(1);
    }
    metrics::counter!("doxland_core_pastes_deleted_total", "reason" => "expired")
        .increment(report.expired);
    metrics::counter!("doxland_core_pastes_deleted_total", "reason" => "purged")
        .increment(report.removed_purged);
    Ok(())
}

async fn seal_legacy(st: &AppState) -> Result<(), Failure> {
    let started = std::time::Instant::now();
    let mut after = None;
    while started.elapsed() < SEAL_RUN_BUDGET {
        let (report, next) = traced(st)
            .seal_legacy(after.as_ref(), SEAL_BATCH)
            .await
            .map_err(|_| Failure("seal_migrate_failed"))?;
        for (kind, value) in [
            ("pastes", report.pastes),
            ("blobs", report.blobs),
            ("revisions", report.revisions),
            ("comments", report.comments),
            ("reports", report.reports),
            ("notes", report.notes),
            ("api_keys", report.api_keys),
            ("collections", report.collections),
            ("flags", report.flags),
            ("reasons", report.reasons),
            ("unreadable", report.unreadable),
        ] {
            metrics::counter!("doxland_core_seal_migrate_total", "kind" => kind)
                .increment(u64::from(value));
        }
        match next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(())
}

async fn collect_blobs(st: &AppState) -> Result<(), Failure> {
    let report = traced(st)
        .gc_blobs(time::OffsetDateTime::now_utc())
        .await
        .map_err(|_| Failure("blob_gc_failed"))?;
    for (kind, value) in [
        ("blobs", report.blobs_deleted),
        ("orphan_files", report.orphan_files_deleted),
        ("bytes", report.bytes_freed),
        ("refcounts", report.refcounts_fixed),
    ] {
        metrics::counter!("doxland_core_blob_gc_total", "kind" => kind).increment(value);
    }
    if report.truncated {
        metrics::counter!("doxland_core_blob_gc_truncated_total").increment(1);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Rerun,
    Retry,
    Dead,
    LeaseLost,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Rerun => "rerun",
            Outcome::Retry => "retry",
            Outcome::Dead => "dead",
            Outcome::LeaseLost => "lease_lost",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Settled {
    outcome: Outcome,
    retry_in: Option<Duration>,
}

impl Settled {
    fn plain(outcome: Outcome) -> Settled {
        Settled {
            outcome,
            retry_in: None,
        }
    }
}

fn seconds_between(from: time::OffsetDateTime, to: time::OffsetDateTime) -> f64 {
    let delta = to - from;
    if delta.is_negative() {
        0.0
    } else {
        delta.as_seconds_f64()
    }
}

pub fn lease_lapses(
    held_until: tokio::time::Instant,
    now: tokio::time::Instant,
    every: Duration,
) -> bool {
    now + every >= held_until
}

async fn heartbeat(st: &AppState, owner: &str, job: &ClaimedJob) {
    let every = (job.lease / 3).max(Duration::from_millis(250));
    let mut held_until = tokio::time::Instant::now() + job.lease;
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let asked = tokio::time::Instant::now();
        let extended =
            tokio::time::timeout_at(held_until, st.store.heartbeat_job(job.id, owner, job.lease))
                .await;
        match extended {
            Ok(Ok(true)) => held_until = asked + job.lease,
            Ok(Ok(false)) => return,
            Ok(Err(_)) | Err(_) => {
                metrics::counter!("doxland_core_job_heartbeat_errors_total").increment(1);
                if lease_lapses(held_until, tokio::time::Instant::now(), every) {
                    tracing::warn!(
                        kind = "job_heartbeat",
                        job = job.kind.as_str(),
                        "job lease could not be extended before it lapses"
                    );
                    return;
                }
            }
        }
    }
}

async fn settle(
    st: &AppState,
    owner: &str,
    job: &ClaimedJob,
    result: Result<(), Failure>,
) -> Settled {
    match result {
        Ok(()) => match st.store.complete_job(job.id, owner).await {
            Ok(Completion::Done) => Settled::plain(Outcome::Done),
            Ok(Completion::Requeued) => Settled::plain(Outcome::Rerun),
            Ok(Completion::LeaseLost) => Settled::plain(Outcome::LeaseLost),
            Err(_) => {
                tracing::warn!(
                    kind = "job_complete",
                    job = job.kind.as_str(),
                    "job completion not recorded"
                );
                Settled::plain(Outcome::LeaseLost)
            }
        },
        Err(Failure(code)) => {
            let delay = backoff(job.attempts);
            match st.store.fail_job(job.id, owner, code, delay).await {
                Ok(Some(JobState::Dead)) => {
                    tracing::error!(
                        kind = "job_dead",
                        job = job.kind.as_str(),
                        code,
                        attempts = job.attempts,
                        "job moved to the dead letters"
                    );
                    Settled::plain(Outcome::Dead)
                }
                Ok(Some(_)) => {
                    tracing::warn!(
                        kind = "job_retry",
                        job = job.kind.as_str(),
                        code,
                        attempts = job.attempts,
                        "job failed, retry scheduled"
                    );
                    Settled {
                        outcome: Outcome::Retry,
                        retry_in: Some(delay),
                    }
                }
                Ok(None) => Settled::plain(Outcome::LeaseLost),
                Err(_) => {
                    tracing::warn!(
                        kind = "job_fail",
                        job = job.kind.as_str(),
                        code,
                        "job failure not recorded"
                    );
                    Settled::plain(Outcome::LeaseLost)
                }
            }
        }
    }
}

pub fn job_budget(job: &ClaimedJob) -> Duration {
    let left = job.lease_until - time::OffsetDateTime::now_utc();
    Duration::try_from(left)
        .unwrap_or(Duration::ZERO)
        .clamp(Duration::from_secs(1), JOB_BUDGET)
}

pub async fn run_claimed(st: &AppState, owner: &str, job: ClaimedJob) -> Outcome {
    run_job(st, owner, job).await.outcome
}

async fn run_job(st: &AppState, owner: &str, job: ClaimedJob) -> Settled {
    let started = Instant::now();
    let wall = SystemTime::now();
    let kind_label = Kind::parse(&job.kind).map_or("unknown", Kind::as_str);
    metrics::histogram!("doxland_core_job_lag_seconds", "kind" => kind_label)
        .record(seconds_between(job.run_at, job.claimed_at));
    let context = SpanContext::root(trace::sample(trace::ratio()));
    let span = tracing::info_span!(
        "job",
        job = kind_label,
        job_id = job.id,
        trace_id = %context.trace_id.to_hex(),
        span_id = %context.span_id.to_hex()
    );
    let work = async {
        let result = match Kind::parse(&job.kind) {
            Some(kind) => {
                tokio::select! {
                    result = Box::pin(execute(st, kind)) => result,
                    () = heartbeat(st, owner, &job) => {
                        tracing::warn!(kind = "job_lease_lost", "job lease lost, run cancelled");
                        return Settled::plain(Outcome::LeaseLost);
                    }
                }
            }
            None => Err(Failure("unknown_kind")),
        };
        settle(st, owner, &job, result).await
    };
    let settled = scope::enter(Scope::background(job_budget(&job), context.clone()), work)
        .instrument(span)
        .await;
    let outcome = settled.outcome;
    let elapsed = started.elapsed();
    metrics::counter!("doxland_core_jobs_total", "kind" => kind_label, "result" => outcome.as_str())
        .increment(1);
    metrics::histogram!("doxland_core_job_duration_seconds", "kind" => kind_label)
        .record(elapsed.as_secs_f64());
    if !context.sampled {
        return settled;
    }
    trace::record(FinishedSpan {
        context,
        name: format!("job {kind_label}"),
        kind: SpanKind::Internal,
        start_unix_nanos: trace::unix_nanos(wall),
        end_unix_nanos: trace::unix_nanos(SystemTime::now()),
        attributes: vec![("doxland.job", AttrValue::Str(kind_label))],
        error: matches!(outcome, Outcome::Dead | Outcome::Retry),
    });
    settled
}

pub async fn again(st: &AppState, kind: Kind) {
    if st.store.wake_job(kind.as_str()).await.is_err() {
        metrics::counter!("doxland_core_job_wake_errors_total").increment(1);
        tracing::warn!(
            kind = "job_wake",
            job = kind.as_str(),
            "a job with work left could not queue its next run"
        );
    }
}

#[derive(Debug)]
pub struct Signals {
    work: Notify,
    wakes: Notify,
    pending: Mutex<BTreeSet<Kind>>,
    due: Mutex<Option<tokio::time::Instant>>,
    dirty: AtomicBool,
    gauged: Mutex<Option<Instant>>,
}

impl Default for Signals {
    fn default() -> Signals {
        Signals::new()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Signals {
    pub fn new() -> Signals {
        Signals {
            work: Notify::new(),
            wakes: Notify::new(),
            pending: Mutex::new(BTreeSet::new()),
            due: Mutex::new(None),
            dirty: AtomicBool::new(true),
            gauged: Mutex::new(None),
        }
    }

    pub fn claim(&self) {
        self.work.notify_one();
    }

    pub fn changed(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub fn wake(&self, kind: Kind) {
        locked(&self.pending).insert(kind);
        self.wakes.notify_one();
    }

    fn take_wakes(&self) -> Vec<Kind> {
        std::mem::take(&mut *locked(&self.pending))
            .into_iter()
            .collect()
    }

    pub fn retry_at(&self, at: tokio::time::Instant) {
        let mut due = locked(&self.due);
        *due = Some(due.map_or(at, |current| current.min(at)));
    }

    pub fn next_due(&self, now: tokio::time::Instant) -> Option<tokio::time::Instant> {
        let mut due = locked(&self.due);
        match *due {
            Some(at) if at <= now => {
                *due = None;
                Some(now)
            }
            other => other,
        }
    }

    pub fn gauges_due(&self, now: Instant) -> bool {
        let mut gauged = locked(&self.gauged);
        if gauged.is_some_and(|at| now.duration_since(at) < GAUGES_EVERY) {
            return false;
        }
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return false;
        }
        *gauged = Some(now);
        true
    }
}

fn stopping(shutdown: &watch::Receiver<bool>) -> bool {
    *shutdown.borrow()
}

async fn wait_or_stop(shutdown: &mut watch::Receiver<bool>, pause: Duration) -> bool {
    if stopping(shutdown) {
        return true;
    }
    tokio::select! {
        () = tokio::time::sleep(pause) => false,
        changed = shutdown.changed() => changed.is_err() || stopping(shutdown),
    }
}

fn woken(source: &'static str) {
    metrics::counter!("doxland_core_job_wakeups_total", "source" => source).increment(1);
}

async fn wait_for_work(signals: &Signals, shutdown: &mut watch::Receiver<bool>) -> bool {
    if stopping(shutdown) {
        return true;
    }
    let now = tokio::time::Instant::now();
    let fallback = now + FALLBACK_POLL;
    let (until, source) = match signals.next_due(now) {
        Some(at) if at <= now => {
            woken("retry");
            return false;
        }
        Some(at) if at < fallback => (at, "retry"),
        _ => (fallback, "fallback"),
    };
    tokio::select! {
        () = signals.work.notified() => {
            woken("notify");
            false
        }
        () = tokio::time::sleep_until(until) => {
            woken(source);
            false
        }
        changed = shutdown.changed() => changed.is_err() || stopping(shutdown),
    }
}

async fn work_loop(
    st: AppState,
    owner: Arc<str>,
    signals: Arc<Signals>,
    mut shutdown: watch::Receiver<bool>,
) {
    let permits = Arc::new(Semaphore::new(MAX_RUNNING));
    let mut running: JoinSet<()> = JoinSet::new();
    loop {
        while running.try_join_next().is_some() {}
        if stopping(&shutdown) {
            break;
        }
        let permit = tokio::select! {
            permit = Arc::clone(&permits).acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
            changed = shutdown.changed() => {
                if changed.is_err() || stopping(&shutdown) {
                    break;
                }
                continue;
            }
        };
        match st.store.claim_job(&owner, DEFAULT_LEASE).await {
            Ok(Some(job)) => {
                signals.changed();
                let st = st.clone();
                let owner = Arc::clone(&owner);
                let signals = Arc::clone(&signals);
                running.spawn(async move {
                    let settled = run_job(&st, &owner, job).await;
                    drop(permit);
                    match settled {
                        Settled {
                            outcome: Outcome::Rerun,
                            ..
                        } => {
                            woken("rerun");
                            signals.claim();
                        }
                        Settled {
                            retry_in: Some(delay),
                            ..
                        } => signals.retry_at(tokio::time::Instant::now() + delay),
                        Settled { .. } => {}
                    }
                });
            }
            Ok(None) => {
                drop(permit);
                if wait_for_work(&signals, &mut shutdown).await {
                    break;
                }
            }
            Err(_) => {
                drop(permit);
                metrics::counter!("doxland_core_job_claim_errors_total").increment(1);
                if wait_or_stop(&mut shutdown, CLAIM_RETRY).await {
                    break;
                }
            }
        }
    }
    let grace = tokio::time::timeout(STOP_GRACE, async {
        while running.join_next().await.is_some() {}
    })
    .await;
    if grace.is_err() {
        tracing::warn!(
            kind = "job_shutdown",
            running = running.len(),
            "jobs still running at shutdown, leases left to expire"
        );
        running.abort_all();
    }
}

async fn every<F, Fut>(period: Duration, mut shutdown: watch::Receiver<bool>, mut tick: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = ticker.tick() => tick().await,
            changed = shutdown.changed() => {
                if changed.is_err() || stopping(&shutdown) {
                    break;
                }
            }
        }
    }
}

pub fn schedule_wait(
    next_due: Option<time::OffsetDateTime>,
    now: time::OffsetDateTime,
) -> Duration {
    next_due
        .map_or(SCHEDULE_WAIT_MAX, |at| {
            Duration::try_from(at - now)
                .unwrap_or(Duration::ZERO)
                .saturating_add(SCHEDULE_SLACK)
        })
        .clamp(SCHEDULE_WAIT_MIN, SCHEDULE_WAIT_MAX)
}

pub async fn schedule_tick(st: &AppState) -> Option<ScheduleTick> {
    let Ok(tick) = st.store.claim_due_schedules().await else {
        metrics::counter!("doxland_core_job_schedule_errors_total").increment(1);
        return None;
    };
    for kind in &tick.kinds {
        let label = Kind::parse(kind).map_or("unknown", Kind::as_str);
        metrics::counter!("doxland_core_jobs_scheduled_total", "kind" => label).increment(1);
    }
    Some(tick)
}

async fn schedule_loop(st: AppState, signals: Arc<Signals>, mut shutdown: watch::Receiver<bool>) {
    let mut next_tick = tokio::time::Instant::now();
    let mut next_reap = next_tick;
    loop {
        if stopping(&shutdown) {
            break;
        }
        if tokio::time::Instant::now() >= next_tick {
            let wait = match schedule_tick(&st).await {
                Some(tick) => {
                    if !tick.kinds.is_empty() {
                        signals.changed();
                        signals.claim();
                    }
                    schedule_wait(tick.next_due, time::OffsetDateTime::now_utc())
                }
                None => SCHEDULE_RETRY,
            };
            next_tick = tokio::time::Instant::now() + wait;
        }
        if tokio::time::Instant::now() >= next_reap {
            if reap(&st).await {
                signals.changed();
                signals.claim();
            }
            next_reap = tokio::time::Instant::now() + REAP_EVERY;
        }
        let until = next_tick.min(next_reap);
        let pause = until.saturating_duration_since(tokio::time::Instant::now());
        if wait_or_stop(&mut shutdown, pause).await {
            break;
        }
    }
}

pub async fn reap(st: &AppState) -> bool {
    let Ok(report) = st.store.reap_jobs().await else {
        metrics::counter!("doxland_core_job_reap_errors_total").increment(1);
        return false;
    };
    metrics::counter!("doxland_core_jobs_reaped_total", "result" => "requeued")
        .increment(report.requeued);
    metrics::counter!("doxland_core_jobs_reaped_total", "result" => "dead").increment(report.dead);
    if report.requeued + report.dead > 0 {
        tracing::warn!(
            kind = "job_reaped",
            requeued = report.requeued,
            dead = report.dead,
            "expired job leases reaped"
        );
    }
    report.requeued + report.dead > 0
}

async fn listen_loop(st: AppState, signals: Arc<Signals>, mut shutdown: watch::Receiver<bool>) {
    let mut pause = LISTEN_RETRY_MIN;
    loop {
        let connected = tokio::select! {
            connected = st.store.job_listener() => connected,
            changed = shutdown.changed() => {
                if changed.is_err() || stopping(&shutdown) {
                    return;
                }
                continue;
            }
        };
        match connected {
            Ok(mut listener) => {
                pause = LISTEN_RETRY_MIN;
                signals.claim();
                loop {
                    let signal = tokio::select! {
                        signal = listener.next() => signal,
                        changed = shutdown.changed() => {
                            if changed.is_err() || stopping(&shutdown) {
                                return;
                            }
                            continue;
                        }
                    };
                    match signal {
                        Ok(JobSignal::Claim) => signals.claim(),
                        Ok(JobSignal::Wake(kind)) => match Kind::parse(&kind) {
                            Some(kind) => signals.wake(kind),
                            None => metrics::counter!(
                                "doxland_core_job_listener_total",
                                "event" => "unknown_kind"
                            )
                            .increment(1),
                        },
                        Ok(JobSignal::Reconnected) => {
                            metrics::counter!(
                                "doxland_core_job_listener_total",
                                "event" => "reconnected"
                            )
                            .increment(1);
                            signals.claim();
                        }
                        Err(_) => break,
                    }
                }
                metrics::counter!("doxland_core_job_listener_total", "event" => "lost")
                    .increment(1);
            }
            Err(_) => {
                metrics::counter!("doxland_core_job_listener_total", "event" => "connect_failed")
                    .increment(1);
            }
        }
        tracing::warn!(
            kind = "job_listener",
            "job wakeups lost their database listener, polling until it is back"
        );
        if wait_or_stop(&mut shutdown, pause).await {
            return;
        }
        pause = (pause * 2).min(LISTEN_RETRY_MAX);
    }
}

async fn wake_loop(st: AppState, signals: Arc<Signals>, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            () = signals.wakes.notified() => {}
            changed = shutdown.changed() => {
                if changed.is_err() || stopping(&shutdown) {
                    return;
                }
                continue;
            }
        }
        for kind in signals.take_wakes() {
            match st.store.wake_job(kind.as_str()).await {
                Ok(Wake::Queued) => signals.claim(),
                Ok(Wake::Rerun | Wake::Pending) => {}
                Err(_) => {
                    metrics::counter!("doxland_core_job_wake_errors_total").increment(1);
                }
            }
        }
    }
}

pub async fn refresh_gauges(st: &AppState) {
    let Ok(counts) = st.store.job_counts().await else {
        return;
    };
    let mut table: BTreeMap<(&'static str, &'static str), i64> = BTreeMap::new();
    for kind in Kind::ALL {
        for state in JobState::ALL {
            table.insert((kind.as_str(), state.as_str()), 0);
        }
    }
    for count in counts {
        let kind = Kind::parse(&count.kind).map_or("unknown", Kind::as_str);
        *table.entry((kind, count.state.as_str())).or_default() += count.count;
    }
    for ((kind, state), count) in table {
        metrics::gauge!("doxland_core_jobs", "kind" => kind, "state" => state)
            .set(u32::try_from(count.max(0)).map_or(f64::MAX, f64::from));
    }
}

pub async fn refresh_gauges_when_changed(st: &AppState, signals: &Signals) -> bool {
    if !signals.gauges_due(Instant::now()) {
        return false;
    }
    refresh_gauges(st).await;
    true
}

fn upkeep(st: &AppState) {
    let pool = st.store.pool_stats();
    metrics::gauge!("doxland_core_db_pool_connections", "state" => "idle")
        .set(f64::from(pool.idle));
    metrics::gauge!("doxland_core_db_pool_connections", "state" => "active")
        .set(f64::from(pool.size.saturating_sub(pool.idle)));
    st.cache.report();
    telemetry::upkeep();
}

pub fn spawn(st: &AppState, shutdown: &watch::Receiver<bool>) -> Vec<JoinHandle<()>> {
    let owner: Arc<str> = Arc::from(owner_id());
    let signals = Arc::new(Signals::new());
    tracing::info!(kind = "job_runner", "job runner started");
    let scheduler = tokio::spawn(schedule_loop(
        st.clone(),
        Arc::clone(&signals),
        shutdown.clone(),
    ));
    let listener = tokio::spawn(listen_loop(
        st.clone(),
        Arc::clone(&signals),
        shutdown.clone(),
    ));
    let waker = tokio::spawn(wake_loop(
        st.clone(),
        Arc::clone(&signals),
        shutdown.clone(),
    ));
    let gauges = {
        let st = st.clone();
        let signals = Arc::clone(&signals);
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            every(UPKEEP_EVERY, shutdown, || async {
                refresh_gauges_when_changed(&st, &signals).await;
            })
            .await;
        })
    };
    let upkeeper = {
        let st = st.clone();
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            every(UPKEEP_EVERY, shutdown, || {
                upkeep(&st);
                std::future::ready(())
            })
            .await;
        })
    };
    let workers = tokio::spawn(work_loop(st.clone(), owner, signals, shutdown.clone()));
    vec![scheduler, listener, waker, gauges, upkeeper, workers]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_and_match_the_schedule_rows() {
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
            let name = kind.as_str();
            assert!(
                name.len() <= 48 && name.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            );
        }
        assert_eq!(Kind::parse("views"), None);
    }

    #[test]
    fn backoff_uses_equal_jitter_and_a_ten_minute_cap() {
        for attempts in [1, 2, 3, 8] {
            let full = Duration::from_secs(1 << (attempts - 1));
            for _ in 0..200 {
                let delay = backoff(attempts);
                assert!(delay >= full / 2 && delay <= full, "{attempts} {delay:?}");
            }
        }
        for attempts in [11, 12, 50, i32::MAX] {
            let delay = backoff(attempts);
            assert!(
                delay >= BACKOFF_MAX / 2 && delay <= BACKOFF_MAX,
                "{attempts}"
            );
        }
        for attempts in [0, -5, i32::MIN] {
            let delay = backoff(attempts);
            assert!(delay >= Duration::from_millis(500) && delay <= Duration::from_secs(1));
        }
    }

    #[test]
    fn owners_fit_the_lease_column() {
        let owner = owner_id();
        assert!(!owner.is_empty() && owner.len() <= 64, "{owner}");
        assert_eq!(owner.split(':').count(), 3);
        assert_ne!(owner, owner_id());
    }

    #[test]
    fn malformed_view_entries_are_dropped() {
        let (views, dropped) = parse_views(vec![
            ("Ab3dE5gH9jK1".to_owned(), 3),
            ("not an id".to_owned(), 2),
            ("Ab3dE5gH9jK2".to_owned(), 0),
            ("Ab3dE5gH9jK3".to_owned(), -4),
        ]);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].1, 3);
        assert_eq!(dropped, 3);
    }

    #[test]
    fn stream_fields_carry_only_valid_traceparents() {
        let mut event = OutboxEvent {
            id: 7,
            event_type: doxland_store::EventType::PasteUpdated,
            paste_id: PasteId::parse("Ab3dE5gH9jK1").unwrap(),
            payload: serde_json::json!({"status": "hidden"}),
            created_at: time::macros::datetime!(2026-10-31 09:00:00 UTC),
            traceparent: Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned()),
        };
        let fields = event_fields(&event);
        let names: Vec<&str> = fields.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "type",
                "v",
                "paste_id",
                "at",
                "outbox_id",
                "data",
                "traceparent"
            ]
        );
        assert_eq!(fields[3].1, "2026-10-31T09:00:00Z");
        event.traceparent = Some("garbage".to_owned());
        assert_eq!(event_fields(&event).len(), 6);
        event.traceparent = None;
        assert_eq!(event_fields(&event).len(), 6);
    }

    #[test]
    fn lag_is_never_negative() {
        let at = time::macros::datetime!(2026-10-31 09:00:00 UTC);
        assert!(seconds_between(at, at - time::Duration::seconds(5)).abs() < f64::EPSILON);
        assert!((seconds_between(at, at + time::Duration::seconds(2)) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_lease_lapses_when_the_next_heartbeat_would_come_too_late() {
        let start = tokio::time::Instant::now();
        let lease = Duration::from_secs(6);
        let every = lease / 3;
        let held_until = start + lease;
        assert!(!lease_lapses(held_until, start + every, every));
        assert!(lease_lapses(held_until, start + every * 2, every));
        assert!(lease_lapses(held_until, start + lease, every));
        assert!(lease_lapses(held_until, start + lease * 2, every));
    }
}
