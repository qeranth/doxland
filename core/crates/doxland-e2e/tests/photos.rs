#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use doxland_e2e::photo::{
    ManifestRandom, PaddingHeader, PhotoRandom, PhotoRoot, normalize_alt, padding_variant,
    parse_photo_body, photo_envelope_id, review_photo, validate_manifest, validate_photo,
};
use doxland_e2e::{
    Error, LinkSecret, Passphrase, PasteKey, ReviewToken, Secret, dearmor, envelope_id,
    parse_fragment, parse_paste, validate_envelope,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/vectors");

fn load() -> Value {
    let text = std::fs::read_to_string(format!("{DIR}/e2e-v2.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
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

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} missing"))
}

fn number(value: &Value, key: &str) -> usize {
    usize::try_from(value[key].as_u64().unwrap()).unwrap()
}

fn array<const N: usize>(value: &Value, key: &str) -> [u8; N] {
    unhex(text(value, key)).try_into().unwrap()
}

fn image(rule: &Value) -> Vec<u8> {
    let block = unhex(text(rule, "repeat_hex"));
    let len = number(rule, "bytes");
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        out.extend_from_slice(&block);
    }
    out.truncate(len);
    assert_eq!(hex(&Sha256::digest(&out)), text(rule, "sha256_hex"));
    out
}

fn synth(name: &str, field: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 32);
    let mut counter = 0u32;
    while out.len() < len {
        let mut hasher = Sha256::new();
        hasher.update(b"doxland-e2e-v2 vectors\0");
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(field.as_bytes());
        hasher.update([0]);
        hasher.update(counter.to_be_bytes());
        out.extend_from_slice(&hasher.finalize());
        counter += 1;
    }
    out.truncate(len);
    out
}

fn paste_of(main: &Value, name: &str) -> (PasteKey, Vec<u8>) {
    let case = main["pastes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| text(case, "name") == name)
        .unwrap();
    let envelope = dearmor(text(case, "armored")).unwrap();
    let parsed = parse_paste(&envelope).unwrap();
    let fragment = parse_fragment(text(case, "fragment")).unwrap();
    let pass = case["passphrase"]
        .as_str()
        .map(|p| Passphrase::new(p).unwrap());
    let secret = match (&fragment.secret, &pass) {
        (Some(LinkSecret::Key(key)), None) => Secret::Key(key),
        (Some(LinkSecret::Key(key)), Some(pass)) => Secret::KeyPassphrase(key, pass),
        _ => panic!("{name}: secret"),
    };
    (PasteKey::derive(&parsed.header, &secret).unwrap(), envelope)
}

fn check_photo(root: &PhotoRoot, photo: &Value) {
    let att_id: [u8; 16] = array(photo, "att_id_hex");
    for variant in photo["variants"].as_array().unwrap() {
        let code = u8::try_from(variant["variant"].as_u64().unwrap()).unwrap();
        let bytes = image(&variant["image"]);
        let random = PhotoRandom {
            att_salt: array(variant, "att_salt_hex"),
            nonce_prefix: array(variant, "nonce_prefix_hex"),
        };
        let sealed = root.seal_variant(att_id, code, &bytes, &random).unwrap();
        assert_eq!(
            hex(&Sha256::digest(&sealed)),
            text(variant, "envelope_sha256_hex")
        );
        assert_eq!(sealed.len(), number(variant, "envelope_len"));
        let id = photo_envelope_id(&sealed);
        assert_eq!(hex(&id), text(variant, "envelope_id_hex"));
        assert_eq!(hex(&sealed[..65]), text(variant, "header_hex"));
        let parsed = validate_photo(&sealed).unwrap();
        assert_eq!(hex(parsed.commitment()), text(variant, "commitment_hex"));
        assert_eq!(*root.open_variant(&sealed, &id).unwrap(), bytes);
    }
}

#[test]
fn positive_photo_vectors_reseal_byte_for_byte() {
    let main = load();
    let photos = &main["photos"];
    for case in photos["positive"].as_array().unwrap() {
        let (paste, envelope) = paste_of(&main, text(case, "paste"));
        let revision = envelope_id(&envelope);
        assert_eq!(hex(&revision), text(case, "paste_envelope_id_hex"));
        let root = PhotoRoot::new(array(case, "root_hex")).unwrap();
        for photo in case["photos"].as_array().unwrap() {
            check_photo(&root, photo);
        }
        for item in case["envelopes"].as_array().unwrap() {
            let bytes = dearmor(text(item, "armored")).unwrap();
            assert_eq!(hex(&photo_envelope_id(&bytes)), text(item, "id_hex"));
        }
        let manifest = &case["manifest"];
        let stored = dearmor(text(manifest, "armored")).unwrap();
        let max = number(case, "max_count");
        let set = paste.open_manifest(&stored, &revision, max).unwrap();
        assert_eq!(
            hex(&set.encode(max).unwrap()),
            text(manifest, "photo_set_hex")
        );
        let random = ManifestRandom {
            manifest_salt: array(manifest, "manifest_salt_hex"),
            nonce: array(manifest, "nonce_hex"),
        };
        assert_eq!(
            paste.seal_manifest(&revision, &set, max, &random).unwrap(),
            stored
        );
    }
}

#[test]
fn revisions_messages_padding_and_reviews_hold() {
    let main = load();
    let photos = &main["photos"];
    let second = &photos["second_revision"];
    let (paste, envelope) = paste_of(&main, text(second, "paste"));
    let revision = envelope_id(&envelope);
    let stored = dearmor(text(&second["manifest"], "armored")).unwrap();
    let set = paste.open_manifest(&stored, &revision, 8).unwrap();
    assert_eq!(set.photos.len(), 2);
    assert_eq!(hex(&set.photos[1].att_id), text(second, "kept_att_id_hex"));
    let message = &photos["message"];
    let root = PhotoRoot::new(array(message, "root_hex")).unwrap();
    check_photo(&root, &message["photo"]);
    for slot in photos["padding"]["padding_slot"].as_array().unwrap() {
        let rule = &slot["fill_synth"];
        let fill = synth(
            text(rule, "case"),
            text(rule, "field"),
            number(rule, "bytes"),
        );
        let header = PaddingHeader {
            att_id: array(slot, "att_id_hex"),
            variant: u8::try_from(slot["variant"].as_u64().unwrap()).unwrap(),
            body_len: u32::try_from(slot["body_len"].as_u64().unwrap()).unwrap(),
            att_salt: array(slot, "att_salt_hex"),
            nonce_prefix: array(slot, "nonce_prefix_hex"),
        };
        let padding = padding_variant(&header, &fill).unwrap();
        assert_eq!(
            hex(&Sha256::digest(&padding)),
            text(slot, "envelope_sha256_hex")
        );
        assert!(validate_photo(&padding).is_ok());
    }
    let review = &photos["review"];
    let token = ReviewToken::parse(text(review, "token")).unwrap();
    assert_eq!(hex(&token.target()), text(review, "target_hex"));
    let display = dearmor(text(review, "display_armored")).unwrap();
    let opened = review_photo(&token, &display).unwrap();
    assert_eq!(
        hex(&Sha256::digest(&*opened)),
        text(review, "expected_image_sha256_hex")
    );
}

fn expect(case: &Value, error: Error) {
    assert_eq!(
        error.code(),
        text(&case["expect"], "error"),
        "{}",
        text(case, "name")
    );
    assert_eq!(
        error.public().code(),
        text(&case["expect"], "public"),
        "{}",
        text(case, "name")
    );
}

#[test]
fn negative_photo_vectors_are_refused_with_their_codes() {
    let main = load();
    for case in main["photos"]["negative"].as_array().unwrap() {
        let bytes = || dearmor(text(case, "armored")).unwrap();
        let error = match text(case, "operation") {
            "validate_photo" => Error::Invalid(validate_photo(&bytes()).unwrap_err()),
            "validate_manifest" => {
                let input = case["base"]
                    .as_str()
                    .map_or_else(bytes, |name| paste_of(&main, name).1);
                Error::Invalid(validate_manifest(&input).unwrap_err())
            }
            "validate" => Error::Invalid(validate_envelope(&bytes()).unwrap_err()),
            "open_photo" => {
                let root = PhotoRoot::new(array(case, "root_hex")).unwrap();
                let expected: [u8; 32] = array(case, "expected_id_hex");
                root.open_variant(&bytes(), &expected).unwrap_err()
            }
            "open_manifest" => {
                let (paste, _) = paste_of(&main, "key_unicode");
                let revision: [u8; 32] = array(case, "paste_envelope_id_hex");
                paste.open_manifest(&bytes(), &revision, 8).unwrap_err()
            }
            "review_photo" => {
                let token = ReviewToken::parse(text(case, "token")).unwrap();
                review_photo(&token, &bytes()).unwrap_err()
            }
            "normalize_alt" => normalize_alt(text(case, "alt")).unwrap_err(),
            "photo_open_body" => parse_photo_body(&unhex(text(case, "body_hex"))).unwrap_err(),
            other => panic!("unknown operation {other}"),
        };
        expect(case, error);
    }
}

#[test]
fn the_largest_full_variant_reseals_to_its_recorded_id() {
    let main = load();
    let case = &main["photos"]["large"];
    let large: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{DIR}/e2e-v2-large.json")).unwrap())
            .unwrap();
    let recorded = &large["photos"][text(case, "name")];
    let root = PhotoRoot::new(array(case, "root_hex")).unwrap();
    let random = PhotoRandom {
        att_salt: array(case, "att_salt_hex"),
        nonce_prefix: array(case, "nonce_prefix_hex"),
    };
    let sealed = root
        .seal_variant(
            array(case, "att_id_hex"),
            u8::try_from(case["variant"].as_u64().unwrap()).unwrap(),
            &image(&case["image"]),
            &random,
        )
        .unwrap();
    assert_eq!(sealed.len(), number(recorded, "envelope_len"));
    assert_eq!(
        hex(&photo_envelope_id(&sealed)),
        text(recorded, "envelope_id_hex")
    );
}
