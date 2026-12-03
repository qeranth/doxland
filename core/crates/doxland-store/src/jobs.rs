use std::time::Duration;

use serde_json::{Value, json};
use sqlx::postgres::{PgListener, PgPoolOptions};
use time::OffsetDateTime;

use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::types::{
    ClaimedJob, Completion, InvalidValue, JOB_LEASE_MAX, JOB_RETRY_DELAY_MAX, Job, JobCount,
    JobSignal, JobState, Keyset, ModActor, NewJob, Page, PageRequest, ReapReport, ScheduleTick,
    Wake,
};
use crate::validate;

pub(crate) const PAYLOAD_MAX_BYTES: usize = 16_384;
pub(crate) const MAX_ATTEMPTS_LIMIT: i32 = 50;
pub(crate) const REAP_BATCH: i64 = 500;
pub(crate) const RUN_AT_MAX_AHEAD: time::Duration = time::Duration::days(366);
pub(crate) const LEASE_EXPIRED: &str = "lease_expired";
pub(crate) const PAUSED_EVERY_SECONDS: i32 = 86_400;
const LISTEN_CONNECT_MAX: Duration = Duration::from_secs(5);

macro_rules! job_columns {
    () => {
        "j.id, j.kind, j.state, j.attempts, j.max_attempts, j.run_at, j.last_error, j.created_at, \
         j.updated_at, j.finished_at, j.lease_until"
    };
}

pub(crate) const JOB_CHANNEL: &str = "doxland_core_jobs";
pub(crate) const CLAIM_SCHEDULES: &str = "WITH due AS (SELECT kind FROM job_schedules \
     WHERE next_run_at <= now() ORDER BY kind FOR UPDATE SKIP LOCKED), \
     advanced AS (UPDATE job_schedules s SET next_run_at = date_bin(make_interval(secs => s.every_seconds), \
                  now(), TIMESTAMPTZ '2000-01-01 00:00:00+00') + make_interval(secs => s.every_seconds) \
                  FROM due WHERE s.kind = due.kind RETURNING s.kind, s.next_run_at), \
     inserted AS (INSERT INTO jobs (kind, dedupe_key) SELECT kind, kind FROM advanced ORDER BY kind \
                  ON CONFLICT (kind, dedupe_key) WHERE dedupe_key IS NOT NULL AND state IN ('queued', 'running') \
                  DO NOTHING RETURNING kind) \
     SELECT coalesce((SELECT array_agg(kind ORDER BY kind) FROM inserted), '{}'::text[]) AS kinds, \
     least((SELECT min(next_run_at) FROM job_schedules WHERE kind NOT IN (SELECT kind FROM advanced)), \
           (SELECT min(next_run_at) FROM advanced)) AS next_due \
     FROM (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed";
pub(crate) const ENQUEUE: &str = "INSERT INTO jobs (kind, dedupe_key, payload, max_attempts, run_at) \
     VALUES ($1, $2, $3, $4, COALESCE($5, now())) \
     ON CONFLICT (kind, dedupe_key) WHERE dedupe_key IS NOT NULL AND state IN ('queued', 'running') \
     DO NOTHING RETURNING id";
pub(crate) const CLAIM: &str = "WITH c AS (SELECT id, kind FROM jobs WHERE state = 'queued' \
     AND run_at <= now() ORDER BY run_at, id FOR UPDATE SKIP LOCKED LIMIT 1), \
     l AS (SELECT c.id, COALESCE((SELECT s.lease_seconds FROM job_schedules s \
           WHERE s.kind = c.kind), $2::int4) AS seconds FROM c) \
     UPDATE jobs j SET state = 'running', lease_owner = $1, \
     lease_until = now() + make_interval(secs => l.seconds), attempts = j.attempts + 1, \
     rerun = false, updated_at = now() \
     FROM l, (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed WHERE j.id = l.id \
     RETURNING j.id, j.kind, j.payload, j.attempts, j.max_attempts, j.run_at, j.lease_until, \
     now() AS claimed_at, l.seconds";
pub(crate) const HEARTBEAT: &str = "UPDATE jobs SET lease_until = now() + make_interval(secs => $3), \
     updated_at = now() FROM (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed \
     WHERE id = $1 AND lease_owner = $2 AND state = 'running' AND lease_until > now()";
pub(crate) const COMPLETE: &str = "UPDATE jobs SET \
     state = CASE WHEN rerun THEN 'queued' ELSE 'done' END, \
     finished_at = CASE WHEN rerun THEN NULL ELSE now() END, \
     run_at = CASE WHEN rerun THEN now() ELSE run_at END, \
     attempts = CASE WHEN rerun THEN 0 ELSE attempts END, \
     rerun = false, lease_owner = NULL, lease_until = NULL, updated_at = now() \
     FROM (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed \
     WHERE id = $1 AND lease_owner = $2 AND state = 'running' RETURNING state";
pub(crate) const FAIL: &str = "UPDATE jobs SET \
     state = CASE WHEN attempts >= max_attempts THEN 'dead' ELSE 'queued' END, \
     run_at = CASE WHEN attempts >= max_attempts THEN run_at \
                   ELSE now() + make_interval(secs => $4) END, \
     finished_at = CASE WHEN attempts >= max_attempts THEN now() END, \
     rerun = false, lease_owner = NULL, lease_until = NULL, last_error = $3, updated_at = now() \
     FROM (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed \
     WHERE id = $1 AND lease_owner = $2 AND state = 'running' RETURNING state";
pub(crate) const WAKE: &str = "INSERT INTO jobs (kind, dedupe_key) SELECT $1, $1 \
     FROM (SELECT set_config('synchronous_commit', 'off', true)) AS relaxed \
     WHERE NOT EXISTS (SELECT 1 FROM job_schedules s WHERE s.kind = $1 AND s.every_seconds >= $2) \
     ON CONFLICT (kind, dedupe_key) WHERE dedupe_key IS NOT NULL AND state IN ('queued', 'running') \
     DO UPDATE SET rerun = true, updated_at = now() WHERE jobs.state = 'running' \
     RETURNING state";
pub(crate) const REAP: &str = "WITH expired AS (SELECT id FROM jobs WHERE state = 'running' \
     AND lease_until < now() ORDER BY lease_until LIMIT $1 FOR UPDATE SKIP LOCKED) \
     UPDATE jobs j SET \
     state = CASE WHEN j.attempts >= j.max_attempts THEN 'dead' ELSE 'queued' END, \
     run_at = CASE WHEN j.attempts >= j.max_attempts THEN j.run_at \
                   ELSE now() + make_interval(secs => least(600, power(2, greatest(j.attempts - 1, 0))) \
                        * (0.5 + 0.5 * random())) END, \
     finished_at = CASE WHEN j.attempts >= j.max_attempts THEN now() END, \
     rerun = false, lease_owner = NULL, lease_until = NULL, last_error = $2, updated_at = now() \
     FROM expired WHERE j.id = expired.id RETURNING j.state";
pub(crate) const COUNTS: &str =
    "SELECT kind, state, count(*) FROM jobs GROUP BY kind, state ORDER BY kind, state";
pub(crate) const SELECT_BY_ID: &str =
    concat!("SELECT ", job_columns!(), " FROM jobs j WHERE j.id = $1");
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    job_columns!(),
    " FROM jobs j WHERE j.id = $1 FOR UPDATE"
);
macro_rules! list_by_state {
    ($state:literal) => {
        concat!(
            "SELECT ",
            job_columns!(),
            " FROM jobs j WHERE j.state = '",
            $state,
            "' AND (j.created_at, j.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::int8, 9223372036854775807)) \
             ORDER BY j.created_at DESC, j.id DESC LIMIT $3"
        )
    };
}
pub(crate) const LIST_QUEUED: &str = list_by_state!("queued");
pub(crate) const LIST_RUNNING: &str = list_by_state!("running");
pub(crate) const LIST_DONE: &str = list_by_state!("done");
pub(crate) const LIST_DEAD: &str = list_by_state!("dead");
pub(crate) const RETRY: &str = concat!(
    "UPDATE jobs j SET state = 'queued', attempts = 0, run_at = now(), finished_at = NULL, \
     updated_at = now() WHERE j.id = $1 AND j.state = 'dead' RETURNING ",
    job_columns!()
);

#[derive(sqlx::FromRow)]
struct JobRow {
    id: i64,
    kind: String,
    state: String,
    attempts: i32,
    max_attempts: i32,
    run_at: OffsetDateTime,
    last_error: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    finished_at: Option<OffsetDateTime>,
    lease_until: Option<OffsetDateTime>,
}

impl JobRow {
    fn into_job(self) -> StoreResult<Job> {
        Ok(Job {
            id: self.id,
            kind: self.kind,
            state: JobState::parse(&self.state).map_err(|_| db::corrupt_row("job state"))?,
            attempts: self.attempts,
            max_attempts: self.max_attempts,
            run_at: self.run_at,
            last_error: self.last_error,
            created_at: self.created_at,
            updated_at: self.updated_at,
            finished_at: self.finished_at,
            lease_until: self.lease_until,
        })
    }
}

#[derive(sqlx::FromRow)]
struct ClaimRow {
    id: i64,
    kind: String,
    payload: Value,
    attempts: i32,
    max_attempts: i32,
    run_at: OffsetDateTime,
    lease_until: OffsetDateTime,
    claimed_at: OffsetDateTime,
    seconds: i32,
}

fn lease_seconds(lease: Duration) -> StoreResult<i32> {
    if lease < Duration::from_secs(1) || lease > JOB_LEASE_MAX {
        return Err(StoreError::Invalid(InvalidValue("lease")));
    }
    i32::try_from(lease.as_secs()).map_err(|_| StoreError::Invalid(InvalidValue("lease")))
}

fn job_id(id: i64) -> StoreResult<i64> {
    if id > 0 {
        Ok(id)
    } else {
        Err(StoreError::Invalid(InvalidValue("job id")))
    }
}

pub(crate) fn validate_new(job: &NewJob, now: OffsetDateTime) -> Result<(), InvalidValue> {
    validate::job_kind(&job.kind)?;
    if let Some(key) = &job.dedupe_key {
        validate::dedupe_key(key)?;
    }
    let payload_ok = job.payload.is_object()
        && serde_json::to_vec(&job.payload).is_ok_and(|bytes| bytes.len() <= PAYLOAD_MAX_BYTES);
    if !payload_ok {
        return Err(InvalidValue("job payload"));
    }
    if !(1..=MAX_ATTEMPTS_LIMIT).contains(&job.max_attempts) {
        return Err(InvalidValue("max attempts"));
    }
    if job
        .run_at
        .is_some_and(|at| at > now.saturating_add(RUN_AT_MAX_AHEAD))
    {
        return Err(InvalidValue("run_at"));
    }
    Ok(())
}

pub(crate) async fn claim_due_schedules(store: &Store) -> StoreResult<ScheduleTick> {
    let mut conn = store.acquire().await?;
    let (kinds, next_due): (Vec<String>, Option<OffsetDateTime>) = sqlx::query_as(CLAIM_SCHEDULES)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(ScheduleTick { kinds, next_due })
}

pub(crate) async fn wake(store: &Store, kind: &str) -> StoreResult<Wake> {
    validate::job_kind(kind)?;
    let mut conn = store.acquire().await?;
    let state: Option<String> = sqlx::query_scalar(WAKE)
        .bind(kind)
        .bind(PAUSED_EVERY_SECONDS)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let wake = match state.as_deref() {
        Some("queued") => Wake::Queued,
        Some("running") => Wake::Rerun,
        Some(_) => return Err(db::corrupt_row("job state")),
        None => Wake::Pending,
    };
    metrics::counter!(
        "doxland_store_job_wakes_total",
        "outcome" => match wake {
            Wake::Queued => "queued",
            Wake::Rerun => "rerun",
            Wake::Pending => "pending",
        }
    )
    .increment(1);
    Ok(wake)
}

pub(crate) async fn listener(store: &Store) -> StoreResult<JobListener> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(LISTEN_CONNECT_MAX)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_lazy_with((*store.pool.connect_options()).clone());
    let mut listener = PgListener::connect_with(&pool).await.map_err(db::db)?;
    listener.ignore_pool_close_event(true);
    listener.listen(JOB_CHANNEL).await.map_err(db::db)?;
    Ok(JobListener { listener })
}

#[derive(Debug)]
pub struct JobListener {
    listener: PgListener,
}

impl JobListener {
    pub async fn next(&mut self) -> StoreResult<JobSignal> {
        match self.listener.try_recv().await {
            Ok(Some(notification)) if notification.payload().is_empty() => Ok(JobSignal::Claim),
            Ok(Some(notification)) => Ok(JobSignal::Wake(notification.payload().to_owned())),
            Ok(None) => Ok(JobSignal::Reconnected),
            Err(error) => Err(StoreError::database("job_listener", error)),
        }
    }
}

pub(crate) async fn enqueue(store: &Store, job: &NewJob) -> StoreResult<Option<i64>> {
    validate_new(job, OffsetDateTime::now_utc())?;
    let mut conn = store.acquire().await?;
    let queued: Option<i64> = sqlx::query_scalar(ENQUEUE)
        .bind(&job.kind)
        .bind(job.dedupe_key.as_deref())
        .bind(&job.payload)
        .bind(job.max_attempts)
        .bind(job.run_at)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    metrics::counter!(
        "doxland_store_jobs_enqueued_total",
        "kind" => job.kind.clone(),
        "outcome" => if queued.is_some() { "queued" } else { "duplicate" }
    )
    .increment(1);
    Ok(queued)
}

pub(crate) async fn claim(
    store: &Store,
    owner: &str,
    default_lease: Duration,
) -> StoreResult<Option<ClaimedJob>> {
    validate::lease_owner(owner)?;
    let seconds = lease_seconds(default_lease)?;
    let mut conn = store.acquire().await?;
    let row: Option<ClaimRow> = sqlx::query_as(CLAIM)
        .bind(owner)
        .bind(seconds)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let lease = u64::try_from(row.seconds)
        .ok()
        .filter(|secs| *secs > 0)
        .map(Duration::from_secs)
        .ok_or_else(|| db::corrupt_row("lease seconds"))?;
    Ok(Some(ClaimedJob {
        id: row.id,
        kind: row.kind,
        payload: row.payload,
        attempts: row.attempts,
        max_attempts: row.max_attempts,
        run_at: row.run_at,
        lease_until: row.lease_until,
        claimed_at: row.claimed_at,
        lease,
    }))
}

pub(crate) async fn heartbeat(
    store: &Store,
    id: i64,
    owner: &str,
    lease: Duration,
) -> StoreResult<bool> {
    validate::lease_owner(owner)?;
    let seconds = lease_seconds(lease)?;
    let mut conn = store.acquire().await?;
    let done = sqlx::query(HEARTBEAT)
        .bind(job_id(id)?)
        .bind(owner)
        .bind(f64::from(seconds))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(done.rows_affected() == 1)
}

pub(crate) async fn complete(store: &Store, id: i64, owner: &str) -> StoreResult<Completion> {
    validate::lease_owner(owner)?;
    let mut conn = store.acquire().await?;
    let state: Option<String> = sqlx::query_scalar(COMPLETE)
        .bind(job_id(id)?)
        .bind(owner)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let completion = match state.as_deref() {
        Some("done") => Completion::Done,
        Some("queued") => Completion::Requeued,
        Some(_) => return Err(db::corrupt_row("job state")),
        None => Completion::LeaseLost,
    };
    metrics::counter!(
        "doxland_store_jobs_completed_total",
        "outcome" => match completion {
            Completion::Done => "completed",
            Completion::Requeued => "requeued",
            Completion::LeaseLost => "lease_lost",
        }
    )
    .increment(1);
    if completion == Completion::LeaseLost {
        tracing::warn!(
            code = "job_lease_lost",
            "a job finished after another runner took its lease"
        );
    }
    Ok(completion)
}

pub(crate) async fn fail(
    store: &Store,
    id: i64,
    owner: &str,
    code: &str,
    delay: Duration,
) -> StoreResult<Option<JobState>> {
    validate::lease_owner(owner)?;
    validate::job_error_code(code)?;
    if delay > JOB_RETRY_DELAY_MAX {
        return Err(StoreError::Invalid(InvalidValue("delay")));
    }
    let mut conn = store.acquire().await?;
    let state: Option<String> = sqlx::query_scalar(FAIL)
        .bind(job_id(id)?)
        .bind(owner)
        .bind(code)
        .bind(delay.as_secs_f64())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    state
        .map(|state| JobState::parse(&state).map_err(|_| db::corrupt_row("job state")))
        .transpose()
}

pub(crate) async fn reap(store: &Store) -> StoreResult<ReapReport> {
    let mut report = ReapReport::default();
    let mut conn = store.acquire().await?;
    loop {
        let states: Vec<String> = sqlx::query_scalar(REAP)
            .bind(REAP_BATCH)
            .bind(LEASE_EXPIRED)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        for state in &states {
            match JobState::parse(state).map_err(|_| db::corrupt_row("job state"))? {
                JobState::Dead => report.dead += 1,
                _ => report.requeued += 1,
            }
        }
        if i64::try_from(states.len()).unwrap_or(REAP_BATCH) < REAP_BATCH {
            break;
        }
    }
    if report.requeued + report.dead > 0 {
        tracing::warn!(
            code = LEASE_EXPIRED,
            requeued = report.requeued,
            dead = report.dead,
            "expired job leases were reaped"
        );
    }
    Ok(report)
}

pub(crate) async fn counts(store: &Store) -> StoreResult<Vec<JobCount>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<(String, String, i64)> = sqlx::query_as(COUNTS)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    rows.into_iter()
        .map(|(kind, state, count)| {
            Ok(JobCount {
                kind,
                state: JobState::parse(&state).map_err(|_| db::corrupt_row("job state"))?,
                count,
            })
        })
        .collect()
}

pub(crate) async fn get(store: &Store, id: i64) -> StoreResult<Job> {
    let mut conn = store.acquire().await?;
    sqlx::query_as::<_, JobRow>(SELECT_BY_ID)
        .bind(job_id(id)?)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .into_job()
}

fn keyset_id(keyset: &Keyset) -> StoreResult<i64> {
    let canonical = !keyset.id.is_empty()
        && keyset.id.len() <= 19
        && keyset.id.bytes().all(|b| b.is_ascii_digit())
        && !keyset.id.starts_with('0');
    canonical
        .then(|| keyset.id.parse::<i64>().ok())
        .flatten()
        .ok_or(StoreError::Invalid(InvalidValue("cursor")))
}

pub(crate) fn job_keyset(job: &Job) -> Keyset {
    Keyset {
        at: job.created_at,
        id: job.id.to_string(),
    }
}

pub(crate) async fn list(
    store: &Store,
    state: JobState,
    page: &PageRequest,
) -> StoreResult<Page<Job>> {
    let limit = db::limit(page.limit);
    let (at, id) = match &page.after {
        None => (None, None),
        Some(keyset) => (Some(keyset.at), Some(keyset_id(keyset)?)),
    };
    let sql = match state {
        JobState::Queued => LIST_QUEUED,
        JobState::Running => LIST_RUNNING,
        JobState::Done => LIST_DONE,
        JobState::Dead => LIST_DEAD,
    };
    let mut conn = store.acquire().await?;
    let rows: Vec<JobRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(id)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let jobs = rows
        .into_iter()
        .map(JobRow::into_job)
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(jobs, limit, job_keyset))
}

pub(crate) async fn retry(store: &Store, id: i64, actor: &ModActor) -> StoreResult<Job> {
    validate::admin(actor)?;
    let id = job_id(id)?;
    let mut tx = store.begin().await?;
    let current = sqlx::query_as::<_, JobRow>(LOCK_BY_ID)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .into_job()?;
    if current.state != JobState::Dead {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let retried = sqlx::query_as::<_, JobRow>(RETRY)
        .bind(id)
        .fetch_one(&mut *tx)
        .await;
    let job = match retried {
        Ok(row) => row.into_job()?,
        Err(error) if db::unique_violation(&error, &["jobs_dedupe"]) => {
            return Err(StoreError::Conflict("duplicate"));
        }
        Err(error) => return Err(db::db(error)),
    };
    let target = id.to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "job.retry",
            target_type: "job",
            target_id: &target,
            reason: "",
            details: json!({
                "kind": current.kind,
                "attempts": current.attempts,
                "last_error": current.last_error,
            }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(job)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sqlx::PgPool;

    use super::*;

    #[sqlx::test(migrations = false)]
    async fn lease_statements_commit_without_waiting_for_the_disk(pool: PgPool) {
        let store = Store::from_pool(
            pool.clone(),
            Path::new("/nonexistent"),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        store.migrate().await.unwrap();
        sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
            .execute(&pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL synchronous_commit = on")
            .execute(&mut *tx)
            .await
            .unwrap();
        let on: String = sqlx::query_scalar("SHOW synchronous_commit")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(on, "on");
        sqlx::query("INSERT INTO jobs (kind) VALUES ('mail.send')")
            .execute(&mut *tx)
            .await
            .unwrap();
        let claimed = sqlx::query(CLAIM)
            .bind("core-1:1:00000000")
            .bind(30)
            .fetch_optional(&mut *tx)
            .await
            .unwrap();
        assert!(claimed.is_some());
        let off: String = sqlx::query_scalar("SHOW synchronous_commit")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(off, "off");
        tx.commit().await.unwrap();
        for statement in [CLAIM_SCHEDULES, CLAIM, HEARTBEAT, COMPLETE, FAIL, WAKE] {
            assert!(
                statement.contains("set_config('synchronous_commit', 'off', true)"),
                "{statement}"
            );
        }
        for statement in [ENQUEUE, REAP, COUNTS] {
            assert!(!statement.contains("synchronous_commit"), "{statement}");
        }
    }

    #[test]
    fn new_jobs_are_validated() {
        let now = OffsetDateTime::now_utc();
        assert!(validate_new(&NewJob::new("mail.send"), now).is_ok());
        let mut job = NewJob::new("Mail");
        assert_eq!(validate_new(&job, now), Err(InvalidValue("job kind")));
        job = NewJob::new("mail.send");
        job.dedupe_key = Some(String::new());
        assert_eq!(validate_new(&job, now), Err(InvalidValue("dedupe key")));
        job = NewJob::new("mail.send");
        job.payload = json!([1]);
        assert_eq!(validate_new(&job, now), Err(InvalidValue("job payload")));
        job.payload = json!({"blob": "x".repeat(PAYLOAD_MAX_BYTES)});
        assert_eq!(validate_new(&job, now), Err(InvalidValue("job payload")));
        job = NewJob::new("mail.send");
        for attempts in [0, -1, 51] {
            job.max_attempts = attempts;
            assert_eq!(validate_new(&job, now), Err(InvalidValue("max attempts")));
        }
        job = NewJob::new("mail.send");
        job.run_at = Some(now + time::Duration::days(367));
        assert_eq!(validate_new(&job, now), Err(InvalidValue("run_at")));
        job.run_at = Some(now - time::Duration::days(1));
        assert!(validate_new(&job, now).is_ok());
    }

    #[test]
    fn leases_and_cursor_ids_are_bounded() {
        assert!(lease_seconds(Duration::from_millis(999)).is_err());
        assert_eq!(lease_seconds(Duration::from_secs(1)).unwrap(), 1);
        assert_eq!(lease_seconds(JOB_LEASE_MAX).unwrap(), 3600);
        assert!(lease_seconds(JOB_LEASE_MAX + Duration::from_secs(1)).is_err());
        assert!(job_id(0).is_err());
        assert!(job_id(-5).is_err());
        let at = OffsetDateTime::UNIX_EPOCH;
        for good in ["1", "42", "9223372036854775807"] {
            assert!(
                keyset_id(&Keyset {
                    at,
                    id: good.to_owned()
                })
                .is_ok()
            );
        }
        for bad in [
            "",
            "0",
            "01",
            "-1",
            "1a",
            "9223372036854775808",
            "99999999999999999999",
        ] {
            assert!(
                keyset_id(&Keyset {
                    at,
                    id: bad.to_owned()
                })
                .is_err(),
                "{bad}"
            );
        }
    }
}
