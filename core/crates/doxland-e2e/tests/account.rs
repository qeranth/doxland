#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use doxland_e2e::account::{
    self, AccountKeys, ENTRY_ARMOR_CHARS, ENTRY_LEN, EntryRecord, USER_LEN,
};
use serde_json::Value;

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../docs/vectors/account-v1.json"
);

fn load() -> Value {
    serde_json::from_str(&std::fs::read_to_string(FILE).unwrap()).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    unhex(text).try_into().unwrap()
}

fn user(value: &Value) -> [u8; USER_LEN] {
    account::parse_user(value.as_str().unwrap()).unwrap()
}

#[test]
fn derivations_reproduce() {
    let doc = load();
    let web_login: [u8; 32] = array(doc["constants"]["web_login_key"].as_str().unwrap());
    for case in doc["derivations"].as_array().unwrap() {
        let keys = AccountKeys::derive(
            case["username_typed"].as_str().unwrap(),
            case["password"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(hex(keys.salt()), case["salt_u"].as_str().unwrap());
        assert_eq!(hex(keys.master()), case["mk"].as_str().unwrap());
        assert_eq!(hex(keys.auth_key()), case["auth_key"].as_str().unwrap());
        assert_eq!(hex(keys.vault_kek()), case["vault_kek"].as_str().unwrap());
        assert_eq!(keys.proof().as_str(), case["proof"].as_str().unwrap());
        let stored: [u8; 32] = array(case["verifier"].as_str().unwrap());
        assert!(account::verify_proof(
            &web_login,
            &user(&case["user"]),
            case["proof"].as_str().unwrap(),
            &stored
        ));
    }
    let names: Vec<&str> = doc["derivations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["mk"].as_str().unwrap())
        .collect();
    assert_eq!(names[1], names[2]);
}

#[test]
fn wraps_and_entries_open() {
    let doc = load();
    for wrap in doc["vault_wraps"].as_array().unwrap() {
        let kek: [u8; 32] = array(wrap["vault_kek"].as_str().unwrap());
        let opened = account::unwrap_vault(
            &kek,
            &user(&wrap["user"]),
            &unhex(wrap["wrap"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(hex(opened.as_slice()), wrap["vk"].as_str().unwrap());
        let again = account::wrap_vault(
            &kek,
            &user(&wrap["user"]),
            &opened,
            array(wrap["nonce"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(hex(&again), wrap["wrap"].as_str().unwrap());
    }
    for entry in doc["entries"].as_array().unwrap() {
        let vk: [u8; 32] = array(entry["vault_key"].as_str().unwrap());
        let root: [u8; 32] = array(entry["root_id"].as_str().unwrap());
        let armored = entry["armored"].as_str().unwrap();
        assert_eq!(armored.len(), ENTRY_ARMOR_CHARS);
        let bytes = account::dearmor_entry(armored).unwrap();
        assert_eq!(bytes.len(), ENTRY_LEN);
        let record =
            account::open_entry(&vk, &user(&entry["user"]), &root, bytes.as_slice()).unwrap();
        assert_eq!(hex(&record.to_bytes()), entry["record"].as_str().unwrap());
        assert_eq!(hex(&record.ikm()), entry["ikm"].as_str().unwrap());
        assert_eq!(record.title().unwrap().as_str(), "grocery list ✓");
        let parsed = EntryRecord::parse(&unhex(entry["record"].as_str().unwrap())).unwrap();
        let sealed = account::seal_entry(
            &vk,
            &user(&entry["user"]),
            &root,
            &parsed,
            array(entry["nonce"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(hex(&sealed), entry["entry"].as_str().unwrap());
    }
}

#[test]
fn negatives_fail() {
    let doc = load();
    for case in doc["negative"].as_array().unwrap() {
        let failed = match case["format"].as_str().unwrap() {
            "entry" => {
                let vk: [u8; 32] = array(case["vault_key"].as_str().unwrap());
                let root: [u8; 32] = array(case["root_id"].as_str().unwrap());
                account::open_entry(
                    &vk,
                    &user(&case["user"]),
                    &root,
                    &unhex(case["entry"].as_str().unwrap()),
                )
                .is_err()
            }
            "vault_wrap" => {
                let kek: [u8; 32] = array(case["vault_kek"].as_str().unwrap());
                account::unwrap_vault(
                    &kek,
                    &user(&case["user"]),
                    &unhex(case["wrap"].as_str().unwrap()),
                )
                .is_err()
            }
            other => panic!("unknown format {other}"),
        };
        assert!(failed, "{}", case["case"]);
        assert_eq!(case["error"], "decrypt");
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").unwrap();
        out
    })
}
