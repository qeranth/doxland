use doxland_seal::PurposeKey;
use doxland_seal::dxs1::{self, Binding};
use doxland_seal::registry::{Keying, Purpose};
use doxland_seal::tags::WebLogin;
use doxland_seal::{DataKey, EpochKey};
use serde_json::Value;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/vectors");

fn load(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{DIR}/{name}")).unwrap()).unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    hex::decode(value.as_str().unwrap()).unwrap()
}

fn array<const N: usize>(value: &Value) -> [u8; N] {
    bytes(value).try_into().unwrap()
}

#[test]
fn the_login_verifier_matches_the_account_vectors() {
    let doc = load("account-v1.json");
    let key = PurposeKey::from_bytes(array(&doc["constants"]["web_login_key"])).unwrap();
    let login = WebLogin::new(&key).unwrap();
    for case in doc["derivations"].as_array().unwrap() {
        let user: [u8; 16] = hex::decode(case["user"].as_str().unwrap().replace('-', ""))
            .unwrap()
            .try_into()
            .unwrap();
        let auth: [u8; 32] = array(&case["auth_key"]);
        assert_eq!(
            hex::encode(login.verifier(&user, &auth)),
            case["verifier"].as_str().unwrap()
        );
    }
}

#[test]
fn every_stored_dxs1_vector_opens_and_every_negative_fails() {
    let doc = load("storage-v1.json");
    let mut opened = 0;
    for case in doc["dxs1"].as_array().unwrap() {
        let Some(data) = case.get("data") else {
            continue;
        };
        let purpose =
            Purpose::by_id(u16::try_from(case["purpose"].as_u64().unwrap()).unwrap()).unwrap();
        let binding = Binding::new(
            case["table"].as_str().unwrap(),
            case["column"].as_str().unwrap(),
            case["row"].as_str().unwrap(),
            u32::try_from(case["version"].as_u64().unwrap()).unwrap(),
        );
        let sealed = bytes(&case["sealed"]);
        let plain = match purpose.keying {
            Keying::Data(_) => dxs1::open(
                &DataKey::from_bytes(array(&case["key"])).unwrap(),
                purpose,
                &binding,
                &sealed,
            ),
            Keying::Epoch(_) => dxs1::open_epoch(
                &EpochKey::from_bytes(array(&case["key"])).unwrap(),
                purpose,
                &binding,
                &sealed,
            ),
        }
        .unwrap();
        assert_eq!(plain.as_slice(), bytes(data).as_slice());
        opened += 1;
    }
    assert!(opened > 250);
    for case in doc["negative"].as_array().unwrap() {
        if case["format"] != "dxs1" {
            continue;
        }
        let purpose =
            Purpose::by_id(u16::try_from(case["purpose"].as_u64().unwrap()).unwrap()).unwrap();
        let binding = Binding::new(
            case["table"].as_str().unwrap(),
            case["column"].as_str().unwrap(),
            case["row"].as_str().unwrap(),
            u32::try_from(case["version"].as_u64().unwrap()).unwrap(),
        );
        let key = DataKey::from_bytes(array(&case["key"])).unwrap();
        let error = dxs1::open(&key, purpose, &binding, &bytes(&case["sealed"])).unwrap_err();
        assert_eq!(
            error.code(),
            case["error"].as_str().unwrap(),
            "{}",
            case["case"]
        );
    }
}

#[cfg(feature = "vectors")]
#[test]
fn the_storage_vectors_file_is_current() {
    let mut text =
        serde_json::to_string_pretty(&doxland_seal::vectors::document().unwrap()).unwrap();
    text.push('\n');
    let stored = std::fs::read_to_string(format!("{DIR}/storage-v1.json")).unwrap();
    assert!(
        text == stored,
        "docs/vectors/storage-v1.json is stale; regenerate it"
    );
}
