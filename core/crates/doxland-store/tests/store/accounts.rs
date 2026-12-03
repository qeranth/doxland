use std::collections::BTreeSet;

use doxland_store::{BanSubject, IpHash, NewApiKey, NewBan, StoreError, TokenHash, UserId};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{admin, env, first_page, moderator, owner};

fn key(owner: &doxland_store::Owner, n: u8) -> NewApiKey {
    NewApiKey {
        owner: owner.clone(),
        name: format!("key {n}"),
        key_hash: TokenHash([n; 32]),
        prefix: "doxland_Ab12".to_owned(),
    }
}

#[sqlx::test(migrations = false)]
async fn api_keys_are_limited_scoped_and_revocable(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    for n in 1..=10 {
        env.store.create_api_key(&key(&alice, n)).await.unwrap();
    }
    assert!(matches!(
        env.store.create_api_key(&key(&alice, 11)).await,
        Err(StoreError::LimitExceeded("api_keys"))
    ));
    assert!(matches!(
        env.store.create_api_key(&key(&bob, 1)).await,
        Err(StoreError::Conflict("api_key"))
    ));
    let bobs = env.store.create_api_key(&key(&bob, 50)).await.unwrap();
    assert_eq!(env.store.list_api_keys(alice.id).await.unwrap().len(), 10);
    let found = env
        .store
        .find_api_key(&TokenHash([3; 32]))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.owner_id, alice.id);
    assert_eq!(found.name, "key 3");
    assert!(
        env.store
            .find_api_key(&TokenHash([99; 32]))
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        env.store.revoke_api_key(bob.id, found.id).await,
        Err(StoreError::NotFound)
    ));
    env.store.revoke_api_key(alice.id, found.id).await.unwrap();
    assert!(matches!(
        env.store.revoke_api_key(alice.id, found.id).await,
        Err(StoreError::NotFound)
    ));
    assert!(
        env.store
            .find_api_key(&TokenHash([3; 32]))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(env.store.list_api_keys(alice.id).await.unwrap().len(), 9);
    env.store.create_api_key(&key(&alice, 11)).await.unwrap();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    env.store.touch_api_key(bobs.id, now).await.unwrap();
    env.store
        .touch_api_key(bobs.id, now - Duration::minutes(5))
        .await
        .unwrap();
    let touched = env
        .store
        .find_api_key(&TokenHash([50; 32]))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(touched.last_used_at, Some(now));
    assert_eq!(env.store.revoke_all_api_keys(alice.id).await.unwrap(), 10);
    assert_eq!(env.store.revoke_all_api_keys(alice.id).await.unwrap(), 0);
    assert!(env.store.list_api_keys(alice.id).await.unwrap().is_empty());
    for (name, prefix) in [
        ("", "doxland_Ab12"),
        ("x".repeat(65).as_str(), "doxland_Ab12"),
        ("ok", "doxland_A"),
    ] {
        let bad = NewApiKey {
            owner: bob.clone(),
            name: name.to_owned(),
            key_hash: TokenHash([77; 32]),
            prefix: prefix.to_owned(),
        };
        assert!(matches!(
            env.store.create_api_key(&bad).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert!(!format!("{:?}", key(&bob, 1)).contains("[1, 1"));
}

#[sqlx::test(migrations = false)]
async fn concurrent_key_creation_respects_the_limit(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut tasks = Vec::new();
    for n in 1..=16 {
        let store = env.store.clone();
        let new = key(&alice, n);
        tasks.push(tokio::spawn(
            async move { store.create_api_key(&new).await },
        ));
    }
    let mut ok = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => ok += 1,
            Err(StoreError::LimitExceeded("api_keys")) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(ok, 10);
    assert_eq!(env.store.list_api_keys(alice.id).await.unwrap().len(), 10);
}

#[sqlx::test(migrations = false)]
async fn bans_are_unique_audited_and_lift_cleanly(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    env.store.create_api_key(&key(&alice, 1)).await.unwrap();
    env.store.create_api_key(&key(&alice, 2)).await.unwrap();
    let subject = BanSubject::User(alice.id);
    let ban = NewBan {
        subject,
        reason: "spam waves".to_owned(),
        expires_at: None,
    };
    assert!(matches!(
        env.store.add_ban(&ban, &moderator()).await,
        Err(StoreError::Invalid(_))
    ));
    let created = env.store.add_ban(&ban, &admin()).await.unwrap();
    assert_eq!(created.subject, subject);
    assert!(env.store.list_api_keys(alice.id).await.unwrap().is_empty());
    assert!(matches!(
        env.store.add_ban(&ban, &admin()).await,
        Err(StoreError::Conflict("duplicate"))
    ));
    let ip = BanSubject::Ip(IpHash([5u8; 16]));
    let stranger = BanSubject::User(UserId(Uuid::now_v7()));
    let now = OffsetDateTime::now_utc();
    assert_eq!(
        env.store
            .active_ban(&[stranger, subject], now)
            .await
            .unwrap()
            .map(|b| b.id),
        Some(created.id)
    );
    assert!(
        env.store
            .active_ban(&[stranger, ip], now)
            .await
            .unwrap()
            .is_none()
    );
    assert!(env.store.active_ban(&[], now).await.unwrap().is_none());
    assert!(matches!(
        env.store.active_ban(&vec![ip; 17], now).await,
        Err(StoreError::Invalid(_))
    ));
    let timed = env
        .store
        .add_ban(
            &NewBan {
                subject: ip,
                reason: "flood".to_owned(),
                expires_at: Some(now + Duration::days(1)),
            },
            &admin(),
        )
        .await
        .unwrap();
    assert!(env.store.active_ban(&[ip], now).await.unwrap().is_some());
    assert!(
        env.store
            .active_ban(&[ip], now + Duration::days(2))
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        env.store
            .add_ban(
                &NewBan {
                    subject: BanSubject::Ip(IpHash([6u8; 16])),
                    reason: "past".to_owned(),
                    expires_at: Some(now - Duration::hours(1)),
                },
                &admin(),
            )
            .await,
        Err(StoreError::Invalid(_))
    ));
    sqlx::query(
        "UPDATE banned_actors SET created_at = now() - interval '3 days', \
         expires_at = now() - interval '1 day' WHERE id = $1",
    )
    .bind(timed.id)
    .execute(&env.pool)
    .await
    .unwrap();
    let renewed = env
        .store
        .add_ban(
            &NewBan {
                subject: ip,
                reason: "again".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert_ne!(renewed.id, timed.id);
    let active = env.store.list_bans(true, &first_page(10)).await.unwrap();
    assert_eq!(active.items.len(), 2);
    let all = env.store.list_bans(false, &first_page(10)).await.unwrap();
    assert_eq!(all.items.len(), 3);
    assert!(
        all.items
            .iter()
            .any(|b| b.id == timed.id && b.lifted_at.is_some())
    );
    let lifted = env
        .store
        .lift_ban(created.id, &admin(), "appeal")
        .await
        .unwrap();
    assert!(lifted.lifted_at.is_some());
    assert_eq!(lifted.lifted_by, Some(admin_id(&env.pool).await));
    assert!(matches!(
        env.store.lift_ban(created.id, &admin(), "again").await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert!(matches!(
        env.store
            .lift_ban(Uuid::now_v7(), &admin(), "missing")
            .await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(
        env.store
            .lift_bans_for_subject(&ip, &admin(), "done")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        env.store
            .lift_bans_for_subject(&ip, &admin(), "done")
            .await
            .unwrap(),
        0
    );
    assert!(
        env.store
            .list_bans(true, &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM mod_audit ORDER BY seq")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        actions,
        ["ban.add", "ban.add", "ban.add", "ban.lift", "ban.lift"]
    );
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

async fn admin_id(pool: &PgPool) -> UserId {
    let id: Uuid = sqlx::query_scalar("SELECT actor_id FROM mod_audit ORDER BY seq DESC LIMIT 1")
        .fetch_one(pool)
        .await
        .unwrap();
    UserId(id)
}

#[sqlx::test(migrations = false)]
async fn concurrent_bans_of_one_subject_insert_once(pool: PgPool) {
    let env = env(pool).await;
    let subject = BanSubject::Ip(IpHash([1u8; 16]));
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let store = env.store.clone();
        tasks.push(tokio::spawn(async move {
            store
                .add_ban(
                    &NewBan {
                        subject,
                        reason: "race".to_owned(),
                        expires_at: None,
                    },
                    &admin(),
                )
                .await
        }));
    }
    let mut ok = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => ok += 1,
            Err(StoreError::Conflict("duplicate")) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(ok, 1);
}

#[sqlx::test(migrations = false)]
async fn api_key_names_are_sealed_at_rest(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let created = env.store.create_api_key(&key(&alice, 7)).await.unwrap();
    assert_eq!(created.name, "key 7");
    let (name, sealed): (String, Vec<u8>) =
        sqlx::query_as("SELECT name, name_sealed FROM api_keys WHERE id = $1")
            .bind(created.id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(name, "");
    assert_eq!(&sealed[..4], b"DXS1");
    assert_eq!(
        env.store.list_api_keys(alice.id).await.unwrap()[0].name,
        "key 7"
    );
    let found = env
        .store
        .find_api_key(&TokenHash([7; 32]))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.name, "key 7");
    sqlx::query(
        "INSERT INTO api_keys (owner_id, owner_name, name, prefix, key_hash) \
         VALUES ($1, $2, 'old key', 'doxland_Ab12', $3)",
    )
    .bind(alice.id.0)
    .bind(alice.name.as_str())
    .bind(vec![8u8; 32])
    .execute(&env.pool)
    .await
    .unwrap();
    let (report, _) = env.store.seal_legacy(None, 50).await.unwrap();
    assert_eq!(report.api_keys, 1);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM api_keys WHERE name <> ''")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let names: BTreeSet<String> = env
        .store
        .list_api_keys(alice.id)
        .await
        .unwrap()
        .into_iter()
        .map(|key| key.name)
        .collect();
    assert_eq!(
        names,
        BTreeSet::from(["key 7".to_owned(), "old key".to_owned()])
    );
}
