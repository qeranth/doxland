use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Duration;

use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};

const DURATION_BUCKETS: [f64; 13] = [
    0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

static HANDLE: OnceLock<Option<PrometheusHandle>> = OnceLock::new();

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Phases {
    pub db: Duration,
    pub valkey: Duration,
    pub keyd: Duration,
}

impl Phases {
    pub fn render(&self, total: Duration) -> Duration {
        total
            .saturating_sub(self.db)
            .saturating_sub(self.valkey)
            .saturating_sub(self.keyd)
    }
}

#[derive(Debug, Default)]
struct Spent {
    valkey: Cell<u64>,
    keyd: Cell<u64>,
}

tokio::task_local! {
    static SPENT: Spent;
}

fn nanos(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
}

pub async fn phased<F: Future>(work: F) -> (F::Output, Phases) {
    SPENT
        .scope(Spent::default(), async move {
            let (out, db) = doxland_store::phases::measured(work).await;
            let (valkey, keyd) = SPENT
                .try_with(|spent| (spent.valkey.get(), spent.keyd.get()))
                .unwrap_or((0, 0));
            (
                out,
                Phases {
                    db,
                    valkey: Duration::from_nanos(valkey),
                    keyd: Duration::from_nanos(keyd),
                },
            )
        })
        .await
}

pub fn spent_valkey(elapsed: Duration) {
    let _ = SPENT.try_with(|spent| {
        spent
            .valkey
            .set(spent.valkey.get().saturating_add(nanos(elapsed)));
    });
}

pub fn spent_keyd(elapsed: Duration) {
    let _ = SPENT.try_with(|spent| {
        spent
            .keyd
            .set(spent.keyd.get().saturating_add(nanos(elapsed)));
    });
}

pub fn record_phases(listener: &'static str, total: Duration, phases: &Phases) {
    for (phase, spent) in [
        ("db", phases.db),
        ("valkey", phases.valkey),
        ("keyd", phases.keyd),
        ("render", phases.render(total)),
    ] {
        metrics::histogram!(
            "doxland_core_request_phase_seconds",
            "listener" => listener,
            "phase" => phase
        )
        .record(spent.as_secs_f64());
    }
}

pub fn install() -> Option<&'static PrometheusHandle> {
    HANDLE
        .get_or_init(|| {
            let handle = PrometheusBuilder::new()
                .set_buckets_for_metric(Matcher::Suffix("_seconds".to_owned()), &DURATION_BUCKETS)
                .ok()?
                .install_recorder()
                .ok()?;
            describe();
            Some(handle)
        })
        .as_ref()
}

const COUNTERS: &[(&str, &str)] = &[
    (
        "doxland_core_http_requests_total",
        "HTTP requests by listener, route, method and status",
    ),
    ("doxland_core_pastes_created_total", "Pastes created"),
    (
        "doxland_core_pastes_deleted_total",
        "Pastes deleted by reason",
    ),
    (
        "doxland_core_pow_verifications_total",
        "Proof-of-work verifications by result",
    ),
    (
        "doxland_core_hmac_failures_total",
        "Rejected internal request signatures by reason",
    ),
    (
        "doxland_core_rate_limited_total",
        "Requests refused by a rate limit class",
    ),
    (
        "doxland_core_highlight_fallbacks_total",
        "Highlighting fallbacks to plain text by reason",
    ),
    (
        "doxland_core_outbox_published_total",
        "Outbox rows published to the event stream",
    ),
    (
        "doxland_core_retention_rows_total",
        "Rows changed by the retention job by step",
    ),
    (
        "doxland_core_retention_truncated_total",
        "Retention runs that stopped at their batch limit",
    ),
    (
        "doxland_core_blob_gc_total",
        "Blob garbage collection results by kind",
    ),
    (
        "doxland_core_blob_gc_truncated_total",
        "Blob collections that stopped at their batch limit",
    ),
    (
        "doxland_core_valkey_errors_total",
        "Valkey errors by operation",
    ),
    (
        "doxland_core_valkey_skipped_total",
        "Valkey commands skipped while it was marked down",
    ),
    (
        "doxland_core_cache_requests_total",
        "Hot-read cache lookups by tier and result",
    ),
    (
        "doxland_core_cache_invalidations_total",
        "Meta tier invalidations by reason",
    ),
    (
        "doxland_core_jobs_total",
        "Finished job runs by kind and result",
    ),
    (
        "doxland_core_jobs_scheduled_total",
        "Periodic jobs enqueued by the scheduler",
    ),
    (
        "doxland_core_jobs_reaped_total",
        "Expired job leases reaped by result",
    ),
    (
        "doxland_core_job_retries_total",
        "Dead jobs queued again by an admin",
    ),
    (
        "doxland_core_job_claim_errors_total",
        "Job claims that failed",
    ),
    (
        "doxland_core_job_heartbeat_errors_total",
        "Job lease heartbeats that failed",
    ),
    (
        "doxland_core_job_schedule_errors_total",
        "Schedule ticks that failed",
    ),
    (
        "doxland_core_keyd_probes_total",
        "Key service status probes by source: interval (every 10 s) or refusal",
    ),
    (
        "doxland_core_crew_rotations_total",
        "Accepted crew key rotations by the member view they were built on: current or earlier",
    ),
    (
        "doxland_core_job_wakeups_total",
        "Job runner wakeups by source: notify, rerun, retry or fallback",
    ),
    (
        "doxland_core_job_wake_errors_total",
        "Job wake requests that could not be written",
    ),
    (
        "doxland_core_job_listener_total",
        "Job listener events: reconnected, lost, connect_failed, unknown_kind",
    ),
    (
        "doxland_core_job_reap_errors_total",
        "Reaper runs that failed",
    ),
    (
        "doxland_core_views_dropped_total",
        "Views not counted because Valkey was unavailable",
    ),
    (
        "doxland_core_views_flushed_total",
        "Views written to PostgreSQL",
    ),
    (
        "doxland_core_views_lost_total",
        "Pending view entries lost after a failed flush and restore",
    ),
    (
        "doxland_core_trace_spans_dropped_total",
        "Sampled spans dropped by the exporter queue or a failed export",
    ),
    (
        "doxland_core_trace_spans_exported_total",
        "Spans exported over OTLP",
    ),
    (
        "doxland_core_idempotency_total",
        "Idempotent creates by result",
    ),
    (
        "doxland_core_conditional_total",
        "Conditional and partial read answers by route and result",
    ),
    (
        "doxland_core_raw_responses_total",
        "Raw bodies sent by content coding",
    ),
    (
        "doxland_core_compression_total",
        "gzip compressions of JSON and raw bodies by result",
    ),
    (
        "doxland_core_rate_limit_fallback_total",
        "Rate limit decisions made in process while Valkey was down",
    ),
    (
        "doxland_core_rate_limit_unavailable_total",
        "Writes refused because no rate limit decision was possible",
    ),
    (
        "doxland_core_nonce_fallback_total",
        "Internal nonces checked in process while Valkey was down",
    ),
    (
        "doxland_core_degraded_refusals_total",
        "Writes refused while Valkey was marked down",
    ),
    (
        "doxland_core_db_refusals_total",
        "Requests refused at once while the database was marked down",
    ),
    (
        "doxland_core_db_probes_total",
        "Direct database reachability probes by result",
    ),
    (
        "doxland_core_deadline_expired_total",
        "Requests whose deadline had passed on arrival",
    ),
    (
        "doxland_core_upload_permit_refused_total",
        "Paste uploads refused for want of an upload permit",
    ),
    (
        "doxland_core_delete_token_failures_total",
        "Wrong delete tokens",
    ),
    (
        "doxland_core_blocked_creates_total",
        "Creates refused by the exact blocklist",
    ),
    (
        "doxland_core_moderation_actions_total",
        "Paste moderation actions by action",
    ),
    ("doxland_core_search_total", "Searches by mode"),
    (
        "doxland_core_search_snippets_skipped_total",
        "Search results sent without a snippet",
    ),
    (
        "doxland_core_connections_refused_total",
        "Connections refused at the per-listener cap",
    ),
    (
        "doxland_core_accept_errors_total",
        "Failed accepts by listener",
    ),
    (
        "doxland_core_log_write_errors_total",
        "Log lines that could not be written",
    ),
    (
        "doxland_core_pow_challenges_total",
        "Proof-of-work challenges issued by scope",
    ),
    ("doxland_core_revisions_total", "Paste edits by result"),
    (
        "doxland_core_revisions_removed_total",
        "Revisions removed by remover",
    ),
    ("doxland_core_diff_total", "Diffs served by mode"),
    (
        "doxland_core_diff_refused_total",
        "Diffs refused because no diff slot was free",
    ),
    ("doxland_core_detect_total", "Syntax detections by source"),
    (
        "doxland_core_consumed_total",
        "Ephemeral paste consumptions by kind and result",
    ),
    (
        "doxland_core_view_grants_total",
        "Presented view grants by result",
    ),
    ("doxland_core_forks_total", "Forks created"),
    (
        "doxland_core_collections_total",
        "Collection operations by operation",
    ),
    (
        "doxland_core_bookmarks_total",
        "Bookmark operations by operation",
    ),
    (
        "doxland_core_trending_tracked_total",
        "Trending unique-viewer tracking by result",
    ),
    ("doxland_core_appeals_total", "Appeals by result"),
    (
        "doxland_core_bulk_targets_total",
        "Bulk moderation targets by action and outcome",
    ),
    (
        "doxland_core_account_erase_total",
        "Account erase steps by result",
    ),
    (
        "doxland_core_store_deadline_total",
        "Store calls cut by the request deadline",
    ),
    (
        "doxland_core_intel_total",
        "Content engine runs by source and result",
    ),
    (
        "doxland_core_intel_degraded_total",
        "Degraded content engine results by reason",
    ),
    (
        "doxland_core_intel_cache_total",
        "Document cache lookups by result",
    ),
    (
        "doxland_core_intel_kinds_total",
        "Kinds assigned on create, edit and backfill",
    ),
    (
        "doxland_core_intel_backfill_total",
        "Intel backfill outcomes per paste by result",
    ),
    (
        "doxland_core_rank_pushes_total",
        "Rank pushes from pay by result (applied or stale)",
    ),
    (
        "doxland_core_rank_cache_total",
        "Rank cache lookups by result",
    ),
    (
        "doxland_core_channel_feed_rows_total",
        "Channel feed rows written by cause",
    ),
    (
        "doxland_core_channel_facts_total",
        "Announcement facts served",
    ),
    (
        "doxland_core_verdicts_total",
        "Scanner verdicts stored by outcome",
    ),
    (
        "doxland_core_profile_writes_total",
        "Bio and pin writes by kind and result",
    ),
    (
        "doxland_core_tier_refusals_total",
        "Writes refused by a tier limit by rule",
    ),
];

const GAUGES: &[(&str, &str)] = &[
    (
        "doxland_core_outbox_pending",
        "Outbox rows claimed in the last relay batch",
    ),
    (
        "doxland_core_db_pool_connections",
        "Database pool connections by state",
    ),
    (
        "doxland_core_valkey_up",
        "1 while Valkey answers, 0 while it is marked down",
    ),
    (
        "doxland_core_db_up",
        "1 while the database is reachable, 0 while it is marked down",
    ),
    (
        "doxland_core_cache_entries",
        "Hot-read cache entries by tier",
    ),
    (
        "doxland_core_cache_weight_bytes",
        "Hot-read cache weight in bytes by tier",
    ),
    (
        "doxland_core_jobs",
        "Jobs by kind and state, refreshed at most every 30 s while jobs change",
    ),
    ("doxland_core_ready", "Readiness check results by check"),
    (
        "doxland_core_open_connections",
        "Open connections by listener",
    ),
    (
        "doxland_core_trending_ranked",
        "Pastes in the current trending snapshot",
    ),
    (
        "doxland_core_intel_backlog",
        "Pastes waiting for the intel backfill, capped at 100000",
    ),
];

const HISTOGRAMS: &[(&str, &str)] = &[
    (
        "doxland_core_request_phase_seconds",
        "Time a request spent per phase: db (store calls, including the key unwraps they make), valkey, keyd and render (the rest)",
    ),
    (
        "doxland_core_http_request_duration_seconds",
        "HTTP request duration",
    ),
    ("doxland_core_highlight_seconds", "Highlighting duration"),
    (
        "doxland_core_job_duration_seconds",
        "Job run duration by kind",
    ),
    (
        "doxland_core_job_lag_seconds",
        "Job claim time minus run_at by kind",
    ),
    (
        "doxland_core_upload_permit_wait_seconds",
        "Time spent waiting for an upload permit",
    ),
    ("doxland_core_diff_seconds", "Diff computation duration"),
    ("doxland_core_detect_seconds", "Syntax detection duration"),
    (
        "doxland_core_intel_seconds",
        "Content engine duration by phase",
    ),
];

fn describe() {
    for (name, help) in COUNTERS {
        metrics::describe_counter!(*name, *help);
    }
    for (name, help) in GAUGES {
        metrics::describe_gauge!(*name, *help);
    }
    for (name, help) in HISTOGRAMS {
        metrics::describe_histogram!(*name, *help);
    }
}

pub fn render() -> String {
    install().map(PrometheusHandle::render).unwrap_or_default()
}

pub fn upkeep() {
    if let Some(handle) = install() {
        handle.run_upkeep();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn phases_split_a_request_and_never_leak_between_tasks() {
        spent_valkey(Duration::from_secs(1));
        let ((), phases) = phased(async {
            spent_valkey(Duration::from_millis(4));
            spent_keyd(Duration::from_millis(2));
            spent_valkey(Duration::from_millis(1));
        })
        .await;
        assert_eq!(
            phases,
            Phases {
                db: Duration::ZERO,
                valkey: Duration::from_millis(5),
                keyd: Duration::from_millis(2),
            }
        );
        assert_eq!(
            phases.render(Duration::from_millis(20)),
            Duration::from_millis(13)
        );
        assert_eq!(phases.render(Duration::from_millis(3)), Duration::ZERO);
        let ((), other) = phased(async {}).await;
        assert_eq!(other, Phases::default());
    }

    #[test]
    fn every_described_metric_is_unique_and_namespaced() {
        let mut names: Vec<&str> = COUNTERS
            .iter()
            .chain(GAUGES)
            .chain(HISTOGRAMS)
            .map(|(name, _)| *name)
            .collect();
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total);
        for name in names {
            assert!(name.starts_with("doxland_core_"), "{name}");
        }
        assert!(COUNTERS.iter().all(|(name, _)| name.ends_with("_total")));
        assert!(
            HISTOGRAMS
                .iter()
                .all(|(name, _)| name.ends_with("_seconds"))
        );
    }
}
