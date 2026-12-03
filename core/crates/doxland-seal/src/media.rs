use core::fmt;
use core::ops::Range;

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::aead::NONCE_LEN;
use crate::dxs1::{self, Binding};
use crate::error::SealError;
use crate::keys::{DataKey, PurposeKey};
use crate::registry::{Pad, Purpose, PurposeKeyId};
use crate::tags::{Subkey, first16, hmac_sha256};

pub const RECORD_DATA_LEN: usize = 65_536;
pub const MEDIA_OBJECT_MAX: usize = 67_108_864;
pub const PHOTO_EXACT_LABEL: &[u8] = b"doxland-photo-exact-v1\0";
pub const PHOTO_SERVE_LABEL: &[u8] = b"doxland-photo-serve-v1\0";
pub const UPLOAD_TOKEN_LABEL: &[u8] = b"doxland-upload-token-v1\0";
pub const MEDIA_FILE_LABEL: &[u8] = b"doxland-media-file-v1\0";
pub const PASTE_ID_LEN: usize = 12;
pub const ATT_ID_LEN: usize = 16;
pub const UPLOAD_TOKEN_LEN: usize = 32;

#[derive(Clone)]
pub struct MediaIds {
    version: u32,
    exact: Subkey,
    serve: Subkey,
    cap: Subkey,
    upload: Subkey,
    file: Subkey,
}

impl fmt::Debug for MediaIds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaIds")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl MediaIds {
    pub fn new(key: &PurposeKey, version: u32) -> Result<MediaIds, SealError> {
        let sub = |label| Subkey::derive(key, PurposeKeyId::CoreIds, label);
        Ok(MediaIds {
            version,
            exact: sub("photo-exact")?,
            serve: sub("photo-serve")?,
            cap: sub("photo-cap")?,
            upload: sub("upload-token")?,
            file: sub("media-file")?,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn exact_tag(&self, pixel_digest: &[u8; 32]) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_keyed(self.exact.expose());
        hasher.update(PHOTO_EXACT_LABEL);
        hasher.update(pixel_digest);
        *hasher.finalize().as_bytes()
    }

    pub fn serve_tag(
        &self,
        paste_id: &str,
        att_id: &[u8; ATT_ID_LEN],
    ) -> Result<[u8; 16], SealError> {
        if paste_id.len() != PASTE_ID_LEN || !paste_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(SealError::Binding);
        }
        Ok(first16(hmac_sha256(
            self.serve.expose(),
            &[PHOTO_SERVE_LABEL, paste_id.as_bytes(), att_id],
        )))
    }

    pub fn upload_token_tag(&self, token: &[u8; UPLOAD_TOKEN_LEN]) -> [u8; 32] {
        hmac_sha256(self.upload.expose(), &[UPLOAD_TOKEN_LABEL, token])
    }

    pub fn upload_token_matches(&self, token: &[u8; UPLOAD_TOKEN_LEN], tag: &[u8]) -> bool {
        bool::from(self.upload_token_tag(token).as_slice().ct_eq(tag))
    }

    pub fn file_tag(&self, table: &str, binding: &str) -> Result<[u8; 32], SealError> {
        if table.is_empty() || binding.is_empty() || table.contains('\0') {
            return Err(SealError::Binding);
        }
        Ok(hmac_sha256(
            self.file.expose(),
            &[MEDIA_FILE_LABEL, table.as_bytes(), &[0], binding.as_bytes()],
        ))
    }

    pub(crate) fn capability_key(&self) -> &Subkey {
        &self.cap
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaObject<'a> {
    pub purpose: Purpose,
    pub table: &'a str,
    pub column: &'a str,
    pub binding: &'a str,
    pub len: usize,
}

fn check_purpose(purpose: &Purpose) -> Result<(), SealError> {
    if purpose.pad != Pad::Exact || purpose.text || purpose.max_len < RECORD_DATA_LEN {
        return Err(SealError::WrongPurpose);
    }
    Ok(())
}

pub fn record_count(len: usize) -> usize {
    len.div_ceil(RECORD_DATA_LEN).max(1)
}

fn record_range(len: usize, index: usize) -> Range<usize> {
    let start = index * RECORD_DATA_LEN;
    start..len.min(start + RECORD_DATA_LEN)
}

impl MediaObject<'_> {
    fn check(&self) -> Result<usize, SealError> {
        check_purpose(&self.purpose)?;
        if self.len == 0 || self.len > MEDIA_OBJECT_MAX {
            return Err(SealError::TooLong);
        }
        Ok(record_count(self.len))
    }

    fn row(&self, index: usize) -> String {
        format!("{}/{index}", self.binding)
    }

    fn record_len(&self, index: usize) -> Result<usize, SealError> {
        dxs1::sealed_len(&self.purpose, record_range(self.len, index).len())
    }

    pub fn file_len(&self) -> Result<usize, SealError> {
        let count = self.check()?;
        (0..count).try_fold(0usize, |total, index| Ok(total + self.record_len(index)?))
    }

    fn record_at(&self, index: usize) -> Result<Range<usize>, SealError> {
        let full = dxs1::sealed_len(&self.purpose, RECORD_DATA_LEN)?;
        let start = index * full;
        Ok(start..start + self.record_len(index)?)
    }

    pub fn seal(&self, dek: &DataKey, data: &[u8]) -> Result<Vec<u8>, SealError> {
        self.seal_with(dek, data, |_| crate::aead::random_array())
    }

    pub fn seal_with(
        &self,
        dek: &DataKey,
        data: &[u8],
        mut nonce: impl FnMut(usize) -> Result<[u8; NONCE_LEN], SealError>,
    ) -> Result<Vec<u8>, SealError> {
        let count = self.check()?;
        if data.len() != self.len {
            return Err(SealError::Format);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(self.file_len()?)
            .map_err(|_| SealError::TooLong)?;
        let version = u32::try_from(count).map_err(|_| SealError::TooLong)?;
        for index in 0..count {
            let row = self.row(index);
            let binding = Binding::new(self.table, self.column, &row, version);
            let record = dxs1::seal_with_nonce(
                dek,
                self.purpose,
                &binding,
                &data[record_range(self.len, index)],
                nonce(index)?,
            )?;
            out.extend_from_slice(&record);
        }
        Ok(out)
    }

    pub fn open(&self, dek: &DataKey, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, SealError> {
        self.open_range(dek, file, 0..self.len)
    }

    pub fn open_range(
        &self,
        dek: &DataKey,
        file: &[u8],
        wanted: Range<usize>,
    ) -> Result<Zeroizing<Vec<u8>>, SealError> {
        let count = self.check()?;
        if file.len() != self.file_len()? {
            return Err(SealError::Format);
        }
        if wanted.start >= wanted.end || wanted.end > self.len {
            return Err(SealError::Format);
        }
        let first = wanted.start / RECORD_DATA_LEN;
        let last = (wanted.end - 1) / RECORD_DATA_LEN;
        let version = u32::try_from(count).map_err(|_| SealError::TooLong)?;
        let mut out = Zeroizing::new(Vec::new());
        out.try_reserve_exact(wanted.len())
            .map_err(|_| SealError::TooLong)?;
        for index in first..=last {
            let row = self.row(index);
            let binding = Binding::new(self.table, self.column, &row, version);
            let record = file.get(self.record_at(index)?).ok_or(SealError::Format)?;
            let data = dxs1::open(dek, self.purpose, &binding, record)?;
            let range = record_range(self.len, index);
            if data.len() != range.len() {
                return Err(SealError::AuthFailed);
            }
            let from = wanted.start.max(range.start) - range.start;
            let to = wanted.end.min(range.end) - range.start;
            out.extend_from_slice(&data[from..to]);
        }
        Ok(out)
    }
}

#[cfg(feature = "vectors")]
pub fn vectors() -> Result<serde_json::Value, SealError> {
    use serde_json::json;
    use sha2::Digest;

    let sha = |bytes: &[u8]| hex::encode(sha2::Sha256::digest(bytes));
    let dek = DataKey::from_bytes([0x41; 32])?;
    let data: Vec<u8> = (0..2 * RECORD_DATA_LEN + 1000)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect();
    let object = MediaObject {
        purpose: Purpose::PHOTO_VARIANT,
        table: "photo_variants",
        column: "file",
        binding: "AbCdEfGh1234/AAECAwQFBgcICQoLDA0ODw/3",
        len: data.len(),
    };
    let file = object.seal_with(&dek, &data, |index| {
        let mut nonce = [0x50u8; NONCE_LEN];
        nonce[NONCE_LEN - 1] = u8::try_from(index + 1).map_err(|_| SealError::TooLong)?;
        Ok(nonce)
    })?;
    let full = dxs1::sealed_len(&object.purpose, RECORD_DATA_LEN)?;
    let mut reordered = file.clone();
    reordered[..2 * full].rotate_left(full);
    let mut appended = file.clone();
    appended.extend_from_slice(&file[..full]);
    let failures = [
        ("missing record", file[full..].to_vec()),
        ("reordered records", reordered),
        ("truncated record", file[..file.len() - 1].to_vec()),
        ("appended record", appended),
    ];
    let ids = MediaIds::new(&PurposeKey::from_bytes([0x42; 32])?, 1)?;
    Ok(json!({
        "dek_hex": hex::encode(dek.expose()),
        "purpose": format!("{:#06x}", object.purpose.id),
        "table": object.table,
        "column": object.column,
        "binding": object.binding,
        "len": object.len,
        "data": "byte i is i mod 251",
        "nonces": "record i uses 0x50 repeated 23 times, then i + 1",
        "record_count": record_count(object.len),
        "file_len": file.len(),
        "file_sha256_hex": sha(&file),
        "failures": failures.iter().map(|(name, bytes)| json!({
            "name": name,
            "file_sha256_hex": sha(bytes),
            "file_len": bytes.len(),
        })).collect::<Vec<_>>(),
        "tags": {
            "core_ids_key_hex": hex::encode([0x42u8; 32]),
            "pixel_digest_hex": hex::encode([0x43u8; 32]),
            "exact_tag_hex": hex::encode(ids.exact_tag(&[0x43; 32])),
            "paste_id": "AbCdEfGh1234",
            "att_id_hex": hex::encode([0x44u8; 16]),
            "serve_tag_hex": hex::encode(ids.serve_tag("AbCdEfGh1234", &[0x44; 16])?),
            "upload_token_hex": hex::encode([0x45u8; 32]),
            "upload_token_tag_hex": hex::encode(ids.upload_token_tag(&[0x45; 32])),
            "file_tag_hex": hex::encode(ids.file_tag(object.table, object.binding)?),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Purpose;

    fn object(len: usize) -> MediaObject<'static> {
        MediaObject {
            purpose: Purpose::PHOTO_VARIANT,
            table: "photo_variants",
            column: "file",
            binding: "AbCdEfGh1234/AAECAwQFBgcICQoLDA0ODw/3",
            len,
        }
    }

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect()
    }

    #[test]
    fn files_round_trip_at_every_record_boundary() {
        let dek = DataKey::generate().unwrap();
        for len in [
            1,
            2,
            RECORD_DATA_LEN - 1,
            RECORD_DATA_LEN,
            RECORD_DATA_LEN + 1,
            3 * RECORD_DATA_LEN,
        ] {
            let object = object(len);
            let bytes = data(len);
            let file = object.seal(&dek, &bytes).unwrap();
            assert_eq!(file.len(), object.file_len().unwrap());
            assert_eq!(*object.open(&dek, &file).unwrap(), bytes);
            assert_eq!(record_count(len), len.div_ceil(RECORD_DATA_LEN));
        }
        let overhead = object(RECORD_DATA_LEN).file_len().unwrap() - RECORD_DATA_LEN;
        assert_eq!(overhead, 51);
    }

    #[test]
    fn ranges_open_only_what_they_need_and_match_the_whole() {
        let dek = DataKey::generate().unwrap();
        let len = 3 * RECORD_DATA_LEN + 77;
        let object = object(len);
        let bytes = data(len);
        let file = object.seal(&dek, &bytes).unwrap();
        for range in [
            0..1,
            10..20,
            RECORD_DATA_LEN - 5..RECORD_DATA_LEN + 5,
            2 * RECORD_DATA_LEN..len,
            0..len,
        ] {
            assert_eq!(
                *object.open_range(&dek, &file, range.clone()).unwrap(),
                bytes[range]
            );
        }
        assert!(object.open_range(&dek, &file, 5..5).is_err());
        assert!(object.open_range(&dek, &file, 0..len + 1).is_err());
    }

    #[test]
    fn a_file_opens_only_whole_and_in_order() {
        let dek = DataKey::generate().unwrap();
        let len = 2 * RECORD_DATA_LEN + 1000;
        let object = object(len);
        let file = object.seal(&dek, &data(len)).unwrap();
        let full = dxs1::sealed_len(&object.purpose, RECORD_DATA_LEN).unwrap();
        let mut reordered = file.clone();
        reordered[..2 * full].rotate_left(full);
        assert!(object.open(&dek, &reordered).is_err());
        assert!(object.open(&dek, &file[full..]).is_err());
        assert!(object.open(&dek, &file[..file.len() - 1]).is_err());
        let mut appended = file.clone();
        appended.extend_from_slice(&file[..full]);
        assert!(object.open(&dek, &appended).is_err());
        let mut flipped = file.clone();
        flipped[full + 40] ^= 1;
        assert!(object.open(&dek, &flipped).is_err());
        let shorter = object_with_len(len - 1);
        assert!(shorter.open(&dek, &file).is_err());
        let other = MediaObject {
            binding: "AbCdEfGh1234/AAECAwQFBgcICQoLDA0ODw/1",
            ..object
        };
        assert!(other.open(&dek, &file).is_err());
        let moved = MediaObject {
            table: "dm_photos",
            ..object
        };
        assert!(moved.open(&dek, &file).is_err());
        assert!(object.open(&DataKey::generate().unwrap(), &file).is_err());
    }

    fn object_with_len(len: usize) -> MediaObject<'static> {
        object(len)
    }

    #[test]
    fn objects_are_checked() {
        let dek = DataKey::generate().unwrap();
        assert_eq!(object(0).seal(&dek, &[]).err(), Some(SealError::TooLong));
        assert_eq!(object(3).seal(&dek, &[1, 2]).err(), Some(SealError::Format));
        let text = MediaObject {
            purpose: Purpose::PHOTO_ALT,
            ..object(3)
        };
        assert_eq!(
            text.seal(&dek, &[1, 2, 3]).err(),
            Some(SealError::WrongPurpose)
        );
        let staged = MediaObject {
            purpose: Purpose::STAGED_CHUNK,
            ..object(3)
        };
        assert!(staged.seal(&dek, &[1, 2, 3]).is_ok());
    }

    #[test]
    fn keyed_tags_are_separated_by_label_and_input() {
        let key = PurposeKey::from_bytes([3; 32]).unwrap();
        let ids = MediaIds::new(&key, 1).unwrap();
        let other = MediaIds::new(&PurposeKey::from_bytes([4; 32]).unwrap(), 2).unwrap();
        assert_ne!(ids.exact_tag(&[1; 32]), ids.exact_tag(&[2; 32]));
        assert_ne!(ids.exact_tag(&[1; 32]), other.exact_tag(&[1; 32]));
        let serve = ids.serve_tag("AbCdEfGh1234", &[5; 16]).unwrap();
        assert_ne!(serve, ids.serve_tag("AbCdEfGh1235", &[5; 16]).unwrap());
        assert_ne!(serve, ids.serve_tag("AbCdEfGh1234", &[6; 16]).unwrap());
        assert!(ids.serve_tag("short", &[5; 16]).is_err());
        assert!(ids.serve_tag("AbCdEfGh123/", &[5; 16]).is_err());
        assert_ne!(
            ids.upload_token_tag(&[7; 32]),
            ids.upload_token_tag(&[8; 32])
        );
        let file = ids.file_tag("staged_uploads", "u/0").unwrap();
        assert_ne!(file, ids.file_tag("staged_uploads", "u/1").unwrap());
        assert_ne!(file, ids.file_tag("photo_variants", "u/0").unwrap());
        assert!(ids.file_tag("", "u/0").is_err());
        assert_eq!(ids.version(), 1);
        assert!(!format!("{ids:?}").contains('3'));
    }
}
