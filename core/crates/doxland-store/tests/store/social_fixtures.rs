use std::time::Duration as StdDuration;

use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, PurposeKey};
use doxland_store::social::{DirectoryPush, DirectoryState, IdSealer, SocialKeys, TagKeys};
use doxland_store::{
    NewPaste, NewVerdict, Owner, PasteId, PasteMeta, ScanFamily, Store, UserId, Username,
    VerdictOutcome,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{owned, paste};

pub fn tag_keys(version: u32, seed: u8) -> TagKeys {
    let key = PurposeKey::from_bytes([seed; 32]).unwrap();
    TagKeys::new(CoreIds::new(&key, version).unwrap()).unwrap()
}

pub fn keys() -> SocialKeys {
    SocialKeys::new(tag_keys(1, 41), Vec::new()).unwrap()
}

pub fn rotated() -> SocialKeys {
    SocialKeys::new(tag_keys(2, 77), vec![tag_keys(1, 41)]).unwrap()
}

pub fn block_sealer(seed: u8) -> IdSealer {
    IdSealer::blocks(DataKey::from_bytes([seed; 32]).unwrap())
}

pub fn vote_sealer(seed: u8) -> IdSealer {
    IdSealer::votes(DataKey::from_bytes([seed; 32]).unwrap())
}

pub async fn member(store: &Store, name: &str, days_old: i64) -> Owner {
    let owner = Owner {
        id: UserId(Uuid::now_v7()),
        name: Username::parse(name).unwrap(),
    };
    let applied = store
        .directory_push(&DirectoryPush {
            user_id: owner.id,
            username: owner.name.clone(),
            state: DirectoryState::Active,
            joined_at: OffsetDateTime::now_utc() - Duration::days(days_old),
            version: 1,
            role: None,
        })
        .await
        .unwrap();
    assert!(applied.applied);
    owner
}

pub fn lasting(owner: Option<&Owner>, content: &str) -> NewPaste {
    let mut new = match owner {
        Some(owner) => owned(paste(content), owner),
        None => paste(content),
    };
    new.title = format!("title {}", &new.id.as_str()[..4]);
    new
}

pub async fn clean(store: &Store, meta: &PasteMeta) {
    let target = store.scan_target(&meta.id, None, 1).await.unwrap();
    store
        .record_verdict(&NewVerdict {
            paste_id: target.paste_id,
            revision: target.revision,
            blob_hash: target.blob_hash,
            title_tag: target.title_tag,
            ruleset: "2026.11.3".to_owned(),
            outcome: VerdictOutcome::Clean,
            findings: 0,
            families: ScanFamily::ALL.to_vec(),
        })
        .await
        .unwrap();
}

pub async fn sync(store: &Store) {
    store
        .discovery_sync(StdDuration::from_secs(30))
        .await
        .unwrap();
}

pub async fn public(store: &Store, owner: Option<&Owner>, content: &str) -> PasteMeta {
    store.create_paste(&lasting(owner, content)).await.unwrap()
}

pub async fn listed(store: &Store, owner: Option<&Owner>, content: &str) -> PasteMeta {
    let meta = store.create_paste(&lasting(owner, content)).await.unwrap();
    clean(store, &meta).await;
    sync(store).await;
    meta
}

pub async fn in_discovery(pool: &PgPool, id: &PasteId) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM discovery WHERE paste_id = $1)")
        .bind(id.as_str())
        .fetch_one(pool)
        .await
        .unwrap()
}

pub async fn notifications_of(pool: &PgPool, user: UserId) -> Vec<(String, Option<Uuid>, i32)> {
    sqlx::query_as(
        "SELECT type, actor_id, count FROM notifications WHERE user_id = $1 ORDER BY created_at, id",
    )
    .bind(user.0)
    .fetch_all(pool)
    .await
    .unwrap()
}

pub async fn backdate(pool: &PgPool, id: &PasteId, at: OffsetDateTime) {
    for sql in [
        "UPDATE pastes SET created_at = $2 WHERE id = $1",
        "UPDATE discovery SET created_at = $2 WHERE paste_id = $1",
    ] {
        sqlx::query(sql)
            .bind(id.as_str())
            .bind(at)
            .execute(pool)
            .await
            .unwrap();
    }
}
