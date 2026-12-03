use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use doxland_messages::device::{Device, Session};
use doxland_messages::envelope::OlmType;
use doxland_messages::group::Family;
use doxland_messages::group::copy::KeyShare;
use doxland_messages::group::message::MessageEnvelope;
use doxland_messages::group::report::commitment;
use doxland_messages::group::session::{InboundSession, SenderSession};
use doxland_messages::record::unpad;
use serde_json::{Value, json};

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

const GROUP: [u8; 16] = *b"interop-group-id";
const SENDER: [u8; 16] = *b"interop-sender-u";
const SENDER_DEVICE: [u8; 16] = *b"interop-sender-d";
const EPOCH: u32 = 0x3131_3131;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn unhex(text: &str) -> Outcome<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err("odd hex".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).map_err(Into::into))
        .collect()
}

fn read(dir: &Path, name: &str) -> Outcome<Value> {
    Ok(serde_json::from_slice(&std::fs::read(dir.join(name))?)?)
}

fn write(dir: &Path, name: &str, value: &Value) -> Outcome<()> {
    std::fs::write(dir.join(name), serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn field(value: &Value, key: &str) -> Outcome<Vec<u8>> {
    unhex(value[key].as_str().ok_or("missing field")?)
}

fn key(value: &Value, name: &str) -> Outcome<[u8; 32]> {
    field(value, name)?
        .try_into()
        .map_err(|_| "key length".into())
}

fn padded(kind: u8, users: [&[u8; 16]; 3], text: &str) -> Vec<u8> {
    let mut record = vec![kind];
    for id in users {
        record.extend_from_slice(id);
    }
    if kind == 0x21 {
        record.extend_from_slice(&EPOCH.to_be_bytes());
    }
    record.extend_from_slice(b"20261109");
    record.extend_from_slice(&u16::try_from(text.len()).unwrap_or(0).to_be_bytes());
    record.extend_from_slice(text.as_bytes());
    let inner = 32 + record.len();
    let mut out = u32::try_from(inner).unwrap_or(0).to_be_bytes().to_vec();
    out.extend_from_slice(b"KKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKK");
    out.extend_from_slice(&record);
    out.resize(256, 0);
    out
}

fn olm_type(value: &Value) -> Outcome<OlmType> {
    value["type"]
        .as_u64()
        .and_then(|code| u8::try_from(code).ok())
        .and_then(OlmType::from_byte)
        .ok_or_else(|| "olm type".into())
}

fn olm_start(dir: &Path) -> Outcome<()> {
    let bob = read(dir, "libolm-bob.json")?;
    let alice = Device::create(*b"interop-alice-us", *b"interop-alice-dv")?;
    let mut session = alice.outbound(&key(&bob, "ik")?, &key(&bob, "otk")?)?;
    let plaintext = padded(
        0x01,
        [
            b"interop-messag-1",
            b"interop-alice-us",
            b"interop-bob-user",
        ],
        "rust starts the olm session",
    );
    let (kind, olm) = session.encrypt(&plaintext)?;
    write(
        dir,
        "rust-alice.json",
        &json!({
            "ik": hex(&alice.identity_key()),
            "type": kind.byte(),
            "olm": hex(&olm),
            "plaintext": hex(&plaintext),
            "session": hex(&session.pickle()?),
        }),
    )
}

fn olm_finish(dir: &Path) -> Outcome<()> {
    let alice = read(dir, "rust-alice.json")?;
    let reply = read(dir, "libolm-reply.json")?;
    let mut session = Session::restore(&field(&alice, "session")?)?;
    let opened = session.decrypt(olm_type(&reply)?, &field(&reply, "olm")?)?;
    if opened.as_slice() != field(&reply, "plaintext")?.as_slice() || unpad(&opened).is_err() {
        return Err("libolm reply does not open to its plaintext".into());
    }
    write(dir, "rust-olm-finish.json", &json!({"ok": true}))
}

fn olm_keys(dir: &Path) -> Outcome<()> {
    let mut bob = Device::create(*b"interop-bob-user", *b"interop-bob-devc")?;
    let keys = bob.one_time_keys(1)?;
    bob.mark_published();
    write(
        dir,
        "rust-bob.json",
        &json!({
            "ik": hex(&bob.identity_key()),
            "otk": hex(keys.get(6..38).ok_or("prekey")?),
            "account": hex(&bob.pickle()?),
        }),
    )
}

fn olm_answer(dir: &Path) -> Outcome<()> {
    let bob = read(dir, "rust-bob.json")?;
    let alice = read(dir, "libolm-alice.json")?;
    let mut device = Device::restore(
        *b"interop-bob-user",
        *b"interop-bob-devc",
        &field(&bob, "account")?,
    )?;
    if olm_type(&alice)? != OlmType::PreKey {
        return Err("libolm did not start with a pre-key message".into());
    }
    let mut inbound = device.inbound(&key(&alice, "ik")?, &field(&alice, "olm")?)?;
    if inbound.plaintext.as_slice() != field(&alice, "plaintext")?.as_slice() {
        return Err("libolm session start does not open to its plaintext".into());
    }
    let plaintext = padded(
        0x01,
        [
            b"interop-messag-2",
            b"interop-bob-user",
            b"interop-alice-us",
        ],
        "rust answers libolm",
    );
    let (kind, olm) = inbound.session.encrypt(&plaintext)?;
    write(
        dir,
        "rust-answer.json",
        &json!({"type": kind.byte(), "olm": hex(&olm), "plaintext": hex(&plaintext)}),
    )
}

fn megolm_send(dir: &Path) -> Outcome<()> {
    let recipient = *b"interop-recip-dv";
    let mut sender = SenderSession::new(GROUP, Family::Group, EPOCH, 1)?;
    sender.mark_shared(recipient)?;
    let session_key = hex(&sender.session_key());
    let mut messages = Vec::new();
    for text in [
        "first group message",
        "second group message",
        "third group message",
    ] {
        let plaintext = padded(0x21, [b"interop-gmessage", &SENDER, &GROUP], text);
        let dxgm = sender.encrypt(&plaintext, &SENDER_DEVICE, &[recipient], 2)?;
        let megolm = dxgm.get(78..).ok_or("dxgm")?;
        messages.push(json!({"megolm": hex(megolm), "plaintext": hex(&plaintext)}));
    }
    write(
        dir,
        "rust-megolm.json",
        &json!({"session_key": session_key, "messages": messages}),
    )
}

fn megolm_receive(dir: &Path) -> Outcome<()> {
    let sent = read(dir, "libolm-megolm.json")?;
    let share = KeyShare {
        group: GROUP,
        family: Family::Group,
        epoch: EPOCH,
        from_user: SENDER,
        to_user: *b"interop-recip-us",
        state_key: None,
        session_key: Some(zeroize::Zeroizing::new(field(&sent, "session_key")?)),
    };
    let mut inbound = InboundSession::from_share(&share, &SENDER_DEVICE)?;
    let messages = sent["messages"].as_array().ok_or("messages")?;
    for (index, message) in messages.iter().enumerate() {
        let plaintext = field(message, "plaintext")?;
        let (fk, record) = unpad(&plaintext)?;
        let megolm = field(message, "megolm")?;
        let dxgm = MessageEnvelope {
            group: GROUP,
            family: Family::Group,
            epoch: EPOCH,
            sender_device: SENDER_DEVICE,
            session_id: inbound.session_id(),
            megolm: &megolm,
        }
        .encode()?;
        let opened = inbound.decrypt(&dxgm, &commitment(&fk, record)?)?;
        if opened.record_bytes.as_slice() != record || usize::try_from(opened.index)? != index {
            return Err("libolm megolm message does not open to its record".into());
        }
    }
    write(
        dir,
        "rust-megolm-receive.json",
        &json!({"ok": true, "messages": messages.len()}),
    )
}

fn main() -> Outcome<()> {
    let mut args = std::env::args().skip(1);
    let (Some(step), Some(dir)) = (args.next(), args.next()) else {
        return Err("usage: messages_interop STEP DIR".into());
    };
    let dir = PathBuf::from(dir);
    match step.as_str() {
        "olm-start" => olm_start(&dir),
        "olm-finish" => olm_finish(&dir),
        "olm-keys" => olm_keys(&dir),
        "olm-answer" => olm_answer(&dir),
        "megolm-send" => megolm_send(&dir),
        "megolm-receive" => megolm_receive(&dir),
        _ => Err("unknown step".into()),
    }
}
