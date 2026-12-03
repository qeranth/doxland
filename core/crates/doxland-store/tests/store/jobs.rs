use std::collections::HashSet;
use std::time::Duration;

use doxland_store::{
    Completion, JobSignal, JobState, NewJob, PageRequest, ReapReport, StoreError, Wake,
};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::common::{admin, audit_count, env, first_page, moderator};

const OWNER: &str = "core-1:4242:0a1b2c3d";
const OTHER: &str = "core-2:5151:deadbeef";
const LEASE: Duration = Duration::from_secs(30);

async fn expire_lease(pool: &PgPool, id: i64) {
    sqlx::query("UPDATE jobs SET lease_until = now() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}

async fn make_due(pool: &PgPool, id: i64) {
    sqlx::query("UPDATE jobs SET run_at = now() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn jobs_are_claimed_in_order_with_a_lease(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    let mut later = NewJob::new("mail.send");
    later.run_at = Some(OffsetDateTime::now_utc() + time::Duration::hours(1));
    let later = env.store.enqueue_job(&later).await.unwrap().unwrap();
    let mut first = NewJob::new("mail.send");
    first.payload = json!({"to": "someone"});
    let first = env.store.enqueue_job(&first).await.unwrap().unwrap();
    let second = env
        .store
        .enqueue_job(&NewJob::new("views.flush"))
        .await
        .unwrap()
        .unwrap();
    let claimed = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(claimed.id, first);
    assert_eq!(claimed.kind, "mail.send");
    assert_eq!(claimed.payload, json!({"to": "someone"}));
    assert_eq!(claimed.attempts, 1);
    assert_eq!(claimed.lease, LEASE);
    assert!(claimed.lease_until > claimed.claimed_at);
    let scheduled = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(scheduled.id, second);
    assert_eq!(scheduled.lease, Duration::from_secs(25));
    assert!(env.store.claim_job(OWNER, LEASE).await.unwrap().is_none());
    let job = env.store.get_job(later).await.unwrap();
    assert_eq!(job.state, JobState::Queued);
    let running = env.store.get_job(first).await.unwrap();
    assert_eq!(running.state, JobState::Running);
    assert!(running.lease_until.is_some());
}

#[sqlx::test(migrations = false)]
async fn only_the_lease_owner_can_extend_or_finish(pool: PgPool) {
    let env = env(pool).await;
    let id = env
        .store
        .enqueue_job(&NewJob::new("mail.send"))
        .await
        .unwrap()
        .unwrap();
    sqlx::query("DELETE FROM jobs WHERE id <> $1")
        .bind(id)
        .execute(&env.pool)
        .await
        .unwrap();
    let claimed = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(claimed.id, id);
    assert!(!env.store.heartbeat_job(id, OTHER, LEASE).await.unwrap());
    assert!(env.store.heartbeat_job(id, OWNER, LEASE).await.unwrap());
    assert_eq!(
        env.store.complete_job(id, OTHER).await.unwrap(),
        Completion::LeaseLost
    );
    assert_eq!(
        env.store
            .fail_job(id, OTHER, "timeout", Duration::from_secs(1))
            .await
            .unwrap(),
        None
    );
    expire_lease(&env.pool, id).await;
    assert!(!env.store.heartbeat_job(id, OWNER, LEASE).await.unwrap());
    assert_eq!(
        env.store.complete_job(id, OWNER).await.unwrap(),
        Completion::Done
    );
    let done = env.store.get_job(id).await.unwrap();
    assert_eq!(done.state, JobState::Done);
    assert!(done.finished_at.is_some() && done.lease_until.is_none());
    assert_eq!(
        env.store.complete_job(id, OWNER).await.unwrap(),
        Completion::LeaseLost
    );
    assert!(!env.store.heartbeat_job(id, OWNER, LEASE).await.unwrap());
}

#[sqlx::test(migrations = false)]
async fn failures_back_off_and_end_in_the_dead_letter_queue(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    let mut job = NewJob::new("mail.send");
    job.max_attempts = 2;
    let id = env.store.enqueue_job(&job).await.unwrap().unwrap();
    env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    let state = env
        .store
        .fail_job(id, OWNER, "smtp_timeout", Duration::from_mins(2))
        .await
        .unwrap();
    assert_eq!(state, Some(JobState::Queued));
    let queued = env.store.get_job(id).await.unwrap();
    assert_eq!(queued.last_error.as_deref(), Some("smtp_timeout"));
    assert!(queued.run_at > OffsetDateTime::now_utc() + time::Duration::seconds(100));
    assert!(env.store.claim_job(OWNER, LEASE).await.unwrap().is_none());
    make_due(&env.pool, id).await;
    let again = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(again.attempts, 2);
    let state = env
        .store
        .fail_job(id, OWNER, "smtp_timeout", Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(state, Some(JobState::Dead));
    let dead = env.store.get_job(id).await.unwrap();
    assert!(dead.finished_at.is_some());
    for (code, delay) in [
        ("Bad Code", Duration::ZERO),
        ("", Duration::ZERO),
        ("timeout", Duration::from_secs(601)),
    ] {
        assert!(matches!(
            env.store.fail_job(id, OWNER, code, delay).await,
            Err(StoreError::Invalid(_))
        ));
    }
}

#[sqlx::test(migrations = false)]
async fn the_reaper_requeues_or_buries_expired_leases(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("DELETE FROM jobs")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    let retry = env
        .store
        .enqueue_job(&NewJob::new("mail.send"))
        .await
        .unwrap()
        .unwrap();
    let mut once = NewJob::new("mail.send");
    once.max_attempts = 1;
    let once = env.store.enqueue_job(&once).await.unwrap().unwrap();
    let alive = env
        .store
        .enqueue_job(&NewJob::new("mail.send"))
        .await
        .unwrap()
        .unwrap();
    for _ in 0..3 {
        env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    }
    expire_lease(&env.pool, retry).await;
    expire_lease(&env.pool, once).await;
    let report = env.store.reap_jobs().await.unwrap();
    assert_eq!((report.requeued, report.dead), (1, 1));
    let requeued = env.store.get_job(retry).await.unwrap();
    assert_eq!(requeued.state, JobState::Queued);
    assert_eq!(requeued.last_error.as_deref(), Some("lease_expired"));
    assert!(requeued.run_at > OffsetDateTime::now_utc());
    assert_eq!(env.store.get_job(once).await.unwrap().state, JobState::Dead);
    assert_eq!(
        env.store.get_job(alive).await.unwrap().state,
        JobState::Running
    );
    assert_eq!(
        env.store.complete_job(retry, OWNER).await.unwrap(),
        Completion::LeaseLost
    );
    assert_eq!(env.store.reap_jobs().await.unwrap(), ReapReport::default());
}

#[sqlx::test(migrations = false)]
async fn schedules_enqueue_each_kind_once_across_processes(pool: PgPool) {
    let env = env(pool).await;
    let calls = (0..8).map(|_| {
        let store = env.store.clone();
        tokio::spawn(async move { store.claim_due_schedules().await.unwrap().kinds })
    });
    let mut kinds = Vec::new();
    for call in calls {
        kinds.extend(call.await.unwrap());
    }
    kinds.sort();
    let round_six = [
        "badges.award",
        "best.compute",
        "blobs.gc",
        "contest.tick",
        "discovery.sync",
        "intel.backfill",
        "notify.prune",
        "outbox.relay",
        "retention.run",
        "seal.migrate",
        "similar.index",
        "social.fanout",
        "stats.rollup",
        "stats.users",
        "trending.compute",
        "views.flush",
    ];
    let mut expected: Vec<String> =
        sqlx::query_scalar("SELECT kind FROM job_schedules ORDER BY kind")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    expected.sort();
    assert_eq!(kinds, expected);
    for kind in round_six {
        assert!(kinds.iter().any(|found| found == kind), "{kind}");
    }
    assert!(
        env.store
            .claim_due_schedules()
            .await
            .unwrap()
            .kinds
            .is_empty()
    );
    sqlx::query("UPDATE job_schedules SET next_run_at = now() - interval '1 second'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(
        env.store
            .claim_due_schedules()
            .await
            .unwrap()
            .kinds
            .is_empty()
    );
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE state = 'queued'")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(queued, i64::try_from(kinds.len()).unwrap());
    let mut dedupe = NewJob::new("views.flush");
    dedupe.dedupe_key = Some("views.flush".to_owned());
    assert_eq!(env.store.enqueue_job(&dedupe).await.unwrap(), None);
    let next_runs: Vec<OffsetDateTime> =
        sqlx::query_scalar("SELECT next_run_at FROM job_schedules ORDER BY kind")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert!(next_runs.iter().all(|at| *at > OffsetDateTime::now_utc()));
}

#[sqlx::test(migrations = false)]
async fn concurrent_claimers_never_share_a_job(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    for _ in 0..40 {
        env.store
            .enqueue_job(&NewJob::new("mail.send"))
            .await
            .unwrap()
            .unwrap();
    }
    let workers = (0..8).map(|n| {
        let store = env.store.clone();
        tokio::spawn(async move {
            let owner = format!("worker-{n}:1:0000000{n}");
            let mut mine = Vec::new();
            while let Some(job) = store.claim_job(&owner, LEASE).await.unwrap() {
                assert_eq!(
                    store.complete_job(job.id, &owner).await.unwrap(),
                    Completion::Done
                );
                mine.push(job.id);
            }
            mine
        })
    });
    let mut all = Vec::new();
    for worker in workers {
        all.extend(worker.await.unwrap());
    }
    let unique: HashSet<i64> = all.iter().copied().collect();
    assert_eq!(all.len(), 40);
    assert_eq!(unique.len(), 40);
}

#[sqlx::test(migrations = false)]
async fn dead_jobs_can_be_retried_by_admins_and_are_audited(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    let mut job = NewJob::new("retention.run");
    job.dedupe_key = Some("retention.run".to_owned());
    job.max_attempts = 1;
    let id = env.store.enqueue_job(&job).await.unwrap().unwrap();
    assert!(matches!(
        env.store.retry_job(id, &admin()).await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(
        env.store
            .fail_job(id, OWNER, "boom", Duration::ZERO)
            .await
            .unwrap(),
        Some(JobState::Dead)
    );
    assert!(matches!(
        env.store.retry_job(id, &moderator()).await,
        Err(StoreError::Invalid(_))
    ));
    let replacement = env.store.enqueue_job(&job).await.unwrap().unwrap();
    assert!(matches!(
        env.store.retry_job(id, &admin()).await,
        Err(StoreError::Conflict("duplicate"))
    ));
    sqlx::query("DELETE FROM jobs WHERE id = $1")
        .bind(replacement)
        .execute(&env.pool)
        .await
        .unwrap();
    let before = audit_count(&env.pool).await;
    let retried = env.store.retry_job(id, &admin()).await.unwrap();
    assert_eq!(retried.state, JobState::Queued);
    assert_eq!(retried.attempts, 0);
    assert!(retried.finished_at.is_none());
    assert_eq!(audit_count(&env.pool).await, before + 1);
    let (action, target_type, target_id): (String, String, String) = sqlx::query_as(
        "SELECT action, target_type, target_id FROM mod_audit ORDER BY seq DESC LIMIT 1",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        (action.as_str(), target_type.as_str()),
        ("job.retry", "job")
    );
    assert_eq!(target_id, id.to_string());
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
    assert!(matches!(
        env.store.retry_job(i64::MAX, &admin()).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn job_listings_page_newest_first_and_counts_group(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("DELETE FROM jobs")
        .execute(&env.pool)
        .await
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(
            env.store
                .enqueue_job(&NewJob::new("mail.send"))
                .await
                .unwrap()
                .unwrap(),
        );
    }
    let first = env
        .store
        .list_jobs(JobState::Queued, &first_page(2))
        .await
        .unwrap();
    assert_eq!(
        first.items.iter().map(|job| job.id).collect::<Vec<_>>(),
        vec![ids[4], ids[3]]
    );
    let second = env
        .store
        .list_jobs(
            JobState::Queued,
            &PageRequest {
                after: first.next.clone(),
                limit: 2,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        second.items.iter().map(|job| job.id).collect::<Vec<_>>(),
        vec![ids[2], ids[1]]
    );
    assert!(
        env.store
            .list_jobs(JobState::Dead, &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let mut bad = first.next.clone().unwrap();
    bad.id = "01".to_owned();
    assert!(matches!(
        env.store
            .list_jobs(
                JobState::Queued,
                &PageRequest {
                    after: Some(bad),
                    limit: 2
                }
            )
            .await,
        Err(StoreError::Invalid(_))
    ));
    env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    let counts = env.store.job_counts().await.unwrap();
    let summary: Vec<(String, JobState, i64)> = counts
        .into_iter()
        .map(|count| (count.kind, count.state, count.count))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("mail.send".to_owned(), JobState::Queued, 4),
            ("mail.send".to_owned(), JobState::Running, 1),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn invalid_job_input_is_refused(pool: PgPool) {
    let env = env(pool).await;
    assert!(matches!(
        env.store.enqueue_job(&NewJob::new("Bad Kind")).await,
        Err(StoreError::Invalid(_))
    ));
    for owner in ["", "has space", &"o".repeat(65)] {
        assert!(matches!(
            env.store.claim_job(owner, LEASE).await,
            Err(StoreError::Invalid(_))
        ));
    }
    for lease in [Duration::ZERO, Duration::from_secs(3601)] {
        assert!(matches!(
            env.store.claim_job(OWNER, lease).await,
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            env.store.heartbeat_job(1, OWNER, lease).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert!(matches!(
        env.store.get_job(0).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.get_job(i64::MAX).await,
        Err(StoreError::NotFound)
    ));
}

async fn job_row(pool: &PgPool, id: i64) -> (String, bool, i32) {
    sqlx::query_as("SELECT state, rerun, attempts FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_wake_while_a_kind_runs_runs_it_once_more(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        env.store.wake_job("outbox.relay").await.unwrap(),
        Wake::Queued
    );
    assert_eq!(
        env.store.wake_job("outbox.relay").await.unwrap(),
        Wake::Pending
    );
    let claimed = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(claimed.kind, "outbox.relay");
    assert_eq!(
        env.store.complete_job(claimed.id, OWNER).await.unwrap(),
        Completion::Done
    );
    assert_eq!(
        env.store.wake_job("outbox.relay").await.unwrap(),
        Wake::Queued
    );
    let running = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(
        env.store.wake_job("outbox.relay").await.unwrap(),
        Wake::Rerun
    );
    assert_eq!(
        job_row(&env.pool, running.id).await,
        ("running".to_owned(), true, 1)
    );
    assert_eq!(
        env.store.complete_job(running.id, OWNER).await.unwrap(),
        Completion::Requeued
    );
    assert_eq!(
        job_row(&env.pool, running.id).await,
        ("queued".to_owned(), false, 0)
    );
    let again = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(again.id, running.id);
    assert_eq!(
        env.store.complete_job(again.id, OWNER).await.unwrap(),
        Completion::Done
    );
    assert_eq!(
        env.store.get_job(again.id).await.unwrap().state,
        JobState::Done
    );
    assert!(matches!(
        env.store.wake_job("Not A Kind").await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn a_paused_kind_ignores_wakes_and_failures_clear_the_rerun_mark(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE job_schedules SET every_seconds = 86400 WHERE kind = 'intel.backfill'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        env.store.wake_job("intel.backfill").await.unwrap(),
        Wake::Pending
    );
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'intel.backfill'")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
    assert_eq!(
        env.store.wake_job("discovery.sync").await.unwrap(),
        Wake::Queued
    );
    let running = env.store.claim_job(OWNER, LEASE).await.unwrap().unwrap();
    assert_eq!(
        env.store.wake_job("discovery.sync").await.unwrap(),
        Wake::Rerun
    );
    assert_eq!(
        env.store
            .fail_job(
                running.id,
                OWNER,
                "discovery_failed",
                Duration::from_secs(5)
            )
            .await
            .unwrap(),
        Some(JobState::Queued)
    );
    assert_eq!(
        job_row(&env.pool, running.id).await,
        ("queued".to_owned(), false, 1)
    );
}

async fn next_signal(listener: &mut doxland_store::JobListener) -> JobSignal {
    tokio::time::timeout(Duration::from_secs(5), listener.next())
        .await
        .expect("a notification arrives")
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn work_tables_and_new_jobs_notify_the_listener(pool: PgPool) {
    let env = env(pool).await;
    let mut listener = env.store.job_listener().await.unwrap();
    sqlx::query(
        "INSERT INTO outbox (event_type, paste_id, payload) VALUES ('paste.created', 'Ab3dE5gH9jK1', '{}'), ('paste.updated', 'Ab3dE5gH9jK1', '{}')",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        next_signal(&mut listener).await,
        JobSignal::Wake("outbox.relay".to_owned())
    );
    sqlx::query("INSERT INTO channel_feed (paste_id, cause) VALUES ('Ab3dE5gH9jK1', 'created')")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        next_signal(&mut listener).await,
        JobSignal::Wake("discovery.sync".to_owned())
    );
    sqlx::query("INSERT INTO outbox (event_type, paste_id, payload) SELECT 'paste.created', 'Ab3dE5gH9jK1', '{}' WHERE false")
        .execute(&env.pool)
        .await
        .unwrap();
    env.store
        .enqueue_job(&NewJob::new("mail.send"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_signal(&mut listener).await, JobSignal::Claim);
    let mut held = env.pool.begin().await.unwrap();
    sqlx::query("INSERT INTO channel_feed (paste_id, cause) VALUES ('Ab3dE5gH9jK1', 'edited')")
        .execute(&mut *held)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(300), listener.next())
            .await
            .is_err()
    );
    held.rollback().await.unwrap();
    assert_eq!(
        env.store.wake_job("social.fanout").await.unwrap(),
        Wake::Queued
    );
    assert_eq!(next_signal(&mut listener).await, JobSignal::Claim);
}

#[sqlx::test(migrations = false)]
async fn schedules_align_to_their_period_and_report_the_next_due_time(pool: PgPool) {
    let env = env(pool).await;
    let before = OffsetDateTime::now_utc();
    let tick = env.store.claim_due_schedules().await.unwrap();
    assert!(!tick.kinds.is_empty());
    let next = tick.next_due.unwrap();
    assert!(next > before);
    let rows: Vec<(i32, OffsetDateTime)> =
        sqlx::query_as("SELECT every_seconds, next_run_at FROM job_schedules")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    for (every, at) in &rows {
        assert_eq!(at.unix_timestamp() % i64::from(*every), 0, "{every} {at}");
        assert_eq!(at.nanosecond(), 0);
        assert!(*at > before && *at <= before + time::Duration::seconds(i64::from(*every) + 1));
    }
    assert_eq!(next, rows.iter().map(|(_, at)| *at).min().unwrap());
    let quiet = env.store.claim_due_schedules().await.unwrap();
    assert!(quiet.kinds.is_empty());
    assert_eq!(quiet.next_due, Some(next));
    let schedules: Vec<(String, i32)> =
        sqlx::query_as("SELECT kind, every_seconds FROM job_schedules ORDER BY kind")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    for (kind, every) in [
        ("outbox.relay", 60),
        ("media.process", 60),
        ("discovery.sync", 300),
        ("social.fanout", 300),
        ("intel.backfill", 300),
        ("similar.index", 300),
        ("seal.migrate", 600),
        ("views.flush", 30),
        ("retention.run", 60),
    ] {
        assert!(
            schedules.contains(&(kind.to_owned(), every)),
            "{kind} {schedules:?}"
        );
    }
}
