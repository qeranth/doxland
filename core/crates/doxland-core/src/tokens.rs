use doxland_store::{PasteId, TokenHash};

use crate::crypto::{
    b64url, b64url_decode_exact, ct_eq, hmac_sha256, is_b64url, is_base62, random_base62,
    random_bytes,
};
use crate::secret::Secret32;

pub const GRANT_TTL_SECS: i64 = 60;
const GRANT_PREFIX: &str = "vg1.";
const GRANT_MAX_BYTES: usize = 64;
const DELETE_PREFIX: &str = "dlt_";
const API_KEY_PREFIX: &str = "doxland_";
const API_KEY_RANDOM_LEN: usize = 32;
const API_KEY_DISPLAY_LEN: usize = API_KEY_PREFIX.len() + 4;

fn grant_mac(key: &Secret32, paste_id: &PasteId, unit: i32, exp: i64) -> [u8; 32] {
    hmac_sha256(
        key.expose(),
        &[
            b"doxland-view-grant-v1|",
            paste_id.as_str().as_bytes(),
            b"|",
            unit.to_string().as_bytes(),
            b"|",
            exp.to_string().as_bytes(),
        ],
    )
}

pub fn view_grant(key: &Secret32, paste_id: &PasteId, unit: i32, exp: i64) -> String {
    format!(
        "{GRANT_PREFIX}{exp}.{unit}.{}",
        b64url(&grant_mac(key, paste_id, unit, exp))
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantCheck {
    Valid(i32),
    Expired,
    Invalid,
}

impl GrantCheck {
    pub fn label(self) -> &'static str {
        match self {
            GrantCheck::Valid(_) => "valid",
            GrantCheck::Expired => "expired",
            GrantCheck::Invalid => "invalid",
        }
    }
}

fn canonical_number(text: &str, max_len: usize) -> Option<i64> {
    let canonical = !text.is_empty()
        && text.len() <= max_len
        && text.bytes().all(|b| b.is_ascii_digit())
        && !text.starts_with('0');
    canonical.then(|| text.parse::<i64>().ok()).flatten()
}

pub fn verify_grant(key: &Secret32, paste_id: &PasteId, token: &str, now: i64) -> GrantCheck {
    if token.len() > GRANT_MAX_BYTES {
        return GrantCheck::Invalid;
    }
    let Some(rest) = token.strip_prefix(GRANT_PREFIX) else {
        return GrantCheck::Invalid;
    };
    let mut parts = rest.splitn(3, '.');
    let (Some(exp_text), Some(unit_text), Some(mac_text)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return GrantCheck::Invalid;
    };
    let exp = canonical_number(exp_text, 10).filter(|_| exp_text.len() == 10);
    let unit = if unit_text == "0" {
        Some(0)
    } else {
        canonical_number(unit_text, 4).and_then(|unit| i32::try_from(unit).ok())
    };
    let (Some(exp), Some(unit), Some(mac)) = (exp, unit, b64url_decode_exact::<32>(mac_text))
    else {
        return GrantCheck::Invalid;
    };
    if !ct_eq(&grant_mac(key, paste_id, unit, exp), &mac) {
        return GrantCheck::Invalid;
    }
    if exp > now + GRANT_TTL_SECS {
        GrantCheck::Invalid
    } else if exp <= now {
        GrantCheck::Expired
    } else {
        GrantCheck::Valid(unit)
    }
}

pub fn hash_token(pepper: &Secret32, token: &str) -> TokenHash {
    TokenHash(hmac_sha256(pepper.expose(), &[token.as_bytes()]))
}

pub fn token_matches(pepper: &Secret32, token: &str, stored: &TokenHash) -> bool {
    ct_eq(&hash_token(pepper, token).0, &stored.0)
}

pub fn new_delete_token() -> String {
    delete_token_of(&random_bytes::<32>())
}

pub fn delete_token_of(raw: &[u8; 32]) -> String {
    format!("{DELETE_PREFIX}{}", b64url(raw))
}

pub fn delete_token_bytes(token: &str) -> Option<[u8; 32]> {
    token
        .strip_prefix(DELETE_PREFIX)
        .filter(|rest| rest.len() == 43 && is_b64url(rest))
        .and_then(b64url_decode_exact::<32>)
}

pub fn delete_token_well_formed(token: &str) -> bool {
    delete_token_bytes(token).is_some()
}

pub fn new_api_key() -> String {
    format!("{API_KEY_PREFIX}{}", random_base62(API_KEY_RANDOM_LEN))
}

pub fn api_key_well_formed(key: &str) -> bool {
    key.strip_prefix(API_KEY_PREFIX)
        .is_some_and(|rest| rest.len() == API_KEY_RANDOM_LEN && is_base62(rest))
}

pub fn api_key_prefix(key: &str) -> String {
    key.chars().take(API_KEY_DISPLAY_LEN).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Secret32 {
        Secret32::from_hex(&"5c".repeat(32)).unwrap()
    }

    fn other() -> Secret32 {
        Secret32::from_hex(&"5d".repeat(32)).unwrap()
    }

    #[test]
    fn view_grants_bind_paste_unit_and_a_short_expiry() {
        let id = PasteId::parse("Ab3dE5gH9jK1").unwrap();
        let other_id = PasteId::parse("Ab3dE5gH9jK2").unwrap();
        let now = 1_793_426_600;
        let token = view_grant(&key(), &id, 3, now + GRANT_TTL_SECS);
        assert!(token.starts_with("vg1.1793426660.3."));
        assert_eq!(verify_grant(&key(), &id, &token, now), GrantCheck::Valid(3));
        assert_eq!(
            verify_grant(&key(), &id, &token, now + 59),
            GrantCheck::Valid(3)
        );
        assert_eq!(
            verify_grant(&key(), &id, &token, now + 60),
            GrantCheck::Expired
        );
        assert_eq!(
            verify_grant(&key(), &other_id, &token, now),
            GrantCheck::Invalid
        );
        assert_eq!(
            verify_grant(&other(), &id, &token, now),
            GrantCheck::Invalid
        );
        let ahead = view_grant(&key(), &id, 3, now + GRANT_TTL_SECS + 1);
        assert_eq!(verify_grant(&key(), &id, &ahead, now), GrantCheck::Invalid);
        let raised = token.replacen(".3.", ".4.", 1);
        assert_eq!(verify_grant(&key(), &id, &raised, now), GrantCheck::Invalid);
        let owner = view_grant(&key(), &id, 0, now + GRANT_TTL_SECS);
        assert_eq!(verify_grant(&key(), &id, &owner, now), GrantCheck::Valid(0));
        for bad in [
            "",
            "vg1.",
            "vg1.1793426660.3",
            "vg1.1793426660.03.AAAA",
            "vg1.1793426660.00.AAAA",
            "vg1.1793426660.-1.AAAA",
            "vg1.0793426660.3.AAAA",
            &format!("{token}="),
            &format!("{token}.x"),
        ] {
            assert_eq!(
                verify_grant(&key(), &id, bad, now),
                GrantCheck::Invalid,
                "{bad}"
            );
        }
    }

    #[test]
    fn delete_tokens_are_random_and_hashed() {
        let token = new_delete_token();
        assert_eq!(token.len(), 47);
        assert!(delete_token_well_formed(&token));
        assert_ne!(token, new_delete_token());
        let stored = hash_token(&key(), &token);
        assert!(token_matches(&key(), &token, &stored));
        assert!(!token_matches(&other(), &token, &stored));
        assert!(!token_matches(&key(), &new_delete_token(), &stored));
        assert!(!delete_token_well_formed("dlt_short"));
        let raw = delete_token_bytes(&token).unwrap();
        assert_eq!(delete_token_of(&raw), token);
        assert!(!delete_token_well_formed(&token.replace("dlt_", "dlx_")));
    }

    #[test]
    fn api_keys_have_the_spec_format() {
        let key = new_api_key();
        assert_eq!(key.len(), 40);
        assert!(api_key_well_formed(&key));
        assert_eq!(api_key_prefix(&key).len(), 12);
        assert!(api_key_prefix(&key).starts_with("doxland_"));
        assert!(!api_key_well_formed("doxland_short"));
        assert!(!api_key_well_formed(&format!("{key}x")));
        assert!(!api_key_well_formed(&format!("doxland_{}", "-".repeat(32))));
        assert!(!api_key_well_formed(&format!("DOXLAND_{}", "a".repeat(32))));
    }
}
