use core::fmt;

use argon2::{Algorithm, Argon2, Block, Params, Version};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

use crate::encoding::{decode_array, encode_secret};
use crate::error::{Error, InputError, Invalid};
use crate::format::Label;
use crate::limits::{
    ARGON_COST_MAX, ARGON_M_MAX_KIB, ARGON_M_MIN_KIB, ARGON_M_STEP_KIB, ARGON_P, ARGON_T_MAX,
    ARGON_T_MIN, KEY_LEN, KEY_PASSPHRASE_DEFAULT, PASSPHRASE_MAX_BYTES, PASSPHRASE_ONLY_DEFAULT,
    PASSPHRASE_ONLY_M_MIN_KIB, PASSPHRASE_ONLY_T_MIN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Key,
    KeyPassphrase,
    Passphrase,
}

impl Mode {
    pub const fn byte(self) -> u8 {
        match self {
            Self::Key => 1,
            Self::KeyPassphrase => 2,
            Self::Passphrase => 3,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Key),
            2 => Some(Self::KeyPassphrase),
            3 => Some(Self::Passphrase),
            _ => None,
        }
    }

    pub const fn uses_key(self) -> bool {
        matches!(self, Self::Key | Self::KeyPassphrase)
    }

    pub const fn uses_passphrase(self) -> bool {
        matches!(self, Self::KeyPassphrase | Self::Passphrase)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArgonParams {
    m_kib: u32,
    t: u32,
}

pub(crate) const ACCOUNT_ARGON: ArgonParams = ArgonParams {
    m_kib: 65_536,
    t: 3,
};

impl ArgonParams {
    pub fn new(mode: Mode, m_kib: u32, t: u32) -> Result<Self, Invalid> {
        let params = Self { m_kib, t };
        if params.allowed(mode) {
            Ok(params)
        } else {
            Err(Invalid::Kdf)
        }
    }

    pub const fn default_for(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Key => None,
            Mode::KeyPassphrase => Some(Self {
                m_kib: KEY_PASSPHRASE_DEFAULT.0,
                t: KEY_PASSPHRASE_DEFAULT.1,
            }),
            Mode::Passphrase => Some(Self {
                m_kib: PASSPHRASE_ONLY_DEFAULT.0,
                t: PASSPHRASE_ONLY_DEFAULT.1,
            }),
        }
    }

    pub const fn m_kib(self) -> u32 {
        self.m_kib
    }

    pub const fn t(self) -> u32 {
        self.t
    }

    pub const fn p(self) -> u32 {
        ARGON_P
    }

    pub const fn allowed(self, mode: Mode) -> bool {
        let (m_min, t_min) = match mode {
            Mode::Key => return false,
            Mode::KeyPassphrase => (ARGON_M_MIN_KIB, ARGON_T_MIN),
            Mode::Passphrase => (PASSPHRASE_ONLY_M_MIN_KIB, PASSPHRASE_ONLY_T_MIN),
        };
        self.m_kib >= m_min
            && self.m_kib <= ARGON_M_MAX_KIB
            && self.m_kib.is_multiple_of(ARGON_M_STEP_KIB)
            && self.t >= t_min
            && self.t <= ARGON_T_MAX
            && (self.m_kib as u64) * (self.t as u64) <= ARGON_COST_MAX
    }
}

pub struct MasterKey(Zeroizing<[u8; KEY_LEN]>);

impl MasterKey {
    pub const fn new(bytes: Zeroizing<[u8; KEY_LEN]>) -> Self {
        Self(bytes)
    }

    pub fn parse(text: &str) -> Result<Self, Error> {
        decode_array::<KEY_LEN>(text).map(Self).ok_or(Error::Link)
    }

    pub fn encode(&self) -> Zeroizing<String> {
        encode_secret(self.0.as_slice())
    }

    pub(crate) fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey(..)")
    }
}

pub struct Passphrase {
    bytes: Zeroizing<Vec<u8>>,
    chars: usize,
}

impl Passphrase {
    pub fn new(text: &str) -> Result<Self, Error> {
        if text.is_empty() || text.len() > PASSPHRASE_MAX_BYTES * 4 {
            return Err(InputError::Passphrase.into());
        }
        let mut normalized = Zeroizing::new(String::with_capacity(text.len() * 3 + 16));
        normalized.extend(text.nfc());
        if normalized.len() > PASSPHRASE_MAX_BYTES {
            return Err(InputError::Passphrase.into());
        }
        let chars = normalized.chars().count();
        let mut bytes = Zeroizing::new(Vec::with_capacity(normalized.len()));
        bytes.extend_from_slice(normalized.as_bytes());
        Ok(Self { bytes, chars })
    }

    pub const fn chars(&self) -> usize {
        self.chars
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(..)")
    }
}

pub fn argon2id(
    passphrase: &[u8],
    salt: &[u8],
    params: ArgonParams,
) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    if passphrase.is_empty() || passphrase.len() > PASSPHRASE_MAX_BYTES {
        return Err(InputError::Passphrase.into());
    }
    let argon_params = Params::new(params.m_kib, params.t, ARGON_P, Some(KEY_LEN))
        .map_err(|_| Error::Invalid(Invalid::Kdf))?;
    let blocks = argon_params.block_count();
    let context = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut memory: Vec<Block> = Vec::new();
    memory
        .try_reserve_exact(blocks)
        .map_err(|_| Error::Memory)?;
    memory.resize(blocks, Block::new());
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    let result =
        context.hash_password_into_with_memory(passphrase, salt, out.as_mut_slice(), &mut memory);
    memory.zeroize();
    result.map_err(|_| Error::Invalid(Invalid::Kdf))?;
    Ok(out)
}

pub fn hkdf(
    ikm: &[u8],
    salt: &[u8],
    label: Label,
    context: &[u8],
) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    let kdf = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut okm = Zeroizing::new([0u8; KEY_LEN]);
    kdf.expand_multi_info(&[label.tag(), context], okm.as_mut_slice())
        .map_err(|_| Error::Decrypt)?;
    Ok(okm)
}

pub fn hmac(key: &[u8; KEY_LEN], parts: &[&[u8]]) -> Result<[u8; 32], Error> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).map_err(|_| Error::Decrypt)?;
    for part in parts {
        mac.update(part);
    }
    Ok(mac.finalize().into_bytes().into())
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_bytes_round_trip() {
        for mode in [Mode::Key, Mode::KeyPassphrase, Mode::Passphrase] {
            assert_eq!(Mode::from_byte(mode.byte()), Some(mode));
        }
        assert_eq!(Mode::from_byte(0), None);
        assert_eq!(Mode::from_byte(4), None);
    }

    #[test]
    fn argon_policy_bounds() {
        let kp = Mode::KeyPassphrase;
        let po = Mode::Passphrase;
        assert!(ArgonParams::new(kp, 32_768, 2).is_ok());
        assert!(ArgonParams::new(kp, 31_744, 2).is_err());
        assert!(ArgonParams::new(kp, 32_768, 1).is_err());
        assert!(ArgonParams::new(kp, 33_000, 2).is_err());
        assert!(ArgonParams::new(kp, 1_048_576, 4).is_ok());
        assert!(ArgonParams::new(kp, 1_048_576, 5).is_err());
        assert!(ArgonParams::new(kp, 1_049_600, 2).is_err());
        assert!(ArgonParams::new(kp, 65_536, 10).is_ok());
        assert!(ArgonParams::new(kp, 65_536, 11).is_err());
        assert!(ArgonParams::new(po, 65_536, 3).is_err());
        assert!(ArgonParams::new(po, 131_072, 2).is_err());
        assert!(ArgonParams::new(po, 131_072, 3).is_ok());
        assert!(ArgonParams::new(Mode::Key, 65_536, 3).is_err());
        for mode in [kp, po] {
            let defaults = ArgonParams::default_for(mode);
            assert!(defaults.is_some_and(|p| p.allowed(mode)));
        }
        assert_eq!(ArgonParams::default_for(Mode::Key), None);
    }

    #[test]
    fn passphrases_are_nfc_and_bounded() {
        let composed = Passphrase::new("caf\u{00E9}").map(|p| p.bytes().to_vec());
        let decomposed = Passphrase::new("cafe\u{0301}").map(|p| p.bytes().to_vec());
        assert_eq!(composed, decomposed);
        assert!(Passphrase::new("").is_err());
        assert!(Passphrase::new(&"a".repeat(1024)).is_ok());
        assert!(Passphrase::new(&"a".repeat(1025)).is_err());
        assert!(Passphrase::new(&"\u{00E9}".repeat(513)).is_err());
        assert_eq!(Passphrase::new("\u{1F600}x").map(|p| p.chars()), Ok(2));
    }

    #[test]
    fn master_keys_parse_strictly_and_redact() {
        let text = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        let key = MasterKey::parse(text);
        assert!(key.is_ok());
        assert_eq!(key.map(|k| k.encode().to_string()), Ok(text.to_owned()));
        assert!(MasterKey::parse("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh9").is_err());
        assert!(MasterKey::parse("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh").is_err());
        assert!(MasterKey::parse("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").is_err());
        let debug = format!("{:?}", MasterKey::new(Zeroizing::new([9u8; 32])));
        assert_eq!(debug, "MasterKey(..)");
        assert_eq!(
            format!("{:?}", Passphrase::new("secret words")),
            "Ok(Passphrase(..))"
        );
    }

    #[test]
    fn constant_time_equality() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
    }

    #[test]
    fn argon2id_matches_rfc_9106_shape() {
        let params = ArgonParams { m_kib: 32, t: 3 };
        let out = argon2id(b"password", b"somesaltsomesalt", params);
        assert!(out.is_ok());
        let again = argon2id(b"password", b"somesaltsomesalt", params);
        assert_eq!(out.map(|o| *o), again.map(|o| *o));
        assert_eq!(
            argon2id(b"", b"somesaltsomesalt", params).map(|o| *o),
            Err(Error::Input(InputError::Passphrase))
        );
    }
}
