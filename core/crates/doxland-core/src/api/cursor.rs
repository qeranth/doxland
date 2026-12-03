use std::collections::BTreeMap;

use crate::crypto::{b64url, b64url_decode, ct_eq, hmac_sha256};
use crate::principal::{Ctx, Principal};
use crate::secret::Secret32;

pub const VERSION: u8 = 1;
pub const LIFETIME_SECS: i64 = 24 * 3600;
pub const INNER_MAX: usize = 200;
pub const OUTER_MAX: usize = 320;
const TAG_LEN: usize = 16;
const LABEL: &[u8] = b"doxland-v1-cursor";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

pub fn viewer(ctx: &Ctx) -> String {
    match &ctx.principal {
        Principal::User(user) => format!("u:{}", user.id.0.hyphenated()),
        Principal::Key(key) => format!("k:{}", key.key_id.hyphenated()),
        _ => "anon".to_owned(),
    }
}

pub fn filters(query: &BTreeMap<String, String>) -> String {
    query
        .iter()
        .filter(|(name, _)| name.as_str() != "after" && name.as_str() != "limit")
        .map(|(name, value)| {
            format!(
                "{}={}",
                crate::signature::percent_encode(name),
                crate::signature::percent_encode(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    pub operation: &'a str,
    pub filters: &'a str,
    pub viewer: &'a str,
}

fn tag(key: &Secret32, binding: &Binding<'_>, body: &[u8]) -> [u8; TAG_LEN] {
    let full = hmac_sha256(
        key.expose(),
        &[
            LABEL,
            &[0],
            binding.operation.as_bytes(),
            &[0],
            binding.filters.as_bytes(),
            &[0],
            binding.viewer.as_bytes(),
            &[0],
            body,
        ],
    );
    let mut out = [0u8; TAG_LEN];
    out.copy_from_slice(&full[..TAG_LEN]);
    out
}

pub fn seal(key: &Secret32, binding: &Binding<'_>, inner: &str, at_unix: i64) -> Option<String> {
    if inner.is_empty() || inner.len() > INNER_MAX {
        return None;
    }
    let issued = u32::try_from(at_unix).ok()?;
    let mut body = Vec::with_capacity(5 + inner.len());
    body.push(VERSION);
    body.extend_from_slice(&issued.to_be_bytes());
    body.extend_from_slice(inner.as_bytes());
    let mac = tag(key, binding, &body);
    body.extend_from_slice(&mac);
    Some(b64url(&body))
}

pub fn open(
    key: &Secret32,
    binding: &Binding<'_>,
    outer: &str,
    at_unix: i64,
) -> Result<String, Invalid> {
    if outer.is_empty()
        || outer.len() > OUTER_MAX
        || !outer
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Invalid);
    }
    let raw = b64url_decode(outer).ok_or(Invalid)?;
    if b64url(&raw) != outer || raw.len() < 1 + 4 + 1 + TAG_LEN {
        return Err(Invalid);
    }
    let (body, mac) = raw.split_at(raw.len() - TAG_LEN);
    if !ct_eq(&tag(key, binding, body), mac) {
        return Err(Invalid);
    }
    if body[0] != VERSION {
        return Err(Invalid);
    }
    let issued = i64::from(u32::from_be_bytes([body[1], body[2], body[3], body[4]]));
    if at_unix < issued - 60 || at_unix - issued > LIFETIME_SECS {
        return Err(Invalid);
    }
    let inner = std::str::from_utf8(&body[5..]).map_err(|_| Invalid)?;
    if inner.is_empty() || inner.len() > INNER_MAX {
        return Err(Invalid);
    }
    Ok(inner.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_793_426_600;

    fn key() -> Secret32 {
        Secret32::from_hex(&"d3".repeat(32)).unwrap()
    }

    fn binding<'a>(operation: &'a str, filters: &'a str, viewer: &'a str) -> Binding<'a> {
        Binding {
            operation,
            filters,
            viewer,
        }
    }

    #[test]
    fn cursors_round_trip_and_are_bound_to_operation_filters_and_viewer() {
        let bound = binding("listComments", "", "anon");
        let outer = seal(&key(), &bound, "AAECAwQFBgcICQoLDA0ODw", NOW).unwrap();
        assert_eq!(
            open(&key(), &bound, &outer, NOW + 10).unwrap(),
            "AAECAwQFBgcICQoLDA0ODw"
        );
        for other in [
            binding("listForks", "", "anon"),
            binding("listComments", "kind=x", "anon"),
            binding("listComments", "", "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"),
        ] {
            assert_eq!(open(&key(), &other, &outer, NOW), Err(Invalid));
        }
        let other_key = Secret32::from_hex(&"d4".repeat(32)).unwrap();
        assert_eq!(open(&other_key, &bound, &outer, NOW), Err(Invalid));
    }

    #[test]
    fn cursors_expire_after_a_day_and_refuse_tampering() {
        let bound = binding("listPastes", "", "anon");
        let outer = seal(&key(), &bound, "inner-cursor-value", NOW).unwrap();
        assert!(open(&key(), &bound, &outer, NOW + LIFETIME_SECS).is_ok());
        assert_eq!(
            open(&key(), &bound, &outer, NOW + LIFETIME_SECS + 1),
            Err(Invalid)
        );
        assert_eq!(open(&key(), &bound, &outer, NOW - 120), Err(Invalid));
        let mut raw = b64url_decode(&outer).unwrap();
        raw[6] ^= 1;
        assert_eq!(open(&key(), &bound, &b64url(&raw), NOW), Err(Invalid));
        for bad in ["", "a b", "%%%%", &"A".repeat(OUTER_MAX + 1), "AAAA"] {
            assert_eq!(open(&key(), &bound, bad, NOW), Err(Invalid), "{bad}");
        }
        assert!(seal(&key(), &bound, "", NOW).is_none());
        assert!(seal(&key(), &bound, &"x".repeat(INNER_MAX + 1), NOW).is_none());
    }

    #[test]
    fn filters_leave_out_the_page_position_and_size() {
        let mut query = BTreeMap::new();
        query.insert("after".to_owned(), "x".to_owned());
        query.insert("limit".to_owned(), "5".to_owned());
        query.insert("kind".to_owned(), "a b".to_owned());
        query.insert("q".to_owned(), "\u{015f}".to_owned());
        assert_eq!(filters(&query), "kind=a%20b&q=%C5%9F");
        assert_eq!(filters(&BTreeMap::new()), "");
    }
}
