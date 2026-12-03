use doxland_store::{
    CommentModAction, NewComment, PasteId, PasteModAction, StoreError, TombstoneReason,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, moderator, owner, paste, refcount};

async fn comment_count(pool: &PgPool, id: &PasteId) -> i32 {
    sqlx::query_scalar("SELECT comment_count FROM pastes WHERE id = $1")
        .bind(id.as_str())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn view_batches_larger_than_a_chunk_are_applied_in_full(pool: PgPool) {
    let env = env(pool).await;
    let mut ids = Vec::new();
    for n in 0..3 {
        ids.push(
            env.store
                .create_paste(&paste(&format!("viewed {n}")))
                .await
                .unwrap()
                .id,
        );
    }
    let mut views: Vec<(PasteId, i64)> = (0..2500).map(|_| (PasteId::generate(), 1)).collect();
    for id in &ids {
        views.push((id.clone(), 4));
    }
    let day = OffsetDateTime::now_utc().date();
    assert_eq!(env.store.add_views(&views, day).await.unwrap(), 3);
    for id in &ids {
        assert_eq!(env.store.get_paste(id).await.unwrap().views, 4);
    }
    env.store
        .delete_paste(&ids[0], TombstoneReason::Token)
        .await
        .unwrap();
    assert_eq!(
        env.store
            .add_views(&[(ids[0].clone(), 1)], day)
            .await
            .unwrap(),
        0
    );
    let too_many: Vec<(PasteId, i64)> = (0..100_001).map(|_| (PasteId::generate(), 1)).collect();
    assert!(matches!(
        env.store.add_views(&too_many, day).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn drifted_comment_counts_are_repaired_by_retention(pool: PgPool) {
    let env = env(pool).await;
    let author = owner("writer_1");
    let meta = env.store.create_paste(&paste("discussed")).await.unwrap();
    let mut comments = Vec::new();
    for n in 0..3 {
        comments.push(
            env.store
                .add_comment(&NewComment {
                    paste_id: meta.id.clone(),
                    author: author.clone(),
                    body: format!("comment {n}"),
                    ip_hash: None,
                    envelope: None,
                })
                .await
                .unwrap(),
        );
    }
    env.store
        .moderate_comment(
            comments[0].id,
            CommentModAction::Hide,
            &moderator(),
            "noise",
        )
        .await
        .unwrap();
    assert_eq!(comment_count(&env.pool, &meta.id).await, 2);
    sqlx::query("UPDATE pastes SET comment_count = 9 WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(report.comment_counts_fixed, 1);
    assert!(!report.truncated);
    assert_eq!(comment_count(&env.pool, &meta.id).await, 2);
    sqlx::query("UPDATE pastes SET comment_count = 0 WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    env.store
        .delete_own_comment(comments[1].id, author.id)
        .await
        .unwrap();
    assert_eq!(comment_count(&env.pool, &meta.id).await, 0);
    let again = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(again.comment_counts_fixed, 1);
    assert_eq!(comment_count(&env.pool, &meta.id).await, 1);
    let clean = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(clean.comment_counts_fixed, 0);
}

#[sqlx::test(migrations = false)]
async fn drifted_blob_refcounts_are_repaired_by_collection(pool: PgPool) {
    let env = env(pool).await;
    let shared = "shared content";
    let a = env.store.create_paste(&paste(shared)).await.unwrap();
    let leaked = env.store.create_paste(&paste("leaked blob")).await.unwrap();
    env.store
        .moderate_paste(&leaked.id, PasteModAction::Purge, &admin(), "gone")
        .await
        .unwrap();
    sqlx::query("UPDATE blobs SET refcount = 7, zero_since = NULL WHERE hash = $1")
        .bind(a.blob_hash.unwrap().0)
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE blobs SET refcount = 3, zero_since = NULL WHERE hash = $1")
        .bind(leaked.blob_hash.unwrap().0)
        .execute(&env.pool)
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let report = env.store.gc_blobs(now).await.unwrap();
    assert_eq!(report.refcounts_fixed, 2);
    assert_eq!(refcount(&env.pool, a.blob_hash).await, Some(1));
    assert_eq!(refcount(&env.pool, leaked.blob_hash).await, Some(0));
    assert_eq!(report.blobs_deleted, 0);
    let later = env.store.gc_blobs(now + Duration::hours(2)).await.unwrap();
    assert_eq!(later.refcounts_fixed, 0);
    assert_eq!(later.blobs_deleted, 1);
    assert_eq!(refcount(&env.pool, leaked.blob_hash).await, None);
    sqlx::query(
        "UPDATE blobs SET refcount = 0, zero_since = now() - interval '3 hours' WHERE hash = $1",
    )
    .bind(a.blob_hash.unwrap().0)
    .execute(&env.pool)
    .await
    .unwrap();
    let rescued = env.store.gc_blobs(now + Duration::hours(4)).await.unwrap();
    assert_eq!(rescued.refcounts_fixed, 1);
    assert_eq!(rescued.blobs_deleted, 0);
    assert_eq!(refcount(&env.pool, a.blob_hash).await, Some(1));
    assert_eq!(
        env.store.read_paste_content(&a.id).await.unwrap().content,
        shared
    );
}

#[sqlx::test(migrations = false)]
async fn public_stats_are_cached_briefly_and_mod_stats_are_live(pool: PgPool) {
    let env = env(pool).await;
    env.store.create_paste(&paste("counted")).await.unwrap();
    let first = env.store.public_stats().await.unwrap();
    assert_eq!(first.active_pastes, 1);
    env.store
        .create_paste(&paste("counted later"))
        .await
        .unwrap();
    assert_eq!(env.store.public_stats().await.unwrap(), first);
    let fresh = doxland_store::Store::from_pool(
        env.pool.clone(),
        env.dir.path(),
        crate::keyd::store_keys().await,
    );
    assert_eq!(fresh.public_stats().await.unwrap().active_pastes, 2);
    assert_eq!(env.store.mod_stats().await.unwrap().active_pastes, 2);
    let concurrent = (0..16).map(|_| {
        let store = fresh.clone();
        tokio::spawn(async move { store.public_stats().await.unwrap() })
    });
    for call in concurrent {
        assert_eq!(call.await.unwrap().active_pastes, 2);
    }
}
