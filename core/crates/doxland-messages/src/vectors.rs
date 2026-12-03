use core::convert::Infallible;
use std::path::{Path, PathBuf};

use rand_core::{TryCryptoRng, TryRng};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::bytes::{Id, KEY_LEN, NONCE_LEN};
use crate::crew::{
    self, Action, EpochRecord, GRANT_LEN, GrantTarget, LogEntry, PasteEntry, PinnedKeys, Role,
    entry_hash,
};
use crate::device::{Device, Session};
use crate::envelope::{OlmType, build_envelope};
use crate::error::Error;
use crate::frank::{self, Delivery};
use crate::history::CrewHistory;
use crate::identity::{self, IdentitySecrets};
use crate::prekey::{PrekeyKind, assemble_prekey, prekey_message};
use crate::record::{self, Record, RecordKind};
use crate::roster::{self, Roster};
use crate::store;
use crate::text::title_record;

pub mod group;

pub const FILE: &str = "messages-v1.json";

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
            out
        })
}

pub fn synth(label: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"doxland messages-v1 vector ");
    hasher.update(label.as_bytes());
    hasher.finalize().into()
}

pub fn synth_id(label: &str) -> Id {
    let mut out = [0u8; 16];
    out.copy_from_slice(&synth(label)[..16]);
    out
}

pub(crate) fn synth_nonce(label: &str) -> [u8; NONCE_LEN] {
    let mut out = [0u8; NONCE_LEN];
    out.copy_from_slice(&synth(label)[..NONCE_LEN]);
    out
}

#[derive(Debug)]
pub struct SeededRng {
    seed: [u8; 32],
    counter: u64,
}

impl SeededRng {
    pub fn new(seed: [u8; 32]) -> SeededRng {
        SeededRng { seed, counter: 0 }
    }

    fn block(&mut self) -> [u8; 32] {
        self.counter += 1;
        let mut hasher = Sha256::new();
        hasher.update(self.seed);
        hasher.update(self.counter.to_be_bytes());
        hasher.finalize().into()
    }
}

impl TryRng for SeededRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let block = self.block();
        Ok(u32::from_be_bytes([block[0], block[1], block[2], block[3]]))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let block = self.block();
        let mut out = [0u8; 8];
        out.copy_from_slice(&block[..8]);
        Ok(u64::from_be_bytes(out))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        for chunk in dst.chunks_mut(32) {
            let block = self.block();
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
}

impl TryCryptoRng for SeededRng {}

pub fn seal_grant_seeded(
    cck: &[u8; KEY_LEN],
    recipient_aek: &[u8; KEY_LEN],
    target: &GrantTarget,
    seed: [u8; 32],
) -> Result<[u8; GRANT_LEN], Error> {
    crew::seal_grant_with(cck, recipient_aek, target, &mut SeededRng::new(seed))
}

#[derive(Debug)]
pub struct Person {
    pub name: &'static str,
    pub user: Id,
    pub secrets: IdentitySecrets,
}

pub fn person(name: &'static str) -> Result<Person, Error> {
    Ok(Person {
        name,
        user: synth_id(&format!("{name} user")),
        secrets: IdentitySecrets::new(
            synth(&format!("{name} aik seed")),
            synth(&format!("{name} aek secret")),
        )?,
    })
}

pub(crate) fn pinned(person: &Person, aik_version: u32) -> PinnedKeys {
    PinnedKeys {
        aik: person.secrets.aik(),
        aek: person.secrets.aek(),
        aik_version,
    }
}

fn identities() -> Result<Value, Error> {
    let mut cases = Vec::new();
    for (name, version) in [("alice", 1), ("bob", 1), ("bob", 2)] {
        let secrets = if version == 1 {
            person(name)?.secrets
        } else {
            IdentitySecrets::new(
                synth(&format!("{name} aik seed {version}")),
                synth(&format!("{name} aek secret {version}")),
            )?
        };
        let user = synth_id(&format!("{name} user"));
        let vk = synth(&format!("{name} vk"));
        let nonce = synth_nonce(&format!("{name} aki1 nonce {version}"));
        let keys = secrets.keys(user, version);
        let sealed = identity::seal_identity_secrets(&vk, user, version, &secrets, nonce)?;
        let statement = secrets.identity(user, version)?;
        cases.push(json!({
            "name": format!("{name} version {version}"),
            "user": hex(&user),
            "aik_version": version,
            "plaintext": hex(secrets.plaintext().as_slice()),
            "vk": hex(&vk),
            "nonce": hex(&nonce),
            "aik_pub": hex(&keys.aik),
            "aek_pub": hex(&keys.aek),
            "info": hex(&identity::identity_info(version)),
            "k_aik": hex(identity::identity_key(&vk, &user, version)?.as_slice()),
            "aad": hex(&identity::identity_aad(&keys)),
            "aki1": hex(&sealed),
            "dxid": hex(&statement),
            "fingerprint": identity::fingerprint(&user, &keys.aik),
        }));
    }
    let alice = person("alice")?;
    let bob = person("bob")?;
    Ok(json!({
        "cases": cases,
        "safety_number": {
            "user_a": hex(&alice.user),
            "aik_a": hex(&alice.secrets.aik()),
            "user_b": hex(&bob.user),
            "aik_b": hex(&bob.secrets.aik()),
            "number": identity::safety_number(
                (&alice.user, &alice.secrets.aik()),
                (&bob.user, &bob.secrets.aik()),
            ),
        },
    }))
}

fn device_secrets(owner: &str, index: u8) -> Result<IdentitySecrets, Error> {
    IdentitySecrets::new(
        synth(&format!("{owner} device {index} signing")),
        synth(&format!("{owner} device {index} unused")),
    )
}

fn rosters() -> Result<Value, Error> {
    let bob = person("bob")?;
    let mut cases = Vec::new();
    for count in 1..=roster::DEVICES_MAX {
        let mut devices = Vec::new();
        for index in 1..=u8::try_from(count).map_err(|_| Error::Roster)? {
            devices.push(roster::Device {
                id: synth_id(&format!("bob device {index}")),
                ik: synth(&format!("bob device {index} ik")),
                sk: device_secrets("bob", index)?.aik(),
                added_day: 20_400 + u32::from(index),
            });
        }
        devices.sort_by_key(|device| device.id);
        let roster = Roster {
            user: bob.user,
            aik_version: 1,
            version: u64::try_from(count).map_err(|_| Error::Roster)?,
            devices,
        };
        cases.push(json!({
            "user": hex(&bob.user),
            "aik": hex(&bob.secrets.aik()),
            "aik_version": 1,
            "version": roster.version,
            "body": hex(&roster.body()?),
            "signed": hex(&roster.sign(&bob.secrets)?),
        }));
    }
    Ok(Value::Array(cases))
}

fn prekeys() -> Result<Value, Error> {
    let bob = person("bob")?;
    let device = synth_id("bob device 1");
    let signer = device_secrets("bob", 1)?;
    let mut cases = Vec::new();
    for (kind, label) in [
        (PrekeyKind::OneTime, "one-time"),
        (PrekeyKind::Fallback, "fallback"),
    ] {
        let key = synth(&format!("bob device 1 {label} key"));
        let signature = signer.sign(&[], &prekey_message(&bob.user, &device, kind, &key));
        cases.push(json!({
            "user": hex(&bob.user),
            "device": hex(&device),
            "sk": hex(&signer.aik()),
            "kind": kind.byte(),
            "key": hex(&key),
            "signed": hex(&assemble_prekey(kind, &key, &signature)?),
        }));
    }
    Ok(Value::Array(cases))
}

fn text_record(index: u8, from: &Person, to: &Person, text: &str) -> Result<Vec<u8>, Error> {
    Ok(Record {
        kind: RecordKind::Text,
        message_id: synth_id(&format!("message {index}")),
        from_user: from.user,
        to_user: to.user,
        sent_at: 1_793_400_000_000 + u64::from(index),
        text: zeroize::Zeroizing::new(text.to_owned()),
        photos: None,
    }
    .encode()?
    .to_vec())
}

fn records() -> Result<Value, Error> {
    let alice = person("alice")?;
    let bob = person("bob")?;
    let mut cases = Vec::new();
    let texts = [
        ("short", "hi bob".to_owned()),
        ("inner 252", "a".repeat(252 - 32 - 59)),
        ("inner 253", "a".repeat(253 - 32 - 59)),
        ("padme step", "b".repeat(1_000)),
        ("longest text", "c".repeat(crate::text::TEXT_MAX_CHARS)),
        (
            "unicode",
            "merhaba \u{15f}u \u{2014} \u{645}\u{631}\u{62d}\u{628}\u{627}".to_owned(),
        ),
    ];
    for (index, (name, text)) in (1u8..).zip(texts) {
        let bytes = text_record(index, &alice, &bob, &text)?;
        let fk = synth(&format!("record {index} fk"));
        let plaintext = record::pad(&fk, &bytes)?;
        cases.push(json!({
            "name": name,
            "kind": RecordKind::Text.byte(),
            "text": text,
            "record": hex(&bytes),
            "fk": hex(&fk),
            "plaintext": hex(&plaintext),
            "c_f": hex(&frank::commitment(&fk, &bytes)?),
        }));
    }
    Ok(Value::Array(cases))
}

fn envelopes() -> Result<Value, Error> {
    let mut cases = Vec::new();
    for (kind, label) in [(OlmType::PreKey, "pre-key"), (OlmType::Normal, "normal")] {
        let olm = synth(&format!("{label} olm placeholder")).repeat(3);
        let device = synth_id("alice device 1");
        cases.push(json!({
            "olm_type": kind.byte(),
            "sender_device": hex(&device),
            "olm": hex(&olm),
            "dxdm": hex(&build_envelope(kind, &device, &olm)?),
        }));
    }
    Ok(Value::Array(cases))
}

fn franking() -> Result<Value, Error> {
    let alice = person("alice")?;
    let bob = person("bob")?;
    let k_frank = synth("k_frank");
    let record = text_record(1, &alice, &bob, "hi bob")?;
    let fk = synth("record 1 fk");
    let c_f = frank::commitment(&fk, &record)?;
    let delivery = Delivery {
        sender_user: alice.user,
        sender_device: synth_id("alice device 1"),
        recipient_user: bob.user,
        recipient_device: synth_id("bob device 1"),
        conversation: synth_id("conversation"),
        seq: 7,
        minute: 1_793_400_060,
    };
    Ok(json!({
        "k_frank": hex(&k_frank),
        "record": hex(&record),
        "fk": hex(&fk),
        "c_f": hex(&c_f),
        "sender_user": hex(&delivery.sender_user),
        "sender_device": hex(&delivery.sender_device),
        "recipient_user": hex(&delivery.recipient_user),
        "recipient_device": hex(&delivery.recipient_device),
        "conversation": hex(&delivery.conversation),
        "seq": delivery.seq,
        "minute": delivery.minute,
        "rt": hex(&frank::report_tag(&k_frank, &c_f, &delivery)?),
    }))
}

struct CrewScript {
    history: CrewHistory,
    entries: Vec<Value>,
    minute: u32,
}

impl CrewScript {
    fn push(
        &mut self,
        actor: &Person,
        action: Action,
        subject: &Person,
        keys: Option<PinnedKeys>,
        role: Role,
        signer: &IdentitySecrets,
    ) -> Result<Vec<u8>, Error> {
        self.minute += 1;
        let entry = LogEntry {
            crew: self.history.state().crew,
            seq: self.history.state().next_seq,
            prev: self.history.state().head,
            minute: self.minute,
            actor: actor.user,
            action,
            subject: subject.user,
            keys,
            role,
        }
        .sign(signer)?;
        self.history.push(&entry, None)?;
        self.entries.push(json!({
            "action": action.byte(),
            "actor": actor.name,
            "subject": subject.name,
            "entry": hex(&entry),
            "hash": hex(&entry_hash(&entry)),
        }));
        Ok(entry.to_vec())
    }
}

#[allow(clippy::too_many_lines)]
fn crews() -> Result<Value, Error> {
    let owner = person("owner")?;
    let ana = person("ana")?;
    let ben = person("ben")?;
    let cem = person("cem")?;
    let crew_id = synth_id("crew");
    let mut script = CrewScript {
        history: CrewHistory::new(crew_id)?,
        entries: Vec::new(),
        minute: 29_890_000,
    };
    script.push(
        &owner,
        Action::Create,
        &owner,
        Some(pinned(&owner, 1)),
        Role::Owner,
        &owner.secrets,
    )?;
    for member in [&ana, &ben, &cem] {
        script.push(
            &owner,
            Action::Add,
            member,
            Some(pinned(member, 1)),
            Role::Member,
            &owner.secrets,
        )?;
    }
    script.push(
        &owner,
        Action::Role,
        &ana,
        None,
        Role::Admin,
        &owner.secrets,
    )?;
    script.push(&ana, Action::Remove, &cem, None, Role::None, &ana.secrets)?;
    script.push(&ben, Action::Remove, &ben, None, Role::None, &ben.secrets)?;
    let checkpoint_seq = script.history.head_seq()?;
    let checkpoint = script.history.checkpoint()?;
    script.push(
        &owner,
        Action::Transfer,
        &ana,
        None,
        Role::Owner,
        &owner.secrets,
    )?;
    let renewed = IdentitySecrets::new(synth("owner aik seed 2"), synth("owner aek secret 2"))?;
    let renewed_keys = PinnedKeys {
        aik: renewed.aik(),
        aek: renewed.aek(),
        aik_version: 2,
    };
    script.push(
        &ana,
        Action::Reaffirm,
        &owner,
        Some(renewed_keys),
        Role::None,
        &ana.secrets,
    )?;
    let mut epochs = Vec::new();
    let mut previous: Option<[u8; KEY_LEN]> = None;
    let mut grants = Vec::new();
    let mut keys = Vec::new();
    let mut entries = Vec::new();
    let root = synth("members-only paste root");
    for (epoch, (rotator, log_seq)) in
        (1u32..).zip([(&owner, 0u64), (&ana, 4), (&ana, 6), (&ana, 8)])
    {
        let cck = synth(&format!("crew epoch {epoch} key"));
        let kid = crew::key_id(&cck, &crew_id, epoch)?;
        let record = EpochRecord {
            crew: crew_id,
            epoch,
            kid,
            log_seq,
            linked: previous.is_some(),
            rotator: rotator.user,
        }
        .sign(&rotator.secrets)?;
        script.history.verify_epoch(&record)?;
        let link = match previous {
            Some(older) => Some(crew::seal_link(
                &cck,
                &older,
                &crew_id,
                epoch,
                synth_nonce(&format!("link {epoch}")),
            )?),
            None => None,
        };
        epochs.push(json!({
            "epoch": epoch,
            "cck": hex(&cck),
            "kid": hex(&kid),
            "log_seq": log_seq,
            "rotator": rotator.name,
            "record": hex(&record),
            "link": link.map(|bytes| hex(&bytes)),
            "link_key_info": hex(&[crate::bytes::t_c("link"), epoch.to_be_bytes().to_vec()].concat()),
        }));
        for (recipient, version) in [(&ana, 1u32), (&owner, if epoch >= 4 { 2 } else { 1 })] {
            let aek = if version == 2 {
                renewed.aek()
            } else {
                recipient.secrets.aek()
            };
            let target = GrantTarget {
                crew: crew_id,
                epoch,
                recipient: recipient.user,
                recipient_aik_version: version,
                kid,
            };
            let seed = synth(&format!("grant {epoch} {}", recipient.name));
            let grant = seal_grant_seeded(&cck, &aek, &target, seed)?;
            grants.push(json!({
                "epoch": epoch,
                "recipient": recipient.name,
                "recipient_user": hex(&recipient.user),
                "recipient_aek": hex(&aek),
                "recipient_aik_version": version,
                "seed": hex(&seed),
                "grant": hex(&grant),
            }));
            let vk = synth(&format!("{} vk", recipient.name));
            let nonce = synth_nonce(&format!("akc1 {epoch} {}", recipient.name));
            keys.push(json!({
                "epoch": epoch,
                "user": hex(&recipient.user),
                "vk": hex(&vk),
                "nonce": hex(&nonce),
                "info": hex(&crew::crew_key_info(&crew_id, epoch)),
                "k_ck": hex(crew::crew_key_key(&vk, &recipient.user, &crew_id, epoch)?.as_slice()),
                "aad": hex(&crew::crew_key_aad(&recipient.user, &crew_id, epoch, &kid)),
                "akc1": hex(&crew::seal_crew_key(&vk, &recipient.user, &crew_id, epoch, &cck, nonce)?),
            }));
        }
        let paste_key = synth(&format!("members-only paste key {epoch}"));
        let entry = PasteEntry {
            key: zeroize::Zeroizing::new(paste_key),
            revision: epoch - 1,
            title: zeroize::Zeroizing::new(format!("crew notes {epoch}")),
        };
        let nonce = synth_nonce(&format!("cpe1 {epoch}"));
        entries.push(json!({
            "epoch": epoch,
            "root": hex(&root),
            "key": hex(&paste_key),
            "revision": entry.revision,
            "title": entry.title.as_str(),
            "title_record": hex(title_record(&entry.title)?.as_slice()),
            "info": hex(&crew::paste_entry_info(&root, epoch)),
            "aad": hex(&crew::paste_entry_aad(&crew_id, &root, epoch)),
            "record": hex(crew::encode_paste_record(&entry)?.as_slice()),
            "nonce": hex(&nonce),
            "cpe1": hex(&crew::seal_paste_entry(&cck, &crew_id, &root, epoch, &entry, nonce)?),
        }));
        previous = Some(cck);
    }
    script.push(&ana, Action::Delete, &ana, None, Role::None, &ana.secrets)?;
    let people: Vec<Value> = [&owner, &ana, &ben, &cem]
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
        "crew": hex(&crew_id),
        "people": people,
        "owner_renewed_plaintext": hex(renewed.plaintext().as_slice()),
        "log": script.entries,
        "checkpoint_seq": checkpoint_seq,
        "checkpoint": hex(&checkpoint),
        "final_checkpoint": hex(&script.history.checkpoint()?),
        "epochs": epochs,
        "grants": grants,
        "keys": keys,
        "entries": entries,
    }))
}

fn stores() -> Result<Value, Error> {
    let alice = person("alice")?;
    let device = synth_id("alice device 1");
    let mut cases = Vec::new();
    for (name, record, version) in [
        ("device", "self", 1u64),
        ("sessions", "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b", 7),
        ("messages", "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b/ab12", 2),
        ("crews", "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c", 3),
    ] {
        cases.push(json!({
            "user": hex(&alice.user),
            "device": hex(&device),
            "store": name,
            "record": record,
            "version": version,
            "info": hex(&store::store_info(&alice.user, name, record)?),
            "aad": hex(&store::store_aad(&alice.user, &device, name, record, version)?),
        }));
    }
    Ok(Value::Array(cases))
}

fn olm_secret(label: &str) -> [u8; KEY_LEN] {
    synth(&format!("{label} olm secret"))
}

fn olm_public(secret: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
    x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*secret)).to_bytes()
}

fn olm_device(person: &Person, device: Id, one_time: &[&str]) -> Result<Device, Error> {
    let private_keys: serde_json::Map<String, Value> = one_time
        .iter()
        .enumerate()
        .map(|(id, label)| (id.to_string(), json!(olm_secret(label).to_vec())))
        .collect();
    let pickle = json!({
        "signing_key": {"Normal": olm_secret(&format!("{} signing", person.name)).to_vec()},
        "diffie_hellman_key": olm_secret(&format!("{} identity", person.name)).to_vec(),
        "one_time_keys": {
            "next_key_id": one_time.len(),
            "public_keys": {},
            "private_keys": private_keys,
        },
        "fallback_keys": {"key_id": 0, "fallback_key": null, "previous_fallback_key": null},
    });
    let bytes = serde_json::to_vec(&pickle).map_err(|_| Error::Identity)?;
    Device::restore(person.user, device, &bytes)
}

fn ratchet_secret(pickle: &[u8], path: &[&str]) -> Result<Vec<u8>, Error> {
    let value: Value = serde_json::from_slice(pickle).map_err(|_| Error::Session)?;
    let found = path
        .iter()
        .try_fold(&value, |at, key| at.get(*key))
        .and_then(Value::as_array)
        .ok_or(Error::Session)?;
    found
        .iter()
        .map(|byte| {
            byte.as_u64()
                .and_then(|number| u8::try_from(number).ok())
                .ok_or(Error::Session)
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
fn olm() -> Result<Value, Error> {
    let alice = person("alice")?;
    let bob = person("bob")?;
    let alice_device = synth_id("alice device 1");
    let bob_device = synth_id("bob device 1");
    let one_time = ["bob one-time 0", "bob one-time 1"];
    let alice_account = olm_device(&alice, alice_device, &[])?;
    let bob_account = olm_device(&bob, bob_device, &one_time)?;
    let bob_pickle = bob_account.pickle()?;
    let one_time_public: Vec<[u8; KEY_LEN]> = one_time
        .iter()
        .map(|label| olm_public(&olm_secret(label)))
        .collect();
    let prekeys = bob_account.signed(
        crate::prekey::PrekeyKind::OneTime,
        &vodozemac::Curve25519PublicKey::from_bytes(one_time_public[0]),
    )?;
    let mut outbound = alice_account.outbound(&bob_account.identity_key(), &one_time_public[0])?;
    let mut messages = Vec::new();
    let seal = |session: &mut Session,
                index: u8,
                from: &Person,
                to: &Person,
                text: &str|
     -> Result<Value, Error> {
        let bytes = text_record(index, from, to, text)?;
        let fk = synth(&format!("olm {index} fk"));
        let plaintext = record::pad(&fk, &bytes)?;
        let (kind, olm) = session.encrypt(&plaintext)?;
        Ok(json!({
            "index": index,
            "olm_type": kind.byte(),
            "olm": hex(&olm),
            "plaintext": hex(&plaintext),
            "record": hex(&bytes),
        }))
    };
    for (index, text) in [(1u8, "first"), (2, "second"), (3, "third")] {
        messages.push(seal(&mut outbound, index, &alice, &bob, text)?);
    }
    let alice_session = outbound.pickle()?;
    let first = messages
        .first()
        .and_then(|item| item["olm"].as_str())
        .map(unhex)
        .ok_or(Error::Session)?;
    let mut bob_receiver = Device::restore(bob.user, bob_device, &bob_pickle)?;
    let mut inbound = bob_receiver
        .inbound(&alice_account.identity_key(), &first)?
        .session;
    let mut replies = Vec::new();
    for (index, text) in [(4u8, "reply one"), (5, "reply two")] {
        replies.push(seal(&mut inbound, index, &bob, &alice, text)?);
    }
    let group_id = synth_id("group");
    let shared = group::megolm_session("gul sender")?;
    let share = crate::group::copy::KeyShare {
        group: group_id,
        family: crate::group::Family::Group,
        epoch: 1,
        from_user: alice.user,
        to_user: bob.user,
        state_key: None,
        session_key: Some(zeroize::Zeroizing::new(shared.session_key().to_bytes())),
    };
    let share_plain = crate::group::copy::pad_control(&share.encode()?)?;
    let mut channel =
        alice_account.outbound_group(&bob_account.identity_key(), &one_time_public[1])?;
    let (share_type, share_olm) = channel.encrypt(&share_plain)?;
    let alice_channel = channel.pickle()?;
    let mut bob_group = Device::restore(bob.user, bob_device, &bob_pickle)?;
    let mut bob_channel = bob_group
        .inbound_group(&alice_account.identity_key(), &share_olm)?
        .channel;
    let reply_session = group::megolm_session("ivy sender")?;
    let reply = crate::group::copy::KeyShare {
        group: group_id,
        family: crate::group::Family::Group,
        epoch: 2,
        from_user: bob.user,
        to_user: alice.user,
        state_key: None,
        session_key: Some(zeroize::Zeroizing::new(
            reply_session.session_key().to_bytes(),
        )),
    };
    let reply_plain = crate::group::copy::pad_control(&reply.encode()?)?;
    let (reply_type, reply_olm) = bob_channel.encrypt(&reply_plain)?;
    Ok(json!({
        "alice_user": hex(&alice.user),
        "alice_device": hex(&alice_device),
        "alice_ik": hex(&alice_account.identity_key()),
        "bob_user": hex(&bob.user),
        "bob_device": hex(&bob_device),
        "bob_ik": hex(&bob_account.identity_key()),
        "bob_sk": hex(&bob_account.signing_key()),
        "bob_prekey": hex(&prekeys),
        "bob_account": String::from_utf8_lossy(&bob_pickle),
        "alice_session_after_sending": String::from_utf8_lossy(&alice_session),
        "messages": messages,
        "replies": replies,
        "secrets": {
            "alice": {
                "identity_secret": hex(&olm_secret("alice identity")),
                "signing_seed": hex(&olm_secret("alice signing")),
            },
            "bob": {
                "identity_secret": hex(&olm_secret("bob identity")),
                "signing_seed": hex(&olm_secret("bob signing")),
                "one_time": one_time.iter().zip(&one_time_public).enumerate().map(|(id, (label, public))| json!({
                    "id": id,
                    "secret": hex(&olm_secret(label)),
                    "public": hex(public),
                })).collect::<Vec<Value>>(),
            },
            "alice_ratchet_secret": hex(&ratchet_secret(&alice_session, &["sending_ratchet", "active_ratchet", "ratchet_key"])?),
            "alice_group_ratchet_secret": hex(&ratchet_secret(&alice_channel, &["session", "sending_ratchet", "active_ratchet", "ratchet_key"])?),
        },
        "group": {
            "share": {
                "olm_type": share_type.byte(),
                "olm": hex(&share_olm),
                "dxgk": hex(&crate::group::copy::build_copy(share_type, &alice_device, &group_id, &share_olm)?),
                "plaintext": hex(&share_plain),
            },
            "reply": {
                "olm_type": reply_type.byte(),
                "olm": hex(&reply_olm),
                "dxgk": hex(&crate::group::copy::build_copy(reply_type, &bob_device, &group_id, &reply_olm)?),
                "plaintext": hex(&reply_plain),
            },
            "alice_channel_after_sending": String::from_utf8_lossy(&alice_channel),
        },
    }))
}

pub fn unhex(text: &str) -> Vec<u8> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => 0,
    };
    text.as_bytes()
        .chunks_exact(2)
        .map(|pair| (digit(pair[0]) << 4) | digit(pair[1]))
        .collect()
}

fn negatives() -> Result<Value, Error> {
    let bob = person("bob")?;
    let statement = bob.secrets.identity(bob.user, 1)?;
    let mut cases = Vec::new();
    for (name, index) in [
        ("dxid magic", 0usize),
        ("dxid user", 5),
        ("dxid aik", 25),
        ("dxid signature", 100),
    ] {
        let mut bad = statement;
        bad[index] ^= 1;
        cases.push(json!({"format": "dxid", "name": name, "input": hex(&bad), "user": hex(&bob.user), "code": Error::Identity.code()}));
    }
    let alice = person("alice")?;
    let record = text_record(1, &alice, &bob, "hi bob")?;
    let fk = synth("record 1 fk");
    let plaintext = record::pad(&fk, &record)?;
    let mut bad_padding = plaintext.to_vec();
    if let Some(last) = bad_padding.last_mut() {
        *last = 1;
    }
    cases.push(json!({"format": "plaintext", "name": "padding not zero", "input": hex(&bad_padding), "code": Error::Decrypt.code()}));
    let mut bad_length = plaintext.to_vec();
    bad_length[3] ^= 1;
    cases.push(json!({"format": "plaintext", "name": "length field", "input": hex(&bad_length), "code": Error::Decrypt.code()}));
    let mut bad_kind = record.clone();
    bad_kind[0] = 3;
    cases.push(json!({"format": "record", "name": "unknown kind", "input": hex(&bad_kind), "code": Error::Header.code()}));
    let mut bad_text = record;
    if let Some(last) = bad_text.last_mut() {
        *last = b' ';
    }
    cases.push(json!({"format": "record", "name": "untrimmed text", "input": hex(&bad_text), "code": Error::Decrypt.code()}));
    let device = synth_id("alice device 1");
    let envelope = build_envelope(OlmType::Normal, &device, &[7u8; 40])?;
    for (name, index, value) in [
        ("dxdm magic", 0usize, b'X'),
        ("dxdm version", 4, 2),
        ("dxdm type", 5, 2),
    ] {
        let mut bad = envelope.clone();
        bad[index] = value;
        cases.push(json!({"format": "dxdm", "name": name, "input": hex(&bad), "code": Error::Header.code()}));
    }
    cases.push(json!({"format": "dxdm", "name": "truncated", "input": hex(&envelope[..envelope.len() - 1]), "code": Error::Header.code()}));
    Ok(Value::Array(cases))
}

pub fn document(previous_olm: Option<Value>) -> Result<Value, Error> {
    let olm = match previous_olm {
        Some(value) => value,
        None => olm()?,
    };
    let scenario = group::scenario()?;
    let groups = group::document(&scenario)?;
    Ok(json!({
        "version": 1,
        "description": "doxland direct messages, groups, crew chats and crew keys (MESSAGES §15, §26); every key, seed, id and random value is SHA-256 over a label; the olm section is produced once from synthetic account secrets and kept, because Olm draws its own ephemeral keys; Megolm is deterministic and regenerated",
        "identity": identities()?,
        "rosters": rosters()?,
        "prekeys": prekeys()?,
        "records": records()?,
        "envelopes": envelopes()?,
        "franking": franking()?,
        "crews": crews()?,
        "store": stores()?,
        "olm": olm,
        "negative": negatives()?,
        "photos_dm": groups["photos_dm"],
        "group_log": groups["group_log"],
        "group_epochs": groups["group_epochs"],
        "group_state": groups["group_state"],
        "group_control": groups["group_control"],
        "megolm": groups["megolm"],
        "labels": groups["labels"],
        "group_negative": groups["group_negative"],
        "limits": {
            "plaintext_min": record::PLAINTEXT_MIN,
            "plaintext_max": record::PLAINTEXT_MAX,
            "olm_max": crate::envelope::OLM_MAX,
            "devices_max": roster::DEVICES_MAX,
            "members_max": crew::MEMBERS_MAX,
            "log_max": crew::LOG_MAX,
            "group_admins_max": crate::group::GROUP_ADMINS_MAX,
            "dxgl": crew::ENTRY_LEN,
            "dxge": crate::group::epoch::EPOCH_LEN,
            "dxgs": crate::group::state::STATE_LEN,
            "dxgk_max": crate::group::copy::COPY_MAX,
            "dxgm_max": crate::group::message::MESSAGE_MAX,
            "share_plain": crate::group::copy::SHARE_PLAIN_LEN,
            "invitation_plain": crate::group::copy::INVITATION_PLAIN_LEN,
            "session_messages_max": crate::group::SESSION_MESSAGES_MAX,
        },
    }))
}

pub fn write(dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let path = dir.join(FILE);
    let previous = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?.get("olm").cloned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let doc = document(previous)?;
    let mut text = serde_json::to_string_pretty(&doc)?;
    text.push('\n');
    std::fs::write(&path, text)?;
    Ok(path)
}
