use doxland_store::{
    FlagInsert, FlagStatus, FlagType, IpHash, IpSubject, NewComment, NewReport, NewScanFlag,
    PasteModAction, PasteStatus, ReportReason, ReportStatus, ReportTarget, Reporter, Severity,
    StoreError, TombstoneReason,
};
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, lasting, moderator, outbox_types, owner, paste, refcount};

#[sqlx::test(migrations = false)]
async fn expiry_sweep_tombstones_and_releases(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    let mut short = paste("expiring soon");
    short.expires_at = Some(now + Duration::minutes(10));
    let short = env.store.create_paste(&short).await.unwrap();
    env.store.pin_paste(&short.id, &admin()).await.unwrap();
    let keeper = env.store.create_paste(&paste("forever")).await.unwrap();
    let early = env.store.run_retention(now, 1).await.unwrap();
    assert_eq!(early.expired, 0);
    let at = now + Duration::minutes(11);
    let report = env.store.run_retention(at, 1).await.unwrap();
    assert_eq!(report.expired, 1);
    let gone = env.store.get_paste(&short.id).await.unwrap();
    assert_eq!(gone.status, PasteStatus::Deleted);
    assert_eq!(gone.tombstone_reason, Some(TombstoneReason::Expired));
    assert!(!gone.pinned);
    assert_eq!(gone.status_changed_at, short.expires_at);
    assert_eq!(refcount(&env.pool, short.blob_hash).await, Some(0));
    assert_eq!(
        outbox_types(&env.pool, &short.id).await,
        vec!["paste.created", "paste.updated", "paste.deleted"]
    );
    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM outbox WHERE paste_id = $1 AND event_type = 'paste.deleted'",
    )
    .bind(short.id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        payload,
        json!({"paste_id": short.id.as_str(), "reason": "expired"})
    );
    assert_eq!(
        env.store.get_paste(&keeper.id).await.unwrap().status,
        PasteStatus::Active
    );
}

#[sqlx::test(migrations = false)]
async fn removed_pastes_are_purged_and_tombstones_dropped(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let removed = env
        .store
        .create_paste(&lasting(&env.store, paste("removed")).await)
        .await
        .unwrap();
    env.store
        .moderate_paste(&removed.id, PasteModAction::Remove, &moderator(), "abuse")
        .await
        .unwrap();
    let deleted = env.store.create_paste(&paste("deleted")).await.unwrap();
    env.store
        .add_comment(&NewComment {
            paste_id: deleted.id.clone(),
            author: alice,
            body: "comment".to_owned(),
            ip_hash: None,
            envelope: None,
        })
        .await
        .unwrap();
    env.store
        .delete_paste(&deleted.id, TombstoneReason::Token)
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let soon = env
        .store
        .run_retention(now + Duration::days(29), 1)
        .await
        .unwrap();
    assert_eq!((soon.removed_purged, soon.tombstones_deleted), (0, 0));
    let month = env
        .store
        .run_retention(now + Duration::days(31), 1)
        .await
        .unwrap();
    assert_eq!((month.removed_purged, month.tombstones_deleted), (1, 1));
    let purged = env.store.get_paste(&removed.id).await.unwrap();
    assert_eq!(purged.tombstone_reason, Some(TombstoneReason::Purged));
    assert!(matches!(
        env.store.get_paste(&deleted.id).await,
        Err(StoreError::NotFound)
    ));
    let comments: i64 = sqlx::query_scalar("SELECT count(*) FROM comments")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(comments, 0);
    let later = env
        .store
        .run_retention(now + Duration::days(62), 1)
        .await
        .unwrap();
    assert_eq!(later.tombstones_deleted, 1);
    assert!(matches!(
        env.store.get_paste(&removed.id).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn ip_hashes_are_forgotten_after_seven_days(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&lasting(&env.store, paste("remember me")).await)
        .await
        .unwrap();
    env.store
        .add_comment(&NewComment {
            paste_id: meta.id.clone(),
            author: owner("bob_02"),
            body: "hello".to_owned(),
            ip_hash: Some(IpHash([3u8; 16])),
            envelope: None,
        })
        .await
        .unwrap();
    let report = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::Spam,
            details: String::new(),
            reporter: Reporter::Anonymous(IpHash([4u8; 16])),
            review_token: None,
        })
        .await
        .unwrap();
    env.store
        .resolve_report(report.id, ReportStatus::Dismissed, "", &moderator())
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let early = env
        .store
        .run_retention(now + Duration::days(6), 1)
        .await
        .unwrap();
    assert_eq!(early.creator_ips_cleared, 0);
    let report_run = env
        .store
        .run_retention(now + Duration::days(8), 1)
        .await
        .unwrap();
    assert_eq!(report_run.creator_ips_cleared, 3);
    assert!(
        env.store
            .get_paste_secrets(&meta.id)
            .await
            .unwrap()
            .creator_ip_hash
            .is_none()
    );
    let remaining: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM comments WHERE ip_hash IS NOT NULL) + \
         (SELECT count(*) FROM reports WHERE reporter_ip_hash IS NOT NULL)",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().status,
        PasteStatus::Active
    );
}

#[sqlx::test(migrations = false)]
async fn published_outbox_resolved_items_and_old_views_are_deleted(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&lasting(&env.store, paste("events")).await)
        .await
        .unwrap();
    let claimed = env.store.claim_outbox(10).await.unwrap();
    env.store
        .mark_outbox_published(&claimed.iter().map(|e| e.id).collect::<Vec<_>>())
        .await
        .unwrap();
    let report = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::Other,
            details: String::new(),
            reporter: Reporter::Anonymous(IpHash([1u8; 16])),
            review_token: None,
        })
        .await
        .unwrap();
    env.store
        .resolve_report(report.id, ReportStatus::Resolved, "", &moderator())
        .await
        .unwrap();
    let FlagInsert::Created(flag) = env
        .store
        .add_scan_flag(&NewScanFlag {
            paste_id: meta.id.clone(),
            blob_hash: meta.blob_hash.unwrap(),
            flag_type: FlagType::Spam,
            severity: Severity::Low,
            detector: "spam.repetition".to_owned(),
            summary: "Repeated lines".to_owned(),
            evidence: json!([{"count": 40, "sample": "buy now"}]),
        })
        .await
        .unwrap()
    else {
        panic!("expected a new flag");
    };
    env.store
        .resolve_scan_flag(flag.id, FlagStatus::Dismissed, "", &moderator())
        .await
        .unwrap();
    let today = OffsetDateTime::now_utc().date();
    sqlx::query("INSERT INTO paste_views (paste_id, day, views) VALUES ($1, $2, 2)")
        .bind(meta.id.as_str())
        .bind(today - Duration::days(401))
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE pastes SET views = views + 2 WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    env.store
        .add_views(&[(meta.id.clone(), 5)], today)
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let first = env.store.run_retention(now, 1).await.unwrap();
    assert_eq!(first.view_days_deleted, 1);
    assert_eq!(first.outbox_deleted, 0);
    let next_day = env
        .store
        .run_retention(now + Duration::days(2), 1)
        .await
        .unwrap();
    assert_eq!(next_day.outbox_deleted, 1);
    let year = env
        .store
        .run_retention(now + Duration::days(366), 1)
        .await
        .unwrap();
    assert_eq!((year.reports_deleted, year.flags_deleted), (1, 1));
    assert!(matches!(
        env.store.get_report(report.id).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store.get_scan_flag(flag.id).await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(env.store.get_paste(&meta.id).await.unwrap().views, 7);
}

#[sqlx::test(migrations = false)]
async fn retention_works_through_several_batches(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    for _ in 0..520 {
        let mut new = paste("bulk expiring");
        new.expires_at = Some(now + Duration::minutes(10));
        env.store.create_paste(&new).await.unwrap();
    }
    assert_eq!(blob_references(&env.pool).await, (520, 520));
    let report = env
        .store
        .run_retention(now + Duration::minutes(20), 1)
        .await
        .unwrap();
    assert_eq!(report.expired, 520);
    assert_eq!(blob_references(&env.pool).await, (0, 520));
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM pastes WHERE status <> 'deleted'")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(live, 0);
}

async fn blob_references(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as("SELECT COALESCE(sum(refcount), 0)::int8, count(*) FROM blobs")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn creator_addresses_are_sealed_and_shredded_after_seven_days(pool: PgPool) {
    let env = env(pool).await;
    let mut new = lasting(&env.store, paste("address canary")).await;
    new.creator_ip = Some(IpSubject::new("203.0.113.7".to_owned()));
    let meta = env.store.create_paste(&new).await.unwrap();
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT creator_ip_sealed FROM pastes WHERE id = $1")
            .bind(meta.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    let sealed = sealed.unwrap();
    assert_eq!(&sealed[..4], b"DXS1");
    assert!(
        !sealed
            .windows("203.0.113.7".len())
            .any(|window| window == b"203.0.113.7")
    );
    let address = env.store.creator_address(&meta.id).await.unwrap().unwrap();
    assert_eq!(address.as_str(), "203.0.113.7");
    let day_keys = |pool: PgPool| async move {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM object_keys WHERE domain = 10")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(day_keys(env.pool.clone()).await, 1);
    let now = OffsetDateTime::now_utc();
    env.store
        .run_retention(now + Duration::days(6), 1)
        .await
        .unwrap();
    assert!(env.store.creator_address(&meta.id).await.unwrap().is_some());
    assert_eq!(day_keys(env.pool.clone()).await, 1);
    let late = env
        .store
        .run_retention(now + Duration::days(9), 1)
        .await
        .unwrap();
    assert!(late.creator_ips_cleared >= 2);
    assert!(env.store.creator_address(&meta.id).await.unwrap().is_none());
    assert_eq!(day_keys(env.pool.clone()).await, 0);
    let secrets = env.store.get_paste_secrets(&meta.id).await.unwrap();
    assert!(secrets.creator_ip_hash.is_none());
}
