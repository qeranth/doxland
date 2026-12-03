use zeroize::Zeroizing;

use crate::aead::{NONCE_LEN, TAG_LEN, is_zero, open_in_place, random_array, seal_in_place};
use crate::error::SealError;
use crate::keys::{DataKey, EpochKey, KEY_LEN, hkdf32};
use crate::padme::padme;
use crate::registry::{Keying, Pad, Purpose};

pub const MAGIC: &[u8; 4] = b"DXS1";
pub const VERSION: u8 = 0x01;
pub const HEADER_LEN: usize = 4 + 1 + 2 + NONCE_LEN;
pub const LENGTH_LEN: usize = 4;
pub const PADME_FLOOR: usize = 64;
pub const KEY_SALT: &[u8] = b"doxland-seal-v1";
pub const KEY_INFO_PREFIX: &[u8] = b"doxland-seal-v1 ";
const BINDING_PART_MAX: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding<'a> {
    pub table: &'a str,
    pub column: &'a str,
    pub row: &'a str,
    pub version: u32,
}

impl<'a> Binding<'a> {
    pub const fn new(table: &'a str, column: &'a str, row: &'a str, version: u32) -> Self {
        Self {
            table,
            column,
            row,
            version,
        }
    }

    fn check(&self) -> Result<(), SealError> {
        for part in [self.table, self.column, self.row] {
            if part.is_empty() || part.len() > BINDING_PART_MAX {
                return Err(SealError::Binding);
            }
        }
        Ok(())
    }
}

pub fn purpose_key(
    secret: &[u8; KEY_LEN],
    purpose: &Purpose,
) -> Result<Zeroizing<[u8; KEY_LEN]>, SealError> {
    if is_zero(secret) {
        return Err(SealError::Random);
    }
    Ok(Zeroizing::new(hkdf32(
        secret,
        KEY_SALT,
        &[KEY_INFO_PREFIX, purpose.label.as_bytes(), &[0]],
    )?))
}

pub fn plaintext_len(purpose: &Purpose, data_len: usize) -> Result<usize, SealError> {
    if data_len > purpose.max_len {
        return Err(SealError::TooLong);
    }
    let base = data_len + LENGTH_LEN;
    Ok(match purpose.pad {
        Pad::Padme => padme(base.max(PADME_FLOOR)),
        Pad::Exact => base,
    })
}

pub fn sealed_len(purpose: &Purpose, data_len: usize) -> Result<usize, SealError> {
    Ok(HEADER_LEN + plaintext_len(purpose, data_len)? + TAG_LEN)
}

pub fn aad(header: &[u8], binding: &Binding<'_>) -> Result<Vec<u8>, SealError> {
    binding.check()?;
    let mut out = Vec::with_capacity(
        header.len() + 3 + binding.table.len() + binding.column.len() + binding.row.len() + 4,
    );
    out.extend_from_slice(header);
    for part in [binding.table, binding.column, binding.row] {
        out.push(u8::try_from(part.len()).map_err(|_| SealError::Binding)?);
        out.extend_from_slice(part.as_bytes());
    }
    out.extend_from_slice(&binding.version.to_be_bytes());
    Ok(out)
}

fn header(purpose: &Purpose, nonce: &[u8; NONCE_LEN]) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    out[..4].copy_from_slice(MAGIC);
    out[4] = VERSION;
    out[5..7].copy_from_slice(&purpose.id.to_be_bytes());
    out[7..].copy_from_slice(nonce);
    out
}

pub fn seal_raw(
    secret: &[u8; KEY_LEN],
    purpose: &Purpose,
    binding: &Binding<'_>,
    data: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, SealError> {
    if purpose.text && core::str::from_utf8(data).is_err() {
        return Err(SealError::Format);
    }
    let length = u32::try_from(data.len()).map_err(|_| SealError::TooLong)?;
    let total = plaintext_len(purpose, data.len())?;
    let head = header(purpose, &nonce);
    let aad = aad(&head, binding)?;
    let key = purpose_key(secret, purpose)?;
    let mut out = Vec::with_capacity(HEADER_LEN + total + TAG_LEN);
    out.extend_from_slice(&head);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(data);
    out.resize(HEADER_LEN + total, 0);
    let tag = match seal_in_place(&key, &nonce, &aad, &mut out[HEADER_LEN..]) {
        Ok(tag) => tag,
        Err(error) => {
            zeroize::Zeroize::zeroize(&mut out);
            return Err(error);
        }
    };
    out.extend_from_slice(&tag);
    Ok(out)
}

pub fn open_raw(
    secret: &[u8; KEY_LEN],
    purpose: &Purpose,
    binding: &Binding<'_>,
    record: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SealError> {
    let max = sealed_len(purpose, purpose.max_len)?;
    if record.len() < HEADER_LEN + LENGTH_LEN + TAG_LEN || record.len() > max {
        return Err(SealError::Format);
    }
    let (head, rest) = record.split_at(HEADER_LEN);
    if &head[..4] != MAGIC || head[4] != VERSION {
        return Err(SealError::Format);
    }
    if u16::from_be_bytes([head[5], head[6]]) != purpose.id {
        return Err(SealError::WrongPurpose);
    }
    let nonce: &[u8; NONCE_LEN] = head[7..].try_into().map_err(|_| SealError::Format)?;
    if is_zero(nonce) {
        return Err(SealError::AuthFailed);
    }
    let (body, tag) = rest.split_at(rest.len() - TAG_LEN);
    let tag: &[u8; TAG_LEN] = tag.try_into().map_err(|_| SealError::Format)?;
    let aad = aad(head, binding)?;
    let key = purpose_key(secret, purpose)?;
    let mut plain = Zeroizing::new(body.to_vec());
    open_in_place(&key, nonce, &aad, &mut plain, tag)?;
    let length = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]);
    let length = usize::try_from(length).map_err(|_| SealError::AuthFailed)?;
    let expected = plaintext_len(purpose, length).map_err(|_| SealError::AuthFailed)?;
    if expected != plain.len() || !is_zero(&plain[LENGTH_LEN + length..]) {
        return Err(SealError::AuthFailed);
    }
    let data = &plain[LENGTH_LEN..LENGTH_LEN + length];
    if purpose.text && core::str::from_utf8(data).is_err() {
        return Err(SealError::AuthFailed);
    }
    Ok(Zeroizing::new(data.to_vec()))
}

fn data_purpose(purpose: &Purpose) -> Result<(), SealError> {
    match purpose.keying {
        Keying::Data(_) => Ok(()),
        Keying::Epoch(_) => Err(SealError::WrongPurpose),
    }
}

fn epoch_purpose(purpose: &Purpose) -> Result<(), SealError> {
    match purpose.keying {
        Keying::Epoch(_) => Ok(()),
        Keying::Data(_) => Err(SealError::WrongPurpose),
    }
}

pub fn seal_with_nonce(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    data: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, SealError> {
    data_purpose(&purpose)?;
    seal_raw(dek.expose(), &purpose, binding, data, nonce)
}

pub fn seal(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    data: &[u8],
) -> Result<Vec<u8>, SealError> {
    seal_with_nonce(dek, purpose, binding, data, random_array()?)
}

pub fn open(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    record: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SealError> {
    data_purpose(&purpose)?;
    open_raw(dek.expose(), &purpose, binding, record)
}

pub fn open_text(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    record: &[u8],
) -> Result<String, SealError> {
    if !purpose.text {
        return Err(SealError::WrongPurpose);
    }
    let data = open(dek, purpose, binding, record)?;
    String::from_utf8(data.to_vec()).map_err(|_| SealError::AuthFailed)
}

pub fn seal_epoch(
    key: &EpochKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    data: &[u8],
) -> Result<Vec<u8>, SealError> {
    epoch_purpose(&purpose)?;
    seal_raw(key.expose(), &purpose, binding, data, random_array()?)
}

pub fn seal_epoch_with_nonce(
    key: &EpochKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    data: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, SealError> {
    epoch_purpose(&purpose)?;
    seal_raw(key.expose(), &purpose, binding, data, nonce)
}

pub fn open_epoch(
    key: &EpochKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    record: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SealError> {
    epoch_purpose(&purpose)?;
    open_raw(key.expose(), &purpose, binding, record)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn dek() -> DataKey {
        DataKey::from_bytes([0x11; 32]).unwrap()
    }

    fn binding() -> Binding<'static> {
        Binding::new("core.pastes", "title", "AbCdEfGh1234", 3)
    }

    #[test]
    fn sizes_follow_the_padding_rule() {
        for (len, plain) in [
            (0, 64),
            (1, 64),
            (60, 64),
            (61, 72),
            (64, 72),
            (65, 72),
            (69, 80),
        ] {
            assert_eq!(plaintext_len(&Purpose::TITLE, len).unwrap(), plain, "{len}");
            let sealed = seal(
                &dek(),
                Purpose::TITLE,
                &binding(),
                "x".repeat(len).as_bytes(),
            )
            .unwrap();
            assert_eq!(sealed.len(), HEADER_LEN + plain + TAG_LEN);
        }
        assert_eq!(sealed_len(&Purpose::BLOCK_TARGET, 16).unwrap(), 67);
        assert_eq!(sealed_len(&Purpose::CONTEST_VOTER, 16).unwrap(), 67);
        assert_eq!(sealed_len(&Purpose::REVIEW_TOKEN, 69).unwrap(), 120);
        assert_eq!(sealed_len(&Purpose::REVIEW_TOKEN, 133).unwrap(), 184);
        assert_eq!(plaintext_len(&Purpose::TITLE, 481), Err(SealError::TooLong));
    }

    #[test]
    fn round_trip_text_and_binary() {
        let sealed = seal(
            &dek(),
            Purpose::TITLE,
            &binding(),
            "grocery list ✓".as_bytes(),
        )
        .unwrap();
        assert_eq!(&sealed[..4], b"DXS1");
        assert_eq!(
            open_text(&dek(), Purpose::TITLE, &binding(), &sealed).unwrap(),
            "grocery list ✓"
        );
        let blob = vec![0u8; 100_000];
        let b = Binding::new("core.blobs", "data", "00ff", 0);
        let sealed = seal(&dek(), Purpose::BLOB, &b, &blob).unwrap();
        assert_eq!(sealed.len(), HEADER_LEN + 4 + 100_000 + TAG_LEN);
        assert_eq!(*open(&dek(), Purpose::BLOB, &b, &sealed).unwrap(), blob);
        assert_eq!(
            open_text(&dek(), Purpose::BLOB, &b, &sealed),
            Err(SealError::WrongPurpose)
        );
    }

    #[test]
    fn every_binding_component_is_bound() {
        let sealed = seal(&dek(), Purpose::TITLE, &binding(), b"hello").unwrap();
        let wrong = [
            Binding::new("core.paste_revisions", "title", "AbCdEfGh1234", 3),
            Binding::new("core.pastes", "revision_message", "AbCdEfGh1234", 3),
            Binding::new("core.pastes", "title", "AbCdEfGh1235", 3),
            Binding::new("core.pastes", "title", "AbCdEfGh1234", 4),
        ];
        for binding in wrong {
            assert_eq!(
                open(&dek(), Purpose::TITLE, &binding, &sealed).map(|_| ()),
                Err(SealError::AuthFailed)
            );
        }
        assert_eq!(
            open(&dek(), Purpose::REVISION_MESSAGE, &binding(), &sealed).map(|_| ()),
            Err(SealError::WrongPurpose)
        );
        let other = DataKey::from_bytes([0x12; 32]).unwrap();
        assert_eq!(
            open(&other, Purpose::TITLE, &binding(), &sealed).map(|_| ()),
            Err(SealError::AuthFailed)
        );
    }

    #[test]
    fn purpose_id_rewrite_fails() {
        let sealed = seal(&dek(), Purpose::REPORT_DETAILS, &binding(), b"x").unwrap();
        let mut forged = sealed.clone();
        forged[5..7].copy_from_slice(&Purpose::REPORT_RESOLUTION.id.to_be_bytes());
        assert!(open(&dek(), Purpose::REPORT_RESOLUTION, &binding(), &forged).is_err());
    }

    #[test]
    fn bad_inputs_are_refused() {
        assert_eq!(
            seal(&dek(), Purpose::TITLE, &binding(), &[0xff, 0xfe]),
            Err(SealError::Format)
        );
        assert_eq!(
            seal(&dek(), Purpose::TITLE, &Binding::new("", "c", "r", 0), b"x"),
            Err(SealError::Binding)
        );
        let long = "r".repeat(256);
        assert_eq!(
            seal(
                &dek(),
                Purpose::TITLE,
                &Binding::new("t", "c", &long, 0),
                b"x"
            ),
            Err(SealError::Binding)
        );
        assert_eq!(
            seal_with_nonce(&dek(), Purpose::TITLE, &binding(), b"x", [0; 24]),
            Err(SealError::Random)
        );
        let epoch = EpochKey::from_bytes([1; 32]).unwrap();
        assert_eq!(
            seal_epoch(&epoch, Purpose::TITLE, &binding(), b"x"),
            Err(SealError::WrongPurpose)
        );
        assert_eq!(
            seal(&dek(), Purpose::CORE_CACHE, &binding(), b"x"),
            Err(SealError::WrongPurpose)
        );
        let sealed = seal(&dek(), Purpose::TITLE, &binding(), b"x").unwrap();
        assert_eq!(
            open(
                &dek(),
                Purpose::TITLE,
                &binding(),
                &sealed[..sealed.len() - 1]
            )
            .map(|_| ()),
            Err(SealError::AuthFailed)
        );
        let mut extended = sealed.clone();
        extended.push(0);
        assert!(open(&dek(), Purpose::TITLE, &binding(), &extended).is_err());
        let mut zero_nonce = sealed.clone();
        zero_nonce[7..31].copy_from_slice(&[0; 24]);
        assert_eq!(
            open(&dek(), Purpose::TITLE, &binding(), &zero_nonce).map(|_| ()),
            Err(SealError::AuthFailed)
        );
        assert_eq!(
            open(&dek(), Purpose::TITLE, &binding(), &[0; 10]).map(|_| ()),
            Err(SealError::Format)
        );
    }

    #[test]
    fn authenticated_but_malformed_records_fail() {
        let key = purpose_key(dek().expose(), &Purpose::TITLE).unwrap();
        let forge = |plain: &[u8]| {
            let nonce = [7u8; 24];
            let head = header(&Purpose::TITLE, &nonce);
            let aad = aad(&head, &binding()).unwrap();
            let mut body = plain.to_vec();
            let tag = seal_in_place(&key, &nonce, &aad, &mut body).unwrap();
            let mut out = head.to_vec();
            out.extend_from_slice(&body);
            out.extend_from_slice(&tag);
            out
        };
        let mut bad_pad = vec![0u8; 64];
        bad_pad[3] = 1;
        bad_pad[4] = b'a';
        bad_pad[63] = 1;
        assert_eq!(
            open(&dek(), Purpose::TITLE, &binding(), &forge(&bad_pad)).map(|_| ()),
            Err(SealError::AuthFailed)
        );
        let mut bad_len = vec![0u8; 64];
        bad_len[3] = 61;
        assert_eq!(
            open(&dek(), Purpose::TITLE, &binding(), &forge(&bad_len)).map(|_| ()),
            Err(SealError::AuthFailed)
        );
        let mut bad_utf8 = vec![0u8; 64];
        bad_utf8[3] = 2;
        bad_utf8[4] = 0xc3;
        bad_utf8[5] = 0x28;
        assert_eq!(
            open(&dek(), Purpose::TITLE, &binding(), &forge(&bad_utf8)).map(|_| ()),
            Err(SealError::AuthFailed)
        );
        let mut good = vec![0u8; 64];
        good[3] = 2;
        good[4] = b'o';
        good[5] = b'k';
        assert_eq!(
            open_text(&dek(), Purpose::TITLE, &binding(), &forge(&good)).unwrap(),
            "ok"
        );
    }

    #[test]
    fn nonces_differ() {
        let a = seal(&dek(), Purpose::TITLE, &binding(), b"same").unwrap();
        let b = seal(&dek(), Purpose::TITLE, &binding(), b"same").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn epoch_keys_seal_cache_values() {
        let key = EpochKey::from_bytes([2; 32]).unwrap();
        let b = Binding::new("valkey", "core:doc", "abcd", 491_000);
        let sealed = seal_epoch(&key, Purpose::CORE_CACHE, &b, b"{\"doc\":1}").unwrap();
        assert_eq!(
            *open_epoch(&key, Purpose::CORE_CACHE, &b, &sealed).unwrap(),
            b"{\"doc\":1}"
        );
        let later = Binding::new("valkey", "core:doc", "abcd", 491_001);
        assert!(open_epoch(&key, Purpose::CORE_CACHE, &later, &sealed).is_err());
    }

    proptest! {
        #[test]
        fn single_bit_flips_never_open(data in proptest::collection::vec(any::<u8>(), 0..300), index in any::<prop::sample::Index>(), bit in 0u8..8) {
            let sealed = seal(&dek(), Purpose::IDEMPOTENCY, &binding(), &data).unwrap();
            prop_assert_eq!(&*open(&dek(), Purpose::IDEMPOTENCY, &binding(), &sealed).unwrap(), &data);
            let mut flipped = sealed.clone();
            let at = index.index(flipped.len());
            flipped[at] ^= 1 << bit;
            prop_assert!(open(&dek(), Purpose::IDEMPOTENCY, &binding(), &flipped).is_err());
        }
    }
}
