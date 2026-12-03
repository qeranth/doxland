use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const ID_LEN: usize = 16;
pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub const SIGNATURE_LEN: usize = 64;

pub type Id = [u8; ID_LEN];

const DM_PREFIX: &[u8] = b"doxland-dm-v1 ";
const CREW_PREFIX: &[u8] = b"doxland-crew-v1 ";
const GROUP_PREFIX: &[u8] = b"doxland-group-v1 ";
const ACCOUNT_PREFIX: &[u8] = b"doxland-account-v1 ";

fn label(prefix: &[u8], name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + name.len() + 1);
    out.extend_from_slice(prefix);
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out
}

pub fn t_d(name: &str) -> Vec<u8> {
    label(DM_PREFIX, name)
}

pub fn t_c(name: &str) -> Vec<u8> {
    label(CREW_PREFIX, name)
}

pub fn t_a(name: &str) -> Vec<u8> {
    label(ACCOUNT_PREFIX, name)
}

pub fn t_g(name: &str) -> Vec<u8> {
    label(GROUP_PREFIX, name)
}

pub(crate) fn hkdf<const N: usize>(
    ikm: &[u8],
    salt: &[u8],
    info: &[&[u8]],
) -> Result<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0u8; N]);
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand_multi_info(info, out.as_mut_slice())
        .map_err(|_| Error::Decrypt)?;
    Ok(out)
}

pub(crate) fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> Result<[u8; 32]> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).map_err(|_| Error::Decrypt)?;
    for part in parts {
        mac.update(part);
    }
    Ok(mac.finalize().into_bytes().into())
}

pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

pub fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |acc, b| acc | b) == 0
}

pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

pub const fn padme(len: usize) -> usize {
    if len < 2 {
        return len;
    }
    let exponent = usize::BITS - 1 - len.leading_zeros();
    let significant = u32::BITS - exponent.leading_zeros();
    let low = exponent - significant;
    let mask = (1usize << low) - 1;
    len.saturating_add(mask) & !mask
}

pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    error: Error,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], error: Error) -> Reader<'a> {
        Reader {
            bytes,
            pos: 0,
            error,
        }
    }

    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or(self.error)?;
        let out = self.bytes.get(self.pos..end).ok_or(self.error)?;
        self.pos = end;
        Ok(out)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| self.error)
    }

    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    pub(crate) fn magic(&mut self, magic: [u8; 4], version: u8) -> Result<()> {
        if self.take(4)? == magic.as_slice() && self.u8()? == version {
            Ok(())
        } else {
            Err(self.error)
        }
    }

    pub(crate) fn consumed(&self) -> usize {
        self.pos
    }

    pub(crate) fn finish(&self) -> Result<()> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(self.error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_end_with_a_nul() {
        assert_eq!(t_d("frank"), b"doxland-dm-v1 frank\0".to_vec());
        assert_eq!(t_c("log"), b"doxland-crew-v1 log\0".to_vec());
        assert_eq!(t_a("crew"), b"doxland-account-v1 crew\0".to_vec());
        assert_eq!(t_g("log"), b"doxland-group-v1 log\0".to_vec());
        assert_ne!(t_g("log"), t_c("log"));
    }

    #[test]
    fn padme_never_overflows_near_the_top() {
        for len in [usize::MAX, usize::MAX - 1, usize::MAX - (1 << 56)] {
            assert!(padme(len) < len);
        }
    }

    #[test]
    fn padme_matches_the_fixed_points() {
        assert_eq!(padme(256), 256);
        assert_eq!(padme(257), 272);
        assert_eq!(padme(21_504), 21_504);
        for len in 256..30_000 {
            let padded = padme(len);
            assert!(padded >= len);
            assert_eq!(padded % 16, 0);
            assert_eq!(padme(padded), padded);
        }
    }

    #[test]
    fn readers_refuse_short_and_trailing_input() {
        let mut reader = Reader::new(&[1, 2, 3], Error::Header);
        assert_eq!(reader.u16(), Ok(0x0102));
        assert_eq!(reader.u16(), Err(Error::Header));
        assert_eq!(reader.finish(), Err(Error::Header));
        let mut reader = Reader::new(b"DXDM\x01", Error::Header);
        assert_eq!(reader.magic(*b"DXDM", 1), Ok(()));
        assert_eq!(reader.finish(), Ok(()));
        let mut wrong = Reader::new(b"DXDM\x02", Error::Header);
        assert_eq!(wrong.magic(*b"DXDM", 1), Err(Error::Header));
    }

    #[test]
    fn zero_and_equality_checks() {
        assert!(is_zero(&[0; 32]));
        assert!(!is_zero(&[0, 0, 1]));
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
    }
}
