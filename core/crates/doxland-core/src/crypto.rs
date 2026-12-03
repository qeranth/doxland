use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

pub fn hmac_sha256(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(key);
    let mut mac = <Hmac<Sha256> as KeyInit>::new(&block.into());
    block.zeroize();
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

pub fn hmac_sha256_var(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() <= block.len() {
        block[..key.len()].copy_from_slice(key);
    } else {
        block[..32].copy_from_slice(&sha256(key));
    }
    let mut mac = <Hmac<Sha256> as KeyInit>::new(&block.into());
    block.zeroize();
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    rand::fill(&mut out[..]);
    out
}

pub fn random_base62(len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut buf = [0u8; 64];
    while out.len() < len {
        rand::fill(&mut buf[..]);
        for byte in buf {
            if out.len() == len {
                break;
            }
            if byte < 248 {
                out.push(char::from(BASE62[usize::from(byte % 62)]));
            }
        }
    }
    out
}

pub fn is_base62(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64_standard(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn is_b64url(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub const fn b64url_len(bytes: usize) -> usize {
    (bytes * 4).div_ceil(3)
}

pub fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    if !is_b64url(text) {
        return None;
    }
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub fn b64url_decode_exact<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != b64url_len(N) {
        return None;
    }
    b64url_decode(text)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_input_is_refused_outside_its_alphabet_and_length() {
        assert!(is_b64url("") && is_b64url("AZaz09-_"));
        for refused in ["a+b", "a/b", "ab==", "a b", "é", "a\0"] {
            assert!(!is_b64url(refused), "{refused}");
            assert_eq!(b64url_decode(refused), None, "{refused}");
        }
        assert_eq!(b64url_decode("AQID"), Some(vec![1, 2, 3]));
        assert_eq!(b64url_decode("A"), None);
        assert_eq!(b64url_decode_exact::<3>("AQID"), Some([1, 2, 3]));
        assert_eq!(b64url_decode_exact::<3>("AQI"), None);
        assert_eq!(b64url_decode_exact::<2>("AQID"), None);
        assert_eq!(b64_standard(&[0xfb, 0xff]), "+/8=");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn hmac_matches_rfc_4231_style_reference() {
        let key = [0x0bu8; 32];
        let tag = hmac_sha256(&key, &[b"Hi ", b"There"]);
        let expected = {
            let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&key).unwrap();
            mac.update(b"Hi There");
            let out: [u8; 32] = mac.finalize().into_bytes().into();
            out
        };
        assert_eq!(tag, expected);
    }

    #[test]
    fn variable_length_keys_follow_rfc_2104() {
        let short = hmac_sha256_var(
            b"key",
            &[b"The quick brown fox ", b"jumps over the lazy dog"],
        );
        assert_eq!(
            hex::encode(short),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert_eq!(
            hmac_sha256_var(&[0x0b; 32], &[b"Hi There"]),
            hmac_sha256(&[0x0b; 32], &[b"Hi There"])
        );
        let long = [0xaa; 131];
        assert_eq!(
            hex::encode(hmac_sha256_var(
                &long,
                &[b"Test Using Larger Than Block-Size Key - Hash Key First"]
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn base62_has_requested_length_and_alphabet() {
        for len in [1, 12, 32, 100] {
            let value = random_base62(len);
            assert_eq!(value.len(), len);
            assert!(is_base62(&value));
        }
        assert_ne!(random_base62(32), random_base62(32));
    }

    #[test]
    fn exact_decoding_rejects_wrong_lengths_and_padding() {
        let encoded = b64url(&[7u8; 16]);
        assert_eq!(encoded.len(), 22);
        assert_eq!(b64url_decode_exact::<16>(&encoded), Some([7u8; 16]));
        assert!(b64url_decode_exact::<16>(&format!("{encoded}==")).is_none());
        assert!(b64url_decode_exact::<32>(&encoded).is_none());
        assert!(b64url_decode_exact::<16>(&encoded.replace('B', "+")).is_none());
        assert_eq!(b64url_len(32), 43);
        assert_eq!(b64url_len(12), 16);
    }

    #[test]
    fn constant_time_compare_checks_length() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"abcd"));
    }
}
