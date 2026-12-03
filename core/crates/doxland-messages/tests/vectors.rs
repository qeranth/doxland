#![cfg(feature = "vectors")]

use doxland_messages::Error;
use doxland_messages::crew::{self, GrantTarget};
use doxland_messages::device::{Device, Session};
use doxland_messages::envelope::{OlmType, parse_envelope};
use doxland_messages::history::CrewHistory;
use doxland_messages::identity::{self, IdentitySecrets, parse_identity};
use doxland_messages::record::{Record, unpad};
use doxland_messages::vectors::{FILE, document, unhex};
use serde_json::Value;

fn committed() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../docs/vectors/messages-v1.json"
    );
    let bytes = std::fs::read(path).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

fn bytes(value: &Value, key: &str) -> Vec<u8> {
    unhex(value[key].as_str().unwrap_or_default())
}

fn array<const N: usize>(value: &Value, key: &str) -> [u8; N] {
    bytes(value, key).try_into().unwrap_or([0u8; N])
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(u64::MAX)
}

fn version(value: &Value, key: &str) -> u32 {
    u32::try_from(number(value, key)).unwrap_or(0)
}

#[test]
fn the_committed_file_is_what_the_generator_writes() {
    let vectors = committed();
    assert_eq!(FILE, "messages-v1.json");
    let regenerated = document(vectors.get("olm").cloned()).unwrap_or(Value::Null);
    assert_eq!(regenerated, vectors);
}

#[test]
fn identities_open_and_verify() {
    let vectors = committed();
    let cases = vectors["identity"]["cases"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(cases.len(), 3);
    for case in &cases {
        let user: [u8; 16] = array(case, "user");
        let keys =
            identity::verify_identity(&bytes(case, "dxid"), &user, version(case, "aik_version"))
                .unwrap_or_else(|_| unreachable!());
        assert_eq!(keys.aik.to_vec(), bytes(case, "aik_pub"));
        let vk: [u8; 32] = array(case, "vk");
        let opened = identity::open_identity_secrets(&vk, &keys, &bytes(case, "aki1"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.plaintext().to_vec(), bytes(case, "plaintext"));
        let mut moved = bytes(case, "aki1");
        moved[30] ^= 1;
        assert_eq!(
            identity::open_identity_secrets(&vk, &keys, &moved).err(),
            Some(Error::Identity)
        );
    }
}

#[test]
fn negative_cases_fail_with_their_codes() {
    let vectors = committed();
    let cases = vectors["negative"].as_array().cloned().unwrap_or_default();
    assert!(cases.len() >= 10);
    for case in &cases {
        let input = bytes(case, "input");
        let code = match case["format"].as_str().unwrap_or_default() {
            "dxid" => parse_identity(&input).err(),
            "plaintext" => unpad(&input).err(),
            "record" => Record::parse(&input).err(),
            "dxdm" => parse_envelope(&input).err(),
            _ => None,
        };
        assert_eq!(
            code.map(Error::code),
            case["code"].as_str(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn olm_messages_open_to_their_records() {
    let olm = committed()["olm"].clone();
    let alice_ik: [u8; 32] = array(&olm, "alice_ik");
    let account = olm["bob_account"].as_str().unwrap_or_default().as_bytes();
    let mut bob = Device::restore(array(&olm, "bob_user"), array(&olm, "bob_device"), account)
        .unwrap_or_else(|_| unreachable!());
    let messages = olm["messages"].as_array().cloned().unwrap_or_default();
    assert_eq!(messages.len(), 3);
    let first = bytes(&messages[0], "olm");
    let inbound = bob
        .inbound(&alice_ik, &first)
        .unwrap_or_else(|_| unreachable!());
    assert_eq!(inbound.plaintext.to_vec(), bytes(&messages[0], "plaintext"));
    assert!(bob.inbound(&alice_ik, &first).is_err());
    let mut session = inbound.session;
    for message in [&messages[2], &messages[1]] {
        let opened = session
            .decrypt(OlmType::PreKey, &bytes(message, "olm"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.to_vec(), bytes(message, "plaintext"));
        let (_, record) = unpad(&opened).unwrap_or_else(|_| unreachable!());
        assert_eq!(record.to_vec(), bytes(message, "record"));
    }
    assert!(
        session
            .decrypt(OlmType::PreKey, &bytes(&messages[1], "olm"))
            .is_err()
    );
    let pickle = olm["alice_session_after_sending"]
        .as_str()
        .unwrap_or_default()
        .as_bytes();
    let mut alice = Session::restore(pickle).unwrap_or_else(|_| unreachable!());
    let replies = olm["replies"].as_array().cloned().unwrap_or_default();
    for reply in [&replies[1], &replies[0]] {
        let opened = alice
            .decrypt(OlmType::Normal, &bytes(reply, "olm"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.to_vec(), bytes(reply, "plaintext"));
    }
    let mut changed = bytes(&replies[0], "olm");
    let last = changed.len() - 1;
    changed[last] ^= 1;
    let mut fresh = Session::restore(pickle).unwrap_or_else(|_| unreachable!());
    assert!(fresh.decrypt(OlmType::Normal, &changed).is_err());
}

#[test]
fn crew_logs_checkpoints_epochs_and_links_verify() {
    let crews = committed()["crews"].clone();
    let crew_id: [u8; 16] = array(&crews, "crew");
    let mut history = CrewHistory::new(crew_id).unwrap_or_else(|_| unreachable!());
    let log = crews["log"].as_array().cloned().unwrap_or_default();
    for (seq, item) in log.iter().enumerate() {
        history
            .push(&bytes(item, "entry"), None)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(history.state().head.to_vec(), bytes(item, "hash"));
        if u64::try_from(seq).ok() == crews["checkpoint_seq"].as_u64() {
            assert_eq!(history.checkpoint().ok(), Some(bytes(&crews, "checkpoint")));
        }
    }
    assert_eq!(
        history.checkpoint().ok(),
        Some(bytes(&crews, "final_checkpoint"))
    );
    assert!(history.state().deleted);
    let epochs = crews["epochs"].as_array().cloned().unwrap_or_default();
    for (index, epoch) in epochs.iter().enumerate() {
        assert!(history.verify_epoch(&bytes(epoch, "record")).is_ok());
        let number = version(epoch, "epoch");
        let cck: [u8; 32] = array(epoch, "cck");
        let kid: [u8; 16] = array(epoch, "kid");
        assert_eq!(crew::key_id(&cck, &crew_id, number).ok(), Some(kid));
        if index > 0 {
            let previous: [u8; 16] = array(&epochs[index - 1], "kid");
            let older = crew::open_link(&cck, &bytes(epoch, "link"), &crew_id, number, &previous)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(older.to_vec(), bytes(&epochs[index - 1], "cck"));
            assert!(crew::open_link(&cck, &bytes(epoch, "link"), &crew_id, number, &kid).is_err());
        }
    }
}

#[test]
fn crew_grants_keys_and_entries_open() {
    let crews = committed()["crews"].clone();
    let crew_id: [u8; 16] = array(&crews, "crew");
    let epochs = crews["epochs"].as_array().cloned().unwrap_or_default();
    let people = crews["people"].as_array().cloned().unwrap_or_default();
    let secrets_of = |name: &str, version: u32| {
        let plaintext = if version == 2 {
            bytes(&crews, "owner_renewed_plaintext")
        } else {
            people
                .iter()
                .find(|person| person["name"].as_str() == Some(name))
                .map(|person| bytes(person, "plaintext"))
                .unwrap_or_default()
        };
        IdentitySecrets::from_plaintext(&plaintext).unwrap_or_else(|_| unreachable!())
    };
    for grant in crews["grants"].as_array().cloned().unwrap_or_default() {
        let number = version(&grant, "epoch");
        let epoch = &epochs[usize::try_from(number - 1).unwrap_or(0)];
        let recipient_version = version(&grant, "recipient_aik_version");
        let secrets = secrets_of(
            grant["recipient"].as_str().unwrap_or_default(),
            recipient_version,
        );
        let target = GrantTarget {
            crew: crew_id,
            epoch: number,
            recipient: array(&grant, "recipient_user"),
            recipient_aik_version: recipient_version,
            kid: array(epoch, "kid"),
        };
        let opened = crew::open_grant(&secrets, &bytes(&grant, "grant"), &target)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.to_vec(), bytes(epoch, "cck"));
        let moved = GrantTarget {
            recipient_aik_version: recipient_version + 1,
            ..target
        };
        assert!(crew::open_grant(&secrets, &bytes(&grant, "grant"), &moved).is_err());
    }
    for key in crews["keys"].as_array().cloned().unwrap_or_default() {
        let number = version(&key, "epoch");
        let epoch = &epochs[usize::try_from(number - 1).unwrap_or(0)];
        let (opened_epoch, cck) = crew::open_crew_key(
            &array(&key, "vk"),
            &array(&key, "user"),
            &crew_id,
            &bytes(&key, "akc1"),
            &array(epoch, "kid"),
        )
        .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened_epoch, number);
        assert_eq!(cck.to_vec(), bytes(epoch, "cck"));
        assert!(
            crew::open_crew_key(
                &array(&key, "vk"),
                &[9; 16],
                &crew_id,
                &bytes(&key, "akc1"),
                &array(epoch, "kid")
            )
            .is_err()
        );
    }
    for entry in crews["entries"].as_array().cloned().unwrap_or_default() {
        let number = version(&entry, "epoch");
        let epoch = &epochs[usize::try_from(number - 1).unwrap_or(0)];
        let root: [u8; 32] = array(&entry, "root");
        let opened = crew::open_paste_entry(
            &array(epoch, "cck"),
            &crew_id,
            &root,
            &bytes(&entry, "cpe1"),
        )
        .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.key.to_vec(), bytes(&entry, "key"));
        assert_eq!(
            opened.title.as_str(),
            entry["title"].as_str().unwrap_or_default()
        );
        assert!(
            crew::open_paste_entry(
                &array(epoch, "cck"),
                &crew_id,
                &[7; 32],
                &bytes(&entry, "cpe1")
            )
            .is_err()
        );
    }
}

mod groups {
    use doxland_messages::Error;
    use doxland_messages::crew::{LogKind, LogState};
    use doxland_messages::device::{Device, GroupChannel};
    use doxland_messages::envelope::OlmType;
    use doxland_messages::frank;
    use doxland_messages::group::copy::{
        Invitation, KeyShare, ShareContext, build_copy, copy_header, pad_control, parse_copy,
        unpad_control,
    };
    use doxland_messages::group::history::GroupHistory;
    use doxland_messages::group::message::{GroupRecord, message_header};
    use doxland_messages::group::report::{GroupDelivery, report_tag};
    use doxland_messages::group::session::InboundSession;
    use doxland_messages::group::state::{open_state, seal_state_with};
    use doxland_messages::group::{Family, GroupLog, key_id, parse_members, state_key};
    use doxland_messages::history::CrewHistory;
    use doxland_messages::record::{Record, parse_photo_set, unpad};
    use doxland_messages::t_g;
    use doxland_messages::vectors::group::megolm_session;
    use doxland_messages::vectors::unhex;
    use serde_json::Value;
    use vodozemac::megolm::{InboundGroupSession, SessionConfig, SessionKey};

    use super::{array, bytes, committed, number, version};

    fn rows(value: &Value) -> Vec<Value> {
        value.as_array().cloned().unwrap_or_default()
    }

    fn text(value: &Value, key: &str) -> String {
        value[key].as_str().unwrap_or_default().to_owned()
    }

    fn history_until(vectors: &Value, epochs: usize, entries: u64) -> GroupHistory {
        let section = &vectors["group_log"];
        let group: [u8; 16] = array(section, "group");
        let mut history =
            GroupHistory::new(Family::Group, group, group).unwrap_or_else(|_| unreachable!());
        let records = rows(&vectors["group_epochs"]["epochs"]);
        let mut next = 0usize;
        for (seq, item) in (0u64..entries).zip(rows(&section["log"])) {
            history
                .push_entry(&bytes(&item, "entry"), None)
                .unwrap_or_else(|_| unreachable!());
            while next < epochs
                && records
                    .get(next)
                    .is_some_and(|epoch| number(epoch, "log_seq") == seq)
            {
                let epoch = &records[next];
                let members = parse_members(&bytes(epoch, "members")).unwrap_or_default();
                history
                    .push_epoch(&bytes(epoch, "record"), &members)
                    .unwrap_or_else(|_| unreachable!());
                next += 1;
            }
        }
        history
    }

    #[test]
    fn olm_secrets_rebuild_the_fixture_keys() {
        let olm = committed()["olm"].clone();
        let secrets = &olm["secrets"];
        let public = |secret: &Value| -> Vec<u8> {
            let secret: [u8; 32] = unhex(secret.as_str().unwrap_or_default())
                .try_into()
                .unwrap_or([0; 32]);
            x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(secret))
                .to_bytes()
                .to_vec()
        };
        assert_eq!(
            public(&secrets["alice"]["identity_secret"]),
            bytes(&olm, "alice_ik")
        );
        assert_eq!(
            public(&secrets["bob"]["identity_secret"]),
            bytes(&olm, "bob_ik")
        );
        let seed: [u8; 32] = unhex(secrets["bob"]["signing_seed"].as_str().unwrap_or_default())
            .try_into()
            .unwrap_or([0; 32]);
        assert_eq!(
            ed25519_dalek::SigningKey::from_bytes(&seed)
                .verifying_key()
                .to_bytes()
                .to_vec(),
            bytes(&olm, "bob_sk")
        );
        for key in rows(&secrets["bob"]["one_time"]) {
            assert_eq!(public(&key["secret"]), bytes(&key, "public"));
        }
        let prekey = doxland_messages::prekey::verify_prekey(
            &bytes(&olm, "bob_prekey"),
            &array(&olm, "bob_user"),
            &array(&olm, "bob_device"),
            &array(&olm, "bob_sk"),
        )
        .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            prekey.key.to_vec(),
            bytes(&rows(&secrets["bob"]["one_time"])[0], "public")
        );
    }

    #[test]
    fn group_context_copies_open_only_in_their_context() {
        let olm = committed()["olm"].clone();
        let account = olm["bob_account"].as_str().unwrap_or_default().as_bytes();
        let restore = || {
            Device::restore(array(&olm, "bob_user"), array(&olm, "bob_device"), account)
                .unwrap_or_else(|_| unreachable!())
        };
        let alice_ik: [u8; 32] = array(&olm, "alice_ik");
        let share = &olm["group"]["share"];
        let copy = bytes(share, "dxgk");
        let header = copy_header(&copy).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            header.group.to_vec(),
            unhex(&text(&committed()["group_log"], "group"))
        );
        let parsed = parse_copy(&copy).unwrap_or_else(|_| unreachable!());
        let mut bob = restore();
        let inbound = bob
            .inbound_group(&alice_ik, parsed.olm)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(inbound.plaintext.to_vec(), bytes(share, "plaintext"));
        let record = unpad_control(&inbound.plaintext).unwrap_or_else(|_| unreachable!());
        assert!(KeyShare::parse(record).is_ok());
        let mut channel = inbound.channel;
        let reply = &olm["group"]["reply"];
        let reply_copy = bytes(reply, "dxgk");
        assert!(copy_header(&reply_copy).is_ok());
        let alice_channel = olm["group"]["alice_channel_after_sending"]
            .as_str()
            .unwrap_or_default()
            .as_bytes();
        let mut alice = GroupChannel::restore(alice_channel).unwrap_or_else(|_| unreachable!());
        let opened = alice
            .decrypt(OlmType::Normal, &bytes(reply, "olm"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.to_vec(), bytes(reply, "plaintext"));
        assert!(
            channel
                .decrypt(OlmType::PreKey, &bytes(share, "olm"))
                .is_err()
        );
        let mut as_direct = restore();
        let direct = as_direct
            .inbound(&alice_ik, parsed.olm)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(unpad(&direct.plaintext).err(), Some(Error::Decrypt));
        let first = bytes(&rows(&olm["messages"])[0], "olm");
        let mut as_group = restore();
        assert_eq!(
            as_group.inbound_group(&alice_ik, &first).err(),
            Some(Error::GroupKey)
        );
        assert!(doxland_messages::device::Session::restore(alice_channel).is_err());
        let dm_pickle = olm["alice_session_after_sending"]
            .as_str()
            .unwrap_or_default()
            .as_bytes();
        assert!(GroupChannel::restore(dm_pickle).is_err());
    }

    #[test]
    fn group_logs_epochs_and_checkpoints_replay() {
        let vectors = committed();
        let section = &vectors["group_log"];
        let group: [u8; 16] = array(section, "group");
        let mut log = GroupLog::new(group);
        for item in rows(&section["log"]) {
            log.apply(&bytes(&item, "entry"))
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(log.head.to_vec(), bytes(&item, "hash"));
        }
        assert!(log.deleted);
        let epochs = rows(&vectors["group_epochs"]["epochs"]);
        let history = history_until(
            &vectors,
            epochs.len(),
            number(section, "checkpoint_seq") + 1,
        );
        assert_eq!(
            history.checkpoint().ok(),
            Some(bytes(section, "checkpoint"))
        );
        let resumed =
            GroupHistory::resume(&bytes(section, "checkpoint")).unwrap_or_else(|_| unreachable!());
        assert_eq!(resumed.epoch(), 4);
        for epoch in &epochs {
            let number_e = version(epoch, "epoch");
            let gsk: [u8; 32] = array(epoch, "gsk");
            assert_eq!(
                key_id(&gsk, &group, number_e).ok().map(|kid| kid.to_vec()),
                Some(bytes(epoch, "kid"))
            );
            assert_eq!(
                state_key(&gsk, &group, number_e)
                    .ok()
                    .map(|key| key.to_vec()),
                Some(bytes(epoch, "state_key"))
            );
            let members = parse_members(&bytes(epoch, "members")).unwrap_or_default();
            assert_eq!(
                doxland_messages::group::members_digest(&group, number_e, &members)
                    .ok()
                    .map(|digest| digest.to_vec()),
                Some(bytes(epoch, "members_digest"))
            );
        }
        let crew = &section["crew_succession"];
        let mut crew_log = LogState::new(array(crew, "crew"));
        let entries = rows(&crew["log"]);
        for (index, item) in entries.iter().enumerate() {
            if index + 1 == entries.len() {
                let mo = rows(&crew["people"])
                    .iter()
                    .find(|person| person["name"] == "mo")
                    .map(|person| bytes(person, "user"))
                    .unwrap_or_default();
                assert_eq!(crew_log.successor().map(|user| user.to_vec()), Some(mo));
            }
            crew_log
                .apply(&bytes(item, "entry"))
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(crew_log.head.to_vec(), bytes(item, "hash"));
        }
        let mut chat = GroupHistory::new(Family::Crew, array(crew, "chat"), array(crew, "crew"))
            .unwrap_or_else(|_| unreachable!());
        for item in &entries {
            chat.push_entry(&bytes(item, "entry"), None)
                .unwrap_or_else(|_| unreachable!());
        }
        let chat_epoch = &crew["chat_epoch"];
        let members = parse_members(&bytes(chat_epoch, "members")).unwrap_or_default();
        let verified = chat
            .push_epoch(&bytes(chat_epoch, "record"), &members)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(verified.record.kid, [0; 16]);
        assert_eq!(chat.checkpoint().ok(), Some(bytes(crew, "checkpoint")));
    }

    #[test]
    fn group_states_open_reseal_and_verify() {
        let vectors = committed();
        let group: [u8; 16] = array(&vectors["group_log"], "group");
        let epochs = rows(&vectors["group_epochs"]["epochs"]);
        let history = history_until(&vectors, epochs.len(), 8);
        for case in rows(&vectors["group_state"]) {
            let epoch = version(&case, "epoch");
            let gsk: [u8; 32] = array(&epochs[usize::try_from(epoch - 1).unwrap_or(0)], "gsk");
            let opened = open_state(&gsk, &bytes(&case, "dxgs"), &group, epoch)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(opened.content_bytes().to_vec(), bytes(&case, "content"));
            assert_eq!(opened.signature.to_vec(), bytes(&case, "content_sig"));
            assert_eq!(opened.content.name.as_str(), text(&case, "name"));
            assert_eq!(opened.content.topic.as_str(), text(&case, "topic"));
            let nonce: [u8; 12] = array(&case, "nonce");
            assert_eq!(
                seal_state_with(&gsk, epoch, &opened, nonce)
                    .ok()
                    .map(|sealed| sealed.to_vec()),
                Some(bytes(&case, "dxgs"))
            );
            assert_eq!(opened.check(history.log(), 0), Ok(()));
            if let Some(avatar) = case["avatar"].as_str() {
                assert!(parse_photo_set(&unhex(avatar)).is_ok());
            }
        }
    }

    #[test]
    fn group_control_records_round_trip() {
        let control = committed()["group_control"].clone();
        for case in rows(&control["records"]) {
            let record = bytes(&case, "record");
            assert_eq!(
                pad_control(&record).ok().map(|plain| plain.to_vec()),
                Some(bytes(&case, "plaintext"))
            );
            if case["kind"].as_str() == Some("key_share") {
                let share = KeyShare::parse(&record).unwrap_or_else(|_| unreachable!());
                assert_eq!(u64::from(share.parts()), number(&case, "parts"));
                assert_eq!(
                    share.encode().ok().map(|bytes| bytes.to_vec()),
                    Some(record)
                );
            } else {
                let invitation = Invitation::parse(&record).unwrap_or_else(|_| unreachable!());
                assert_eq!(invitation.to_user.to_vec(), bytes(&control, "nia"));
            }
        }
        for case in rows(&control["framing"]) {
            let kind = OlmType::from_byte(u8::try_from(number(&case, "olm_type")).unwrap_or(9))
                .unwrap_or(OlmType::Normal);
            let built = build_copy(
                kind,
                &array(&case, "sender_device"),
                &array(&case, "group"),
                &bytes(&case, "olm"),
            );
            assert_eq!(built.ok(), Some(bytes(&case, "dxgk")));
            assert_eq!(
                copy_header(&bytes(&case, "dxgk")).err(),
                Some(Error::GroupHeader)
            );
        }
    }

    #[test]
    fn megolm_sessions_reencrypt_and_open_byte_for_byte() {
        let vectors = committed();
        let section = &vectors["megolm"];
        let k_frank: [u8; 32] = array(section, "k_frank");
        let group: [u8; 16] = array(section, "group");
        for session in rows(&section["sessions"]) {
            let label = text(&session, "label");
            let mut outbound = megolm_session(&label).unwrap_or_else(|_| unreachable!());
            assert_eq!(
                outbound.session_key().to_bytes(),
                bytes(&session, "session_key")
            );
            let key = SessionKey::from_bytes(&bytes(&session, "session_key"))
                .unwrap_or_else(|_| unreachable!());
            let mut exporter = InboundGroupSession::new(&key, SessionConfig::version_1());
            assert_eq!(
                exporter.export_at(2).map(|export| export.to_bytes()),
                Some(bytes(&session, "export_at_2"))
            );
            let share = KeyShare {
                group,
                family: Family::Group,
                epoch: version(&session, "epoch"),
                from_user: array(&session, "sender_user"),
                to_user: [9; 16],
                state_key: None,
                session_key: Some(zeroize::Zeroizing::new(bytes(&session, "session_key"))),
            };
            let mut inbound = InboundSession::from_share(&share, &array(&session, "sender_device"))
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(inbound.session_id().to_vec(), bytes(&session, "session_id"));
            for message in rows(&session["messages"]) {
                let index = u32::try_from(number(&message, "index")).unwrap_or(0);
                while outbound.message_index() < index {
                    let _ = outbound.encrypt([0u8; 256]);
                }
                let plaintext = bytes(&message, "plaintext");
                assert_eq!(
                    outbound.encrypt(&plaintext).to_bytes(),
                    bytes(&message, "megolm")
                );
                let dxgm = bytes(&message, "dxgm");
                let header = message_header(&dxgm).unwrap_or_else(|_| unreachable!());
                assert_eq!(header.index, index);
                let c_f: [u8; 32] = array(&message, "c_f");
                let opened = inbound
                    .decrypt(&dxgm, &c_f)
                    .unwrap_or_else(|_| unreachable!());
                assert_eq!(opened.record_bytes.to_vec(), bytes(&message, "record"));
                assert_eq!(opened.fk.to_vec(), bytes(&message, "fk"));
                let record = GroupRecord::parse(&bytes(&message, "record"))
                    .unwrap_or_else(|_| unreachable!());
                let delivery = GroupDelivery {
                    sender_user: record.from_user,
                    sender_device: array(&session, "sender_device"),
                    group,
                    family: Family::Group,
                    epoch: record.epoch,
                    seq: number(&message, "seq"),
                    minute: number(&message, "minute"),
                };
                assert_eq!(
                    report_tag(&k_frank, &c_f, &delivery)
                        .ok()
                        .map(|tag| tag.to_vec()),
                    Some(bytes(&message, "rt"))
                );
            }
        }
    }

    #[test]
    fn message_photos_open_under_their_root() {
        let section = committed()["photos_dm"].clone();
        let root_bytes: [u8; 32] = array(&section, "root");
        let root =
            doxland_e2e::photo::PhotoRoot::new(root_bytes).unwrap_or_else(|_| unreachable!());
        let set = parse_photo_set(&bytes(&section, "photo_set")).unwrap_or_else(|_| unreachable!());
        assert_eq!(set.root.to_vec(), root_bytes.to_vec());
        for envelope in rows(&section["envelopes"]) {
            let id: [u8; 32] = array(&envelope, "envelope_id");
            let opened = root
                .open_variant(&bytes(&envelope, "dxp1"), &id)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(opened.to_vec(), bytes(&envelope, "image"));
            assert!(set.entries.iter().any(|entry| {
                entry
                    .variants
                    .iter()
                    .any(|variant| variant.envelope_id == id)
            }));
        }
        for slot in rows(&section["padding"]) {
            let envelope = bytes(&slot, "dxp1");
            assert!(doxland_e2e::photo::validate_photo(&envelope).is_ok());
            let id: [u8; 32] = array(&slot, "envelope_id");
            assert!(root.open_variant(&envelope, &id).is_err());
        }
        let record = Record::parse(&bytes(&section, "record")).unwrap_or_else(|_| unreachable!());
        assert_eq!(record.photos.map(|photos| photos.entries.len()), Some(3));
        let fk: [u8; 32] = array(&section, "fk");
        let c_f: [u8; 32] = array(&section, "c_f");
        assert_eq!(
            frank::check_commitment(&fk, &bytes(&section, "record"), &c_f),
            Ok(())
        );
        let plaintext = bytes(&section, "plaintext");
        let (opened_fk, opened) = unpad(&plaintext).unwrap_or_else(|_| unreachable!());
        assert_eq!(*opened_fk, fk);
        assert_eq!(opened.to_vec(), bytes(&section, "record"));
    }

    #[test]
    fn labels_are_the_group_prefix() {
        let labels = committed()["labels"].clone();
        for item in rows(&labels["t_g"]) {
            assert_eq!(t_g(&text(&item, "name")), bytes(&item, "label"));
        }
        assert_eq!(rows(&labels["stores"]).len(), 6);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn group_negatives_fail_with_their_codes() {
        let vectors = committed();
        let group: [u8; 16] = array(&vectors["group_log"], "group");
        let epochs = rows(&vectors["group_epochs"]["epochs"]);
        let entries = rows(&vectors["group_log"]["log"]);
        let sessions = rows(&vectors["megolm"]["sessions"]);
        let cases = rows(&vectors["group_negative"]);
        assert!(cases.len() >= 60, "{}", cases.len());
        for case in &cases {
            let input = bytes(case, "input");
            let code: Option<Error> = match case["format"].as_str().unwrap_or_default() {
                "dxgl" => {
                    let at = usize::try_from(number(case, "at")).unwrap_or(0);
                    let replayed = GroupLog::replay(
                        group,
                        entries
                            .iter()
                            .take(at)
                            .map(|item| unhex(&text(item, "entry")))
                            .collect::<Vec<_>>()
                            .iter()
                            .map(Vec::as_slice),
                    );
                    replayed.ok().and_then(|mut log| log.apply(&input).err())
                }
                "dxcl" => LogState::new(group).apply(&input).err(),
                "dxge" => {
                    let index = usize::try_from(number(case, "epoch_index")).unwrap_or(0);
                    let log_seq = number(&epochs[index], "log_seq");
                    let mut history = history_until(&vectors, index, log_seq + 1);
                    let members = parse_members(&bytes(case, "members")).unwrap_or_default();
                    history.push_epoch(&input, &members).err()
                }
                "dxgs" => {
                    let epoch = version(case, "epoch");
                    let gsk: [u8; 32] = array(
                        &epochs[usize::try_from(epoch.min(4) - 1).unwrap_or(0)],
                        "gsk",
                    );
                    let history = history_until(&vectors, epochs.len(), 8);
                    match open_state(&gsk, &input, &group, epoch) {
                        Ok(state) => state.check(history.log(), version(case, "highest")).err(),
                        Err(error) => Some(error),
                    }
                }
                "dxgk" => parse_copy(&input).err(),
                "dxgm" => message_header(&input).err(),
                "key_share" => {
                    let index = usize::try_from(number(case, "epoch_index")).unwrap_or(0);
                    let log_seq = number(&epochs[index], "log_seq");
                    let history = history_until(&vectors, index + 1, log_seq + 1);
                    let verified = history.epochs();
                    let outcome =
                        unpad_control(&input)
                            .and_then(KeyShare::parse)
                            .and_then(|share| {
                                share.accept(&ShareContext {
                                    group,
                                    family: Family::Group,
                                    me: array(case, "me"),
                                    sender_listed: case["listed"].as_bool().unwrap_or(false),
                                    epochs: &verified,
                                    now_minute: u32::MAX / 2,
                                })
                            });
                    if case["code"] == "ok" {
                        assert_eq!(outcome, Ok(()), "{}", case["name"]);
                        continue;
                    }
                    outcome.err()
                }
                "megolm_open" => {
                    let session = &sessions[usize::try_from(number(case, "session")).unwrap_or(0)];
                    let share = KeyShare {
                        group,
                        family: Family::Group,
                        epoch: version(session, "epoch"),
                        from_user: array(case, "claim_user"),
                        to_user: [9; 16],
                        state_key: None,
                        session_key: Some(zeroize::Zeroizing::new(bytes(session, "session_key"))),
                    };
                    let mut inbound =
                        InboundSession::from_share(&share, &array(case, "claim_device"))
                            .unwrap_or_else(|_| unreachable!());
                    let advance = u32::try_from(number(case, "advance")).unwrap_or(0);
                    if advance > 0 {
                        inbound.advance_to(advance);
                    }
                    let c_f: [u8; 32] = array(case, "c_f");
                    inbound.decrypt(&input, &c_f).err()
                }
                _ => None,
            };
            assert_eq!(
                code.map(Error::code),
                case["code"].as_str(),
                "{}",
                case["name"]
            );
        }
        let mut crew =
            CrewHistory::with_kind(LogKind::Crew, group).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            crew.push(&bytes(&entries[0], "entry"), None).err(),
            Some(Error::CrewLog)
        );
    }
}
