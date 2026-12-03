use std::time::Duration;

use doxland_core::jobs::{self, Kind, Outcome};
use doxland_store::{JobState, NewJob, PasteId};
use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;
use tokio::sync::watch;

use crate::common::{Actor, Harness, Signing};

#[sqlx::test(migrations = false)]
async fn views_are_deduplicated_and_flushed(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let created = h.create_ok(&alice, &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let viewer = Actor::anon();
    for _ in 0..3 {
        assert_eq!(
            h.get(&format!("/internal/v1/pastes/{id}/view"), &viewer)
                .await
                .status,
            StatusCode::OK
        );
    }
    h.get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    let owner = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    h.get(&format!("/internal/v1/pastes/{id}/view"), &owner)
        .await;
    h.get(
        &format!("/internal/v1/pastes/{id}/view"),
        &Actor::user("mod_ayse", "moderator"),
    )
    .await;
    h.get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    jobs::flush_views(&h.state).await.unwrap();
    let paste_id = PasteId::parse(&id).unwrap();
    assert_eq!(h.state.store.get_paste(&paste_id).await.unwrap().views, 2);
    jobs::flush_views(&h.state).await.unwrap();
    assert_eq!(h.state.store.get_paste(&paste_id).await.unwrap().views, 2);
}

#[sqlx::test(migrations = false)]
async fn outbox_relay_publishes_every_event_with_its_trace(pool: PgPool) {
    let h = Harness::new(pool).await;
    let parent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    for _ in 0..3 {
        let actor = Actor::user("alice_01", "user");
        let mut signing = Signing::new(
            Method::POST,
            "/internal/v1/pastes",
            &actor,
            serde_json::to_vec(&crate::common::internal_body(&json!({}))).unwrap(),
        );
        signing.traceparent = Some(parent.to_owned());
        let reply = h.signed(&signing).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    }
    let pending = h.state.store.claim_outbox(10).await.unwrap();
    assert!(pending.len() >= 3);
    for event in &pending {
        let traceparent = event.traceparent.as_deref().unwrap();
        assert!(traceparent.starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-"));
        assert!(!traceparent.contains("00f067aa0ba902b7"));
    }
    jobs::relay_outbox(&h.state).await.unwrap();
    assert!(h.state.store.claim_outbox(10).await.unwrap().is_empty());
}

#[sqlx::test(migrations = false)]
async fn scheduled_kinds_run_through_the_job_table(pool: PgPool) {
    let h = Harness::new(pool).await;
    let kinds = h.state.store.claim_due_schedules().await.unwrap().kinds;
    for kind in [
        "views.flush",
        "outbox.relay",
        "retention.run",
        "blobs.gc",
        "trending.compute",
        "stats.rollup",
        "seal.migrate",
    ] {
        assert!(kinds.iter().any(|k| k == kind), "{kind} {kinds:?}");
    }
    assert!(
        h.state
            .store
            .claim_due_schedules()
            .await
            .unwrap()
            .kinds
            .is_empty()
    );
    let owner = jobs::owner_id();
    let mut outcomes = Vec::new();
    while let Some(job) = h
        .state
        .store
        .claim_job(&owner, jobs::DEFAULT_LEASE)
        .await
        .unwrap()
    {
        assert!(Kind::parse(&job.kind).is_some(), "{}", job.kind);
        outcomes.push(jobs::run_claimed(&h.state, &owner, job).await);
    }
    assert_eq!(outcomes.len(), Kind::ALL.len());
    assert!(outcomes.iter().all(|outcome| *outcome == Outcome::Done));
    let counts = h.state.store.job_counts().await.unwrap();
    assert!(
        counts
            .iter()
            .all(|count| count.state == JobState::Done || count.count == 0)
    );
    jobs::refresh_gauges(&h.state).await;
    jobs::schedule_tick(&h.state).await;
    jobs::reap(&h.state).await;
}

#[sqlx::test(migrations = false)]
async fn failing_jobs_go_to_the_dead_letters_and_admins_retry_them(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut job = NewJob::new("test.unknown_kind");
    job.max_attempts = 1;
    let id = h.state.store.enqueue_job(&job).await.unwrap().unwrap();
    let owner = jobs::owner_id();
    let claimed = h
        .state
        .store
        .claim_job(&owner, Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, id);
    assert_eq!(
        jobs::run_claimed(&h.state, &owner, claimed).await,
        Outcome::Dead
    );
    let dead = h.state.store.get_job(id).await.unwrap();
    assert_eq!(dead.state, JobState::Dead);
    assert_eq!(dead.last_error.as_deref(), Some("unknown_kind"));

    let admin = Actor::user("root_admin", "admin");
    let listing = h.get("/internal/v1/mod/jobs?state=dead", &admin).await;
    assert_eq!(listing.status, StatusCode::OK, "{}", listing.text());
    let item = &listing.json()["items"][0];
    assert_eq!(item["id"], id);
    assert_eq!(item["state"], "dead");
    assert_eq!(item["last_error"], "unknown_kind");
    assert!(item.get("payload").is_none());
    for key in [
        "id",
        "kind",
        "state",
        "attempts",
        "max_attempts",
        "run_at",
        "last_error",
        "created_at",
        "finished_at",
    ] {
        assert!(item.get(key).is_some(), "{key}");
    }
    let moderator = Actor::user("mod_ayse", "moderator");
    assert_eq!(
        h.get("/internal/v1/mod/jobs", &moderator).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/internal/v1/mod/jobs?state=done", &admin)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let retried = h
        .post(
            &format!("/internal/v1/mod/jobs/{id}/retry"),
            &admin,
            &json!({}),
        )
        .await;
    assert_eq!(retried.status, StatusCode::OK, "{}", retried.text());
    assert_eq!(retried.json()["job"]["state"], "queued");
    assert_eq!(retried.json()["job"]["attempts"], 0);
    let again = h
        .post(
            &format!("/internal/v1/mod/jobs/{id}/retry"),
            &admin,
            &json!({}),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.code(), "invalid_transition");
    for bad in ["0", "01", "x", "99999999999999999999"] {
        let reply = h
            .post(
                &format!("/internal/v1/mod/jobs/{bad}/retry"),
                &admin,
                &json!({}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{bad}");
    }
    let audit = h.get("/internal/v1/mod/audit", &admin).await;
    assert!(
        audit.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["action"] == "job.retry")
    );
}

#[sqlx::test(migrations = false)]
async fn a_run_that_lost_its_lease_never_completes_the_job(pool: PgPool) {
    let h = Harness::new(pool).await;
    let id = h
        .state
        .store
        .enqueue_job(&NewJob::new("views.flush"))
        .await
        .unwrap()
        .unwrap();
    let owner = jobs::owner_id();
    let claimed = h
        .state
        .store
        .claim_job(&owner, Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        jobs::run_claimed(&h.state, "someone-else:1:00000000", claimed).await,
        Outcome::LeaseLost
    );
    let job = h.state.store.get_job(id).await.unwrap();
    assert_eq!(job.state, JobState::Running);
}

#[sqlx::test(migrations = false)]
async fn the_runner_stops_promptly_on_shutdown(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (stop, shutdown) = watch::channel(false);
    let handles = jobs::spawn(&h.state, &shutdown);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    stop.send(true).unwrap();
    let stopped = tokio::time::timeout(jobs::STOP_GRACE + Duration::from_secs(3), async {
        for handle in handles {
            handle.await.unwrap();
        }
    })
    .await;
    assert!(stopped.is_ok());
    let counts = h.state.store.job_counts().await.unwrap();
    assert!(
        counts
            .iter()
            .any(|count| count.state == JobState::Done && count.count > 0)
    );
}

#[sqlx::test(migrations = false)]
async fn new_work_wakes_the_runner_without_waiting_for_a_poll(pool: PgPool) {
    let h = Harness::new(pool).await;
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&h.pool)
        .await
        .unwrap();
    let (stop, shutdown) = watch::channel(false);
    let handles = jobs::spawn(&h.state, &shutdown);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alice = Actor::user("alice_01", "user");
    let started = std::time::Instant::now();
    h.create_ok(&alice, &json!({})).await;
    let relayed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let pending: i64 =
                sqlx::query_scalar("SELECT count(*) FROM outbox WHERE published_at IS NULL")
                    .fetch_one(&h.pool)
                    .await
                    .unwrap();
            if pending == 0 {
                return started.elapsed();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let relayed = relayed.expect("the outbox is relayed long before the 10 s fallback poll");
    assert!(relayed < jobs::FALLBACK_POLL / 3, "{relayed:?}");
    let synced: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind IN ('outbox.relay', 'discovery.sync') AND state = 'done'",
    )
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert!(synced >= 1, "{synced}");
    stop.send(true).unwrap();
    for handle in handles {
        tokio::time::timeout(jobs::STOP_GRACE + Duration::from_secs(3), handle)
            .await
            .unwrap()
            .unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn job_gauges_query_the_database_at_most_once_per_window(pool: PgPool) {
    let h = Harness::new(pool).await;
    let signals = jobs::Signals::new();
    assert!(jobs::refresh_gauges_when_changed(&h.state, &signals).await);
    assert!(!jobs::refresh_gauges_when_changed(&h.state, &signals).await);
    signals.changed();
    assert!(!jobs::refresh_gauges_when_changed(&h.state, &signals).await);
    let quiet = jobs::Signals::new();
    assert!(quiet.gauges_due(std::time::Instant::now()));
    assert!(!quiet.gauges_due(std::time::Instant::now() + jobs::GAUGES_EVERY));
    quiet.changed();
    assert!(quiet.gauges_due(std::time::Instant::now() + jobs::GAUGES_EVERY));
}

#[test]
fn schedule_waits_are_clamped_and_retries_are_remembered() {
    let now = time::OffsetDateTime::now_utc();
    assert_eq!(jobs::schedule_wait(None, now), jobs::SCHEDULE_WAIT_MAX);
    assert_eq!(
        jobs::schedule_wait(Some(now - time::Duration::seconds(5)), now),
        jobs::SCHEDULE_WAIT_MIN
    );
    assert_eq!(
        jobs::schedule_wait(Some(now + time::Duration::seconds(7)), now),
        Duration::from_secs(7) + jobs::SCHEDULE_SLACK
    );
    assert_eq!(
        jobs::schedule_wait(Some(now + time::Duration::hours(2)), now),
        jobs::SCHEDULE_WAIT_MAX
    );
    let signals = jobs::Signals::new();
    let start = tokio::time::Instant::now();
    assert_eq!(signals.next_due(start), None);
    signals.retry_at(start + Duration::from_secs(8));
    signals.retry_at(start + Duration::from_secs(3));
    signals.retry_at(start + Duration::from_secs(5));
    assert_eq!(
        signals.next_due(start),
        Some(start + Duration::from_secs(3))
    );
    let later = start + Duration::from_secs(4);
    assert_eq!(signals.next_due(later), Some(later));
    assert_eq!(signals.next_due(later), None);
}
