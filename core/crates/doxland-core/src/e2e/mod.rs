mod comment;
mod envelope;
mod http;
mod review;
mod revision;
mod vault;

use doxland_e2e::{CONTEXT_LEN, ID_LEN, Id, Mode, SALT_LEN};
use doxland_store::PasteMeta;
use serde_json::{Map, Value};

use crate::crypto::{b64url, b64url_decode_exact};
use crate::error::ApiError;

pub use comment::{COMMENTS_MAX, check_comment, comments_sealed};
pub use envelope::{check_create, check_envelope};
pub use http::{internal_routes, public_routes};
pub use review::{ReviewTarget, check_review_token};
pub use revision::check_revision;
pub use vault::{Keyring, KeyringOut, VAULT_PATH, keyring, keyring_of};

pub type FieldErrors = Vec<(&'static str, &'static str)>;
pub type E2eObject = Map<String, Value>;

pub const VERSION: u8 = 2;
pub const MAX_HEADER_REVISION: u32 = 99;

pub const INVALID_ENVELOPE: &str = "invalid_envelope";
pub const ENVELOPE_VERSION: &str = "envelope_version";
pub const ENVELOPE_CHAIN: &str = "envelope_chain";
pub const ENVELOPE_REVISION: &str = "envelope_revision";
pub const ENCRYPTED_COMMENT_REQUIRED: &str = "encrypted_comment_required";
pub const INVALID: &str = "invalid";
pub const E2E_REQUIRED: &str = "e2e_required";
pub const E2E_NOT_PUBLIC: &str = "e2e_not_public";
pub const NARROWING_REQUIRES_NEW_PASTE: &str = "narrowing_requires_new_paste";

pub fn protected_by(
    visibility: doxland_store::Visibility,
    has_password: bool,
    burn_after_read: bool,
    max_views: Option<i32>,
) -> bool {
    visibility != doxland_store::Visibility::Public
        || has_password
        || burn_after_read
        || max_views.is_some()
}

pub fn protected(paste: &PasteMeta) -> bool {
    paste.purpose.is_none()
        && protected_by(
            paste.visibility,
            paste.has_password,
            paste.burn_after_read,
            paste.max_views,
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeInfo {
    pub version: u8,
    pub mode: Mode,
    pub revision: u32,
    pub envelope_id: Id,
    pub parent: Id,
    pub context: [u8; CONTEXT_LEN],
    pub envelope_salt: [u8; SALT_LEN],
    pub body_len: u32,
}

impl EnvelopeInfo {
    pub fn object(&self) -> E2eObject {
        let mut out = Map::with_capacity(3);
        out.insert("v".to_owned(), Value::from(VERSION));
        out.insert("id".to_owned(), Value::String(b64url(&self.envelope_id)));
        out.insert(
            "mode".to_owned(),
            Value::String(mode_name(self.mode).to_owned()),
        );
        out
    }
}

pub const fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Key => "key",
        Mode::KeyPassphrase => "key_passphrase",
        Mode::Passphrase => "passphrase",
    }
}

fn mode_from_name(name: &str) -> Option<Mode> {
    match name {
        "key" => Some(Mode::Key),
        "key_passphrase" => Some(Mode::KeyPassphrase),
        "passphrase" => Some(Mode::Passphrase),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stored {
    pub id: Id,
    pub mode: Mode,
}

pub fn stored(object: &E2eObject) -> Option<Stored> {
    if object.len() != 3 || object.get("v")?.as_u64()? != u64::from(VERSION) {
        return None;
    }
    let id = b64url_decode_exact::<ID_LEN>(object.get("id")?.as_str()?)?;
    let mode = mode_from_name(object.get("mode")?.as_str()?)?;
    Some(Stored { id, mode })
}

pub fn parse_envelope_id(text: &str) -> Option<Id> {
    b64url_decode_exact::<ID_LEN>(text).filter(|id| b64url(id) == text)
}

pub fn current(paste: &PasteMeta) -> Option<Option<Stored>> {
    paste.revision_e2e.as_ref().map(stored)
}

pub fn into_api(errors: FieldErrors) -> ApiError {
    let mut fields = crate::error::FieldErrors::new();
    for (name, code) in errors {
        let codes = fields.entry(name.to_owned()).or_default();
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    ApiError::validation(fields)
}

fn refuse(field: &'static str, code: &'static str) -> FieldErrors {
    vec![(field, code)]
}

#[cfg(test)]
pub(crate) mod fixtures {
    use doxland_e2e::{
        ArgonParams, EnvelopeRandom, MasterKey, Mode, Passphrase, PasteInput, PasteKey, Protection,
        armor,
    };
    use zeroize::Zeroizing;

    pub fn key(seed: u8) -> PasteKey {
        let master = MasterKey::new(Zeroizing::new([seed; 32]));
        PasteKey::create(&Protection::Key(&master), [seed ^ 0x5a; 32])
            .unwrap_or_else(|_| unreachable!())
    }

    pub fn passphrase_key(seed: u8) -> PasteKey {
        let master = MasterKey::new(Zeroizing::new([seed; 32]));
        let pass = Passphrase::new("server side tests").unwrap_or_else(|_| unreachable!());
        let params =
            ArgonParams::new(Mode::KeyPassphrase, 32_768, 2).unwrap_or_else(|_| unreachable!());
        PasteKey::create(
            &Protection::KeyPassphrase(&master, &pass, params),
            [seed ^ 0xa5; 32],
        )
        .unwrap_or_else(|_| unreachable!())
    }

    pub fn random(seed: u8) -> EnvelopeRandom {
        let mut envelope_salt = [seed; 32];
        envelope_salt[0] = 1;
        let mut nonce_prefix = [seed; 7];
        nonce_prefix[0] = 2;
        EnvelopeRandom {
            envelope_salt,
            nonce_prefix,
        }
    }

    pub fn seal(key: &PasteKey, content: &str, previous: Option<&[u8]>, seed: u8) -> Vec<u8> {
        key.seal(
            &PasteInput {
                content,
                title: "sealed title",
                syntax: "text",
                expires_at: 0,
                burn_after_read: false,
            },
            previous,
            &random(seed),
        )
        .unwrap_or_else(|_| unreachable!())
    }

    pub fn armored(key: &PasteKey, content: &str, previous: Option<&[u8]>, seed: u8) -> String {
        armor(&seal(key, content, previous, seed))
    }

    pub fn non_canonical(text: &str) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        assert_ne!(text.len() % 4, 0);
        let last = text.as_bytes()[text.len() - 1];
        let value = ALPHABET.iter().position(|&c| c == last).unwrap_or(0);
        let mut out = text[..text.len() - 1].to_owned();
        out.push(char::from(ALPHABET[value | 1]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(v: Value, id: &str, mode: &str) -> E2eObject {
        let mut out = Map::new();
        out.insert("v".to_owned(), v);
        out.insert("id".to_owned(), Value::String(id.to_owned()));
        out.insert("mode".to_owned(), Value::String(mode.to_owned()));
        out
    }

    #[test]
    fn stored_objects_parse_strictly() {
        let id = b64url(&[7u8; 32]);
        let good = object(Value::from(2), &id, "key_passphrase");
        assert_eq!(
            stored(&good),
            Some(Stored {
                id: [7; 32],
                mode: Mode::KeyPassphrase
            })
        );
        assert_eq!(stored(&object(Value::from(1), &id, "key")), None);
        assert_eq!(stored(&object(Value::from("2"), &id, "key")), None);
        assert_eq!(stored(&object(Value::from(2.0), &id, "key")), None);
        assert_eq!(stored(&object(Value::from(2), &id, "Key")), None);
        assert_eq!(stored(&object(Value::from(2), &id[..42], "key")), None);
        assert_eq!(
            stored(&object(Value::from(2), &format!("{id}="), "key")),
            None
        );
        let mut extra = good.clone();
        extra.insert("x".to_owned(), Value::Null);
        assert_eq!(stored(&extra), None);
        let mut missing = good;
        missing.remove("mode");
        assert_eq!(stored(&missing), None);
    }

    #[test]
    fn envelope_ids_are_canonical() {
        let text = b64url(&[0xff; 32]);
        assert_eq!(parse_envelope_id(&text), Some([0xff; 32]));
        let mut chars: Vec<char> = text.chars().collect();
        if let Some(last) = chars.last_mut() {
            *last = '9';
        }
        let non_canonical: String = chars.into_iter().collect();
        assert_eq!(parse_envelope_id(&non_canonical), None);
        assert_eq!(parse_envelope_id(&text[..42]), None);
        assert_eq!(parse_envelope_id(&format!("{}+", &text[..42])), None);
    }

    #[test]
    fn objects_round_trip_through_the_stored_form() {
        let info = EnvelopeInfo {
            version: VERSION,
            mode: Mode::Passphrase,
            revision: 0,
            envelope_id: [3; 32],
            parent: [0; 32],
            context: [0; CONTEXT_LEN],
            envelope_salt: [1; SALT_LEN],
            body_len: 4096,
        };
        let object = info.object();
        assert_eq!(
            Value::Object(object.clone()),
            serde_json::json!({"v": 2, "id": b64url(&[3; 32]), "mode": "passphrase"})
        );
        assert_eq!(
            stored(&object),
            Some(Stored {
                id: [3; 32],
                mode: Mode::Passphrase
            })
        );
    }

    #[test]
    fn field_errors_convert_without_duplicates() {
        let error = into_api(vec![
            ("content", ENVELOPE_CHAIN),
            ("e2e", INVALID),
            ("content", ENVELOPE_CHAIN),
        ]);
        assert_eq!(error.code(), "validation_failed");
    }
}
