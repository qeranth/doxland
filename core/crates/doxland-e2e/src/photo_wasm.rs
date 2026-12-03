use core::fmt;

use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use crate::error::{Error, InputError, Invalid};
use crate::format::{Id, Label, chunk_nonce, record_aad};
use crate::limits::{
    CHUNK_LEN, CONTEXT_LEN, ID_LEN, KEY_LEN, NONCE_LEN, NONCE_PREFIX_LEN, SALT_LEN,
};
use crate::padme::chunk_count;
use crate::photo::{
    ATT_ID_LEN, MESSAGE_PHOTO_MAX, ManifestHeader, PHOTO_HEADER_LEN, PHOTO_MAX_COUNT,
    PHOTO_ROOT_LEN, PhotoEntry, PhotoHeader, PhotoRoot, PhotoSet, VariantEntry, assemble_photo,
    manifest_commit_message, manifest_context, manifest_digest, manifest_record,
    message_slot_count as message_slots, normalize_alt as normalize, parse_manifest_record,
    parse_photo_body, photo_body, photo_body_len, photo_chunk_aad, photo_commit_message,
    photo_digest, photo_envelope_id, photo_review_token as review_token, slot_count,
    validate_manifest, validate_photo,
};

fn fail(error: impl Into<Error>) -> JsError {
    JsError::new(error.into().code())
}

fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], JsError> {
    bytes.try_into().map_err(|_| fail(Invalid::Field))
}

fn photo_info(label: &str, header: &[u8]) -> Result<Vec<u8>, JsError> {
    let label = match label {
        "photo" => Label::Photo,
        "photo-commit" => Label::PhotoCommit,
        _ => return Err(JsError::new("label")),
    };
    let mut info = label.tag().to_vec();
    info.extend_from_slice(&photo_digest(header));
    Ok(info)
}

fn manifest_info(label: &str, context: &[u8], header: &[u8]) -> Result<Vec<u8>, JsError> {
    let label = match label {
        "manifest" => Label::Manifest,
        "manifest-commit" => Label::ManifestCommit,
        _ => return Err(JsError::new("label")),
    };
    if context.len() != CONTEXT_LEN {
        return Err(fail(Invalid::Field));
    }
    let mut info = label.tag().to_vec();
    info.extend_from_slice(&manifest_context(context, header));
    Ok(info)
}

fn chunk_parts(header: &PhotoHeader, index: u32) -> Result<(usize, usize, bool), JsError> {
    let body_len = header.body_len_usize();
    let count = chunk_count(body_len);
    let at = usize::try_from(index).map_err(|_| fail(Invalid::Field))?;
    if at >= count {
        return Err(fail(Invalid::Field));
    }
    let start = at * CHUNK_LEN;
    Ok((start, CHUNK_LEN.min(body_len - start), at + 1 == count))
}

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(0)
}

#[wasm_bindgen]
pub struct PhotoPlan {
    header: PhotoHeader,
    header_bytes: [u8; PHOTO_HEADER_LEN],
}

impl fmt::Debug for PhotoPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhotoPlan(..)")
    }
}

#[wasm_bindgen]
pub fn photo_plan(
    att_id: &[u8],
    variant: u8,
    att_salt: &[u8],
    nonce_prefix: &[u8],
    image_len: u32,
) -> Result<PhotoPlan, JsError> {
    let image_len = usize::try_from(image_len).map_err(|_| fail(InputError::Photo))?;
    let body_len = photo_body_len(image_len, variant).map_err(fail)?;
    let header = PhotoHeader {
        att_id: array::<ATT_ID_LEN>(att_id)?,
        variant,
        att_salt: array::<SALT_LEN>(att_salt)?,
        nonce_prefix: array::<NONCE_PREFIX_LEN>(nonce_prefix)?,
        body_len: u32::try_from(body_len).map_err(|_| fail(InputError::Photo))?,
    };
    header.check().map_err(fail)?;
    Ok(PhotoPlan {
        header_bytes: header.encode(),
        header,
    })
}

#[wasm_bindgen]
impl PhotoPlan {
    pub fn header(&self) -> Vec<u8> {
        self.header_bytes.to_vec()
    }

    pub fn body_len(&self) -> u32 {
        self.header.body_len
    }

    pub fn chunk_count(&self) -> u32 {
        count_u32(chunk_count(self.header.body_len_usize()))
    }

    pub fn info(&self, label: &str) -> Result<Vec<u8>, JsError> {
        photo_info(label, &self.header_bytes)
    }

    pub fn commit_message(&self) -> Vec<u8> {
        photo_commit_message(&self.header_bytes)
    }

    pub fn body(&self, image: &[u8]) -> Result<Vec<u8>, JsError> {
        let body = photo_body(image, self.header.body_len_usize()).map_err(fail)?;
        Ok(body.to_vec())
    }

    pub fn chunk_nonce(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let (_, _, last) = chunk_parts(&self.header, index)?;
        Ok(chunk_nonce(self.header.nonce_prefix, index, last).to_vec())
    }

    pub fn chunk_aad(&self, index: u32) -> Result<Vec<u8>, JsError> {
        chunk_parts(&self.header, index)?;
        Ok(photo_chunk_aad(&self.header_bytes, index))
    }

    pub fn assemble(&self, commitment: &[u8], chunks: &[u8]) -> Result<Vec<u8>, JsError> {
        assemble_photo(&self.header_bytes, commitment, chunks).map_err(fail)
    }
}

#[wasm_bindgen]
pub struct PhotoView {
    bytes: Vec<u8>,
    header: PhotoHeader,
    id: Id,
}

impl fmt::Debug for PhotoView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhotoView(..)")
    }
}

impl PhotoView {
    fn header_bytes(&self) -> &[u8] {
        &self.bytes[..PHOTO_HEADER_LEN]
    }

    fn chunks(&self) -> Result<&[u8], JsError> {
        validate_photo(&self.bytes)
            .map(|parsed| parsed.chunks())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub fn parse_photo(bytes: Vec<u8>) -> Result<PhotoView, JsError> {
    let parsed = validate_photo(&bytes).map_err(fail)?;
    let header = parsed.header;
    let id = parsed.id();
    Ok(PhotoView { bytes, header, id })
}

#[wasm_bindgen]
impl PhotoView {
    pub fn header(&self) -> Vec<u8> {
        self.header_bytes().to_vec()
    }

    pub fn id(&self) -> Vec<u8> {
        self.id.to_vec()
    }

    pub fn att_id(&self) -> Vec<u8> {
        self.header.att_id.to_vec()
    }

    pub fn att_salt(&self) -> Vec<u8> {
        self.header.att_salt.to_vec()
    }

    pub fn variant(&self) -> u8 {
        self.header.variant
    }

    pub fn body_len(&self) -> u32 {
        self.header.body_len
    }

    pub fn chunk_count(&self) -> u32 {
        count_u32(chunk_count(self.header.body_len_usize()))
    }

    pub fn info(&self, label: &str) -> Result<Vec<u8>, JsError> {
        photo_info(label, self.header_bytes())
    }

    pub fn commit_message(&self) -> Vec<u8> {
        photo_commit_message(self.header_bytes())
    }

    pub fn commitment(&self) -> Result<Vec<u8>, JsError> {
        validate_photo(&self.bytes)
            .map(|parsed| parsed.commitment().to_vec())
            .map_err(fail)
    }

    pub fn chunk(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let (start, len, _) = chunk_parts(&self.header, index)?;
        let at = usize::try_from(index).map_err(|_| fail(Invalid::Field))?;
        let sealed_start = start + at * crate::limits::TAG_LEN;
        self.chunks()?
            .get(sealed_start..sealed_start + len + crate::limits::TAG_LEN)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| fail(Invalid::Truncated))
    }

    pub fn chunk_nonce(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let (_, _, last) = chunk_parts(&self.header, index)?;
        Ok(chunk_nonce(self.header.nonce_prefix, index, last).to_vec())
    }

    pub fn chunk_aad(&self, index: u32) -> Result<Vec<u8>, JsError> {
        chunk_parts(&self.header, index)?;
        Ok(photo_chunk_aad(self.header_bytes(), index))
    }
}

#[wasm_bindgen]
pub fn photo_id(bytes: &[u8]) -> Vec<u8> {
    photo_envelope_id(bytes).to_vec()
}

#[wasm_bindgen]
pub fn photo_open_body(body: Vec<u8>) -> Result<Vec<u8>, JsError> {
    let body = Zeroizing::new(body);
    parse_photo_body(&body).map(<[u8]>::to_vec).map_err(fail)
}

#[wasm_bindgen]
pub fn photo_slot_count(photos: u32, cap: u32) -> u32 {
    match (usize::try_from(photos), usize::try_from(cap)) {
        (Ok(photos), Ok(cap)) => slot_count(photos, cap).map_or(0, count_u32),
        _ => 0,
    }
}

#[wasm_bindgen]
pub fn message_slot_count(photos: u32) -> u32 {
    usize::try_from(photos)
        .ok()
        .filter(|photos| *photos <= MESSAGE_PHOTO_MAX)
        .and_then(message_slots)
        .map_or(0, count_u32)
}

#[wasm_bindgen]
pub fn normalize_alt(text: &str) -> Result<String, JsError> {
    normalize(text).map(|alt| alt.to_string()).map_err(fail)
}

#[wasm_bindgen]
pub struct PhotoSetBuilder {
    root: [u8; PHOTO_ROOT_LEN],
    photos: Vec<PhotoEntry>,
}

impl fmt::Debug for PhotoSetBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhotoSetBuilder(..)")
    }
}

impl Drop for PhotoSetBuilder {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.root);
    }
}

impl PhotoSetBuilder {
    fn set(&self) -> Result<PhotoSet, JsError> {
        Ok(PhotoSet {
            root: PhotoRoot::new(self.root).map_err(fail)?,
            photos: self.photos.clone(),
        })
    }
}

#[wasm_bindgen]
impl PhotoSetBuilder {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Vec<u8>) -> Result<PhotoSetBuilder, JsError> {
        let root = Zeroizing::new(root);
        let bytes = array::<PHOTO_ROOT_LEN>(&root)?;
        PhotoRoot::new(bytes).map_err(fail)?;
        Ok(PhotoSetBuilder {
            root: bytes,
            photos: Vec::new(),
        })
    }

    pub fn add_photo(
        &mut self,
        att_id: &[u8],
        content_type: u8,
        orig_width: u16,
        orig_height: u16,
        alt: &str,
    ) -> Result<u32, JsError> {
        if self.photos.len() >= PHOTO_MAX_COUNT {
            return Err(fail(InputError::Manifest));
        }
        let alt = normalize(alt).map_err(fail)?;
        self.photos.push(PhotoEntry {
            att_id: array::<ATT_ID_LEN>(att_id)?,
            content_type,
            orig_width,
            orig_height,
            variants: Vec::new(),
            alt,
        });
        Ok(count_u32(self.photos.len() - 1))
    }

    pub fn add_variant(
        &mut self,
        photo: u32,
        variant: u8,
        width: u16,
        height: u16,
        body_len: u32,
        envelope_id: &[u8],
    ) -> Result<(), JsError> {
        let at = usize::try_from(photo).map_err(|_| fail(InputError::Manifest))?;
        let entry = self
            .photos
            .get_mut(at)
            .ok_or_else(|| fail(InputError::Manifest))?;
        if entry
            .variants
            .last()
            .is_some_and(|last| last.variant >= variant)
        {
            return Err(fail(InputError::Manifest));
        }
        entry.variants.push(VariantEntry {
            variant,
            width,
            height,
            body_len,
            envelope_id: array::<ID_LEN>(envelope_id)?,
        });
        Ok(())
    }

    pub fn encode(&self, max_count: u32) -> Result<Vec<u8>, JsError> {
        let max = usize::try_from(max_count).map_err(|_| fail(InputError::Manifest))?;
        Ok(self.set()?.encode(max).map_err(fail)?.to_vec())
    }
}

#[wasm_bindgen]
pub struct ManifestPlan {
    header: [u8; crate::photo::MANIFEST_HEADER_LEN],
    record: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for ManifestPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ManifestPlan(..)")
    }
}

#[wasm_bindgen]
pub fn manifest_plan(
    paste_envelope_id: &[u8],
    manifest_salt: &[u8],
    nonce: &[u8],
    set: &PhotoSetBuilder,
    max_count: u32,
) -> Result<ManifestPlan, JsError> {
    let max = usize::try_from(max_count).map_err(|_| fail(InputError::Manifest))?;
    let record = manifest_record(&set.set()?.encode(max).map_err(fail)?).map_err(fail)?;
    let header = ManifestHeader {
        paste_envelope_id: array::<ID_LEN>(paste_envelope_id)?,
        manifest_salt: array::<SALT_LEN>(manifest_salt)?,
        nonce: array::<NONCE_LEN>(nonce)?,
        body_len: u32::try_from(record.len()).map_err(|_| fail(InputError::Manifest))?,
    };
    header.check().map_err(fail)?;
    Ok(ManifestPlan {
        header: header.encode(),
        record,
    })
}

#[wasm_bindgen]
impl ManifestPlan {
    pub fn header(&self) -> Vec<u8> {
        self.header.to_vec()
    }

    pub fn digest(&self) -> Vec<u8> {
        manifest_digest(&self.header).to_vec()
    }

    pub fn info(&self, label: &str, context: &[u8]) -> Result<Vec<u8>, JsError> {
        manifest_info(label, context, &self.header)
    }

    pub fn aad(&self) -> Vec<u8> {
        record_aad(Label::Manifest, &self.header)
    }

    pub fn commit_message(&self) -> Vec<u8> {
        manifest_commit_message(&self.header)
    }

    pub fn record(&self) -> Vec<u8> {
        self.record.to_vec()
    }

    pub fn assemble(&self, commitment: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
        if commitment.len() != crate::limits::COMMIT_LEN
            || ciphertext.len() != self.record.len() + crate::limits::TAG_LEN
        {
            return Err(fail(Invalid::Field));
        }
        let mut out = self.header.to_vec();
        crate::format::push_field(&mut out, crate::limits::TAG_COMMIT, commitment);
        crate::format::push_field(&mut out, crate::photo::TAG_MANIFEST, ciphertext);
        validate_manifest(&out).map_err(fail)?;
        Ok(out)
    }
}

#[wasm_bindgen]
pub struct ManifestView {
    bytes: Vec<u8>,
    header: ManifestHeader,
}

impl fmt::Debug for ManifestView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ManifestView(..)")
    }
}

#[wasm_bindgen]
pub fn parse_manifest(bytes: Vec<u8>) -> Result<ManifestView, JsError> {
    let header = validate_manifest(&bytes).map_err(fail)?.header;
    Ok(ManifestView { bytes, header })
}

#[wasm_bindgen]
impl ManifestView {
    pub fn header(&self) -> Vec<u8> {
        self.bytes[..crate::photo::MANIFEST_HEADER_LEN].to_vec()
    }

    pub fn paste_envelope_id(&self) -> Vec<u8> {
        self.header.paste_envelope_id.to_vec()
    }

    pub fn nonce(&self) -> Vec<u8> {
        self.header.nonce.to_vec()
    }

    pub fn info(&self, label: &str, context: &[u8]) -> Result<Vec<u8>, JsError> {
        manifest_info(
            label,
            context,
            &self.bytes[..crate::photo::MANIFEST_HEADER_LEN],
        )
    }

    pub fn aad(&self) -> Vec<u8> {
        record_aad(
            Label::Manifest,
            &self.bytes[..crate::photo::MANIFEST_HEADER_LEN],
        )
    }

    pub fn commit_message(&self) -> Vec<u8> {
        manifest_commit_message(&self.bytes[..crate::photo::MANIFEST_HEADER_LEN])
    }

    pub fn commitment(&self) -> Result<Vec<u8>, JsError> {
        validate_manifest(&self.bytes)
            .map(|parsed| parsed.commitment().to_vec())
            .map_err(fail)
    }

    pub fn ciphertext(&self) -> Result<Vec<u8>, JsError> {
        validate_manifest(&self.bytes)
            .map(|parsed| parsed.ciphertext().to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct PhotoSetView {
    set: PhotoSet,
}

impl fmt::Debug for PhotoSetView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhotoSetView(..)")
    }
}

impl PhotoSetView {
    fn photo(&self, index: u32) -> Result<&PhotoEntry, JsError> {
        usize::try_from(index)
            .ok()
            .and_then(|at| self.set.photos.get(at))
            .ok_or_else(|| fail(Invalid::Field))
    }

    fn variant(&self, index: u32, variant: u8) -> Result<&VariantEntry, JsError> {
        self.photo(index)?
            .variant(variant)
            .ok_or_else(|| fail(Invalid::Field))
    }
}

#[wasm_bindgen]
pub fn open_manifest_record(record: Vec<u8>, max_count: u32) -> Result<PhotoSetView, JsError> {
    let record = Zeroizing::new(record);
    let set = parse_manifest_record(&record).ok_or_else(|| fail(Error::Decrypt))?;
    open_photo_set(set.to_vec(), max_count)
}

#[wasm_bindgen]
pub fn open_photo_set(set: Vec<u8>, max_count: u32) -> Result<PhotoSetView, JsError> {
    let set = Zeroizing::new(set);
    let max = usize::try_from(max_count).map_err(|_| fail(Error::Decrypt))?;
    PhotoSet::decode(&set, max)
        .map(|set| PhotoSetView { set })
        .ok_or_else(|| fail(Error::Decrypt))
}

#[wasm_bindgen]
impl PhotoSetView {
    pub fn root(&self) -> Vec<u8> {
        self.set.root.bytes().to_vec()
    }

    pub fn count(&self) -> u32 {
        count_u32(self.set.photos.len())
    }

    pub fn att_id(&self, index: u32) -> Result<Vec<u8>, JsError> {
        Ok(self.photo(index)?.att_id.to_vec())
    }

    pub fn content_type(&self, index: u32) -> Result<u8, JsError> {
        Ok(self.photo(index)?.content_type)
    }

    pub fn orig_size(&self, index: u32) -> Result<Vec<u32>, JsError> {
        let photo = self.photo(index)?;
        Ok(vec![
            u32::from(photo.orig_width),
            u32::from(photo.orig_height),
        ])
    }

    pub fn alt(&self, index: u32) -> Result<String, JsError> {
        Ok(self.photo(index)?.alt.to_string())
    }

    pub fn variants(&self, index: u32) -> Result<Vec<u8>, JsError> {
        Ok(self
            .photo(index)?
            .variants
            .iter()
            .map(|entry| entry.variant)
            .collect())
    }

    pub fn variant_size(&self, index: u32, variant: u8) -> Result<Vec<u32>, JsError> {
        let entry = self.variant(index, variant)?;
        Ok(vec![
            u32::from(entry.width),
            u32::from(entry.height),
            entry.body_len,
        ])
    }

    pub fn variant_id(&self, index: u32, variant: u8) -> Result<Vec<u8>, JsError> {
        Ok(self.variant(index, variant)?.envelope_id.to_vec())
    }
}

#[wasm_bindgen]
pub fn photo_review_token(target: &[u8], key: Vec<u8>) -> Result<String, JsError> {
    let key = Zeroizing::new(key);
    let key: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(array::<KEY_LEN>(&key)?);
    let target = array::<ID_LEN>(target)?;
    Ok(review_token(&target, &key).encode().to_string())
}
