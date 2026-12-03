use std::path::{Path, PathBuf};

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::account::{
    self, AccountKeys, ENTRY_LEN, ENTRY_RECORD_LEN, EntryRecord, FORMAT_VERSION, USER_LEN,
};
use crate::error::Error;
use crate::kdf::Mode;
use crate::limits::{ANCHOR_LEN, ID_LEN, KEY_LEN, NONCE_LEN};
use crate::records::title_record;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
            out
        })
}

fn synth(label: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"doxland account-v1 vector ");
    hasher.update(label.as_bytes());
    hasher.finalize().into()
}

fn nonce(label: &str) -> [u8; NONCE_LEN] {
    let full = synth(label);
    let mut out = [0u8; NONCE_LEN];
    out.copy_from_slice(&full[..NONCE_LEN]);
    out
}

const USER_A: &str = "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b";
const USER_B: &str = "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c";

fn derivations(web_login: &[u8; KEY_LEN]) -> Result<Vec<Value>, Error> {
    let user = account::parse_user(USER_A)?;
    let cases = [
        ("ascii", "ayla_dev", "correct horse battery".to_owned()),
        ("unicode nfc", "Deniz_Ops", "şifre-ğüç-caf\u{e9}".to_owned()),
        (
            "unicode nfd",
            "deniz_ops",
            "şifre-ğüç-cafe\u{301}".to_owned(),
        ),
        ("10 code points", "zoe", "ten chars!".to_owned()),
        ("128 code points", "mert_codes_2026", "ü".repeat(128)),
        (
            "emoji and cjk",
            "user_24_characters_long_",
            "パスワード🔑🔑 long enough".to_owned(),
        ),
    ];
    let mut out = Vec::new();
    for (name, username, password) in cases {
        let keys = AccountKeys::derive(username, &password)?;
        let normalized = account::normalize_password(&password)?;
        out.push(json!({
            "name": name,
            "username_typed": username,
            "username": account::fold_username(username)?,
            "password": password,
            "password_nfc_hex": hex(&normalized),
            "salt_u": hex(keys.salt()),
            "mk": hex(keys.master()),
            "auth_key": hex(keys.auth_key()),
            "vault_kek": hex(keys.vault_kek()),
            "proof": keys.proof().as_str(),
            "user": USER_A,
            "verifier": hex(&account::verifier(web_login, &user, keys.auth_key())?),
        }));
    }
    Ok(out)
}

fn entry_cases(vault_key: &[u8; KEY_LEN]) -> Result<Vec<Value>, Error> {
    let user = account::parse_user(USER_A)?;
    let root = synth("root id");
    let title = title_record("grocery list ✓").ok_or(Error::Decrypt)?;
    let key = synth("entry K");
    let argon = synth("entry A");
    let mut anchor = [0u8; ANCHOR_LEN];
    anchor.copy_from_slice(&synth("entry anchor")[..ANCHOR_LEN]);
    let records = [
        (
            "mode 1",
            EntryRecord::new(Mode::Key, Some(&key), None, None, 0, &title)?,
        ),
        (
            "mode 2",
            EntryRecord::new(
                Mode::KeyPassphrase,
                Some(&key),
                Some(&argon),
                None,
                1,
                &title,
            )?,
        ),
        (
            "mode 3",
            EntryRecord::new(
                Mode::Passphrase,
                None,
                Some(&argon),
                Some(&anchor),
                2,
                &title,
            )?,
        ),
    ];
    let mut out = Vec::new();
    for (name, record) in records {
        let n = nonce(&format!("entry nonce {name}"));
        let sealed = account::seal_entry(vault_key, &user, &root, &record, n)?;
        out.push(json!({
            "name": name,
            "user": USER_A,
            "root_id": hex(&root),
            "vault_key": hex(vault_key),
            "entry_info": hex(&account::entry_info(&root)),
            "entry_key": hex(account::entry_key(vault_key, &user, &root)?.as_slice()),
            "aad": hex(&account::entry_aad(&user, &root)),
            "nonce": hex(&n),
            "record": hex(&record.to_bytes()),
            "ikm": hex(&record.ikm()),
            "entry": hex(&sealed),
            "armored": account::armor_entry(&sealed)?,
        }));
    }
    Ok(out)
}

fn forge_entry(
    vault_key: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    root: &[u8; ID_LEN],
    record: &[u8],
) -> Result<Vec<u8>, Error> {
    let key = account::entry_key(vault_key, user, root)?;
    let n = nonce("forged entry");
    let mut out = Vec::with_capacity(ENTRY_LEN);
    out.extend_from_slice(&account::ENTRY_MAGIC);
    out.push(FORMAT_VERSION);
    out.extend_from_slice(&n);
    out.extend_from_slice(record);
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached(
            (&n).into(),
            &account::entry_aad(user, root),
            (&mut out[5 + NONCE_LEN..]).into(),
        )
        .map_err(|_| Error::Decrypt)?;
    out.extend_from_slice(&tag);
    Ok(out)
}

fn negatives(vault_key: &[u8; KEY_LEN], good: &Value) -> Result<Vec<Value>, Error> {
    let user = account::parse_user(USER_A)?;
    let root = synth("root id");
    let other_root = synth("other root id");
    let entry = good["entry"].as_str().ok_or(Error::Decrypt)?;
    let entry: Vec<u8> = (0..entry.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&entry[i..i + 2], 16).ok())
        .collect();
    let mut out = Vec::new();
    let mut push = |case: &str, user_text: &str, root: &[u8; ID_LEN], bytes: &[u8]| {
        let parsed_user = account::parse_user(user_text).unwrap_or([0; USER_LEN]);
        let error = account::open_entry(vault_key, &parsed_user, root, bytes)
            .err()
            .map_or("none", Error::code);
        out.push(json!({
            "format": "entry",
            "case": case,
            "user": user_text,
            "root_id": hex(root),
            "vault_key": hex(vault_key),
            "entry": hex(bytes),
            "error": error,
        }));
    };
    push("moved to another paste", USER_A, &other_root, &entry);
    push("moved to another user", USER_B, &root, &entry);
    for (case, index) in [
        ("flipped nonce bit", 7usize),
        ("flipped ciphertext bit", 100),
        ("flipped tag bit", ENTRY_LEN - 1),
    ] {
        let mut flipped = entry.clone();
        flipped[index] ^= 0x01;
        push(case, USER_A, &root, &flipped);
    }
    push("truncated", USER_A, &root, &entry[..ENTRY_LEN - 1]);
    let mut extended = entry.clone();
    extended.push(0);
    push("extended", USER_A, &root, &extended);
    let title = title_record("t").ok_or(Error::Decrypt)?;
    let base = |mode: u8, key: u8, argon: u8, anchor: u8| {
        let mut record = vec![0u8; ENTRY_RECORD_LEN];
        record[0] = FORMAT_VERSION;
        record[1] = mode;
        record[2..34].fill(key);
        record[34..66].fill(argon);
        record[66..82].fill(anchor);
        record[86..].copy_from_slice(&title);
        record
    };
    let forged = [
        ("mode 1 with an Argon2id output", base(1, 1, 2, 0)),
        ("mode 1 with an anchor", base(1, 1, 0, 3)),
        ("mode 1 without a key", base(1, 0, 0, 0)),
        ("mode 2 without an Argon2id output", base(2, 1, 0, 0)),
        ("mode 3 with a key", base(3, 1, 2, 3)),
        ("mode 3 without an anchor", base(3, 0, 2, 0)),
        ("unknown mode", base(4, 1, 0, 0)),
        ("unknown record version", {
            let mut record = base(1, 1, 0, 0);
            record[0] = 2;
            record
        }),
        ("bad title record", {
            let mut record = base(1, 1, 0, 0);
            record[86] = 0xff;
            record
        }),
    ];
    for (case, record) in forged {
        let bytes = forge_entry(vault_key, &user, &root, &record)?;
        push(case, USER_A, &root, &bytes);
    }
    Ok(out)
}

pub fn document() -> Result<Value, Error> {
    let web_login = synth("web.login purpose key");
    let derivations = derivations(&web_login)?;
    let user = account::parse_user(USER_A)?;
    let vault_key = synth("vault key VK");
    let first_kek = synth("vault kek one");
    let second_kek = synth("vault kek two");
    let wrap_nonce = nonce("vault wrap");
    let wrap = account::wrap_vault(&first_kek, &user, &vault_key, wrap_nonce)?;
    let rewrap = account::wrap_vault(&second_kek, &user, &vault_key, nonce("vault rewrap"))?;
    let entries = entry_cases(&vault_key)?;
    let mut negative = negatives(&vault_key, &entries[0])?;
    let wrong = account::unwrap_vault(&second_kek, &user, &wrap)
        .err()
        .map_or("none", Error::code);
    negative.push(json!({
        "format": "vault_wrap",
        "case": "a wrong password (another vault_kek)",
        "user": USER_A,
        "vault_kek": hex(&second_kek),
        "wrap": hex(&wrap),
        "error": wrong,
    }));
    let moved = account::unwrap_vault(&first_kek, &account::parse_user(USER_B)?, &wrap)
        .err()
        .map_or("none", Error::code);
    negative.push(json!({
        "format": "vault_wrap",
        "case": "a wrap copied to another user",
        "user": USER_B,
        "vault_kek": hex(&first_kek),
        "wrap": hex(&wrap),
        "error": moved,
    }));
    Ok(json!({
        "name": "doxland account-v1 vectors",
        "contract": "docs/crypto/E2E-V2.md §25",
        "synthetic": "every key, nonce and id is SHA-256(\"doxland account-v1 vector \" || label), truncated where shorter",
        "constants": {
            "label_prefix": "doxland-account-v1 ",
            "labels_hex": {
                "salt": hex(&account::label("salt")),
                "auth": hex(&account::label("auth")),
                "vault": hex(&account::label("vault")),
                "entry": hex(&account::label("entry")),
                "verifier": hex(&account::label("verifier")),
            },
            "argon2id": {"m_kib": account::ACCOUNT_ARGON_M_KIB, "t": account::ACCOUNT_ARGON_T, "p": 1, "version": 19, "length": 32},
            "proof_chars": account::PROOF_CHARS,
            "vault_wrap_len": account::VAULT_WRAP_LEN,
            "entry_record_len": ENTRY_RECORD_LEN,
            "entry_len": ENTRY_LEN,
            "entry_armor_chars": account::ENTRY_ARMOR_CHARS,
            "verifier_info": "doxland-web.login-v1 verifier\\0",
            "web_login_key": hex(&web_login),
        },
        "derivations": derivations,
        "vault_wraps": [
            {"name": "registration", "user": USER_A, "user_hex": hex(&user), "vault_kek": hex(&first_kek), "vk": hex(&vault_key), "nonce": hex(&wrap_nonce), "aad": hex(&account::vault_wrap_aad(&user)), "wrap": hex(&wrap)},
            {"name": "password change", "user": USER_A, "user_hex": hex(&user), "vault_kek": hex(&second_kek), "vk": hex(&vault_key), "nonce": hex(&nonce("vault rewrap")), "aad": hex(&account::vault_wrap_aad(&user)), "wrap": hex(&rewrap)},
        ],
        "entries": entries,
        "negative": negative,
    }))
}

pub fn write(dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let doc = document()?;
    let mut text = serde_json::to_string_pretty(&doc)?;
    text.push('\n');
    let path = dir.join("account-v1.json");
    std::fs::write(&path, text)?;
    Ok(path)
}
