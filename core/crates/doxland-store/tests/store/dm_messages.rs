use doxland_seal::DataKey;
use doxland_store::dm::{
    BundleTarget, ConvState, Delivery, Envelope, Error as DmError, NewDevice, NewIdentity, NewSend,
    Peer, Position, Readiness, Refusal, SendOutcome, WaitNotice, Who,
};
use doxland_store::friends::{Action as FriendAction, State as FriendState};
use doxland_store::social::IdSealer;
use doxland_store::{Owner, Store, StoreError};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::env;
use crate::social_fixtures::member;

fn prekey(kind: u8, seed: u8) -> Vec<u8> {
    let mut key = b"DXOK".to_vec();
    key.extend_from_slice(&[1, kind]);
    key.resize(102, seed);
    key
}

fn device(seed: u8) -> NewDevice {
    NewDevice {
        device_id: Uuid::now_v7(),
        ik: [seed; 32],
        sk: [seed ^ 0xFF; 32],
        added_day: OffsetDateTime::now_utc().date(),
        one_time: (0..3).map(|n| prekey(1, seed.wrapping_add(n))).collect(),
        fallback: prekey(2, seed ^ 0x55),
    }
}

fn roster(seed: u8) -> Vec<u8> {
    vec![seed; 182]
}

fn refused(result: Result<impl std::fmt::Debug, StoreError>) -> Refusal {
    match result {
        Err(StoreError::Dm(DmError::Refused(refusal))) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn enrolled(store: &Store, owner: &Owner, seed: u8) -> NewDevice {
    let dm = store.dm();
    dm.create_identity(
        &NewIdentity {
            user: owner.id,
            aik_version: 1,
            identity: vec![seed; 254],
        },
        false,
    )
    .await
    .unwrap();
    let new = device(seed);
    assert_eq!(
        dm.add_device(owner.id, 0, 1, &roster(seed), &new)
            .await
            .unwrap(),
        1
    );
    new
}

fn tag(delivery: &Delivery) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..16].copy_from_slice(delivery.conversation.as_bytes());
    out[16..24].copy_from_slice(&delivery.seq.to_be_bytes());
    out[24] = 1;
    out
}

fn message(
    from: &Owner,
    from_device: Uuid,
    to: &Owner,
    devices: &[Uuid],
    ratchet: u8,
    index: u32,
) -> NewSend {
    NewSend {
        sender: from.id,
        sender_device: from_device,
        to: to.id,
        client_id: Uuid::now_v7(),
        c_f: [ratchet | 1; 32],
        envelopes: devices
            .iter()
            .map(|device| Envelope {
                device: *device,
                olm_type: 1,
                envelope: vec![ratchet; 120],
                position: Position {
                    ratchet_key: [ratchet; 32],
                    chain_index: index,
                },
            })
            .collect(),
        photos: Vec::new(),
    }
}

#[sqlx::test(migrations = false)]
async fn dm_identities_devices_and_bundles_follow_their_versions(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let ana = member(store, "ana_dm", 30).await;
    let bo = member(store, "bo_dm", 30).await;
    let dm = store.dm();
    let first = enrolled(store, &ana, 1).await;
    assert_eq!(
        refused(
            dm.create_identity(
                &NewIdentity {
                    user: ana.id,
                    aik_version: 1,
                    identity: vec![1; 254],
                },
                false
            )
            .await
        ),
        Refusal::IdentityExists
    );
    assert_eq!(
        refused(dm.add_device(ana.id, 0, 1, &roster(2), &device(2)).await),
        Refusal::VersionConflict
    );
    let identity = dm.identity(ana.id).await.unwrap().unwrap();
    assert_eq!((identity.aik_version, identity.roster_version), (1, 1));
    assert_eq!(identity.identity, vec![1; 254]);
    assert_eq!(identity.roster, Some(roster(1)));
    dm.put_settings(ana.id, Who::Following).await.unwrap();
    assert_eq!(
        refused(dm.bundle(bo.id, ana.id, first.device_id).await),
        Refusal::NotAllowed
    );
    store
        .follow(&store.social_keys().await.unwrap(), ana.id, bo.id, true)
        .await
        .unwrap();
    let mut kinds = Vec::new();
    for _ in 0..5 {
        let bundle = dm.bundle(bo.id, ana.id, first.device_id).await.unwrap();
        assert_eq!(bundle.device.device_id, first.device_id);
        assert_eq!(&bundle.prekey[..4], b"DXOK");
        kinds.push(bundle.one_time);
    }
    assert_eq!(kinds, vec![true, true, true, false, false]);
    dm.put_settings(ana.id, Who::Nobody).await.unwrap();
    assert_eq!(
        refused(dm.bundle(bo.id, ana.id, first.device_id).await),
        Refusal::NotAllowed
    );
    let own = dm.bundle(ana.id, ana.id, first.device_id).await.unwrap();
    assert_eq!(own.device.device_id, first.device_id);
    dm.put_settings(ana.id, Who::Following).await.unwrap();
    assert_eq!(
        dm.prekeys(ana.id, first.device_id).await.unwrap().one_time,
        0
    );
    let uploaded = dm
        .upload_prekeys(ana.id, first.device_id, &[prekey(1, 9), prekey(1, 10)])
        .await
        .unwrap();
    assert_eq!(uploaded.one_time, 2);
    assert!(
        dm.upload_prekeys(ana.id, first.device_id, &[prekey(2, 9)])
            .await
            .is_err()
    );
    assert_eq!(
        dm.upload_prekeys(ana.id, first.device_id, &[prekey(1, 9)])
            .await
            .unwrap()
            .one_time,
        2
    );
    assert!(matches!(
        dm.rotate_fallback(ana.id, first.device_id, &prekey(1, 10))
            .await,
        Err(StoreError::Invalid(_))
    ));
    dm.rotate_fallback(ana.id, first.device_id, &prekey(2, 77))
        .await
        .unwrap();
    for seed in 3..=6 {
        let version = u32::from(seed) - 1;
        dm.add_device(ana.id, version - 1, version, &roster(seed), &device(seed))
            .await
            .unwrap();
    }
    assert_eq!(
        refused(dm.add_device(ana.id, 5, 6, &roster(7), &device(7)).await),
        Refusal::DevicesFull
    );
    assert!(dm.remove_device(ana.id, first.device_id).await.unwrap());
    assert!(!dm.remove_device(ana.id, first.device_id).await.unwrap());
    assert_eq!(dm.devices(ana.id).await.unwrap().len(), 4);
    let (aik, roster_version) = dm
        .create_identity(
            &NewIdentity {
                user: ana.id,
                aik_version: 2,
                identity: vec![2; 254],
            },
            true,
        )
        .await
        .unwrap();
    assert_eq!(aik, 2);
    assert!(roster_version >= 5);
    assert!(dm.devices(ana.id).await.unwrap().is_empty());
    let reset = dm.identity(ana.id).await.unwrap().unwrap();
    assert_eq!(reset.previous.map(|(version, _, _)| version), Some(1));
}

#[sqlx::test(migrations = false)]
async fn dm_privacy_decides_who_may_start_and_requests_wait_for_an_answer(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let dm = store.dm();
    let ana = member(store, "ana_priv", 30).await;
    let bo = member(store, "bo_priv", 30).await;
    let fresh = member(store, "fresh_priv", 1).await;
    let ana_device = enrolled(store, &ana, 11).await;
    let bo_device = enrolled(store, &bo, 12).await;
    let fresh_device = enrolled(store, &fresh, 13).await;
    let to_ana = |from: &Owner, device: Uuid, ratchet: u8| {
        message(from, device, &ana, &[ana_device.device_id], ratchet, 0)
    };
    assert_eq!(dm.settings(ana.id).await.unwrap(), Who::Everyone);
    dm.put_settings(ana.id, Who::Following).await.unwrap();
    assert_eq!(
        refused(dm.send(&to_ana(&bo, bo_device.device_id, 2), &tag).await),
        Refusal::NotAllowed
    );
    dm.put_settings(ana.id, Who::Everyone).await.unwrap();
    assert_eq!(
        refused(
            dm.send(&to_ana(&fresh, fresh_device.device_id, 4), &tag)
                .await
        ),
        Refusal::NotAllowed
    );
    let sent = dm
        .send(&to_ana(&bo, bo_device.device_id, 6), &tag)
        .await
        .unwrap();
    assert_eq!(sent.outcome, SendOutcome::Request);
    assert!(!sent.notify);
    assert_eq!(
        refused(dm.send(&to_ana(&bo, bo_device.device_id, 8), &tag).await),
        Refusal::RequestPending
    );
    let unread = dm.unread(ana.id).await.unwrap();
    assert_eq!(unread.requests, 1);
    let accepted = dm.act(ana.id, sent.conv_id, Peer::Accept).await.unwrap();
    assert_eq!(accepted.state, ConvState::Open);
    let after = dm
        .send(&to_ana(&bo, bo_device.device_id, 10), &tag)
        .await
        .unwrap();
    assert_eq!((after.outcome, after.seq), (SendOutcome::Message, 2));
    dm.put_settings(ana.id, Who::Nobody).await.unwrap();
    assert!(
        dm.send(&to_ana(&bo, bo_device.device_id, 12), &tag)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = false)]
async fn dm_sends_replay_deliver_ack_and_refuse_reused_ratchet_state(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let dm = store.dm();
    let ana = member(store, "ana_send", 30).await;
    let bo = member(store, "bo_send", 30).await;
    let ana_device = enrolled(store, &ana, 21).await;
    let bo_device = enrolled(store, &bo, 22).await;
    store
        .follow(&store.social_keys().await.unwrap(), ana.id, bo.id, true)
        .await
        .unwrap();
    let first = message(
        &bo,
        bo_device.device_id,
        &ana,
        &[ana_device.device_id],
        30,
        0,
    );
    let sent = dm.send(&first, &tag).await.unwrap();
    assert_eq!(
        (sent.outcome, sent.seq, sent.replayed),
        (SendOutcome::Message, 1, false)
    );
    assert_eq!(sent.minute, sent.minute.replace_second(0).unwrap());
    let again = dm.send(&first, &tag).await.unwrap();
    assert!(again.replayed);
    assert_eq!((again.conv_id, again.seq), (sent.conv_id, sent.seq));
    let mut stale = message(
        &bo,
        bo_device.device_id,
        &ana,
        &[ana_device.device_id],
        30,
        0,
    );
    stale.client_id = Uuid::now_v7();
    assert!(matches!(
        dm.send(&stale, &tag).await,
        Err(StoreError::Dm(DmError::StateReused { device })) if device == ana_device.device_id
    ));
    let wrong = message(&bo, bo_device.device_id, &ana, &[Uuid::now_v7()], 31, 0);
    assert!(matches!(
        dm.send(&wrong, &tag).await,
        Err(StoreError::Dm(DmError::DevicesChanged { .. }))
    ));
    let second = message(
        &bo,
        bo_device.device_id,
        &ana,
        &[ana_device.device_id],
        30,
        1,
    );
    assert_eq!(dm.send(&second, &tag).await.unwrap().seq, 2);
    assert_eq!(
        dm.pending_count(ana.id, ana_device.device_id)
            .await
            .unwrap(),
        2
    );
    let pending = dm.pending(ana.id, ana_device.device_id, 1).await.unwrap();
    assert_eq!(pending.copies.len(), 1);
    assert!(pending.more);
    let copy = &pending.copies[0];
    assert_eq!(
        (copy.conv_id, copy.seq, copy.with),
        (sent.conv_id, 1, bo.id)
    );
    assert_eq!(copy.envelope, vec![30; 120]);
    let meta: serde_json::Value = serde_json::from_slice(&copy.meta).unwrap();
    assert_eq!(meta["from_user"], serde_json::json!(bo.id.0));
    assert_eq!(meta["olm_type"], 1);
    assert!(meta["rt"].as_str().is_some_and(|rt| rt.len() == 43));
    assert!(dm.pending(bo.id, ana_device.device_id, 10).await.is_err());
    assert_eq!(
        dm.ack(ana.id, ana_device.device_id, &[copy.id])
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        dm.ack(ana.id, ana_device.device_id, &[copy.id])
            .await
            .unwrap(),
        0
    );
    let rest = dm.pending(ana.id, ana_device.device_id, 30).await.unwrap();
    assert_eq!(
        rest.copies.iter().map(|c| c.seq).collect::<Vec<_>>(),
        vec![2]
    );
    assert!(!rest.more);
    let stored: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT envelope_sealed FROM dm_copies ORDER BY seq")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert!(stored.iter().all(|sealed| &sealed[..4] == b"DXS1"));
    assert!(
        stored
            .iter()
            .all(|sealed| !sealed.windows(32).any(|w| w == [30u8; 32]))
    );
    let report = dm.prune().await.unwrap();
    assert_eq!(report.acked, 0);
}

#[sqlx::test(migrations = false)]
async fn dm_blocks_close_the_pair_and_refuse_sends_and_bundles(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let dm = store.dm();
    let ana = member(store, "ana_block", 30).await;
    let bo = member(store, "bo_block", 30).await;
    let ana_device = enrolled(store, &ana, 41).await;
    let bo_device = enrolled(store, &bo, 42).await;
    let social = store.social_keys().await.unwrap();
    store.follow(&social, ana.id, bo.id, true).await.unwrap();
    let sent = dm
        .send(
            &message(
                &bo,
                bo_device.device_id,
                &ana,
                &[ana_device.device_id],
                50,
                0,
            ),
            &tag,
        )
        .await
        .unwrap();
    let mut tx = env.pool.begin().await.unwrap();
    let closed = doxland_store::dm::close_pair(&mut tx, ana.id, bo.id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(closed, 1);
    let sealer = IdSealer::blocks(DataKey::from_bytes([3; 32]).unwrap());
    store
        .block_user(&social, &sealer, ana.id, bo.id, true)
        .await
        .unwrap();
    assert_eq!(
        refused(
            dm.send(
                &message(
                    &bo,
                    bo_device.device_id,
                    &ana,
                    &[ana_device.device_id],
                    52,
                    0
                ),
                &tag
            )
            .await
        ),
        Refusal::NotAllowed
    );
    assert_eq!(
        refused(dm.bundle(bo.id, ana.id, ana_device.device_id).await),
        Refusal::NotAllowed
    );
    let state: String = sqlx::query_scalar("SELECT state FROM dm_conversations WHERE conv_id = $1")
        .bind(sent.conv_id)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(state, "closed");
}

#[sqlx::test(migrations = false)]
async fn dm_round8_friends_only_readiness_and_waiting_notices(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let dm = store.dm();
    let ana = member(store, "ana_ready", 30).await;
    let bo = member(store, "bo_ready", 30).await;
    let cy = member(store, "cy_waiting", 30).await;
    let waiting = dm.access(bo.id, cy.id).await.unwrap();
    assert!(waiting.keys);
    assert_eq!(waiting.readiness, Readiness::Waiting);
    assert_eq!(
        dm.notify_waiting(bo.id, cy.id).await.unwrap(),
        WaitNotice::Sent
    );
    assert_eq!(
        dm.notify_waiting(bo.id, cy.id).await.unwrap(),
        WaitNotice::Recent
    );
    let mut outcomes = Vec::new();
    for n in 0..5u8 {
        let sender = member(store, &format!("waiter_{n}"), 30).await;
        outcomes.push(dm.notify_waiting(sender.id, cy.id).await.unwrap());
    }
    assert_eq!(&outcomes[..4], &[WaitNotice::Sent; 4]);
    assert_eq!(outcomes[4], WaitNotice::DailyLimit);
    let stored: Vec<Vec<u8>> = sqlx::query_scalar("SELECT pair_tag FROM dm_waits")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored.len(), 5);
    for id in [bo.id.0, cy.id.0] {
        assert!(
            stored
                .iter()
                .all(|tag| !tag.windows(16).any(|w| w == id.as_bytes()))
        );
    }
    assert_eq!(
        refused(dm.notify_waiting(cy.id, cy.id).await),
        Refusal::NotAllowed
    );
    let ana_device = enrolled(store, &ana, 61).await;
    assert_eq!(
        refused(dm.notify_waiting(bo.id, ana.id).await),
        Refusal::NotAllowed
    );
    dm.put_settings(ana.id, Who::Friends).await.unwrap();
    assert!(!dm.access(bo.id, ana.id).await.unwrap().keys);
    assert_eq!(
        refused(dm.bundle(bo.id, ana.id, ana_device.device_id).await),
        Refusal::NotAllowed
    );
    let friends = store.friends();
    assert_eq!(
        friends
            .act(bo.id, ana.id, FriendAction::Request)
            .await
            .unwrap(),
        FriendState::Sent
    );
    assert!(!dm.access(bo.id, ana.id).await.unwrap().keys);
    assert_eq!(
        friends
            .act(ana.id, bo.id, FriendAction::Accept)
            .await
            .unwrap(),
        FriendState::Friends
    );
    let ready = dm.access(bo.id, ana.id).await.unwrap();
    assert!(ready.keys);
    assert_eq!(ready.readiness, Readiness::Ready);
    let bundle = dm
        .bundle(bo.id, ana.id, ana_device.device_id)
        .await
        .unwrap();
    assert!(bundle.one_time);
    assert_eq!(
        refused(
            dm.upload_prekeys(
                ana.id,
                ana_device.device_id,
                std::slice::from_ref(&bundle.prekey)
            )
            .await
        ),
        Refusal::PrekeyServed
    );
}

#[sqlx::test(migrations = false)]
async fn dm_round8_device_repeats_and_batch_bundles_one_time_per_pair(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let dm = store.dm();
    let ana = member(store, "ana_batch", 30).await;
    let ana_device = enrolled(store, &ana, 71).await;
    assert_eq!(
        dm.repeat_device(
            ana.id,
            ana_device.device_id,
            (&ana_device.ik, &ana_device.sk),
            &roster(71)
        )
        .await
        .unwrap(),
        Some(1)
    );
    assert_eq!(
        refused(
            dm.repeat_device(
                ana.id,
                ana_device.device_id,
                (&[9; 32], &ana_device.sk),
                &roster(71)
            )
            .await
        ),
        Refusal::DeviceConflict
    );
    assert_eq!(
        refused(
            dm.repeat_device(
                ana.id,
                ana_device.device_id,
                (&ana_device.ik, &ana_device.sk),
                &roster(72)
            )
            .await
        ),
        Refusal::DeviceConflict
    );
    assert_eq!(
        dm.repeat_device(
            ana.id,
            Uuid::now_v7(),
            (&ana_device.ik, &ana_device.sk),
            &roster(71)
        )
        .await
        .unwrap(),
        None
    );
    let target = |pair: u8| BundleTarget {
        owner: ana.id,
        device: ana_device.device_id,
        pair: [pair; 32],
    };
    let first = dm.bundles(&[target(1)], 1).await.unwrap();
    assert!(first[0].as_ref().is_some_and(|bundle| bundle.one_time));
    let again = dm.bundles(&[target(1)], 1).await.unwrap();
    assert!(again[0].as_ref().is_some_and(|bundle| !bundle.one_time));
    assert_eq!(&again[0].as_ref().unwrap().prekey[..4], b"DXOK");
    let other = dm.bundles(&[target(2)], 1).await.unwrap();
    assert!(other[0].as_ref().is_some_and(|bundle| bundle.one_time));
    let unknown = BundleTarget {
        owner: ana.id,
        device: Uuid::now_v7(),
        pair: [3; 32],
    };
    assert_eq!(dm.bundles(&[unknown], 1).await.unwrap(), vec![None]);
    for invalid in [
        dm.bundles(&[], 1).await,
        dm.bundles(&[target(4), target(5)], 1).await,
        dm.bundles(&[target(6)], 0).await,
    ] {
        assert!(matches!(invalid, Err(StoreError::Invalid(_))));
    }
    sqlx::query("UPDATE dm_bundle_pairs SET expires_at = now() - interval '1 second'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(dm.prune().await.unwrap().pairs, 3);
}
