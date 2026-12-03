use std::collections::BTreeMap;
use std::net::IpAddr;

use doxland_store::{Role, UserId, Username};

use crate::crypto::{ct_eq, hmac_sha256, sha256};
use crate::ip::parse_canonical;
use crate::principal::{CallerKind, Principal, UserPrincipal};
use crate::secret::Secret32;
use crate::validate::lowercase_uuid;

pub const MAX_SKEW_SECS: i64 = 60;
pub const MAX_QUERY_BYTES: usize = 2048;
pub const NONCE_TTL_SECS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryError {
    Invalid,
    Duplicate,
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let high = hex_value(*bytes.get(i + 1)?)?;
            let low = hex_value(*bytes.get(i + 2)?)?;
            out.push(high << 4 | low);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

pub fn parse_query(raw: Option<&str>) -> Result<(String, BTreeMap<String, String>), QueryError> {
    let mut pairs = BTreeMap::new();
    for part in raw
        .unwrap_or_default()
        .split('&')
        .filter(|part| !part.is_empty())
    {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        let key = percent_decode(key).ok_or(QueryError::Invalid)?;
        let value = percent_decode(value).ok_or(QueryError::Invalid)?;
        if pairs.insert(key, value).is_some() {
            return Err(QueryError::Duplicate);
        }
    }
    let canonical = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    Ok((canonical, pairs))
}

pub fn path_allowed(path: &str) -> bool {
    let lowered = path.to_ascii_lowercase();
    path.starts_with('/')
        && !["%2f", "%5c", "%00"]
            .iter()
            .any(|bad| lowered.contains(bad))
        && !path.contains("//")
        && !path
            .split('/')
            .any(|segment| segment == "." || segment == "..")
}

#[derive(Debug, Clone, Copy)]
pub struct Signed<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub canonical_query: &'a str,
    pub timestamp: &'a str,
    pub nonce: &'a str,
    pub key_id: &'a str,
    pub actor: &'a str,
    pub actor_name: &'a str,
    pub client_ip: &'a str,
    pub page: Option<&'a str>,
}

impl Signed<'_> {
    pub fn canonical(&self, body: &[u8]) -> String {
        let digest = hex::encode(sha256(body));
        let mut lines = vec![
            "DOXLAND-HMAC-SHA256",
            self.method,
            self.path,
            self.canonical_query,
            self.timestamp,
            self.nonce,
            self.key_id,
            self.actor,
            self.actor_name,
            self.client_ip,
            &digest,
        ];
        lines.extend(self.page);
        lines.join("\n")
    }

    pub fn sign(&self, key: &Secret32, body: &[u8]) -> String {
        hex::encode(hmac_sha256(
            key.expose(),
            &[self.canonical(body).as_bytes()],
        ))
    }

    pub fn verify(&self, key: &Secret32, body: &[u8], signature_hex: &str) -> bool {
        let mut provided = [0u8; 32];
        if signature_hex.len() != 64
            || !signature_hex
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || hex::decode_to_slice(signature_hex, &mut provided).is_err()
        {
            return false;
        }
        let expected = hmac_sha256(key.expose(), &[self.canonical(body).as_bytes()]);
        ct_eq(&expected, &provided)
    }
}

pub fn key_id_valid(value: &str) -> bool {
    CallerKind::from_key_id(value).is_some()
}

pub fn timestamp_valid(value: &str) -> Option<i64> {
    let canonical =
        value.len() == 10 && value.bytes().all(|b| b.is_ascii_digit()) && !value.starts_with('0');
    canonical.then(|| value.parse::<i64>().ok()).flatten()
}

pub fn page_valid(value: &str) -> bool {
    crate::pages::PageId::parse_marked(value).is_some()
}

pub fn page_allowed(caller: CallerKind, principal: &Principal) -> bool {
    caller == CallerKind::Web && matches!(principal, Principal::Anon | Principal::User(_))
}

pub fn nonce_valid(value: &str) -> bool {
    value.len() == 22
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn service(actor: &str, actor_name: &str, client_ip: &str, expected: &str) -> bool {
    actor == expected && actor_name == "-" && client_ip == "-"
}

pub fn parse_actor(
    actor: &str,
    actor_name: &str,
    client_ip: &str,
    caller: CallerKind,
) -> Option<(Principal, Option<IpAddr>)> {
    match caller {
        CallerKind::Scanner => service(actor, actor_name, client_ip, "service:scanner")
            .then_some((Principal::Scanner, None)),
        CallerKind::Pay => {
            service(actor, actor_name, client_ip, "service:pay").then_some((Principal::Pay, None))
        }
        CallerKind::Tgbot => match actor {
            "service:notifier" => service(actor, actor_name, client_ip, "service:notifier")
                .then_some((Principal::Notifier, None)),
            _ => service(actor, actor_name, client_ip, "service:announcer")
                .then_some((Principal::Announcer, None)),
        },
        CallerKind::Cards => service(actor, actor_name, client_ip, "service:cards")
            .then_some((Principal::Cards, None)),
        CallerKind::Web => {
            if actor == "service:directory" {
                return service(actor, actor_name, client_ip, "service:directory")
                    .then_some((Principal::Directory, None));
            }
            let ip = parse_canonical(client_ip)?;
            if actor == "anon" {
                return (actor_name == "-").then_some((Principal::Anon, Some(ip)));
            }
            let (id, role) = actor.strip_prefix("user:")?.split_once(':')?;
            let id = lowercase_uuid(id)?;
            let role = Role::parse(role).ok()?;
            let name = Username::parse(actor_name).ok()?;
            Some((
                Principal::User(UserPrincipal {
                    id: UserId(id),
                    name,
                    role,
                }),
                Some(ip),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_query_sorts_and_reencodes() {
        let (canonical, pairs) = parse_query(Some("q=%C5%9Fifre%20ara&limit=20&after=")).unwrap();
        assert_eq!(canonical, "after=&limit=20&q=%C5%9Fifre%20ara");
        assert_eq!(pairs["q"], "\u{015f}ifre ara");
        assert_eq!(parse_query(Some("b=1&&a")).unwrap().0, "a=&b=1");
        assert_eq!(parse_query(Some("x=a+b")).unwrap().0, "x=a%2Bb");
        assert_eq!(parse_query(Some("k=%7e%41")).unwrap().0, "k=~A");
        assert_eq!(parse_query(None).unwrap().0, "");
        assert_eq!(parse_query(Some("a=1&a=2")), Err(QueryError::Duplicate));
        assert_eq!(parse_query(Some("a=%zz")), Err(QueryError::Invalid));
        assert_eq!(parse_query(Some("a=%c3")), Err(QueryError::Invalid));
        assert_eq!(parse_query(Some("a=%2")), Err(QueryError::Invalid));
    }

    #[test]
    fn rejects_ambiguous_paths() {
        assert!(path_allowed("/internal/v1/pastes"));
        for bad in [
            "/internal/v1/pastes%2Fx",
            "/internal/v1/pastes%2fx",
            "/internal/v1/a%5Cb",
            "/internal/v1/a%00",
            "/internal//v1",
            "/internal/./v1",
            "/internal/v1/..",
            "/internal/../v1/x",
            "internal/v1",
        ] {
            assert!(!path_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn actors_are_bound_to_their_caller() {
        let uuid = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";
        let user = format!("user:{uuid}:moderator");
        assert!(matches!(
            parse_actor(&user, "mod_ayse", "198.51.100.23", CallerKind::Web),
            Some((Principal::User(_), Some(_)))
        ));
        assert!(parse_actor("anon", "-", "203.0.113.7", CallerKind::Web).is_some());
        assert!(parse_actor("service:scanner", "-", "-", CallerKind::Scanner).is_some());
        assert!(parse_actor("service:scanner", "-", "-", CallerKind::Web).is_none());
        assert!(parse_actor("anon", "-", "203.0.113.7", CallerKind::Scanner).is_none());
        assert!(matches!(
            parse_actor("service:pay", "-", "-", CallerKind::Pay),
            Some((Principal::Pay, None))
        ));
        assert!(matches!(
            parse_actor("service:announcer", "-", "-", CallerKind::Tgbot),
            Some((Principal::Announcer, None))
        ));
        for (actor, caller) in [
            ("service:pay", CallerKind::Tgbot),
            ("service:pay", CallerKind::Web),
            ("service:pay", CallerKind::Scanner),
            ("service:announcer", CallerKind::Pay),
            ("service:announcer", CallerKind::Web),
            ("service:tgbot", CallerKind::Tgbot),
            ("service:scanner", CallerKind::Pay),
            ("anon", CallerKind::Pay),
            ("anon", CallerKind::Tgbot),
        ] {
            assert!(parse_actor(actor, "-", "-", caller).is_none(), "{actor}");
        }
        assert!(parse_actor("service:pay", "pay", "-", CallerKind::Pay).is_none());
        assert!(parse_actor("service:pay", "-", "127.0.0.1", CallerKind::Pay).is_none());
        assert!(parse_actor(&user, "mod_ayse", "-", CallerKind::Pay).is_none());
        assert!(parse_actor(&user, "-", "198.51.100.23", CallerKind::Web).is_none());
        assert!(parse_actor(&user, "Mod", "198.51.100.23", CallerKind::Web).is_none());
        assert!(parse_actor("anon", "alice", "203.0.113.7", CallerKind::Web).is_none());
        assert!(parse_actor("anon", "-", "-", CallerKind::Web).is_none());
        assert!(parse_actor("anon", "-", "::ffff:1.2.3.4", CallerKind::Web).is_none());
        assert!(
            parse_actor(
                &format!("user:{uuid}:root"),
                "x_y",
                "1.2.3.4",
                CallerKind::Web
            )
            .is_none()
        );
        assert!(
            parse_actor(
                &format!("user:{}:user", uuid.to_uppercase()),
                "abc",
                "1.2.3.4",
                CallerKind::Web
            )
            .is_none()
        );
        assert!(
            parse_actor(
                &format!("user:{uuid}:user:x"),
                "abc",
                "1.2.3.4",
                CallerKind::Web
            )
            .is_none()
        );
    }

    fn signed(page: Option<&str>) -> Signed<'_> {
        Signed {
            method: "GET",
            path: "/internal/v1/archive",
            canonical_query: "limit=20",
            timestamp: "1793426600",
            nonce: "EBESExQVFhcYGRobHB0eHw",
            key_id: "web-1",
            actor: "anon",
            actor_name: "-",
            client_ip: "203.0.113.7",
            page,
        }
    }

    #[test]
    fn the_page_id_is_a_signed_twelfth_line() {
        let without = signed(None).canonical(b"");
        assert_eq!(without.lines().count(), 11);
        assert!(
            without.ends_with("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        let page = "AAECAwQFBgcICQoLDA0ODw";
        let with = signed(Some(page)).canonical(b"");
        assert_eq!(with, format!("{without}\n{page}"));
        let key = Secret32::from_hex(&"11".repeat(32)).unwrap();
        let signature = signed(Some(page)).sign(&key, b"");
        assert!(signed(Some(page)).verify(&key, b"", &signature));
        assert!(!signed(None).verify(&key, b"", &signature));
        assert!(!signed(Some("AAECAwQFBgcICQoLDA0OEA")).verify(&key, b"", &signature));
        let plain = signed(None).sign(&key, b"");
        assert!(!signed(Some(page)).verify(&key, b"", &plain));
        assert_eq!(
            plain,
            hex::encode(hmac_sha256(key.expose(), &[without.as_bytes()]))
        );
    }

    #[test]
    fn page_ids_come_only_from_web_page_actors() {
        let user = Principal::User(UserPrincipal {
            id: UserId(uuid::Uuid::nil()),
            name: Username::parse("ayla_dev").unwrap(),
            role: Role::User,
        });
        assert!(page_allowed(CallerKind::Web, &Principal::Anon));
        assert!(page_allowed(CallerKind::Web, &user));
        assert!(!page_allowed(CallerKind::Web, &Principal::Directory));
        for caller in [
            CallerKind::Scanner,
            CallerKind::Pay,
            CallerKind::Tgbot,
            CallerKind::Cards,
        ] {
            assert!(!page_allowed(caller, &Principal::Anon));
            assert!(!page_allowed(caller, &user));
        }
        assert!(page_valid("AAECAwQFBgcICQoLDA0ODw"));
        assert!(!page_valid("AAECAwQFBgcICQoLDA0OD"));
        assert!(!page_valid("AAECAwQFBgcICQoLDA0ODx"));
    }

    #[test]
    fn header_patterns() {
        assert!(key_id_valid("web-1"));
        assert!(!key_id_valid("web-12345"));
        assert_eq!(timestamp_valid("1793426600"), Some(1_793_426_600));
        assert_eq!(timestamp_valid("0793426600"), None);
        assert_eq!(timestamp_valid("179342660"), None);
        assert_eq!(timestamp_valid("+793426600"), None);
        assert!(nonce_valid("EBESExQVFhcYGRobHB0eHw"));
        assert!(!nonce_valid("EBESExQVFhcYGRobHB0eH"));
        assert!(!nonce_valid("EBESExQVFhcYGRobHB0eH="));
    }
}
