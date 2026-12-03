use std::fmt;

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Secret32(Zeroizing<[u8; 32]>);

impl Secret32 {
    pub fn from_hex(value: &str) -> Option<Secret32> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(value, &mut bytes[..]).ok()?;
        Some(Secret32(bytes))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn same_as(&self, other: &Secret32) -> bool {
        bool::from(self.0[..].ct_eq(&other.0[..]))
    }
}

impl fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret32(<redacted>)")
    }
}

#[derive(Clone)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(value: String) -> SecretString {
        SecretString(Zeroizing::new(value))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lowercase_hex_only() {
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let secret = Secret32::from_hex(hex).unwrap();
        assert_eq!(secret.expose()[31], 0x1f);
        assert!(Secret32::from_hex(&hex.to_uppercase()).is_none());
        assert!(Secret32::from_hex(&hex[..62]).is_none());
        assert!(Secret32::from_hex(&format!("{hex}00")).is_none());
        assert!(Secret32::from_hex(&hex.replace('0', "g")).is_none());
    }

    #[test]
    fn debug_never_shows_the_value() {
        let secret =
            Secret32::from_hex("abababababababababababababababababababababababababababababababab")
                .unwrap();
        assert_eq!(format!("{secret:?}"), "Secret32(<redacted>)");
        let text = SecretString::new("postgres://user:hunter2@host/db".to_owned());
        assert!(!format!("{text:?}").contains("hunter2"));
    }

    #[test]
    fn compares_by_value() {
        let a = Secret32::from_hex(&"11".repeat(32)).unwrap();
        let b = Secret32::from_hex(&"11".repeat(32)).unwrap();
        let c = Secret32::from_hex(&"12".repeat(32)).unwrap();
        assert!(a.same_as(&b));
        assert!(!a.same_as(&c));
    }
}
