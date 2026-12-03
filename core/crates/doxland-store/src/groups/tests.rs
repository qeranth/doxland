use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    Applied, AvatarChange, Change, Error, GroupDelivery, GroupSend, KeyCopy, LogAppend,
    MemberState, NewGroup, NewRotation, NewState, Refusal, Role,
};
use crate::Store;
use crate::dm::{NewDevice, NewIdentity, Position};
use crate::error::StoreError;
use crate::friends::testing::{ban, fixture, member, mentions, mentions_beyond_own, staff};
use crate::friends::{Action, Settings};
use crate::social::NotificationType;
use crate::types::{PageRequest, UserId};

pub(super) struct Person {
    pub(super) user: UserId,
    pub(super) device: Uuid,
}

pub(super) fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> Refusal {
    match result {
        Err(StoreError::Group(Error::Refused(refusal))) => refusal,
        other => panic!("expected a group refusal, got {other:?}"),
    }
}

fn fallback() -> Vec<u8> {
    let mut key = vec![0u8; 102];
    key[..4].copy_from_slice(b"DXOK");
    key[4] = 1;
    key[5] = 2;
    key[6..38].copy_from_slice(&rand::random::<[u8; 32]>());
    key
}

pub(super) async fn person(store: &Store, name: &str, days: i64) -> Person {
    let user = member(store, name, days).await;
    store
        .dm()
        .create_identity(
            &NewIdentity {
                user,
                aik_version: 1,
                identity: vec![7u8; 254],
            },
            false,
        )
        .await
        .unwrap();
    let device = Uuid::now_v7();
    store
        .dm()
        .add_device(
            user,
            0,
            1,
            &[9u8; 200],
            &NewDevice {
                device_id: device,
                ik: rand::random(),
                sk: rand::random(),
                added_day: OffsetDateTime::now_utc().date(),
                one_time: Vec::new(),
                fallback: fallback(),
            },
        )
        .await
        .unwrap();
    Person { user, device }
}

async fn befriend(store: &Store, a: &Person, b: &Person) {
    store
        .friends()
        .act(a.user, b.user, Action::Request)
        .await
        .unwrap();
    store
        .friends()
        .act(b.user, a.user, Action::Accept)
        .await
        .unwrap();
}

fn copy(device: Uuid, carries_state: bool) -> KeyCopy {
    KeyCopy {
        device,
        envelope: vec![0x42; 120],
        carries_state,
        position: Position {
            ratchet_key: rand::random(),
            chain_index: 0,
        },
    }
}

pub(super) fn epoch_bytes(members: usize) -> Vec<u8> {
    let mut out = vec![0x11; super::EPOCH_LEN];
    out.extend_from_slice(&u16::try_from(members).unwrap().to_be_bytes());
    out.extend(std::iter::repeat_n(0x22, members * 16));
    out
}

fn new_group(creator: &Person, adds: &[&Person], direct: &[&Person]) -> NewGroup {
    let mut epoch_members = vec![creator.user];
    epoch_members.extend(direct.iter().map(|p| p.user));
    let devices: Vec<Uuid> = direct.iter().map(|p| p.device).collect();
    NewGroup {
        group_id: Uuid::new_v4(),
        creator: creator.user,
        creator_device: creator.device,
        log: vec![vec![0x33; super::LOG_ENTRY_LEN]; adds.len() + 1],
        adds: adds.iter().map(|p| p.user).collect(),
        state: vec![0x44; super::STATE_LEN],
        epoch: epoch_bytes(epoch_members.len()),
        epoch_members,
        copies: devices.iter().map(|device| copy(*device, true)).collect(),
        devices,
        avatar: None,
    }
}

async fn counts_match(pool: &PgPool, group: Uuid) {
    let (members, admins): (i16, i16) =
        sqlx::query_as("SELECT members, admins FROM core.groups WHERE group_id = $1")
            .bind(group)
            .fetch_one(pool)
            .await
            .unwrap();
    let (rows, admin_rows): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE state = 'member'), count(*) FILTER (WHERE role = 'admin') \
         FROM core.group_members WHERE group_id = $1",
    )
    .bind(group)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(i64::from(members), rows, "member count equals member rows");
    assert_eq!(
        i64::from(admins),
        admin_rows,
        "admin count equals admin rows"
    );
}

fn append(group: Uuid, actor: &Person, head: i64, change: Change) -> LogAppend {
    LogAppend {
        group_id: group,
        actor: actor.user,
        expected_head: head,
        entry: vec![0x55; super::LOG_ENTRY_LEN],
        change,
    }
}

fn rotation(group: Uuid, rotator: &Person, e: i32, head: i64, members: &[&Person]) -> NewRotation {
    let devices: Vec<Uuid> = members
        .iter()
        .filter(|p| p.user != rotator.user)
        .map(|p| p.device)
        .collect();
    NewRotation {
        group_id: group,
        rotator: rotator.user,
        rotator_device: rotator.device,
        e,
        log_head: head,
        record: epoch_bytes(members.len()),
        members: members.iter().map(|p| p.user).collect(),
        excluded: Vec::new(),
        state: Some(vec![0x66; super::STATE_LEN]),
        copies: devices.iter().map(|device| copy(*device, true)).collect(),
        devices,
    }
}

pub(super) fn send(
    group: Uuid,
    sender: &Person,
    e: i32,
    others: &[&Person],
    index: u32,
    session: [u8; 32],
) -> GroupSend {
    GroupSend {
        group_id: group,
        sender: sender.user,
        sender_device: sender.device,
        client_id: Uuid::now_v7(),
        e,
        devices: others.iter().map(|p| p.device).collect(),
        excluded: Vec::new(),
        copies: Vec::new(),
        dxgm: vec![0x77; 200],
        c_f: [5; 32],
        session_id: session,
        index,
        photos: Vec::new(),
    }
}

pub(super) fn tag(_: &GroupDelivery) -> [u8; 32] {
    [8; 32]
}

#[sqlx::test(migrations = false)]
async fn group_creation_adds_willing_friends_invites_everyone_else_and_seals_members(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_group", 30).await;
    let bo = person(store, "bo_group", 30).await;
    let cy = person(store, "cy_group", 30).await;
    let dee = person(store, "dee_group", 30).await;
    befriend(store, &ana, &bo).await;
    befriend(store, &ana, &cy).await;
    store
        .friends()
        .put_settings(
            cy.user,
            Settings {
                group_adds: false,
                ..Settings::DEFAULT
            },
        )
        .await
        .unwrap();
    let wrong = new_group(&ana, &[&bo, &cy, &dee], &[&bo, &cy]);
    assert_eq!(
        refusal(store.groups().create(&wrong).await),
        Refusal::CannotAdd
    );
    let new = new_group(&ana, &[&bo, &cy, &dee], &[&bo]);
    let row = store.groups().create(&new).await.unwrap();
    assert_eq!(
        (row.members, row.admins, row.epoch, row.log_head),
        (2, 0, 1, 3)
    );
    counts_match(&fx.pool, new.group_id).await;
    let (_, people) = store.groups().facts(new.group_id).await.unwrap();
    let state_of = |user: UserId| {
        people
            .iter()
            .find(|m| m.user == user)
            .map(|m| (m.role, m.state))
    };
    assert_eq!(state_of(ana.user), Some((Role::Owner, MemberState::Member)));
    assert_eq!(state_of(bo.user), Some((Role::Member, MemberState::Member)));
    assert_eq!(
        state_of(cy.user),
        Some((Role::Member, MemberState::Invited))
    );
    assert_eq!(
        state_of(dee.user),
        Some((Role::Member, MemberState::Invited))
    );
    for who in [&ana, &bo, &cy, &dee] {
        assert_eq!(mentions(&fx.pool, "group_members", who.user).await, 0);
        assert_eq!(mentions(&fx.pool, "group_key_copies", who.user).await, 0);
        assert_eq!(mentions(&fx.pool, "group_cursors", who.user).await, 0);
    }
    assert_eq!(
        mentions_beyond_own(&fx.pool, "notifications", "user_id", ana.user).await,
        0,
        "the actor of a group notice is sealed"
    );
    for who in [&bo, &cy, &dee] {
        assert_eq!(
            mentions_beyond_own(&fx.pool, "user_groups", "user_id", who.user).await,
            0
        );
    }
    let inbox = |user| async move {
        store
            .notifications(
                user,
                &PageRequest {
                    limit: 20,
                    after: None,
                },
            )
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|n| (n.kind, n.actor.map(|a| a.user_id)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        inbox(bo.user).await,
        vec![(NotificationType::GroupAdded, Some(ana.user))]
    );
    assert_eq!(
        inbox(dee.user).await,
        vec![(NotificationType::GroupInvite, Some(ana.user))]
    );
    let page = PageRequest {
        limit: 30,
        after: None,
    };
    let none = std::collections::HashMap::new();
    let mine = store
        .groups()
        .summaries(bo.user, MemberState::Member, &page, &none)
        .await
        .unwrap();
    assert_eq!(mine.items.len(), 1);
    let invites = store
        .groups()
        .summaries(dee.user, MemberState::Invited, &page, &none)
        .await
        .unwrap();
    assert_eq!(invites.items.len(), 1);
    assert_eq!(
        refusal(store.groups().create(&new).await),
        Refusal::LogConflict
    );
}

#[sqlx::test(migrations = false)]
async fn group_invitations_join_decline_and_refusals_follow_the_rules(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_invite", 30).await;
    let cy = person(store, "cy_invite", 30).await;
    let dee = person(store, "dee_invite", 30).await;
    let new = new_group(&ana, &[&cy, &dee], &[]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let row = store.groups().join(cy.user, group).await.unwrap();
    assert!(row.rotation_due);
    assert_eq!(row.members, 2);
    counts_match(&fx.pool, group).await;
    assert_eq!(
        refusal(store.groups().join(cy.user, group).await),
        Refusal::NotFound
    );
    store
        .groups()
        .decline(dee.user, group, false)
        .await
        .unwrap();
    assert_eq!(
        refusal(store.groups().decline(dee.user, group, false).await),
        Refusal::NotFound
    );
    let head = store.groups().facts(group).await.unwrap().0.log_head;
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(
                    group,
                    &ana,
                    head,
                    Change::Add { subject: dee.user }
                ))
                .await
        ),
        Refusal::CannotAdd
    );
    let (seq, applied) = store
        .groups()
        .append(&append(
            group,
            &ana,
            head,
            Change::Remove { subject: dee.user },
        ))
        .await
        .unwrap();
    assert_eq!((seq, applied), (head + 1, Applied::Removed));
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(group, &ana, head, Change::Delete))
                .await
        ),
        Refusal::LogConflict
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(
                    group,
                    &cy,
                    seq,
                    Change::Remove { subject: ana.user }
                ))
                .await
        ),
        Refusal::Forbidden
    );
    let (seq, applied) = store
        .groups()
        .append(&append(
            group,
            &cy,
            seq,
            Change::Leave { never_again: true },
        ))
        .await
        .unwrap();
    assert_eq!(applied, Applied::Left);
    counts_match(&fx.pool, group).await;
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(group, &ana, seq, Change::Add { subject: cy.user }))
                .await
        ),
        Refusal::CannotAdd
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(
                    group,
                    &ana,
                    seq,
                    Change::Leave { never_again: false }
                ))
                .await
        ),
        Refusal::Forbidden
    );
}

#[sqlx::test(migrations = false)]
async fn group_roles_transfer_and_counts_stay_equal_to_rows(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_roles", 30).await;
    let bo = person(store, "bo_roles", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let (seq, _) = store
        .groups()
        .append(&append(
            group,
            &ana,
            1,
            Change::Role {
                subject: bo.user,
                role: Role::Admin,
            },
        ))
        .await
        .unwrap();
    counts_match(&fx.pool, group).await;
    assert_eq!(store.groups().facts(group).await.unwrap().0.admins, 1);
    let (seq, applied) = store
        .groups()
        .append(&append(
            group,
            &ana,
            seq,
            Change::Transfer { subject: bo.user },
        ))
        .await
        .unwrap();
    assert_eq!(applied, Applied::Transferred);
    counts_match(&fx.pool, group).await;
    let (_, people) = store.groups().facts(group).await.unwrap();
    let role = |user| people.iter().find(|m| m.user == user).map(|m| m.role);
    assert_eq!(role(bo.user), Some(Role::Owner));
    assert_eq!(role(ana.user), Some(Role::Admin));
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(group, &ana, seq, Change::Delete))
                .await
        ),
        Refusal::Forbidden
    );
}

#[sqlx::test(migrations = false)]
async fn group_rotation_and_messages_respect_epochs_devices_and_the_reuse_guard(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_chat", 30).await;
    let bo = person(store, "bo_chat", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let session = [3u8; 32];
    let sent = store
        .groups()
        .send(&send(group, &ana, 1, &[&bo], 0, session), &tag)
        .await
        .unwrap();
    assert_eq!(sent.seq, 1);
    assert!(!sent.replayed);
    let again = send(group, &ana, 1, &[&bo], 1, session);
    let first = store.groups().send(&again, &tag).await.unwrap();
    let replay = store.groups().send(&again, &tag).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.seq, first.seq);
    assert_eq!(
        refusal(
            store
                .groups()
                .send(&send(group, &ana, 1, &[&bo], 1, session), &tag)
                .await
        ),
        Refusal::StateReused
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .send(&send(group, &bo, 1, &[&ana], 9, session), &tag)
                .await
        ),
        Refusal::StateReused
    );
    assert!(matches!(
        store
            .groups()
            .send(&send(group, &ana, 1, &[], 5, [4u8; 32]), &tag)
            .await,
        Err(StoreError::Group(Error::DevicesChanged { .. }))
    ));
    let page = store
        .groups()
        .messages(bo.user, bo.device, group, None, 50)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    let meta: serde_json::Value = serde_json::from_slice(&page.items[0].meta).unwrap();
    assert_eq!(meta["from_user"], serde_json::json!(ana.user.0));
    assert_eq!(meta["index"], 0);
    assert_eq!(store.groups().unread(bo.user).await.unwrap().groups, 1);
    assert_eq!(store.groups().unread(ana.user).await.unwrap().groups, 0);
    store
        .groups()
        .move_cursor(bo.user, bo.device, group, 99)
        .await
        .unwrap();
    assert_eq!(store.groups().unread(bo.user).await.unwrap().groups, 0);
    assert_eq!(
        store
            .groups()
            .messages(bo.user, bo.device, group, None, 50)
            .await
            .unwrap()
            .items
            .len(),
        0
    );
    let cy = person(store, "cy_chat", 30).await;
    befriend(store, &ana, &cy).await;
    store
        .groups()
        .append(&append(group, &ana, 1, Change::Add { subject: cy.user }))
        .await
        .unwrap();
    assert_eq!(
        refusal(
            store
                .groups()
                .send(&send(group, &ana, 1, &[&bo, &cy], 7, [6u8; 32]), &tag)
                .await
        ),
        Refusal::RotationDue
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .rotate(&rotation(group, &ana, 3, 2, &[&ana, &bo, &cy]))
                .await
        ),
        Refusal::EpochConflict
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .rotate(&rotation(group, &ana, 2, 2, &[&ana, &bo]))
                .await
        ),
        Refusal::EpochConflict
    );
    let row = store
        .groups()
        .rotate(&rotation(group, &ana, 2, 2, &[&ana, &bo, &cy]))
        .await
        .unwrap();
    assert_eq!((row.epoch, row.rotation_due), (2, false));
    let fresh = store
        .groups()
        .messages(cy.user, cy.device, group, None, 50)
        .await
        .unwrap();
    assert!(
        fresh.items.is_empty(),
        "a new member reads nothing sent before joining"
    );
    let copies = store.groups().copies(cy.user, cy.device, 50).await.unwrap();
    assert_eq!(copies.items.len(), 1);
    assert!(copies.items[0].carries_state);
    let acked = store
        .groups()
        .ack_copies(cy.user, cy.device, &[copies.items[0].id])
        .await
        .unwrap();
    assert_eq!(acked, 1);
    assert!(
        store
            .groups()
            .copies(cy.user, cy.device, 50)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        store
            .groups()
            .lacking(ana.user, group, &[])
            .await
            .unwrap()
            .is_empty()
    );
    let state = store
        .groups()
        .put_state(&NewState {
            group_id: group,
            editor: bo.user,
            e: 2,
            state_version: 2,
            record: vec![0x66; super::STATE_LEN],
            avatar: AvatarChange::Keep,
        })
        .await;
    assert_eq!(refusal(state), Refusal::Forbidden);
    let saved = store
        .groups()
        .put_state(&NewState {
            group_id: group,
            editor: ana.user,
            e: 2,
            state_version: 2,
            record: vec![0x67; super::STATE_LEN],
            avatar: AvatarChange::Keep,
        })
        .await
        .unwrap();
    assert_eq!(saved.state_version, 2);
    let latest = store.groups().state(group, None).await.unwrap().unwrap();
    assert_eq!((latest.e, latest.state_version), (2, 2));
}

#[sqlx::test(migrations = false)]
async fn group_removals_stop_delivery_and_endings_shred_everything(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_end", 30).await;
    let bo = person(store, "bo_end", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    store
        .groups()
        .send(&send(group, &ana, 1, &[&bo], 0, [1u8; 32]), &tag)
        .await
        .unwrap();
    let (seq, _) = store
        .groups()
        .append(&append(group, &ana, 1, Change::Remove { subject: bo.user }))
        .await
        .unwrap();
    assert_eq!(
        refusal(
            store
                .groups()
                .messages(bo.user, bo.device, group, None, 10)
                .await
        ),
        Refusal::NotFound
    );
    assert!(
        store
            .groups()
            .copies(bo.user, bo.device, 10)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    counts_match(&fx.pool, group).await;
    let keys_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.object_keys WHERE domain = 17 AND ref = $1")
            .bind(group.hyphenated().to_string())
            .fetch_one(&fx.pool)
            .await
            .unwrap();
    assert_eq!(keys_before, 1);
    let (_, applied) = store
        .groups()
        .append(&append(group, &ana, seq, Change::Delete))
        .await
        .unwrap();
    assert_eq!(applied, Applied::Deleted);
    for table in [
        "group_members",
        "group_log",
        "group_epochs",
        "group_states",
        "group_messages",
    ] {
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM core.{table} WHERE group_id = $1"
        )))
        .bind(group)
        .fetch_one(&fx.pool)
        .await
        .unwrap();
        assert_eq!(left, 0, "{table}");
    }
    let keys_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.object_keys WHERE domain = 17 AND ref = $1")
            .bind(group.hyphenated().to_string())
            .fetch_one(&fx.pool)
            .await
            .unwrap();
    assert_eq!(keys_after, 0, "the group key is shredded");
    assert_eq!(
        refusal(
            store
                .groups()
                .messages(ana.user, ana.device, group, None, 10)
                .await
        ),
        Refusal::NotFound
    );
    let page = PageRequest {
        limit: 30,
        after: None,
    };
    let none = std::collections::HashMap::new();
    assert!(
        store
            .groups()
            .summaries(ana.user, MemberState::Member, &page, &none)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[sqlx::test(migrations = false)]
async fn group_owner_bans_hand_the_group_to_the_successor(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_ban", 30).await;
    let bo = person(store, "bo_ban", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let admin = staff(store, "staff_ban").await;
    let mut tx = fx.pool.begin().await.unwrap();
    super::on_ban(store, &mut tx, ana.user).await.unwrap();
    tx.commit().await.unwrap();
    let row = store.groups().facts(group).await.unwrap().0;
    assert!(row.succession_due && row.rotation_due);
    assert_eq!(row.members, 1);
    assert_eq!(
        store.groups().succession_due(10).await.unwrap(),
        vec![group]
    );
    assert!(!store.groups().succeed(group, None, ana.user).await.unwrap());
    assert!(store.groups().succeed(group, None, bo.user).await.unwrap());
    let (_, people) = store.groups().facts(group).await.unwrap();
    assert_eq!(
        people.iter().find(|m| m.user == bo.user).map(|m| m.role),
        Some(Role::Owner)
    );
    let (_, applied) = store
        .groups()
        .append(&append(group, &bo, 1, Change::Succeed))
        .await
        .unwrap();
    assert_eq!(applied, Applied::Succeeded);
    assert!(!store.groups().facts(group).await.unwrap().0.succession_due);
    ban(store, &admin, bo.user).await;
}

#[sqlx::test(migrations = false)]
async fn group_creation_limits_young_accounts_and_suspensions(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let young = person(store, "young_grp", 2).await;
    let stranger = person(store, "stranger_grp", 30).await;
    let pal = person(store, "pal_grp", 30).await;
    befriend(store, &young, &pal).await;
    assert_eq!(
        refusal(
            store
                .groups()
                .create(&new_group(&young, &[&stranger], &[]))
                .await
        ),
        Refusal::CannotAdd
    );
    let first = store
        .groups()
        .create(&new_group(&young, &[&pal], &[&pal]))
        .await
        .unwrap();
    assert_eq!(
        refusal(
            store
                .groups()
                .append(&append(
                    first.group_id,
                    &young,
                    1,
                    Change::Add {
                        subject: stranger.user
                    }
                ))
                .await
        ),
        Refusal::CannotAdd
    );
    assert_eq!(
        refusal(
            store
                .groups()
                .create(&new_group(&young, &[&pal], &[&pal]))
                .await
        ),
        Refusal::Limit
    );
    let admin = staff(store, "staff_grp").await;
    assert!(
        store
            .groups()
            .suspend(
                pal.user,
                super::SuspensionAction::Suspend,
                &admin,
                "abuse controls test"
            )
            .await
            .unwrap()
    );
    assert!(store.groups().suspended(pal.user).await.unwrap());
    assert_eq!(
        refusal(store.groups().create(&new_group(&pal, &[], &[])).await),
        Refusal::Suspended
    );
    assert!(
        store
            .groups()
            .suspend(pal.user, super::SuspensionAction::Lift, &admin, "lifted")
            .await
            .unwrap()
    );
    store
        .groups()
        .create(&new_group(&pal, &[], &[]))
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn group_prune_expires_messages_invites_and_copies(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_prune", 30).await;
    let bo = person(store, "bo_prune", 30).await;
    let cy = person(store, "cy_prune", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo, &cy], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    store
        .groups()
        .send(&send(group, &ana, 1, &[&bo], 0, [2u8; 32]), &tag)
        .await
        .unwrap();
    store
        .groups()
        .move_cursor(bo.user, bo.device, group, 1)
        .await
        .unwrap();
    sqlx::query("UPDATE core.group_members SET invite_expires = now() - interval '1 minute' WHERE state = 'invited'")
        .execute(&fx.pool)
        .await
        .unwrap();
    let report = store.groups().prune().await.unwrap();
    assert_eq!(report.invites, 1);
    assert_eq!(
        report.passed, 1,
        "every recipient device passed the message"
    );
    let (_, people) = store.groups().facts(group).await.unwrap();
    assert!(people.iter().all(|m| m.user != cy.user));
    counts_match(&fx.pool, group).await;
}

#[sqlx::test(migrations = false)]
async fn group_avatars_are_listed_kept_and_removed_with_the_state(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_avatar", 30).await;
    let new = new_group(&ana, &[], &[]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    assert!(store.groups().avatar(group).await.unwrap().is_empty());
    for (variant, tag) in [(1i16, 7u8), (3, 8)] {
        sqlx::query(
            "INSERT INTO core.group_photos (group_id, seq, att_id, variant, stored_bytes, body_len, file_tag) \
             VALUES ($1, 0, $2, $3, 10, 10, $4)",
        )
        .bind(group)
        .bind(vec![5u8; 16])
        .bind(variant)
        .bind(vec![tag; 32])
        .execute(&fx.pool)
        .await
        .unwrap();
    }
    let state = |version: i32, avatar: AvatarChange| NewState {
        group_id: group,
        editor: ana.user,
        e: 1,
        state_version: version,
        record: vec![0x66; super::STATE_LEN],
        avatar,
    };
    store
        .groups()
        .put_state(&state(2, AvatarChange::Keep))
        .await
        .unwrap();
    assert_eq!(
        store.groups().avatar(group).await.unwrap(),
        vec![([5u8; 16], 1), ([5u8; 16], 3)]
    );
    store
        .groups()
        .put_state(&state(3, AvatarChange::Remove))
        .await
        .unwrap();
    assert!(store.groups().avatar(group).await.unwrap().is_empty());
    let keys: i64 = sqlx::query_scalar("SELECT count(*) FROM core.object_keys WHERE domain = $1")
        .bind(i16::from(doxland_seal::Domain::PHOTO.id()))
        .fetch_one(&fx.pool)
        .await
        .unwrap();
    assert_eq!(keys, 0);
}

#[sqlx::test(migrations = false)]
async fn group_device_routes_refuse_a_device_of_another_account(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_devgrp", 30).await;
    let bo = person(store, "bo_devgrp", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let borrowed = Person {
        user: ana.user,
        device: bo.device,
    };
    let groups = store.groups();
    assert_eq!(
        refusal(groups.messages(ana.user, bo.device, group, None, 10).await),
        Refusal::DeviceRemoved
    );
    assert_eq!(
        refusal(groups.move_cursor(ana.user, bo.device, group, 0).await),
        Refusal::DeviceRemoved
    );
    assert_eq!(
        refusal(groups.copies(ana.user, bo.device, 10).await),
        Refusal::DeviceRemoved
    );
    assert_eq!(
        refusal(
            groups
                .ack_copies(ana.user, bo.device, &[Uuid::now_v7()])
                .await
        ),
        Refusal::DeviceRemoved
    );
    assert_eq!(
        refusal(
            groups
                .send(&send(group, &borrowed, 1, &[&bo], 0, [1; 32]), &tag)
                .await
        ),
        Refusal::DeviceRemoved
    );
    assert_eq!(
        refusal(
            groups
                .rotate(&rotation(group, &borrowed, 2, 1, &[&ana, &bo]))
                .await
        ),
        Refusal::DeviceRemoved
    );
    assert!(
        groups
            .messages(bo.user, bo.device, group, None, 10)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[sqlx::test(migrations = false)]
async fn admins_can_deliver_invitation_records_to_open_invitees(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_preview", 30).await;
    let bo = person(store, "bo_preview", 30).await;
    let cy = person(store, "cy_preview", 30).await;
    befriend(store, &ana, &bo).await;
    let new = new_group(&ana, &[&bo, &cy], &[&bo]);
    let group = new.group_id;
    store.groups().create(&new).await.unwrap();
    let pending_for = |device: Uuid| {
        let store = store.clone();
        async move {
            store
                .groups()
                .copies(cy.user, device, 50)
                .await
                .map(|page| page.items.len())
        }
    };
    let before = pending_for(cy.device).await.unwrap();
    let head = store.groups().facts(group).await.unwrap().0.log_head;
    let mut by_member = rotation(group, &bo, 2, head, &[&ana, &bo]);
    by_member.copies.push(copy(cy.device, false));
    assert!(matches!(
        store.groups().rotate(&by_member).await,
        Err(StoreError::Invalid(_))
    ));
    let mut state_to_invitee = rotation(group, &ana, 2, head, &[&ana, &bo]);
    state_to_invitee.copies.push(copy(cy.device, true));
    assert!(matches!(
        store.groups().rotate(&state_to_invitee).await,
        Err(StoreError::Invalid(_))
    ));
    let mut by_owner = rotation(group, &ana, 2, head, &[&ana, &bo]);
    by_owner.copies.push(copy(cy.device, false));
    store.groups().rotate(&by_owner).await.unwrap();
    assert_eq!(pending_for(cy.device).await.unwrap(), before + 1);
    let mut message = send(group, &ana, 2, &[&bo], 0, [6u8; 32]);
    message.copies.push(copy(cy.device, false));
    store.groups().send(&message, &tag).await.unwrap();
    assert_eq!(pending_for(cy.device).await.unwrap(), before + 2);
    let mut from_member = send(group, &bo, 2, &[&ana], 0, [7u8; 32]);
    from_member.copies.push(copy(cy.device, false));
    assert!(matches!(
        store.groups().send(&from_member, &tag).await,
        Err(StoreError::Invalid(_))
    ));
    store.groups().decline(cy.user, group, false).await.unwrap();
    let head = store.groups().facts(group).await.unwrap().0.log_head;
    let mut after_decline = rotation(group, &ana, 3, head, &[&ana, &bo]);
    after_decline.copies.push(copy(cy.device, false));
    assert!(matches!(
        store.groups().rotate(&after_decline).await,
        Err(StoreError::Invalid(_))
    ));
}
