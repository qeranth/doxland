use zeroize::Zeroizing;

use crate::encoding::{decode_array, encode};
use crate::error::Error;
use crate::format::Id;
use crate::kdf::MasterKey;
use crate::limits::{ANCHOR_LEN, FRAGMENT_MAX_BYTES, ID_LEN};

#[derive(Debug)]
pub enum LinkSecret {
    V1(MasterKey),
    Key(MasterKey),
    Passphrase([u8; ANCHOR_LEN]),
}

#[derive(Debug, Default)]
pub struct Fragment {
    pub secret: Option<LinkSecret>,
    pub pin: Option<Id>,
}

pub fn parse_fragment(raw: &str) -> Result<Fragment, Error> {
    let text = raw.strip_prefix('#').unwrap_or(raw);
    if text.len() > FRAGMENT_MAX_BYTES {
        return Err(Error::Link);
    }
    let mut fragment = Fragment::default();
    for item in text.split('&') {
        let (name, value) = item.split_once('=').unwrap_or((item, ""));
        let secret = match name {
            "k" => LinkSecret::V1(MasterKey::parse(value)?),
            "k2" => LinkSecret::Key(MasterKey::parse(value)?),
            "p2" => LinkSecret::Passphrase(*decode_array::<ANCHOR_LEN>(value).ok_or(Error::Link)?),
            "h2" => {
                if fragment.pin.is_some() {
                    return Err(Error::Link);
                }
                fragment.pin = Some(*decode_array::<ID_LEN>(value).ok_or(Error::Link)?);
                continue;
            }
            _ => continue,
        };
        if fragment.secret.replace(secret).is_some() {
            return Err(Error::Link);
        }
    }
    match (&fragment.secret, fragment.pin) {
        (None | Some(LinkSecret::V1(_)), Some(_)) => Err(Error::Link),
        _ => Ok(fragment),
    }
}

pub fn key_fragment(key: &MasterKey, pin: Option<&Id>) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(96));
    out.push_str("k2=");
    out.push_str(&key.encode());
    if let Some(pin) = pin {
        out.push_str("&h2=");
        out.push_str(&encode(pin));
    }
    out
}

pub fn passphrase_fragment(anchor: &[u8; ANCHOR_LEN], pin: Option<&Id>) -> String {
    let mut out = format!("p2={}", encode(anchor));
    if let Some(pin) = pin {
        out.push_str("&h2=");
        out.push_str(&encode(pin));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
    const PIN: &str = "ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8";

    #[test]
    fn parses_every_link_form() {
        let v2 = parse_fragment(&format!("#k2={KEY}&L12-L20")).unwrap();
        assert!(matches!(v2.secret, Some(LinkSecret::Key(_))));
        assert!(v2.pin.is_none());
        let v1 = parse_fragment(&format!("k={KEY}")).unwrap();
        assert!(matches!(v1.secret, Some(LinkSecret::V1(_))));
        let pinned = parse_fragment(&format!("k2={KEY}&h2={PIN}")).unwrap();
        assert_eq!(pinned.pin.map(|p| p[0]), Some(0x20));
        let only = parse_fragment("p2=AAECAwQFBgcICQoLDA0ODw").unwrap();
        assert!(matches!(only.secret, Some(LinkSecret::Passphrase(a)) if a[15] == 15));
        let empty = parse_fragment("L3").unwrap();
        assert!(empty.secret.is_none());
        assert!(parse_fragment("").unwrap().secret.is_none());
    }

    #[test]
    fn rejects_ambiguous_or_malformed_links() {
        let bad = [
            format!("k2={KEY}&k2={KEY}"),
            format!("k={KEY}&k2={KEY}"),
            format!("k2={KEY}&p2=AAECAwQFBgcICQoLDA0ODw"),
            format!("h2={PIN}"),
            format!("k={KEY}&h2={PIN}"),
            format!("k2={KEY}&h2={PIN}&h2={PIN}"),
            format!("k2={KEY}x"),
            "k2=".to_owned(),
            "p2=AAECAwQFBgcICQoLDA0ODx".to_owned(),
            format!("k2={}", &KEY[..42]),
            "k".repeat(FRAGMENT_MAX_BYTES + 1),
        ];
        for item in bad {
            assert_eq!(parse_fragment(&item).err(), Some(Error::Link), "{item}");
        }
    }

    #[test]
    fn builders_round_trip() {
        let key = MasterKey::parse(KEY).unwrap();
        let pin = [0x20u8; 32];
        let text = key_fragment(&key, Some(&pin));
        let parsed = parse_fragment(&text).unwrap();
        assert!(matches!(parsed.secret, Some(LinkSecret::Key(_))));
        assert_eq!(parsed.pin, Some(pin));
        let anchor = [5u8; 16];
        let parsed = parse_fragment(&passphrase_fragment(&anchor, None)).unwrap();
        assert!(matches!(parsed.secret, Some(LinkSecret::Passphrase(a)) if a == anchor));
    }
}
