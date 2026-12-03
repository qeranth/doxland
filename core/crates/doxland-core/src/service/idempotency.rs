use doxland_seal::tags::CoreIds;
use http::HeaderMap;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::crypto::{hmac_sha256_var, sha256};
use crate::error::ApiError;
use crate::principal::{Ctx, Principal, Surface};

pub const HEADER: &str = "idempotency-key";
pub const REPLAYED_HEADER: &str = "idempotency-replayed";
pub const KEY_MIN: usize = 16;
pub const KEY_MAX: usize = 64;
const HEADER_MAX_BYTES: usize = KEY_MAX + 2;

#[derive(Clone, PartialEq, Eq)]
pub struct IdempotencyKey(Zeroizing<String>);

impl std::fmt::Debug for IdempotencyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IdempotencyKey(<redacted>)")
    }
}

fn valid_key(value: &str) -> bool {
    (KEY_MIN..=KEY_MAX).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

impl IdempotencyKey {
    pub fn parse(value: &str) -> Option<IdempotencyKey> {
        valid_key(value).then(|| IdempotencyKey(Zeroizing::new(value.to_owned())))
    }

    pub fn from_headers(headers: &HeaderMap) -> Result<Option<IdempotencyKey>, ApiError> {
        let mut values = headers.get_all(HEADER).iter();
        let Some(first) = values.next() else {
            return Ok(None);
        };
        if values.next().is_some() || first.len() > HEADER_MAX_BYTES {
            return Err(ApiError::invalid_idempotency_key());
        }
        let text = first
            .to_str()
            .map_err(|_| ApiError::invalid_idempotency_key())?;
        let inner = match text.strip_prefix('"') {
            Some(rest) => rest
                .strip_suffix('"')
                .ok_or_else(ApiError::invalid_idempotency_key)?,
            None => text,
        };
        IdempotencyKey::parse(inner)
            .map(Some)
            .ok_or_else(ApiError::invalid_idempotency_key)
    }

    pub fn from_member(value: Option<&str>) -> Result<Option<IdempotencyKey>, ApiError> {
        value
            .map(|text| IdempotencyKey::parse(text).ok_or_else(ApiError::invalid_idempotency_key))
            .transpose()
    }

    fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

pub fn scope_of(ctx: &Ctx) -> Option<String> {
    match &ctx.principal {
        Principal::Key(key) => Some(format!("k:{}", key.key_id.hyphenated())),
        Principal::User(user) => Some(format!("u:{}", user.id.0.hyphenated())),
        Principal::Anon => ctx.ip.map(|ip| format!("ip:{}", ip.to_hex())),
        Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => None,
    }
}

pub fn key_hash(scope: &str, key: &IdempotencyKey) -> [u8; 32] {
    let mut input = Vec::with_capacity(32 + scope.len() + KEY_MAX);
    input.extend_from_slice(b"doxland-idem-v1|");
    input.extend_from_slice(scope.as_bytes());
    input.push(b'|');
    input.extend_from_slice(key.as_bytes());
    sha256(&input)
}

pub const FINGERPRINT_VERSION: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintInput<'a> {
    pub burn_after_read: bool,
    pub comments_enabled: bool,
    pub content: &'a str,
    pub encrypted: bool,
    pub expiry: &'a str,
    pub has_password: bool,
    pub syntax: &'a str,
    pub display: &'a str,
    pub title: &'a str,
    pub visibility: &'a str,
    pub fork_of: Option<(&'a str, i32)>,
    pub max_views: Option<i32>,
    pub extras: Option<[u8; 32]>,
}

pub fn canonical_fingerprint_json(input: &FingerprintInput<'_>) -> Vec<u8> {
    let mut map = Map::new();
    map.insert(
        "burn_after_read".to_owned(),
        Value::Bool(input.burn_after_read),
    );
    map.insert(
        "comments_enabled".to_owned(),
        Value::Bool(input.comments_enabled),
    );
    map.insert(
        "content_sha256".to_owned(),
        Value::String(hex::encode(sha256(input.content.as_bytes()))),
    );
    map.insert("encrypted".to_owned(), Value::Bool(input.encrypted));
    map.insert("expiry".to_owned(), Value::String(input.expiry.to_owned()));
    map.insert("has_password".to_owned(), Value::Bool(input.has_password));
    map.insert("syntax".to_owned(), Value::String(input.syntax.to_owned()));
    map.insert(
        "display".to_owned(),
        Value::String(input.display.to_owned()),
    );
    map.insert("title".to_owned(), Value::String(input.title.to_owned()));
    map.insert(
        "visibility".to_owned(),
        Value::String(input.visibility.to_owned()),
    );
    map.insert(
        "fork_of".to_owned(),
        input.fork_of.map_or(Value::Null, |(id, revision)| {
            Value::String(format!("{id}@{revision}"))
        }),
    );
    map.insert(
        "max_views".to_owned(),
        input.max_views.map_or(Value::Null, Value::from),
    );
    if let Some(extras) = input.extras {
        map.insert(
            "extras_sha256".to_owned(),
            Value::String(hex::encode(extras)),
        );
    }
    map.insert("v".to_owned(), Value::from(FINGERPRINT_VERSION));
    serde_json::to_vec(&Value::Object(map)).unwrap_or_default()
}

pub fn fingerprint(ids: &CoreIds, input: &FingerprintInput<'_>) -> [u8; 32] {
    ids.idempotency(&canonical_fingerprint_json(input))
}

fn mask(key: &IdempotencyKey, scope: &str) -> [u8; 32] {
    hmac_sha256_var(
        key.as_bytes(),
        &[b"doxland-idem-token-v1|", scope.as_bytes()],
    )
}

pub fn box_token(raw: &[u8; 32], key: &IdempotencyKey, scope: &str) -> [u8; 32] {
    let mask = mask(key, scope);
    let mut out = [0u8; 32];
    for (slot, (a, b)) in out.iter_mut().zip(raw.iter().zip(mask.iter())) {
        *slot = a ^ b;
    }
    out
}

pub fn unbox_token(boxed: &[u8; 32], key: &IdempotencyKey, scope: &str) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(box_token(boxed, key, scope))
}

pub fn surface_matches(response: &Value, surface: Surface) -> bool {
    let Some(paste) = response.get("paste").and_then(Value::as_object) else {
        return false;
    };
    match surface {
        Surface::Public => paste.contains_key("raw_url") && !paste.contains_key("status"),
        Surface::Internal => paste.contains_key("status") && !paste.contains_key("raw_url"),
    }
}

pub fn rebase(mut response: Value, base_url: &str) -> Value {
    if let Some(paste) = response.get_mut("paste").and_then(Value::as_object_mut)
        && paste.contains_key("raw_url")
        && let Some(id) = paste.get("id").and_then(Value::as_str).map(str::to_owned)
    {
        paste.insert(
            "url".to_owned(),
            Value::String(format!("{base_url}/p/{id}")),
        );
        paste.insert(
            "raw_url".to_owned(),
            Value::String(format!("{base_url}/raw/{id}")),
        );
    }
    response
}

pub fn record(result: &'static str) {
    metrics::counter!("doxland_core_idempotency_total", "result" => result).increment(1);
}

#[cfg(test)]
mod tests {
    use doxland_store::{IpHash, Owner, Role, UserId, Username};
    use http::HeaderValue;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::principal::{KeyPrincipal, RateSlot, UserPrincipal};

    fn header(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(HEADER, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn keys_accept_structured_strings_and_bare_tokens() {
        let key = "1f6c0c2e-6f2a-4c55-9d1e-7b0a5c9d3e21";
        assert!(
            IdempotencyKey::from_headers(&header(&format!("\"{key}\"")))
                .unwrap()
                .is_some()
        );
        assert!(
            IdempotencyKey::from_headers(&header(key))
                .unwrap()
                .is_some()
        );
        assert!(
            IdempotencyKey::from_headers(&HeaderMap::new())
                .unwrap()
                .is_none()
        );
        for bad in [
            "short",
            "\"unterminated-key-value",
            "has space in the key value",
            &"k".repeat(65),
            "\"key-with-\\\"-escape\"",
            "emoji-key-\u{1F600}-value",
        ] {
            let Ok(value) = HeaderValue::from_str(bad) else {
                continue;
            };
            let mut headers = HeaderMap::new();
            headers.insert(HEADER, value);
            assert_eq!(
                IdempotencyKey::from_headers(&headers).unwrap_err().code(),
                "invalid_idempotency_key",
                "{bad}"
            );
        }
        let mut twice = header(key);
        twice.append(HEADER, HeaderValue::from_str(key).unwrap());
        assert!(IdempotencyKey::from_headers(&twice).is_err());
        assert!(IdempotencyKey::from_member(None).unwrap().is_none());
        assert!(
            IdempotencyKey::from_member(Some("a.b:c_d-e0123456789"))
                .unwrap()
                .is_some()
        );
        assert!(IdempotencyKey::from_member(Some("bad key")).is_err());
        assert_eq!(
            format!("{:?}", IdempotencyKey::parse(key).unwrap()),
            "IdempotencyKey(<redacted>)"
        );
    }

    fn ctx(principal: Principal) -> Ctx {
        Ctx {
            principal,
            ip: Some(IpHash([0xab; 16])),
            origin: None,
            onion: false,
            surface: Surface::Internal,
            rate: RateSlot::default(),
            page: None,
        }
    }

    #[test]
    fn scopes_separate_keys_users_and_addresses() {
        let id = Uuid::now_v7();
        let user = ctx(Principal::User(UserPrincipal {
            id: UserId(id),
            name: Username::parse("alice_01").unwrap(),
            role: Role::User,
        }));
        let key = ctx(Principal::Key(KeyPrincipal {
            key_id: id,
            owner: Owner {
                id: UserId(id),
                name: Username::parse("alice_01").unwrap(),
            },
        }));
        assert_eq!(scope_of(&user).unwrap(), format!("u:{id}"));
        assert_eq!(scope_of(&key).unwrap(), format!("k:{id}"));
        assert_eq!(
            scope_of(&ctx(Principal::Anon)).unwrap(),
            format!("ip:{}", "ab".repeat(16))
        );
        assert_eq!(scope_of(&ctx(Principal::Scanner)), None);
        let k = IdempotencyKey::parse("same-key-for-everyone").unwrap();
        assert_ne!(key_hash("u:a", &k), key_hash("k:a", &k));
        let expected = sha256(b"doxland-idem-v1|u:a|same-key-for-everyone");
        assert_eq!(key_hash("u:a", &k), expected);
    }

    #[test]
    fn fingerprints_are_canonical_and_exclude_secrets() {
        let input = FingerprintInput {
            burn_after_read: false,
            comments_enabled: true,
            content: "print(1)\n",
            encrypted: false,
            expiry: "never",
            has_password: true,
            syntax: "python",
            display: "code",
            title: "hello",
            visibility: "public",
            fork_of: None,
            max_views: None,
            extras: None,
        };
        let json = String::from_utf8(canonical_fingerprint_json(&input)).unwrap();
        assert_eq!(
            json,
            format!(
                "{{\"burn_after_read\":false,\"comments_enabled\":true,\"content_sha256\":\"{}\",\"display\":\"code\",\"encrypted\":false,\"expiry\":\"never\",\"fork_of\":null,\"has_password\":true,\"max_views\":null,\"syntax\":\"python\",\"title\":\"hello\",\"v\":3,\"visibility\":\"public\"}}",
                hex::encode(sha256(b"print(1)\n"))
            )
        );
        let other = FingerprintInput {
            title: "hello!",
            ..input.clone()
        };
        assert_ne!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&other)
        );
        let forked = FingerprintInput {
            fork_of: Some(("Ab3dE5gH9jK1", 2)),
            ..input.clone()
        };
        let limited = FingerprintInput {
            max_views: Some(3),
            ..input.clone()
        };
        let pictured = FingerprintInput {
            extras: Some([9; 32]),
            ..input.clone()
        };
        assert!(
            String::from_utf8(canonical_fingerprint_json(&pictured))
                .unwrap()
                .contains(&format!("\"extras_sha256\":\"{}\"", hex::encode([9u8; 32])))
        );
        assert_ne!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&pictured)
        );
        let shown = FingerprintInput {
            display: "auto",
            ..input.clone()
        };
        assert_ne!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&shown)
        );
        assert_ne!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&forked)
        );
        assert_ne!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&limited)
        );
        assert_ne!(
            canonical_fingerprint_json(&forked),
            canonical_fingerprint_json(&limited)
        );
        assert_eq!(
            canonical_fingerprint_json(&input),
            canonical_fingerprint_json(&input.clone())
        );
    }

    #[test]
    fn token_boxes_need_the_key_to_open() {
        let key = IdempotencyKey::parse("client-key-0123456789").unwrap();
        let other = IdempotencyKey::parse("client-key-0123456780").unwrap();
        let raw = [7u8; 32];
        let boxed = box_token(&raw, &key, "ip:aa");
        assert_ne!(boxed, raw);
        assert_eq!(*unbox_token(&boxed, &key, "ip:aa"), raw);
        assert_ne!(*unbox_token(&boxed, &other, "ip:aa"), raw);
        assert_ne!(*unbox_token(&boxed, &key, "ip:ab"), raw);
    }

    #[test]
    fn stored_responses_are_tied_to_their_surface() {
        let public = json!({"paste": {"id": "x", "raw_url": "u"}});
        let internal = json!({"paste": {"id": "x", "status": "active"}});
        assert!(surface_matches(&public, Surface::Public));
        assert!(!surface_matches(&public, Surface::Internal));
        assert!(surface_matches(&internal, Surface::Internal));
        assert!(!surface_matches(&internal, Surface::Public));
        assert!(!surface_matches(&json!({}), Surface::Public));
    }

    #[test]
    fn replayed_public_responses_follow_the_requests_origin() {
        let stored = json!({
            "paste": {"id": "AbCdEfGh1234", "url": "https://doxland.test/p/AbCdEfGh1234", "raw_url": "https://doxland.test/raw/AbCdEfGh1234"},
            "detection": null,
        });
        let onion = "http://qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion";
        assert_eq!(
            rebase(stored.clone(), onion),
            json!({
                "paste": {"id": "AbCdEfGh1234", "url": format!("{onion}/p/AbCdEfGh1234"), "raw_url": format!("{onion}/raw/AbCdEfGh1234")},
                "detection": null,
            })
        );
        assert_eq!(rebase(stored.clone(), "https://doxland.test"), stored);
        let internal = json!({"paste": {"id": "AbCdEfGh1234", "status": "active"}});
        assert_eq!(rebase(internal.clone(), onion), internal);
    }
}
