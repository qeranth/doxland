#![cfg(feature = "client")]

use doxland_messages::Error;
use doxland_messages::crew::{Action, LogEntry, LogKind, PinnedKeys, Role};
use doxland_messages::group::copy::{KeyShare, StateKey, pad_control, unpad_control};
use doxland_messages::group::message::{GroupRecord, GroupRecordKind};
use doxland_messages::group::report::commitment;
use doxland_messages::group::session::{InboundSession, SenderSession};
use doxland_messages::group::{Family, encode_members, key_id, parse_members};
use doxland_messages::history::CrewHistory;
use doxland_messages::identity::IdentitySecrets;
use doxland_messages::record::{PLAINTEXT_MAX, pad, unpad};
use proptest::prelude::*;
use zeroize::Zeroizing;

const GROUP: [u8; 16] = [0x47; 16];

fn person(seed: u8) -> ([u8; 16], IdentitySecrets) {
    let secrets = IdentitySecrets::new([seed; 32], [seed.wrapping_add(90); 32])
        .unwrap_or_else(|_| unreachable!());
    ([seed; 16], secrets)
}

fn group_plaintext(from: [u8; 16], epoch: u32, text: &str, fk: [u8; 32]) -> (Vec<u8>, [u8; 32]) {
    let record = GroupRecord {
        kind: GroupRecordKind::Text,
        message_id: [0x0D; 16],
        from_user: from,
        group: GROUP,
        epoch,
        sent_at: 7,
        text: Zeroizing::new(text.to_owned()),
        photos: None,
    }
    .encode()
    .unwrap_or_else(|_| unreachable!());
    let c_f = commitment(&fk, &record).unwrap_or_else(|_| unreachable!());
    (
        pad(&fk, &record)
            .unwrap_or_else(|_| unreachable!())
            .to_vec(),
        c_f,
    )
}

fn texts() -> impl Strategy<Value = String> {
    "[a-z0-9]{1,8}( [a-z0-9\u{e7}\u{11f}\u{131}\u{15f}\u{f6}\u{fc}]{1,12}){0,6}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn padding_round_trips_and_hides_lengths_below_the_bucket(record in proptest::collection::vec(any::<u8>(), 1..2_000), fk in any::<[u8; 32]>()) {
        prop_assume!(fk.iter().any(|byte| *byte != 0));
        let padded = pad(&fk, &record).unwrap_or_else(|_| unreachable!());
        prop_assert!(padded.len() >= 256 && padded.len() <= PLAINTEXT_MAX);
        prop_assert_eq!(padded.len() % 16, 0);
        let (opened_fk, opened) = unpad(&padded).unwrap_or_else(|_| unreachable!());
        prop_assert_eq!(*opened_fk, fk);
        prop_assert_eq!(opened, record.as_slice());
    }

    #[test]
    fn group_records_round_trip(text in texts(), epoch in 1u32.., sent_at in any::<u64>()) {
        let record = GroupRecord {
            kind: GroupRecordKind::Text,
            message_id: [3; 16],
            from_user: [4; 16],
            group: GROUP,
            epoch,
            sent_at,
            text: Zeroizing::new(text),
            photos: None,
        };
        let bytes = record.encode().unwrap_or_else(|_| unreachable!());
        prop_assert_eq!(GroupRecord::parse(&bytes), Ok(record));
    }

    #[test]
    fn member_lists_round_trip(mut ids in proptest::collection::btree_set(any::<[u8; 16]>(), 1..100)) {
        ids.retain(|id| id.iter().any(|byte| *byte != 0));
        prop_assume!(!ids.is_empty());
        let members: Vec<[u8; 16]> = ids.into_iter().collect();
        let encoded = encode_members(&members).unwrap_or_else(|_| unreachable!());
        prop_assert_eq!(parse_members(&encoded), Ok(members));
    }

    #[test]
    fn key_shares_round_trip_through_their_padding(gsk in any::<[u8; 32]>(), epoch in 1u32..1_000, both in any::<bool>()) {
        prop_assume!(gsk.iter().any(|byte| *byte != 0));
        let session = SenderSession::new(GROUP, Family::Group, epoch, 0).unwrap_or_else(|_| unreachable!());
        let share = KeyShare {
            group: GROUP,
            family: Family::Group,
            epoch,
            from_user: [1; 16],
            to_user: [2; 16],
            state_key: Some(StateKey {
                gsk: Zeroizing::new(gsk),
                kid: key_id(&gsk, &GROUP, epoch).unwrap_or_else(|_| unreachable!()),
            }),
            session_key: both.then(|| session.session_key()),
        };
        let record = share.encode().unwrap_or_else(|_| unreachable!());
        let padded = pad_control(&record).unwrap_or_else(|_| unreachable!());
        prop_assert_eq!(padded.len(), 512);
        let opened = unpad_control(&padded).unwrap_or_else(|_| unreachable!());
        let parsed = KeyShare::parse(opened).unwrap_or_else(|_| unreachable!());
        prop_assert_eq!(parsed.encode().map(|bytes| bytes.to_vec()), Ok(record.to_vec()));
    }

    #[test]
    fn group_messages_open_once_per_index_and_never_after_advancing(texts in proptest::collection::vec(texts(), 1..6)) {
        let mut sender = SenderSession::new(GROUP, Family::Group, 3, 0).unwrap_or_else(|_| unreachable!());
        sender.mark_shared([0x22; 16]).unwrap_or_else(|_| unreachable!());
        let share = sender.share([0x11; 16], [0x33; 16], None);
        let mut inbound = InboundSession::from_share(&share, &[0x21; 16]).unwrap_or_else(|_| unreachable!());
        let mut sent = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            let (plaintext, c_f) = group_plaintext([0x11; 16], 3, text, [u8::try_from(index).unwrap_or(0).wrapping_add(1); 32]);
            let dxgm = sender.encrypt(&plaintext, &[0x21; 16], &[[0x22; 16]], 1).unwrap_or_else(|_| unreachable!());
            sent.push((dxgm, c_f, text.clone()));
        }
        for (index, (dxgm, c_f, text)) in sent.iter().enumerate() {
            let opened = inbound.decrypt(dxgm, c_f).unwrap_or_else(|_| unreachable!());
            prop_assert_eq!(opened.record.text.as_str(), text.as_str());
            prop_assert_eq!(usize::try_from(opened.index).unwrap_or(usize::MAX), index);
            inbound.advance_to(opened.index + 1);
            prop_assert_eq!(inbound.decrypt(dxgm, c_f).err(), Some(Error::Decrypt));
        }
    }
}

#[test]
fn a_removed_device_reads_nothing_after_the_rotation_even_without_the_server() {
    let ana_phone = [0xA2; 16];
    let bo_laptop = [0xB2; 16];
    let cy_tablet = [0xC2; 16];
    let mut first =
        SenderSession::new(GROUP, Family::Group, 1, 0).unwrap_or_else(|_| unreachable!());
    for device in [bo_laptop, cy_tablet] {
        first.mark_shared(device).unwrap_or_else(|_| unreachable!());
    }
    let mut cy_inbound =
        InboundSession::from_share(&first.share([0xA1; 16], [0xC1; 16], None), &ana_phone)
            .unwrap_or_else(|_| unreachable!());
    let (before, before_c_f) = group_plaintext([0xA1; 16], 1, "before the removal", [9; 32]);
    let early = first
        .encrypt(&before, &ana_phone, &[bo_laptop, cy_tablet], 1)
        .unwrap_or_else(|_| unreachable!());
    assert!(cy_inbound.decrypt(&early, &before_c_f).is_ok());
    let after_removal = [bo_laptop];
    let (after, after_c_f) = group_plaintext([0xA1; 16], 1, "after the removal", [8; 32]);
    assert!(first.held_outside(&after_removal));
    assert_eq!(
        first.encrypt(&after, &ana_phone, &after_removal, 2).err(),
        Some(Error::GroupKey)
    );
    let mut second =
        SenderSession::new(GROUP, Family::Group, 1, 2).unwrap_or_else(|_| unreachable!());
    second
        .mark_shared(bo_laptop)
        .unwrap_or_else(|_| unreachable!());
    let late = second
        .encrypt(&after, &ana_phone, &after_removal, 2)
        .unwrap_or_else(|_| unreachable!());
    assert_eq!(
        cy_inbound.decrypt(&late, &after_c_f).err(),
        Some(Error::GroupHeader)
    );
}

#[test]
fn a_rolled_back_sender_repeats_an_index_the_server_can_see() {
    let mut sender =
        SenderSession::new(GROUP, Family::Group, 1, 0).unwrap_or_else(|_| unreachable!());
    sender
        .mark_shared([0x22; 16])
        .unwrap_or_else(|_| unreachable!());
    let saved = sender.pickle().unwrap_or_else(|_| unreachable!());
    let (one, _) = group_plaintext([0x11; 16], 1, "one", [5; 32]);
    let (two, _) = group_plaintext([0x11; 16], 1, "two", [6; 32]);
    let first = sender
        .encrypt(&one, &[0x21; 16], &[[0x22; 16]], 1)
        .unwrap_or_else(|_| unreachable!());
    let mut rolled_back = SenderSession::restore(&saved).unwrap_or_else(|_| unreachable!());
    let second = rolled_back
        .encrypt(&two, &[0x21; 16], &[[0x22; 16]], 1)
        .unwrap_or_else(|_| unreachable!());
    let header = |bytes: &[u8]| {
        doxland_messages::group::message::message_header(bytes).unwrap_or_else(|_| unreachable!())
    };
    assert_eq!(header(&first).session_id, header(&second).session_id);
    assert_eq!(header(&first).index, header(&second).index);
}

#[test]
fn group_logs_accept_only_signatures_of_members_with_the_role() {
    let (owner, owner_keys) = person(1);
    let (ana, ana_keys) = person(2);
    let (bo, bo_keys) = person(3);
    let mut log = CrewHistory::with_kind(LogKind::Group, GROUP).unwrap_or_else(|_| unreachable!());
    let mut minute = 10;
    let mut push = |log: &mut CrewHistory,
                    actor: (&[u8; 16], &IdentitySecrets),
                    action: Action,
                    subject: (&[u8; 16], Option<&IdentitySecrets>),
                    role: Role| {
        minute += 1;
        let state = log.state();
        let entry = LogEntry {
            crew: GROUP,
            seq: state.next_seq,
            prev: state.head,
            minute,
            actor: *actor.0,
            action,
            subject: *subject.0,
            keys: subject.1.map(|keys| PinnedKeys {
                aik: keys.aik(),
                aek: keys.aek(),
                aik_version: 1,
            }),
            role,
        }
        .sign_as(LogKind::Group, actor.1)
        .unwrap_or_else(|_| unreachable!());
        log.push(&entry, None).map(|_| ())
    };
    assert!(
        push(
            &mut log,
            (&owner, &owner_keys),
            Action::Create,
            (&owner, Some(&owner_keys)),
            Role::Owner
        )
        .is_ok()
    );
    assert!(
        push(
            &mut log,
            (&owner, &owner_keys),
            Action::Add,
            (&ana, Some(&ana_keys)),
            Role::Member
        )
        .is_ok()
    );
    assert_eq!(
        push(
            &mut log,
            (&ana, &ana_keys),
            Action::Add,
            (&bo, Some(&bo_keys)),
            Role::Member
        ),
        Err(Error::GroupLog)
    );
    assert_eq!(
        push(
            &mut log,
            (&bo, &bo_keys),
            Action::Add,
            (&bo, Some(&bo_keys)),
            Role::Member
        ),
        Err(Error::GroupLog)
    );
    assert_eq!(
        push(
            &mut log,
            (&ana, &ana_keys),
            Action::Succeed,
            (&owner, None),
            Role::Owner
        ),
        Ok(())
    );
    assert_eq!(log.state().owner(), Some(ana));
    assert_eq!(log.state().members.len(), 1);
}
