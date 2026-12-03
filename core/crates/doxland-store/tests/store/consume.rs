use std::collections::BTreeSet;

use doxland_store::{NewPaste, PasteId, PasteModAction, PasteStatus, StoreError, TombstoneReason};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, first_page, noise, outbox_types, paste, refcount, unlisted};

fn burn(content: &str) -> NewPaste {
    let mut new = paste(content);
    new.burn_after_read = true;
    new.comments_enabled = false;
    new.searchable = false;
    let new = unlisted(new);
    unlisted(new)
}

fn limited(content: &str, views: i32) -> NewPaste {
    let mut new = paste(content);
    new.max_views = Some(views);
    new.comments_enabled = false;
    new.searchable = false;
    unlisted(new)
}

async fn past_grace(pool: &PgPool, id: &PasteId) {
    sqlx::query(
        "UPDATE pastes SET created_at = created_at - interval '10 minutes', \
         consumed_at = consumed_at - interval '61 seconds' WHERE id = $1",
    )
    .bind(id.as_str())
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_burn_paste_is_consumed_once_and_kept_through_the_grace_window(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&burn("read me once")).await.unwrap();
    assert!(matches!(
        env.store.pin_paste(&meta.id, &admin()).await,
        Err(StoreError::Conflict("not_pinnable"))
    ));
    let served = env.store.consume(&meta.id).await.unwrap();
    assert_eq!(served.content.content, "read me once");
    assert_eq!((served.unit, served.last), (1, true));
    assert_eq!(served.content.meta.status, PasteStatus::Active);
    assert!(served.content.meta.consumed_at.is_some());
    assert!(!served.content.meta.listable());
    assert!(matches!(
        env.store.consume(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Burned))
    ));
    let grace = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(grace.status, PasteStatus::Active);
    assert!(!grace.pinned);
    assert_eq!(
        env.store
            .read_paste_content(&meta.id)
            .await
            .unwrap()
            .content,
        "read me once"
    );
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(1));
    assert!(env.store.pinned().await.unwrap().is_empty());
    past_grace(&env.pool, &meta.id).await;
    let lazy = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(lazy.status, PasteStatus::Deleted);
    assert_eq!(lazy.tombstone_reason, Some(TombstoneReason::Burned));
    assert!(lazy.blob_hash.is_none() && lazy.title.is_empty());
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Burned))
    ));
    assert!(matches!(
        env.store.consume(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Burned))
    ));
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(report.consumed, 1);
    let stored = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(
        (
            stored.status,
            stored.tombstone_reason,
            stored.status_changed_at
        ),
        (lazy.status, lazy.tombstone_reason, lazy.status_changed_at)
    );
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(0));
    assert_eq!(
        outbox_types(&env.pool, &meta.id).await,
        vec!["paste.created", "paste.updated", "paste.deleted"]
    );
}

#[sqlx::test(migrations = false)]
async fn exactly_n_of_fifty_concurrent_consumers_receive_a_unit(pool: PgPool) {
    let env = env(pool).await;
    for (views, content) in [
        (None, "burn race".to_owned()),
        (Some(1), "one view".to_owned()),
        (Some(3), "three views".to_owned()),
        (Some(10), noise(300_000)),
    ] {
        let new = match views {
            None => burn(&content),
            Some(views) => limited(&content, views),
        };
        let meta = env.store.create_paste(&new).await.unwrap();
        let mut tasks = Vec::new();
        for _ in 0..50 {
            let store = env.store.clone();
            let id = meta.id.clone();
            tasks.push(tokio::spawn(async move { store.consume(&id).await }));
        }
        let mut units = BTreeSet::new();
        let mut last = 0;
        let mut gone = 0;
        for task in tasks {
            match task.await.unwrap() {
                Ok(consumed) => {
                    assert_eq!(consumed.content.content, content);
                    assert!(units.insert(consumed.unit));
                    last += usize::from(consumed.last);
                }
                Err(StoreError::Gone(TombstoneReason::Burned | TombstoneReason::ViewLimit)) => {
                    gone += 1;
                }
                Err(other) => panic!("unexpected {other:?}"),
            }
        }
        let expected = usize::try_from(views.unwrap_or(1)).unwrap();
        assert_eq!(units.len(), expected);
        assert_eq!(
            units,
            (1..=i32::try_from(expected).unwrap()).collect::<BTreeSet<_>>()
        );
        assert_eq!((last, gone), (1, 50 - expected));
        let after = env.store.get_paste(&meta.id).await.unwrap();
        assert_eq!(after.views_consumed, views.unwrap_or(0));
        assert_eq!(after.views_left(), views.map(|_| 0));
        let consumed_events: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM outbox WHERE paste_id = $1 AND payload ->> 'change' = 'consumed'",
        )
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
        assert_eq!(consumed_events, 1);
    }
}

#[sqlx::test(migrations = false)]
async fn view_limited_pastes_count_units_and_stay_unlisted(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&limited("open three times", 3))
        .await
        .unwrap();
    assert_eq!(meta.views_left(), Some(3));
    assert!(meta.ephemeral() && !meta.listable());
    let archive = env.store.archive(None, &first_page(10)).await.unwrap();
    assert!(archive.items.iter().all(|item| item.id != meta.id));
    for unit in 1..=3 {
        let consumed = env.store.consume(&meta.id).await.unwrap();
        assert_eq!(consumed.unit, unit);
        assert_eq!(consumed.last, unit == 3);
        assert_eq!(
            consumed.content.meta.views_left(),
            Some(if unit == 3 { 0 } else { 3 - unit })
        );
    }
    assert!(matches!(
        env.store.consume(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::ViewLimit))
    ));
    let archive = env.store.archive(None, &first_page(10)).await.unwrap();
    assert!(archive.items.iter().all(|item| item.id != meta.id));
    past_grace(&env.pool, &meta.id).await;
    let lazy = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(lazy.tombstone_reason, Some(TombstoneReason::ViewLimit));
    let consumed_at: OffsetDateTime =
        sqlx::query_scalar("SELECT consumed_at FROM pastes WHERE id = $1")
            .bind(meta.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(
        lazy.status_changed_at,
        Some(consumed_at + Duration::seconds(60))
    );
}

#[sqlx::test(migrations = false)]
async fn expiry_inside_the_grace_window_wins_in_reads_and_in_retention(pool: PgPool) {
    let env = env(pool).await;
    let mut new = limited("expiring during grace", 1);
    new.expires_at = Some(OffsetDateTime::now_utc() + Duration::minutes(5));
    let meta = env.store.create_paste(&new).await.unwrap();
    env.store.consume(&meta.id).await.unwrap();
    sqlx::query(
        "UPDATE pastes SET created_at = created_at - interval '10 minutes', \
         consumed_at = consumed_at - interval '61 seconds', \
         expires_at = consumed_at - interval '31 seconds' WHERE id = $1",
    )
    .bind(meta.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    let lazy = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(lazy.tombstone_reason, Some(TombstoneReason::Expired));
    assert_eq!(lazy.status_changed_at, lazy.expires_at);
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!((report.expired, report.consumed), (1, 0));
    let stored = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(stored.tombstone_reason, Some(TombstoneReason::Expired));
    assert_eq!(stored.status_changed_at, lazy.status_changed_at);
}

#[sqlx::test(migrations = false)]
async fn only_active_ephemeral_pastes_can_be_consumed(pool: PgPool) {
    let env = env(pool).await;
    let normal = env.store.create_paste(&paste("normal")).await.unwrap();
    assert!(matches!(
        env.store.consume(&normal.id).await,
        Err(StoreError::Conflict("not_burn_after_read"))
    ));
    for new in [burn("under review"), limited("limited review", 5)] {
        let hidden = env.store.create_paste(&new).await.unwrap();
        env.store
            .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
            .await
            .unwrap();
        assert!(matches!(
            env.store.consume(&hidden.id).await,
            Err(StoreError::NotFound)
        ));
        let row = env.store.get_paste(&hidden.id).await.unwrap();
        assert_eq!((row.status, row.views_consumed), (PasteStatus::Hidden, 0));
    }
    assert!(matches!(
        env.store.consume(&PasteId::generate()).await,
        Err(StoreError::NotFound)
    ));
    let mut both = limited("both", 2);
    both.burn_after_read = true;
    let mut chatty = limited("chatty", 2);
    chatty.comments_enabled = true;
    let mut indexed = limited("indexed", 2);
    indexed.searchable = true;
    for bad in [
        both,
        chatty,
        indexed,
        limited("zero", 0),
        limited("too many", 1001),
    ] {
        assert!(matches!(
            env.store.create_paste(&bad).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert!(env.store.create_paste(&limited("max", 1000)).await.is_ok());
}
