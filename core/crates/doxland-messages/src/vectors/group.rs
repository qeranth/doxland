use serde_json::{Value, json};
use vodozemac::megolm::{GroupSession, GroupSessionPickle, InboundGroupSession, SessionConfig};
use zeroize::Zeroizing;

use super::{Person, hex, person, pinned, synth, synth_id, synth_nonce};
use crate::bytes::{Id, KEY_LEN, t_g};
use crate::crew::{Action, ENTRY_LEN, LogEntry, LogKind, PinnedKeys, Role};
use crate::error::Error;
use crate::group::copy::{
    COPY_HEADER_LEN, Invitation, KeyShare, PART_SESSION, PART_STATE_KEY, StateKey, build_copy,
    pad_control,
};
use crate::group::epoch::EpochRecord;
use crate::group::history::GroupHistory;
use crate::group::message::{GroupRecord, GroupRecordKind, MessageEnvelope};
use crate::group::report::{GroupDelivery, commitment, report_tag};
use crate::group::state::{SignedState, StateContent, seal_state_with};
use crate::group::{self, Family, encode_members, members_digest, state_key};
use crate::history::CrewHistory;
use crate::photos::{Entropy, PhotoDraft};
use crate::record::{FK_LEN, PhotoEntry, PhotoSet, Record, RecordKind, VariantEntry, pad};
use crate::store::STORES;

pub(crate) const STORE_NAMES_R8: [&str; 6] = [
    "deferred",
    "groups",
    "group_sessions",
    "group_outbound",
    "group_pending",
    "group_messages",
];
pub(crate) const LABELS: [&str; 7] = [
    "log",
    "epoch",
    "members",
    "kid",
    "state",
    "frank",
    "report-tag",
];
const MINUTE_BASE: u32 = 29_900_000;

pub(crate) struct Synth {
    label: &'static str,
    counter: u32,
}

impl Synth {
    pub(crate) fn new(label: &'static str) -> Synth {
        Synth { label, counter: 0 }
    }

    fn next(&mut self) -> [u8; 32] {
        self.counter += 1;
        synth(&format!("{} {}", self.label, self.counter))
    }
}

impl Entropy for Synth {
    fn att_id(&mut self) -> crate::Result<[u8; 16]> {
        let mut out = [0u8; 16];
        out.copy_from_slice(&self.next()[..16]);
        Ok(out)
    }

    fn variant(&mut self) -> crate::Result<doxland_e2e::photo::PhotoRandom> {
        let salt = self.next();
        let mut nonce_prefix = [0u8; 7];
        nonce_prefix.copy_from_slice(&self.next()[..7]);
        Ok(doxland_e2e::photo::PhotoRandom {
            att_salt: salt,
            nonce_prefix,
        })
    }

    fn fill(&mut self, out: &mut [u8]) -> crate::Result<()> {
        for chunk in out.chunks_mut(32) {
            let block = self.next();
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
}

pub(crate) fn image(label: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut counter = 0u32;
    while out.len() < len {
        counter += 1;
        out.extend_from_slice(&synth(&format!("{label} image {counter}")));
    }
    out.truncate(len);
    out
}

pub fn megolm_session(label: &str) -> Result<GroupSession, Error> {
    let mut ratchet = Vec::with_capacity(128);
    for part in 0..4 {
        ratchet.extend_from_slice(&synth(&format!("{label} ratchet {part}")));
    }
    let pickle = json!({
        "ratchet": {"inner": ratchet, "counter": 0},
        "signing_key": {"Normal": synth(&format!("{label} signing seed")).to_vec()},
        "config": {"version": "V1"},
    });
    serde_json::from_value::<GroupSessionPickle>(pickle)
        .map(GroupSession::from_pickle)
        .map_err(|_| Error::GroupKey)
}

pub(crate) fn photo_draft() -> Result<(PhotoDraft<Synth>, Vec<Value>), Error> {
    let root = doxland_e2e::photo::PhotoRoot::new(synth("message photo root"))
        .map_err(|_| Error::Random)?;
    let mut draft = PhotoDraft::with_parts(root, Synth::new("message photo entropy"));
    let mut envelopes = Vec::new();
    for (index, alt) in ["a harbour at dusk", "", "two boats"].iter().enumerate() {
        let att_id = draft.add_photo(1, 1_400, 1_050, alt)?;
        for (variant, width, height, len, name) in [
            (1u8, 1_400u16, 1_050u16, 6_000 + index * 512, "display"),
            (0, 320, 240, 1_500 + index * 64, "thumb"),
        ] {
            let image_bytes = image(&format!("photo {index} {name}"), len);
            let sealed = draft.seal_variant(&att_id, variant, width, height, &image_bytes)?;
            envelopes.push(json!({
                "att_id": hex(&sealed.att_id),
                "variant": variant,
                "width": width,
                "height": height,
                "image": hex(&image_bytes),
                "dxp1": hex(&sealed.envelope),
                "envelope_id": hex(&sealed.envelope_id),
            }));
        }
    }
    Ok((draft, envelopes))
}

pub(crate) fn photo_record(draft: &PhotoDraft<Synth>) -> Result<Vec<u8>, Error> {
    let alice = person("alice")?;
    let bob = person("bob")?;
    Ok(Record {
        kind: RecordKind::Photos,
        message_id: synth_id("photo message"),
        from_user: alice.user,
        to_user: bob.user,
        sent_at: 1_793_400_100_000,
        text: Zeroizing::new("pictures from the trip".to_owned()),
        photos: Some(draft.photo_set()?),
    }
    .encode()?
    .to_vec())
}

pub(crate) fn photos_dm() -> Result<Value, Error> {
    let (mut draft, envelopes) = photo_draft()?;
    let padding: Vec<Value> = draft
        .padding()?
        .iter()
        .map(|slot| {
            json!({
                "att_id": hex(&slot.att_id),
                "variant": slot.variant,
                "dxp1": hex(&slot.envelope),
                "envelope_id": hex(&slot.envelope_id),
            })
        })
        .collect();
    let set = draft.photo_set()?;
    let record = photo_record(&draft)?;
    let fk = synth("photo message fk");
    Ok(json!({
        "root": hex(set.root.as_slice()),
        "slots": draft.slots()?,
        "envelopes": envelopes,
        "padding": padding,
        "photo_set": hex(&crate::record::encode_photo_set(&set)?),
        "record": hex(&record),
        "fk": hex(&fk),
        "plaintext": hex(&pad(&fk, &record)?),
        "c_f": hex(&crate::frank::commitment(&fk, &record)?),
    }))
}

pub(crate) struct Scenario {
    pub people: Vec<Person>,
    pub group: Id,
    pub entries: Vec<Vec<u8>>,
    pub log: Vec<Value>,
    pub epochs: Vec<Value>,
    pub epoch_bytes: Vec<(Vec<u8>, Vec<Id>, u64)>,
    pub checkpoint: Vec<u8>,
    pub checkpoint_seq: u64,
}

fn gsk(epoch: u32) -> [u8; KEY_LEN] {
    synth(&format!("group epoch {epoch} state key"))
}

struct Writer<'a> {
    history: &'a mut GroupHistory,
    log: &'a mut Vec<Value>,
    entries: &'a mut Vec<Vec<u8>>,
    minute: u32,
}

impl Writer<'_> {
    fn push(
        &mut self,
        actor: &Person,
        action: Action,
        subject: &Person,
        keys: Option<PinnedKeys>,
        role: Role,
    ) -> Result<(), Error> {
        self.minute += 1;
        let state = self.history.log().state();
        let kind = state.kind;
        let entry = LogEntry {
            crew: state.crew,
            seq: state.next_seq,
            prev: state.head,
            minute: self.minute,
            actor: actor.user,
            action,
            subject: subject.user,
            keys,
            role,
        }
        .sign_as(kind, &actor.secrets)?;
        self.history.push_entry(&entry, None)?;
        self.log.push(json!({
            "action": action.byte(),
            "actor": actor.name,
            "subject": subject.name,
            "entry": hex(&entry),
            "hash": hex(&kind.hash(&entry)),
        }));
        self.entries.push(entry.to_vec());
        Ok(())
    }
}

fn sorted(people: &[&Person]) -> Vec<Id> {
    let mut ids: Vec<Id> = people.iter().map(|person| person.user).collect();
    ids.sort_unstable();
    ids
}

#[allow(clippy::too_many_lines)]
pub(crate) fn scenario() -> Result<Scenario, Error> {
    let people = vec![
        person("gul")?,
        person("hal")?,
        person("ivy")?,
        person("jon")?,
    ];
    let group = synth_id("group");
    let mut history = GroupHistory::new(Family::Group, group, group)?;
    let mut log = Vec::new();
    let mut entries = Vec::new();
    let mut epochs = Vec::new();
    let mut epoch_bytes = Vec::new();
    let (gul, hal, ivy, jon) = (&people[0], &people[1], &people[2], &people[3]);
    let mut writer = Writer {
        history: &mut history,
        log: &mut log,
        entries: &mut entries,
        minute: MINUTE_BASE,
    };
    writer.push(gul, Action::Create, gul, Some(pinned(gul, 1)), Role::Owner)?;
    for member in [hal, ivy, jon] {
        writer.push(
            gul,
            Action::Add,
            member,
            Some(pinned(member, 1)),
            Role::Member,
        )?;
    }
    let plan: [(u32, &Person, Vec<Id>); 4] = [
        (1, gul, sorted(&[gul, hal, ivy, jon])),
        (2, ivy, sorted(&[gul, hal, ivy])),
        (3, gul, sorted(&[gul, ivy])),
        (4, ivy, sorted(&[ivy])),
    ];
    let add_epoch = |history: &mut GroupHistory,
                     epochs: &mut Vec<Value>,
                     epoch_bytes: &mut Vec<(Vec<u8>, Vec<Id>, u64)>,
                     (epoch, rotator, members): &(u32, &Person, Vec<Id>),
                     minute: u32|
     -> Result<(), Error> {
        let log_seq = history.log().head_seq()?;
        let key = gsk(*epoch);
        let kid = group::key_id(&key, &group, *epoch)?;
        let record = EpochRecord {
            group,
            family: Family::Group,
            epoch: *epoch,
            kid,
            log_seq,
            members_digest: members_digest(&group, *epoch, members)?,
            rotator: rotator.user,
            minute,
        }
        .sign(&rotator.secrets)?;
        history.push_epoch(&record, members)?;
        epochs.push(json!({
            "epoch": epoch,
            "gsk": hex(&key),
            "kid": hex(&kid),
            "kid_info": hex(&[t_g("kid"), epoch.to_be_bytes().to_vec()].concat()),
            "state_key": hex(state_key(&key, &group, *epoch)?.as_slice()),
            "log_seq": log_seq,
            "rotator": rotator.name,
            "minute": minute,
            "members": hex(&encode_members(members)?),
            "members_digest": hex(&members_digest(&group, *epoch, members)?),
            "record": hex(&record),
        }));
        epoch_bytes.push((record.to_vec(), members.clone(), log_seq));
        Ok(())
    };
    add_epoch(
        writer.history,
        &mut epochs,
        &mut epoch_bytes,
        &plan[0],
        MINUTE_BASE + 10,
    )?;
    writer.push(gul, Action::Role, ivy, None, Role::Admin)?;
    writer.push(ivy, Action::Remove, jon, None, Role::None)?;
    add_epoch(
        writer.history,
        &mut epochs,
        &mut epoch_bytes,
        &plan[1],
        MINUTE_BASE + 20,
    )?;
    writer.push(hal, Action::Remove, hal, None, Role::None)?;
    add_epoch(
        writer.history,
        &mut epochs,
        &mut epoch_bytes,
        &plan[2],
        MINUTE_BASE + 30,
    )?;
    writer.push(ivy, Action::Succeed, gul, None, Role::Owner)?;
    add_epoch(
        writer.history,
        &mut epochs,
        &mut epoch_bytes,
        &plan[3],
        MINUTE_BASE + 40,
    )?;
    let checkpoint_seq = writer.history.log().head_seq()?;
    let checkpoint = writer.history.checkpoint()?;
    writer.push(ivy, Action::Delete, ivy, None, Role::None)?;
    Ok(Scenario {
        people,
        group,
        entries,
        log,
        epochs,
        epoch_bytes,
        checkpoint,
        checkpoint_seq,
    })
}

fn crew_succession() -> Result<Value, Error> {
    let owner = person("kai")?;
    let lia = person("lia")?;
    let mo = person("mo")?;
    let crew = synth_id("chat crew");
    let chat = synth_id("crew chat");
    let mut log = Vec::new();
    let mut entries = Vec::new();
    let mut history = GroupHistory::new(Family::Crew, chat, crew)?;
    let mut writer = Writer {
        history: &mut history,
        log: &mut log,
        entries: &mut entries,
        minute: MINUTE_BASE + 100,
    };
    writer.push(
        &owner,
        Action::Create,
        &owner,
        Some(pinned(&owner, 1)),
        Role::Owner,
    )?;
    writer.push(
        &owner,
        Action::Add,
        &lia,
        Some(pinned(&lia, 1)),
        Role::Member,
    )?;
    writer.push(&owner, Action::Add, &mo, Some(pinned(&mo, 1)), Role::Member)?;
    writer.push(&owner, Action::Role, &mo, None, Role::Admin)?;
    writer.push(&mo, Action::Succeed, &owner, None, Role::Owner)?;
    let members = sorted(&[&lia, &mo]);
    let log_seq = history.log().head_seq()?;
    let record = EpochRecord {
        group: chat,
        family: Family::Crew,
        epoch: 1,
        kid: [0; 16],
        log_seq,
        members_digest: members_digest(&chat, 1, &members)?,
        rotator: lia.user,
        minute: MINUTE_BASE + 200,
    }
    .sign(&lia.secrets)?;
    history.push_epoch(&record, &members)?;
    Ok(json!({
        "crew": hex(&crew),
        "chat": hex(&chat),
        "people": [
            {"name": owner.name, "user": hex(&owner.user)},
            {"name": lia.name, "user": hex(&lia.user)},
            {"name": mo.name, "user": hex(&mo.user)},
        ],
        "log": log,
        "successor_before": "mo",
        "chat_epoch": {
            "members": hex(&encode_members(&members)?),
            "record": hex(&record),
            "log_seq": log_seq,
        },
        "checkpoint": hex(&history.checkpoint()?),
    }))
}

pub(crate) fn group_log(scenario: &Scenario) -> Result<Value, Error> {
    let people: Vec<Value> = scenario
        .people
        .iter()
        .map(|item| {
            json!({
                "name": item.name,
                "user": hex(&item.user),
                "aik": hex(&item.secrets.aik()),
                "aek": hex(&item.secrets.aek()),
                "plaintext": hex(item.secrets.plaintext().as_slice()),
            })
        })
        .collect();
    Ok(json!({
        "group": hex(&scenario.group),
        "people": people,
        "log": scenario.log,
        "checkpoint_seq": scenario.checkpoint_seq,
        "checkpoint": hex(&scenario.checkpoint),
        "crew_succession": crew_succession()?,
    }))
}

pub(crate) fn avatar() -> PhotoSet {
    PhotoSet {
        root: Zeroizing::new(synth("avatar root")),
        entries: vec![PhotoEntry {
            att_id: synth_id("avatar att_id"),
            content_type: 2,
            width: 640,
            height: 640,
            variants: vec![
                VariantEntry {
                    variant: 0,
                    width: 320,
                    height: 320,
                    body_len: 16_384,
                    envelope_id: synth("avatar thumb id"),
                },
                VariantEntry {
                    variant: 1,
                    width: 640,
                    height: 640,
                    body_len: 65_536,
                    envelope_id: synth("avatar display id"),
                },
            ],
            alt: String::new(),
        }],
    }
}

pub(crate) fn states(scenario: &Scenario) -> Result<Vec<(SignedState, u32, Vec<u8>)>, Error> {
    let gul = &scenario.people[0];
    let ivy = &scenario.people[2];
    let first = SignedState::sign(
        StateContent {
            group: scenario.group,
            state_version: 1,
            log_seq: 3,
            editor: gul.user,
            name: Zeroizing::new("harbour club".to_owned()),
            topic: Zeroizing::new(String::new()),
            avatar: None,
        },
        &gul.secrets,
    )?;
    let second = SignedState::sign(
        StateContent {
            group: scenario.group,
            state_version: 2,
            log_seq: 4,
            editor: ivy.user,
            name: Zeroizing::new("harbour club".to_owned()),
            topic: Zeroizing::new("boats\nand tides".to_owned()),
            avatar: Some(avatar()),
        },
        &ivy.secrets,
    )?;
    let mut out = Vec::new();
    for (state, epoch) in [(first, 1u32), (second.clone(), 2), (second, 3)] {
        let nonce = synth_nonce(&format!(
            "state {} epoch {epoch}",
            state.content.state_version
        ));
        let sealed = seal_state_with(&gsk(epoch), epoch, &state, nonce)?;
        out.push((state, epoch, sealed.to_vec()));
    }
    Ok(out)
}

pub(crate) fn group_state(scenario: &Scenario) -> Result<Value, Error> {
    let mut cases = Vec::new();
    for (state, epoch, sealed) in states(scenario)? {
        cases.push(json!({
            "epoch": epoch,
            "state_version": state.content.state_version,
            "editor": hex(&state.content.editor),
            "name": state.content.name.as_str(),
            "topic": state.content.topic.as_str(),
            "avatar": match &state.content.avatar {
                Some(set) => Value::String(hex(&crate::record::encode_photo_set(set)?)),
                None => Value::Null,
            },
            "content": hex(state.content_bytes()),
            "content_sig": hex(&state.signature),
            "state_key": hex(state_key(&gsk(epoch), &scenario.group, epoch)?.as_slice()),
            "nonce": hex(&sealed[29..41]),
            "aad": hex(&sealed[..29]),
            "plaintext": hex(crate::group::state::state_plaintext(&state)?.as_slice()),
            "dxgs": hex(&sealed),
        }));
    }
    Ok(Value::Array(cases))
}

pub(crate) fn share(
    scenario: &Scenario,
    parts: u8,
    session: Option<&GroupSession>,
) -> Result<KeyShare, Error> {
    let epoch = 2;
    let key = gsk(epoch);
    Ok(KeyShare {
        group: scenario.group,
        family: Family::Group,
        epoch,
        from_user: scenario.people[2].user,
        to_user: scenario.people[1].user,
        state_key: (parts & PART_STATE_KEY != 0)
            .then(|| -> Result<StateKey, Error> {
                Ok(StateKey {
                    kid: group::key_id(&key, &scenario.group, epoch)?,
                    gsk: Zeroizing::new(key),
                })
            })
            .transpose()?,
        session_key: match (parts & PART_SESSION != 0, session) {
            (true, Some(session)) => Some(Zeroizing::new(session.session_key().to_bytes())),
            (true, None) => return Err(Error::GroupKey),
            (false, _) => None,
        },
    })
}

pub(crate) fn invitation(scenario: &Scenario) -> Result<Vec<u8>, Error> {
    let (state, _, _) = states(scenario)?
        .into_iter()
        .next()
        .ok_or(Error::GroupState)?;
    Ok(Invitation {
        group: scenario.group,
        inviter: scenario.people[0].user,
        to_user: person("nia")?.user,
        state,
    }
    .encode()?
    .to_vec())
}

pub(crate) fn group_control(scenario: &Scenario) -> Result<Value, Error> {
    let session = megolm_session("ivy sender")?;
    let mut cases = Vec::new();
    for parts in [PART_STATE_KEY, PART_SESSION, PART_STATE_KEY | PART_SESSION] {
        let record = share(scenario, parts, Some(&session))?.encode()?;
        cases.push(json!({
            "kind": "key_share",
            "parts": parts,
            "record": hex(&record),
            "plaintext": hex(&pad_control(&record)?),
        }));
    }
    let invite = invitation(scenario)?;
    cases.push(json!({
        "kind": "invitation",
        "record": hex(&invite),
        "plaintext": hex(&pad_control(&invite)?),
    }));
    let mut framing = Vec::new();
    for (kind, label) in [
        (crate::envelope::OlmType::PreKey, "pre-key"),
        (crate::envelope::OlmType::Normal, "normal"),
    ] {
        let olm = synth(&format!("{label} group olm placeholder")).repeat(2);
        let device = synth_id("ivy device 1");
        framing.push(json!({
            "olm_type": kind.byte(),
            "sender_device": hex(&device),
            "group": hex(&scenario.group),
            "olm": hex(&olm),
            "dxgk": hex(&build_copy(kind, &device, &scenario.group, &olm)?),
        }));
    }
    let mut sender_shares = Vec::new();
    for (label, sender, epoch) in [
        ("gul sender", &scenario.people[0], 1u32),
        ("ivy sender", &scenario.people[2], 2),
    ] {
        let session = megolm_session(label)?;
        let record = KeyShare {
            group: scenario.group,
            family: Family::Group,
            epoch,
            from_user: sender.user,
            to_user: scenario.people[1].user,
            state_key: None,
            session_key: Some(Zeroizing::new(session.session_key().to_bytes())),
        }
        .encode()?;
        sender_shares.push(json!({
            "label": label,
            "sender": sender.name,
            "plaintext": hex(&pad_control(&record)?),
        }));
    }
    Ok(json!({
        "nia": hex(&person("nia")?.user),
        "records": cases,
        "sender_shares": sender_shares,
        "framing": framing,
        "header_len": COPY_HEADER_LEN,
    }))
}

pub(crate) fn group_record(
    kind: GroupRecordKind,
    sender: &Person,
    group_id: &Id,
    epoch: u32,
    index: u32,
    text: &str,
    photos: Option<PhotoSet>,
) -> Result<Vec<u8>, Error> {
    Ok(GroupRecord {
        kind,
        message_id: synth_id(&format!("group message {} {index}", sender.name)),
        from_user: sender.user,
        group: *group_id,
        epoch,
        sent_at: 1_793_500_000_000 + u64::from(index),
        text: Zeroizing::new(text.to_owned()),
        photos,
    }
    .encode()?
    .to_vec())
}

fn session_id(session: &GroupSession) -> Result<[u8; KEY_LEN], Error> {
    let key = Zeroizing::new(session.session_key().to_bytes());
    key.get(133..165)
        .and_then(|slice| <[u8; KEY_LEN]>::try_from(slice).ok())
        .ok_or(Error::GroupKey)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn megolm(scenario: &Scenario) -> Result<Value, Error> {
    let k_frank = synth("k_frank");
    let (draft, _) = photo_draft()?;
    let mut sessions = Vec::new();
    for (label, sender, epoch, device_label) in [
        ("gul sender", &scenario.people[0], 1u32, "gul device 1"),
        ("ivy sender", &scenario.people[2], 2, "ivy device 1"),
    ] {
        let mut session = megolm_session(label)?;
        let id = session_id(&session)?;
        let device = synth_id(device_label);
        let session_key = session.session_key().to_bytes();
        let mut messages = Vec::new();
        let texts: Vec<(u32, GroupRecordKind, String, Option<PhotoSet>)> = vec![
            (0, GroupRecordKind::Text, "a".repeat(157), None),
            (1, GroupRecordKind::Text, "b".repeat(158), None),
            (
                2,
                GroupRecordKind::Text,
                "merhaba \u{15f}ehir \u{2014} \u{645}\u{631}\u{62d}\u{628}\u{627}".to_owned(),
                None,
            ),
            (
                3,
                GroupRecordKind::Photos,
                "see these".to_owned(),
                Some(draft.photo_set()?),
            ),
            (120, GroupRecordKind::Text, "much later".to_owned(), None),
        ];
        for (index, kind, text, photos) in texts {
            while session.message_index() < index {
                let filler = pad(
                    &[0x11; FK_LEN],
                    &group_record(
                        GroupRecordKind::Text,
                        sender,
                        &scenario.group,
                        epoch,
                        session.message_index(),
                        "filler",
                        None,
                    )?,
                )?;
                session.encrypt(filler.as_slice());
            }
            let record = group_record(kind, sender, &scenario.group, epoch, index, &text, photos)?;
            let fk = synth(&format!("{label} fk {index}"));
            let plaintext = pad(&fk, &record)?;
            let megolm = session.encrypt(plaintext.as_slice()).to_bytes();
            let dxgm = MessageEnvelope {
                group: scenario.group,
                family: Family::Group,
                epoch,
                sender_device: device,
                session_id: id,
                megolm: &megolm,
            }
            .encode()?;
            let c_f = commitment(&fk, &record)?;
            let delivery = GroupDelivery {
                sender_user: sender.user,
                sender_device: device,
                group: scenario.group,
                family: Family::Group,
                epoch,
                seq: u64::from(index) + 10,
                minute: 1_793_500_020 + u64::from(index) * 60,
            };
            messages.push(json!({
                "index": index,
                "kind": kind.byte(),
                "record": hex(&record),
                "fk": hex(&fk),
                "plaintext": hex(&plaintext),
                "megolm": hex(&megolm),
                "dxgm": hex(&dxgm),
                "c_f": hex(&c_f),
                "seq": delivery.seq,
                "minute": delivery.minute,
                "rt": hex(&report_tag(&k_frank, &c_f, &delivery)?),
            }));
        }
        let key =
            vodozemac::megolm::SessionKey::from_bytes(&session_key).map_err(|_| Error::GroupKey)?;
        let mut inbound = InboundGroupSession::new(&key, SessionConfig::version_1());
        let export = inbound.export_at(2).ok_or(Error::GroupKey)?.to_bytes();
        let mut ratchet = Vec::with_capacity(128);
        for part in 0..4 {
            ratchet.extend_from_slice(&synth(&format!("{label} ratchet {part}")));
        }
        sessions.push(json!({
            "label": label,
            "sender": sender.name,
            "sender_user": hex(&sender.user),
            "sender_device": hex(&device),
            "epoch": epoch,
            "ratchet": hex(&ratchet),
            "signing_seed": hex(&synth(&format!("{label} signing seed"))),
            "session_id": hex(&id),
            "session_key": hex(&session_key),
            "export_at_2": hex(&export),
            "messages": messages,
        }));
    }
    Ok(json!({
        "group": hex(&scenario.group),
        "k_frank": hex(&k_frank),
        "sessions": sessions,
    }))
}

pub(crate) fn labels() -> Value {
    let labels: Vec<Value> = LABELS
        .iter()
        .map(|name| json!({"name": name, "label": hex(&t_g(name))}))
        .collect();
    let stores: Vec<&str> = STORES
        .iter()
        .copied()
        .filter(|store| STORE_NAMES_R8.contains(store))
        .collect();
    json!({"t_g": labels, "stores": stores})
}

fn flipped(bytes: &[u8], index: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    if let Some(byte) = out.get_mut(index) {
        *byte ^= 0x01;
    }
    out
}

#[allow(clippy::too_many_lines)]
pub(crate) fn negatives(scenario: &Scenario) -> Result<Vec<Value>, Error> {
    let mut cases = Vec::new();
    let entry = |seq: usize| scenario.entries.get(seq).cloned().unwrap_or_default();
    for (name, index) in [
        ("dxgl magic", 0usize),
        ("dxgl version", 4),
        ("dxgl group", 5),
        ("dxgl seq", 28),
        ("dxgl prev", 29),
        ("dxgl minute", 64),
        ("dxgl actor", 65),
        ("dxgl action", 81),
        ("dxgl subject", 82),
        ("dxgl subject aik", 98),
        ("dxgl role", 166),
        ("dxgl signature", 200),
    ] {
        cases.push(json!({"format": "dxgl", "name": name, "at": 4, "input": hex(&flipped(&entry(4), index)), "code": Error::GroupLog.code()}));
    }
    cases.push(json!({"format": "dxgl", "name": "dxgl truncated", "at": 4, "input": hex(&entry(4)[..ENTRY_LEN - 1]), "code": Error::GroupLog.code()}));
    let mut extended = entry(4);
    extended.push(0);
    cases.push(json!({"format": "dxgl", "name": "dxgl extended", "at": 4, "input": hex(&extended), "code": Error::GroupLog.code()}));
    cases.push(json!({"format": "dxgl", "name": "dxgl replayed", "at": 5, "input": hex(&entry(4)), "code": Error::GroupLog.code()}));
    let gul = &scenario.people[0];
    let hal = &scenario.people[1];
    let ivy = &scenario.people[2];
    let succession_by = |actor: &Person| -> Result<Vec<u8>, Error> {
        let mut replay = CrewHistory::with_kind(LogKind::Group, scenario.group)?;
        for bytes in scenario.entries.iter().take(8) {
            replay.push(bytes, None)?;
        }
        let state = replay.state();
        Ok(LogEntry {
            crew: scenario.group,
            seq: 8,
            prev: state.head,
            minute: MINUTE_BASE + 50,
            actor: actor.user,
            action: Action::Succeed,
            subject: ivy.user,
            keys: None,
            role: Role::Owner,
        }
        .sign_as(LogKind::Group, &actor.secrets)?
        .to_vec())
    };
    let wrong_successor = {
        let mut replay = CrewHistory::with_kind(LogKind::Group, scenario.group)?;
        for bytes in scenario.entries.iter().take(6) {
            replay.push(bytes, None)?;
        }
        LogEntry {
            crew: scenario.group,
            seq: 6,
            prev: replay.state().head,
            minute: MINUTE_BASE + 50,
            actor: hal.user,
            action: Action::Succeed,
            subject: gul.user,
            keys: None,
            role: Role::Owner,
        }
        .sign_as(LogKind::Group, &hal.secrets)?
        .to_vec()
    };
    cases.push(json!({"format": "dxgl", "name": "succession by the wrong successor", "at": 6, "input": hex(&wrong_successor), "code": Error::GroupLog.code()}));
    cases.push(json!({"format": "dxgl", "name": "succession by an account outside the log", "at": 8, "input": hex(&succession_by(gul)?), "code": Error::GroupLog.code()}));
    let mut as_crew = entry(1);
    as_crew[..4].copy_from_slice(b"DXCL");
    cases.push(json!({"format": "dxgl", "name": "crew entry offered as a group entry", "at": 1, "input": hex(&as_crew), "code": Error::GroupLog.code()}));
    cases.push(json!({"format": "dxcl", "name": "group entry offered as a crew entry", "at": 0, "input": hex(&entry(0)), "code": Error::CrewLog.code()}));
    let (record, members, _) = scenario.epoch_bytes.get(1).cloned().unwrap_or_default();
    for (name, index) in [
        ("dxge magic", 0usize),
        ("dxge group", 5),
        ("dxge family", 21),
        ("dxge epoch", 25),
        ("dxge kid", 26),
        ("dxge log_seq", 49),
        ("dxge digest", 50),
        ("dxge rotator", 82),
        ("dxge minute", 98),
        ("dxge signature", 120),
    ] {
        cases.push(json!({"format": "dxge", "name": name, "epoch_index": 1, "input": hex(&flipped(&record, index)), "members": hex(&encode_members(&members)?), "code": Error::GroupEpoch.code()}));
    }
    let short: Vec<Id> = members.iter().copied().take(2).collect();
    cases.push(json!({"format": "dxge", "name": "dxge member list that differs", "epoch_index": 1, "input": hex(&record), "members": hex(&encode_members(&short)?), "code": Error::GroupEpoch.code()}));
    cases.push(json!({"format": "dxge", "name": "dxge truncated", "epoch_index": 1, "input": hex(&record[..record.len() - 1]), "members": hex(&encode_members(&members)?), "code": Error::GroupEpoch.code()}));
    let states = states(scenario)?;
    let (_, _, second) = states.get(1).cloned().ok_or(Error::GroupState)?;
    for (name, index) in [
        ("dxgs magic", 0usize),
        ("dxgs group", 5),
        ("dxgs epoch", 24),
        ("dxgs version", 28),
        ("dxgs nonce", 29),
        ("dxgs ciphertext", 500),
        ("dxgs tag", 2_104),
    ] {
        cases.push(json!({"format": "dxgs", "name": name, "epoch": 2, "highest": 0, "input": hex(&flipped(&second, index)), "code": Error::GroupState.code()}));
    }
    cases.push(json!({"format": "dxgs", "name": "dxgs moved to another epoch", "epoch": 3, "highest": 0, "input": hex(&second), "code": Error::GroupState.code()}));
    cases.push(json!({"format": "dxgs", "name": "dxgs rolled back", "epoch": 2, "highest": 3, "input": hex(&second), "code": Error::GroupState.code()}));
    let by_member = SignedState::sign(
        StateContent {
            group: scenario.group,
            state_version: 3,
            log_seq: 4,
            editor: hal.user,
            name: Zeroizing::new("taken over".to_owned()),
            topic: Zeroizing::new(String::new()),
            avatar: None,
        },
        &hal.secrets,
    )?;
    let sealed = seal_state_with(&gsk(2), 2, &by_member, synth_nonce("state by member"))?;
    cases.push(json!({"format": "dxgs", "name": "state signed by a member without the role", "epoch": 2, "highest": 0, "input": hex(&sealed), "code": Error::GroupState.code()}));
    let other_group = SignedState::sign(
        StateContent {
            group: synth_id("another group"),
            state_version: 4,
            log_seq: 4,
            editor: ivy.user,
            name: Zeroizing::new("elsewhere".to_owned()),
            topic: Zeroizing::new(String::new()),
            avatar: None,
        },
        &ivy.secrets,
    )?;
    let moved = seal_state_with(&gsk(2), 2, &other_group, synth_nonce("state moved"))?;
    cases.push(json!({"format": "dxgs", "name": "state moved to another group", "epoch": 2, "highest": 0, "input": hex(&moved), "code": Error::GroupState.code()}));
    let framing = build_copy(
        crate::envelope::OlmType::Normal,
        &synth_id("ivy device 1"),
        &scenario.group,
        &synth("negative olm").repeat(2),
    )?;
    for (name, index, value) in [
        ("dxgk magic", 0usize, b'X'),
        ("dxgk version", 4, 2),
        ("dxgk type", 5, 2),
    ] {
        let mut bad = framing.clone();
        bad[index] = value;
        cases.push(json!({"format": "dxgk", "name": name, "input": hex(&bad), "code": Error::GroupHeader.code()}));
    }
    cases.push(json!({"format": "dxgk", "name": "dxgk truncated", "input": hex(&framing[..framing.len() - 1]), "code": Error::GroupHeader.code()}));
    let mut dxdm_as_dxgk = framing.clone();
    dxdm_as_dxgk[..4].copy_from_slice(b"DXDM");
    cases.push(json!({"format": "dxgk", "name": "dxdm framing offered as dxgk", "input": hex(&dxdm_as_dxgk), "code": Error::GroupHeader.code()}));
    let session = megolm_session("ivy sender")?;
    for (name, epoch, from, listed, code) in [
        (
            "key share from a device outside the roster",
            2u32,
            2usize,
            false,
            Error::GroupKey,
        ),
        ("key share for another epoch", 5, 2, true, Error::GroupKey),
        (
            "key share from a non-member of the epoch",
            2,
            3,
            true,
            Error::GroupKey,
        ),
    ] {
        let mut item = share(scenario, PART_SESSION, Some(&session))?;
        item.epoch = epoch;
        item.from_user = scenario.people[from].user;
        cases.push(json!({"format": "key_share", "name": name, "input": hex(&pad_control(&item.encode()?)?), "listed": listed, "me": hex(&hal.user), "epoch_index": 1, "code": code.code()}));
    }
    let genuine = share(scenario, PART_SESSION, Some(&session))?;
    cases.push(json!({"format": "key_share", "name": "genuine key share", "input": hex(&pad_control(&genuine.encode()?)?), "listed": true, "me": hex(&hal.user), "epoch_index": 1, "code": "ok"}));
    let mut other_target = share(scenario, PART_SESSION, Some(&session))?;
    other_target.to_user = gul.user;
    cases.push(json!({"format": "key_share", "name": "key share for another account", "input": hex(&pad_control(&other_target.encode()?)?), "listed": true, "me": hex(&hal.user), "epoch_index": 1, "code": Error::GroupKey.code()}));
    let mut other_group_share = share(scenario, PART_SESSION, Some(&session))?;
    other_group_share.group = synth_id("another group");
    cases.push(json!({"format": "key_share", "name": "key share for another group", "input": hex(&pad_control(&other_group_share.encode()?)?), "listed": true, "me": hex(&hal.user), "epoch_index": 1, "code": Error::GroupKey.code()}));
    Ok(cases)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn megolm_negatives(scenario: &Scenario, megolm: &Value) -> Result<Vec<Value>, Error> {
    let mut cases = Vec::new();
    let sessions = megolm["sessions"].as_array().cloned().unwrap_or_default();
    let message = |session: usize, at: usize| -> (Vec<u8>, String) {
        let item = &sessions[session]["messages"][at];
        (
            super::unhex(item["dxgm"].as_str().unwrap_or_default()),
            item["c_f"].as_str().unwrap_or_default().to_owned(),
        )
    };
    let (dxgm, c_f) = message(0, 0);
    let gul = &scenario.people[0];
    let ivy = &scenario.people[2];
    let gul_device = hex(&synth_id("gul device 1"));
    for (name, index, header_code, open_code) in [
        ("dxgm magic", 0usize, Error::GroupHeader, Error::GroupHeader),
        ("dxgm group", 5, Error::GroupHeader, Error::GroupHeader),
        ("dxgm family", 21, Error::GroupHeader, Error::GroupHeader),
        (
            "dxgm sender device",
            26,
            Error::GroupHeader,
            Error::GroupKey,
        ),
        (
            "dxgm session id",
            42,
            Error::GroupHeader,
            Error::GroupHeader,
        ),
        (
            "dxgm megolm version",
            78,
            Error::GroupHeader,
            Error::GroupHeader,
        ),
        ("dxgm ciphertext", 90, Error::GroupHeader, Error::Decrypt),
        (
            "dxgm signature",
            dxgm.len().saturating_sub(1),
            Error::GroupHeader,
            Error::Decrypt,
        ),
    ] {
        let input = hex(&flipped(&dxgm, index));
        if !matches!(index, 5 | 26) {
            cases.push(
                json!({"format": "dxgm", "name": name, "input": input, "code": header_code.code()}),
            );
        }
        cases.push(json!({"format": "megolm_open", "name": format!("{name} opened"), "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 0, "input": input, "c_f": c_f, "code": open_code.code()}));
    }
    cases.push(json!({"format": "dxgm", "name": "dxgm truncated", "input": hex(&dxgm[..dxgm.len().saturating_sub(1)]), "code": Error::GroupHeader.code()}));
    cases.push(json!({"format": "megolm_open", "name": "a lower index after advancing", "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 1, "input": hex(&dxgm), "c_f": c_f, "code": Error::Decrypt.code()}));
    cases.push(json!({"format": "megolm_open", "name": "another member's session passed on under the passer's name", "session": 0, "claim_user": hex(&ivy.user), "claim_device": hex(&synth_id("ivy device 1")), "advance": 0, "input": hex(&dxgm), "c_f": c_f, "code": Error::GroupKey.code()}));
    let (foreign, foreign_c_f) = message(1, 0);
    cases.push(json!({"format": "megolm_open", "name": "a message from an unbound session", "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 0, "input": hex(&foreign), "c_f": foreign_c_f, "code": Error::GroupHeader.code()}));
    cases.push(json!({"format": "megolm_open", "name": "a commitment that differs", "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 0, "input": hex(&dxgm), "c_f": hex(&[0x5A; 32]), "code": Error::GroupFrank.code()}));
    let mut session = megolm_session("gul sender")?;
    let id = session_id(&session)?;
    let fk = synth("gul sender fk other epoch");
    let record = group_record(
        GroupRecordKind::Text,
        gul,
        &scenario.group,
        2,
        0,
        "wrong epoch",
        None,
    )?;
    let megolm_bytes = session.encrypt(pad(&fk, &record)?.as_slice()).to_bytes();
    let other_epoch = MessageEnvelope {
        group: scenario.group,
        family: Family::Group,
        epoch: 1,
        sender_device: synth_id("gul device 1"),
        session_id: id,
        megolm: &megolm_bytes,
    }
    .encode()?;
    cases.push(json!({"format": "megolm_open", "name": "a record naming another epoch", "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 0, "input": hex(&other_epoch), "c_f": hex(&commitment(&fk, &record)?), "code": Error::GroupHeader.code()}));
    let fk = synth("gul sender fk other sender");
    let record = group_record(
        GroupRecordKind::Text,
        ivy,
        &scenario.group,
        1,
        0,
        "not me",
        None,
    )?;
    let mut session = megolm_session("gul sender")?;
    let megolm_bytes = session.encrypt(pad(&fk, &record)?.as_slice()).to_bytes();
    let other_sender = MessageEnvelope {
        group: scenario.group,
        family: Family::Group,
        epoch: 1,
        sender_device: synth_id("gul device 1"),
        session_id: id,
        megolm: &megolm_bytes,
    }
    .encode()?;
    cases.push(json!({"format": "megolm_open", "name": "a record naming another sender", "session": 0, "claim_user": hex(&gul.user), "claim_device": gul_device, "advance": 0, "input": hex(&other_sender), "c_f": hex(&commitment(&fk, &record)?), "code": Error::GroupKey.code()}));
    Ok(cases)
}

pub(crate) fn document(scenario: &Scenario) -> Result<Value, Error> {
    let megolm = megolm(scenario)?;
    let mut negatives = negatives(scenario)?;
    negatives.extend(megolm_negatives(scenario, &megolm)?);
    Ok(json!({
        "photos_dm": photos_dm()?,
        "group_log": group_log(scenario)?,
        "group_epochs": {
            "group": hex(&scenario.group),
            "epochs": scenario.epochs,
            "crew_chat": crew_succession()?["chat_epoch"].clone(),
        },
        "group_state": group_state(scenario)?,
        "group_control": group_control(scenario)?,
        "megolm": megolm,
        "labels": labels(),
        "group_negative": negatives,
    }))
}
