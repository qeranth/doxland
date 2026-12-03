use core::fmt;

use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::aead::{is_zero, random_array};
use crate::error::SealError;

pub const KEY_LEN: usize = 32;

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretBytes({} bytes, redacted)", self.0.len())
    }
}

macro_rules! secret_key {
    ($name:ident) => {
        #[derive(Clone, Zeroize, ZeroizeOnDrop)]
        pub struct $name([u8; KEY_LEN]);

        impl $name {
            pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Result<Self, SealError> {
                let mut bytes = Zeroizing::new(bytes);
                if is_zero(bytes.as_slice()) {
                    return Err(SealError::Random);
                }
                Ok(Self(core::mem::take(&mut *bytes)))
            }

            pub fn from_slice(bytes: &[u8]) -> Result<Self, SealError> {
                let array: [u8; KEY_LEN] = bytes.try_into().map_err(|_| SealError::Format)?;
                Self::from_bytes(array)
            }

            pub fn generate() -> Result<Self, SealError> {
                Self::from_bytes(random_array()?)
            }

            pub fn expose(&self) -> &[u8; KEY_LEN] {
                &self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(redacted)"))
            }
        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                use subtle::ConstantTimeEq;
                self.0.ct_eq(&other.0).into()
            }
        }

        impl Eq for $name {}
    };
}

secret_key!(DataKey);
secret_key!(Kek);
secret_key!(PurposeKey);
secret_key!(EpochKey);
secret_key!(RootKey);

pub(crate) fn hkdf32(ikm: &[u8], salt: &[u8], info: &[&[u8]]) -> Result<[u8; KEY_LEN], SealError> {
    let mut out = [0u8; KEY_LEN];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand_multi_info(info, &mut out)
        .map_err(|_| SealError::Format)?;
    Ok(out)
}

pub(crate) fn hkdf_into(
    ikm: &[u8],
    salt: &[u8],
    info: &[&[u8]],
    out: &mut [u8],
) -> Result<(), SealError> {
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand_multi_info(info, out)
        .map_err(|_| SealError::Format)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let key = DataKey::from_bytes([7; 32]).unwrap();
        let text = format!("{key:?}");
        assert_eq!(text, "DataKey(redacted)");
        assert!(!text.contains('7'));
        let secret = SecretBytes::new(vec![0x41; 5]);
        assert_eq!(format!("{secret:?}"), "SecretBytes(5 bytes, redacted)");
        for text in [
            format!("{:?}", Kek::from_bytes([9; 32]).unwrap()),
            format!("{:?}", PurposeKey::from_bytes([9; 32]).unwrap()),
            format!("{:?}", EpochKey::from_bytes([9; 32]).unwrap()),
            format!("{:?}", RootKey::from_bytes([9; 32]).unwrap()),
        ] {
            assert!(text.ends_with("(redacted)"));
            assert!(!text.contains('9'));
        }
    }

    #[test]
    fn zero_keys_are_refused() {
        assert_eq!(DataKey::from_bytes([0; 32]), Err(SealError::Random));
        assert_eq!(PurposeKey::from_slice(&[1; 31]), Err(SealError::Format));
    }

    #[test]
    fn rfc5869_case_1() {
        let ikm = [0x0b; 22];
        let salt: Vec<u8> = (0u8..=0x0c).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9).collect();
        let mut out = [0u8; 42];
        hkdf_into(&ikm, &salt, &[&info], &mut out).unwrap();
        let hex = hex::encode(out);
        assert_eq!(
            hex,
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
    }
}
