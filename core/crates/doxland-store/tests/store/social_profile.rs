use doxland_store::social::{Badge, NewBanner, ReactionCode, ReactionTarget, Week};
use doxland_store::{BioState, Rank, StoreError, TombstoneReason};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env, grant};
use crate::social_fixtures::{backdate, clean, keys, listed, member};

#[sqlx::test(migrations = false)]
async fn stats_and_badges_come_from_stored_facts(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let meta = listed(store, Some(&author), "first public paste\nline\nline\n").await;
    store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &ReactionTarget::Paste(meta.id.clone()),
            ReactionCode::Plus,
            true,
        )
        .await
        .unwrap();
    store
        .follow(&keys(), fan.id, author.id, true)
        .await
        .unwrap();
    let stats = store.user_stats(author.id).await.unwrap();
    assert_eq!(stats.pastes, 1);
    assert_eq!(stats.reactions, 1);
    assert_eq!(stats.followers, 1);
    assert_eq!(stats.per_month.len(), 12);
    assert_eq!(stats.per_month[11], 1);
    assert_eq!(
        stats.top.iter().map(|m| &m.id).collect::<Vec<_>>(),
        [&meta.id]
    );
    sqlx::query("UPDATE social_cursors SET at = now() - interval '1 hour' WHERE name = 'badges'")
        .execute(&env.pool)
        .await
        .unwrap();
    store.refresh_user_stats(200).await.unwrap();
    assert!(store.award_badges(200).await.unwrap() >= 1);
    let badges = store.user_badges(author.id, false).await.unwrap();
    assert_eq!(
        badges.iter().map(|b| b.badge).collect::<Vec<_>>(),
        [Badge::FirstPaste]
    );
    assert_eq!(store.award_badges(200).await.unwrap(), 0);
    store
        .revoke_badge(author.id, Badge::FirstPaste, &admin(), "mistake")
        .await
        .unwrap();
    assert!(store.user_badges(author.id, true).await.unwrap().is_empty());
    assert!(matches!(
        store
            .revoke_badge(author.id, Badge::FirstPaste, &admin(), "again")
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        store
            .revoke_badge(author.id, Badge::Helpful, &crate::common::moderator(), "no")
            .await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn weekly_best_scores_dedupes_caps_and_freezes(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let week = Week::containing(OffsetDateTime::now_utc()).previous();
    let author = member(store, "ayla_dev", 40).await;
    let mut fans = Vec::new();
    for n in 0..4 {
        fans.push(member(store, &format!("fan_{n}"), 40).await);
    }
    let mut pastes = Vec::new();
    for n in 0..3 {
        let meta = listed(
            store,
            Some(&author),
            &format!("good paste {n}\nline\nline\n"),
        )
        .await;
        backdate(&env.pool, &meta.id, week.start() + Duration::hours(n + 1)).await;
        pastes.push(meta);
    }
    let anon = listed(store, None, "anonymous gem\nline\nline\n").await;
    backdate(&env.pool, &anon.id, week.start() + Duration::hours(10)).await;
    for meta in pastes.iter().chain([&anon]) {
        for fan in &fans {
            store
                .react(
                    &keys(),
                    fan.id,
                    Rank::None,
                    &ReactionTarget::Paste(meta.id.clone()),
                    ReactionCode::Plus,
                    true,
                )
                .await
                .unwrap();
        }
    }
    sqlx::query("UPDATE paste_reactions SET created_at = $1")
        .bind(week.start() + Duration::days(1))
        .execute(&env.pool)
        .await
        .unwrap();
    let so_far = store
        .best_of_week(week, week.end() + Duration::hours(1))
        .await
        .unwrap();
    assert!(!so_far.frozen);
    let authors: Vec<_> = so_far.items.iter().map(|i| i.paste.owner_id).collect();
    assert_eq!(
        authors.iter().filter(|a| **a == Some(author.id)).count(),
        2,
        "at most two per author"
    );
    assert!(so_far.items.iter().any(|i| i.paste.id == anon.id));
    assert!(so_far.items.windows(2).all(|w| w[0].score >= w[1].score));
    assert!(
        store
            .best_of_week(week.next().next(), OffsetDateTime::now_utc())
            .await
            .is_err()
    );
    let frozen = store
        .freeze_weeks(doxland_store::social::freeze_at(week) + Duration::minutes(1))
        .await
        .unwrap();
    assert!(frozen >= 1);
    let list = store
        .best_of_week(week, OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert!(list.frozen);
    assert_eq!(list.items.len(), so_far.items.len());
    let badges = store.user_badges(author.id, false).await.unwrap();
    assert!(badges.iter().any(|b| b.badge == Badge::WeeklyBest));
}

#[sqlx::test(migrations = false)]
async fn banners_need_a_paid_rank_and_follow_the_shape_rules(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let user = member(store, "ayla_dev", 30).await;
    let banner = |content: &str| NewBanner {
        owner: user.clone(),
        content: content.to_owned(),
        creator_ip_hash: None,
    };
    assert!(matches!(
        store.set_banner(&banner(" _\n|_|")).await,
        Err(StoreError::Refused("rank_required"))
    ));
    grant(store, user.id, Rank::Rich).await;
    assert!(matches!(
        store.set_banner(&banner(&"x".repeat(81))).await,
        Err(StoreError::Field {
            code: "too_wide",
            ..
        })
    ));
    let meta = store.set_banner(&banner(" _\n|_|")).await.unwrap();
    assert_eq!(meta.purpose, Some(doxland_store::Purpose::Banner));
    let own = store
        .banner(user.id, Some(user.id), false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(own.state, BioState::Pending);
    assert_eq!(own.text.as_deref(), Some(" _\n|_|"));
    assert!(store.banner(user.id, None, false).await.unwrap().is_none());
    clean(store, &meta).await;
    let shown = store.banner(user.id, None, false).await.unwrap().unwrap();
    assert_eq!(shown.state, BioState::Shown);
    grant(store, user.id, Rank::None).await;
    assert!(
        store.banner(user.id, None, false).await.unwrap().is_none(),
        "kept but not shown"
    );
    grant(store, user.id, Rank::Elite).await;
    assert!(store.banner(user.id, None, false).await.unwrap().is_some());
    let edited = store.set_banner(&banner("+-+\n| |\n+-+")).await.unwrap();
    assert_eq!(edited.id, meta.id);
    store.delete_banner(user.id).await.unwrap();
    assert!(
        store
            .banner(user.id, Some(user.id), false)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        store.delete_banner(user.id).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn cards_show_only_discoverable_pastes_and_active_profiles(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let user = member(store, "ayla_dev", 30).await;
    assert!(store.card_user("ayla_dev").await.unwrap().is_none());
    let meta = listed(store, Some(&user), "card worthy\nline\nline\n").await;
    let card = store.card_paste(&meta.id).await.unwrap().unwrap();
    assert_eq!(card.meta.id, meta.id);
    let profile = store.card_user("ayla_dev").await.unwrap().unwrap();
    assert_eq!(profile.user_id, user.id);
    assert!(store.card_user("Not A Name").await.unwrap().is_none());
    store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert!(store.card_paste(&meta.id).await.unwrap().is_none());
    assert!(store.card_user("ayla_dev").await.unwrap().is_none());
}

#[sqlx::test(migrations = false)]
async fn erasing_an_account_removes_its_social_rows(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let user = member(store, "ayla_dev", 30).await;
    let other = member(store, "deniz_ops", 30).await;
    store
        .follow(&keys(), user.id, other.id, true)
        .await
        .unwrap();
    store
        .follow(&keys(), other.id, user.id, true)
        .await
        .unwrap();
    store
        .block_user(
            &keys(),
            &crate::social_fixtures::block_sealer(2),
            user.id,
            other.id,
            true,
        )
        .await
        .unwrap();
    let report = store.erase_account(user.id, 100).await.unwrap();
    assert_eq!(report.pastes_left, 0);
    for sql in [
        "SELECT count(*) FROM follows WHERE follower_id = $1 OR followed_id = $1",
        "SELECT count(*) FROM blocks WHERE blocker_id = $1",
        "SELECT count(*) FROM follow_notices WHERE follower_id = $1 OR followed_id = $1",
        "SELECT count(*) FROM user_directory WHERE user_id = $1",
    ] {
        let left: i64 = sqlx::query_scalar(sql)
            .bind(user.id.0)
            .fetch_one(&env.pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "{sql}");
    }
}
