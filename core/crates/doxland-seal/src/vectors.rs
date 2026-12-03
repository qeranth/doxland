use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::dxs1::{self, Binding};
use crate::dxw1::{self, WRAPPED_LEN, WrapKey, Wrapped};
use crate::error::SealError;
use crate::ip;
use crate::keyring::{self, EntryKind, EntryState, KeyringFile};
use crate::keys::{DataKey, EpochKey, KEY_LEN, Kek, PurposeKey};
use crate::proto::{self, Hello, LENGTH_LEN, Op, Status, Writer};
use crate::reference::Ref;
use crate::registry::{Domain, Keying, Pad, Principal, Purpose, PurposeKeyId};
use crate::search::{SearchKey, TokenKind, bigrams, parse_query, trigrams};
use crate::similar::{self, SimilarKey};
use crate::tags::{CoreIds, ReactionTarget, Subkey, TgIds, WebLogin};

type Out = Result<Value, SealError>;
type KeyringConfig = (&'static str, bool, Option<(u8, u8)>);

fn hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

fn synth(label: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"doxland storage-v1 vector ");
    hasher.update(label.as_bytes());
    hasher.finalize().into()
}

fn synth_nonce(label: &str) -> [u8; 24] {
    let full = synth(label);
    let mut out = [0u8; 24];
    out.copy_from_slice(&full[..24]);
    out
}

fn uuid_bytes(label: &str) -> [u8; 16] {
    let full = synth(label);
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    out[6] = (out[6] & 0x0f) | 0x70;
    out[8] = (out[8] & 0x3f) | 0x80;
    out
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    let h = hex(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

fn constants() -> Value {
    let domains: Vec<Value> = Domain::KNOWN
        .iter()
        .map(|d| {
            json!({
                "id": d.id(),
                "name": d.name(),
                "principal": d.principal().map(Principal::name),
            })
        })
        .collect();
    let purposes: Vec<Value> = Purpose::ALL
        .iter()
        .map(|p| {
            let (domain, epoch_key) = match p.keying {
                Keying::Data(d) => (Some(d.id()), None),
                Keying::Epoch(k) => (None, Some(k.name())),
            };
            json!({
                "id": p.id,
                "id_hex": format!("0x{:04X}", p.id),
                "label": p.label,
                "domain": domain,
                "epoch_key": epoch_key,
                "pad": match p.pad { Pad::Padme => "padme", Pad::Exact => "exact" },
                "text": p.text,
                "max_len": p.max_len,
            })
        })
        .collect();
    let keys: Vec<Value> = PurposeKeyId::ALL
        .iter()
        .map(|k| {
            json!({
                "id": k.id(),
                "name": k.name(),
                "epoch": k.epoch().map(|e| match e {
                    crate::registry::Epoch::Hour => "hour",
                    crate::registry::Epoch::Day => "day",
                }),
                "holders": Principal::ALL
                    .iter()
                    .filter(|p| p.may_use(*k))
                    .map(|p| p.name())
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let principals: Vec<Value> = Principal::ALL
        .iter()
        .map(|p| json!({"id": p.id(), "name": p.name()}))
        .collect();
    let ops: Vec<Value> = (0..=255u8)
        .filter_map(Op::from_byte)
        .map(|op| json!({"byte": op.byte(), "name": format!("{op:?}"), "admin": op.is_admin()}))
        .collect();
    let statuses: Vec<Value> = (0..=255u8)
        .filter_map(Status::from_byte)
        .map(|s| json!({"byte": s.byte(), "code": s.code()}))
        .collect();
    json!({
        "dxw1": {
            "magic": "DXW1",
            "version": dxw1::VERSION,
            "len": WRAPPED_LEN,
            "wrap_info_hex": hex(dxw1::WRAP_INFO),
        },
        "dxs1": {
            "magic": "DXS1",
            "version": dxs1::VERSION,
            "header_len": dxs1::HEADER_LEN,
            "tag_len": 16,
            "key_salt": "doxland-seal-v1",
            "key_info_prefix": "doxland-seal-v1 ",
            "padme_floor": dxs1::PADME_FLOOR,
        },
        "keyring": {
            "magic": "DXKR",
            "version": keyring::VERSION,
            "ring_info_hex": hex(keyring::RING_INFO),
            "passphrase_info_hex": hex(keyring::PASSPHRASE_INFO),
            "share_info_hex": hex(keyring::SHARE_INFO),
            "share_check_info_hex": hex(keyring::SHARE_CHECK_INFO),
            "argon2id": {"m_min": keyring::ARGON_M_MIN, "m_max": keyring::ARGON_M_MAX, "t_min": keyring::ARGON_T_MIN, "t_max": keyring::ARGON_T_MAX, "p": 1, "version": 19},
            "entry_len": keyring::ENTRY_LEN,
            "entries_max": keyring::ENTRIES_MAX,
        },
        "proto": {
            "magic": "DXK1",
            "frame_max": proto::FRAME_MAX,
            "batch_max": proto::BATCH_MAX,
            "ops": ops,
            "statuses": statuses,
        },
        "subkey_info": "doxland-<purpose name>-v1 <label>\\0",
        "domains": domains,
        "purposes": purposes,
        "purpose_keys": keys,
        "principals": principals,
    })
}

fn dxw1_cases() -> Out {
    let mut out = Vec::new();
    let tg_reference = "9f".repeat(32);
    for (label, generation, domain, reference) in [
        ("paste", 1u32, Domain::PASTE, "AbCdEfGh1234"),
        (
            "report",
            2,
            Domain::REPORT,
            "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b",
        ),
        ("audit", 3, Domain::AUDIT, "2026-11"),
        ("ip_day", 4, Domain::IP_DAY, "2026-11-04"),
        (
            "web_user",
            1,
            Domain::WEB_USER,
            "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c",
        ),
        ("tg_user", 7, Domain::TG_USER, tg_reference.as_str()),
    ] {
        let kek = synth(&format!("kek {generation}"));
        let kw = WrapKey::derive(&Kek::from_bytes(kek)?)?;
        let dek = synth(&format!("dek {label}"));
        let nonce = synth_nonce(&format!("dxw1 nonce {label}"));
        let reference = Ref::new(reference)?;
        let wrapped = dxw1::wrap_raw(&kw, generation, domain, reference, &dek, nonce)?;
        out.push(json!({
            "name": label,
            "kek": hex(&kek),
            "kw": hex(kw.expose()),
            "generation": generation,
            "domain": domain.id(),
            "ref": reference.as_str(),
            "dek": hex(&dek),
            "nonce": hex(&nonce),
            "aad": hex(&dxw1::aad(generation, domain, reference)),
            "wrapped": hex(wrapped.as_bytes()),
        }));
    }
    Ok(Value::Array(out))
}

fn binding_for(purpose: &Purpose) -> (String, String, String, u32) {
    let (table, column) = match purpose.label {
        "blob" => ("core.blobs", "data"),
        "title" => ("core.pastes", "title"),
        "comment" => ("core.comments", "body"),
        "core_cache" => ("valkey", "doxland:core:doc"),
        "web_session" => ("valkey", "doxland:web:session"),
        "web_cache" => ("valkey", "doxland:web:cache"),
        label => ("vector.table", label),
    };
    (
        table.to_owned(),
        column.to_owned(),
        "AbCdEfGh1234".to_owned(),
        if purpose.pad == Pad::Padme { 3 } else { 0 },
    )
}

fn data_cases(purpose: &Purpose) -> Vec<(String, Vec<u8>)> {
    let mut sizes: Vec<usize> = if purpose.text {
        vec![0, 1, 60, 61, 64, 65, 100]
    } else {
        vec![0, 1, 16, 60, 61, 64, 65]
    };
    sizes.retain(|size| *size <= purpose.max_len);
    if !sizes.contains(&purpose.max_len) && purpose.max_len <= 1_024 {
        sizes.push(purpose.max_len);
    }
    let mut out: Vec<(String, Vec<u8>)> = sizes
        .into_iter()
        .map(|size| {
            let data: Vec<u8> = if purpose.text {
                (0..size)
                    .map(|i| b'a' + u8::try_from(i % 26).unwrap_or(0))
                    .collect()
            } else {
                (0..size)
                    .map(|i| u8::try_from(i % 251).unwrap_or(0))
                    .collect()
            };
            (format!("{size} bytes"), data)
        })
        .collect();
    if purpose.text && purpose.max_len >= 40 {
        out.push((
            "unicode".to_owned(),
            "grocery list ✓ — çay, şeker, 東京, مرحبا"
                .as_bytes()
                .to_vec(),
        ));
    }
    out
}

fn dxs1_cases() -> Out {
    let mut out = Vec::new();
    for purpose in Purpose::ALL {
        let (table, column, row, version) = binding_for(&purpose);
        let binding = Binding::new(&table, &column, &row, version);
        let secret = synth(&format!("dxs1 key {}", purpose.label));
        let key_purpose = dxs1::purpose_key(&secret, &purpose)?;
        for (name, data) in data_cases(&purpose) {
            let nonce = synth_nonce(&format!("dxs1 nonce {} {name}", purpose.label));
            let sealed = match purpose.keying {
                Keying::Data(_) => dxs1::seal_with_nonce(
                    &DataKey::from_bytes(secret)?,
                    purpose,
                    &binding,
                    &data,
                    nonce,
                )?,
                Keying::Epoch(_) => dxs1::seal_epoch_with_nonce(
                    &EpochKey::from_bytes(secret)?,
                    purpose,
                    &binding,
                    &data,
                    nonce,
                )?,
            };
            let header = &sealed[..dxs1::HEADER_LEN];
            let total = dxs1::plaintext_len(&purpose, data.len())?;
            let mut record = Vec::with_capacity(total);
            record.extend_from_slice(
                &u32::try_from(data.len())
                    .map_err(|_| SealError::TooLong)?
                    .to_be_bytes(),
            );
            record.extend_from_slice(&data);
            record.resize(total, 0);
            out.push(json!({
                "purpose": purpose.id,
                "label": purpose.label,
                "case": name,
                "key_kind": match purpose.keying { Keying::Data(_) => "data", Keying::Epoch(_) => "epoch" },
                "key": hex(&secret),
                "k_p": hex(&*key_purpose),
                "table": table,
                "column": column,
                "row": row,
                "version": version,
                "data": hex(&data),
                "nonce": hex(&nonce),
                "aad": hex(&dxs1::aad(header, &binding)?),
                "record": hex(&record),
                "sealed": hex(&sealed),
            }));
        }
    }
    let size = 2_097_152usize;
    let data: Vec<u8> = (0..size)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect();
    let secret = synth("dxs1 key blob large");
    let binding = Binding::new("core.blobs", "data", "AbCdEfGh1234", 0);
    let nonce = synth_nonce("dxs1 nonce blob large");
    let sealed = dxs1::seal_with_nonce(
        &DataKey::from_bytes(secret)?,
        Purpose::BLOB,
        &binding,
        &data,
        nonce,
    )?;
    out.push(json!({
        "purpose": Purpose::BLOB.id,
        "label": "blob",
        "case": "2 MiB, data byte i = i mod 251",
        "key_kind": "data",
        "key": hex(&secret),
        "table": "core.blobs",
        "column": "data",
        "row": "AbCdEfGh1234",
        "version": 0,
        "data_len": size,
        "data_rule": "i mod 251",
        "nonce": hex(&nonce),
        "sealed_len": sealed.len(),
        "sealed_head": hex(&sealed[..64]),
        "sealed_tail": hex(&sealed[sealed.len() - 64..]),
        "sealed_sha256": hex(&Sha256::digest(&sealed)),
    }));
    Ok(Value::Array(out))
}

fn body_entries(revision_label: &str) -> Result<Vec<u8>, SealError> {
    let mut out = vec![0u8; keyring::ENTRY_LEN * 5];
    let mut chunks = out.chunks_exact_mut(keyring::ENTRY_LEN);
    let rows: [(EntryKind, u32, EntryState, &str); 4] = [
        (EntryKind::Kek, 1, EntryState::Retiring, "kek 1"),
        (EntryKind::Kek, 2, EntryState::Active, "kek 2"),
        (
            EntryKind::Purpose,
            keyring::purpose_entry_id(PurposeKeyId::CoreIds, 1).ok_or(SealError::Format)?,
            EntryState::Active,
            "purpose core.ids 1",
        ),
        (
            EntryKind::Purpose,
            keyring::purpose_entry_id(PurposeKeyId::CoreSearch, 1).ok_or(SealError::Format)?,
            EntryState::Active,
            "purpose core.search 1",
        ),
    ];
    for ((kind, id, state, label), chunk) in rows.into_iter().zip(chunks.by_ref()) {
        keyring::write_entry(
            chunk,
            kind,
            id,
            state,
            1_793_750_400,
            &synth(&format!("{revision_label} {label}")),
        )?;
    }
    if let Some(last) = chunks.next() {
        keyring::write_zero_run(
            last,
            &keyring::ZeroRun {
                generation: 1,
                principal: Principal::Core,
                minute: 29_895_840,
            },
        )?;
    }
    Ok(out)
}

fn pass_case(
    name: &str,
    id: &[u8; keyring::ID_LEN],
    root: &[u8; KEY_LEN],
) -> Result<(keyring::PassBlock, Value), SealError> {
    let raw = synth(&format!("passphrase {name}"));
    let normalised: Vec<u8> = raw[..keyring::PASSPHRASE_LEN]
        .iter()
        .map(|byte| crate::base32::ALPHABET[usize::from(byte & 31)])
        .collect();
    let salt = synth(&format!("pass salt {name}"));
    let argon = keyring::argon2id(
        &normalised,
        &salt,
        keyring::ARGON_M_MIN,
        keyring::ARGON_T_MIN,
    )?;
    let kp = keyring::passphrase_key(id, &argon)?;
    let block = keyring::pass_block(
        id,
        &argon,
        salt,
        keyring::ARGON_M_MIN,
        keyring::ARGON_T_MIN,
        root,
        synth_nonce(&format!("pass nonce {name}")),
    )?;
    let value = json!({
        "typed": &*keyring::format_passphrase(&normalised),
        "normalised": String::from_utf8_lossy(&normalised),
        "salt": hex(&salt),
        "m_kib": keyring::ARGON_M_MIN,
        "t": keyring::ARGON_T_MIN,
        "argon2id": hex(&*argon),
        "kp": hex(&*kp),
    });
    Ok((block, value))
}

fn shares_case(
    name: &str,
    id: &[u8; keyring::ID_LEN],
    root: &[u8; KEY_LEN],
    k: u8,
    n: u8,
) -> Result<(keyring::SharesBlock, Value), SealError> {
    let secrets: Vec<[u8; KEY_LEN]> = (1..=n)
        .map(|i| synth(&format!("share {name} {i}")))
        .collect();
    let mut counter = 0u32;
    let block = keyring::shares_block(id, k, n, &secrets, root, || {
        counter += 1;
        Ok(synth_nonce(&format!("share nonce {name} {counter}")))
    })?;
    let mut subset_keys = Vec::new();
    for mask in keyring::subsets(n, k) {
        let chosen: Vec<(u8, [u8; KEY_LEN])> = (1..=n)
            .filter(|i| mask & (1 << (i - 1)) != 0)
            .map(|i| (i, secrets[usize::from(i - 1)]))
            .collect();
        let (_, key) = keyring::share_key(id, k, n, &chosen)?;
        subset_keys.push(json!({"mask": mask, "k_i": hex(&*key)}));
    }
    let texts = secrets
        .iter()
        .zip(1u8..)
        .map(|(s, i)| keyring::format_share(id, k, n, i, s).map(|text| text.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let value = json!({
        "k": k,
        "n": n,
        "secrets": secrets.iter().map(|s| hex(s)).collect::<Vec<_>>(),
        "texts": texts,
        "checks": secrets
            .iter()
            .zip(1u8..)
            .map(|(s, i)| hex(&keyring::share_check(id, i, s)))
            .collect::<Vec<_>>(),
        "subset_keys": subset_keys,
    });
    Ok((block, value))
}

fn keyring_cases() -> Out {
    let mut out = Vec::new();
    let configs: [KeyringConfig; 4] = [
        ("passphrase only", true, None),
        ("2 of 3 shares", false, Some((2, 3))),
        ("3 of 5 shares", false, Some((3, 5))),
        ("passphrase and 2 of 3 shares", true, Some((2, 3))),
    ];
    for (name, with_pass, shares) in configs {
        let id_full = synth(&format!("keyring id {name}"));
        let mut id = [0u8; keyring::ID_LEN];
        id.copy_from_slice(&id_full[..keyring::ID_LEN]);
        let root = synth(&format!("root {name}"));
        let mut case = json!({"name": name, "id": hex(&id), "root": hex(&root), "revision": 3});
        let passphrase = if with_pass {
            let (block, value) = pass_case(name, &id, &root)?;
            case["passphrase"] = value;
            Some(block)
        } else {
            None
        };
        let shares_block = match shares {
            Some((k, n)) => {
                let (block, value) = shares_case(name, &id, &root, k, n)?;
                case["shares"] = value;
                Some(block)
            }
            None => None,
        };
        let mut file = KeyringFile {
            version: keyring::VERSION,
            id,
            revision: 3,
            passphrase,
            shares: shares_block,
            body_nonce: [1; 24],
            body: Vec::new(),
        };
        let plain = body_entries(name)?;
        let ring = keyring::ring_key(&root, &id)?;
        keyring::seal_body(
            &mut file,
            &ring,
            &plain,
            synth_nonce(&format!("body nonce {name}")),
        )?;
        case["k_ring"] = json!(hex(&*ring));
        case["body_plain"] = json!(hex(&plain));
        case["file"] = json!(hex(&file.to_bytes()?));
        out.push(case);
    }
    Ok(Value::Array(out))
}

fn tag_cases() -> Out {
    let core_ids_key = PurposeKey::from_bytes(synth("purpose core.ids"))?;
    let ids = CoreIds::new(&core_ids_key, 1)?;
    let login = WebLogin::new(&PurposeKey::from_bytes(synth("purpose web.login"))?)?;
    let tg = TgIds::new(&PurposeKey::from_bytes(synth("purpose tg.ids"))?)?;
    let subkeys: Vec<Value> = [
        (PurposeKeyId::CoreIds, "blob"),
        (PurposeKeyId::CoreIds, "title"),
        (PurposeKeyId::CoreIds, "ban"),
        (PurposeKeyId::WebLogin, "verifier"),
        (PurposeKeyId::TgIds, "user"),
        (PurposeKeyId::CoreSearch, "token"),
        (PurposeKeyId::CoreSimilar, "shingle"),
    ]
    .iter()
    .map(|(purpose, label)| {
        let key = PurposeKey::from_bytes(synth(&format!("purpose {}", purpose.name())))?;
        Ok(json!({
            "purpose": purpose.name(),
            "purpose_key": hex(key.expose()),
            "label": label,
            "subkey": hex(Subkey::derive(&key, *purpose, label)?.expose()),
        }))
    })
    .collect::<Result<_, SealError>>()?;
    let user = uuid_bytes("user ayla");
    let other = uuid_bytes("user deniz");
    let comment = uuid_bytes("comment one");
    let day_today = EpochKey::from_bytes(synth("ip day 20761"))?;
    let day_before = EpochKey::from_bytes(synth("ip day 20760"))?;
    let mut ip_tags = Vec::new();
    for address in [
        "203.0.113.7",
        "::ffff:203.0.113.7",
        "2001:db8:1:2::1",
        "2001:db8:1:2:aaaa:bbbb:cccc:dddd",
        "2001:db8:1:3::1",
        "fc00:dead:beef:4dad::12:3456",
        "fc00:dead:beef:4dad:0:1:2:3",
    ] {
        let parsed: std::net::IpAddr = address.parse().map_err(|_| SealError::Format)?;
        let subject = ip::subject(parsed);
        ip_tags.push(json!({
            "ip": address,
            "subject": subject,
            "day_20761": hex(&ip::tag(&day_today, &subject)),
            "day_20760": hex(&ip::tag(&day_before, &subject)),
        }));
    }
    let auth_key = synth("auth key ayla");
    Ok(json!({
        "keys": {
            "core.ids": hex(core_ids_key.expose()),
            "web.login": hex(&synth("purpose web.login")),
            "tg.ids": hex(&synth("purpose tg.ids")),
            "ip_day_20761": hex(day_today.expose()),
            "ip_day_20760": hex(day_before.expose()),
        },
        "subkeys": subkeys,
        "blob": [
            {"paste_id": "AbCdEfGh1234", "content": "hello world\n", "tag": hex(&ids.blob("AbCdEfGh1234", b"hello world\n"))},
            {"paste_id": "ZyXwVuTs9876", "content": "hello world\n", "tag": hex(&ids.blob("ZyXwVuTs9876", b"hello world\n"))},
        ],
        "title": [{"paste_id": "AbCdEfGh1234", "title": "grocery list", "tag": hex(&ids.title("AbCdEfGh1234", "grocery list"))}],
        "content": [{"normalised": "hello world", "tag": hex(&ids.content(b"hello world"))}],
        "block": [
            {"kind": "exact", "input": "spam spam\n", "tag": hex(&ids.block_exact(b"spam spam\n"))},
            {"kind": "normalized", "input": "spam spam", "tag": hex(&ids.block_normalized(b"spam spam"))},
        ],
        "ban": [{"subject": "203.0.113.7", "tag": hex(&ids.ban("203.0.113.7"))}, {"subject": "2001:db8:1:2::", "tag": hex(&ids.ban("2001:db8:1:2::"))}],
        "idempotency": [{"canonical": "{\"content\":\"x\"}", "tag": hex(&ids.idempotency(b"{\"content\":\"x\"}"))}],
        "reactor": [
            {"target": "p:AbCdEfGh1234", "user": hex(&user), "tag": hex(&ids.reactor(ReactionTarget::Paste("AbCdEfGh1234"), &user))},
            {"target": format!("c:{}", uuid_text(&comment)), "user": hex(&user), "tag": hex(&ids.reactor(ReactionTarget::Comment(&uuid_text(&comment)), &user))},
        ],
        "reactor_author": [{"reactor": hex(&user), "author": hex(&other), "tag": hex(&ids.reactor_author(&user, &other))}],
        "block_pair": [{"blocker": hex(&user), "blocked": hex(&other), "tag": hex(&ids.block_pair(&user, &other))}],
        "vote": [{"week": "2026-11-02", "voter": hex(&user), "tag": hex(&ids.vote("2026-11-02", &user))}],
        "ip": ip_tags,
        "login_verifier": [{"user": hex(&user), "user_uuid": uuid_text(&user), "auth_key": hex(&auth_key), "verifier": hex(&login.verifier(&user, &auth_key))}],
        "recovery_code": [{"user": hex(&user), "code": "abcd-efgh-ijkl", "hash": hex(&login.recovery(&user, "abcd-efgh-ijkl"))}],
        "login_username": [{"typed": "ayla_dev", "tag": hex(&login.username("ayla_dev"))}],
        "telegram_user": [{"tg_user_id": 123_456_789u64, "tag": hex(&tg.user(123_456_789))}],
        "rendered": [{"text": "new paste: grocery list", "tag": hex(&tg.rendered("new paste: grocery list"))}],
        "round8": round_eight_tags(&ids),
    }))
}

fn round_eight_tags(ids: &CoreIds) -> Value {
    let ayla = uuid_bytes("user ayla");
    let deniz = uuid_bytes("user deniz");
    let group = uuid_bytes("group one");
    let device = uuid_bytes("device ayla 1");
    let one_time = synth("one-time key ayla 1");
    let page = uuid_bytes("page one");
    let user = format!("u:{}", uuid_text(&ayla));
    json!({
        "rule": "HMAC-SHA256(Subkey(core.ids, label), prefix || inputs); ids are the 16 raw uuid bytes",
        "friend_pair": [
            {"label": "friend-pair", "owner": hex(&ayla), "other": hex(&deniz), "tag": hex(&ids.friend_pair(&ayla, &deniz))},
            {"label": "friend-pair", "owner": hex(&deniz), "other": hex(&ayla), "tag": hex(&ids.friend_pair(&deniz, &ayla))},
        ],
        "friend_request": [{"label": "friend-request", "requester": hex(&ayla), "target": hex(&deniz), "tag": hex(&ids.friend_request(&ayla, &deniz))}],
        "group_member": [{"label": "group-member", "group": hex(&group), "user": hex(&ayla), "tag": hex(&ids.group_member(&group, &ayla))}],
        "user_group": [{"label": "user-group", "user": hex(&ayla), "group": hex(&group), "tag": hex(&ids.user_group(&ayla, &group))}],
        "group_copy": [{"label": "group-copy", "group": hex(&group), "tag": hex(&ids.group_copy(&group))}],
        "group_cursor": [{"label": "group-cursor", "device": hex(&device), "group": hex(&group), "tag": hex(&ids.group_cursor(&device, &group))}],
        "dm_wait": [{"label": "dm-wait", "sender": hex(&ayla), "recipient": hex(&deniz), "tag": hex(&ids.dm_wait(&ayla, &deniz))}],
        "otk_served": [{"label": "otk-served", "device": hex(&device), "key": hex(&one_time), "tag": hex(&ids.otk_served(&device, &one_time))}],
        "page": [
            {"label": "page", "purpose": "navigate", "subject": user, "page": hex(&page), "tag": hex(&ids.page(&user, &page))},
            {"label": "page", "purpose": "prefetch", "subject": user, "page": hex(&page), "tag": hex(&ids.prefetch_page(&user, &page))},
        ],
    })
}

fn search_cases() -> Out {
    let key = PurposeKey::from_bytes(synth("purpose core.search"))?;
    let search = SearchKey::new(&key, 1)?;
    let mut tokens = Vec::new();
    for (kind, name, config, text) in [
        (TokenKind::BodyLexeme, "body", "simple", "hello"),
        (TokenKind::BodyLexeme, "body", "english", "run"),
        (TokenKind::BodyLexeme, "body", "turkish", "kitap"),
        (TokenKind::TitleLexeme, "title", "simple", "grocery"),
        (TokenKind::TitleLexeme, "title", "english", "groceri"),
        (TokenKind::TitleLexeme, "title", "turkish", "alışveriş"),
        (TokenKind::TitleTrigram, "trigram", "trgm", " gr"),
        (TokenKind::TitleBigram, "bigram", "trgm", "東京"),
    ] {
        tokens.push(json!({"kind": kind.id(), "kind_name": name, "config": config, "text": text, "token": search.token(kind, config, text)}));
    }
    let queries: Vec<Value> = [
        "rust \"tokio runtime\" -java",
        "cats or dogs",
        "-only",
        "a\"b",
    ]
    .iter()
    .map(|q| {
        let parsed = parse_query(q);
        json!({"query": q, "groups": parsed.groups, "negated": parsed.negated})
    })
    .collect();
    let similar_key = PurposeKey::from_bytes(synth("purpose core.similar"))?;
    let sim = SimilarKey::new(&similar_key, 1)?;
    let text = "The quick brown fox jumps over the lazy dog while the cat sleeps on the warm mat near the door";
    let signature = sim.signature(text).ok_or(SealError::Format)?;
    let shingles: Vec<String> = similar::shingles(&similar::normalise(text))
        .into_iter()
        .collect();
    Ok(json!({
        "search_key": hex(key.expose()),
        "tokens": tokens,
        "trigrams": [{"text": "Grocery list", "trigrams": trigrams("Grocery list")}],
        "bigrams": [{"text": "東京タワー", "bigrams": bigrams("東京タワー")}],
        "queries": queries,
        "similar": {
            "similar_key": hex(similar_key.expose()),
            "prime": similar::PRIME,
            "permutations": sim.permutations().iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "text": text,
            "normalised": similar::normalise(text),
            "shingles": shingles,
            "shingle_hashes": shingles.iter().map(|s| sim.shingle_hash(s)).collect::<Vec<_>>(),
            "signature": hex(&signature.to_bytes()),
            "bands": sim.bands(&signature).to_vec(),
        },
    }))
}

fn frame(op: Op, id: u32, fill: impl FnOnce(&mut Writer<'_>)) -> Result<String, SealError> {
    let mut buf = vec![0u8; LENGTH_LEN + proto::FRAME_MAX];
    let mut writer = Writer::request(&mut buf, op, id);
    fill(&mut writer);
    let len = writer.finish().map_err(|_| SealError::Format)?;
    Ok(hex(&buf[..len]))
}

fn proto_cases() -> Out {
    let kw = WrapKey::derive(&Kek::from_bytes(synth("kek 1"))?)?;
    let dek = synth("dek paste");
    let reference = Ref::new("AbCdEfGh1234")?;
    let wrapped = dxw1::wrap_raw(
        &kw,
        1,
        Domain::PASTE,
        reference,
        &dek,
        synth_nonce("dxw1 nonce paste"),
    )?;
    let mut hello = vec![0u8; 64];
    let mut writer = Writer::response(&mut hello, Status::Ok, 1);
    Hello {
        unsealed: true,
        principal: Principal::Web.id(),
        current_gen: 1,
        keyring_revision: 3,
        ip_epoch: 20_761,
        cache_epoch: 498_264,
    }
    .write(&mut writer);
    let hello_len = writer.finish().map_err(|_| SealError::Format)?;
    let mut new_dek = vec![0u8; 256];
    let mut writer = Writer::response(&mut new_dek, Status::Ok, 2);
    writer.bytes(&dek);
    writer.bytes(wrapped.as_bytes());
    let new_dek_len = writer.finish().map_err(|_| SealError::Format)?;
    let mut unwrap = vec![0u8; 256];
    let mut writer = Writer::response(&mut unwrap, Status::Ok, 3);
    writer.u8(Status::Ok.byte());
    writer.bytes(&dek);
    writer.u8(Status::AuthFailed.byte());
    writer.bytes(&[0; KEY_LEN]);
    let unwrap_len = writer.finish().map_err(|_| SealError::Format)?;
    let mut purpose = vec![0u8; 128];
    let mut writer = Writer::response(&mut purpose, Status::Ok, 4);
    writer.u32(20_761);
    writer.bytes(&synth("ip day 20761"));
    writer.u64(crate::registry::Epoch::Day.not_after(20_761));
    let purpose_len = writer.finish().map_err(|_| SealError::Format)?;
    let mut denied = vec![0u8; 32];
    let denied_len = Writer::response(&mut denied, Status::Denied, 5)
        .finish()
        .map_err(|_| SealError::Format)?;
    Ok(json!({
        "requests": [
            {"name": "HELLO", "frame": frame(Op::Hello, 1, |_| {})?},
            {"name": "NEW_DEK paste", "frame": frame(Op::NewDek, 2, |w| { w.u8(Domain::PASTE.id()); w.reference(reference); })?},
            {"name": "UNWRAP two", "frame": frame(Op::Unwrap, 3, |w| {
                w.u16(2);
                for _ in 0..2 { w.u8(Domain::PASTE.id()); w.reference(reference); w.bytes(wrapped.as_bytes()); }
            })?},
            {"name": "PURPOSE_KEY ip day 20761", "frame": frame(Op::PurposeKey, 4, |w| { w.u8(PurposeKeyId::Ip.id()); w.u32(20_761); })?},
            {"name": "PURPOSE_KEY web.login current", "frame": frame(Op::PurposeKey, 5, |w| { w.u8(PurposeKeyId::WebLogin.id()); w.u32(0); })?},
            {"name": "GEN_USAGE", "frame": frame(Op::GenUsage, 6, |w| { w.u32(1); w.u8(Domain::WEB_USER.id()); w.u64(42); })?},
        ],
        "responses": [
            {"name": "HELLO", "frame": hex(&hello[..hello_len])},
            {"name": "NEW_DEK", "frame": hex(&new_dek[..new_dek_len])},
            {"name": "UNWRAP ok and auth_failed", "frame": hex(&unwrap[..unwrap_len])},
            {"name": "PURPOSE_KEY epoch", "frame": hex(&purpose[..purpose_len])},
            {"name": "denied", "frame": hex(&denied[..denied_len])},
        ],
    }))
}

fn dxs1_negative_case(
    out: &mut Vec<Value>,
    secret: &[u8; KEY_LEN],
    case: &str,
    binding: Binding<'_>,
    purpose: Purpose,
    record: &[u8],
) -> Result<(), SealError> {
    let error = dxs1::open(&DataKey::from_bytes(*secret)?, purpose, &binding, record)
        .err()
        .map_or("none", SealError::code);
    out.push(json!({
        "format": "dxs1",
        "case": case,
        "key": hex(secret),
        "purpose": purpose.id,
        "table": binding.table,
        "column": binding.column,
        "row": binding.row,
        "version": binding.version,
        "sealed": hex(record),
        "error": error,
    }));
    Ok(())
}

fn dxs1_negative(out: &mut Vec<Value>) -> Result<(), SealError> {
    let secret = synth("dxs1 key title");
    let dek = DataKey::from_bytes(secret)?;
    let binding = Binding::new("core.pastes", "title", "AbCdEfGh1234", 3);
    let sealed = dxs1::seal_with_nonce(
        &dek,
        Purpose::TITLE,
        &binding,
        b"grocery list",
        synth_nonce("negative nonce"),
    )?;
    let title = Purpose::TITLE;
    for (case, other) in [
        (
            "schema and table changed",
            Binding::new("web.pastes", "title", "AbCdEfGh1234", 3),
        ),
        (
            "column changed",
            Binding::new("core.pastes", "revision_message", "AbCdEfGh1234", 3),
        ),
        (
            "row changed",
            Binding::new("core.pastes", "title", "AbCdEfGh1235", 3),
        ),
        (
            "version changed",
            Binding::new("core.pastes", "title", "AbCdEfGh1234", 2),
        ),
    ] {
        dxs1_negative_case(out, &secret, case, other, title, &sealed)?;
    }
    dxs1_negative_case(
        out,
        &secret,
        "purpose changed",
        binding,
        Purpose::REVISION_MESSAGE,
        &sealed,
    )?;
    dxs1_negative_case(
        out,
        &secret,
        "truncated",
        binding,
        title,
        &sealed[..sealed.len() - 1],
    )?;
    let mut extended = sealed.clone();
    extended.extend_from_slice(&[0; 8]);
    dxs1_negative_case(out, &secret, "extended", binding, title, &extended)?;
    let mut magic = sealed.clone();
    magic[0] = b'X';
    dxs1_negative_case(out, &secret, "wrong magic", binding, title, &magic)?;
    let mut version = sealed.clone();
    version[4] = 2;
    dxs1_negative_case(out, &secret, "wrong version", binding, title, &version)?;
    for (case, index) in [
        ("flipped nonce bit", 10usize),
        ("flipped ciphertext bit", 40),
        ("flipped tag bit", sealed.len() - 1),
    ] {
        let mut flipped = sealed.clone();
        flipped[index] ^= 0x01;
        dxs1_negative_case(out, &secret, case, binding, title, &flipped)?;
    }
    let mut zero = sealed.clone();
    zero[7..31].copy_from_slice(&[0; 24]);
    dxs1_negative_case(out, &secret, "all-zero nonce", binding, title, &zero)?;
    dxs1_forged(out, &secret, binding)
}

fn dxs1_forged(
    out: &mut Vec<Value>,
    secret: &[u8; KEY_LEN],
    binding: Binding<'_>,
) -> Result<(), SealError> {
    let key = dxs1::purpose_key(secret, &Purpose::TITLE)?;
    let forge = |plain: &[u8]| -> Result<Vec<u8>, SealError> {
        let nonce = synth_nonce("negative forged");
        let mut head = Vec::with_capacity(dxs1::HEADER_LEN);
        head.extend_from_slice(b"DXS1");
        head.push(1);
        head.extend_from_slice(&Purpose::TITLE.id.to_be_bytes());
        head.extend_from_slice(&nonce);
        let aad = dxs1::aad(&head, &binding)?;
        let mut body = plain.to_vec();
        let tag = crate::aead::seal_in_place(&key, &nonce, &aad, &mut body)?;
        head.extend_from_slice(&body);
        head.extend_from_slice(&tag);
        Ok(head)
    };
    let mut bad_pad = vec![0u8; 64];
    bad_pad[3] = 1;
    bad_pad[4] = b'a';
    bad_pad[63] = 1;
    let mut bad_len = vec![0u8; 64];
    bad_len[3] = 61;
    let mut bad_utf8 = vec![0u8; 64];
    bad_utf8[3] = 2;
    bad_utf8[4] = 0xc3;
    bad_utf8[5] = 0x28;
    for (case, plain) in [
        ("non-zero padding inside an authenticated record", bad_pad),
        ("length that does not match the padding", bad_len),
        (
            "invalid UTF-8 inside an authenticated text record",
            bad_utf8,
        ),
    ] {
        dxs1_negative_case(out, secret, case, binding, Purpose::TITLE, &forge(&plain)?)?;
    }
    Ok(())
}

fn dxw1_negative(out: &mut Vec<Value>) -> Result<(), SealError> {
    let kek = synth("kek 1");
    let kw = WrapKey::derive(&Kek::from_bytes(kek)?)?;
    let reference = Ref::new("AbCdEfGh1234")?;
    let wrapped = dxw1::wrap_raw(
        &kw,
        1,
        Domain::PASTE,
        reference,
        &synth("dek paste"),
        synth_nonce("dxw1 nonce paste"),
    )?;
    let mut wrap_case = |case: &str, domain: Domain, reference: &str, bytes: Vec<u8>| {
        let error = match (Wrapped::parse(&bytes), Ref::new(reference)) {
            (Ok(parsed), Ok(r)) => dxw1::unwrap(&kw, domain, r, &parsed)
                .err()
                .map_or("none", SealError::code),
            (Err(e), _) | (_, Err(e)) => e.code(),
        };
        out.push(json!({"format": "dxw1", "case": case, "kek": hex(&kek), "domain": domain.id(), "ref": reference, "wrapped": hex(&bytes), "error": error}));
    };
    wrap_case(
        "domain changed",
        Domain::REPORT,
        "AbCdEfGh1234",
        wrapped.as_bytes().to_vec(),
    );
    wrap_case(
        "ref changed",
        Domain::PASTE,
        "AbCdEfGh1235",
        wrapped.as_bytes().to_vec(),
    );
    let mut regen = wrapped.as_bytes().to_vec();
    regen[8] = 2;
    wrap_case("generation changed", Domain::PASTE, "AbCdEfGh1234", regen);
    wrap_case(
        "truncated",
        Domain::PASTE,
        "AbCdEfGh1234",
        wrapped.as_bytes()[..80].to_vec(),
    );
    let mut flipped = wrapped.as_bytes().to_vec();
    flipped[60] ^= 0x80;
    wrap_case(
        "flipped ciphertext bit",
        Domain::PASTE,
        "AbCdEfGh1234",
        flipped,
    );
    let mut zero_gen = wrapped.as_bytes().to_vec();
    zero_gen[5..9].copy_from_slice(&[0; 4]);
    wrap_case("generation zero", Domain::PASTE, "AbCdEfGh1234", zero_gen);
    Ok(())
}

fn keyring_negative(out: &mut Vec<Value>) -> Result<(), SealError> {
    let id_full = synth("keyring id 2 of 3 shares");
    let mut id = [0u8; keyring::ID_LEN];
    id.copy_from_slice(&id_full[..keyring::ID_LEN]);
    let share_text = keyring::format_share(&id, 2, 3, 1, &synth("share 2 of 3 shares 1"))?;
    let mut bad_check = share_text.to_string();
    let last = bad_check
        .pop()
        .map_or('A', |c| if c == 'A' { 'B' } else { 'A' });
    bad_check.push(last);
    let parsed_ok = keyring::parse_share(bad_check.as_bytes()).map(|share| share.verify(&id));
    out.push(json!({
        "format": "share",
        "case": "a share with a bad checksum",
        "keyring_id": hex(&id),
        "text": bad_check,
        "error": match parsed_ok { Ok(true) => "none", Ok(false) => "auth_failed", Err(e) => e.code() },
    }));
    let wrong_set = [
        (1u8, synth("share 2 of 3 shares 1")),
        (2u8, synth("share 2 of 3 shares 1")),
    ];
    out.push(json!({
        "format": "share",
        "case": "a share set that does not unwrap (share 2 replaced by share 1's secret)",
        "keyring_id": hex(&id),
        "shares": wrong_set.iter().map(|(i, s)| json!({"index": i, "secret": hex(s)})).collect::<Vec<_>>(),
        "error": "auth_failed",
    }));
    let mut disordered = body_entries("negative")?;
    let (first, second) = disordered.split_at_mut(keyring::ENTRY_LEN);
    first.swap_with_slice(&mut second[..keyring::ENTRY_LEN]);
    out.push(json!({
        "format": "keyring_body",
        "case": "a body entry out of order",
        "body_plain": hex(&disordered),
        "error": keyring::validate_body(&disordered).err().map_or("none", SealError::code),
    }));
    Ok(())
}

fn negative_cases() -> Out {
    let mut out = Vec::new();
    dxs1_negative(&mut out)?;
    dxw1_negative(&mut out)?;
    keyring_negative(&mut out)?;
    Ok(Value::Array(out))
}

pub fn document() -> Result<Value, SealError> {
    Ok(json!({
        "name": "doxland storage-v1 vectors",
        "contract": "docs/crypto/STORAGE.md",
        "synthetic": "every key, nonce and id is SHA-256(\"doxland storage-v1 vector \" || label), truncated where shorter",
        "encoding": "hex unless stated; integers big-endian",
        "constants": constants(),
        "dxw1": dxw1_cases()?,
        "dxs1": dxs1_cases()?,
        "keyring": keyring_cases()?,
        "tags": tag_cases()?,
        "search": search_cases()?,
        "proto": proto_cases()?,
        "negative": negative_cases()?,
        "media_files": crate::media::vectors()?,
        "capabilities": crate::capabilities::vectors()?,
    }))
}

pub fn write(dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let doc = document()?;
    let mut text = serde_json::to_string_pretty(&doc)?;
    text.push('\n');
    let path = dir.join("storage-v1.json");
    std::fs::write(&path, text)?;
    Ok(path)
}

pub fn main() -> ExitCode {
    let dir = std::env::args_os().nth(1).map_or_else(
        || {
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../docs/vectors"
            ))
        },
        PathBuf::from,
    );
    match write(&dir) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
