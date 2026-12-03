#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use doxland_e2e::{
    ArgonParams, Envelope, EnvelopeRandom, Error, LinkSecret, MasterKey, Mode, Opened, Passphrase,
    PasteInput, PasteKey, Protection, ReviewToken, Secret, armor, body_len, comment_body_len,
    dearmor, envelope_id, open_text, padme, parse_comment, parse_fragment, parse_paste,
    review_comment, review_paste, validate_envelope,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/vectors");

fn load(name: &str) -> Value {
    let text = std::fs::read_to_string(format!("{DIR}/{name}")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0);
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").unwrap();
        out
    })
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} missing"))
}

fn usize_of(value: &Value, key: &str) -> usize {
    usize::try_from(value[key].as_u64().unwrap()).unwrap()
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    unhex(text).try_into().unwrap()
}

fn content_of(case: &Value) -> String {
    if let Some(text) = case["content"].as_str() {
        return text.to_owned();
    }
    let rule = &case["content_pattern"];
    let repeat = str_of(rule, "repeat");
    let bytes = usize_of(rule, "bytes");
    repeat.repeat(bytes / repeat.len() + 1)[..bytes].to_owned()
}

fn apply(bytes: &[u8], ops: &Value) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for op in ops.as_array().unwrap() {
        match str_of(op, "op") {
            "flip" => {
                let bit = u32::try_from(op["bit"].as_u64().unwrap()).unwrap();
                out[usize_of(op, "at")] ^= 1 << bit;
            }
            "splice" => {
                let at = usize_of(op, "at");
                let delete = usize_of(op, "delete");
                out.splice(at..at + delete, unhex(str_of(op, "insert_hex")));
            }
            "swap" => {
                let (a, b, len) = (usize_of(op, "a"), usize_of(op, "b"), usize_of(op, "len"));
                let (left, right) = out.split_at_mut(b);
                left[a..a + len].swap_with_slice(&mut right[..len]);
            }
            "zeros" => {
                let at = usize_of(op, "at");
                let len = usize_of(op, "len");
                out.splice(at..at, std::iter::repeat_n(0, len));
            }
            other => panic!("unknown op {other}"),
        }
    }
    out
}

struct Suite {
    main: Value,
    large: Value,
    pastes: HashMap<String, Value>,
    envelopes: HashMap<String, Vec<u8>>,
    keys: HashMap<String, PasteKey>,
}

fn passphrase(case: &Value) -> Option<Passphrase> {
    case["passphrase"]
        .as_str()
        .map(|text| Passphrase::new(text).unwrap())
}

fn mode_of(name: &str) -> Mode {
    match name {
        "key" => Mode::Key,
        "key_passphrase" => Mode::KeyPassphrase,
        "passphrase" => Mode::Passphrase,
        other => panic!("mode {other}"),
    }
}

fn reseal(case: &Value, envelopes: &HashMap<String, Vec<u8>>) -> (PasteKey, Vec<u8>) {
    let mode = mode_of(str_of(case, "mode"));
    let master = case["master_key"]
        .as_str()
        .map(|text| MasterKey::parse(text).unwrap());
    let pass = passphrase(case);
    let params = case["argon2id"].as_object().map(|argon| {
        let m = u32::try_from(argon["m_kib"].as_u64().unwrap()).unwrap();
        let t = u32::try_from(argon["t"].as_u64().unwrap()).unwrap();
        ArgonParams::new(mode, m, t).unwrap()
    });
    let protection = match (&master, &pass, params) {
        (Some(key), None, None) => Protection::Key(key),
        (Some(key), Some(pass), Some(params)) => Protection::KeyPassphrase(key, pass, params),
        (None, Some(pass), Some(params)) => Protection::Passphrase(pass, params),
        _ => panic!("protection"),
    };
    let key = PasteKey::create(&protection, array(str_of(case, "paste_salt_hex"))).unwrap();
    let input = &case["input"];
    let content = content_of(case);
    let previous = case["previous"]
        .as_str()
        .map(|name| envelopes[name].as_slice());
    let envelope = key
        .seal(
            &PasteInput {
                content: &content,
                title: str_of(input, "title"),
                syntax: str_of(input, "syntax"),
                expires_at: input["expires_at"].as_u64().unwrap(),
                burn_after_read: input["burn_after_read"].as_bool().unwrap(),
            },
            previous,
            &EnvelopeRandom {
                envelope_salt: array(str_of(case, "envelope_salt_hex")),
                nonce_prefix: array(str_of(case, "nonce_prefix_hex")),
            },
        )
        .unwrap();
    (key, envelope)
}

impl Suite {
    fn new() -> Self {
        let main = load("e2e-v2.json");
        let large = load("e2e-v2-large.json");
        let mut suite = Self {
            pastes: HashMap::new(),
            envelopes: HashMap::new(),
            keys: HashMap::new(),
            main,
            large,
        };
        for case in suite.main["pastes"].as_array().unwrap().clone() {
            let name = str_of(&case, "name").to_owned();
            let (key, sealed) = reseal(&case, &suite.envelopes);
            let stored = case["armored"]
                .as_str()
                .map(|text| dearmor(text).unwrap())
                .or_else(|| {
                    case["armored_in"]
                        .as_str()
                        .map(|_| dearmor(str_of(&suite.large["armored"], &name)).unwrap())
                });
            if let Some(stored) = stored {
                assert_eq!(
                    sealed, stored,
                    "{name}: sealing is deterministic and byte exact"
                );
            }
            assert_eq!(
                hex(&envelope_id(&sealed)),
                str_of(&case, "envelope_id_hex"),
                "{name}"
            );
            assert_eq!(sealed.len(), usize_of(&case, "envelope_len"), "{name}");
            suite.keys.insert(name.clone(), key);
            suite.envelopes.insert(name.clone(), sealed);
            suite.pastes.insert(name, case);
        }
        suite
    }

    fn now(&self, case: &Value) -> u64 {
        case["now"]
            .as_u64()
            .unwrap_or_else(|| self.main["now"].as_u64().unwrap())
    }
}

fn expect_error(result: Result<(), Error>, case: &Value) {
    let name = str_of(case, "name");
    let error = result.expect_err(name);
    assert_eq!(error.code(), str_of(&case["expect"], "error"), "{name}");
    assert_eq!(
        error.public().code(),
        str_of(&case["expect"], "public"),
        "{name}"
    );
}

#[test]
fn every_vector_holds() {
    let suite = Suite::new();
    positive_pastes(&suite);
    positive_comments_histories_reviews(&suite);
    links_and_sizes(&suite);
    for case in suite.main["negative"].as_array().unwrap() {
        negative(&suite, case);
    }
}

fn positive_pastes(suite: &Suite) {
    for (name, case) in &suite.pastes {
        let envelope = &suite.envelopes[name];
        let parsed = parse_paste(envelope).unwrap();
        let intermediate = &case["intermediate"];
        assert_eq!(
            hex(parsed.header_bytes()),
            str_of(intermediate, "header_hex"),
            "{name}"
        );
        assert_eq!(
            hex(parsed.commitment()),
            str_of(intermediate, "commitment_hex"),
            "{name}"
        );
        assert_eq!(
            hex(&parsed.header.context()),
            str_of(intermediate, "context_hex"),
            "{name}"
        );
        let fragment = parse_fragment(str_of(case, "fragment")).unwrap();
        let pass = passphrase(case);
        let opened =
            open_text(&armor(envelope), &fragment, pass.as_ref(), suite.now(case)).unwrap();
        let Opened::V2(opened) = opened else {
            panic!("{name}: v2 expected")
        };
        let expected = &case["expected"];
        assert_eq!(opened.title.as_str(), str_of(expected, "title"), "{name}");
        assert_eq!(opened.syntax.as_str(), str_of(expected, "syntax"), "{name}");
        assert_eq!(
            opened.expires_at,
            expected["expires_at"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            opened.burn_after_read,
            expected["burn_after_read"].as_bool().unwrap()
        );
        assert_eq!(
            opened.content.len(),
            usize_of(expected, "content_len"),
            "{name}"
        );
        assert_eq!(
            hex(&Sha256::digest(opened.content.as_bytes())),
            str_of(expected, "content_sha256_hex"),
            "{name}"
        );
        assert_eq!(opened.content.as_str(), content_of(case), "{name}");
        assert_eq!(
            opened.revision,
            u32::try_from(case["revision"].as_u64().unwrap()).unwrap()
        );
        assert_eq!(hex(&opened.parent), str_of(case, "parent_hex"), "{name}");
        let derived = PasteKey::derive(
            &parsed.header,
            &match (&fragment.secret, &pass) {
                (Some(LinkSecret::Key(key)), None) => Secret::Key(key),
                (Some(LinkSecret::Key(key)), Some(pass)) => Secret::KeyPassphrase(key, pass),
                (Some(LinkSecret::Passphrase(anchor)), Some(pass)) => {
                    Secret::Passphrase(pass, *anchor)
                }
                _ => panic!("{name}: secret"),
            },
        )
        .unwrap();
        assert_eq!(derived.context(), suite.keys[name].context());
    }
}

fn positive_comments_histories_reviews(suite: &Suite) {
    for case in suite.main["comments"].as_array().unwrap() {
        let name = str_of(case, "name");
        let key = &suite.keys[str_of(case, "paste")];
        let bytes = dearmor(str_of(case, "armored")).unwrap();
        let opened = key.open_comment(&bytes).unwrap();
        assert_eq!(opened.text.as_str(), str_of(case, "expected"), "{name}");
        assert_eq!(hex(&opened.id), str_of(case, "comment_id_hex"), "{name}");
        let revision = &suite.envelopes[str_of(case, "revision")];
        assert_eq!(opened.paste_envelope_id, envelope_id(revision), "{name}");
        let resealed = key
            .seal_comment(
                revision,
                str_of(case, "input"),
                array(str_of(case, "nonce_hex")),
            )
            .unwrap();
        assert_eq!(resealed, bytes, "{name}");
        let parsed = parse_comment(&bytes).unwrap();
        assert_eq!(
            hex(parsed.header_bytes()),
            str_of(case, "header_hex"),
            "{name}"
        );
        assert!(matches!(
            validate_envelope(&bytes),
            Ok(Envelope::Comment(_))
        ));
    }
    for case in suite.main["histories"].as_array().unwrap() {
        let key = &suite.keys[str_of(case, "paste")];
        let list = history_list(suite, case);
        let ids = key.verify_history(&list).unwrap();
        assert_eq!(ids.len(), list.len());
        for (index, revision) in list.iter().enumerate() {
            if let Some(bytes) = revision {
                assert_eq!(ids[index], Some(envelope_id(bytes)));
            } else if let Some(name) = case["attested"][index].as_str() {
                assert_eq!(ids[index], Some(envelope_id(&suite.envelopes[name])));
            } else {
                assert_eq!(ids[index], None);
            }
        }
    }
    let comments: HashMap<&str, Vec<u8>> = suite.main["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (str_of(c, "name"), dearmor(str_of(c, "armored")).unwrap()))
        .collect();
    for case in suite.main["reviews"].as_array().unwrap() {
        let token = ReviewToken::parse(str_of(case, "token")).unwrap();
        if let Some(comment) = case["comment"].as_str() {
            let opened = review_comment(&token, &comments[comment]).unwrap();
            assert_eq!(opened.text.as_str(), str_of(case, "expected"));
        } else {
            let opened = review_paste(&token, &suite.envelopes[str_of(case, "paste")]).unwrap();
            assert_eq!(
                hex(&Sha256::digest(opened.content.as_bytes())),
                str_of(case, "expected_content_sha256_hex")
            );
        }
    }
    for case in suite.main["v1"].as_array().unwrap() {
        let fragment = parse_fragment(str_of(case, "fragment")).unwrap();
        let opened = open_text(str_of(case, "text"), &fragment, None, 0).unwrap();
        let Opened::V1(text) = opened else {
            panic!("v1 expected")
        };
        assert_eq!(text.as_str(), str_of(case, "expected"));
    }
}

fn links_and_sizes(suite: &Suite) {
    let links = &suite.main["links"];
    for case in links["valid"].as_array().unwrap() {
        let fragment = parse_fragment(str_of(case, "fragment")).unwrap();
        let kind = match fragment.secret {
            None => None,
            Some(LinkSecret::V1(_)) => Some("v1"),
            Some(LinkSecret::Key(_)) => Some("key"),
            Some(LinkSecret::Passphrase(_)) => Some("passphrase"),
        };
        assert_eq!(kind, case["secret"].as_str(), "{case}");
        let pin = fragment.pin.map(|p| armor(&p));
        assert_eq!(pin.as_deref(), case["pin"].as_str(), "{case}");
    }
    for case in links["invalid"].as_array().unwrap() {
        let text = case.as_str().unwrap();
        assert_eq!(parse_fragment(text).err(), Some(Error::Link), "{text}");
    }
    let sizes = &suite.main["sizes"];
    for pair in sizes["padme"].as_array().unwrap() {
        assert_eq!(padme(usize_from(&pair[0])), usize_from(&pair[1]));
    }
    for pair in sizes["body_len_from_content_len"].as_array().unwrap() {
        assert_eq!(body_len(usize_from(&pair[0])), usize_from(&pair[1]));
    }
    for pair in sizes["comment_body_len_from_text_len"].as_array().unwrap() {
        assert_eq!(comment_body_len(usize_from(&pair[0])), usize_from(&pair[1]));
    }
}

fn history_list<'a>(suite: &'a Suite, case: &Value) -> Vec<Option<&'a [u8]>> {
    case["envelopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().map(|name| suite.envelopes[name].as_slice()))
        .collect()
}

fn usize_from(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn base_bytes(suite: &Suite, case: &Value) -> Vec<u8> {
    if let Some(text) = case["armored"].as_str() {
        return dearmor(text).unwrap();
    }
    if let Some(text) = case["text"].as_str() {
        return text.as_bytes().to_vec();
    }
    apply(&suite.envelopes[str_of(case, "base")], &case["ops"])
}

fn negative(suite: &Suite, case: &Value) {
    let name = str_of(case, "name");
    match str_of(case, "operation") {
        "open" => {
            let text = case["text"]
                .as_str()
                .map_or_else(|| armor(&base_bytes(suite, case)), str::to_owned);
            let base = case["base"].as_str().map(|b| &suite.pastes[b]);
            let fragment_text = case["fragment"]
                .as_str()
                .or_else(|| base.map(|b| str_of(b, "fragment")))
                .unwrap();
            let pass_text = if case.get("passphrase").is_some() {
                case["passphrase"].as_str()
            } else {
                base.and_then(|b| b["passphrase"].as_str())
            };
            let pass = pass_text.map(|p| Passphrase::new(p).unwrap());
            let fragment = parse_fragment(fragment_text).unwrap();
            expect_error(
                open_text(&text, &fragment, pass.as_ref(), suite.now(case)).map(|_| ()),
                case,
            );
            if let Some(armored) = case["armored"].as_str() {
                let owner = suite.pastes.iter().find(|(_, paste)| {
                    str_of(paste, "fragment") == fragment_text
                        && paste["passphrase"].as_str() == pass_text
                });
                if let Some((owner, _)) = owner {
                    assert!(
                        suite.keys[owner]
                            .review_token(&dearmor(armored).unwrap())
                            .is_err(),
                        "{name}: a review token is never built for an envelope that does not open"
                    );
                }
            }
        }
        "validate" => {
            expect_error(
                validate_envelope(&base_bytes(suite, case))
                    .map(|_| ())
                    .map_err(Error::Invalid),
                case,
            );
        }
        "comment" => {
            let key = &suite.keys[str_of(case, "paste")];
            let bytes = case["armored"].as_str().map_or_else(
                || {
                    let base = suite.main["comments"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|c| c["name"] == case["base_comment"])
                        .unwrap();
                    apply(&dearmor(str_of(base, "armored")).unwrap(), &case["ops"])
                },
                |text| dearmor(text).unwrap(),
            );
            expect_error(key.open_comment(&bytes).map(|_| ()), case);
            assert!(
                key.comment_review_token(&bytes).is_err(),
                "{name}: a review token is never built for a comment that does not open"
            );
        }
        "history" => {
            let key = &suite.keys[str_of(case, "paste")];
            let list = history_list(suite, case);
            expect_error(key.verify_history(&list).map(|_| ()), case);
        }
        "review" | "review_comment" => {
            let result = ReviewToken::parse(str_of(case, "token")).and_then(|token| {
                if str_of(case, "operation") == "review" {
                    review_paste(&token, &suite.envelopes[str_of(case, "envelope")]).map(|_| ())
                } else {
                    let base = suite.main["comments"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|c| c["name"] == case["comment"])
                        .unwrap();
                    review_comment(&token, &dearmor(str_of(base, "armored")).unwrap()).map(|_| ())
                }
            });
            expect_error(result, case);
        }
        other => panic!("{name}: unknown operation {other}"),
    }
}

#[test]
fn v1_vectors_open_through_the_reference() {
    let v1 = load("e2e.json");
    for case in v1["vectors"].as_array().unwrap() {
        let key = MasterKey::new(Zeroizing::new(array(str_of(case, "fragment_key_hex"))));
        let pass = passphrase(case);
        let opened = doxland_e2e::v1::open(str_of(case, "envelope"), &key, pass.as_ref()).unwrap();
        assert_eq!(opened.as_str(), str_of(case, "plaintext"));
    }
}
