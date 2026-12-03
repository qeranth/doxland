use core::fmt;

use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use crate::account;
use crate::encoding;
use crate::error::{Error, InputError, Invalid};
use crate::format::{
    CommentEnvelope, CommentHeader, Envelope, Id, Label, PasteEnvelope, PasteHeader, chunk_aad,
    chunk_nonce, decode_context, encode_context, envelope_id, header_digest, meta_nonce,
    parse_comment, parse_paste, push_field, record_aad, title_nonce, validate_envelope,
};
use crate::fragment::{LinkSecret, parse_fragment as parse_link};
use crate::kdf::{self, ArgonParams, Mode, Passphrase};
use crate::limits::{
    CHUNK_LEN, COMMENT_FIXED_LEN, COMMIT_LEN, CONTEXT_LEN, EXPIRES_AT_MAX, ID_LEN, KEY_LEN,
    KIND_COMMENT, KIND_PASTE, META_RECORD_LEN, NONCE_LEN, NONCE_PREFIX_LEN,
    PASSPHRASE_ONLY_MIN_CHARS, PASTE_FIXED_LEN, SALT_LEN, SITE_CONTENT_MAX_BYTES, TAG_BODY,
    TAG_COMMIT, TAG_LEN, TAG_META, TAG_TEXT, TAG_TITLE, TITLE_RECORD_LEN,
};
use crate::open::{LinkKind, check_link};
use crate::padme::{body_ciphertext_len, body_len, chunk_count};
use crate::records::{self, Meta};
use crate::review::ReviewToken;
use crate::text::{is_valid_content, is_valid_syntax, normalize_comment, normalize_title};

macro_rules! redacted_debug {
    ($($name:ident),+) => {
        $(impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        })+
    };
}

redacted_debug!(
    EnvelopeView,
    FragmentView,
    PasteDraft,
    SealPlan,
    CommentPlan,
    MetaView,
    ReviewView
);

fn fail(error: impl Into<Error>) -> JsError {
    JsError::new(error.into().code())
}

fn label_error() -> JsError {
    JsError::new("label")
}

fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], JsError> {
    bytes.try_into().map_err(|_| fail(Invalid::Field))
}

fn info_for(label: &str, header: &[u8], context: &[u8]) -> Result<Vec<u8>, JsError> {
    let label = Label::parse(label).ok_or_else(label_error)?;
    let suffix: Vec<u8> = match label {
        Label::Commit | Label::Title | Label::Meta | Label::Content => {
            header_digest(header).to_vec()
        }
        Label::Comment | Label::CommentCommit => context.to_vec(),
        Label::Header
        | Label::Id
        | Label::Photo
        | Label::PhotoHeader
        | Label::PhotoCommit
        | Label::PhotoId
        | Label::Manifest
        | Label::ManifestHeader
        | Label::ManifestCommit => return Err(label_error()),
    };
    let mut info = label.tag().to_vec();
    info.extend_from_slice(&suffix);
    Ok(info)
}

fn chunk_position(body_len: usize, index: u32) -> Result<(usize, usize, bool), JsError> {
    let count = chunk_count(body_len);
    let index = usize::try_from(index).map_err(|_| fail(Invalid::Field))?;
    if index >= count {
        return Err(fail(Invalid::Field));
    }
    let start = index * CHUNK_LEN;
    Ok((start, CHUNK_LEN.min(body_len - start), index + 1 == count))
}

#[wasm_bindgen]
pub struct EnvelopeView {
    bytes: Vec<u8>,
    kind: u8,
    id: Id,
}

impl EnvelopeView {
    fn paste(&self) -> Result<PasteEnvelope<'_>, JsError> {
        parse_paste(&self.bytes).map_err(fail)
    }

    fn comment(&self) -> Result<CommentEnvelope<'_>, JsError> {
        parse_comment(&self.bytes).map_err(fail)
    }
}

#[wasm_bindgen]
impl EnvelopeView {
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> u8 {
        self.kind
    }

    #[wasm_bindgen(getter)]
    pub fn id(&self) -> Vec<u8> {
        self.id.to_vec()
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    pub fn header(&self) -> Vec<u8> {
        if self.kind == KIND_PASTE {
            self.bytes[..crate::limits::PASTE_HEADER_LEN].to_vec()
        } else {
            self.bytes[..crate::limits::COMMENT_HEADER_LEN].to_vec()
        }
    }

    pub fn mode(&self) -> Result<u8, JsError> {
        Ok(self.paste()?.header.mode.byte())
    }

    pub fn argon_m_kib(&self) -> Result<u32, JsError> {
        Ok(self.paste()?.header.argon.map_or(0, ArgonParams::m_kib))
    }

    pub fn argon_t(&self) -> Result<u32, JsError> {
        Ok(self.paste()?.header.argon.map_or(0, ArgonParams::t))
    }

    pub fn revision(&self) -> Result<u32, JsError> {
        Ok(self.paste()?.header.revision)
    }

    pub fn body_len(&self) -> Result<u32, JsError> {
        if self.kind == KIND_PASTE {
            Ok(self.paste()?.header.body_len)
        } else {
            Ok(self.comment()?.header.body_len)
        }
    }

    pub fn chunk_count(&self) -> Result<u32, JsError> {
        let header = self.paste()?.header;
        u32::try_from(chunk_count(header.body_len_usize())).map_err(|_| fail(Invalid::Size))
    }

    pub fn context(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.header.context().to_vec())
    }

    pub fn paste_salt(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.header.paste_salt.to_vec())
    }

    pub fn anchor(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.header.anchor().to_vec())
    }

    pub fn parent(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.header.parent.to_vec())
    }

    pub fn paste_envelope_id(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.comment()?.header.paste_envelope_id.to_vec())
    }

    pub fn commitment(&self) -> Result<Vec<u8>, JsError> {
        Ok(match validate_envelope(&self.bytes).map_err(fail)? {
            Envelope::Paste(paste) => paste.commitment().to_vec(),
            Envelope::Comment(comment) => comment.commitment().to_vec(),
        })
    }

    pub fn commit_message(&self) -> Vec<u8> {
        record_aad(Label::Commit, &self.header())
    }

    pub fn info(&self, label: &str) -> Result<Vec<u8>, JsError> {
        let paste = self.paste()?;
        info_for(label, paste.header_bytes(), &paste.header.context())
    }

    pub fn follows(&self, previous: &EnvelopeView) -> Result<bool, JsError> {
        Ok(self.paste()?.follows(&previous.paste()?))
    }

    pub fn title(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.title_ciphertext().to_vec())
    }

    pub fn title_nonce(&self) -> Result<Vec<u8>, JsError> {
        Ok(title_nonce(self.paste()?.header.nonce_prefix).to_vec())
    }

    pub fn title_aad(&self) -> Result<Vec<u8>, JsError> {
        Ok(record_aad(Label::Title, self.paste()?.header_bytes()))
    }

    pub fn meta(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.paste()?.meta_ciphertext().to_vec())
    }

    pub fn meta_nonce(&self) -> Result<Vec<u8>, JsError> {
        Ok(meta_nonce(self.paste()?.header.nonce_prefix).to_vec())
    }

    pub fn meta_aad(&self) -> Result<Vec<u8>, JsError> {
        Ok(record_aad(Label::Meta, self.paste()?.header_bytes()))
    }

    pub fn chunk(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let paste = self.paste()?;
        let (start, len, _) = chunk_position(paste.header.body_len_usize(), index)?;
        let offset = start + TAG_LEN * (start / CHUNK_LEN);
        Ok(paste.body_ciphertext()[offset..offset + len + TAG_LEN].to_vec())
    }

    pub fn chunk_nonce(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let paste = self.paste()?;
        let (_, _, last) = chunk_position(paste.header.body_len_usize(), index)?;
        Ok(chunk_nonce(paste.header.nonce_prefix, index, last).to_vec())
    }

    pub fn chunk_aad(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let paste = self.paste()?;
        chunk_position(paste.header.body_len_usize(), index)?;
        Ok(chunk_aad(paste.header_bytes(), index))
    }

    pub fn text(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.comment()?.text_ciphertext().to_vec())
    }

    pub fn nonce(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.comment()?.header.nonce.to_vec())
    }

    pub fn text_aad(&self) -> Result<Vec<u8>, JsError> {
        Ok(record_aad(Label::Comment, self.comment()?.header_bytes()))
    }
}

#[wasm_bindgen]
pub fn parse_envelope(bytes: Vec<u8>) -> Result<EnvelopeView, JsError> {
    let kind = match validate_envelope(&bytes).map_err(fail)? {
        Envelope::Paste(_) => KIND_PASTE,
        Envelope::Comment(_) => KIND_COMMENT,
    };
    let id = envelope_id(&bytes);
    Ok(EnvelopeView { bytes, kind, id })
}

#[wasm_bindgen]
pub fn dearmor(text: &str) -> Result<Vec<u8>, JsError> {
    encoding::dearmor(text).map_err(fail)
}

#[wasm_bindgen]
pub fn armor(bytes: &[u8]) -> String {
    encoding::armor(bytes)
}

#[wasm_bindgen]
pub fn is_v1(text: &str) -> bool {
    crate::v1::is_v1(text)
}

#[wasm_bindgen]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    kdf::ct_eq(a, b)
}

#[wasm_bindgen]
pub fn body_len_for(content_len: u32) -> Result<u32, JsError> {
    let len = usize::try_from(content_len)
        .ok()
        .filter(|len| *len <= crate::limits::CONTENT_MAX_BYTES)
        .ok_or_else(|| fail(InputError::Content))?;
    u32::try_from(body_len(len)).map_err(|_| fail(InputError::Content))
}

#[wasm_bindgen]
pub struct FragmentView {
    kind: u8,
    key: Zeroizing<Vec<u8>>,
    anchor: Vec<u8>,
    pin: Vec<u8>,
}

#[wasm_bindgen]
impl FragmentView {
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> u8 {
        self.kind
    }

    pub fn key(&self) -> Vec<u8> {
        self.key.to_vec()
    }

    pub fn anchor(&self) -> Vec<u8> {
        self.anchor.clone()
    }

    pub fn pin(&self) -> Vec<u8> {
        self.pin.clone()
    }
}

#[wasm_bindgen]
pub fn parse_fragment(text: String) -> Result<FragmentView, JsError> {
    let text = Zeroizing::new(text);
    let fragment = parse_link(&text).map_err(fail)?;
    let (kind, key, anchor) = match &fragment.secret {
        None => (0, Zeroizing::new(Vec::new()), Vec::new()),
        Some(LinkSecret::V1(key)) => (1, Zeroizing::new(key.bytes().to_vec()), Vec::new()),
        Some(LinkSecret::Key(key)) => (2, Zeroizing::new(key.bytes().to_vec()), Vec::new()),
        Some(LinkSecret::Passphrase(anchor)) => (3, Zeroizing::new(Vec::new()), anchor.to_vec()),
    };
    Ok(FragmentView {
        kind,
        key,
        anchor,
        pin: fragment.pin.map(|pin| pin.to_vec()).unwrap_or_default(),
    })
}

#[wasm_bindgen]
pub fn check_paste_link(
    view: &EnvelopeView,
    fragment: &FragmentView,
    has_passphrase: bool,
) -> Result<(), JsError> {
    let paste = view.paste()?;
    let kind = match fragment.kind {
        1 => LinkKind::V1,
        2 => LinkKind::Key,
        3 => LinkKind::Passphrase,
        _ => LinkKind::None,
    };
    check_link(kind, paste.header.mode, has_passphrase).map_err(fail)?;
    if !fragment.pin.is_empty() && !kdf::ct_eq(&fragment.pin, &view.id) {
        return Err(fail(Error::History));
    }
    if kind == LinkKind::Passphrase && fragment.anchor != paste.header.anchor() {
        return Err(fail(Error::Decrypt));
    }
    Ok(())
}

#[wasm_bindgen]
pub fn normalize_passphrase(text: String, mode: u8, creating: bool) -> Result<Vec<u8>, JsError> {
    let text = Zeroizing::new(text);
    let mode = Mode::from_byte(mode).ok_or_else(|| fail(Invalid::Mode))?;
    let passphrase = Passphrase::new(&text).map_err(fail)?;
    if creating && mode == Mode::Passphrase && passphrase.chars() < PASSPHRASE_ONLY_MIN_CHARS {
        return Err(fail(InputError::PassphraseShort));
    }
    Ok(passphrase.bytes().to_vec())
}

#[wasm_bindgen]
pub fn derive_argon2id(passphrase: Vec<u8>, view: &EnvelopeView) -> Result<Vec<u8>, JsError> {
    let passphrase = Zeroizing::new(passphrase);
    let header = view.paste()?.header;
    let params = header.argon.ok_or_else(|| fail(Invalid::Kdf))?;
    let out = kdf::argon2id(&passphrase, &header.paste_salt, params).map_err(fail)?;
    Ok(out.to_vec())
}

#[wasm_bindgen]
pub fn paste_context(mode: u8, m_kib: u32, t: u32, paste_salt: &[u8]) -> Result<Vec<u8>, JsError> {
    let mode = Mode::from_byte(mode).ok_or_else(|| fail(Invalid::Mode))?;
    let salt: [u8; SALT_LEN] = array(paste_salt)?;
    let argon = if mode == Mode::Key {
        if m_kib != 0 || t != 0 {
            return Err(fail(InputError::Params));
        }
        None
    } else {
        Some(ArgonParams::new(mode, m_kib, t).map_err(|_| fail(InputError::Params))?)
    };
    let context = encode_context(mode, argon, &salt);
    decode_context(&context).map_err(fail)?;
    Ok(context.to_vec())
}

#[wasm_bindgen]
pub fn create_argon2id(passphrase: Vec<u8>, context: &[u8]) -> Result<Vec<u8>, JsError> {
    let passphrase = Zeroizing::new(passphrase);
    let (_, argon, salt) = decode_context(context).map_err(fail)?;
    let params = argon.ok_or_else(|| fail(Invalid::Kdf))?;
    let out = kdf::argon2id(&passphrase, &salt, params).map_err(fail)?;
    Ok(out.to_vec())
}

#[wasm_bindgen]
pub struct PasteDraft {
    content: Zeroizing<String>,
    title: Zeroizing<String>,
    syntax: String,
    expires_at: u64,
    burn_after_read: bool,
}

#[wasm_bindgen]
impl PasteDraft {
    #[wasm_bindgen(constructor)]
    pub fn new(
        content: String,
        title: String,
        syntax: String,
        expires_at: u64,
        burn_after_read: bool,
    ) -> Result<PasteDraft, JsError> {
        let content = Zeroizing::new(content);
        let title = normalize_title(&Zeroizing::new(title)).map_err(fail)?;
        if !is_valid_content(&content) || content.len() > SITE_CONTENT_MAX_BYTES {
            return Err(fail(InputError::Content));
        }
        if !is_valid_syntax(syntax.as_bytes()) {
            return Err(fail(InputError::Syntax));
        }
        if expires_at > EXPIRES_AT_MAX {
            return Err(fail(InputError::Expiry));
        }
        Ok(Self {
            content,
            title,
            syntax,
            expires_at,
            burn_after_read,
        })
    }
}

#[wasm_bindgen]
pub struct SealPlan {
    header: PasteHeader,
    header_bytes: Vec<u8>,
    title: Zeroizing<Vec<u8>>,
    meta: Zeroizing<Vec<u8>>,
    body: Zeroizing<Vec<u8>>,
}

fn plan(
    draft: &PasteDraft,
    context: &[u8],
    revision: u32,
    parent: Id,
    envelope_salt: &[u8],
    nonce_prefix: &[u8],
) -> Result<SealPlan, JsError> {
    let (mode, argon, paste_salt) = decode_context(context).map_err(fail)?;
    if context.len() != CONTEXT_LEN {
        return Err(fail(Invalid::Field));
    }
    let content_len = draft.content.len();
    let header = PasteHeader {
        mode,
        argon,
        paste_salt,
        revision,
        parent,
        envelope_salt: array::<SALT_LEN>(envelope_salt)?,
        nonce_prefix: array::<NONCE_PREFIX_LEN>(nonce_prefix)?,
        body_len: u32::try_from(body_len(content_len)).map_err(|_| fail(InputError::Content))?,
    };
    let header_bytes = header.encode().to_vec();
    PasteHeader::decode(&header_bytes).map_err(fail)?;
    let title = records::title_record(&draft.title).ok_or_else(|| fail(InputError::Title))?;
    let meta = records::meta_record(&Meta {
        content_len: u32::try_from(content_len).map_err(|_| fail(InputError::Content))?,
        expires_at: draft.expires_at,
        burn_after_read: draft.burn_after_read,
        syntax: draft.syntax.clone(),
    })
    .ok_or_else(|| fail(InputError::Syntax))?;
    let body = records::content_body(&draft.content).ok_or_else(|| fail(InputError::Content))?;
    Ok(SealPlan {
        header,
        header_bytes,
        title,
        meta,
        body,
    })
}

#[wasm_bindgen]
pub fn seal_first(
    draft: &PasteDraft,
    context: &[u8],
    envelope_salt: &[u8],
    nonce_prefix: &[u8],
) -> Result<SealPlan, JsError> {
    plan(draft, context, 0, [0; ID_LEN], envelope_salt, nonce_prefix)
}

#[wasm_bindgen]
pub fn seal_next(
    draft: &PasteDraft,
    previous: &EnvelopeView,
    envelope_salt: &[u8],
    nonce_prefix: &[u8],
) -> Result<SealPlan, JsError> {
    let header = previous.paste()?.header;
    let revision = header
        .revision
        .checked_add(1)
        .ok_or_else(|| fail(Error::History))?;
    plan(
        draft,
        &header.context(),
        revision,
        previous.id,
        envelope_salt,
        nonce_prefix,
    )
}

#[wasm_bindgen]
impl SealPlan {
    pub fn header(&self) -> Vec<u8> {
        self.header_bytes.clone()
    }

    pub fn paste_salt(&self) -> Vec<u8> {
        self.header.paste_salt.to_vec()
    }

    pub fn info(&self, label: &str) -> Result<Vec<u8>, JsError> {
        info_for(label, &self.header_bytes, &self.header.context())
    }

    pub fn commit_message(&self) -> Vec<u8> {
        record_aad(Label::Commit, &self.header_bytes)
    }

    pub fn title_record(&self) -> Vec<u8> {
        self.title.to_vec()
    }

    pub fn title_nonce(&self) -> Vec<u8> {
        title_nonce(self.header.nonce_prefix).to_vec()
    }

    pub fn title_aad(&self) -> Vec<u8> {
        record_aad(Label::Title, &self.header_bytes)
    }

    pub fn meta_record(&self) -> Vec<u8> {
        self.meta.to_vec()
    }

    pub fn meta_nonce(&self) -> Vec<u8> {
        meta_nonce(self.header.nonce_prefix).to_vec()
    }

    pub fn meta_aad(&self) -> Vec<u8> {
        record_aad(Label::Meta, &self.header_bytes)
    }

    pub fn chunk_count(&self) -> u32 {
        u32::try_from(chunk_count(self.body.len())).unwrap_or(0)
    }

    pub fn chunk(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let (start, len, _) = chunk_position(self.body.len(), index)?;
        Ok(self.body[start..start + len].to_vec())
    }

    pub fn chunk_nonce(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let (_, _, last) = chunk_position(self.body.len(), index)?;
        Ok(chunk_nonce(self.header.nonce_prefix, index, last).to_vec())
    }

    pub fn chunk_aad(&self, index: u32) -> Result<Vec<u8>, JsError> {
        chunk_position(self.body.len(), index)?;
        Ok(chunk_aad(&self.header_bytes, index))
    }

    pub fn assemble(
        &self,
        commitment: &[u8],
        title: &[u8],
        meta: &[u8],
        body: &[u8],
    ) -> Result<Vec<u8>, JsError> {
        if commitment.len() != COMMIT_LEN
            || title.len() != TITLE_RECORD_LEN + TAG_LEN
            || meta.len() != META_RECORD_LEN + TAG_LEN
            || body.len() != body_ciphertext_len(self.body.len())
        {
            return Err(fail(Invalid::Field));
        }
        let mut out = Vec::with_capacity(PASTE_FIXED_LEN + body.len());
        out.extend_from_slice(&self.header_bytes);
        push_field(&mut out, TAG_COMMIT, commitment);
        push_field(&mut out, TAG_TITLE, title);
        push_field(&mut out, TAG_META, meta);
        push_field(&mut out, TAG_BODY, body);
        parse_paste(&out).map_err(fail)?;
        Ok(out)
    }
}

#[wasm_bindgen]
pub struct CommentPlan {
    header: Vec<u8>,
    nonce: [u8; NONCE_LEN],
    record: Zeroizing<Vec<u8>>,
}

#[wasm_bindgen]
pub fn comment_plan(
    paste: &EnvelopeView,
    text: String,
    nonce: &[u8],
) -> Result<CommentPlan, JsError> {
    paste.paste()?;
    let text = normalize_comment(&Zeroizing::new(text)).map_err(fail)?;
    let record = records::comment_record(&text).ok_or_else(|| fail(InputError::Comment))?;
    let header = CommentHeader {
        paste_envelope_id: paste.id,
        nonce: array::<NONCE_LEN>(nonce)?,
        body_len: u32::try_from(record.len()).map_err(|_| fail(InputError::Comment))?,
    }
    .encode()
    .to_vec();
    let decoded = CommentHeader::decode(&header).map_err(fail)?;
    Ok(CommentPlan {
        header,
        nonce: decoded.nonce,
        record,
    })
}

#[wasm_bindgen]
impl CommentPlan {
    pub fn header(&self) -> Vec<u8> {
        self.header.clone()
    }

    pub fn commit_message(&self) -> Vec<u8> {
        record_aad(Label::Commit, &self.header)
    }

    pub fn record(&self) -> Vec<u8> {
        self.record.to_vec()
    }

    pub fn nonce(&self) -> Vec<u8> {
        self.nonce.to_vec()
    }

    pub fn aad(&self) -> Vec<u8> {
        record_aad(Label::Comment, &self.header)
    }

    pub fn assemble(&self, commitment: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
        if commitment.len() != COMMIT_LEN || ciphertext.len() != self.record.len() + TAG_LEN {
            return Err(fail(Invalid::Field));
        }
        let mut out = Vec::with_capacity(COMMENT_FIXED_LEN + self.record.len());
        out.extend_from_slice(&self.header);
        push_field(&mut out, TAG_COMMIT, commitment);
        push_field(&mut out, TAG_TEXT, ciphertext);
        parse_comment(&out).map_err(fail)?;
        Ok(out)
    }
}

#[wasm_bindgen]
pub struct MetaView {
    content_len: u32,
    expires_at: u64,
    burn_after_read: bool,
    syntax: Zeroizing<String>,
}

#[wasm_bindgen]
impl MetaView {
    #[wasm_bindgen(getter)]
    pub fn content_len(&self) -> u32 {
        self.content_len
    }

    #[wasm_bindgen(getter)]
    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    #[wasm_bindgen(getter)]
    pub fn burn_after_read(&self) -> bool {
        self.burn_after_read
    }

    pub fn syntax(&self) -> String {
        self.syntax.to_string()
    }

    pub fn expired(&self, now: u64) -> bool {
        self.expires_at != 0 && now >= self.expires_at
    }
}

#[wasm_bindgen]
pub fn parse_meta(record: Vec<u8>, view: &EnvelopeView) -> Result<MetaView, JsError> {
    let record = Zeroizing::new(record);
    let header = view.paste()?.header;
    let meta = records::parse_meta_record(&record, header.body_len_usize())
        .ok_or_else(|| fail(Error::Decrypt))?;
    Ok(MetaView {
        content_len: meta.content_len,
        expires_at: meta.expires_at,
        burn_after_read: meta.burn_after_read,
        syntax: Zeroizing::new(meta.syntax),
    })
}

#[wasm_bindgen]
pub fn parse_title(record: Vec<u8>) -> Result<String, JsError> {
    let record = Zeroizing::new(record);
    records::parse_title_record(&record)
        .map(|title| title.to_string())
        .ok_or_else(|| fail(Error::Decrypt))
}

#[wasm_bindgen]
pub fn parse_body(body: Vec<u8>, content_len: u32) -> Result<String, JsError> {
    let body = Zeroizing::new(body);
    let len = usize::try_from(content_len).map_err(|_| fail(Error::Decrypt))?;
    records::parse_content_body(&body, len)
        .map(|text| text.to_string())
        .ok_or_else(|| fail(Error::Decrypt))
}

#[wasm_bindgen]
pub fn parse_comment_text(record: Vec<u8>) -> Result<String, JsError> {
    let record = Zeroizing::new(record);
    records::parse_comment_record(&record)
        .map(|text| text.to_string())
        .ok_or_else(|| fail(Error::Decrypt))
}

#[wasm_bindgen]
pub fn review_token(target: &EnvelopeView, keys: Vec<u8>) -> Result<String, JsError> {
    let keys = Zeroizing::new(keys);
    let expected = if target.kind == KIND_PASTE { 3 } else { 1 };
    if keys.len() != expected * KEY_LEN {
        return Err(fail(Error::Link));
    }
    let split: Vec<Zeroizing<[u8; KEY_LEN]>> = keys
        .chunks(KEY_LEN)
        .map(|chunk| array::<KEY_LEN>(chunk).map(Zeroizing::new))
        .collect::<Result<_, _>>()?;
    let refs: Vec<&[u8; KEY_LEN]> = split.iter().map(|k| &**k).collect();
    let token = ReviewToken::build(target.kind, &target.id, &refs);
    Ok(token.encode().to_string())
}

#[wasm_bindgen]
pub struct ReviewView {
    token: ReviewToken,
}

#[wasm_bindgen]
impl ReviewView {
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> u8 {
        self.token.kind()
    }

    pub fn target(&self) -> Vec<u8> {
        self.token.target().to_vec()
    }

    pub fn key(&self, index: u32) -> Result<Vec<u8>, JsError> {
        let count = if self.token.is_paste() { 3 } else { 1 };
        let index = usize::try_from(index).map_err(|_| fail(Error::Link))?;
        if index >= count {
            return Err(fail(Error::Link));
        }
        self.token.key(index).map(|key| key.to_vec()).map_err(fail)
    }
}

#[wasm_bindgen]
pub fn parse_review_token(text: String) -> Result<ReviewView, JsError> {
    let text = Zeroizing::new(text);
    ReviewToken::parse(&text)
        .map(|token| ReviewView { token })
        .map_err(fail)
}

fn user_bytes(user: &str) -> Result<[u8; account::USER_LEN], JsError> {
    account::parse_user(user).map_err(fail)
}

#[wasm_bindgen]
pub fn account_username(text: &str) -> Result<String, JsError> {
    account::fold_username(text).map_err(fail)
}

#[wasm_bindgen]
pub fn account_salt(username: &str) -> Result<Vec<u8>, JsError> {
    account::username_salt(username)
        .map(|salt| salt.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn account_label(name: &str) -> Result<Vec<u8>, JsError> {
    match name {
        "auth" | "vault" | "entry" | "salt" | "verifier" => Ok(account::label(name)),
        _ => Err(label_error()),
    }
}

#[wasm_bindgen]
pub fn account_master_key(username: &str, password: String) -> Result<Vec<u8>, JsError> {
    let password = Zeroizing::new(password);
    account::master_key(username, &password)
        .map(|key| key.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn account_proof(auth_key: &[u8]) -> Result<String, JsError> {
    let key = Zeroizing::new(array::<KEY_LEN>(auth_key)?);
    if encoding::is_zero(key.as_slice()) {
        return Err(fail(Invalid::Random));
    }
    Ok(encoding::encode_secret(key.as_slice()).to_string())
}

#[wasm_bindgen]
pub fn vault_wrap_aad(user: &str) -> Result<Vec<u8>, JsError> {
    Ok(account::vault_wrap_aad(&user_bytes(user)?).to_vec())
}

#[wasm_bindgen]
pub fn vault_wrap_assemble(nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
    if nonce.len() != NONCE_LEN || ciphertext.len() != KEY_LEN + TAG_LEN || encoding::is_zero(nonce)
    {
        return Err(fail(Invalid::Field));
    }
    let mut out = Vec::with_capacity(account::VAULT_WRAP_LEN);
    out.extend_from_slice(&account::VAULT_MAGIC);
    out.push(account::FORMAT_VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(ciphertext);
    Ok(out)
}

#[wasm_bindgen]
pub struct SealedParts {
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

#[wasm_bindgen]
impl SealedParts {
    pub fn nonce(&self) -> Vec<u8> {
        self.nonce.clone()
    }

    pub fn ciphertext(&self) -> Vec<u8> {
        self.ciphertext.clone()
    }
}

impl fmt::Debug for SealedParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealedParts(..)")
    }
}

#[wasm_bindgen]
pub fn vault_wrap_parts(wrap: &[u8]) -> Result<SealedParts, JsError> {
    if wrap.len() != account::VAULT_WRAP_LEN
        || wrap[..4] != account::VAULT_MAGIC
        || wrap[4] != account::FORMAT_VERSION
    {
        return Err(fail(Error::Decrypt));
    }
    Ok(SealedParts {
        nonce: wrap[5..5 + NONCE_LEN].to_vec(),
        ciphertext: wrap[5 + NONCE_LEN..].to_vec(),
    })
}

#[wasm_bindgen]
pub fn entry_info(root_id: &[u8]) -> Result<Vec<u8>, JsError> {
    Ok(account::entry_info(&array::<ID_LEN>(root_id)?))
}

#[wasm_bindgen]
pub fn entry_aad(user: &str, root_id: &[u8]) -> Result<Vec<u8>, JsError> {
    Ok(account::entry_aad(&user_bytes(user)?, &array::<ID_LEN>(root_id)?).to_vec())
}

#[wasm_bindgen]
pub fn entry_record(
    mode: u8,
    key: &[u8],
    argon: &[u8],
    anchor: &[u8],
    revision: u32,
    title_record: &[u8],
) -> Result<Vec<u8>, JsError> {
    let mode = Mode::from_byte(mode).ok_or_else(|| fail(Invalid::Mode))?;
    let key = (!key.is_empty())
        .then(|| array::<KEY_LEN>(key).map(Zeroizing::new))
        .transpose()?;
    let argon = (!argon.is_empty())
        .then(|| array::<KEY_LEN>(argon).map(Zeroizing::new))
        .transpose()?;
    let anchor = (!anchor.is_empty())
        .then(|| array::<{ crate::limits::ANCHOR_LEN }>(anchor))
        .transpose()?;
    let record = account::EntryRecord::new(
        mode,
        key.as_deref(),
        argon.as_deref(),
        anchor.as_ref(),
        revision,
        title_record,
    )
    .map_err(fail)?;
    Ok(record.to_bytes().to_vec())
}

#[wasm_bindgen]
pub struct EntryView {
    record: account::EntryRecord,
}

impl fmt::Debug for EntryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EntryView(..)")
    }
}

#[wasm_bindgen]
impl EntryView {
    #[wasm_bindgen(getter)]
    pub fn mode(&self) -> u8 {
        self.record.mode().byte()
    }

    #[wasm_bindgen(getter)]
    pub fn revision(&self) -> u32 {
        self.record.revision()
    }

    pub fn key(&self) -> Vec<u8> {
        self.record.key().map(|k| k.to_vec()).unwrap_or_default()
    }

    pub fn argon(&self) -> Vec<u8> {
        self.record.argon().map(|a| a.to_vec()).unwrap_or_default()
    }

    pub fn anchor(&self) -> Vec<u8> {
        self.record.anchor().map(|a| a.to_vec()).unwrap_or_default()
    }

    pub fn ikm(&self) -> Vec<u8> {
        self.record.ikm().to_vec()
    }

    pub fn title(&self) -> Result<String, JsError> {
        self.record
            .title()
            .map(|title| title.to_string())
            .ok_or_else(|| fail(Error::Decrypt))
    }

    pub fn title_record(&self) -> Vec<u8> {
        self.record.title_record().to_vec()
    }
}

#[wasm_bindgen]
pub fn parse_entry_record(record: Vec<u8>) -> Result<EntryView, JsError> {
    let record = Zeroizing::new(record);
    account::EntryRecord::parse(&record)
        .map(|record| EntryView { record })
        .map_err(fail)
}

#[wasm_bindgen]
pub fn entry_assemble(nonce: &[u8], ciphertext: &[u8]) -> Result<String, JsError> {
    if nonce.len() != NONCE_LEN
        || ciphertext.len() != account::ENTRY_RECORD_LEN + TAG_LEN
        || encoding::is_zero(nonce)
    {
        return Err(fail(Invalid::Field));
    }
    let mut out = Vec::with_capacity(account::ENTRY_LEN);
    out.extend_from_slice(&account::ENTRY_MAGIC);
    out.push(account::FORMAT_VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(ciphertext);
    account::armor_entry(&out).map_err(fail)
}

#[wasm_bindgen]
pub fn entry_parts(armored: &str) -> Result<SealedParts, JsError> {
    let entry = account::dearmor_entry(armored).map_err(|_| fail(Error::Decrypt))?;
    if entry[..4] != account::ENTRY_MAGIC || entry[4] != account::FORMAT_VERSION {
        return Err(fail(Error::Decrypt));
    }
    Ok(SealedParts {
        nonce: entry[5..5 + NONCE_LEN].to_vec(),
        ciphertext: entry[5 + NONCE_LEN..].to_vec(),
    })
}
