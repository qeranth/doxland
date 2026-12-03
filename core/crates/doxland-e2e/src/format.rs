use sha2::{Digest, Sha256};

use crate::encoding::{is_zero, read_array, read_u32};
use crate::error::Invalid;
use crate::kdf::{ArgonParams, Mode};
use crate::limits::{
    ANCHOR_LEN, COMMENT_ENVELOPE_MAX, COMMENT_HEADER_LEN, COMMIT_LEN, CONTEXT_LEN, FIELD_HEAD_LEN,
    ID_LEN, KIND_COMMENT, KIND_PASTE, MAGIC, META_RECORD_LEN, NONCE_LEN, NONCE_PREFIX_LEN,
    PASTE_ENVELOPE_MAX, PASTE_HEADER_LEN, SALT_LEN, TAG_BODY, TAG_COMMIT, TAG_LEN, TAG_META,
    TAG_TEXT, TAG_TITLE, TITLE_RECORD_LEN, VERSION,
};
use crate::padme::{body_ciphertext_len, is_body_len, is_comment_body_len};

pub type Id = [u8; ID_LEN];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Label {
    Header,
    Id,
    Commit,
    Title,
    Meta,
    Content,
    Comment,
    CommentCommit,
    Photo,
    PhotoHeader,
    PhotoCommit,
    PhotoId,
    Manifest,
    ManifestHeader,
    ManifestCommit,
}

impl Label {
    pub const fn tag(self) -> &'static [u8] {
        match self {
            Self::Header => b"doxland-e2e-v2 header\0",
            Self::Id => b"doxland-e2e-v2 id\0",
            Self::Commit => b"doxland-e2e-v2 commit\0",
            Self::Title => b"doxland-e2e-v2 title\0",
            Self::Meta => b"doxland-e2e-v2 meta\0",
            Self::Content => b"doxland-e2e-v2 content\0",
            Self::Comment => b"doxland-e2e-v2 comment\0",
            Self::CommentCommit => b"doxland-e2e-v2 comment-commit\0",
            Self::Photo => b"doxland-e2e-v2 photo\0",
            Self::PhotoHeader => b"doxland-e2e-v2 photo-header\0",
            Self::PhotoCommit => b"doxland-e2e-v2 photo-commit\0",
            Self::PhotoId => b"doxland-e2e-v2 photo-id\0",
            Self::Manifest => b"doxland-e2e-v2 manifest\0",
            Self::ManifestHeader => b"doxland-e2e-v2 manifest-header\0",
            Self::ManifestCommit => b"doxland-e2e-v2 manifest-commit\0",
        }
    }

    #[cfg(any(test, feature = "wasm"))]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "header" => Some(Self::Header),
            "id" => Some(Self::Id),
            "commit" => Some(Self::Commit),
            "title" => Some(Self::Title),
            "meta" => Some(Self::Meta),
            "content" => Some(Self::Content),
            "comment" => Some(Self::Comment),
            "comment-commit" => Some(Self::CommentCommit),
            "photo" => Some(Self::Photo),
            "photo-header" => Some(Self::PhotoHeader),
            "photo-commit" => Some(Self::PhotoCommit),
            "photo-id" => Some(Self::PhotoId),
            "manifest" => Some(Self::Manifest),
            "manifest-header" => Some(Self::ManifestHeader),
            "manifest-commit" => Some(Self::ManifestCommit),
            _ => None,
        }
    }
}

pub fn tagged_hash(label: Label, bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(label.tag());
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn envelope_id(envelope: &[u8]) -> Id {
    tagged_hash(Label::Id, envelope)
}

pub fn header_digest(header: &[u8]) -> [u8; 32] {
    tagged_hash(Label::Header, header)
}

pub fn record_aad(label: Label, header: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(label.tag().len() + header.len());
    aad.extend_from_slice(label.tag());
    aad.extend_from_slice(header);
    aad
}

pub fn chunk_aad(header: &[u8], index: u32) -> Vec<u8> {
    let mut aad = record_aad(Label::Content, header);
    aad.extend_from_slice(&index.to_be_bytes());
    aad
}

pub fn chunk_nonce(prefix: [u8; NONCE_PREFIX_LEN], index: u32, last: bool) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[..NONCE_PREFIX_LEN].copy_from_slice(&prefix);
    nonce[NONCE_PREFIX_LEN..NONCE_PREFIX_LEN + 4].copy_from_slice(&index.to_be_bytes());
    nonce[NONCE_LEN - 1] = u8::from(last);
    nonce
}

pub fn title_nonce(prefix: [u8; NONCE_PREFIX_LEN]) -> [u8; NONCE_LEN] {
    let mut nonce = chunk_nonce(prefix, u32::MAX, false);
    nonce[NONCE_LEN - 1] = 2;
    nonce
}

pub fn meta_nonce(prefix: [u8; NONCE_PREFIX_LEN]) -> [u8; NONCE_LEN] {
    let mut nonce = chunk_nonce(prefix, u32::MAX, false);
    nonce[NONCE_LEN - 1] = 3;
    nonce
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PasteHeader {
    pub mode: Mode,
    pub argon: Option<ArgonParams>,
    pub paste_salt: [u8; SALT_LEN],
    pub revision: u32,
    pub parent: Id,
    pub envelope_salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
    pub body_len: u32,
}

impl PasteHeader {
    pub fn encode(&self) -> [u8; PASTE_HEADER_LEN] {
        let mut out = [0u8; PASTE_HEADER_LEN];
        out[..CONTEXT_LEN].copy_from_slice(&encode_context(
            self.mode,
            self.argon,
            &self.paste_salt,
        ));
        out[45..49].copy_from_slice(&self.revision.to_be_bytes());
        out[49..81].copy_from_slice(&self.parent);
        out[81..113].copy_from_slice(&self.envelope_salt);
        out[113..120].copy_from_slice(&self.nonce_prefix);
        out[120..124].copy_from_slice(&self.body_len.to_be_bytes());
        out
    }

    pub fn context(&self) -> [u8; CONTEXT_LEN] {
        encode_context(self.mode, self.argon, &self.paste_salt)
    }

    pub fn anchor(&self) -> [u8; ANCHOR_LEN] {
        let mut anchor = [0u8; ANCHOR_LEN];
        anchor.copy_from_slice(&self.paste_salt[..ANCHOR_LEN]);
        anchor
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Invalid> {
        check_prefix(bytes, KIND_PASTE)?;
        if bytes.len() < PASTE_HEADER_LEN {
            return Err(Invalid::Truncated);
        }
        let (mode, argon, paste_salt) = decode_context(bytes)?;
        let revision = read_u32(bytes, 45)?;
        let parent: Id = read_array(bytes, 49)?;
        let envelope_salt: [u8; SALT_LEN] = read_array(bytes, 81)?;
        let nonce_prefix: [u8; NONCE_PREFIX_LEN] = read_array(bytes, 113)?;
        let body_len = read_u32(bytes, 120)?;
        if (revision == 0) != is_zero(&parent) {
            return Err(Invalid::Chain);
        }
        if is_zero(&envelope_salt) || is_zero(&nonce_prefix) {
            return Err(Invalid::Random);
        }
        if !usize::try_from(body_len).is_ok_and(is_body_len) {
            return Err(Invalid::Size);
        }
        Ok(Self {
            mode,
            argon,
            paste_salt,
            revision,
            parent,
            envelope_salt,
            nonce_prefix,
            body_len,
        })
    }

    pub fn body_len_usize(&self) -> usize {
        usize::try_from(self.body_len).unwrap_or(usize::MAX)
    }
}

pub fn decode_context(
    bytes: &[u8],
) -> Result<(Mode, Option<ArgonParams>, [u8; SALT_LEN]), Invalid> {
    check_prefix(bytes, KIND_PASTE)?;
    if bytes.len() < CONTEXT_LEN {
        return Err(Invalid::Truncated);
    }
    let mode = Mode::from_byte(bytes[6]).ok_or(Invalid::Mode)?;
    let m_kib = read_u32(bytes, 7)?;
    let t = u32::from(bytes[11]);
    let p = bytes[12];
    let argon = if mode == Mode::Key {
        if m_kib != 0 || t != 0 || p != 0 {
            return Err(Invalid::Kdf);
        }
        None
    } else {
        if p != 1 {
            return Err(Invalid::Kdf);
        }
        Some(ArgonParams::new(mode, m_kib, t)?)
    };
    let paste_salt: [u8; SALT_LEN] = read_array(bytes, 13)?;
    if is_zero(&paste_salt) {
        return Err(Invalid::Random);
    }
    Ok((mode, argon, paste_salt))
}

pub fn encode_context(
    mode: Mode,
    argon: Option<ArgonParams>,
    paste_salt: &[u8; SALT_LEN],
) -> [u8; CONTEXT_LEN] {
    let mut out = [0u8; CONTEXT_LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4] = VERSION;
    out[5] = KIND_PASTE;
    out[6] = mode.byte();
    if let Some(params) = argon {
        out[7..11].copy_from_slice(&params.m_kib().to_be_bytes());
        out[11] = u8::try_from(params.t()).unwrap_or(u8::MAX);
        out[12] = u8::try_from(params.p()).unwrap_or(u8::MAX);
    }
    out[13..45].copy_from_slice(paste_salt);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommentHeader {
    pub paste_envelope_id: Id,
    pub nonce: [u8; NONCE_LEN],
    pub body_len: u32,
}

impl CommentHeader {
    pub fn encode(&self) -> [u8; COMMENT_HEADER_LEN] {
        let mut out = [0u8; COMMENT_HEADER_LEN];
        out[..4].copy_from_slice(&MAGIC);
        out[4] = VERSION;
        out[5] = KIND_COMMENT;
        out[6..38].copy_from_slice(&self.paste_envelope_id);
        out[38..50].copy_from_slice(&self.nonce);
        out[50..54].copy_from_slice(&self.body_len.to_be_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Invalid> {
        check_prefix(bytes, KIND_COMMENT)?;
        if bytes.len() < COMMENT_HEADER_LEN {
            return Err(Invalid::Truncated);
        }
        let paste_envelope_id: Id = read_array(bytes, 6)?;
        let nonce: [u8; NONCE_LEN] = read_array(bytes, 38)?;
        let body_len = read_u32(bytes, 50)?;
        if is_zero(&paste_envelope_id) || is_zero(&nonce) {
            return Err(Invalid::Random);
        }
        if !usize::try_from(body_len).is_ok_and(is_comment_body_len) {
            return Err(Invalid::Size);
        }
        Ok(Self {
            paste_envelope_id,
            nonce,
            body_len,
        })
    }

    pub fn body_len_usize(&self) -> usize {
        usize::try_from(self.body_len).unwrap_or(usize::MAX)
    }
}

fn check_prefix(bytes: &[u8], kind: u8) -> Result<(), Invalid> {
    let available = bytes.len().min(MAGIC.len());
    if bytes[..available] != MAGIC[..available] {
        return Err(Invalid::Magic);
    }
    if bytes.len() < 6 {
        return Err(Invalid::Truncated);
    }
    if bytes[4] != VERSION {
        return Err(Invalid::Version);
    }
    if bytes[5] != kind {
        return Err(Invalid::Kind);
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], Invalid> {
        let end = self.pos.checked_add(len).ok_or(Invalid::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Invalid::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn field(&mut self, tag: u8, len: usize) -> Result<&'a [u8], Invalid> {
        let head = self.take(FIELD_HEAD_LEN)?;
        if head[0] != tag || usize::try_from(read_u32(head, 1)?) != Ok(len) {
            return Err(Invalid::Field);
        }
        self.take(len)
    }

    fn finish(self) -> Result<(), Invalid> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(Invalid::Trailing)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteEnvelope<'a> {
    pub header: PasteHeader,
    bytes: &'a [u8],
    commit: &'a [u8],
    title: &'a [u8],
    meta: &'a [u8],
    body: &'a [u8],
}

impl<'a> PasteEnvelope<'a> {
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn header_bytes(&self) -> &'a [u8] {
        &self.bytes[..PASTE_HEADER_LEN]
    }

    pub const fn commitment(&self) -> &'a [u8] {
        self.commit
    }

    pub const fn title_ciphertext(&self) -> &'a [u8] {
        self.title
    }

    pub const fn meta_ciphertext(&self) -> &'a [u8] {
        self.meta
    }

    pub const fn body_ciphertext(&self) -> &'a [u8] {
        self.body
    }

    pub fn id(&self) -> Id {
        envelope_id(self.bytes)
    }

    pub fn follows(&self, previous: &PasteEnvelope<'_>) -> bool {
        self.header.context() == previous.header.context()
            && previous.header.revision.checked_add(1) == Some(self.header.revision)
            && self.header.parent == previous.id()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentEnvelope<'a> {
    pub header: CommentHeader,
    bytes: &'a [u8],
    commit: &'a [u8],
    text: &'a [u8],
}

impl<'a> CommentEnvelope<'a> {
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn header_bytes(&self) -> &'a [u8] {
        &self.bytes[..COMMENT_HEADER_LEN]
    }

    pub const fn commitment(&self) -> &'a [u8] {
        self.commit
    }

    pub const fn text_ciphertext(&self) -> &'a [u8] {
        self.text
    }

    pub fn id(&self) -> Id {
        envelope_id(self.bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Envelope<'a> {
    Paste(PasteEnvelope<'a>),
    Comment(CommentEnvelope<'a>),
}

pub fn validate_envelope(bytes: &[u8]) -> Result<Envelope<'_>, Invalid> {
    if bytes.len() > PASTE_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    let available = bytes.len().min(MAGIC.len());
    if bytes[..available] != MAGIC[..available] {
        return Err(Invalid::Magic);
    }
    match bytes.get(5) {
        None => Err(Invalid::Truncated),
        Some(_) if bytes[4] != VERSION => Err(Invalid::Version),
        Some(&KIND_PASTE) => parse_paste(bytes).map(Envelope::Paste),
        Some(&KIND_COMMENT) => parse_comment(bytes).map(Envelope::Comment),
        Some(_) => Err(Invalid::Kind),
    }
}

pub fn parse_paste(bytes: &[u8]) -> Result<PasteEnvelope<'_>, Invalid> {
    if bytes.len() > PASTE_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    let header = PasteHeader::decode(bytes)?;
    let mut reader = Reader {
        bytes,
        pos: PASTE_HEADER_LEN,
    };
    let commit = reader.field(TAG_COMMIT, COMMIT_LEN)?;
    let title = reader.field(TAG_TITLE, TITLE_RECORD_LEN + TAG_LEN)?;
    let meta = reader.field(TAG_META, META_RECORD_LEN + TAG_LEN)?;
    let body = reader.field(TAG_BODY, body_ciphertext_len(header.body_len_usize()))?;
    reader.finish()?;
    Ok(PasteEnvelope {
        header,
        bytes,
        commit,
        title,
        meta,
        body,
    })
}

pub fn parse_comment(bytes: &[u8]) -> Result<CommentEnvelope<'_>, Invalid> {
    if bytes.len() > PASTE_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    check_prefix(bytes, KIND_COMMENT)?;
    if bytes.len() > COMMENT_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    let header = CommentHeader::decode(bytes)?;
    let mut reader = Reader {
        bytes,
        pos: COMMENT_HEADER_LEN,
    };
    let commit = reader.field(TAG_COMMIT, COMMIT_LEN)?;
    let text = reader.field(TAG_TEXT, header.body_len_usize() + TAG_LEN)?;
    reader.finish()?;
    Ok(CommentEnvelope {
        header,
        bytes,
        commit,
        text,
    })
}

pub fn push_field(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&u32::try_from(value.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> PasteHeader {
        PasteHeader {
            mode: Mode::KeyPassphrase,
            argon: ArgonParams::new(Mode::KeyPassphrase, 65_536, 3).ok(),
            paste_salt: [1; 32],
            revision: 0,
            parent: [0; 32],
            envelope_salt: [2; 32],
            nonce_prefix: [3; 7],
            body_len: 4096,
        }
    }

    #[test]
    fn header_round_trip_and_layout() {
        let h = header();
        let bytes = h.encode();
        assert_eq!(&bytes[..4], b"DXE2");
        assert_eq!(bytes[4..7], [2, 1, 2]);
        assert_eq!(bytes[7..13], [0, 1, 0, 0, 3, 1]);
        assert_eq!(PasteHeader::decode(&bytes), Ok(h));
        assert_eq!(&h.context()[..], &bytes[..CONTEXT_LEN]);
        assert_eq!(h.anchor(), [1; 16]);
    }

    #[test]
    fn header_rejects_non_canonical_values() {
        let good = header().encode();
        let cases: [(usize, u8, Invalid); 10] = [
            (0, b'X', Invalid::Magic),
            (4, 1, Invalid::Version),
            (5, 2, Invalid::Kind),
            (6, 0, Invalid::Mode),
            (6, 4, Invalid::Mode),
            (12, 2, Invalid::Kdf),
            (11, 1, Invalid::Kdf),
            (10, 1, Invalid::Kdf),
            (48, 1, Invalid::Chain),
            (123, 1, Invalid::Size),
        ];
        for (at, value, expected) in cases {
            let mut bytes = good;
            bytes[at] = value;
            assert_eq!(PasteHeader::decode(&bytes), Err(expected), "offset {at}");
        }
        let mut zero_salt = good;
        zero_salt[13..45].fill(0);
        assert_eq!(PasteHeader::decode(&zero_salt), Err(Invalid::Random));
        let mut root_with_parent = good;
        root_with_parent[80] = 1;
        assert_eq!(PasteHeader::decode(&root_with_parent), Err(Invalid::Chain));
        let mut key_mode_with_params = good;
        key_mode_with_params[6] = 1;
        assert_eq!(
            PasteHeader::decode(&key_mode_with_params),
            Err(Invalid::Kdf)
        );
    }

    #[test]
    fn nonces_never_collide() {
        let prefix = [9u8; 7];
        let mut seen = std::collections::HashSet::new();
        assert!(seen.insert(title_nonce(prefix)));
        assert!(seen.insert(meta_nonce(prefix)));
        for i in 0..32 {
            assert!(seen.insert(chunk_nonce(prefix, i, false)));
            assert!(seen.insert(chunk_nonce(prefix, i, true)));
        }
    }

    #[test]
    fn validation_rejects_short_and_foreign_inputs() {
        assert_eq!(validate_envelope(b""), Err(Invalid::Truncated));
        assert_eq!(validate_envelope(b"DX"), Err(Invalid::Truncated));
        assert_eq!(validate_envelope(b"{\"v\":1}"), Err(Invalid::Magic));
        assert_eq!(validate_envelope(b"DXE2\x01\x01"), Err(Invalid::Version));
        assert_eq!(validate_envelope(b"DXE2\x02\x03"), Err(Invalid::Kind));
        assert_eq!(validate_envelope(b"DXE2\x02\x01"), Err(Invalid::Truncated));
        assert_eq!(validate_envelope(b"DXE2\x02\x02"), Err(Invalid::Truncated));
        let huge = vec![0u8; PASTE_ENVELOPE_MAX + 1];
        assert_eq!(validate_envelope(&huge), Err(Invalid::TooLarge));
        let mut long_comment = b"DXE2\x02\x02".to_vec();
        long_comment.resize(COMMENT_ENVELOPE_MAX + 1, 1);
        assert_eq!(parse_comment(&long_comment), Err(Invalid::TooLarge));
        assert_eq!(validate_envelope(&long_comment), Err(Invalid::TooLarge));
        long_comment[0] = b'X';
        assert_eq!(parse_comment(&long_comment), Err(Invalid::Magic));
        long_comment[0] = b'D';
        long_comment[5] = 1;
        assert_eq!(parse_comment(&long_comment), Err(Invalid::Kind));
    }

    #[test]
    fn labels_are_distinct_and_parse() {
        let all = [
            Label::Header,
            Label::Id,
            Label::Commit,
            Label::Title,
            Label::Meta,
            Label::Content,
            Label::Comment,
            Label::CommentCommit,
        ];
        let tags: std::collections::HashSet<_> = all.iter().map(|l| l.tag()).collect();
        assert_eq!(tags.len(), all.len());
        for label in all {
            let tag = label.tag();
            let name = core::str::from_utf8(&tag[15..tag.len() - 1]).unwrap_or("");
            assert_eq!(Label::parse(name), Some(label));
            assert!(tag.starts_with(b"doxland-e2e-v2 "));
            assert_eq!(tag.last(), Some(&0));
        }
        assert_eq!(Label::parse("Commit"), None);
    }
}
