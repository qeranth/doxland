use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::encoding::{decode_array, decode_bounded};
use crate::error::{Error, Invalid};
use crate::kdf::{MasterKey, Passphrase};
use crate::limits::{KEY_LEN, NONCE_LEN, TAG_LEN, V1_ENVELOPE_MAX_BYTES};
use crate::paste::open_record;

pub const KDF_NONE: &str = "none";
pub const KDF_PBKDF2: &str = "pbkdf2-sha256-600000";
const PBKDF2_ROUNDS: u32 = 600_000;
const SALT_LEN: usize = 16;
const HKDF_INFO: &[u8] = b"doxland-e2e-v1:aes-256-gcm";
const AAD_PREFIX: &str = "doxland-e2e:v1:";

struct Parsed {
    kdf: &'static str,
    salt: [u8; SALT_LEN],
    iv: [u8; NONCE_LEN],
    ct: Zeroizing<Vec<u8>>,
}

pub fn is_v1(text: &str) -> bool {
    text.starts_with('{')
}

pub fn validate(text: &str) -> Result<(), Invalid> {
    parse(text).map(|_| ())
}

fn parse(text: &str) -> Result<Parsed, Invalid> {
    if text.len() > V1_ENVELOPE_MAX_BYTES {
        return Err(Invalid::TooLarge);
    }
    let rest = text
        .strip_prefix(r#"{"v":1,"kdf":""#)
        .ok_or(Invalid::Magic)?;
    let (kdf, rest) = if let Some(rest) = rest.strip_prefix(KDF_PBKDF2) {
        (KDF_PBKDF2, rest)
    } else if let Some(rest) = rest.strip_prefix(KDF_NONE) {
        (KDF_NONE, rest)
    } else {
        return Err(Invalid::Kdf);
    };
    let rest = rest.strip_prefix(r#"","salt":""#).ok_or(Invalid::Field)?;
    let (salt, rest) = rest.split_at_checked(22).ok_or(Invalid::Truncated)?;
    let rest = rest.strip_prefix(r#"","iv":""#).ok_or(Invalid::Field)?;
    let (iv, rest) = rest.split_at_checked(16).ok_or(Invalid::Truncated)?;
    let rest = rest.strip_prefix(r#"","ct":""#).ok_or(Invalid::Field)?;
    let ct = rest.strip_suffix(r#""}"#).ok_or(Invalid::Field)?;
    let salt = decode_array::<SALT_LEN>(salt).ok_or(Invalid::Encoding)?;
    let iv = decode_array::<NONCE_LEN>(iv).ok_or(Invalid::Encoding)?;
    let ct = decode_bounded(ct, V1_ENVELOPE_MAX_BYTES).ok_or(Invalid::Encoding)?;
    if ct.len() < TAG_LEN {
        return Err(Invalid::Size);
    }
    Ok(Parsed {
        kdf,
        salt: *salt,
        iv: *iv,
        ct,
    })
}

pub fn needs_passphrase(text: &str) -> Result<bool, Invalid> {
    parse(text).map(|parsed| parsed.kdf == KDF_PBKDF2)
}

pub fn open(
    text: &str,
    key: &MasterKey,
    passphrase: Option<&Passphrase>,
) -> Result<Zeroizing<String>, Error> {
    let parsed = parse(text)?;
    let mut ikm = Zeroizing::new(Vec::with_capacity(2 * KEY_LEN));
    ikm.extend_from_slice(key.bytes());
    if parsed.kdf == KDF_PBKDF2 {
        let passphrase = passphrase.ok_or(Error::PassphraseRequired)?;
        let mut stretched = Zeroizing::new([0u8; KEY_LEN]);
        pbkdf2::pbkdf2_hmac::<Sha256>(
            passphrase.bytes(),
            &parsed.salt,
            PBKDF2_ROUNDS,
            stretched.as_mut_slice(),
        );
        ikm.extend_from_slice(stretched.as_slice());
    }
    let mut aes_key = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha256>::new(Some(&parsed.salt), &ikm)
        .expand(HKDF_INFO, aes_key.as_mut_slice())
        .map_err(|_| Error::Decrypt)?;
    let aad = format!("{AAD_PREFIX}{}", parsed.kdf);
    let plain = open_record(&aes_key, &parsed.iv, aad.as_bytes(), &parsed.ct)?;
    let text = core::str::from_utf8(&plain).map_err(|_| Error::Decrypt)?;
    Ok(Zeroizing::new(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_is_canonical() {
        let good = r#"{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}"#;
        assert_eq!(validate(good), Ok(()));
        assert_eq!(needs_passphrase(good), Ok(false));
        let cases = [
            (good.replace(r#""v":1"#, r#""v":2"#), Invalid::Magic),
            (good.replace("none", "scrypt"), Invalid::Kdf),
            (good.replace(r#","salt""#, r#", "salt""#), Invalid::Field),
            (
                good.replace(r#""ct":"AAAAAAAAAAAAAAAAAAAAAA""#, r#""ct":"AAAA""#),
                Invalid::Size,
            ),
            (
                good.replace(
                    "AAAAAAAAAAAAAAAAAAAAAA\",\"iv",
                    "AAAAAAAAAAAAAAAAAAAAAB\",\"iv",
                ),
                Invalid::Encoding,
            ),
            (format!("{good} "), Invalid::Field),
            (good.replace(r#""}"#, r#"","x":"y"}"#), Invalid::Encoding),
        ];
        for (text, expected) in cases {
            assert_eq!(validate(&text), Err(expected), "{text}");
        }
        assert!(is_v1(good));
        assert!(!is_v1("RFhFMgI"));
    }
}
