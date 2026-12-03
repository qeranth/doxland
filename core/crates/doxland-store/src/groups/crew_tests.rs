use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::tests::{Person, epoch_bytes, person, refusal, send, tag};
use super::{Family, KeyCopy, MemberState, NewRotation, Refusal, Role};
use crate::crews::{JoinPolicy, KeyMaterial, NewCrew};
use crate::dm::Position;
use crate::friends::testing::{ban, fixture, staff};
use crate::types::PageRequest;

fn crew(owner: &Person, tag: &str) -> NewCrew {
    NewCrew {
        crew_id: Uuid::now_v7(),
        owner: owner.user,
        tag: tag.to_owned(),
        name: "Needle Circle".to_owned(),
        description: String::new(),
        join_policy: JoinPolicy::Anyone,
        keys: None,
    }
}

fn chat_rotation(group: Uuid, rotator: &Person, e: i32, members: &[&Person]) -> NewRotation {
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
        log_head: 0,
        record: epoch_bytes(members.len()),
        members: members.iter().map(|p| p.user).collect(),
        excluded: Vec::new(),
        state: None,
        copies: devices
            .iter()
            .map(|device| KeyCopy {
                device: *device,
                envelope: vec![0x42; 120],
                carries_state: false,
                position: Position {
                    ratchet_key: rand::random(),
                    chain_index: 0,
                },
            })
            .collect(),
        devices,
    }
}

async fn signed_create(pool: &PgPool, crew: Uuid) {
    sqlx::query("UPDATE core.crews SET log_head = 1 WHERE crew_id = $1")
        .bind(crew)
        .execute(pool)
        .await
        .unwrap();
}

async fn chat_row(pool: &PgPool, crew: Uuid) -> (Uuid, i16, i16, bool, String) {
    sqlx::query_as(
        "SELECT group_id, members, admins, rotation_due, state FROM core.groups WHERE crew_id = $1",
    )
    .bind(crew)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn pending_copies(pool: &PgPool, device: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM core.group_key_copies WHERE recipient_device = $1")
        .bind(device)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn crew_chat_follows_the_crew_in_every_membership_transaction(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_crewchat", 30).await;
    let bo = person(store, "bo_crewchat", 30).await;
    let cy = person(store, "cy_crewchat", 30).await;
    let social = store.social_keys().await.unwrap();
    let new = crew(&ana, "ndl");
    let crew_id = new.crew_id;
    store
        .crews()
        .create(&new, OffsetDateTime::now_utc())
        .await
        .unwrap();
    signed_create(&fx.pool, crew_id).await;
    let (chat, members, admins, due, state) = chat_row(&fx.pool, crew_id).await;
    assert_eq!(
        (members, admins, due, state.as_str()),
        (1, 0, true, "active")
    );
    assert_eq!(store.groups().crew_chat(crew_id).await.unwrap(), chat);
    store
        .crews()
        .invite(crew_id, ana.user, bo.user, &KeyMaterial::NONE, &social)
        .await
        .unwrap();
    store
        .crews()
        .answer_invite(crew_id, bo.user, true)
        .await
        .unwrap();
    let (_, members, _, due, _) = chat_row(&fx.pool, crew_id).await;
    assert_eq!((members, due), (2, true));
    let (row, people) = store.groups().facts(chat).await.unwrap();
    assert_eq!(row.family, Family::Crew);
    assert_eq!(people.len(), 2);
    assert!(people.iter().all(|m| m.state == MemberState::Member));
    assert_eq!(
        refusal(
            store
                .groups()
                .send(&send(chat, &ana, 1, &[&bo], 0, [1; 32]), &tag)
                .await
        ),
        Refusal::RotationDue
    );
    let rotated = store
        .groups()
        .rotate(&chat_rotation(chat, &ana, 1, &[&ana, &bo]))
        .await
        .unwrap();
    assert_eq!((rotated.epoch, rotated.rotation_due), (1, false));
    store.set_telegram_link(bo.user, true).await.unwrap();
    store
        .set_notification_prefs(bo.user, &[], &[crate::social::NotificationType::Group])
        .await
        .unwrap();
    assert!(store.groups().mute(bo.user, chat, true).await.unwrap());
    let quiet = store
        .groups()
        .send(&send(chat, &ana, 1, &[&bo], 0, [1; 32]), &tag)
        .await
        .unwrap();
    assert_eq!(quiet.notices, 0, "a muted crew chat sends no notice");
    assert!(!store.groups().mute(bo.user, chat, false).await.unwrap());
    let sent = store
        .groups()
        .send(&send(chat, &ana, 1, &[&bo], 1, [1; 32]), &tag)
        .await
        .unwrap();
    assert_eq!(sent.notices, 1);
    let page = store
        .groups()
        .messages(bo.user, bo.device, chat, None, 10)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(store.groups().mute(bo.user, chat, true).await.unwrap());
    let (summary, _) = store
        .groups()
        .summary(bo.user, chat, false)
        .await
        .unwrap()
        .unwrap();
    assert!(summary.muted);
    assert_eq!(summary.crew_tag.as_deref(), Some("ndl"));
    assert_eq!(summary.role, Role::Member);
    let listed = store
        .groups()
        .summaries(
            bo.user,
            MemberState::Member,
            &PageRequest {
                limit: 30,
                after: None,
            },
            &std::collections::HashMap::new(),
        )
        .await
        .unwrap();
    assert!(
        listed.items.is_empty(),
        "crew chats stay off the group list"
    );
    assert_eq!(pending_copies(&fx.pool, bo.device).await, 1);
    store.crews().leave(crew_id, bo.user, None).await.unwrap();
    assert_eq!(
        pending_copies(&fx.pool, bo.device).await,
        0,
        "leaving stops delivery to every device at once"
    );
    let (_, members, _, due, _) = chat_row(&fx.pool, crew_id).await;
    assert_eq!((members, due), (1, true));
    assert_eq!(
        refusal(
            store
                .groups()
                .messages(bo.user, bo.device, chat, None, 10)
                .await
        ),
        Refusal::NotFound
    );
    assert!(
        store
            .groups()
            .summary(bo.user, chat, false)
            .await
            .unwrap()
            .is_none()
    );
    store.crews().ask(crew_id, cy.user, &social).await.unwrap();
    store
        .crews()
        .answer_request(crew_id, ana.user, cy.user, true, &KeyMaterial::NONE)
        .await
        .unwrap();
    store
        .groups()
        .rotate(&chat_rotation(chat, &ana, 2, &[&ana, &cy]))
        .await
        .unwrap();
    let joined = store
        .groups()
        .messages(cy.user, cy.device, chat, None, 10)
        .await
        .unwrap();
    assert!(joined.items.is_empty(), "new members read no earlier chat");
    assert_eq!(pending_copies(&fx.pool, cy.device).await, 1);
    let moderator = staff(store, "staff_crewchat").await;
    ban(store, &moderator, cy.user).await;
    assert_eq!(pending_copies(&fx.pool, cy.device).await, 0);
    let (_, members, _, due, _) = chat_row(&fx.pool, crew_id).await;
    assert_eq!((members, due), (1, true));
    store
        .groups()
        .rotate(&chat_rotation(chat, &ana, 3, &[&ana]))
        .await
        .unwrap();
    store
        .groups()
        .send(&send(chat, &ana, 3, &[], 0, [2; 32]), &tag)
        .await
        .unwrap();
    store.crews().delete(crew_id, ana.user).await.unwrap();
    let (state, tags_left, crew_ref, messages): (String, bool, Option<Uuid>, i64) = sqlx::query_as(
        "SELECT state, tags_left, crew_id, \
             (SELECT count(*) FROM core.group_messages m WHERE m.group_id = g.group_id) \
             FROM core.groups g WHERE group_id = $1",
    )
    .bind(chat)
    .fetch_one(&fx.pool)
    .await
    .unwrap();
    assert_eq!(
        (state.as_str(), tags_left, crew_ref, messages),
        ("deleted", true, None, 0)
    );
    let keys: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.object_keys WHERE domain = $1 AND ref = $2")
            .bind(i16::from(doxland_seal::Domain::GROUP.id()))
            .bind(super::gid_ref(chat))
            .fetch_one(&fx.pool)
            .await
            .unwrap();
    assert_eq!(keys, 0, "the chat key is shredded with the crew");
    let positions: i64 = sqlx::query_scalar("SELECT count(*) FROM core.group_send_positions")
        .fetch_one(&fx.pool)
        .await
        .unwrap();
    assert!(positions > 0);
    let report = store.groups().prune().await.unwrap();
    assert!(report.tagged > 0);
    let (positions, holders, sends): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM core.group_send_positions), \
         (SELECT count(*) FROM core.group_holders), (SELECT count(*) FROM core.group_sends)",
    )
    .fetch_one(&fx.pool)
    .await
    .unwrap();
    assert_eq!((positions, holders, sends), (0, 0, 0));
    let left: bool = sqlx::query_scalar("SELECT tags_left FROM core.groups WHERE group_id = $1")
        .bind(chat)
        .fetch_one(&fx.pool)
        .await
        .unwrap();
    assert!(!left);
    assert_eq!(refusal(store.groups().facts(chat).await), Refusal::NotFound);
}

#[sqlx::test(migrations = false)]
async fn device_removals_make_every_group_and_crew_chat_due(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_devices", 30).await;
    let bo = person(store, "bo_devices", 30).await;
    let social = store.social_keys().await.unwrap();
    let new = crew(&ana, "dvc");
    let crew_id = new.crew_id;
    store
        .crews()
        .create(&new, OffsetDateTime::now_utc())
        .await
        .unwrap();
    signed_create(&fx.pool, crew_id).await;
    store
        .crews()
        .invite(crew_id, ana.user, bo.user, &KeyMaterial::NONE, &social)
        .await
        .unwrap();
    store
        .crews()
        .answer_invite(crew_id, bo.user, true)
        .await
        .unwrap();
    let chat = store.groups().crew_chat(crew_id).await.unwrap();
    store
        .groups()
        .rotate(&chat_rotation(chat, &ana, 1, &[&ana, &bo]))
        .await
        .unwrap();
    assert!(!store.groups().facts(chat).await.unwrap().0.rotation_due);
    assert!(store.dm().remove_device(bo.user, bo.device).await.unwrap());
    assert!(store.groups().facts(chat).await.unwrap().0.rotation_due);
    let cursors: i64 = sqlx::query_scalar("SELECT count(*) FROM core.group_cursors")
        .fetch_one(&fx.pool)
        .await
        .unwrap();
    let devices: Vec<Uuid> = store
        .dm()
        .devices_of_users(&[ana.user, bo.user])
        .await
        .unwrap();
    assert_eq!(devices, vec![ana.device]);
    assert!(cursors <= 1, "the removed device's cursors are gone");
    assert_eq!(
        refusal(store.groups().mute(bo.user, Uuid::now_v7(), true).await),
        Refusal::NotFound
    );
}

#[sqlx::test(migrations = false)]
async fn crew_owner_bans_hand_the_crew_to_the_earliest_added_admin_who_signs_succeed(pool: PgPool) {
    let fx = fixture(pool).await;
    let store = &fx.store;
    let ana = person(store, "ana_succeed", 30).await;
    let cy = person(store, "cy_succeed", 30).await;
    let bo = person(store, "bo_succeed", 30).await;
    assert!(cy.user.0 < bo.user.0);
    let social = store.social_keys().await.unwrap();
    let mut new = crew(&ana, "scd");
    new.keys = Some(crate::crews::Bootstrap {
        entry: vec![1; crate::crews::ENTRY_LEN],
        epoch: vec![2; crate::crews::EPOCH_LEN],
        key: vec![3; crate::crews::KEY_LEN],
    });
    let crew_id = new.crew_id;
    store
        .crews()
        .create(&new, OffsetDateTime::now_utc())
        .await
        .unwrap();
    signed_create(&fx.pool, crew_id).await;
    let entry = |seq: i64| {
        Some((
            seq,
            vec![u8::try_from(seq).unwrap(); crate::crews::ENTRY_LEN],
        ))
    };
    for (seq, who) in [(1, &bo), (2, &cy)] {
        store
            .crews()
            .invite(
                crew_id,
                ana.user,
                who.user,
                &KeyMaterial {
                    entry: entry(seq),
                    grant: None,
                },
                &social,
            )
            .await
            .unwrap();
        store
            .crews()
            .answer_invite(crew_id, who.user, true)
            .await
            .unwrap();
    }
    for (seq, who) in [(3, &cy), (4, &bo)] {
        store
            .crews()
            .set_role(
                crew_id,
                ana.user,
                who.user,
                crate::crews::CrewRole::Admin,
                entry(seq),
            )
            .await
            .unwrap();
    }
    let moderator = staff(store, "staff_succeed").await;
    ban(store, &moderator, ana.user).await;
    let found = store.crews().by_id(crew_id).await.unwrap().unwrap();
    assert_eq!(found.owner_id, bo.user, "the admin added first succeeds");
    assert!(found.succession_due && found.rotation_due);
    let (_, members, admins, due, _) = chat_row(&fx.pool, crew_id).await;
    assert_eq!((members, admins, due), (2, 1, true));
    assert!(matches!(
        store
            .crews()
            .append(crew_id, cy.user, 5, &[5; crate::crews::ENTRY_LEN], true)
            .await,
        Err(crate::error::StoreError::Crew(_))
    ));
    store
        .crews()
        .append(crew_id, bo.user, 5, &[5; crate::crews::ENTRY_LEN], true)
        .await
        .unwrap();
    let settled = store.crews().by_id(crew_id).await.unwrap().unwrap();
    assert!(!settled.succession_due);
    assert!(matches!(
        store
            .crews()
            .append(crew_id, bo.user, 6, &[6; crate::crews::ENTRY_LEN], true)
            .await,
        Err(crate::error::StoreError::Crew(_))
    ));
    let add_seqs: Vec<Option<i64>> = sqlx::query_scalar(
        "SELECT add_seq FROM core.crew_members WHERE crew_id = $1 ORDER BY add_seq",
    )
    .bind(crew_id)
    .fetch_all(&fx.pool)
    .await
    .unwrap();
    assert_eq!(add_seqs, vec![Some(1), Some(2)]);
}
