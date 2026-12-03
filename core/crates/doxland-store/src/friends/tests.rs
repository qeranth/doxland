use sqlx::PgPool;

use super::testing::{ban, fixture, member, mentions, staff};
use super::{
    Action, Error, FRIENDS_MAX, ListVisibility, NEW_ACCOUNT_REQUESTS_PER_DAY, Refusal, Requests,
    Settings, State,
};
use crate::Store;
use crate::error::StoreError;
use crate::social::NotificationType;
use crate::types::{PageRequest, UserId};

fn refusal(result: Result<State, StoreError>) -> Refusal {
    match result {
        Err(StoreError::Friend(Error::Refused(refusal))) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn first_page(limit: u32) -> PageRequest {
    PageRequest { limit, after: None }
}

async fn inbox(store: &Store, user: UserId) -> Vec<(NotificationType, Option<UserId>)> {
    store
        .notifications(user, &first_page(50))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| (item.kind, item.actor.map(|actor| actor.user_id)))
        .collect()
}

async fn owned(pool: &PgPool, table: &str, user: UserId) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM core.{table} WHERE owner_id = $1"
    )))
    .bind(user.0)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn friend_requests_become_friendships_stored_only_sealed(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_friend", 30).await;
    let bo = member(&fx.store, "bo_friend", 30).await;
    assert_eq!(
        friends.act(ana, bo, Action::Request).await.unwrap(),
        State::Sent
    );
    assert_eq!(
        friends.act(ana, bo, Action::Request).await.unwrap(),
        State::Sent
    );
    assert_eq!(
        friends.relation(Some(bo), ana).await.unwrap().state,
        State::Received
    );
    assert_eq!(
        friends.relation(Some(ana), bo).await.unwrap().state,
        State::Sent
    );
    assert_eq!(
        inbox(&fx.store, bo).await,
        vec![(NotificationType::FriendRequest, Some(ana))]
    );
    for user in [ana, bo] {
        assert_eq!(
            mentions(&fx.pool, "friend_requests", user).await,
            owned(&fx.pool, "friend_requests", user).await
        );
        assert_eq!(mentions(&fx.pool, "notifications", ana).await, 0);
    }
    let incoming = friends.requests(bo, true, &first_page(50)).await.unwrap();
    assert_eq!(incoming.items.len(), 1);
    assert_eq!(incoming.items[0].user, ana);
    assert_eq!(
        friends.act(bo, ana, Action::Accept).await.unwrap(),
        State::Friends
    );
    assert!(friends.are_friends(ana, bo).await.unwrap());
    assert!(friends.are_friends(bo, ana).await.unwrap());
    assert_eq!(owned(&fx.pool, "friend_requests", ana).await, 0);
    assert_eq!(owned(&fx.pool, "friend_requests", bo).await, 0);
    for user in [ana, bo] {
        assert_eq!(owned(&fx.pool, "friends", user).await, 1);
        assert_eq!(
            mentions(&fx.pool, "friends", user).await,
            1,
            "an account id appears only as the owner of its own row"
        );
    }
    assert_eq!(inbox(&fx.store, bo).await, vec![]);
    assert_eq!(
        inbox(&fx.store, ana).await,
        vec![(NotificationType::FriendAccepted, Some(bo))]
    );
    assert_eq!(mentions(&fx.pool, "notifications", bo).await, 0);
    let listed = friends.list(Some(ana), ana, &first_page(50)).await.unwrap();
    assert_eq!(
        listed
            .items
            .iter()
            .map(|item| item.user)
            .collect::<Vec<_>>(),
        vec![bo]
    );
    assert_eq!(
        friends.act(ana, bo, Action::Request).await.unwrap(),
        State::Friends
    );
    assert_eq!(
        friends.act(bo, ana, Action::Remove).await.unwrap(),
        State::None
    );
    assert!(!friends.are_friends(ana, bo).await.unwrap());
    assert_eq!(owned(&fx.pool, "friends", ana).await, 0);
    assert_eq!(
        refusal(friends.act(bo, ana, Action::Remove).await),
        Refusal::NotFound
    );
}

#[sqlx::test(migrations = false)]
async fn friend_declines_are_silent_and_hold_the_sender_for_thirty_days(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_decline", 30).await;
    let bo = member(&fx.store, "bo_decline", 30).await;
    friends.act(ana, bo, Action::Request).await.unwrap();
    assert_eq!(
        friends.act(bo, ana, Action::Decline).await.unwrap(),
        State::None
    );
    assert_eq!(
        friends.relation(Some(ana), bo).await.unwrap().state,
        State::Sent
    );
    assert_eq!(inbox(&fx.store, bo).await, vec![]);
    assert_eq!(
        refusal(friends.act(bo, ana, Action::Accept).await),
        Refusal::NotFound
    );
    assert_eq!(
        friends.act(ana, bo, Action::Cancel).await.unwrap(),
        State::None
    );
    assert_eq!(
        refusal(friends.act(ana, bo, Action::Request).await),
        Refusal::CannotRequest
    );
    assert!(!friends.relation(Some(ana), bo).await.unwrap().can_request);
    assert_eq!(
        friends.act(bo, ana, Action::Request).await.unwrap(),
        State::Sent
    );
    assert_eq!(
        friends.act(ana, bo, Action::Accept).await.unwrap(),
        State::Friends
    );
}

#[sqlx::test(migrations = false)]
async fn friend_crossing_requests_and_cancels_settle_both_sides(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_cross", 30).await;
    let bo = member(&fx.store, "bo_cross", 30).await;
    let cy = member(&fx.store, "cy_cross", 30).await;
    friends.act(ana, bo, Action::Request).await.unwrap();
    assert_eq!(
        friends.act(bo, ana, Action::Request).await.unwrap(),
        State::Friends
    );
    assert_eq!(inbox(&fx.store, bo).await, vec![]);
    friends.act(ana, cy, Action::Request).await.unwrap();
    assert_eq!(
        friends.act(ana, cy, Action::Cancel).await.unwrap(),
        State::None
    );
    assert_eq!(inbox(&fx.store, cy).await, vec![]);
    assert_eq!(
        refusal(friends.act(ana, cy, Action::Cancel).await),
        Refusal::NotFound
    );
    assert_eq!(
        friends.act(ana, cy, Action::Request).await.unwrap(),
        State::Sent
    );
    assert_eq!(
        refusal(friends.act(ana, ana, Action::Request).await),
        Refusal::CannotRequest
    );
}

#[sqlx::test(migrations = false)]
async fn friend_refusals_share_one_answer_for_every_reason(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_probe", 30).await;
    let closed = member(&fx.store, "closed_probe", 30).await;
    let picky = member(&fx.store, "picky_probe", 30).await;
    let banned = member(&fx.store, "banned_probe", 30).await;
    let blocker = member(&fx.store, "blocker_probe", 30).await;
    let admin = staff(&fx.store, "staff_probe").await;
    friends
        .put_settings(
            closed,
            Settings {
                requests: Requests::Nobody,
                ..Settings::DEFAULT
            },
        )
        .await
        .unwrap();
    friends
        .put_settings(
            picky,
            Settings {
                requests: Requests::Following,
                ..Settings::DEFAULT
            },
        )
        .await
        .unwrap();
    ban(&fx.store, &admin, banned).await;
    let social = fx.store.social_keys().await.unwrap();
    let sealer = fx.store.block_sealer(blocker).await.unwrap();
    fx.store
        .block_user(&social, &sealer, blocker, ana, true)
        .await
        .unwrap();
    let unknown = UserId(uuid::Uuid::now_v7());
    for target in [closed, picky, banned, blocker, unknown] {
        assert_eq!(
            refusal(friends.act(ana, target, Action::Request).await),
            Refusal::CannotRequest
        );
        assert!(
            !friends
                .relation(Some(ana), target)
                .await
                .unwrap()
                .can_request
        );
    }
    fx.store.follow(&social, picky, ana, true).await.unwrap();
    assert!(
        friends
            .relation(Some(ana), picky)
            .await
            .unwrap()
            .can_request
    );
    assert_eq!(
        friends.act(ana, picky, Action::Request).await.unwrap(),
        State::Sent
    );
}

#[sqlx::test(migrations = false)]
async fn friend_limits_cap_new_accounts_and_full_lists(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let fresh = member(&fx.store, "fresh_limit", 1).await;
    let mut targets = Vec::new();
    for i in 0..=NEW_ACCOUNT_REQUESTS_PER_DAY {
        targets.push(member(&fx.store, &format!("target_{i:02}"), 30).await);
    }
    for target in targets
        .iter()
        .take(usize::try_from(NEW_ACCOUNT_REQUESTS_PER_DAY).unwrap())
    {
        assert_eq!(
            friends.act(fresh, *target, Action::Request).await.unwrap(),
            State::Sent
        );
    }
    let last = *targets.last().unwrap();
    assert_eq!(
        refusal(friends.act(fresh, last, Action::Request).await),
        Refusal::CannotRequest
    );
    let full = member(&fx.store, "full_limit", 30).await;
    let other = member(&fx.store, "other_limit", 30).await;
    sqlx::query(
        "INSERT INTO core.friends (owner_id, pair_tag, friend_sealed, tag_v) \
         SELECT $1, decode(md5('t' || g) || md5('u' || g), 'hex'), \
                '\\x44585331'::bytea || decode(repeat('ab', 63), 'hex'), 1 FROM generate_series(1, $2) AS g",
    )
    .bind(full.0)
    .bind(FRIENDS_MAX)
    .execute(&fx.pool)
    .await
    .unwrap();
    assert_eq!(
        refusal(friends.act(full, other, Action::Request).await),
        Refusal::CannotRequest
    );
    friends.act(other, full, Action::Request).await.unwrap();
    assert_eq!(
        refusal(friends.act(full, other, Action::Accept).await),
        Refusal::CannotRequest
    );
    assert_eq!(
        friends.relation(Some(other), full).await.unwrap().state,
        State::Sent
    );
}

#[sqlx::test(migrations = false)]
async fn friend_lists_follow_their_visibility_setting(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let owner = member(&fx.store, "owner_list", 30).await;
    let pal = member(&fx.store, "pal_list", 30).await;
    let stranger = member(&fx.store, "stranger_list", 30).await;
    friends.act(pal, owner, Action::Request).await.unwrap();
    friends.act(owner, pal, Action::Accept).await.unwrap();
    let visible = |viewer: Option<UserId>| async move {
        friends.list(viewer, owner, &first_page(10)).await.is_ok()
    };
    assert!(visible(Some(owner)).await);
    assert!(!visible(Some(pal)).await);
    assert!(!visible(Some(stranger)).await);
    assert!(!visible(None).await);
    assert_eq!(
        friends.relation(Some(pal), owner).await.unwrap().count,
        None
    );
    friends
        .put_settings(
            owner,
            Settings {
                list: ListVisibility::Friends,
                ..Settings::DEFAULT
            },
        )
        .await
        .unwrap();
    assert!(visible(Some(pal)).await);
    assert!(!visible(Some(stranger)).await);
    assert_eq!(
        friends.relation(Some(pal), owner).await.unwrap().count,
        Some(1)
    );
    friends
        .put_settings(
            owner,
            Settings {
                list: ListVisibility::Everyone,
                ..Settings::DEFAULT
            },
        )
        .await
        .unwrap();
    assert!(visible(Some(stranger)).await);
    assert!(visible(None).await);
    let social = fx.store.social_keys().await.unwrap();
    let sealer = fx.store.block_sealer(owner).await.unwrap();
    fx.store
        .block_user(&social, &sealer, owner, stranger, true)
        .await
        .unwrap();
    assert!(!visible(Some(stranger)).await);
    assert_eq!(
        friends.settings(owner).await.unwrap().list,
        ListVisibility::Everyone
    );
}

#[sqlx::test(migrations = false)]
async fn friend_blocks_and_erasure_remove_both_sides(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_end", 30).await;
    let bo = member(&fx.store, "bo_end", 30).await;
    let cy = member(&fx.store, "cy_end", 30).await;
    friends.act(ana, bo, Action::Request).await.unwrap();
    friends.act(bo, ana, Action::Accept).await.unwrap();
    friends.act(cy, ana, Action::Request).await.unwrap();
    let mut tx = fx.pool.begin().await.unwrap();
    super::on_block(&mut tx, &fx.store, ana, cy).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        friends.relation(Some(cy), ana).await.unwrap().state,
        State::None
    );
    assert_eq!(owned(&fx.pool, "friend_requests", cy).await, 0);
    friends.act(cy, bo, Action::Request).await.unwrap();
    let mut tx = fx.pool.begin().await.unwrap();
    super::erase(&fx.store, &mut tx, bo).await.unwrap();
    tx.commit().await.unwrap();
    assert!(!friends.are_friends(ana, bo).await.unwrap());
    assert_eq!(owned(&fx.pool, "friends", ana).await, 0);
    assert_eq!(owned(&fx.pool, "friend_requests", cy).await, 0);
}

#[sqlx::test(migrations = false)]
async fn friend_pages_walk_every_row_once(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let hub = member(&fx.store, "hub_pages", 30).await;
    let mut expected = Vec::new();
    for i in 0..7 {
        let pal = member(&fx.store, &format!("pal_pages_{i}"), 30).await;
        friends.act(pal, hub, Action::Request).await.unwrap();
        friends.act(hub, pal, Action::Accept).await.unwrap();
        expected.push(pal);
    }
    let mut seen = Vec::new();
    let mut page = first_page(3);
    loop {
        let got = friends.list(Some(hub), hub, &page).await.unwrap();
        assert!(got.items.len() <= 3);
        seen.extend(got.items.iter().map(|item| item.user));
        match got.next {
            Some(next) => {
                page = PageRequest {
                    limit: 3,
                    after: Some(next),
                }
            }
            None => break,
        }
    }
    seen.sort_by_key(|user| user.0);
    expected.sort_by_key(|user| user.0);
    assert_eq!(seen, expected);
    let mut bad = first_page(3);
    bad.after = Some(crate::types::Keyset {
        at: time::OffsetDateTime::now_utc(),
        id: "zz".to_owned(),
    });
    assert!(friends.list(Some(hub), hub, &bad).await.is_err());
}

#[sqlx::test(migrations = false)]
async fn friend_prune_drops_lapsed_requests_and_holds(pool: PgPool) {
    let fx = fixture(pool).await;
    let friends = fx.store.friends();
    let ana = member(&fx.store, "ana_prune", 30).await;
    let bo = member(&fx.store, "bo_prune", 30).await;
    friends.act(ana, bo, Action::Request).await.unwrap();
    friends.act(bo, ana, Action::Decline).await.unwrap();
    sqlx::query("UPDATE core.friend_requests SET created_day = created_day - 40, expires_day = expires_day - 40")
        .execute(&fx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core.friend_holds SET until_day = CURRENT_DATE - 1")
        .execute(&fx.pool)
        .await
        .unwrap();
    assert_eq!(
        friends.relation(Some(ana), bo).await.unwrap().state,
        State::None
    );
    let report = friends.prune().await.unwrap();
    assert_eq!(report.requests, 1);
    assert_eq!(report.holds, 1);
    assert!(!report.more);
    assert_eq!(
        friends.act(ana, bo, Action::Request).await.unwrap(),
        State::Sent
    );
}
