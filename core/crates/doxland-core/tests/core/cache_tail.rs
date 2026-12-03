use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use doxland_core::cache::{self, HotCache};
use doxland_store::{BlobHash, PasteId, PasteMeta, PasteStatus, Visibility};
use sqlx::PgPool;
use tokio::sync::watch;

use crate::common::Harness;

fn meta(id: &PasteId) -> PasteMeta {
    PasteMeta {
        id: id.clone(),
        owner_id: None,
        owner_name: None,
        title: "tail".to_owned(),
        syntax: "text".to_owned(),
        display: doxland_store::Display::Auto,
        kind: None,
        lang: None,
        dir: None,
        visibility: Visibility::Public,
        status: PasteStatus::Active,
        tombstone_reason: None,
        encrypted: false,
        burn_after_read: false,
        has_password: false,
        comments_enabled: true,
        size_bytes: 1,
        line_count: 1,
        views: 0,
        comment_count: 0,
        pinned: false,
        blob_hash: Some(BlobHash::of(b"tail")),
        created_at: time::OffsetDateTime::now_utc(),
        expires_at: None,
        status_changed_at: None,
        revision: 1,
        updated_at: None,
        revision_changes: vec![doxland_store::RevisionChange::Created],
        revision_message: String::new(),
        revision_e2e: None,
        syntax_detected: false,
        forked_from: None,
        fork_source: None,
        max_views: None,
        views_consumed: 0,
        consumed_at: None,
        purpose: None,
        e2e_root: None,
        photo_count: 0,
    }
}

async fn publish(h: &Harness, kind: &str, id: &PasteId) {
    h.state
        .valkey
        .publish_events(&[vec![
            ("type", kind),
            ("v", "1"),
            ("paste_id", id.as_str()),
            ("at", "2026-10-31T09:00:00Z"),
            ("outbox_id", "1"),
            ("data", "{}"),
        ]])
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn the_stream_tailer_invalidates_other_processes_entries(pool: PgPool) {
    let h = Harness::new(pool).await;
    let cache = Arc::new(HotCache::new(16));
    let (stop, shutdown) = watch::channel(false);
    let tailer = cache::spawn_tailer(h.state.valkey.clone(), Arc::clone(&cache), shutdown).unwrap();
    let id = PasteId::generate();
    let other = PasteId::generate();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !cache.meta_live() {
            publish(&h, "paste.created", &other).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let calls = AtomicUsize::new(0);
    let value = meta(&id);
    let load = || async {
        calls.fetch_add(1, Ordering::AcqRel);
        Ok(value.clone())
    };
    cache.meta(&id, load).await.unwrap();
    cache.meta(&id, load).await.unwrap();
    assert_eq!(calls.load(Ordering::Acquire), 1);
    publish(&h, "paste.created", &id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    cache.meta(&id, load).await.unwrap();
    assert_eq!(calls.load(Ordering::Acquire), 1);
    publish(&h, "paste.updated", &id).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls.load(Ordering::Acquire) == 1 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cache.meta(&id, load).await.unwrap();
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), tailer)
        .await
        .unwrap()
        .unwrap();
}
