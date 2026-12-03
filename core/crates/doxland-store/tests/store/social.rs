use doxland_store::{
    CollectionId, FlagType, IpHash, NewCollection, NewReport, NewScanFlag, PageRequest, PasteId,
    PasteModAction, ReportReason, ReportTarget, Reporter, Severity, StoreError, TombstoneReason,
    UserId, Visibility,
};
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{admin, env, first_page, owned, owner, paste};

async fn age(pool: &PgPool, id: &PasteId, days: i64) {
    sqlx::query(
        "UPDATE pastes SET created_at = now() - make_interval(days => $2::int4) WHERE id = $1",
    )
    .bind(id.as_str())
    .bind(i32::try_from(days).unwrap())
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn bookmarks_are_idempotent_private_and_capped(pool: PgPool) {
    let env = env(pool).await;
    let alice = UserId(Uuid::now_v7());
    let meta = env.store.create_paste(&paste("keep this")).await.unwrap();
    assert!(env.store.add_bookmark(alice, &meta.id).await.unwrap());
    assert!(!env.store.add_bookmark(alice, &meta.id).await.unwrap());
    assert!(env.store.is_bookmarked(alice, &meta.id).await.unwrap());
    assert!(
        !env.store
            .is_bookmarked(UserId(Uuid::now_v7()), &meta.id)
            .await
            .unwrap()
    );
    assert!(matches!(
        env.store.add_bookmark(alice, &PasteId::generate()).await,
        Err(StoreError::NotFound)
    ));
    let listed = env.store.bookmarks(alice, &first_page(10)).await.unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].paste.id, meta.id);
    assert!(env.store.remove_bookmark(alice, &meta.id).await.unwrap());
    assert!(!env.store.remove_bookmark(alice, &meta.id).await.unwrap());
    let hidden = env.store.create_paste(&paste("watched")).await.unwrap();
    env.store.add_bookmark(alice, &hidden.id).await.unwrap();
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    let shown = env.store.bookmarks(alice, &first_page(10)).await.unwrap();
    assert_eq!(
        shown.items[0].paste.status,
        doxland_store::PasteStatus::Hidden
    );
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Purge, &admin(), "gone")
        .await
        .unwrap();
    assert!(
        env.store
            .bookmarks(alice, &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(matches!(
        env.store.add_bookmark(alice, &hidden.id).await,
        Err(StoreError::Gone(TombstoneReason::Purged))
    ));
    let targets: Vec<PasteId> = {
        let mut out = Vec::new();
        for n in 0..12 {
            out.push(
                env.store
                    .create_paste(&paste(&format!("target {n}")))
                    .await
                    .unwrap()
                    .id,
            );
        }
        out
    };
    let many: Vec<String> = sqlx::query_scalar(
        "WITH b AS (INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
         VALUES (sha256('marks'::bytea), 4, 4, 'inline', '\\x00000000', 998) RETURNING hash) \
         INSERT INTO pastes (id, title, visibility, blob_hash, size_bytes, line_count) \
         SELECT 'M' || lpad(g.n::text, 11, '0'), 'mark', 'public', b.hash, 4, 1 \
         FROM generate_series(1, 998) AS g(n), b RETURNING id",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bookmarks (user_id, paste_id, created_at) \
         SELECT $1, id, now() - make_interval(secs => ord::int4) \
         FROM unnest($2::text[]) WITH ORDINALITY AS m(id, ord)",
    )
    .bind(alice.0)
    .bind(&many)
    .execute(&env.pool)
    .await
    .unwrap();
    let mut tasks = Vec::new();
    for id in targets.iter().take(10) {
        let store = env.store.clone();
        let id = id.clone();
        tasks.push(tokio::spawn(
            async move { store.add_bookmark(alice, &id).await },
        ));
    }
    let mut added = 0;
    let mut refused = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(true) => added += 1,
            Err(StoreError::LimitExceeded("bookmarks")) => refused += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((added, refused), (2, 8));
    let first = env.store.bookmarks(alice, &first_page(100)).await.unwrap();
    assert_eq!(first.items.len(), 100);
    let second = env
        .store
        .bookmarks(
            alice,
            &PageRequest {
                after: first.next.clone(),
                limit: 100,
            },
        )
        .await
        .unwrap();
    assert!(
        second
            .items
            .iter()
            .all(|b| first.items.iter().all(|a| a.paste.id != b.paste.id))
    );
}

async fn uniques(pool: &PgPool, id: &PasteId, days_ago: i32, uniques: i32) {
    sqlx::query(
        "INSERT INTO paste_uniques (paste_id, day, uniques) \
         VALUES ($1, (now() AT TIME ZONE 'UTC')::date - $2, $3) \
         ON CONFLICT (paste_id, day) DO UPDATE SET uniques = EXCLUDED.uniques",
    )
    .bind(id.as_str())
    .bind(days_ago)
    .bind(uniques)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn uniques_are_validated_merged_and_capped(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("count me")).await.unwrap();
    let today = OffsetDateTime::now_utc().date();
    assert_eq!(
        env.store
            .add_uniques(&[
                (meta.id.clone(), today, 300),
                (meta.id.clone(), today, 150),
                (PasteId::generate(), today, 5),
            ])
            .await
            .unwrap(),
        1
    );
    env.store
        .add_uniques(&[(meta.id.clone(), today, 400)])
        .await
        .unwrap();
    let stored: i32 = sqlx::query_scalar("SELECT uniques FROM paste_uniques WHERE paste_id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, 500);
    for bad in [
        vec![(meta.id.clone(), today, 0)],
        vec![(meta.id.clone(), today, 501)],
        vec![(meta.id.clone(), today - Duration::days(2), 1)],
    ] {
        assert!(matches!(
            env.store.add_uniques(&bad).await,
            Err(StoreError::Invalid(_))
        ));
    }
    let gone = env.store.create_paste(&paste("tombstoned")).await.unwrap();
    env.store
        .delete_paste(&gone.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert_eq!(
        env.store
            .add_uniques(&[(gone.id.clone(), today, 3)])
            .await
            .unwrap(),
        0
    );
}

#[sqlx::test(migrations = false)]
async fn trending_ranks_decayed_uniques_and_excludes_flagged_reported_and_capped_authors(
    pool: PgPool,
) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut ranked = Vec::new();
    for (title, today, older) in [
        ("fresh", 100, 0),
        ("yesterday", 0, 80),
        ("steady", 20, 20),
        ("too few", 4, 0),
    ] {
        let mut new = paste(title);
        new.title = title.to_owned();
        new.creator_ip_hash = Some(IpHash([u8::try_from(ranked.len()).unwrap() + 1; 16]));
        let meta = env.store.create_paste(&new).await.unwrap();
        if today > 0 {
            uniques(&env.pool, &meta.id, 0, today).await;
        }
        if older > 0 {
            uniques(&env.pool, &meta.id, 1, older).await;
        }
        ranked.push(meta.id);
    }
    let old = env
        .store
        .create_paste(&paste("old but busy"))
        .await
        .unwrap();
    age(&env.pool, &old.id, 70).await;
    uniques(&env.pool, &old.id, 0, 60).await;
    let mut excluded = Vec::new();
    let mut unlisted = owned(paste("unlisted"), &alice);
    unlisted.visibility = Visibility::Unlisted;
    unlisted.searchable = false;
    unlisted.encrypted = true;
    let mut limited = paste("limited");
    limited.visibility = Visibility::Unlisted;
    limited.max_views = Some(5);
    limited.comments_enabled = false;
    limited.searchable = false;
    limited.encrypted = true;
    for new in [unlisted, limited] {
        let meta = env.store.create_paste(&new).await.unwrap();
        uniques(&env.pool, &meta.id, 0, 100).await;
        excluded.push(meta.id);
    }
    let flagged = env.store.create_paste(&paste("leaky")).await.unwrap();
    uniques(&env.pool, &flagged.id, 0, 100).await;
    env.store
        .add_scan_flag(&NewScanFlag {
            paste_id: flagged.id.clone(),
            blob_hash: flagged.blob_hash.unwrap(),
            flag_type: FlagType::PersonalData,
            severity: Severity::High,
            detector: "pii.email".to_owned(),
            summary: "emails".to_owned(),
            evidence: json!([]),
        })
        .await
        .unwrap();
    let reported = env.store.create_paste(&paste("reported")).await.unwrap();
    uniques(&env.pool, &reported.id, 0, 100).await;
    env.store
        .create_report(&NewReport {
            target: ReportTarget::Paste(reported.id.clone()),
            reason: ReportReason::Spam,
            details: String::new(),
            reporter: Reporter::Anonymous(IpHash([77; 16])),
            review_token: None,
        })
        .await
        .unwrap();
    let mut prolific = Vec::new();
    for n in 0..5 {
        let meta = env
            .store
            .create_paste(&owned(paste(&format!("prolific {n}")), &alice))
            .await
            .unwrap();
        uniques(&env.pool, &meta.id, 0, 30 + n).await;
        prolific.push(meta.id);
    }
    for id in ranked.iter().chain([&old.id]).chain(&prolific) {
        let meta = env.store.get_paste(id).await.unwrap();
        crate::social_fixtures::clean(&env.store, &meta).await;
    }
    crate::social_fixtures::sync(&env.store).await;
    let report = env.store.compute_trending().await.unwrap();
    assert_eq!(report.ranked, 7);
    assert_eq!(report.candidates, 9);
    let page = env.store.trending(100).await.unwrap();
    assert!(page.computed_at.is_some());
    let ids: Vec<PasteId> = page
        .items
        .iter()
        .map(|item| item.paste.id.clone())
        .collect();
    assert_eq!(page.items[0].paste.id, ranked[0]);
    assert!(
        page.items
            .windows(2)
            .all(|pair| pair[0].score >= pair[1].score)
    );
    assert!(
        page.items
            .windows(2)
            .all(|pair| pair[0].rank < pair[1].rank)
    );
    assert!(!ids.contains(&ranked[3]));
    for id in excluded.iter().chain([&flagged.id, &reported.id]) {
        assert!(!ids.contains(id), "{id}");
    }
    assert_eq!(
        prolific.iter().filter(|id| ids.contains(id)).count(),
        3,
        "author cap"
    );
    assert!(ids.contains(&prolific[4]) && !ids.contains(&prolific[0]));
    let yesterday = page
        .items
        .iter()
        .find(|item| item.paste.id == ranked[1])
        .unwrap();
    let fresh = page
        .items
        .iter()
        .find(|item| item.paste.id == ranked[0])
        .unwrap();
    let half = 2f64.powf(-0.5);
    assert!(fresh.score >= 100.0 * half - 0.01 && fresh.score <= 100.0);
    assert!(
        yesterday.score <= 80.0 * half + 0.01 && yesterday.score >= 80.0 * 2f64.powf(-1.5) - 0.01
    );
    assert_eq!((fresh.uniques, yesterday.uniques), (100, 80));
    let busy = page
        .items
        .iter()
        .find(|item| item.paste.id == old.id)
        .unwrap();
    assert!(busy.score < fresh.score);
    env.store
        .moderate_paste(&ranked[0], PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    let after = env.store.trending(100).await.unwrap();
    assert!(after.items.iter().all(|item| item.paste.id != ranked[0]));
    assert_eq!(after.items[0].rank, 2);
    assert!(matches!(
        env.store.trending(0).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.trending(101).await,
        Err(StoreError::Invalid(_))
    ));
    env.store
        .delete_paste(&ranked[1], TombstoneReason::Token)
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM trending WHERE paste_id = $1")
        .bind(ranked[1].as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let again = env.store.compute_trending().await.unwrap();
    assert_eq!(again.ranked, 5);
    let snapshot: i64 = sqlx::query_scalar("SELECT count(*) FROM trending")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(snapshot, 5);
}

#[sqlx::test(migrations = false)]
async fn stats_roll_up_public_days_and_cache_the_public_view(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    for (syntax, visibility, encrypted, days) in [
        ("rust", Visibility::Public, false, 0),
        ("rust", Visibility::Public, false, 0),
        ("python", Visibility::Public, false, 1),
        ("text", Visibility::Public, false, 0),
        ("text", Visibility::Unlisted, true, 0),
        ("text", Visibility::Unlisted, true, 0),
        ("sql", Visibility::Public, false, 5),
    ] {
        let mut new = owned(paste(&format!("{syntax} {days}")), &alice);
        new.syntax = syntax.to_owned();
        if syntax != "text" {
            new.display = doxland_store::Display::Code;
        }
        new.visibility = visibility;
        new.encrypted = encrypted;
        new.searchable = visibility == Visibility::Public && !encrypted;
        if encrypted {
            new.title = String::new();
        }
        let meta = env.store.create_paste(&new).await.unwrap();
        if days > 0 {
            sqlx::query(
                "UPDATE pastes SET created_at = (now() AT TIME ZONE 'UTC')::date::timestamp \
                 AT TIME ZONE 'UTC' - make_interval(days => $2) + interval '1 hour' WHERE id = $1",
            )
            .bind(meta.id.as_str())
            .bind(days)
            .execute(&env.pool)
            .await
            .unwrap();
        }
    }
    let first = env.store.rollup_stats().await.unwrap();
    assert_eq!(first.days, 30);
    let second = env.store.rollup_stats().await.unwrap();
    assert_eq!(second.days, 2);
    let rows: Vec<(i32, i32)> =
        sqlx::query_as("SELECT pastes, public_pastes FROM daily_stats ORDER BY day DESC LIMIT 2")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(rows, [(5, 3), (1, 1)]);
    sqlx::query(
        "UPDATE daily_stats SET pastes = 99, public_pastes = 0 \
         WHERE day = (now() AT TIME ZONE 'UTC')::date - 5",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    env.store.rollup_stats().await.unwrap();
    let kept: i32 = sqlx::query_scalar(
        "SELECT pastes FROM daily_stats WHERE day = (now() AT TIME ZONE 'UTC')::date - 5",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(kept, 99);
    env.store
        .create_collection(&NewCollection {
            id: CollectionId::generate(),
            owner_id: alice.id,
            owner_name: alice.name.clone(),
            title: "shared".to_owned(),
            description: String::new(),
            visibility: Visibility::Public,
        })
        .await
        .unwrap();
    let stats = env.store.public_stats_v2().await.unwrap();
    assert_eq!(stats.days.len(), 30);
    assert_eq!(stats.days.last().unwrap().1, 5);
    assert_eq!(stats.days[stats.days.len() - 2].1, 1);
    assert_eq!(stats.pastes_30d, 5 + 1 + 99);
    assert_eq!(
        stats.syntaxes,
        [
            ("rust".to_owned(), 2),
            ("python".to_owned(), 1),
            ("sql".to_owned(), 1)
        ]
    );
    assert_eq!(stats.collections, 1);
    assert_eq!(stats.public_pastes, 5);
    env.store
        .create_paste(&paste("after the cache"))
        .await
        .unwrap();
    let cached = env.store.public_stats_v2().await.unwrap();
    assert_eq!(cached, stats);
    sqlx::query(
        "INSERT INTO daily_stats (day, pastes, public_pastes, computed_at) \
         VALUES ((now() AT TIME ZONE 'UTC')::date - 401, 1, 1, now())",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    let retention = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(retention.stats_deleted, 1);
}
