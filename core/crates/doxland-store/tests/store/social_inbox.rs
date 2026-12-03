use std::time::{Duration as StdDuration, Instant};

use doxland_store::social::{NotificationType, ReactionCode, ReactionTarget, ReadMark};
use doxland_store::{
    CommentEnvelope, NewComment, PageRequest, PasteModAction, Rank, StoreError, UserId, Visibility,
};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::{env, moderator};
use crate::social_fixtures::{keys, lasting, member, public};

fn first(limit: u32) -> PageRequest {
    PageRequest { after: None, limit }
}

#[sqlx::test(migrations = false)]
async fn the_inbox_reads_marks_and_resolves_titles(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let public = public(store, Some(&owner), "public words\nline\nline\n").await;
    let mut hidden = lasting(Some(&owner), "secret plans");
    hidden.visibility = Visibility::Unlisted;
    hidden.searchable = false;
    hidden.encrypted = true;
    let envelope_id = "A".repeat(43);
    let mut e2e = serde_json::Map::new();
    e2e.insert("v".to_owned(), serde_json::Value::from(2));
    e2e.insert(
        "id".to_owned(),
        serde_json::Value::String(envelope_id.clone()),
    );
    e2e.insert(
        "mode".to_owned(),
        serde_json::Value::String("key".to_owned()),
    );
    hidden.e2e = Some(e2e);
    let hidden = store.create_paste(&hidden).await.unwrap();
    for (paste, body, envelope) in [
        (&public, "nice", None),
        (
            &hidden,
            "",
            Some(CommentEnvelope {
                armored: "Q".repeat(600),
                revision_id: envelope_id.clone(),
            }),
        ),
    ] {
        store
            .post_comment(
                &keys(),
                &NewComment {
                    paste_id: paste.id.clone(),
                    author: fan.clone(),
                    body: body.to_owned(),
                    ip_hash: None,
                    envelope,
                },
                None,
            )
            .await
            .unwrap();
    }
    store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &ReactionTarget::Paste(public.id.clone()),
            ReactionCode::Heart,
            true,
        )
        .await
        .unwrap();
    assert_eq!(store.unread_notifications(owner.id).await.unwrap(), 3);
    let page = store.notifications(owner.id, &first(2)).await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].kind, NotificationType::Reaction);
    assert_eq!(page.items[0].codes, [ReactionCode::Heart]);
    let paste = page.items[0].paste.as_ref().unwrap();
    assert_eq!(paste.title.as_deref(), Some(public.title.as_str()));
    assert!(!paste.protected);
    let protected = page.items[1].paste.as_ref().unwrap();
    assert!(protected.protected);
    assert!(protected.title.is_none(), "titles only for public pastes");
    assert_eq!(
        page.items[1]
            .actor
            .as_ref()
            .unwrap()
            .username
            .as_ref()
            .unwrap()
            .as_str(),
        "deniz_ops"
    );
    let rest = store
        .notifications(
            owner.id,
            &PageRequest {
                after: page.next.clone(),
                limit: 2,
            },
        )
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.items[0].kind, NotificationType::Comment);
    assert!(rest.next.is_none());
    store
        .read_notifications(owner.id, ReadMark::Through(page.items[1].id))
        .await
        .unwrap();
    assert_eq!(store.unread_notifications(owner.id).await.unwrap(), 1);
    store
        .read_notifications(owner.id, ReadMark::All)
        .await
        .unwrap();
    assert_eq!(store.unread_notifications(owner.id).await.unwrap(), 0);
    assert_eq!(
        store
            .read_notifications(fan.id, ReadMark::Through(page.items[0].id))
            .await
            .unwrap(),
        0,
        "nobody marks another inbox"
    );
}

#[sqlx::test(migrations = false)]
async fn prefs_switch_channels_and_telegram_rows_are_acknowledged(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let defaults = store.notification_prefs(owner.id).await.unwrap();
    assert_eq!(defaults.site, NotificationType::SWITCHABLE);
    assert_eq!(defaults.site.len(), 16);
    assert!(defaults.site.contains(&NotificationType::Friend));
    assert!(defaults.site.contains(&NotificationType::Group));
    assert!(!defaults.site.contains(&NotificationType::Message));
    assert!(!defaults.telegram_linked);
    assert!(matches!(
        store
            .set_notification_prefs(owner.id, &[NotificationType::FollowingMore], &[])
            .await,
        Err(StoreError::Field { field: "site", .. })
    ));
    assert!(matches!(
        store
            .set_notification_prefs(
                owner.id,
                &[NotificationType::Follow, NotificationType::Follow],
                &[]
            )
            .await,
        Err(StoreError::Field { field: "site", .. })
    ));
    assert!(matches!(
        store.set_telegram_link(UserId(Uuid::now_v7()), true).await,
        Err(StoreError::NotFound)
    ));
    store.set_telegram_link(owner.id, true).await.unwrap();
    store
        .set_notification_prefs(
            owner.id,
            &[NotificationType::Comment],
            &[NotificationType::Follow],
        )
        .await
        .unwrap();
    store.follow(&keys(), fan.id, owner.id, true).await.unwrap();
    let telegram = store.telegram_notifications(0, 50).await.unwrap();
    assert_eq!(telegram.items.len(), 1);
    assert_eq!(telegram.items[0].user_id, owner.id);
    assert_eq!(
        telegram.items[0].notification.kind,
        NotificationType::Follow
    );
    assert!(
        store
            .notifications(owner.id, &first(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(store.unread_notifications(owner.id).await.unwrap(), 0);
    store
        .ack_telegram_notifications(telegram.tail)
        .await
        .unwrap();
    let after = store.telegram_notifications(0, 50).await.unwrap();
    assert!(after.items.is_empty());
    assert_eq!(after.tail, 0);
    let later = store
        .telegram_notifications(telegram.tail, 50)
        .await
        .unwrap();
    assert_eq!(later.tail, telegram.tail);
    for bad in [0, 201] {
        assert!(store.telegram_notifications(0, bad).await.is_err());
    }
    store.set_telegram_link(owner.id, false).await.unwrap();
    assert!(
        !store
            .notification_prefs(owner.id)
            .await
            .unwrap()
            .telegram_linked
    );
}

#[sqlx::test(migrations = false)]
async fn moderation_and_milestones_notify_and_retention_prunes(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let meta = public(store, Some(&owner), "will be hidden\nline\nline\n").await;
    store
        .moderate_paste(&meta.id, PasteModAction::Hide, &moderator(), "check")
        .await
        .unwrap();
    store
        .add_views(&[(meta.id.clone(), 120)], OffsetDateTime::now_utc().date())
        .await
        .unwrap();
    store
        .add_views(&[(meta.id.clone(), 1)], OffsetDateTime::now_utc().date())
        .await
        .unwrap();
    let rows: Vec<(String, Option<String>, Option<i32>)> = sqlx::query_as(
        "SELECT type, event, threshold FROM notifications WHERE user_id = $1 ORDER BY created_at, id",
    )
    .bind(owner.id.0)
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("moderation".to_owned(), Some("hidden".to_owned()), None),
            ("milestone".to_owned(), None, Some(100)),
        ]
    );
    let milestones: i64 = sqlx::query_scalar("SELECT count(*) FROM paste_milestones")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(milestones, 2);
    sqlx::query("UPDATE notifications SET read_at = now() - interval '31 days'")
        .execute(&env.pool)
        .await
        .unwrap();
    let pruned = store
        .prune_social(
            OffsetDateTime::now_utc(),
            Instant::now() + StdDuration::from_secs(10),
        )
        .await
        .unwrap();
    assert_eq!(pruned.deleted, 2);
    assert!(!pruned.truncated);
}

#[sqlx::test(migrations = false)]
async fn an_account_keeps_at_most_one_thousand_rows(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    sqlx::query(
        "INSERT INTO notifications (user_id, type, created_at, updated_at, badge) \
         SELECT $1, 'badge', now() - make_interval(mins => n), now() - make_interval(mins => n), 'helpful' \
         FROM generate_series(1, 1000) AS n",
    )
    .bind(owner.id.0)
    .execute(&env.pool)
    .await
    .unwrap();
    store.follow(&keys(), fan.id, owner.id, true).await.unwrap();
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT type FROM notifications WHERE user_id = $1 ORDER BY updated_at DESC, id DESC",
    )
    .bind(owner.id.0)
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1000);
    assert_eq!(rows[0], "follow", "the oldest row went, the new one stayed");
}
