use core::fmt;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use zeroize::{Zeroize, Zeroizing};

use crate::encoding::{is_zero, read_array, read_u16, read_u32};
use crate::error::{Error, InputError, Invalid};
use crate::format::{Id, Label, chunk_nonce, push_field, record_aad, tagged_hash};
use crate::kdf::{ct_eq, hkdf, hmac};
use crate::limits::{
    CHUNK_LEN, COMMIT_LEN, FIELD_HEAD_LEN, ID_LEN, KEY_LEN, NONCE_LEN, NONCE_PREFIX_LEN, SALT_LEN,
    TAG_BODY, TAG_COMMIT, TAG_LEN, armored_len,
};
use crate::padme::{body_ciphertext_len, chunk_count, padme};
use crate::paste::{PasteKey, open_record, seal_record};
use crate::review::ReviewToken;
use crate::text::{forbidden_in_comment, trim};

pub const DXP1_MAGIC: [u8; 4] = *b"DXP1";
pub const DXP1_VERSION: u8 = 0x01;
pub const DXM1_MAGIC: [u8; 4] = *b"DXM1";
pub const DXM1_VERSION: u8 = 0x01;
pub const TAG_MANIFEST: u8 = 0x06;
pub const ATT_ID_LEN: usize = 16;
pub const PHOTO_ROOT_LEN: usize = 32;
pub const VARIANT_THUMB: u8 = 0;
pub const VARIANT_DISPLAY: u8 = 1;
pub const VARIANT_FULL: u8 = 2;
pub const VARIANT_MEDIUM: u8 = 3;
pub const VARIANT_EDGE: [u32; 4] = [320, 1600, 4096, 800];
pub const PHOTO_VARIANT_MAX: [usize; 4] = [262_144, 4_194_304, 12_582_912, 1_048_576];
pub const CONTENT_JPEG: u8 = 0x01;
pub const CONTENT_WEBP: u8 = 0x02;
pub const PHOTO_HEADER_LEN: usize = 65;
pub const PHOTO_FIXED_LEN: usize = PHOTO_HEADER_LEN + 2 * FIELD_HEAD_LEN + COMMIT_LEN;
pub const PHOTO_BODY_MIN_LEN: usize = 4096;
pub const PHOTO_ENVELOPE_MAX: usize = PHOTO_FIXED_LEN + body_ciphertext_len(PHOTO_VARIANT_MAX[2]);
pub const PHOTO_MAX_COUNT: usize = 32;
pub const MESSAGE_PHOTO_MAX: usize = 4;
pub const PASTE_SLOT_BUCKETS: [usize; 7] = [1, 2, 4, 8, 16, 24, 32];
pub const MESSAGE_SLOT_BUCKETS: [usize; 3] = [1, 2, 4];
pub const MANIFEST_HEADER_LEN: usize = 85;
pub const MANIFEST_FIXED_LEN: usize =
    MANIFEST_HEADER_LEN + 2 * FIELD_HEAD_LEN + COMMIT_LEN + TAG_LEN;
pub const MANIFEST_BODY_MIN_LEN: usize = 256;
pub const MANIFEST_BODY_MAX_LEN: usize = 38_912;
pub const MANIFEST_ENVELOPE_MIN: usize = MANIFEST_FIXED_LEN + MANIFEST_BODY_MIN_LEN;
pub const MANIFEST_ENVELOPE_MAX: usize = MANIFEST_FIXED_LEN + MANIFEST_BODY_MAX_LEN;
pub const MANIFEST_ARMORED_MAX: usize = armored_len(MANIFEST_ENVELOPE_MAX);
pub const VARIANT_ENTRY_LEN: usize = 4 + 4 + ID_LEN;
pub const PHOTO_ENTRY_MIN: usize = ATT_ID_LEN + 1 + 4 + 1 + VARIANT_ENTRY_LEN + 2;
pub const PHOTO_ENTRY_MAX: usize =
    ATT_ID_LEN + 1 + 4 + 1 + 4 * VARIANT_ENTRY_LEN + 2 + ALT_MAX_BYTES;
pub const ALT_MAX_CHARS: usize = 280;
pub const ALT_MAX_BYTES: usize = 1024;
pub const ORIG_MAX_DIM: u32 = 16_384;
pub const VARIANT_MAX_DIM: u32 = 4096;
pub const KIND_PHOTO_REVIEW: u8 = 0x03;
pub const REVIEW_PHOTO_LEN: usize = 5 + ID_LEN + KEY_LEN;

pub const fn variant_max(variant: u8) -> Option<usize> {
    match variant {
        VARIANT_THUMB => Some(PHOTO_VARIANT_MAX[0]),
        VARIANT_DISPLAY => Some(PHOTO_VARIANT_MAX[1]),
        VARIANT_FULL => Some(PHOTO_VARIANT_MAX[2]),
        VARIANT_MEDIUM => Some(PHOTO_VARIANT_MAX[3]),
        _ => None,
    }
}

pub const fn variant_edge(variant: u8) -> Option<u32> {
    match variant {
        VARIANT_THUMB => Some(VARIANT_EDGE[0]),
        VARIANT_DISPLAY => Some(VARIANT_EDGE[1]),
        VARIANT_FULL => Some(VARIANT_EDGE[2]),
        VARIANT_MEDIUM => Some(VARIANT_EDGE[3]),
        _ => None,
    }
}

pub const fn is_photo_body_len(variant: u8, len: usize) -> bool {
    match variant_max(variant) {
        Some(cap) => len >= PHOTO_BODY_MIN_LEN && len <= cap && padme(len) == len,
        None => false,
    }
}

pub fn photo_body_len(image_len: usize, variant: u8) -> Result<usize, Error> {
    let cap = variant_max(variant).ok_or(Error::Invalid(Invalid::Variant))?;
    let padded = padme(image_len.saturating_add(4).max(PHOTO_BODY_MIN_LEN));
    if image_len == 0 || padded > cap {
        return Err(InputError::Photo.into());
    }
    Ok(padded)
}

pub fn photo_envelope_len(body_len: usize) -> usize {
    PHOTO_FIXED_LEN + body_ciphertext_len(body_len)
}

pub fn slot_count(photos: usize, cap: usize) -> Option<usize> {
    if photos == 0 || photos > cap.min(PHOTO_MAX_COUNT) {
        return None;
    }
    let bucket = PASTE_SLOT_BUCKETS
        .iter()
        .copied()
        .find(|bucket| *bucket >= photos)?;
    Some(bucket.min(cap))
}

pub fn is_slot_count(slots: usize, cap: usize) -> bool {
    (1..=cap.min(PHOTO_MAX_COUNT)).contains(&slots)
        && (PASTE_SLOT_BUCKETS.contains(&slots) || slots == cap)
}

pub fn message_slot_count(photos: usize) -> Option<usize> {
    if photos == 0 {
        return None;
    }
    MESSAGE_SLOT_BUCKETS
        .iter()
        .copied()
        .find(|bucket| *bucket >= photos)
}

pub fn is_message_slot_count(slots: usize) -> bool {
    MESSAGE_SLOT_BUCKETS.contains(&slots)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PhotoHeader {
    pub att_id: [u8; ATT_ID_LEN],
    pub variant: u8,
    pub att_salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
    pub body_len: u32,
}

impl PhotoHeader {
    pub fn encode(&self) -> [u8; PHOTO_HEADER_LEN] {
        let mut out = [0u8; PHOTO_HEADER_LEN];
        out[..4].copy_from_slice(&DXP1_MAGIC);
        out[4] = DXP1_VERSION;
        out[5..21].copy_from_slice(&self.att_id);
        out[21] = self.variant;
        out[22..54].copy_from_slice(&self.att_salt);
        out[54..61].copy_from_slice(&self.nonce_prefix);
        out[61..65].copy_from_slice(&self.body_len.to_be_bytes());
        out
    }

    pub fn body_len_usize(&self) -> usize {
        usize::try_from(self.body_len).unwrap_or(usize::MAX)
    }

    pub fn check(&self) -> Result<(), Invalid> {
        if is_zero(&self.att_id) || is_zero(&self.att_salt) || is_zero(&self.nonce_prefix) {
            return Err(Invalid::Random);
        }
        if variant_max(self.variant).is_none() {
            return Err(Invalid::Variant);
        }
        if !is_photo_body_len(self.variant, self.body_len_usize()) {
            return Err(Invalid::Size);
        }
        Ok(())
    }
}

fn prefix(bytes: &[u8], magic: [u8; 4], version: u8, header_len: usize) -> Result<(), Invalid> {
    let available = bytes.len().min(4);
    if bytes[..available] != magic[..available] {
        return Err(Invalid::Magic);
    }
    if bytes.len() < 5 {
        return Err(Invalid::Truncated);
    }
    if bytes[4] != version {
        return Err(Invalid::Version);
    }
    if bytes.len() < header_len {
        return Err(Invalid::Truncated);
    }
    Ok(())
}

fn field<'a>(bytes: &'a [u8], at: &mut usize, tag: u8, len: usize) -> Result<&'a [u8], Invalid> {
    let head = bytes
        .get(*at..*at + FIELD_HEAD_LEN)
        .ok_or(Invalid::Truncated)?;
    if head[0] != tag || usize::try_from(read_u32(head, 1)?) != Ok(len) {
        return Err(Invalid::Field);
    }
    let start = *at + FIELD_HEAD_LEN;
    let end = start.checked_add(len).ok_or(Invalid::Truncated)?;
    let value = bytes.get(start..end).ok_or(Invalid::Truncated)?;
    *at = end;
    Ok(value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoEnvelope<'a> {
    pub header: PhotoHeader,
    bytes: &'a [u8],
    commit: &'a [u8],
    chunks: &'a [u8],
}

impl<'a> PhotoEnvelope<'a> {
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn header_bytes(&self) -> &'a [u8] {
        &self.bytes[..PHOTO_HEADER_LEN]
    }

    pub const fn commitment(&self) -> &'a [u8] {
        self.commit
    }

    pub const fn chunks(&self) -> &'a [u8] {
        self.chunks
    }

    pub fn id(&self) -> Id {
        photo_envelope_id(self.bytes)
    }
}

pub fn photo_envelope_id(envelope: &[u8]) -> Id {
    tagged_hash(Label::PhotoId, envelope)
}

pub fn validate_photo(bytes: &[u8]) -> Result<PhotoEnvelope<'_>, Invalid> {
    if bytes.len() > PHOTO_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    prefix(bytes, DXP1_MAGIC, DXP1_VERSION, PHOTO_HEADER_LEN)?;
    let header = PhotoHeader {
        att_id: read_array(bytes, 5)?,
        variant: bytes[21],
        att_salt: read_array(bytes, 22)?,
        nonce_prefix: read_array(bytes, 54)?,
        body_len: read_u32(bytes, 61)?,
    };
    header.check()?;
    let mut at = PHOTO_HEADER_LEN;
    let commit = field(bytes, &mut at, TAG_COMMIT, COMMIT_LEN)?;
    let chunks = field(
        bytes,
        &mut at,
        TAG_BODY,
        body_ciphertext_len(header.body_len_usize()),
    )?;
    if at != bytes.len() {
        return Err(Invalid::Trailing);
    }
    Ok(PhotoEnvelope {
        header,
        bytes,
        commit,
        chunks,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ManifestHeader {
    pub paste_envelope_id: Id,
    pub manifest_salt: [u8; SALT_LEN],
    pub nonce: [u8; NONCE_LEN],
    pub body_len: u32,
}

impl ManifestHeader {
    pub fn encode(&self) -> [u8; MANIFEST_HEADER_LEN] {
        let mut out = [0u8; MANIFEST_HEADER_LEN];
        out[..4].copy_from_slice(&DXM1_MAGIC);
        out[4] = DXM1_VERSION;
        out[5..37].copy_from_slice(&self.paste_envelope_id);
        out[37..69].copy_from_slice(&self.manifest_salt);
        out[69..81].copy_from_slice(&self.nonce);
        out[81..85].copy_from_slice(&self.body_len.to_be_bytes());
        out
    }

    pub fn body_len_usize(&self) -> usize {
        usize::try_from(self.body_len).unwrap_or(usize::MAX)
    }

    pub fn check(&self) -> Result<(), Invalid> {
        if is_zero(&self.paste_envelope_id) || is_zero(&self.manifest_salt) || is_zero(&self.nonce)
        {
            return Err(Invalid::Random);
        }
        let len = self.body_len_usize();
        if !(MANIFEST_BODY_MIN_LEN..=MANIFEST_BODY_MAX_LEN).contains(&len) || padme(len) != len {
            return Err(Invalid::Size);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManifestEnvelope<'a> {
    pub header: ManifestHeader,
    bytes: &'a [u8],
    commit: &'a [u8],
    ciphertext: &'a [u8],
}

impl<'a> ManifestEnvelope<'a> {
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn header_bytes(&self) -> &'a [u8] {
        &self.bytes[..MANIFEST_HEADER_LEN]
    }

    pub const fn commitment(&self) -> &'a [u8] {
        self.commit
    }

    pub const fn ciphertext(&self) -> &'a [u8] {
        self.ciphertext
    }
}

pub fn validate_manifest(bytes: &[u8]) -> Result<ManifestEnvelope<'_>, Invalid> {
    if bytes.len() > MANIFEST_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    prefix(bytes, DXM1_MAGIC, DXM1_VERSION, MANIFEST_HEADER_LEN)?;
    let header = ManifestHeader {
        paste_envelope_id: read_array(bytes, 5)?,
        manifest_salt: read_array(bytes, 37)?,
        nonce: read_array(bytes, 69)?,
        body_len: read_u32(bytes, 81)?,
    };
    header.check()?;
    let mut at = MANIFEST_HEADER_LEN;
    let commit = field(bytes, &mut at, TAG_COMMIT, COMMIT_LEN)?;
    let ciphertext = field(
        bytes,
        &mut at,
        TAG_MANIFEST,
        header.body_len_usize() + TAG_LEN,
    )?;
    if at != bytes.len() {
        return Err(Invalid::Trailing);
    }
    Ok(ManifestEnvelope {
        header,
        bytes,
        commit,
        ciphertext,
    })
}

pub fn photo_digest(header: &[u8]) -> [u8; 32] {
    tagged_hash(Label::PhotoHeader, header)
}

pub fn manifest_digest(header: &[u8]) -> [u8; 32] {
    tagged_hash(Label::ManifestHeader, header)
}

pub fn photo_chunk_aad(header: &[u8], index: u32) -> Vec<u8> {
    let mut aad = record_aad(Label::Photo, header);
    aad.extend_from_slice(&index.to_be_bytes());
    aad
}

pub fn manifest_context(context: &[u8], header: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(context.len() + 32);
    out.extend_from_slice(context);
    out.extend_from_slice(&manifest_digest(header));
    out
}

pub fn photo_commit_message(header: &[u8]) -> Vec<u8> {
    let mut out = Label::PhotoCommit.tag().to_vec();
    out.extend_from_slice(header);
    out
}

pub fn manifest_commit_message(header: &[u8]) -> Vec<u8> {
    let mut out = Label::ManifestCommit.tag().to_vec();
    out.extend_from_slice(header);
    out
}

pub(crate) struct PhotoKeys {
    pub read: Zeroizing<[u8; KEY_LEN]>,
    pub commit: Zeroizing<[u8; KEY_LEN]>,
}

pub struct PhotoRoot(Zeroizing<[u8; PHOTO_ROOT_LEN]>);

impl fmt::Debug for PhotoRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhotoRoot(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoRandom {
    pub att_salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

pub fn photo_body(image: &[u8], body_len: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    let image_len = u32::try_from(image.len()).map_err(|_| Error::Input(InputError::Photo))?;
    if image.is_empty() || image.len() > body_len.saturating_sub(4) {
        return Err(InputError::Photo.into());
    }
    let mut body = Zeroizing::new(Vec::new());
    body.try_reserve_exact(body_len)
        .map_err(|_| Error::Memory)?;
    body.extend_from_slice(&image_len.to_be_bytes());
    body.extend_from_slice(image);
    body.resize(body_len, 0);
    Ok(body)
}

pub fn parse_photo_body(body: &[u8]) -> Result<&[u8], Error> {
    let head = body.get(..4).ok_or(Error::Decrypt)?;
    let image_len = usize::try_from(read_u32(head, 0).map_err(|_| Error::Decrypt)?)
        .map_err(|_| Error::Decrypt)?;
    if image_len == 0 || image_len > body.len() - 4 || !is_zero(&body[4 + image_len..]) {
        return Err(Error::Decrypt);
    }
    Ok(&body[4..4 + image_len])
}

fn seal_chunks(
    key: &[u8; KEY_LEN],
    header: &PhotoHeader,
    header_bytes: &[u8],
    body: &[u8],
) -> Result<Vec<u8>, Error> {
    let chunks = chunk_count(body.len());
    let mut out = Vec::new();
    out.try_reserve_exact(body_ciphertext_len(body.len()))
        .map_err(|_| Error::Memory)?;
    for (index, chunk) in body.chunks(CHUNK_LEN).enumerate() {
        let position = u32::try_from(index).map_err(|_| Error::Decrypt)?;
        let nonce = chunk_nonce(header.nonce_prefix, position, index + 1 == chunks);
        out.extend_from_slice(&seal_record(
            key,
            &nonce,
            &photo_chunk_aad(header_bytes, position),
            chunk,
        )?);
    }
    Ok(out)
}

fn open_chunks(
    key: &[u8; KEY_LEN],
    envelope: &PhotoEnvelope<'_>,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let body_len = envelope.header.body_len_usize();
    let chunks = chunk_count(body_len);
    let mut body = Zeroizing::new(Vec::new());
    body.try_reserve_exact(body_len)
        .map_err(|_| Error::Memory)?;
    let mut at = 0usize;
    for index in 0..chunks {
        let plain_len = CHUNK_LEN.min(body_len - index * CHUNK_LEN);
        let sealed = envelope
            .chunks()
            .get(at..at + plain_len + TAG_LEN)
            .ok_or(Error::Decrypt)?;
        at += plain_len + TAG_LEN;
        let position = u32::try_from(index).map_err(|_| Error::Decrypt)?;
        let nonce = chunk_nonce(envelope.header.nonce_prefix, position, index + 1 == chunks);
        let plain = open_record(
            key,
            &nonce,
            &photo_chunk_aad(envelope.header_bytes(), position),
            sealed,
        )?;
        body.extend_from_slice(&plain);
    }
    let image = parse_photo_body(&body)?;
    let mut out = Zeroizing::new(Vec::new());
    out.try_reserve_exact(image.len())
        .map_err(|_| Error::Memory)?;
    out.extend_from_slice(image);
    Ok(out)
}

fn assemble(header_bytes: &[u8], commit: &[u8], chunks: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(PHOTO_FIXED_LEN + chunks.len())
        .map_err(|_| Error::Memory)?;
    out.extend_from_slice(header_bytes);
    push_field(&mut out, TAG_COMMIT, commit);
    push_field(&mut out, TAG_BODY, chunks);
    validate_photo(&out)?;
    Ok(out)
}

pub fn assemble_photo(header: &[u8], commitment: &[u8], chunks: &[u8]) -> Result<Vec<u8>, Error> {
    if header.len() != PHOTO_HEADER_LEN || commitment.len() != COMMIT_LEN {
        return Err(Invalid::Field.into());
    }
    assemble(header, commitment, chunks)
}

impl PhotoRoot {
    pub fn new(bytes: [u8; PHOTO_ROOT_LEN]) -> Result<PhotoRoot, Error> {
        PhotoRoot::from_secret(Zeroizing::new(bytes))
    }

    pub fn from_secret(bytes: Zeroizing<[u8; PHOTO_ROOT_LEN]>) -> Result<PhotoRoot, Error> {
        if is_zero(bytes.as_slice()) {
            return Err(Invalid::Random.into());
        }
        Ok(PhotoRoot(bytes))
    }

    pub fn bytes(&self) -> &[u8; PHOTO_ROOT_LEN] {
        &self.0
    }

    pub(crate) fn keys(
        &self,
        header: &PhotoHeader,
        header_bytes: &[u8],
    ) -> Result<PhotoKeys, Error> {
        let digest = photo_digest(header_bytes);
        Ok(PhotoKeys {
            read: hkdf(self.0.as_slice(), &header.att_salt, Label::Photo, &digest)?,
            commit: hkdf(
                self.0.as_slice(),
                &header.att_salt,
                Label::PhotoCommit,
                &digest,
            )?,
        })
    }

    pub fn seal_variant(
        &self,
        att_id: [u8; ATT_ID_LEN],
        variant: u8,
        image: &[u8],
        random: &PhotoRandom,
    ) -> Result<Vec<u8>, Error> {
        let body_len = photo_body_len(image.len(), variant)?;
        let header = PhotoHeader {
            att_id,
            variant,
            att_salt: random.att_salt,
            nonce_prefix: random.nonce_prefix,
            body_len: u32::try_from(body_len).map_err(|_| Error::Input(InputError::Photo))?,
        };
        header.check()?;
        let header_bytes = header.encode();
        let keys = self.keys(&header, &header_bytes)?;
        let commit = hmac(&keys.commit, &[Label::PhotoCommit.tag(), &header_bytes])?;
        let body = photo_body(image, body_len)?;
        let chunks = seal_chunks(&keys.read, &header, &header_bytes, &body)?;
        let sealed = assemble(&header_bytes, &commit, &chunks)?;
        let check = self.open_variant(&sealed, &photo_envelope_id(&sealed))?;
        if !ct_eq(&check, image) {
            return Err(Error::Decrypt);
        }
        Ok(sealed)
    }

    pub fn open_variant(
        &self,
        envelope: &[u8],
        expected: &Id,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        let parsed = validate_photo(envelope)?;
        if !ct_eq(&parsed.id(), expected) {
            return Err(Error::Decrypt);
        }
        let keys = self.keys(&parsed.header, parsed.header_bytes())?;
        let commit = hmac(
            &keys.commit,
            &[Label::PhotoCommit.tag(), parsed.header_bytes()],
        )?;
        if !ct_eq(&commit, parsed.commitment()) {
            return Err(Error::Decrypt);
        }
        open_chunks(&keys.read, &parsed)
    }

    pub fn review_token(&self, envelope: &[u8], expected: &Id) -> Result<ReviewToken, Error> {
        let parsed = validate_photo(envelope)?;
        if parsed.header.variant != VARIANT_DISPLAY {
            return Err(Error::Input(InputError::Photo));
        }
        self.open_variant(envelope, expected)?;
        let keys = self.keys(&parsed.header, parsed.header_bytes())?;
        Ok(ReviewToken::build(
            KIND_PHOTO_REVIEW,
            &parsed.id(),
            &[&keys.read],
        ))
    }
}

pub fn photo_review_token(target: &Id, key: &[u8; KEY_LEN]) -> ReviewToken {
    ReviewToken::build(KIND_PHOTO_REVIEW, target, &[key])
}

pub fn review_photo(token: &ReviewToken, envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if token.kind() != KIND_PHOTO_REVIEW {
        return Err(Error::Link);
    }
    let parsed = validate_photo(envelope)?;
    if parsed.header.variant != VARIANT_DISPLAY || !ct_eq(&parsed.id(), &token.target()) {
        return Err(Error::Decrypt);
    }
    open_chunks(&*token.key(0)?, &parsed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaddingHeader {
    pub att_id: [u8; ATT_ID_LEN],
    pub variant: u8,
    pub body_len: u32,
    pub att_salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

pub fn padding_fill_len(body_len: usize) -> usize {
    COMMIT_LEN + body_ciphertext_len(body_len)
}

pub fn padding_variant(padding: &PaddingHeader, fill: &[u8]) -> Result<Vec<u8>, Error> {
    let header = PhotoHeader {
        att_id: padding.att_id,
        variant: padding.variant,
        att_salt: padding.att_salt,
        nonce_prefix: padding.nonce_prefix,
        body_len: padding.body_len,
    };
    header.check()?;
    if fill.len() != padding_fill_len(header.body_len_usize()) || is_zero(&fill[..COMMIT_LEN]) {
        return Err(Invalid::Random.into());
    }
    let (commit, chunks) = fill.split_at(COMMIT_LEN);
    assemble(&header.encode(), commit, chunks)
}

#[cfg(feature = "rng")]
pub fn random_padding_variant(variant: u8, body_len: u32) -> Result<Vec<u8>, Error> {
    let header = PaddingHeader {
        att_id: crate::rng::random_array()?,
        variant,
        body_len,
        att_salt: crate::rng::random_array()?,
        nonce_prefix: crate::rng::random_array()?,
    };
    let len = padding_fill_len(usize::try_from(body_len).map_err(|_| Error::Memory)?);
    let mut fill = Zeroizing::new(Vec::new());
    fill.try_reserve_exact(len).map_err(|_| Error::Memory)?;
    fill.resize(len, 0);
    crate::rng::fill(&mut fill)?;
    padding_variant(&header, &fill)
}

pub fn normalize_alt(raw: &str) -> Result<Zeroizing<String>, Error> {
    if raw.len() > ALT_MAX_BYTES * 4 {
        return Err(InputError::Manifest.into());
    }
    let cleaned = trim(raw);
    if !is_clean_alt(cleaned) {
        return Err(InputError::Manifest.into());
    }
    Ok(Zeroizing::new(cleaned.to_owned()))
}

pub fn is_clean_alt(alt: &str) -> bool {
    alt.len() <= ALT_MAX_BYTES
        && alt.chars().count() <= ALT_MAX_CHARS
        && !alt.chars().any(|c| c == '\0' || forbidden_in_comment(c))
        && trim(alt).len() == alt.len()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariantEntry {
    pub variant: u8,
    pub width: u16,
    pub height: u16,
    pub body_len: u32,
    pub envelope_id: Id,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PhotoEntry {
    pub att_id: [u8; ATT_ID_LEN],
    pub content_type: u8,
    pub orig_width: u16,
    pub orig_height: u16,
    pub variants: Vec<VariantEntry>,
    pub alt: Zeroizing<String>,
}

impl fmt::Debug for PhotoEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhotoEntry")
            .field("variants", &self.variants.len())
            .finish_non_exhaustive()
    }
}

impl PhotoEntry {
    pub fn mask(&self) -> u8 {
        self.variants.iter().fold(0u8, |mask, entry| {
            mask | 1u8.checked_shl(u32::from(entry.variant)).unwrap_or(0)
        })
    }

    pub fn variant(&self, wanted: u8) -> Option<&VariantEntry> {
        self.variants.iter().find(|entry| entry.variant == wanted)
    }

    pub fn valid(&self) -> bool {
        let original = |w: u16, h: u16| {
            (1..=ORIG_MAX_DIM).contains(&u32::from(w)) && (1..=ORIG_MAX_DIM).contains(&u32::from(h))
        };
        let ascending = self
            .variants
            .windows(2)
            .all(|pair| pair[0].variant < pair[1].variant);
        !is_zero(&self.att_id)
            && matches!(self.content_type, CONTENT_JPEG | CONTENT_WEBP)
            && original(self.orig_width, self.orig_height)
            && !self.variants.is_empty()
            && ascending
            && self.mask() & (1 << VARIANT_DISPLAY) != 0
            && self.variants.iter().all(|entry| {
                let longest = u32::from(entry.width.max(entry.height));
                let body = usize::try_from(entry.body_len).unwrap_or(usize::MAX);
                entry.width >= 1
                    && entry.height >= 1
                    && longest <= VARIANT_MAX_DIM
                    && variant_edge(entry.variant).is_some_and(|edge| longest <= edge)
                    && is_photo_body_len(entry.variant, body)
                    && !is_zero(&entry.envelope_id)
            })
            && is_clean_alt(&self.alt)
    }
}

pub struct PhotoSet {
    pub root: PhotoRoot,
    pub photos: Vec<PhotoEntry>,
}

impl fmt::Debug for PhotoSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhotoSet")
            .field("photos", &self.photos.len())
            .finish_non_exhaustive()
    }
}

fn count_ok(count: usize, max_count: usize) -> bool {
    count >= 1 && count <= max_count.min(PHOTO_MAX_COUNT)
}

impl PhotoSet {
    pub fn encode(&self, max_count: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
        let count = self.photos.len();
        if !count_ok(count, max_count) {
            return Err(InputError::Manifest.into());
        }
        for (index, photo) in self.photos.iter().enumerate() {
            if !photo.valid()
                || self.photos[..index]
                    .iter()
                    .any(|other| other.att_id == photo.att_id)
            {
                return Err(InputError::Manifest.into());
            }
        }
        let mut out = Zeroizing::new(Vec::with_capacity(
            PHOTO_ROOT_LEN + 1 + count * PHOTO_ENTRY_MAX,
        ));
        out.extend_from_slice(self.root.bytes());
        out.push(u8::try_from(count).map_err(|_| Error::Input(InputError::Manifest))?);
        for photo in &self.photos {
            out.extend_from_slice(&photo.att_id);
            out.push(photo.content_type);
            out.extend_from_slice(&photo.orig_width.to_be_bytes());
            out.extend_from_slice(&photo.orig_height.to_be_bytes());
            out.push(photo.mask());
            for entry in &photo.variants {
                out.extend_from_slice(&entry.width.to_be_bytes());
                out.extend_from_slice(&entry.height.to_be_bytes());
                out.extend_from_slice(&entry.body_len.to_be_bytes());
                out.extend_from_slice(&entry.envelope_id);
            }
            let alt = photo.alt.as_bytes();
            let alt_len =
                u16::try_from(alt.len()).map_err(|_| Error::Input(InputError::Manifest))?;
            out.extend_from_slice(&alt_len.to_be_bytes());
            out.extend_from_slice(alt);
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8], max_count: usize) -> Option<PhotoSet> {
        let root = PhotoRoot::new(read_array(bytes, 0).ok()?).ok()?;
        let count = usize::from(*bytes.get(PHOTO_ROOT_LEN)?);
        if !count_ok(count, max_count) {
            return None;
        }
        let mut at = PHOTO_ROOT_LEN + 1;
        let mut photos: Vec<PhotoEntry> = Vec::with_capacity(count);
        for _ in 0..count {
            let head = bytes.get(at..at + ATT_ID_LEN + 6)?;
            let att_id: [u8; ATT_ID_LEN] = read_array(head, 0).ok()?;
            let content_type = head[16];
            let orig_width = read_u16(head, 17).ok()?;
            let orig_height = read_u16(head, 19).ok()?;
            let mask = head[21];
            at += ATT_ID_LEN + 6;
            if mask & 0xF0 != 0 {
                return None;
            }
            let mut variants = Vec::with_capacity(4);
            for variant in 0..4u8 {
                if mask & (1 << variant) == 0 {
                    continue;
                }
                let entry = bytes.get(at..at + VARIANT_ENTRY_LEN)?;
                variants.push(VariantEntry {
                    variant,
                    width: read_u16(entry, 0).ok()?,
                    height: read_u16(entry, 2).ok()?,
                    body_len: read_u32(entry, 4).ok()?,
                    envelope_id: read_array(entry, 8).ok()?,
                });
                at += VARIANT_ENTRY_LEN;
            }
            let alt_len = usize::from(read_u16(bytes, at).ok()?);
            at += 2;
            if alt_len > ALT_MAX_BYTES {
                return None;
            }
            let alt = core::str::from_utf8(bytes.get(at..at + alt_len)?).ok()?;
            at += alt_len;
            let photo = PhotoEntry {
                att_id,
                content_type,
                orig_width,
                orig_height,
                variants,
                alt: Zeroizing::new(alt.to_owned()),
            };
            if !photo.valid() || photos.iter().any(|other| other.att_id == att_id) {
                return None;
            }
            photos.push(photo);
        }
        (at == bytes.len()).then_some(PhotoSet { root, photos })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManifestRandom {
    pub manifest_salt: [u8; SALT_LEN],
    pub nonce: [u8; NONCE_LEN],
}

pub fn manifest_record(set: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let len = u32::try_from(set.len()).map_err(|_| Error::Input(InputError::Manifest))?;
    let padded = padme((set.len() + 4).max(MANIFEST_BODY_MIN_LEN));
    if padded > MANIFEST_BODY_MAX_LEN {
        return Err(InputError::Manifest.into());
    }
    let mut out = Zeroizing::new(Vec::with_capacity(padded));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(set);
    out.resize(padded, 0);
    Ok(out)
}

pub fn parse_manifest_record(plain: &[u8]) -> Option<&[u8]> {
    let len = usize::try_from(read_u32(plain, 0).ok()?).ok()?;
    let end = len.checked_add(4)?;
    if end > plain.len()
        || !is_zero(&plain[end..])
        || padme(end.max(MANIFEST_BODY_MIN_LEN)) != plain.len()
    {
        return None;
    }
    Some(&plain[4..end])
}

impl PasteKey {
    pub(crate) fn manifest_keys(&self, header: &[u8]) -> Result<PhotoKeys, Error> {
        let context = manifest_context(&self.context(), header);
        Ok(PhotoKeys {
            read: self.subkey(Label::Manifest, &context)?,
            commit: self.subkey(Label::ManifestCommit, &context)?,
        })
    }

    pub fn seal_manifest(
        &self,
        paste_envelope_id: &Id,
        set: &PhotoSet,
        max_count: usize,
        random: &ManifestRandom,
    ) -> Result<Vec<u8>, Error> {
        let record = manifest_record(&set.encode(max_count)?)?;
        let header = ManifestHeader {
            paste_envelope_id: *paste_envelope_id,
            manifest_salt: random.manifest_salt,
            nonce: random.nonce,
            body_len: u32::try_from(record.len())
                .map_err(|_| Error::Input(InputError::Manifest))?,
        };
        header.check()?;
        let header_bytes = header.encode();
        let keys = self.manifest_keys(&header_bytes)?;
        let commit = hmac(&keys.commit, &[Label::ManifestCommit.tag(), &header_bytes])?;
        let mut ciphertext = record.to_vec();
        let sealed = Aes256Gcm::new((&*keys.read).into()).encrypt_inout_detached(
            (&random.nonce).into(),
            &record_aad(Label::Manifest, &header_bytes),
            ciphertext.as_mut_slice().into(),
        );
        let Ok(tag) = sealed else {
            ciphertext.zeroize();
            return Err(Error::Decrypt);
        };
        ciphertext.extend_from_slice(&tag);
        let mut out = Vec::with_capacity(MANIFEST_FIXED_LEN + record.len());
        out.extend_from_slice(&header_bytes);
        push_field(&mut out, TAG_COMMIT, &commit);
        push_field(&mut out, TAG_MANIFEST, &ciphertext);
        validate_manifest(&out)?;
        let check = self.open_manifest(&out, paste_envelope_id, max_count)?;
        if check.encode(max_count)?.as_slice() != set.encode(max_count)?.as_slice() {
            return Err(Error::Decrypt);
        }
        Ok(out)
    }

    pub fn open_manifest(
        &self,
        manifest: &[u8],
        paste_envelope_id: &Id,
        max_count: usize,
    ) -> Result<PhotoSet, Error> {
        let parsed = validate_manifest(manifest)?;
        if !ct_eq(&parsed.header.paste_envelope_id, paste_envelope_id) {
            return Err(Error::Decrypt);
        }
        let keys = self.manifest_keys(parsed.header_bytes())?;
        let commit = hmac(
            &keys.commit,
            &[Label::ManifestCommit.tag(), parsed.header_bytes()],
        )?;
        if !ct_eq(&commit, parsed.commitment()) {
            return Err(Error::Decrypt);
        }
        let plain = open_record(
            &keys.read,
            &parsed.header.nonce,
            &record_aad(Label::Manifest, parsed.header_bytes()),
            parsed.ciphertext(),
        )?;
        let set = parse_manifest_record(&plain).ok_or(Error::Decrypt)?;
        PhotoSet::decode(set, max_count).ok_or(Error::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kdf::MasterKey;
    use crate::paste::{EnvelopeRandom, PasteInput, Protection};

    fn root() -> PhotoRoot {
        PhotoRoot::new([7; 32]).unwrap()
    }

    fn random(byte: u8) -> PhotoRandom {
        PhotoRandom {
            att_salt: [byte; 32],
            nonce_prefix: [byte; 7],
        }
    }

    #[test]
    fn sizes_match_the_specification() {
        assert_eq!(PHOTO_FIXED_LEN, 107);
        assert_eq!(PHOTO_ENVELOPE_MAX, 12_586_091);
        assert_eq!(MANIFEST_FIXED_LEN, 143);
        assert_eq!(MANIFEST_ENVELOPE_MIN, 399);
        assert_eq!(MANIFEST_ENVELOPE_MAX, 39_055);
        assert_eq!(MANIFEST_ARMORED_MAX, 52_074);
        assert_eq!(PHOTO_ENTRY_MIN, 64);
        assert_eq!(PHOTO_ENTRY_MAX, 1208);
        assert_eq!(REVIEW_PHOTO_LEN, 69);
        assert_eq!(Label::Photo.tag().len(), 21);
        assert_eq!(
            padme(PHOTO_ROOT_LEN + 1 + 32 * PHOTO_ENTRY_MAX + 4),
            MANIFEST_BODY_MAX_LEN
        );
        for (variant, cap) in [
            (0u8, 262_144usize),
            (1, 4_194_304),
            (2, 12_582_912),
            (3, 1_048_576),
        ] {
            assert_eq!(variant_max(variant), Some(cap));
            assert_eq!(padme(cap), cap);
        }
        assert_eq!(variant_max(4), None);
    }

    #[test]
    fn bodies_are_padme_padded_with_a_floor() {
        assert_eq!(photo_body_len(1, VARIANT_THUMB), Ok(4096));
        assert_eq!(photo_body_len(4092, VARIANT_THUMB), Ok(4096));
        assert_eq!(photo_body_len(4093, VARIANT_THUMB), Ok(4352));
        assert_eq!(photo_body_len(262_140, VARIANT_THUMB), Ok(262_144));
        assert_eq!(
            photo_body_len(262_141, VARIANT_THUMB),
            Err(Error::Input(InputError::Photo))
        );
        assert_eq!(
            photo_body_len(0, VARIANT_DISPLAY),
            Err(Error::Input(InputError::Photo))
        );
        assert_eq!(photo_body_len(10, 9), Err(Error::Invalid(Invalid::Variant)));
    }

    #[test]
    fn variants_round_trip_and_bind_their_header() {
        let image = vec![0xAB; 70_000];
        let sealed = root()
            .seal_variant([1; 16], VARIANT_DISPLAY, &image, &random(2))
            .unwrap();
        let parsed = validate_photo(&sealed).unwrap();
        assert_eq!(parsed.header.body_len, 71_680);
        assert_eq!(sealed.len(), photo_envelope_len(71_680));
        let id = photo_envelope_id(&sealed);
        assert_eq!(*root().open_variant(&sealed, &id).unwrap(), image);
        assert_eq!(
            root().open_variant(&sealed, &[9; 32]).err(),
            Some(Error::Decrypt)
        );
        let other = PhotoRoot::new([8; 32]).unwrap();
        assert_eq!(other.open_variant(&sealed, &id).err(), Some(Error::Decrypt));
        let mut moved = sealed.clone();
        moved[21] = VARIANT_FULL;
        let moved_id = photo_envelope_id(&moved);
        assert_eq!(
            root().open_variant(&moved, &moved_id).err(),
            Some(Error::Decrypt)
        );
        let mut flipped = sealed.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        let flipped_id = photo_envelope_id(&flipped);
        assert_eq!(
            root().open_variant(&flipped, &flipped_id).err(),
            Some(Error::Decrypt)
        );
        let again = root()
            .seal_variant([1; 16], VARIANT_DISPLAY, &image, &random(3))
            .unwrap();
        assert_ne!(again, sealed);
    }

    #[test]
    fn structure_is_validated_in_order() {
        let sealed = root()
            .seal_variant([1; 16], VARIANT_THUMB, b"tiny image", &random(3))
            .unwrap();
        assert_eq!(validate_photo(b"").err(), Some(Invalid::Truncated));
        assert_eq!(validate_photo(b"DXE2").err(), Some(Invalid::Magic));
        assert_eq!(validate_photo(b"DXP1").err(), Some(Invalid::Truncated));
        let mut version = sealed.clone();
        version[4] = 2;
        assert_eq!(validate_photo(&version).err(), Some(Invalid::Version));
        assert_eq!(
            validate_photo(&sealed[..64]).err(),
            Some(Invalid::Truncated)
        );
        for range in [5..21, 22..54, 54..61] {
            let mut zero = sealed.clone();
            zero[range].fill(0);
            assert_eq!(validate_photo(&zero).err(), Some(Invalid::Random));
        }
        let mut variant = sealed.clone();
        variant[21] = 4;
        assert_eq!(validate_photo(&variant).err(), Some(Invalid::Variant));
        for len in [4097u32, 4095, 262_400] {
            let mut size = sealed.clone();
            size[61..65].copy_from_slice(&len.to_be_bytes());
            assert_eq!(validate_photo(&size).err(), Some(Invalid::Size), "{len}");
        }
        let mut field = sealed.clone();
        field[65] = TAG_BODY;
        assert_eq!(validate_photo(&field).err(), Some(Invalid::Field));
        assert_eq!(
            validate_photo(&sealed[..sealed.len() - 1]).err(),
            Some(Invalid::Truncated)
        );
        let mut trailing = sealed.clone();
        trailing.push(0);
        assert_eq!(validate_photo(&trailing).err(), Some(Invalid::Trailing));
        assert_eq!(
            validate_photo(&vec![0; PHOTO_ENVELOPE_MAX + 1]).err(),
            Some(Invalid::TooLarge)
        );
        assert_eq!(
            root()
                .seal_variant([1; 16], VARIANT_THUMB, &vec![1; 262_141], &random(3))
                .err(),
            Some(Error::Input(InputError::Photo))
        );
        assert_eq!(
            root()
                .seal_variant([0; 16], VARIANT_THUMB, b"x", &random(3))
                .err(),
            Some(Error::Invalid(Invalid::Random))
        );
    }

    #[test]
    fn padding_slots_pass_validation_and_open_for_nobody() {
        let header = PaddingHeader {
            att_id: [4; 16],
            variant: VARIANT_DISPLAY,
            body_len: 8192,
            att_salt: [5; 32],
            nonce_prefix: [6; 7],
        };
        let fill: Vec<u8> = (0..padding_fill_len(8192))
            .map(|i| u8::try_from(i % 251).unwrap() ^ 0x5A)
            .collect();
        let padding = padding_variant(&header, &fill).unwrap();
        let parsed = validate_photo(&padding).unwrap();
        assert_eq!(parsed.header.body_len, 8192);
        assert_eq!(padding.len(), photo_envelope_len(8192));
        let id = photo_envelope_id(&padding);
        assert_eq!(
            root().open_variant(&padding, &id).err(),
            Some(Error::Decrypt)
        );
        assert_eq!(
            padding_variant(&header, &fill[1..]).err(),
            Some(Error::Invalid(Invalid::Random))
        );
        let mut bad = header;
        bad.body_len = 8000;
        assert_eq!(
            padding_variant(&bad, &fill).err(),
            Some(Error::Invalid(Invalid::Size))
        );
    }

    #[test]
    fn slot_counts_follow_the_buckets_and_the_cap() {
        assert_eq!(slot_count(1, 8), Some(1));
        assert_eq!(slot_count(3, 8), Some(4));
        assert_eq!(slot_count(5, 8), Some(8));
        assert_eq!(slot_count(9, 16), Some(16));
        assert_eq!(slot_count(17, 24), Some(24));
        assert_eq!(slot_count(17, 32), Some(24));
        assert_eq!(slot_count(25, 32), Some(32));
        assert_eq!(slot_count(0, 8), None);
        assert_eq!(slot_count(9, 8), None);
        assert_eq!(slot_count(33, 64), None);
        assert!(is_slot_count(24, 24) && is_slot_count(16, 24) && !is_slot_count(3, 24));
        assert!(!is_slot_count(16, 8) && !is_slot_count(0, 8));
        assert_eq!(message_slot_count(3), Some(4));
        assert_eq!(message_slot_count(5), None);
        assert_eq!(message_slot_count(0), None);
        assert!(is_message_slot_count(2) && !is_message_slot_count(3));
    }

    fn entry(att: u8, image: &[u8]) -> (PhotoEntry, Vec<u8>) {
        let sealed = root()
            .seal_variant([att; 16], VARIANT_DISPLAY, image, &random(att))
            .unwrap();
        let parsed = validate_photo(&sealed).unwrap();
        let entry = PhotoEntry {
            att_id: [att; 16],
            content_type: CONTENT_JPEG,
            orig_width: 1200,
            orig_height: 900,
            variants: vec![VariantEntry {
                variant: VARIANT_DISPLAY,
                width: 1200,
                height: 900,
                body_len: parsed.header.body_len,
                envelope_id: parsed.id(),
            }],
            alt: Zeroizing::new("a red bike".to_owned()),
        };
        (entry, sealed)
    }

    fn paste() -> (PasteKey, Vec<u8>) {
        let master = MasterKey::new(Zeroizing::new([1; 32]));
        let key = PasteKey::create(&Protection::Key(&master), [2; 32]).unwrap();
        let envelope = key
            .seal(
                &PasteInput {
                    content: "",
                    title: "",
                    syntax: "text",
                    expires_at: 0,
                    burn_after_read: false,
                },
                None,
                &EnvelopeRandom {
                    envelope_salt: [3; 32],
                    nonce_prefix: [3; 7],
                },
            )
            .unwrap();
        (key, envelope)
    }

    fn manifest_random() -> ManifestRandom {
        ManifestRandom {
            manifest_salt: [5; 32],
            nonce: [6; 12],
        }
    }

    #[test]
    fn manifests_bind_the_revision_and_every_variant() {
        let (key, envelope) = paste();
        let revision = crate::format::envelope_id(&envelope);
        let (first, sealed) = entry(1, b"first photo bytes");
        let (second, _) = entry(2, b"second photo bytes");
        let set = PhotoSet {
            root: root(),
            photos: vec![first, second],
        };
        let manifest = key
            .seal_manifest(&revision, &set, 8, &manifest_random())
            .unwrap();
        assert!(manifest.len() >= MANIFEST_ENVELOPE_MIN);
        let opened = key.open_manifest(&manifest, &revision, 8).unwrap();
        assert_eq!(opened.photos.len(), 2);
        let display = opened.photos[0].variants[0];
        assert_eq!(
            *opened
                .root
                .open_variant(&sealed, &display.envelope_id)
                .unwrap(),
            b"first photo bytes"
        );
        assert_eq!(
            key.open_manifest(&manifest, &[9; 32], 8).err(),
            Some(Error::Decrypt)
        );
        assert_eq!(
            key.open_manifest(&manifest, &revision, 1).err(),
            Some(Error::Decrypt)
        );
        let mut tampered = manifest.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert_eq!(
            key.open_manifest(&tampered, &revision, 8).err(),
            Some(Error::Decrypt)
        );
        let master = MasterKey::new(Zeroizing::new([9; 32]));
        let stranger = PasteKey::create(&Protection::Key(&master), [2; 32]).unwrap();
        assert_eq!(
            stranger.open_manifest(&manifest, &revision, 8).err(),
            Some(Error::Decrypt)
        );
    }

    #[test]
    fn photo_set_rules_are_enforced() {
        let (first, _) = entry(1, b"x");
        let mut duplicate = first.clone();
        duplicate.alt = Zeroizing::new(String::new());
        let set = PhotoSet {
            root: root(),
            photos: vec![first.clone(), duplicate],
        };
        assert_eq!(
            set.encode(8).err(),
            Some(Error::Input(InputError::Manifest))
        );
        let mut no_display = first.clone();
        no_display.variants[0].variant = VARIANT_THUMB;
        assert!(!no_display.valid());
        let mut bidi = first.clone();
        bidi.alt = Zeroizing::new("left\u{202E}right".to_owned());
        assert!(!bidi.valid());
        let mut long = first.clone();
        long.alt = Zeroizing::new("a".repeat(281));
        assert!(!long.valid());
        let mut padded = first.clone();
        padded.alt = Zeroizing::new(" a bike".to_owned());
        assert!(!padded.valid());
        let mut huge = first.clone();
        huge.orig_width = 16_385;
        assert!(!huge.valid());
        let mut wide = first.clone();
        wide.variants[0].width = 1601;
        assert!(!wide.valid());
        let mut kind = first.clone();
        kind.content_type = 3;
        assert!(!kind.valid());
        assert_eq!(
            normalize_alt("  a bike  ").map(|a| a.to_string()),
            Ok("a bike".to_owned())
        );
        assert_eq!(
            normalize_alt(" \t ").map(|a| a.to_string()),
            Ok(String::new())
        );
        assert!(normalize_alt("bad\u{0}").is_err());
        assert!(normalize_alt(&"\u{00e9}".repeat(281)).is_err());
        assert!(normalize_alt(&"\u{00e9}".repeat(280)).is_ok());
        let encoded = PhotoSet {
            root: root(),
            photos: vec![first],
        }
        .encode(8)
        .unwrap();
        assert!(PhotoSet::decode(&encoded, 8).is_some());
        let mut extra = encoded.to_vec();
        extra.push(0);
        assert!(PhotoSet::decode(&extra, 8).is_none());
        let mut masked = encoded.to_vec();
        masked[PHOTO_ROOT_LEN + 1 + 21] |= 0x10;
        assert!(PhotoSet::decode(&masked, 8).is_none());
    }

    #[test]
    fn photo_review_tokens_open_exactly_one_display_variant() {
        let image = b"reported photo".to_vec();
        let sealed = root()
            .seal_variant([1; 16], VARIANT_DISPLAY, &image, &random(4))
            .unwrap();
        let id = photo_envelope_id(&sealed);
        let token = root().review_token(&sealed, &id).unwrap();
        let text = token.encode();
        assert_eq!(text.len(), 92);
        let parsed = ReviewToken::parse(&text).unwrap();
        assert_eq!(parsed.kind(), KIND_PHOTO_REVIEW);
        assert_eq!(parsed.target(), id);
        assert_eq!(*review_photo(&parsed, &sealed).unwrap(), image);
        let other = root()
            .seal_variant([1; 16], VARIANT_DISPLAY, &image, &random(5))
            .unwrap();
        assert_eq!(review_photo(&parsed, &other).err(), Some(Error::Decrypt));
        let thumb = root()
            .seal_variant([1; 16], VARIANT_THUMB, &image, &random(6))
            .unwrap();
        let thumb_id = photo_envelope_id(&thumb);
        assert_eq!(
            root().review_token(&thumb, &thumb_id).err(),
            Some(Error::Input(InputError::Photo))
        );
        assert_eq!(
            crate::review::review_paste(&parsed, &sealed).err(),
            Some(Error::Link)
        );
        assert_eq!(
            crate::review::review_comment(&parsed, &sealed).err(),
            Some(Error::Link)
        );
        let rebuilt = photo_review_token(
            &id,
            &root()
                .keys(
                    &validate_photo(&sealed).unwrap().header,
                    &sealed[..PHOTO_HEADER_LEN],
                )
                .unwrap()
                .read,
        );
        assert_eq!(rebuilt.encode(), text);
    }

    #[test]
    fn manifest_structure_is_validated_in_order() {
        let (key, envelope) = paste();
        let revision = crate::format::envelope_id(&envelope);
        let (first, _) = entry(1, b"x");
        let manifest = key
            .seal_manifest(
                &revision,
                &PhotoSet {
                    root: root(),
                    photos: vec![first],
                },
                8,
                &manifest_random(),
            )
            .unwrap();
        assert_eq!(validate_manifest(b"DXP1x").err(), Some(Invalid::Magic));
        assert_eq!(validate_manifest(b"DXM1").err(), Some(Invalid::Truncated));
        assert_eq!(
            validate_manifest(&manifest[..84]).err(),
            Some(Invalid::Truncated)
        );
        let mut version = manifest.clone();
        version[4] = 0;
        assert_eq!(validate_manifest(&version).err(), Some(Invalid::Version));
        for range in [5..37, 37..69, 69..81] {
            let mut zero = manifest.clone();
            zero[range].fill(0);
            assert_eq!(validate_manifest(&zero).err(), Some(Invalid::Random));
        }
        for len in [255u32, 257, 38_913] {
            let mut size = manifest.clone();
            size[81..85].copy_from_slice(&len.to_be_bytes());
            assert_eq!(validate_manifest(&size).err(), Some(Invalid::Size), "{len}");
        }
        let mut field = manifest.clone();
        field[85] = TAG_MANIFEST;
        assert_eq!(validate_manifest(&field).err(), Some(Invalid::Field));
        let mut trailing = manifest.clone();
        trailing.push(0);
        assert_eq!(validate_manifest(&trailing).err(), Some(Invalid::Trailing));
        assert_eq!(
            validate_manifest(&vec![0; MANIFEST_ENVELOPE_MAX + 1]).err(),
            Some(Invalid::TooLarge)
        );
        assert_eq!(
            crate::format::validate_envelope(&manifest).err(),
            Some(Invalid::Magic)
        );
        assert_eq!(validate_photo(&manifest).err(), Some(Invalid::Magic));
        assert_eq!(validate_manifest(&envelope).err(), Some(Invalid::Magic));
    }

    #[test]
    fn variant_bytes_past_the_table_are_refused() {
        for variant in [4u8, 8, u8::MAX] {
            let (mut photo, _) = entry(1, b"v");
            if let Some(last) = photo.variants.last_mut() {
                last.variant = variant;
            }
            assert!(!photo.valid());
            let set = PhotoSet {
                root: root(),
                photos: vec![photo],
            };
            assert!(set.encode(PHOTO_MAX_COUNT).is_err());
        }
    }

    #[test]
    fn message_photo_sets_allow_at_most_four() {
        let photos: Vec<PhotoEntry> = (1..=5u8).map(|att| entry(att, b"m").0).collect();
        let four = PhotoSet {
            root: root(),
            photos: photos[..4].to_vec(),
        };
        let encoded = four.encode(MESSAGE_PHOTO_MAX).unwrap();
        assert!(PhotoSet::decode(&encoded, MESSAGE_PHOTO_MAX).is_some());
        let five = PhotoSet {
            root: root(),
            photos,
        };
        assert!(five.encode(MESSAGE_PHOTO_MAX).is_err());
        let five_bytes = five.encode(8).unwrap();
        assert!(PhotoSet::decode(&five_bytes, MESSAGE_PHOTO_MAX).is_none());
    }
}
