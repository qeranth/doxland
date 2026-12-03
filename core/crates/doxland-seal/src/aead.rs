use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use subtle::ConstantTimeEq;

use crate::error::SealError;
use crate::keys::KEY_LEN;

pub const NONCE_LEN: usize = 24;
pub const TAG_LEN: usize = 16;

pub(crate) fn is_zero(bytes: &[u8]) -> bool {
    let mut acc = 0u8;
    for byte in bytes {
        acc |= byte;
    }
    acc.ct_eq(&0).into()
}

pub fn random_array<const N: usize>() -> Result<[u8; N], SealError> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| SealError::Random)?;
    if is_zero(&out) {
        return Err(SealError::Random);
    }
    Ok(out)
}

pub(crate) fn seal_in_place(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    buffer: &mut [u8],
) -> Result<[u8; TAG_LEN], SealError> {
    if is_zero(key) || is_zero(nonce) {
        return Err(SealError::Random);
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let tag = cipher
        .encrypt_inout_detached(nonce.into(), aad, buffer.into())
        .map_err(|_| SealError::TooLong)?;
    Ok(tag.into())
}

pub(crate) fn open_in_place(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    buffer: &mut [u8],
    tag: &[u8; TAG_LEN],
) -> Result<(), SealError> {
    if is_zero(key) || is_zero(nonce) {
        return Err(SealError::AuthFailed);
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt_inout_detached(nonce.into(), aad, buffer.into(), tag.into())
        .map_err(|_| SealError::AuthFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_irtf_xchacha_vector() {
        let key: [u8; 32] = core::array::from_fn(|i| 0x80 + u8::try_from(i).unwrap());
        let nonce: [u8; 24] = core::array::from_fn(|i| 0x40 + u8::try_from(i).unwrap());
        let aad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let mut text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.".to_vec();
        let tag = seal_in_place(&key, &nonce, &aad, &mut text).unwrap();
        assert_eq!(hex(&text[..16]), "bd6d179d3e83d43b9576579493c0e939");
        assert_eq!(hex(&tag), "c0875924c1c7987947deafd8780acf49");
        open_in_place(&key, &nonce, &aad, &mut text, &tag).unwrap();
        assert!(text.starts_with(b"Ladies and Gentlemen"));
    }

    #[test]
    fn zero_inputs_are_refused() {
        let mut buffer = [1u8; 8];
        assert_eq!(
            seal_in_place(&[0; 32], &[1; 24], b"", &mut buffer),
            Err(SealError::Random)
        );
        assert_eq!(
            seal_in_place(&[1; 32], &[0; 24], b"", &mut buffer),
            Err(SealError::Random)
        );
        assert_eq!(
            open_in_place(&[1; 32], &[0; 24], b"", &mut buffer, &[0; 16]),
            Err(SealError::AuthFailed)
        );
    }

    #[test]
    fn random_arrays_differ() {
        let a: [u8; 24] = random_array().unwrap();
        let b: [u8; 24] = random_array().unwrap();
        assert_ne!(a, b);
    }

    fn hex(bytes: &[u8]) -> String {
        hex::encode(bytes)
    }
}
