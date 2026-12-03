#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use doxland_e2e::{
    ArgonParams, EnvelopeRandom, Error, LinkSecret, MasterKey, Mode, Opened, Passphrase,
    PasteInput, PasteKey, Protection, ReviewToken, armor, dearmor, envelope_id, open_text,
    parse_fragment, review_comment, review_paste,
};
use serde_json::Value;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../cli/internal/e2e/testdata/cli-envelopes-v2.json"
);

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect();
    bytes.try_into().unwrap()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    case[key].as_str().unwrap_or_else(|| panic!("{key}"))
}

fn key_for(case: &Value) -> PasteKey {
    let fragment = parse_fragment(text(case, "fragment")).unwrap();
    let passphrase = case["passphrase"]
        .as_str()
        .map(|p| Passphrase::new(p).unwrap());
    let salt = unhex::<32>(text(case, "paste_salt_hex"));
    let mode = match text(case, "mode") {
        "key" => Mode::Key,
        "key_passphrase" => Mode::KeyPassphrase,
        _ => Mode::Passphrase,
    };
    let params = || {
        let m = u32::try_from(case["m_kib"].as_u64().unwrap()).unwrap();
        let t = u32::try_from(case["t"].as_u64().unwrap()).unwrap();
        ArgonParams::new(mode, m, t).unwrap()
    };
    let master = match &fragment.secret {
        Some(LinkSecret::Key(key)) => Some(MasterKey::parse(&key.encode()).unwrap()),
        _ => None,
    };
    let protection = match (mode, &master, &passphrase) {
        (Mode::Key, Some(key), _) => Protection::Key(key),
        (Mode::KeyPassphrase, Some(key), Some(pass)) => {
            Protection::KeyPassphrase(key, pass, params())
        }
        (Mode::Passphrase, None, Some(pass)) => Protection::Passphrase(pass, params()),
        _ => panic!("protection"),
    };
    PasteKey::create(&protection, salt).unwrap()
}

#[test]
fn go_envelopes_open_and_reseal_byte_for_byte() {
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(FIXTURE).unwrap()).unwrap();
    assert_eq!(fixture["producer"], "go");
    let now = fixture["now"].as_u64().unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() >= 5);
    let mut sealed: HashMap<String, Vec<u8>> = HashMap::new();
    for case in cases {
        let name = text(case, "name");
        let armored = text(case, "armored");
        let fragment = parse_fragment(text(case, "fragment")).unwrap();
        let passphrase = case["passphrase"]
            .as_str()
            .map(|p| Passphrase::new(p).unwrap());
        let Opened::V2(opened) = open_text(armored, &fragment, passphrase.as_ref(), now).unwrap()
        else {
            panic!("{name}: v2 expected")
        };
        assert_eq!(opened.content.as_str(), text(case, "content"), "{name}");
        assert_eq!(
            opened.title.as_str(),
            text(case, "expected_title"),
            "{name}"
        );
        assert_eq!(opened.syntax.as_str(), text(case, "syntax"), "{name}");
        assert_eq!(opened.expires_at, case["expires_at"].as_u64().unwrap());
        assert_eq!(
            opened.burn_after_read,
            case["burn_after_read"].as_bool().unwrap()
        );
        let expires_at = case["expires_at"].as_u64().unwrap();
        if expires_at != 0 {
            assert_eq!(
                open_text(armored, &fragment, passphrase.as_ref(), expires_at).err(),
                Some(Error::Expired)
            );
        }
        let bytes = dearmor(armored).unwrap();
        assert_eq!(hex(&envelope_id(&bytes)), text(case, "envelope_id_hex"));
        let key = key_for(case);
        let previous = case["previous"].as_str().map(|p| sealed[p].clone());
        let resealed = key
            .seal(
                &PasteInput {
                    content: text(case, "content"),
                    title: text(case, "title"),
                    syntax: text(case, "syntax"),
                    expires_at,
                    burn_after_read: case["burn_after_read"].as_bool().unwrap(),
                },
                previous.as_deref(),
                &EnvelopeRandom {
                    envelope_salt: unhex(text(case, "envelope_salt_hex")),
                    nonce_prefix: unhex(text(case, "nonce_prefix_hex")),
                },
            )
            .unwrap();
        assert_eq!(
            armor(&resealed),
            armored,
            "{name}: Rust reseals the Go envelope"
        );
        let token = ReviewToken::parse(text(case, "review_token")).unwrap();
        assert_eq!(
            review_paste(&token, &bytes).unwrap().content.as_str(),
            text(case, "content")
        );
        assert_eq!(
            key.review_token(&bytes).unwrap().encode().as_str(),
            text(case, "review_token")
        );
        for comment in case["comments"].as_array().unwrap() {
            let raw = dearmor(text(comment, "armored")).unwrap();
            let opened = key.open_comment(&raw).unwrap();
            assert_eq!(opened.text.as_str(), text(comment, "expected"));
            assert_eq!(opened.paste_envelope_id, envelope_id(&bytes));
            let again = key
                .seal_comment(
                    &bytes,
                    text(comment, "text"),
                    unhex(text(comment, "nonce_hex")),
                )
                .unwrap();
            assert_eq!(armor(&again), text(comment, "armored"));
            let comment_token = key.comment_review_token(&raw).unwrap();
            assert_eq!(
                review_comment(&comment_token, &raw).unwrap().text.as_str(),
                text(comment, "expected")
            );
        }
        sealed.insert(name.to_owned(), bytes);
    }
    let first = &sealed["go_key_unicode"];
    let second = &sealed["go_key_revision"];
    let key = key_for(&cases[0]);
    let ids = key.verify_history(&[Some(first), Some(second)]).unwrap();
    assert_eq!(ids[1], Some(envelope_id(second)));
}

const BROWSER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../cli/internal/e2e/testdata/browser-envelopes-v2.json"
);

#[test]
fn typescript_envelopes_open_and_reseal_byte_for_byte() {
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(BROWSER).unwrap()).unwrap();
    assert_eq!(fixture["producer"], "typescript");
    let now = fixture["now"].as_u64().unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = text(case, "name");
        let fragment = parse_fragment(text(case, "fragment")).unwrap();
        let passphrase = case["passphrase"]
            .as_str()
            .map(|p| Passphrase::new(p).unwrap());
        let Opened::V2(opened) =
            open_text(text(case, "armored"), &fragment, passphrase.as_ref(), now).unwrap()
        else {
            panic!("{name}: v2 expected")
        };
        assert_eq!(opened.content.as_str(), text(case, "content"), "{name}");
        assert_eq!(
            opened.title.as_str(),
            text(case, "expected_title"),
            "{name}"
        );
        let first = dearmor(text(case, "armored")).unwrap();
        let parsed = doxland_e2e::parse_paste(&first).unwrap();
        let header = parsed.header;
        let master = match &fragment.secret {
            Some(LinkSecret::Key(key)) => Some(MasterKey::parse(&key.encode()).unwrap()),
            _ => None,
        };
        let protection = match (&master, &passphrase, header.argon) {
            (Some(key), None, None) => Protection::Key(key),
            (Some(key), Some(pass), Some(params)) => Protection::KeyPassphrase(key, pass, params),
            (None, Some(pass), Some(params)) => Protection::Passphrase(pass, params),
            _ => panic!("{name}: protection"),
        };
        let key = PasteKey::create(&protection, header.paste_salt).unwrap();
        let mut chain = vec![first.clone()];
        let mut previous: Option<Vec<u8>> = None;
        let mut contents = vec![text(case, "content").to_owned()];
        let mut armored = vec![text(case, "armored").to_owned()];
        for revision in case["revisions"].as_array().unwrap() {
            contents.push(text(revision, "content").to_owned());
            armored.push(text(revision, "armored").to_owned());
        }
        for (index, (content, expected)) in contents.iter().zip(&armored).enumerate() {
            let bytes = dearmor(expected).unwrap();
            let h = doxland_e2e::parse_paste(&bytes).unwrap().header;
            let resealed = key
                .seal(
                    &PasteInput {
                        content,
                        title: text(case, "title"),
                        syntax: text(case, "syntax"),
                        expires_at: case["expires_at"].as_u64().unwrap(),
                        burn_after_read: case["burn_after_read"].as_bool().unwrap(),
                    },
                    previous.as_deref(),
                    &EnvelopeRandom {
                        envelope_salt: h.envelope_salt,
                        nonce_prefix: h.nonce_prefix,
                    },
                )
                .unwrap();
            assert_eq!(&armor(&resealed), expected, "{name}: revision {index}");
            if index > 0 {
                chain.push(resealed.clone());
            }
            previous = Some(resealed);
        }
        let list: Vec<Option<&[u8]>> = chain.iter().map(|e| Some(e.as_slice())).collect();
        assert_eq!(key.verify_history(&list).unwrap().len(), chain.len());
        for comment in case["comments"].as_array().unwrap() {
            let raw = dearmor(text(comment, "armored")).unwrap();
            assert_eq!(
                key.open_comment(&raw).unwrap().text.as_str(),
                text(comment, "expected")
            );
            let nonce = doxland_e2e::parse_comment(&raw).unwrap().header.nonce;
            let again = key
                .seal_comment(&first, text(comment, "text"), nonce)
                .unwrap();
            assert_eq!(armor(&again), text(comment, "armored"), "{name}");
        }
        let token = ReviewToken::parse(text(case, "review_token")).unwrap();
        assert_eq!(
            review_paste(&token, &first).unwrap().content.as_str(),
            text(case, "content")
        );
        assert_eq!(
            key.review_token(&first).unwrap().encode().as_str(),
            text(case, "review_token")
        );
    }
}
