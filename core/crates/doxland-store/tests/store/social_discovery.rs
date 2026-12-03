use doxland_store::social::SimilaritySig;
use doxland_store::{
    FlagInsert, FlagType, NewBan, NewReport, NewScanFlag, PageRequest, ReportReason, ReportTarget,
    Reporter, Severity, TombstoneReason, UserId, Visibility,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env};
use crate::social_fixtures::{
    backdate, clean, in_discovery, lasting, listed, member, notifications_of, sync,
};

fn first(limit: u32) -> PageRequest {
    PageRequest { after: None, limit }
}

#[sqlx::test(migrations = false)]
async fn discovery_follows_every_feed_cause(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let meta = store
        .create_paste(&lasting(
            Some(&author),
            "a clean public paste\nwith lines\n",
        ))
        .await
        .unwrap();
    sync(store).await;
    assert!(
        !in_discovery(&env.pool, &meta.id).await,
        "waits for the scanner"
    );
    clean(store, &meta).await;
    sync(store).await;
    assert!(in_discovery(&env.pool, &meta.id).await);
    let flag = store
        .add_scan_flag(&NewScanFlag {
            paste_id: meta.id.clone(),
            blob_hash: meta.blob_hash.unwrap(),
            flag_type: FlagType::Spam,
            severity: Severity::Medium,
            detector: "spam.repeat".to_owned(),
            summary: "repeated text".to_owned(),
            evidence: serde_json::json!([{"count": 3, "sample": "buy buy buy"}]),
        })
        .await
        .unwrap();
    sync(store).await;
    assert!(!in_discovery(&env.pool, &meta.id).await);
    let FlagInsert::Created(flag) = flag else {
        panic!("duplicate flag");
    };
    store
        .resolve_scan_flag(flag.id, doxland_store::FlagStatus::Dismissed, "", &admin())
        .await
        .unwrap();
    sync(store).await;
    assert!(in_discovery(&env.pool, &meta.id).await);
    let reporter = member(store, "deniz_ops", 30).await;
    store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::Spam,
            details: String::new(),
            reporter: Reporter::User(reporter.id),
            review_token: None,
        })
        .await
        .unwrap();
    sync(store).await;
    assert!(
        in_discovery(&env.pool, &meta.id).await,
        "a mild report does not hide"
    );
    let severe = member(store, "mert_codes", 30).await;
    store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::PersonalData,
            details: String::new(),
            reporter: Reporter::User(severe.id),
            review_token: None,
        })
        .await
        .unwrap();
    sync(store).await;
    assert!(!in_discovery(&env.pool, &meta.id).await);
    sqlx::query("UPDATE reports SET status = 'dismissed', resolved_at = now(), resolved_by = $1")
        .bind(admin().id.0)
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'report')")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sync(store).await;
    assert!(in_discovery(&env.pool, &meta.id).await);
    store
        .suppress_channel(&meta.id, &admin(), "keep out of lists")
        .await
        .unwrap();
    sync(store).await;
    assert!(!in_discovery(&env.pool, &meta.id).await);
    store
        .unsuppress_channel(&meta.id, &admin(), "fine again")
        .await
        .unwrap();
    sync(store).await;
    assert!(in_discovery(&env.pool, &meta.id).await);
    let ban = store
        .add_ban(
            &NewBan {
                subject: doxland_store::BanSubject::User(author.id),
                reason: "spam ring".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    sync(store).await;
    assert!(!in_discovery(&env.pool, &meta.id).await);
    store.lift_ban(ban.id, &admin(), "appeal").await.unwrap();
    sync(store).await;
    assert!(in_discovery(&env.pool, &meta.id).await);
    store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert!(
        !in_discovery(&env.pool, &meta.id).await,
        "tombstones forget at once"
    );
}

#[sqlx::test(migrations = false)]
async fn protected_and_rolled_back_pastes_never_enter(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let mut unlisted = lasting(Some(&author), "not for lists");
    unlisted.visibility = Visibility::Unlisted;
    unlisted.searchable = false;
    unlisted.encrypted = true;
    let unlisted = store.create_paste(&unlisted).await.unwrap();
    let mut burn = lasting(Some(&author), "read once");
    burn.visibility = Visibility::Unlisted;
    burn.burn_after_read = true;
    burn.searchable = false;
    burn.encrypted = true;
    burn.comments_enabled = false;
    let burn = store.create_paste(&burn).await.unwrap();
    sqlx::query(
        "INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'created'), ($2, 'created')",
    )
    .bind(unlisted.id.as_str())
    .bind(burn.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    sync(store).await;
    assert!(!in_discovery(&env.pool, &unlisted.id).await);
    assert!(!in_discovery(&env.pool, &burn.id).await);
    let mut tx = env.pool.begin().await.unwrap();
    sqlx::query("INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'verdict')")
        .bind(unlisted.id.as_str())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    sync(store).await;
    let cursor: i64 = sqlx::query_scalar("SELECT seq FROM social_cursors WHERE name = 'discovery'")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    let tail: i64 = sqlx::query_scalar("SELECT max(seq) FROM channel_feed")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(cursor, tail);
}

#[sqlx::test(migrations = false)]
async fn a_feed_gap_walks_every_public_paste(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let mut kept = Vec::new();
    for n in 0..3 {
        kept.push(listed(store, Some(&author), &format!("paste {n}\nline\nline\n")).await);
    }
    sqlx::query("DELETE FROM discovery WHERE paste_id = $1")
        .bind(kept[0].id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE pastes SET status = 'hidden', status_changed_at = now() WHERE id = $1")
        .bind(kept[1].id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM channel_feed")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE channel_feed_state SET pruned_through = 1000000")
        .execute(&env.pool)
        .await
        .unwrap();
    let report = store
        .discovery_sync(std::time::Duration::from_secs(30))
        .await
        .unwrap();
    assert!(report.gap);
    assert!(in_discovery(&env.pool, &kept[0].id).await);
    assert!(!in_discovery(&env.pool, &kept[1].id).await);
    assert!(in_discovery(&env.pool, &kept[2].id).await);
}

#[sqlx::test(migrations = false)]
async fn next_random_recent_and_following_read_discovery(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let reader = member(store, "deniz_ops", 30).await;
    assert!(store.random_discoverable().await.unwrap().is_none());
    let old = listed(store, Some(&author), "oldest\nline\nline\n").await;
    let mid = listed(store, None, "middle\nline\nline\n").await;
    let new = listed(store, Some(&author), "newest\nline\nline\n").await;
    let now = OffsetDateTime::now_utc();
    backdate(&env.pool, &old.id, now - Duration::hours(3)).await;
    backdate(&env.pool, &mid.id, now - Duration::hours(2)).await;
    backdate(&env.pool, &new.id, now - Duration::hours(1)).await;
    assert_eq!(
        store.next_discoverable(&new.id).await.unwrap(),
        Some(mid.id.clone())
    );
    assert_eq!(
        store.next_discoverable(&mid.id).await.unwrap(),
        Some(old.id.clone())
    );
    assert_eq!(
        store.next_discoverable(&old.id).await.unwrap(),
        Some(new.id.clone())
    );
    let mut hidden = lasting(Some(&author), "unlisted");
    hidden.visibility = Visibility::Unlisted;
    hidden.searchable = false;
    hidden.encrypted = true;
    let hidden = store.create_paste(&hidden).await.unwrap();
    assert_eq!(
        store.next_discoverable(&hidden.id).await.unwrap(),
        Some(new.id.clone())
    );
    sqlx::query("UPDATE pastes SET status = 'hidden' WHERE id = $1")
        .bind(mid.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        store.next_discoverable(&new.id).await.unwrap(),
        Some(old.id.clone()),
        "next re-checks the facts of the paste it returns"
    );
    sqlx::query("UPDATE pastes SET status = 'active' WHERE id = $1")
        .bind(mid.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let random = store.random_discoverable().await.unwrap().unwrap();
    assert!([&old.id, &mid.id, &new.id].contains(&&random));
    let recent = store.discover_recent(&first(2)).await.unwrap();
    assert_eq!(recent.items.len(), 2);
    assert_eq!(recent.items[0].id, new.id);
    let rest = store
        .discover_recent(&PageRequest {
            after: recent.next.clone(),
            limit: 2,
        })
        .await
        .unwrap();
    assert_eq!(
        rest.items.iter().map(|m| &m.id).collect::<Vec<_>>(),
        [&old.id]
    );
    assert!(
        store
            .discover_following(reader.id, &first(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    store
        .follow(&crate::social_fixtures::keys(), reader.id, author.id, true)
        .await
        .unwrap();
    let following = store
        .discover_following(reader.id, &first(10))
        .await
        .unwrap();
    assert_eq!(
        following.items.iter().map(|m| &m.id).collect::<Vec<_>>(),
        [&new.id, &old.id]
    );
    let home = store.discover_home(now).await.unwrap();
    assert_eq!(home.recent.len(), 3);
    assert!(home.trending.is_empty());
}

#[sqlx::test(migrations = false)]
async fn following_pastes_fan_out_once_with_a_daily_cap(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let reader = member(store, "deniz_ops", 30).await;
    store
        .follow(&crate::social_fixtures::keys(), reader.id, author.id, true)
        .await
        .unwrap();
    let meta = listed(store, Some(&author), "for my followers\nline\nline\n").await;
    store.fanout_following(1000).await.unwrap();
    store.fanout_following(1000).await.unwrap();
    let told: Vec<String> = notifications_of(&env.pool, reader.id)
        .await
        .into_iter()
        .map(|(kind, _, _)| kind)
        .collect();
    assert_eq!(told, ["following_paste"]);
    sqlx::query("DELETE FROM discovery WHERE paste_id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'edited')")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sync(store).await;
    store.fanout_following(1000).await.unwrap();
    assert_eq!(
        notifications_of(&env.pool, reader.id).await.len(),
        1,
        "one per paste"
    );
    sqlx::query(
        "INSERT INTO notifications (user_id, type, actor_id, paste_id) \
         SELECT $1, 'following_paste', $2, $3 FROM generate_series(1, 19)",
    )
    .bind(reader.id.0)
    .bind(author.id.0)
    .bind(meta.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    for n in 0..2 {
        listed(store, Some(&author), &format!("more {n}\nline\nline\n")).await;
    }
    store.fanout_following(1000).await.unwrap();
    let kinds: Vec<(String, i32)> = sqlx::query_as(
        "SELECT type, count FROM notifications WHERE user_id = $1 AND type = 'following_more'",
    )
    .bind(reader.id.0)
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(kinds, [("following_more".to_owned(), 2)]);
    let _ = UserId(author.id.0);
}

#[sqlx::test(migrations = false)]
async fn similarity_needs_sixteen_equal_values_and_drops_exact_copies(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let a = listed(store, None, "alpha text\nline\nline\n").await;
    let b = listed(store, None, "beta text\nline\nline\n").await;
    let c = listed(store, None, "gamma text\nline\nline\n").await;
    let batch = store.similar_pending(1, 50).await.unwrap();
    assert_eq!(batch.ids.len(), 3);
    let sig = |fill: u8, same: usize| {
        let mut out = [fill; 256];
        for value in 0..same {
            out[value * 4..value * 4 + 4].copy_from_slice(&[9, 9, 9, 9]);
        }
        SimilaritySig {
            version: 1,
            sig: out,
            bands: [7; 16],
        }
    };
    store
        .store_similarity(
            &batch,
            &[
                (a.id.clone(), Some(sig(1, 64))),
                (b.id.clone(), Some(sig(2, 20))),
                (c.id.clone(), Some(sig(1, 64))),
            ],
        )
        .await
        .unwrap();
    assert!(store.similar_pending(1, 50).await.unwrap().ids.is_empty());
    let similar = store.similar_pastes(&a.id).await.unwrap();
    assert_eq!(similar.iter().map(|m| &m.id).collect::<Vec<_>>(), [&b.id]);
    assert_eq!(
        store.similar_pending(2, 50).await.unwrap().ids.len(),
        3,
        "a new key version recomputes"
    );
    sqlx::query("DELETE FROM discovery WHERE paste_id = $1")
        .bind(b.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM paste_similarity WHERE paste_id = $1")
        .bind(b.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "signatures go with discoverability");
    assert!(store.similar_pastes(&a.id).await.unwrap().is_empty());
}
