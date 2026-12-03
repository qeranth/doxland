use std::time::{Duration as StdDuration, Instant};

use doxland_store::{Mode, PasteModAction, Store, StoreError, TombstoneReason};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, paste, unlisted};

const TRACE: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
const OTHER: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-00";

async fn traces(pool: &PgPool) -> Vec<(String, Option<String>)> {
    sqlx::query_as("SELECT event_type, traceparent FROM outbox ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn outbox_rows_carry_the_traceparent_of_their_request(pool: PgPool) {
    let env = env(pool).await;
    let traced = env.store.scoped(Some(TRACE), None, Mode::Write);
    let meta = traced.create_paste(&paste("traced")).await.unwrap();
    traced
        .moderate_paste(&meta.id, PasteModAction::Hide, &admin(), "check")
        .await
        .unwrap();
    env.store
        .scoped(Some(OTHER), None, Mode::Write)
        .moderate_paste(&meta.id, PasteModAction::Restore, &admin(), "fine")
        .await
        .unwrap();
    traced.pin_paste(&meta.id, &admin()).await.unwrap();
    env.store.unpin_paste(&meta.id, &admin()).await.unwrap();
    traced
        .delete_paste(&meta.id, TombstoneReason::Token)
        .await
        .unwrap();
    let mut burn = paste("burn traced");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let burn = env.store.create_paste(&burn).await.unwrap();
    traced.consume(&burn.id).await.unwrap();
    let rows = traces(&env.pool).await;
    let expected: Vec<(&str, Option<&str>)> = vec![
        ("paste.created", Some(TRACE)),
        ("paste.updated", Some(TRACE)),
        ("paste.updated", Some(OTHER)),
        ("paste.updated", Some(TRACE)),
        ("paste.updated", None),
        ("paste.deleted", Some(TRACE)),
        ("paste.created", None),
        ("paste.updated", Some(TRACE)),
    ];
    assert_eq!(
        rows.iter()
            .map(|(event, trace)| (event.as_str(), trace.as_deref()))
            .collect::<Vec<_>>(),
        expected
    );
    let events = env.store.claim_outbox(100).await.unwrap();
    assert_eq!(events[0].traceparent.as_deref(), Some(TRACE));
    assert_eq!(events[4].traceparent, None);
}

#[sqlx::test(migrations = false)]
async fn invalid_traceparents_are_dropped_and_retention_uses_the_job_trace(pool: PgPool) {
    let env = env(pool).await;
    for bad in [
        "",
        "garbage",
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
        "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
    ] {
        env.store
            .scoped(Some(bad), None, Mode::Write)
            .create_paste(&paste(&format!("body {bad}")))
            .await
            .unwrap();
    }
    assert!(
        traces(&env.pool)
            .await
            .iter()
            .all(|(_, trace)| trace.is_none())
    );
    let now = OffsetDateTime::now_utc();
    let mut short = paste("expiring traced");
    short.expires_at = Some(now + Duration::minutes(5));
    let short = env.store.create_paste(&short).await.unwrap();
    env.store
        .scoped(Some(TRACE), None, Mode::Write)
        .run_retention(now + Duration::minutes(6), 1)
        .await
        .unwrap();
    let last: (String, String, Option<String>) = sqlx::query_as(
        "SELECT event_type, paste_id, traceparent FROM outbox ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        last,
        (
            "paste.deleted".to_owned(),
            short.id.as_str().to_owned(),
            Some(TRACE.to_owned())
        )
    );
    assert!(matches!(
        env.store.mark_outbox_published(&[0]).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.mark_outbox_published(&[-3, 1]).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn the_request_deadline_bounds_the_wait_for_a_connection(pool: PgPool) {
    let env = env(pool.clone()).await;
    let meta = env.store.create_paste(&paste("deadline")).await.unwrap();
    let expired = env.store.scoped(None, Some(Instant::now()), Mode::Read);
    assert!(matches!(
        expired.get_paste(&meta.id).await,
        Err(StoreError::Deadline)
    ));
    let options = (*pool.connect_options()).clone();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let narrow = Store::from_pool(
        single.clone(),
        env.dir.path(),
        crate::keyd::store_keys().await,
    );
    let held = single.acquire().await.unwrap();
    let started = Instant::now();
    let cut = narrow
        .scoped(
            None,
            Some(Instant::now() + StdDuration::from_millis(300)),
            Mode::Read,
        )
        .get_paste(&meta.id)
        .await;
    assert!(matches!(cut, Err(StoreError::Deadline)));
    assert!(started.elapsed() < StdDuration::from_secs(2));
    drop(held);
    let roomy = narrow.scoped(
        None,
        Some(Instant::now() + StdDuration::from_secs(30)),
        Mode::Read,
    );
    assert_eq!(roomy.get_paste(&meta.id).await.unwrap().id, meta.id);
    assert!(matches!(
        narrow.scoped(None, None, Mode::Read).get_paste(&meta.id).await,
        Ok(found) if found.id == meta.id
    ));
}
