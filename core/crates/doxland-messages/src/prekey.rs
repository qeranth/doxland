use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, SIGNATURE_LEN, is_zero, t_d};
use crate::error::{Error, Result};
use crate::identity::verify;

pub const PREKEY_MAGIC: [u8; 4] = *b"DXOK";
pub const PREKEY_VERSION: u8 = 0x01;
pub const PREKEY_LEN: usize = 4 + 1 + 1 + KEY_LEN + SIGNATURE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrekeyKind {
    OneTime,
    Fallback,
}

impl PrekeyKind {
    pub const fn byte(self) -> u8 {
        match self {
            PrekeyKind::OneTime => 0x01,
            PrekeyKind::Fallback => 0x02,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<PrekeyKind> {
        match byte {
            0x01 => Some(PrekeyKind::OneTime),
            0x02 => Some(PrekeyKind::Fallback),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Prekey {
    pub kind: PrekeyKind,
    pub key: [u8; KEY_LEN],
}

pub fn prekey_message(user: &Id, device: &Id, kind: PrekeyKind, key: &[u8; KEY_LEN]) -> Vec<u8> {
    let label = t_d("prekey");
    let mut out = Vec::with_capacity(label.len() + 2 * ID_LEN + 1 + KEY_LEN);
    out.extend_from_slice(&label);
    out.extend_from_slice(user);
    out.extend_from_slice(device);
    out.push(kind.byte());
    out.extend_from_slice(key);
    out
}

pub fn assemble_prekey(
    kind: PrekeyKind,
    key: &[u8; KEY_LEN],
    signature: &[u8; SIGNATURE_LEN],
) -> Result<[u8; PREKEY_LEN]> {
    if is_zero(key) {
        return Err(Error::Prekey);
    }
    let mut out = [0u8; PREKEY_LEN];
    out[..4].copy_from_slice(&PREKEY_MAGIC);
    out[4] = PREKEY_VERSION;
    out[5] = kind.byte();
    out[6..6 + KEY_LEN].copy_from_slice(key);
    out[6 + KEY_LEN..].copy_from_slice(signature);
    Ok(out)
}

pub fn verify_prekey(bytes: &[u8], user: &Id, device: &Id, sk: &[u8; KEY_LEN]) -> Result<Prekey> {
    if bytes.len() != PREKEY_LEN {
        return Err(Error::Prekey);
    }
    let mut reader = Reader::new(bytes, Error::Prekey);
    reader.magic(PREKEY_MAGIC, PREKEY_VERSION)?;
    let kind = PrekeyKind::from_byte(reader.u8()?).ok_or(Error::Prekey)?;
    let key: [u8; KEY_LEN] = reader.array()?;
    let signature: [u8; SIGNATURE_LEN] = reader.array()?;
    reader.finish()?;
    if is_zero(&key) {
        return Err(Error::Prekey);
    }
    let message = prekey_message(user, device, kind, &key);
    verify(sk, &[], &message, &signature, Error::Prekey)?;
    Ok(Prekey { kind, key })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::IdentitySecrets;

    #[test]
    fn signed_prekeys_bind_account_device_and_kind() {
        let device_key = IdentitySecrets::new([7; 32], [8; 32]).unwrap_or_else(|_| unreachable!());
        let sk = device_key.aik();
        let key = [0x42; 32];
        for kind in [PrekeyKind::OneTime, PrekeyKind::Fallback] {
            let signature = device_key.sign(&[], &prekey_message(&[1; 16], &[2; 16], kind, &key));
            let signed = assemble_prekey(kind, &key, &signature).unwrap_or_else(|_| unreachable!());
            assert_eq!(
                verify_prekey(&signed, &[1; 16], &[2; 16], &sk),
                Ok(Prekey { kind, key })
            );
            assert_eq!(
                verify_prekey(&signed, &[9; 16], &[2; 16], &sk),
                Err(Error::Prekey)
            );
            assert_eq!(
                verify_prekey(&signed, &[1; 16], &[9; 16], &sk),
                Err(Error::Prekey)
            );
            let mut flipped = signed;
            flipped[5] = 3 - flipped[5];
            assert_eq!(
                verify_prekey(&flipped, &[1; 16], &[2; 16], &sk),
                Err(Error::Prekey)
            );
            for index in 0..PREKEY_LEN {
                let mut bad = signed;
                bad[index] ^= 0x10;
                assert!(
                    verify_prekey(&bad, &[1; 16], &[2; 16], &sk).is_err(),
                    "{index}"
                );
            }
        }
        assert_eq!(
            assemble_prekey(PrekeyKind::OneTime, &[0; 32], &[0; 64]),
            Err(Error::Prekey)
        );
        assert_eq!(
            verify_prekey(&[0u8; PREKEY_LEN - 1], &[1; 16], &[2; 16], &sk),
            Err(Error::Prekey)
        );
    }
}
