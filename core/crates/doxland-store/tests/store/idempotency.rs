use doxland_store::{BlobHash, HashKind, NewBlockedHash, NewIdempotency, PasteId, StoreError};
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, outbox_types, owned, owner, paste, refcount};

const SCOPE: &str = "ip:0123456789abcdef0123456789abcdef";
const USER_SCOPE: &str = "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";

fn key(n: u8) -> [u8; 32] {
    [n; 32]
}

fn record(paste_id: &PasteId, token: bool) -> NewIdempotency {
    NewIdempotency {
        fingerprint: [5u8; 32],
        paste_id: paste_id.clone(),
        response: json!({"paste": {"id": paste_id.as_str()}}),
        token_box: token.then_some([6u8; 32]),
    }
}

async fn stored_keys(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM idempotency_keys")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_key_is_recorded_with_its_paste_and_replayed(pool: PgPool) {
    let env = env(pool).await;
    let mut tx = env.store.begin_idempotent(SCOPE, &key(1)).await.unwrap();
    assert!(tx.existing().await.unwrap().is_none());
    let meta = tx.create_paste(&paste("idempotent body")).await.unwrap();
    tx.commit(&record(&meta.id, true)).await.unwrap();
    let mut again = env.store.begin_idempotent(SCOPE, &key(1)).await.unwrap();
    let existing = again.existing().await.unwrap().unwrap();
    assert_eq!(existing.paste_id, meta.id);
    assert_eq!(existing.fingerprint, [5u8; 32]);
    assert_eq!(existing.token_box, Some([6u8; 32]));
    assert_eq!(
        existing.response,
        json!({"paste": {"id": meta.id.as_str()}})
    );
    drop(again);
    let (expires, created): (OffsetDateTime, OffsetDateTime) =
        sqlx::query_as("SELECT expires_at, created_at FROM idempotency_keys WHERE scope = $1")
            .bind(SCOPE)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(expires - created, Duration::hours(24));
    let mut other_scope = env
        .store
        .begin_idempotent(USER_SCOPE, &key(1))
        .await
        .unwrap();
    assert!(other_scope.existing().await.unwrap().is_none());
    let debug = format!("{existing:?}");
    assert!(!debug.contains("[6, 6"));
}

#[sqlx::test(migrations = false)]
async fn a_key_in_use_is_refused_until_its_transaction_ends(pool: PgPool) {
    let env = env(pool).await;
    let first = env.store.begin_idempotent(SCOPE, &key(2)).await.unwrap();
    assert!(matches!(
        env.store.begin_idempotent(SCOPE, &key(2)).await,
        Err(StoreError::Conflict("idempotency_in_progress"))
    ));
    let unrelated = env.store.begin_idempotent(SCOPE, &key(3)).await.unwrap();
    drop(unrelated);
    drop(first);
    let mut retry = env.store.begin_idempotent(SCOPE, &key(2)).await.unwrap();
    assert!(retry.existing().await.unwrap().is_none());
}

#[sqlx::test(migrations = false)]
async fn dropping_the_transaction_leaves_nothing_behind(pool: PgPool) {
    let env = env(pool).await;
    let mut tx = env.store.begin_idempotent(SCOPE, &key(4)).await.unwrap();
    let meta = tx.create_paste(&paste("rolled back body")).await.unwrap();
    drop(tx);
    assert!(matches!(
        env.store.get_paste(&meta.id).await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, None);
    assert!(outbox_types(&env.pool, &meta.id).await.is_empty());
    assert_eq!(stored_keys(&env.pool).await, 0);
}

#[sqlx::test(migrations = false)]
async fn id_collisions_and_blocked_content_keep_the_transaction_usable(pool: PgPool) {
    let env = env(pool).await;
    let existing = env.store.create_paste(&paste("taken id")).await.unwrap();
    let blocked = "blocked inside idempotency";
    env.store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Exact,
                hash: BlobHash::of(blocked.as_bytes()),
                reason: "test".to_owned(),
                source_paste: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    let mut tx = env.store.begin_idempotent(SCOPE, &key(5)).await.unwrap();
    let mut colliding = paste("collision body");
    colliding.id = existing.id.clone();
    assert!(matches!(
        tx.create_paste(&colliding).await,
        Err(StoreError::Conflict("id"))
    ));
    assert!(matches!(
        tx.create_paste(&paste(blocked)).await,
        Err(StoreError::BlockedContent)
    ));
    colliding.id = PasteId::generate();
    let meta = tx.create_paste(&colliding).await.unwrap();
    assert!(matches!(
        tx.create_paste(&paste("second paste")).await,
        Err(StoreError::Invalid(_))
    ));
    tx.commit(&record(&meta.id, true)).await.unwrap();
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(1));
    assert_eq!(outbox_types(&env.pool, &meta.id).await, ["paste.created"]);
}

#[sqlx::test(migrations = false)]
async fn records_must_describe_the_paste_they_were_created_with(pool: PgPool) {
    let env = env(pool).await;
    let tx = env.store.begin_idempotent(SCOPE, &key(6)).await.unwrap();
    assert!(matches!(
        tx.commit(&record(&PasteId::generate(), false)).await,
        Err(StoreError::Invalid(_))
    ));
    let alice = owner("alice_01");
    let cases = [
        (true, false, json!({"paste": {}})),
        (false, true, json!({"paste": {}})),
        (false, false, json!({"paste": {"delete_token": "dlt_x"}})),
        (false, false, json!(["not an object"])),
    ];
    for (n, (mismatch, token, response)) in cases.into_iter().enumerate() {
        let mut tx = env
            .store
            .begin_idempotent(SCOPE, &key(10 + u8::try_from(n).unwrap()))
            .await
            .unwrap();
        let meta = tx
            .create_paste(&owned(paste(&format!("owned body {n}")), &alice))
            .await
            .unwrap();
        let attempt = NewIdempotency {
            fingerprint: [1u8; 32],
            paste_id: if mismatch {
                PasteId::generate()
            } else {
                meta.id.clone()
            },
            response,
            token_box: token.then_some([2u8; 32]),
        };
        assert!(
            matches!(tx.commit(&attempt).await, Err(StoreError::Invalid(_))),
            "{n}"
        );
        assert!(matches!(
            env.store.get_paste(&meta.id).await,
            Err(StoreError::NotFound)
        ));
    }
    assert_eq!(stored_keys(&env.pool).await, 0);
    for scope in [
        "",
        "ip:short",
        "k:not-a-uuid-at-all-not-a-uuid-at-all",
        "u:0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B",
    ] {
        assert!(matches!(
            env.store.begin_idempotent(scope, &key(1)).await,
            Err(StoreError::Invalid(_))
        ));
    }
}

#[sqlx::test(migrations = false)]
async fn expired_keys_are_reusable_and_retention_and_cascades_remove_rows(pool: PgPool) {
    let env = env(pool).await;
    let mut tx = env.store.begin_idempotent(SCOPE, &key(7)).await.unwrap();
    let first = tx.create_paste(&paste("first use")).await.unwrap();
    tx.commit(&record(&first.id, true)).await.unwrap();
    sqlx::query(
        "UPDATE idempotency_keys SET created_at = now() - interval '25 hours', \
         expires_at = now() - interval '1 hour'",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    let mut reuse = env.store.begin_idempotent(SCOPE, &key(7)).await.unwrap();
    assert!(reuse.existing().await.unwrap().is_none());
    let second = reuse.create_paste(&paste("second use")).await.unwrap();
    reuse.commit(&record(&second.id, true)).await.unwrap();
    let mut check = env.store.begin_idempotent(SCOPE, &key(7)).await.unwrap();
    assert_eq!(check.existing().await.unwrap().unwrap().paste_id, second.id);
    drop(check);
    let mut tx = env.store.begin_idempotent(SCOPE, &key(8)).await.unwrap();
    let third = tx.create_paste(&paste("third use")).await.unwrap();
    tx.commit(&record(&third.id, true)).await.unwrap();
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc() + Duration::hours(25), 1)
        .await
        .unwrap();
    assert_eq!(report.idempotency_keys_deleted, 2);
    assert_eq!(stored_keys(&env.pool).await, 0);
    let mut tx = env.store.begin_idempotent(SCOPE, &key(9)).await.unwrap();
    let doomed = tx.create_paste(&paste("cascade use")).await.unwrap();
    tx.commit(&record(&doomed.id, true)).await.unwrap();
    sqlx::query("DELETE FROM pastes WHERE id = $1")
        .bind(doomed.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored_keys(&env.pool).await, 0);
}

#[sqlx::test(migrations = false)]
async fn an_idempotent_create_needs_only_its_own_connection(pool: PgPool) {
    let env = env(pool).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(2))
        .connect_with((*env.pool.connect_options()).clone())
        .await
        .unwrap();
    let store =
        doxland_store::Store::from_pool(single, env.dir.path(), crate::keyd::store_keys().await);
    let workers = (0..4u8).map(|n| {
        let store = store.clone();
        tokio::spawn(async move {
            let mut tx = store.begin_idempotent(SCOPE, &key(40 + n)).await.unwrap();
            assert!(tx.existing().await.unwrap().is_none());
            let meta = tx
                .create_paste(&paste(&format!("single connection {n}")))
                .await
                .unwrap();
            tx.commit(&record(&meta.id, true)).await.unwrap();
        })
    });
    for worker in workers {
        worker.await.unwrap();
    }
    assert_eq!(stored_keys(&env.pool).await, 4);
}
