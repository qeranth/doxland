use std::collections::HashSet;
use std::time::{Duration as StdDuration, Instant, SystemTime};

use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::Store;
use crate::blob::{self, Storage};
use crate::counters;
use crate::db::{self, BLOB_FILE_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::pastes::tombstone;
use crate::types::{
    BlobGcReport, BlobHash, CREATOR_IP_RETENTION, FEED_RETENTION, GRACE_WINDOW, InvalidValue,
    REMOVED_RETENTION, RetentionReport, TOMBSTONE_RETENTION, TombstoneReason, VERDICT_RETENTION,
};

const BATCH: i64 = 500;
const OUTBOX_RETENTION: Duration = Duration::days(1);
const RESOLVED_RETENTION: Duration = Duration::days(365);
const VIEW_DAYS_RETENTION: Duration = Duration::days(400);
const UNIQUES_RETENTION: Duration = Duration::days(30);
const DAILY_STATS_RETENTION: Duration = Duration::days(400);
const DELETED_NOTE_RETENTION: Duration = Duration::days(30);
const REVIEW_TOKEN_RETENTION: Duration = Duration::days(30);
const DONE_JOB_RETENTION: Duration = Duration::hours(1);
const DEAD_JOB_RETENTION: Duration = Duration::days(30);
const BLOB_GRACE: Duration = Duration::hours(1);
const ORPHAN_FILE_AGE: StdDuration = StdDuration::from_hours(24);
const STALE_TMP_AGE: StdDuration = StdDuration::from_hours(1);
const SWEEP_LOOKUP_CHUNK: usize = 1000;
pub(crate) const RETENTION_BUDGET: StdDuration = StdDuration::from_secs(40);
pub(crate) const GC_BUDGET: StdDuration = StdDuration::from_mins(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Expire,
    Consumed,
    PurgeRemoved,
    DropTombstones,
    CreatorIps,
    CommentIps,
    ReporterIps,
    IpDayKeys,
    ReviewTokens,
    Outbox,
    Reports,
    Flags,
    Views,
    Uniques,
    DailyStats,
    Notes,
    IdempotencyKeys,
    DoneJobs,
    DeadJobs,
    IntelStale,
    ChannelFeed,
    ScanVerdicts,
}

pub(crate) const STEPS: [Step; 22] = [
    Step::Expire,
    Step::Consumed,
    Step::PurgeRemoved,
    Step::DropTombstones,
    Step::CreatorIps,
    Step::CommentIps,
    Step::ReporterIps,
    Step::IpDayKeys,
    Step::ReviewTokens,
    Step::Outbox,
    Step::Reports,
    Step::Flags,
    Step::Views,
    Step::Uniques,
    Step::DailyStats,
    Step::Notes,
    Step::IdempotencyKeys,
    Step::DoneJobs,
    Step::DeadJobs,
    Step::IntelStale,
    Step::ChannelFeed,
    Step::ScanVerdicts,
];
const PRUNE_IP_DAY_KEYS: &str = "DELETE FROM object_keys WHERE domain = 10 AND ref = ANY(ARRAY(\
     SELECT ref FROM object_keys WHERE domain = 10 \
     AND ref < to_char($1 AT TIME ZONE 'UTC', 'YYYY-MM-DD') \
     ORDER BY ref LIMIT $2 FOR UPDATE SKIP LOCKED))";
const PRUNE_FEED_ROWS: &str = "DELETE FROM channel_feed WHERE ctid = ANY(ARRAY(SELECT ctid \
     FROM channel_feed WHERE created_at < $1 ORDER BY created_at LIMIT $2 \
     FOR UPDATE SKIP LOCKED)) RETURNING seq";
const PRUNE_VERDICTS: &str = "DELETE FROM scan_verdicts WHERE ctid = ANY(ARRAY(SELECT v.ctid \
     FROM scan_verdicts v WHERE v.scanned_at < $1 AND (SELECT p.blob_hash = v.blob_hash \
     AND p.title_tag = v.title_tag FROM pastes p WHERE p.id = v.paste_id) IS NOT TRUE \
     ORDER BY v.scanned_at LIMIT $2 FOR UPDATE OF v SKIP LOCKED))";
pub(crate) const PRUNE_FEED: &str = "UPDATE channel_feed_state \
     SET pruned_through = greatest(pruned_through, $1) WHERE id = 1";

pub(crate) const GC_BLOBS: &str = "DELETE FROM blobs WHERE hash IN (SELECT b.hash FROM blobs b \
     WHERE b.refcount = 0 AND b.zero_since <= $1 \
     AND (SELECT 1 FROM pastes p WHERE p.blob_hash = b.hash LIMIT 1) IS NULL \
     AND (SELECT 1 FROM paste_revisions r WHERE r.blob_hash = b.hash LIMIT 1) IS NULL \
     ORDER BY b.zero_since LIMIT $2 FOR UPDATE OF b SKIP LOCKED) \
     AND refcount = 0 RETURNING hash, storage, stored_bytes, sealed";
pub(crate) const KNOWN_BLOBS: &str = "SELECT hash FROM blobs WHERE hash = ANY($1)";

fn before(now: OffsetDateTime, age: Duration) -> StoreResult<OffsetDateTime> {
    now.checked_sub(age)
        .ok_or(StoreError::Invalid(InvalidValue("now")))
}

async fn tombstone_batch(
    conn: &mut PgConnection,
    trace: Option<&str>,
    sql: &'static str,
    cutoff: OffsetDateTime,
    reason: TombstoneReason,
    now: OffsetDateTime,
) -> StoreResult<u64> {
    let rows: Vec<String> = sqlx::query_scalar(sql)
        .bind(cutoff)
        .bind(BATCH)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let ids: Vec<&str> = rows.iter().map(String::as_str).collect();
    tombstone(conn, trace, &ids, reason, Some(now))
        .await?
        .announce(conn)
        .await?;
    Ok(u64::try_from(rows.len()).unwrap_or(u64::MAX))
}

async fn feed_batch(conn: &mut PgConnection, cutoff: OffsetDateTime) -> StoreResult<u64> {
    let pruned: Vec<i64> = sqlx::query_scalar(Step::ChannelFeed.sql())
        .bind(cutoff)
        .bind(BATCH)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if let Some(through) = pruned.iter().max() {
        sqlx::query(PRUNE_FEED)
            .bind(*through)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(u64::try_from(pruned.len()).unwrap_or(u64::MAX))
}

async fn consumed_batch(
    conn: &mut PgConnection,
    trace: Option<&str>,
    cutoff: OffsetDateTime,
    now: OffsetDateTime,
) -> StoreResult<u64> {
    let rows: Vec<(String, bool)> = sqlx::query_as(Step::Consumed.sql())
        .bind(cutoff)
        .bind(BATCH)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut public = Vec::new();
    for (burn, reason) in [
        (true, TombstoneReason::Burned),
        (false, TombstoneReason::ViewLimit),
    ] {
        let ids: Vec<&str> = rows
            .iter()
            .filter(|(_, burned)| *burned == burn)
            .map(|(id, _)| id.as_str())
            .collect();
        public.extend(
            tombstone(conn, trace, &ids, reason, Some(now))
                .await?
                .public,
        );
    }
    crate::pastes::Tombstoned {
        public,
        ..crate::pastes::Tombstoned::default()
    }
    .announce(conn)
    .await?;
    Ok(u64::try_from(rows.len()).unwrap_or(u64::MAX))
}

impl Step {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Step::Expire => "expire",
            Step::Consumed => "consumed",
            Step::PurgeRemoved => "purge_removed",
            Step::DropTombstones => "drop_tombstones",
            Step::CreatorIps => "creator_ips",
            Step::CommentIps => "comment_ips",
            Step::ReporterIps => "reporter_ips",
            Step::IpDayKeys => "ip_day_keys",
            Step::ReviewTokens => "review_tokens",
            Step::Outbox => "outbox",
            Step::Reports => "reports",
            Step::Flags => "flags",
            Step::Views => "views",
            Step::Uniques => "uniques",
            Step::DailyStats => "daily_stats",
            Step::Notes => "notes",
            Step::IdempotencyKeys => "idempotency_keys",
            Step::DoneJobs => "done_jobs",
            Step::DeadJobs => "dead_jobs",
            Step::IntelStale => "intel_stale",
            Step::ChannelFeed => "channel_feed",
            Step::ScanVerdicts => "scan_verdicts",
        }
    }

    pub(crate) fn sql(self) -> &'static str {
        match self {
            Step::Expire => {
                "SELECT id FROM pastes WHERE expires_at <= $1 \
                 AND status IN ('active', 'hidden', 'removed') AND status <> 'deleted' \
                 AND (consumed_at IS NULL OR expires_at < consumed_at + interval '60 seconds') \
                 ORDER BY expires_at LIMIT $2 FOR UPDATE SKIP LOCKED"
            }
            Step::Consumed => {
                "SELECT id, burn_after_read FROM pastes WHERE consumed_at <= $1 \
                 AND status <> 'deleted' \
                 AND (expires_at IS NULL OR expires_at >= consumed_at + interval '60 seconds') \
                 ORDER BY consumed_at LIMIT $2 FOR UPDATE SKIP LOCKED"
            }
            Step::PurgeRemoved => {
                "SELECT id FROM pastes WHERE status = 'removed' AND status_changed_at <= $1 \
                 ORDER BY status_changed_at LIMIT $2 FOR UPDATE SKIP LOCKED"
            }
            Step::DropTombstones => {
                "DELETE FROM pastes WHERE ctid = ANY(ARRAY(SELECT ctid FROM pastes \
                 WHERE status = 'deleted' AND status_changed_at <= $1 \
                 ORDER BY status_changed_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::CreatorIps => {
                "UPDATE pastes SET creator_ip_hash = NULL, creator_ip_sealed = NULL \
                 WHERE ctid = ANY(ARRAY(SELECT ctid \
                 FROM pastes WHERE creator_ip_hash IS NOT NULL AND created_at <= $1 \
                 ORDER BY created_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::CommentIps => {
                "UPDATE comments SET ip_hash = NULL WHERE ctid = ANY(ARRAY(SELECT ctid \
                 FROM comments WHERE ip_hash IS NOT NULL AND created_at <= $1 \
                 ORDER BY created_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::ReporterIps => {
                "UPDATE reports SET reporter_ip_hash = NULL WHERE ctid = ANY(ARRAY(SELECT ctid \
                 FROM reports WHERE reporter_ip_hash IS NOT NULL AND resolved_at IS NOT NULL \
                 AND resolved_at <= $1 ORDER BY resolved_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::IpDayKeys => PRUNE_IP_DAY_KEYS,
            Step::ReviewTokens => {
                "UPDATE reports SET review_token_sealed = NULL WHERE ctid = ANY(ARRAY(SELECT ctid \
                 FROM reports WHERE review_token_sealed IS NOT NULL AND created_at <= $1 \
                 ORDER BY created_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::Outbox => {
                "DELETE FROM outbox WHERE ctid = ANY(ARRAY(SELECT ctid FROM outbox \
                 WHERE published_at IS NOT NULL AND published_at <= $1 \
                 ORDER BY published_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::Reports => {
                "WITH doomed AS (SELECT ctid, id FROM reports WHERE resolved_at IS NOT NULL \
                 AND resolved_at <= $1 ORDER BY resolved_at LIMIT $2 FOR UPDATE SKIP LOCKED), \
                 shredded AS (DELETE FROM object_keys k USING doomed \
                 WHERE k.domain = 2 AND k.ref = doomed.id::text) \
                 DELETE FROM reports WHERE ctid = ANY(ARRAY(SELECT ctid FROM doomed))"
            }
            Step::Flags => {
                "DELETE FROM scan_flags WHERE ctid = ANY(ARRAY(SELECT ctid FROM scan_flags \
                 WHERE resolved_at IS NOT NULL AND resolved_at <= $1 \
                 ORDER BY resolved_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::Views => {
                "DELETE FROM paste_views WHERE ctid = ANY(ARRAY(SELECT ctid FROM paste_views \
                 WHERE day < $1 ORDER BY day LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::Uniques => {
                "DELETE FROM paste_uniques WHERE ctid = ANY(ARRAY(SELECT ctid FROM paste_uniques \
                 WHERE day < $1 ORDER BY day LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::DailyStats => {
                "DELETE FROM daily_stats WHERE ctid = ANY(ARRAY(SELECT ctid FROM daily_stats \
                 WHERE day < $1 ORDER BY day LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::Notes => {
                "DELETE FROM mod_notes WHERE ctid = ANY(ARRAY(SELECT ctid FROM mod_notes \
                 WHERE deleted_at <= $1 ORDER BY deleted_at LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::IdempotencyKeys => {
                "DELETE FROM idempotency_keys WHERE ctid = ANY(ARRAY(SELECT ctid \
                 FROM idempotency_keys WHERE expires_at <= $1 ORDER BY expires_at LIMIT $2 \
                 FOR UPDATE SKIP LOCKED))"
            }
            Step::DoneJobs => {
                "DELETE FROM jobs WHERE ctid = ANY(ARRAY(SELECT ctid FROM jobs \
                 WHERE state = 'done' AND finished_at <= $1 ORDER BY finished_at LIMIT $2 \
                 FOR UPDATE SKIP LOCKED))"
            }
            Step::DeadJobs => {
                "DELETE FROM jobs WHERE ctid = ANY(ARRAY(SELECT ctid FROM jobs \
                 WHERE state = 'dead' AND finished_at <= $1 ORDER BY finished_at LIMIT $2 \
                 FOR UPDATE SKIP LOCKED))"
            }
            Step::IntelStale => {
                "DELETE FROM blob_intel WHERE ctid = ANY(ARRAY(SELECT ctid FROM blob_intel \
                 WHERE engine < $1 ORDER BY engine LIMIT $2 FOR UPDATE SKIP LOCKED))"
            }
            Step::ChannelFeed => PRUNE_FEED_ROWS,
            Step::ScanVerdicts => PRUNE_VERDICTS,
        }
    }

    pub(crate) fn bound(self, now: OffsetDateTime, engine: u16) -> StoreResult<Bound> {
        let age = match self {
            Step::IntelStale => return Ok(Bound::Engine(i32::from(engine))),
            Step::Expire | Step::IdempotencyKeys => Duration::ZERO,
            Step::Consumed => GRACE_WINDOW,
            Step::PurgeRemoved => REMOVED_RETENTION,
            Step::DropTombstones => TOMBSTONE_RETENTION,
            Step::CreatorIps | Step::CommentIps | Step::ReporterIps | Step::IpDayKeys => {
                CREATOR_IP_RETENTION
            }
            Step::ReviewTokens => REVIEW_TOKEN_RETENTION,
            Step::Outbox => OUTBOX_RETENTION,
            Step::Reports | Step::Flags => RESOLVED_RETENTION,
            Step::Views => VIEW_DAYS_RETENTION,
            Step::Uniques => UNIQUES_RETENTION,
            Step::DailyStats => DAILY_STATS_RETENTION,
            Step::Notes => DELETED_NOTE_RETENTION,
            Step::DoneJobs => DONE_JOB_RETENTION,
            Step::DeadJobs => DEAD_JOB_RETENTION,
            Step::ChannelFeed => FEED_RETENTION,
            Step::ScanVerdicts => VERDICT_RETENTION,
        };
        before(now, age).map(Bound::Before)
    }

    fn by_day(self) -> bool {
        matches!(self, Step::Views | Step::Uniques | Step::DailyStats)
    }

    fn record(self, report: &mut RetentionReport, total: u64) {
        match self {
            Step::Expire => report.expired = total,
            Step::Consumed => report.consumed = total,
            Step::PurgeRemoved => report.removed_purged = total,
            Step::DropTombstones => report.tombstones_deleted = total,
            Step::CreatorIps | Step::CommentIps | Step::ReporterIps | Step::IpDayKeys => {
                report.creator_ips_cleared += total;
            }
            Step::ReviewTokens => report.review_tokens_cleared = total,
            Step::Outbox => report.outbox_deleted = total,
            Step::Reports => report.reports_deleted = total,
            Step::Flags => report.flags_deleted = total,
            Step::Views => report.view_days_deleted = total,
            Step::Uniques => report.uniques_deleted = total,
            Step::DailyStats => report.stats_deleted = total,
            Step::Notes => report.notes_deleted = total,
            Step::IdempotencyKeys => report.idempotency_keys_deleted = total,
            Step::DoneJobs | Step::DeadJobs => report.jobs_deleted += total,
            Step::IntelStale => report.intel_stale = total,
            Step::ChannelFeed => report.channel_feed_deleted = total,
            Step::ScanVerdicts => report.verdicts_deleted = total,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bound {
    Before(OffsetDateTime),
    Engine(i32),
}

async fn run_step(
    conn: &mut PgConnection,
    trace: Option<&str>,
    step: Step,
    now: OffsetDateTime,
    engine: u16,
) -> StoreResult<u64> {
    let cutoff = match step.bound(now, engine)? {
        Bound::Before(cutoff) => cutoff,
        Bound::Engine(engine) => {
            let done = sqlx::query(step.sql())
                .bind(engine)
                .bind(BATCH)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            return Ok(done.rows_affected());
        }
    };
    match step {
        Step::Expire => {
            tombstone_batch(
                conn,
                trace,
                step.sql(),
                cutoff,
                TombstoneReason::Expired,
                now,
            )
            .await
        }
        Step::Consumed => consumed_batch(conn, trace, cutoff, now).await,
        Step::ChannelFeed => feed_batch(conn, cutoff).await,
        Step::PurgeRemoved => {
            tombstone_batch(
                conn,
                trace,
                step.sql(),
                cutoff,
                TombstoneReason::Purged,
                now,
            )
            .await
        }
        _ if step.by_day() => {
            let day = cutoff.to_offset(time::UtcOffset::UTC).date();
            let done = sqlx::query(step.sql())
                .bind(day)
                .bind(BATCH)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            Ok(done.rows_affected())
        }
        _ => {
            let done = sqlx::query(step.sql())
                .bind(cutoff)
                .bind(BATCH)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            Ok(done.rows_affected())
        }
    }
}

pub(crate) async fn run(
    store: &Store,
    now: OffsetDateTime,
    engine: u16,
) -> StoreResult<RetentionReport> {
    run_within(store, now, engine, Instant::now() + RETENTION_BUDGET).await
}

pub(crate) async fn run_within(
    store: &Store,
    now: OffsetDateTime,
    engine: u16,
    deadline: Instant,
) -> StoreResult<RetentionReport> {
    let mut report = RetentionReport::default();
    let full = u64::try_from(BATCH).unwrap_or(u64::MAX);
    'steps: for step in STEPS {
        let mut total = 0u64;
        loop {
            if Instant::now() >= deadline {
                step.record(&mut report, total);
                report.truncated = true;
                break 'steps;
            }
            let mut tx = store.begin().await?;
            let done = run_step(&mut tx, store.trace(), step, now, engine).await?;
            tx.commit().await.map_err(db::db)?;
            total += done;
            if done < full {
                break;
            }
        }
        if total > 0 {
            tracing::info!(code = "retention_step", step = step.name(), rows = total);
        }
        step.record(&mut report, total);
    }
    if report.truncated {
        tracing::warn!(
            code = "retention_truncated",
            "retention stopped at its time budget and continues on the next run"
        );
    } else {
        let mut tx = store.begin().await?;
        report.comment_counts_fixed =
            counters::reconcile_comment_counts(&mut tx, &counters::random_paste_start()).await?;
        tx.commit().await.map_err(db::db)?;
    }
    Ok(report)
}

pub(crate) async fn gc_blobs(store: &Store, now: OffsetDateTime) -> StoreResult<BlobGcReport> {
    gc_blobs_within(store, now, Instant::now() + GC_BUDGET).await
}

pub(crate) async fn gc_blobs_within(
    store: &Store,
    now: OffsetDateTime,
    deadline: Instant,
) -> StoreResult<BlobGcReport> {
    let mut report = BlobGcReport::default();
    let mut tx = store.begin().await?;
    report.refcounts_fixed =
        counters::reconcile_refcounts(&mut tx, &counters::random_blob_start()).await?;
    tx.commit().await.map_err(db::db)?;
    let full = u64::try_from(BATCH).unwrap_or(u64::MAX);
    let grace = before(now, BLOB_GRACE)?;
    loop {
        if Instant::now() >= deadline {
            report.truncated = true;
            return Ok(report);
        }
        let mut tx = store.begin().await?;
        let rows: Vec<([u8; 32], String, i32, bool)> = sqlx::query_as(GC_BLOBS)
            .bind(grace)
            .bind(BATCH)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?;
        let mut files = Vec::new();
        let mut freed = 0u64;
        for (hash, storage, stored, sealed) in &rows {
            freed += u64::try_from(*stored).unwrap_or(0);
            if Storage::parse(storage)? == Storage::File {
                files.push((BlobHash(*hash), *sealed));
            }
        }
        let dir = store.blob_dir.clone();
        blob::blocking(move || {
            for (hash, sealed) in &files {
                blob::remove_file(&dir, hash, *sealed)?;
            }
            Ok(())
        })
        .await?;
        tx.commit().await.map_err(db::db)?;
        let deleted = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        report.blobs_deleted += deleted;
        report.bytes_freed += freed;
        if deleted < full {
            break;
        }
    }
    sweep_orphans(store, now, deadline, &mut report).await?;
    if report.truncated {
        tracing::warn!(
            code = "blob_gc_truncated",
            "blob collection stopped at its time budget and continues on the next run"
        );
    }
    Ok(report)
}

async fn sweep_orphans(
    store: &Store,
    now: OffsetDateTime,
    deadline: Instant,
    report: &mut BlobGcReport,
) -> StoreResult<()> {
    let file_cutoff = blob::system_time(now, ORPHAN_FILE_AGE);
    let tmp_cutoff = blob::system_time(now, STALE_TMP_AGE);
    let dir = store.blob_dir.clone();
    let mut roots = blob::blocking(move || blob::shard_dirs(&dir)).await?;
    roots.sort();
    let offset = usize::from(counters::random_blob_start()[0]) % roots.len().max(1);
    roots.rotate_left(offset);
    for (first, first_path) in roots {
        if Instant::now() >= deadline {
            report.truncated = true;
            return Ok(());
        }
        let scan =
            blob::blocking(move || blob::scan_shard(&first, &first_path, file_cutoff, tmp_cutoff))
                .await?;
        report.orphan_files_deleted += scan.stale_tmp_removed;
        report.bytes_freed += scan.stale_tmp_bytes;
        for chunk in scan.old_files.chunks(SWEEP_LOOKUP_CHUNK) {
            remove_orphans(store, chunk, file_cutoff, report).await?;
        }
    }
    Ok(())
}

async fn remove_orphans(
    store: &Store,
    candidates: &[(BlobHash, bool)],
    file_cutoff: SystemTime,
    report: &mut BlobGcReport,
) -> StoreResult<()> {
    let hashes: Vec<[u8; 32]> = candidates.iter().map(|(hash, _)| hash.0).collect();
    let mut conn = store.acquire().await?;
    let known: HashSet<[u8; 32]> = sqlx::query_scalar::<_, [u8; 32]>(KNOWN_BLOBS)
        .bind(&hashes)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?
        .into_iter()
        .collect();
    drop(conn);
    for (hash, sealed) in candidates
        .iter()
        .filter(|(hash, _)| !known.contains(&hash.0))
    {
        let mut tx = store.begin().await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1, $2)")
            .bind(BLOB_FILE_LOCK)
            .bind(db::lock_key(&hash.0))
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        if !locked {
            continue;
        }
        let referenced: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM blobs WHERE hash = $1)")
                .bind(hash.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
        if !referenced {
            let path = blob::path_for(&store.blob_dir, hash, *sealed);
            if let Some(bytes) =
                blob::blocking(move || blob::remove_if_older(&path, file_cutoff)).await?
            {
                report.orphan_files_deleted += 1;
                report.bytes_freed += bytes;
                tracing::info!(
                    code = "orphan_blob_removed",
                    "removed an orphaned blob file"
                );
            }
        }
        tx.commit().await.map_err(db::db)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Display, NewPaste, PasteId, SearchConfig, Visibility};
    use sqlx::PgPool;

    fn expiring(now: OffsetDateTime) -> NewPaste {
        NewPaste {
            id: PasteId::generate(),
            owner: None,
            title: String::new(),
            syntax: "text".to_owned(),
            display: Display::Auto,
            intel: None,
            search_config: SearchConfig::Simple,
            visibility: Visibility::Public,
            expires_at: Some(now + Duration::minutes(5)),
            burn_after_read: false,
            encrypted: false,
            comments_enabled: true,
            content: "short lived".to_owned(),
            delete_token_hash: None,
            creator_ip_hash: None,
            creator_ip: None,
            creator_api_key: None,
            searchable: false,
            syntax_detected: false,
            forked_from: None,
            max_views: None,
            e2e: None,
            photos: None,
            crew: None,
        }
    }

    #[sqlx::test(migrations = false)]
    async fn budgets_stop_work_and_the_next_run_continues(pool: PgPool) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::from_pool(
            pool,
            dir.path(),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        store.migrate().await.unwrap();
        let now = OffsetDateTime::now_utc();
        let meta = store.create_paste(&expiring(now)).await.unwrap();
        let later = now + Duration::minutes(6);
        let spent = Instant::now();
        let stopped = run_within(&store, later, 1, spent).await.unwrap();
        assert!(stopped.truncated);
        assert_eq!(stopped.expired, 0);
        assert_eq!(stopped.comment_counts_fixed, 0);
        let gc = gc_blobs_within(&store, later, spent).await.unwrap();
        assert!(gc.truncated);
        assert_eq!(gc.blobs_deleted, 0);
        let full = run(&store, later, 1).await.unwrap();
        assert!(!full.truncated);
        assert_eq!(full.expired, 1);
        assert_eq!(
            store.get_paste(&meta.id).await.unwrap().status,
            crate::types::PasteStatus::Deleted
        );
        let collected = gc_blobs(&store, later + Duration::hours(2)).await.unwrap();
        assert!(!collected.truncated);
        assert_eq!(collected.blobs_deleted, 1);
    }

    #[test]
    fn every_step_has_a_bound_and_a_batch_statement() {
        let now = OffsetDateTime::now_utc();
        for step in STEPS {
            match step.bound(now, 7).unwrap() {
                Bound::Before(cutoff) => assert!(cutoff <= now, "{}", step.name()),
                Bound::Engine(engine) => {
                    assert_eq!(step, Step::IntelStale);
                    assert_eq!(engine, 7);
                }
            }
            assert!(step.sql().contains("LIMIT $2"), "{}", step.name());
            assert!(step.sql().contains("SKIP LOCKED"), "{}", step.name());
        }
        assert!(
            Step::Views
                .bound(
                    OffsetDateTime::new_utc(time::Date::MIN, time::Time::MIDNIGHT),
                    7
                )
                .is_err()
        );
    }
}
