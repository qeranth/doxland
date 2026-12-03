use sqlx::PgPool;
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::social::{DirectoryPush, DirectoryState};
use crate::types::{ModActor, Role, UserId, Username};
use crate::{Keys, Store};

pub(crate) struct Fixture {
    pub(crate) store: Store,
    pub(crate) pool: PgPool,
    _dir: TempDir,
}

pub(crate) async fn fixture(pool: PgPool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::from_pool(
        pool.clone(),
        dir.path(),
        Keys::new(crate::testkeyd::keyd().await),
    );
    store.migrate().await.unwrap();
    Fixture {
        store,
        pool,
        _dir: dir,
    }
}

pub(crate) async fn member(store: &Store, name: &str, days_old: i64) -> UserId {
    let user = UserId(Uuid::now_v7());
    let applied = store
        .directory_push(&DirectoryPush {
            user_id: user,
            username: Username::parse(name).unwrap(),
            state: DirectoryState::Active,
            joined_at: OffsetDateTime::now_utc() - Duration::days(days_old),
            version: 1,
            role: None,
        })
        .await
        .unwrap();
    assert!(applied.applied);
    user
}

pub(crate) async fn staff(store: &Store, name: &str) -> ModActor {
    let user = member(store, name, 400).await;
    ModActor {
        id: user,
        name: Username::parse(name).unwrap(),
        role: Role::Admin,
        bulk_id: None,
    }
}

pub(crate) async fn ban(store: &Store, actor: &ModActor, user: UserId) {
    store
        .add_ban(
            &crate::types::NewBan {
                subject: crate::types::BanSubject::User(user),
                reason: "test ban".to_owned(),
                expires_at: None,
            },
            actor,
        )
        .await
        .unwrap();
}

pub(crate) async fn mentions(pool: &PgPool, table: &str, user: UserId) -> i64 {
    let sql = format!(
        "SELECT count(*) FROM core.{table} t WHERE strpos(t::text, $1) > 0 OR strpos(t::text, $2) > 0"
    );
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(user.0.hyphenated().to_string())
        .bind(hex::encode(user.0.as_bytes()))
        .fetch_one(pool)
        .await
        .unwrap()
}

pub(crate) async fn mentions_beyond_own(
    pool: &PgPool,
    table: &str,
    owner: &str,
    user: UserId,
) -> i64 {
    let sql = format!(
        "SELECT count(*) FROM core.{table} t WHERE t.{owner} <> $3 \
         AND (strpos(t::text, $1) > 0 OR strpos(t::text, $2) > 0)"
    );
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(user.0.hyphenated().to_string())
        .bind(hex::encode(user.0.as_bytes()))
        .bind(user.0)
        .fetch_one(pool)
        .await
        .unwrap()
}
