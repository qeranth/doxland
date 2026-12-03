use doxland_store::social::{DirectoryPush, DirectoryState};
use doxland_store::{PageRequest, StoreError, UserId, Username};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::env;
use crate::social_fixtures::{block_sealer, keys, member, notifications_of, rotated};

fn first(limit: u32) -> PageRequest {
    PageRequest { after: None, limit }
}

#[sqlx::test(migrations = false)]
async fn directory_pushes_compare_and_set_and_bans_cut_follows(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let a = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    store.follow(&keys(), a.id, b.id, true).await.unwrap();
    store.follow(&keys(), b.id, a.id, true).await.unwrap();
    let push = |version, state, name: &str| DirectoryPush {
        user_id: a.id,
        username: Username::parse(name).unwrap(),
        state,
        joined_at: OffsetDateTime::now_utc() - Duration::days(30),
        version,
        role: None,
    };
    let stale = store
        .directory_push(&push(1, DirectoryState::Active, "ayla_new"))
        .await
        .unwrap();
    assert!(!stale.applied);
    assert_eq!(stale.version, 1);
    let renamed = store
        .directory_push(&push(2, DirectoryState::Active, "ayla_new"))
        .await
        .unwrap();
    assert!(renamed.applied);
    let found = store.directory_by_name("ayla_new").await.unwrap().unwrap();
    assert_eq!(found.user_id, a.id);
    assert!(store.directory_by_name("ayla_dev").await.unwrap().is_none());
    assert!(
        store
            .directory_by_name("Not Valid")
            .await
            .unwrap()
            .is_none()
    );
    let taken = store
        .directory_push(&DirectoryPush {
            user_id: UserId(Uuid::now_v7()),
            username: Username::parse("ayla_new").unwrap(),
            state: DirectoryState::Active,
            joined_at: OffsetDateTime::now_utc(),
            version: 1,
            role: None,
        })
        .await;
    assert!(matches!(taken, Err(StoreError::Conflict("duplicate"))));
    for bad in [0, (1i64 << 62) + 1] {
        assert!(matches!(
            store
                .directory_push(&push(bad, DirectoryState::Active, "ayla_new"))
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    let feed_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM channel_feed WHERE user_id = $1")
            .bind(a.id.0)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    store
        .directory_push(&push(3, DirectoryState::Banned, "ayla_new"))
        .await
        .unwrap();
    let follows: i64 = sqlx::query_scalar("SELECT count(*) FROM follows")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(follows, 0);
    let feed_after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_feed WHERE user_id = $1 AND cause = 'ban'",
    )
    .bind(a.id.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(feed_after, feed_before + 1);
    assert!(matches!(
        store.follow(&keys(), b.id, a.id, true).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn follows_are_capped_private_and_notify_once_a_month(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let a = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    assert!(matches!(
        store.follow(&keys(), a.id, a.id, true).await,
        Err(StoreError::Field {
            field: "user_id",
            code: "self"
        })
    ));
    assert!(matches!(
        store
            .follow(&keys(), a.id, UserId(Uuid::now_v7()), true)
            .await,
        Err(StoreError::NotFound)
    ));
    let state = store.follow(&keys(), a.id, b.id, true).await.unwrap();
    assert!(state.following);
    assert_eq!(state.followers, 1);
    let again = store.follow(&keys(), a.id, b.id, true).await.unwrap();
    assert_eq!(again.followers, 1);
    store.follow(&keys(), a.id, b.id, false).await.unwrap();
    store.follow(&keys(), a.id, b.id, true).await.unwrap();
    let told = notifications_of(&env.pool, b.id).await;
    assert_eq!(told, [("follow".to_owned(), Some(a.id.0), 1)]);
    sqlx::query("UPDATE follow_notices SET notified_at = now() - interval '31 days'")
        .execute(&env.pool)
        .await
        .unwrap();
    store.follow(&keys(), a.id, b.id, false).await.unwrap();
    store.follow(&keys(), a.id, b.id, true).await.unwrap();
    assert_eq!(notifications_of(&env.pool, b.id).await.len(), 2);
    let followers = store.followers(b.id, &first(10)).await.unwrap();
    assert_eq!(followers.items.len(), 1);
    assert_eq!(followers.items[0].user_id, a.id);
    assert_eq!(followers.items[0].username.as_str(), "ayla_dev");
    let following = store.following(a.id, &first(10)).await.unwrap();
    assert_eq!(following.items[0].user_id, b.id);
    let ids: Vec<Uuid> = (0..1999).map(|_| Uuid::now_v7()).collect();
    sqlx::query(
        "INSERT INTO user_directory (user_id, username, state, joined_at, version) \
         SELECT id, 'u' || substr(replace(id::text, '-', ''), 21, 12), 'active', now(), 1 \
         FROM unnest($1::uuid[]) AS id",
    )
    .bind(&ids)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO follows (follower_id, followed_id) SELECT $1, id FROM unnest($2::uuid[]) AS id")
        .bind(a.id.0)
        .bind(&ids)
        .execute(&env.pool)
        .await
        .unwrap();
    let c = member(store, "mert_codes", 30).await;
    assert!(matches!(
        store.follow(&keys(), a.id, c.id, true).await,
        Err(StoreError::Conflict("follow_limit"))
    ));
    let page = store.following(a.id, &first(100)).await.unwrap();
    assert_eq!(page.items.len(), 100);
    let next = store
        .following(
            a.id,
            &PageRequest {
                after: page.next.clone(),
                limit: 100,
            },
        )
        .await
        .unwrap();
    assert!(next.items.iter().all(|u| !page.items.contains(u)));
}

#[sqlx::test(migrations = false)]
async fn blocks_are_sealed_private_enforced_and_survive_rotation(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let a = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    let sealer = block_sealer(5);
    store.follow(&keys(), a.id, b.id, true).await.unwrap();
    store.follow(&keys(), b.id, a.id, true).await.unwrap();
    assert!(
        store
            .block_user(&keys(), &sealer, a.id, b.id, true)
            .await
            .unwrap()
    );
    let follows: i64 = sqlx::query_scalar("SELECT count(*) FROM follows")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(follows, 0);
    let (blocker, sealed, tag_v): (Uuid, Vec<u8>, i16) =
        sqlx::query_as("SELECT blocker_id, blocked_sealed, tag_v FROM blocks")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(blocker, a.id.0);
    assert_eq!(tag_v, 1);
    assert_eq!(sealed.len(), 67);
    assert!(sealed.starts_with(b"DXS1"));
    assert!(
        !sealed.windows(16).any(|window| window == b.id.0.as_bytes()),
        "the blocked account must not appear in clear"
    );
    assert!(matches!(
        store.follow(&keys(), b.id, a.id, true).await,
        Err(StoreError::Refused("blocked"))
    ));
    assert!(matches!(
        store.follow(&keys(), a.id, b.id, true).await,
        Err(StoreError::Refused("blocked"))
    ));
    let listed = store.blocks_of(&sealer, a.id, &first(10)).await.unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].user_id, b.id);
    assert!(
        store
            .blocks_of(&sealer, b.id, &first(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        store
            .blocks_of(&block_sealer(6), a.id, &first(10))
            .await
            .is_err()
    );
    let relation = store.relation(&keys(), a.id, b.id).await.unwrap();
    assert!(relation.blocked && !relation.following);
    let reverse = store.relation(&keys(), b.id, a.id).await.unwrap();
    assert!(!reverse.blocked, "never whether they blocked you");
    assert!(store.has_blocked(&rotated(), a.id, b.id).await.unwrap());
    assert!(
        store
            .block_user(&rotated(), &sealer, a.id, b.id, true)
            .await
            .unwrap()
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM blocks")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    assert!(
        !store
            .block_user(&rotated(), &sealer, a.id, b.id, false)
            .await
            .unwrap()
    );
    assert!(!store.has_blocked(&keys(), a.id, b.id).await.unwrap());
    assert!(matches!(
        store.block_user(&keys(), &sealer, a.id, a.id, true).await,
        Err(StoreError::Field { code: "self", .. })
    ));
    assert!(matches!(
        store
            .block_user(&keys(), &sealer, a.id, UserId(Uuid::now_v7()), true)
            .await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn blocks_are_capped_at_one_thousand(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let a = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    let sealed = {
        store
            .block_user(&keys(), &block_sealer(5), a.id, b.id, true)
            .await
            .unwrap();
        let row: Vec<u8> = sqlx::query_scalar("SELECT blocked_sealed FROM blocks")
            .fetch_one(&env.pool)
            .await
            .unwrap();
        row
    };
    sqlx::query(
        "INSERT INTO blocks (pair_tag, blocker_id, blocked_sealed, tag_v) \
         SELECT sha256(convert_to(n::text, 'UTF8')), $1, $2, 1 FROM generate_series(1, 999) AS n",
    )
    .bind(a.id.0)
    .bind(&sealed)
    .execute(&env.pool)
    .await
    .unwrap();
    let c = member(store, "mert_codes", 30).await;
    assert!(matches!(
        store
            .block_user(&keys(), &block_sealer(5), a.id, c.id, true)
            .await,
        Err(StoreError::Conflict("block_limit"))
    ));
}

#[sqlx::test(migrations = false)]
async fn concurrent_follows_never_pass_the_cap(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let fan = member(store, "ayla_dev", 30).await;
    let ids: Vec<Uuid> = (0..1995).map(|_| Uuid::now_v7()).collect();
    sqlx::query(
        "INSERT INTO user_directory (user_id, username, state, joined_at, version) \
         SELECT id, 'u' || substr(replace(id::text, '-', ''), 21, 12), 'active', now(), 1 \
         FROM unnest($1::uuid[]) AS id",
    )
    .bind(&ids)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO follows (follower_id, followed_id) SELECT $1, id FROM unnest($2::uuid[]) AS id")
        .bind(fan.id.0)
        .bind(&ids)
        .execute(&env.pool)
        .await
        .unwrap();
    let mut targets = Vec::new();
    for n in 0..10 {
        targets.push(member(store, &format!("target_{n}"), 30).await);
    }
    let tasks: Vec<_> = targets
        .iter()
        .map(|target| {
            let store = store.clone();
            let target = target.id;
            tokio::spawn(async move { store.follow(&keys(), fan.id, target, true).await })
        })
        .collect();
    let mut refused = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => {}
            Err(StoreError::Conflict("follow_limit")) => refused += 1,
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!(refused, 5);
    let following: i64 = sqlx::query_scalar("SELECT count(*) FROM follows WHERE follower_id = $1")
        .bind(fan.id.0)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(following, 2000);
}
