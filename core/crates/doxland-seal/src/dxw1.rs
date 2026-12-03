use core::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::aead::{NONCE_LEN, TAG_LEN, is_zero, open_in_place, seal_in_place};
use crate::error::SealError;
use crate::keys::{DataKey, KEY_LEN, Kek, hkdf32};
use crate::reference::Ref;
use crate::registry::Domain;

pub const MAGIC: &[u8; 4] = b"DXW1";
pub const VERSION: u8 = 0x01;
pub const WRAPPED_LEN: usize = 4 + 1 + 4 + NONCE_LEN + KEY_LEN + TAG_LEN;
pub const WRAP_INFO: &[u8] = b"doxland-keyd-v1 wrap\0";

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct WrapKey([u8; KEY_LEN]);

impl WrapKey {
    pub fn derive(kek: &Kek) -> Result<WrapKey, SealError> {
        Self::derive_raw(kek.expose())
    }

    pub fn derive_raw(kek: &[u8; KEY_LEN]) -> Result<WrapKey, SealError> {
        if is_zero(kek) {
            return Err(SealError::Random);
        }
        Ok(WrapKey(hkdf32(kek, &[], &[WRAP_INFO])?))
    }

    pub fn expose(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for WrapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WrapKey(redacted)")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Wrapped([u8; WRAPPED_LEN]);

impl Wrapped {
    pub fn parse(bytes: &[u8]) -> Result<Wrapped, SealError> {
        let array: [u8; WRAPPED_LEN] = bytes.try_into().map_err(|_| SealError::Format)?;
        let wrapped = Wrapped(array);
        if &array[..4] != MAGIC
            || array[4] != VERSION
            || wrapped.generation() == 0
            || is_zero(wrapped.nonce())
        {
            return Err(SealError::Format);
        }
        Ok(wrapped)
    }

    pub fn generation(&self) -> u32 {
        u32::from_be_bytes([self.0[5], self.0[6], self.0[7], self.0[8]])
    }

    pub fn as_bytes(&self) -> &[u8; WRAPPED_LEN] {
        &self.0
    }

    fn nonce(&self) -> &[u8; NONCE_LEN] {
        self.0[9..9 + NONCE_LEN]
            .try_into()
            .unwrap_or(&[0; NONCE_LEN])
    }
}

impl fmt::Debug for Wrapped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Wrapped(gen {})", self.generation())
    }
}

pub fn aad(generation: u32, domain: Domain, reference: Ref<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 1 + 4 + 1 + 1 + reference.as_bytes().len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&generation.to_be_bytes());
    out.push(domain.id());
    out.push(reference.len_byte());
    out.extend_from_slice(reference.as_bytes());
    out
}

pub fn wrap_raw(
    key: &WrapKey,
    generation: u32,
    domain: Domain,
    reference: Ref<'_>,
    dek: &[u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
) -> Result<Wrapped, SealError> {
    if generation == 0 || is_zero(dek) {
        return Err(SealError::Random);
    }
    let mut out = [0u8; WRAPPED_LEN];
    out[..4].copy_from_slice(MAGIC);
    out[4] = VERSION;
    out[5..9].copy_from_slice(&generation.to_be_bytes());
    out[9..9 + NONCE_LEN].copy_from_slice(&nonce);
    let body = &mut out[9 + NONCE_LEN..9 + NONCE_LEN + KEY_LEN];
    body.copy_from_slice(dek);
    let tag = seal_in_place(
        key.expose(),
        &nonce,
        &aad(generation, domain, reference),
        body,
    )?;
    out[9 + NONCE_LEN + KEY_LEN..].copy_from_slice(&tag);
    Ok(Wrapped(out))
}

pub fn wrap(
    key: &WrapKey,
    generation: u32,
    domain: Domain,
    reference: Ref<'_>,
    dek: &DataKey,
    nonce: [u8; NONCE_LEN],
) -> Result<Wrapped, SealError> {
    wrap_raw(key, generation, domain, reference, dek.expose(), nonce)
}

pub fn unwrap_into(
    key: &WrapKey,
    domain: Domain,
    reference: Ref<'_>,
    wrapped: &Wrapped,
    out: &mut [u8; KEY_LEN],
) -> Result<(), SealError> {
    let bytes = wrapped.as_bytes();
    let nonce: &[u8; NONCE_LEN] = bytes[9..9 + NONCE_LEN]
        .try_into()
        .map_err(|_| SealError::Format)?;
    let tag: &[u8; TAG_LEN] = bytes[9 + NONCE_LEN + KEY_LEN..]
        .try_into()
        .map_err(|_| SealError::Format)?;
    out.copy_from_slice(&bytes[9 + NONCE_LEN..9 + NONCE_LEN + KEY_LEN]);
    let opened = open_in_place(
        key.expose(),
        nonce,
        &aad(wrapped.generation(), domain, reference),
        out,
        tag,
    );
    if opened.is_err() || is_zero(out) {
        out.zeroize();
        return Err(SealError::AuthFailed);
    }
    Ok(())
}

pub fn unwrap(
    key: &WrapKey,
    domain: Domain,
    reference: Ref<'_>,
    wrapped: &Wrapped,
) -> Result<DataKey, SealError> {
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    unwrap_into(key, domain, reference, wrapped, &mut out)?;
    DataKey::from_bytes(*out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kw() -> WrapKey {
        WrapKey::derive(&Kek::from_bytes([3; 32]).unwrap()).unwrap()
    }

    #[test]
    fn round_trip_and_binding() {
        let dek = DataKey::from_bytes([5; 32]).unwrap();
        let reference = Ref::new("AbCdEfGh1234").unwrap();
        let wrapped = wrap(&kw(), 7, Domain::PASTE, reference, &dek, [9; 24]).unwrap();
        assert_eq!(wrapped.as_bytes().len(), 81);
        assert_eq!(wrapped.generation(), 7);
        assert_eq!(Wrapped::parse(wrapped.as_bytes()).unwrap(), wrapped);
        assert_eq!(
            unwrap(&kw(), Domain::PASTE, reference, &wrapped).unwrap(),
            dek
        );
        let other = Ref::new("AbCdEfGh1235").unwrap();
        assert_eq!(
            unwrap(&kw(), Domain::PASTE, other, &wrapped),
            Err(SealError::AuthFailed)
        );
        assert_eq!(
            unwrap(&kw(), Domain::REPORT, reference, &wrapped),
            Err(SealError::AuthFailed)
        );
        let mut regen = *wrapped.as_bytes();
        regen[8] = 8;
        let regen = Wrapped::parse(&regen).unwrap();
        assert_eq!(
            unwrap(&kw(), Domain::PASTE, reference, &regen),
            Err(SealError::AuthFailed)
        );
        let other_key = WrapKey::derive(&Kek::from_bytes([4; 32]).unwrap()).unwrap();
        assert_eq!(
            unwrap(&other_key, Domain::PASTE, reference, &wrapped),
            Err(SealError::AuthFailed)
        );
    }

    #[test]
    fn every_flipped_bit_fails() {
        let dek = DataKey::from_bytes([5; 32]).unwrap();
        let reference = Ref::new("r").unwrap();
        let wrapped = wrap(&kw(), 1, Domain::NOTE, reference, &dek, [1; 24]).unwrap();
        for index in 0..WRAPPED_LEN {
            for bit in 0..8 {
                let mut bytes = *wrapped.as_bytes();
                bytes[index] ^= 1 << bit;
                let failed = match Wrapped::parse(&bytes) {
                    Ok(parsed) => unwrap(&kw(), Domain::NOTE, reference, &parsed).is_err(),
                    Err(_) => true,
                };
                assert!(failed, "byte {index} bit {bit}");
            }
        }
    }

    #[test]
    fn parse_refuses_malformed_records() {
        assert_eq!(Wrapped::parse(&[0; 80]), Err(SealError::Format));
        assert_eq!(Wrapped::parse(&[0; 82]), Err(SealError::Format));
        let dek = DataKey::from_bytes([5; 32]).unwrap();
        let wrapped = wrap(
            &kw(),
            1,
            Domain::NOTE,
            Ref::new("r").unwrap(),
            &dek,
            [1; 24],
        )
        .unwrap();
        let mut zero_gen = *wrapped.as_bytes();
        zero_gen[5..9].copy_from_slice(&[0; 4]);
        assert_eq!(Wrapped::parse(&zero_gen), Err(SealError::Format));
        let mut zero_nonce = *wrapped.as_bytes();
        zero_nonce[9..33].copy_from_slice(&[0; 24]);
        assert_eq!(Wrapped::parse(&zero_nonce), Err(SealError::Format));
        assert_eq!(
            wrap(
                &kw(),
                0,
                Domain::NOTE,
                Ref::new("r").unwrap(),
                &dek,
                [1; 24]
            ),
            Err(SealError::Random)
        );
        assert_eq!(
            wrap(
                &kw(),
                1,
                Domain::NOTE,
                Ref::new("r").unwrap(),
                &dek,
                [0; 24]
            ),
            Err(SealError::Random)
        );
        assert_eq!(format!("{wrapped:?}"), "Wrapped(gen 1)");
    }
}
