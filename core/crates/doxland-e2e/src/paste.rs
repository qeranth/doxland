use core::fmt;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use zeroize::{Zeroize, Zeroizing};

use crate::encoding::is_zero;
use crate::error::{Error, InputError, Invalid};
use crate::format::{
    Id, Label, PasteEnvelope, PasteHeader, chunk_aad, chunk_nonce, encode_context, header_digest,
    meta_nonce, parse_paste, push_field, record_aad, title_nonce,
};
use crate::kdf::{ArgonParams, MasterKey, Mode, Passphrase, argon2id, ct_eq, hkdf, hmac};
use crate::limits::{
    ANCHOR_LEN, CHUNK_LEN, CONTEXT_LEN, EXPIRES_AT_MAX, KEY_LEN, NONCE_LEN, NONCE_PREFIX_LEN,
    PASSPHRASE_ONLY_MIN_CHARS, PASTE_FIXED_LEN, SALT_LEN, TAG_BODY, TAG_COMMIT, TAG_LEN, TAG_META,
    TAG_TITLE,
};
use crate::padme::{body_ciphertext_len, body_len, chunk_count};
use crate::records::{
    Meta, content_body, meta_record, parse_content_body, parse_meta_record, parse_title_record,
    title_record,
};
use crate::text::{is_valid_content, is_valid_syntax, normalize_title};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteInput<'a> {
    pub content: &'a str,
    pub title: &'a str,
    pub syntax: &'a str,
    pub expires_at: u64,
    pub burn_after_read: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeRandom {
    pub envelope_salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

#[derive(Debug, Clone, Copy)]
pub enum Protection<'a> {
    Key(&'a MasterKey),
    KeyPassphrase(&'a MasterKey, &'a Passphrase, ArgonParams),
    Passphrase(&'a Passphrase, ArgonParams),
}

#[derive(Debug, Clone, Copy)]
pub enum Secret<'a> {
    Key(&'a MasterKey),
    KeyPassphrase(&'a MasterKey, &'a Passphrase),
    Passphrase(&'a Passphrase, [u8; ANCHOR_LEN]),
}

pub struct OpenedPaste {
    pub id: Id,
    pub revision: u32,
    pub parent: Id,
    pub title: Zeroizing<String>,
    pub syntax: Zeroizing<String>,
    pub expires_at: u64,
    pub burn_after_read: bool,
    pub content: Zeroizing<String>,
}

impl fmt::Debug for OpenedPaste {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedPaste")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ReadKeys {
    pub title: Zeroizing<[u8; KEY_LEN]>,
    pub meta: Zeroizing<[u8; KEY_LEN]>,
    pub content: Zeroizing<[u8; KEY_LEN]>,
}

pub(crate) struct EnvelopeKeys {
    pub commit: Zeroizing<[u8; KEY_LEN]>,
    pub read: ReadKeys,
}

pub struct PasteKey {
    ikm: Zeroizing<Vec<u8>>,
    mode: Mode,
    argon: Option<ArgonParams>,
    paste_salt: [u8; SALT_LEN],
}

impl fmt::Debug for PasteKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteKey")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

fn build_ikm(key: Option<&MasterKey>, stretched: Option<&[u8; KEY_LEN]>) -> Zeroizing<Vec<u8>> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(2 * KEY_LEN));
    if let Some(key) = key {
        ikm.extend_from_slice(key.bytes());
    }
    if let Some(stretched) = stretched {
        ikm.extend_from_slice(stretched);
    }
    ikm
}

impl PasteKey {
    pub fn create(protection: &Protection<'_>, paste_salt: [u8; SALT_LEN]) -> Result<Self, Error> {
        if is_zero(&paste_salt) {
            return Err(Invalid::Random.into());
        }
        let (mode, argon, ikm) = match *protection {
            Protection::Key(key) => (Mode::Key, None, build_ikm(Some(key), None)),
            Protection::KeyPassphrase(key, passphrase, params) => {
                if !params.allowed(Mode::KeyPassphrase) {
                    return Err(InputError::Params.into());
                }
                let stretched = argon2id(passphrase.bytes(), &paste_salt, params)?;
                (
                    Mode::KeyPassphrase,
                    Some(params),
                    build_ikm(Some(key), Some(&stretched)),
                )
            }
            Protection::Passphrase(passphrase, params) => {
                if passphrase.chars() < PASSPHRASE_ONLY_MIN_CHARS {
                    return Err(InputError::PassphraseShort.into());
                }
                if !params.allowed(Mode::Passphrase) {
                    return Err(InputError::Params.into());
                }
                let stretched = argon2id(passphrase.bytes(), &paste_salt, params)?;
                (
                    Mode::Passphrase,
                    Some(params),
                    build_ikm(None, Some(&stretched)),
                )
            }
        };
        Ok(Self {
            ikm,
            mode,
            argon,
            paste_salt,
        })
    }

    pub fn derive(header: &PasteHeader, secret: &Secret<'_>) -> Result<Self, Error> {
        let ikm = match (header.mode, *secret, header.argon) {
            (Mode::Key, Secret::Key(key) | Secret::KeyPassphrase(key, _), None) => {
                build_ikm(Some(key), None)
            }
            (Mode::KeyPassphrase, Secret::KeyPassphrase(key, passphrase), Some(params)) => {
                let stretched = argon2id(passphrase.bytes(), &header.paste_salt, params)?;
                build_ikm(Some(key), Some(&stretched))
            }
            (Mode::KeyPassphrase, Secret::Key(_), _) => return Err(Error::PassphraseRequired),
            (Mode::Passphrase, Secret::Passphrase(passphrase, anchor), Some(params)) => {
                if anchor != header.anchor() {
                    return Err(Error::Decrypt);
                }
                let stretched = argon2id(passphrase.bytes(), &header.paste_salt, params)?;
                build_ikm(None, Some(&stretched))
            }
            _ => return Err(Error::Decrypt),
        };
        Ok(Self {
            ikm,
            mode: header.mode,
            argon: header.argon,
            paste_salt: header.paste_salt,
        })
    }

    pub const fn mode(&self) -> Mode {
        self.mode
    }

    #[cfg(feature = "vectors")]
    pub(crate) fn ikm(&self) -> &[u8] {
        &self.ikm
    }

    pub fn context(&self) -> [u8; CONTEXT_LEN] {
        encode_context(self.mode, self.argon, &self.paste_salt)
    }

    pub fn anchor(&self) -> [u8; ANCHOR_LEN] {
        let mut anchor = [0u8; ANCHOR_LEN];
        anchor.copy_from_slice(&self.paste_salt[..ANCHOR_LEN]);
        anchor
    }

    pub(crate) fn subkey(
        &self,
        label: Label,
        context: &[u8],
    ) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
        hkdf(&self.ikm, &self.paste_salt, label, context)
    }

    pub(crate) fn envelope_keys(&self, header: &[u8]) -> Result<EnvelopeKeys, Error> {
        let digest = header_digest(header);
        Ok(EnvelopeKeys {
            commit: self.subkey(Label::Commit, &digest)?,
            read: ReadKeys {
                title: self.subkey(Label::Title, &digest)?,
                meta: self.subkey(Label::Meta, &digest)?,
                content: self.subkey(Label::Content, &digest)?,
            },
        })
    }

    pub(crate) fn authenticate(&self, envelope: &PasteEnvelope<'_>) -> Result<EnvelopeKeys, Error> {
        if envelope.header.context() != self.context() {
            return Err(Error::Decrypt);
        }
        let keys = self.envelope_keys(envelope.header_bytes())?;
        let expected = hmac(
            &keys.commit,
            &[Label::Commit.tag(), envelope.header_bytes()],
        )?;
        if ct_eq(&expected, envelope.commitment()) {
            Ok(keys)
        } else {
            Err(Error::Decrypt)
        }
    }

    pub fn seal(
        &self,
        input: &PasteInput<'_>,
        previous: Option<&[u8]>,
        random: &EnvelopeRandom,
    ) -> Result<Vec<u8>, Error> {
        let title = normalize_title(input.title)?;
        if !is_valid_content(input.content) {
            return Err(InputError::Content.into());
        }
        if !is_valid_syntax(input.syntax.as_bytes()) {
            return Err(InputError::Syntax.into());
        }
        if input.expires_at > EXPIRES_AT_MAX {
            return Err(InputError::Expiry.into());
        }
        let (revision, parent) = match previous {
            None => (0, [0u8; 32]),
            Some(bytes) => {
                let prev = parse_paste(bytes)?;
                self.authenticate(&prev)?;
                let next = prev.header.revision.checked_add(1).ok_or(Error::History)?;
                (next, prev.id())
            }
        };
        let content_len =
            u32::try_from(input.content.len()).map_err(|_| Error::Input(InputError::Content))?;
        let padded = u32::try_from(body_len(input.content.len()))
            .map_err(|_| Error::Input(InputError::Content))?;
        let header = PasteHeader {
            mode: self.mode,
            argon: self.argon,
            paste_salt: self.paste_salt,
            revision,
            parent,
            envelope_salt: random.envelope_salt,
            nonce_prefix: random.nonce_prefix,
            body_len: padded,
        };
        let title_plain = title_record(&title).ok_or(Error::Input(InputError::Title))?;
        let meta_plain = meta_record(&Meta {
            content_len,
            expires_at: input.expires_at,
            burn_after_read: input.burn_after_read,
            syntax: input.syntax.to_owned(),
        })
        .ok_or(Error::Input(InputError::Syntax))?;
        let body = content_body(input.content).ok_or(Error::Input(InputError::Content))?;
        self.seal_records(&header, &title_plain, &meta_plain, &body)
    }

    pub(crate) fn seal_records(
        &self,
        header: &PasteHeader,
        title: &[u8],
        meta: &[u8],
        body: &[u8],
    ) -> Result<Vec<u8>, Error> {
        if is_zero(&header.envelope_salt) || is_zero(&header.nonce_prefix) {
            return Err(Invalid::Random.into());
        }
        let header_bytes = header.encode();
        let keys = self.envelope_keys(&header_bytes)?;
        let commit = hmac(&keys.commit, &[Label::Commit.tag(), &header_bytes])?;
        let title_ct = seal_record(
            &keys.read.title,
            &title_nonce(header.nonce_prefix),
            &record_aad(Label::Title, &header_bytes),
            title,
        )?;
        let meta_ct = seal_record(
            &keys.read.meta,
            &meta_nonce(header.nonce_prefix),
            &record_aad(Label::Meta, &header_bytes),
            meta,
        )?;
        let body_ct = seal_body(&keys.read.content, &header_bytes, header.nonce_prefix, body)?;
        let mut out = Vec::with_capacity(PASTE_FIXED_LEN + body_ct.len());
        out.extend_from_slice(&header_bytes);
        push_field(&mut out, TAG_COMMIT, &commit);
        push_field(&mut out, TAG_TITLE, &title_ct);
        push_field(&mut out, TAG_META, &meta_ct);
        push_field(&mut out, TAG_BODY, &body_ct);
        parse_paste(&out)?;
        Ok(out)
    }

    pub fn open(&self, envelope: &[u8], now: u64) -> Result<OpenedPaste, Error> {
        let parsed = parse_paste(envelope)?;
        let keys = self.authenticate(&parsed)?;
        let opened = open_with(&parsed, &keys.read)?;
        if opened.expires_at != 0 && now >= opened.expires_at {
            return Err(Error::Expired);
        }
        Ok(opened)
    }

    pub fn verify_history(&self, revisions: &[Option<&[u8]>]) -> Result<Vec<Option<Id>>, Error> {
        if !matches!(revisions.last(), Some(Some(_))) {
            return Err(Error::History);
        }
        let mut ids: Vec<Option<Id>> = Vec::with_capacity(revisions.len());
        let mut previous: Option<Id> = None;
        for (index, revision) in revisions.iter().enumerate() {
            let Some(bytes) = revision else {
                ids.push(None);
                previous = None;
                continue;
            };
            let envelope = parse_paste(bytes)?;
            self.authenticate(&envelope)?;
            let position = u32::try_from(index).map_err(|_| Error::History)?;
            let linked = envelope.header.revision == position
                && previous.is_none_or(|id| id == envelope.header.parent);
            if !linked {
                return Err(Error::History);
            }
            if index > 0 && ids[index - 1].is_none() {
                ids[index - 1] = Some(envelope.header.parent);
            }
            let id = envelope.id();
            ids.push(Some(id));
            previous = Some(id);
        }
        Ok(ids)
    }
}

pub(crate) fn open_with(
    envelope: &PasteEnvelope<'_>,
    keys: &ReadKeys,
) -> Result<OpenedPaste, Error> {
    let header = envelope.header_bytes();
    let prefix = envelope.header.nonce_prefix;
    let meta_plain = open_record(
        &keys.meta,
        &meta_nonce(prefix),
        &record_aad(Label::Meta, header),
        envelope.meta_ciphertext(),
    )?;
    let meta =
        parse_meta_record(&meta_plain, envelope.header.body_len_usize()).ok_or(Error::Decrypt)?;
    let title_plain = open_record(
        &keys.title,
        &title_nonce(prefix),
        &record_aad(Label::Title, header),
        envelope.title_ciphertext(),
    )?;
    let title = parse_title_record(&title_plain).ok_or(Error::Decrypt)?;
    let body = open_body(
        &keys.content,
        header,
        prefix,
        envelope.body_ciphertext(),
        envelope.header.body_len_usize(),
    )?;
    let content_len = usize::try_from(meta.content_len).map_err(|_| Error::Decrypt)?;
    let content = parse_content_body(&body, content_len).ok_or(Error::Decrypt)?;
    Ok(OpenedPaste {
        id: envelope.id(),
        revision: envelope.header.revision,
        parent: envelope.header.parent,
        title,
        syntax: Zeroizing::new(meta.syntax),
        expires_at: meta.expires_at,
        burn_after_read: meta.burn_after_read,
        content,
    })
}

fn cipher(key: &[u8; KEY_LEN]) -> Aes256Gcm {
    Aes256Gcm::new(key.into())
}

pub(crate) fn seal_record(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(plaintext.len() + TAG_LEN);
    out.extend_from_slice(plaintext);
    let Ok(tag) = cipher(key).encrypt_inout_detached(nonce.into(), aad, out.as_mut_slice().into())
    else {
        out.zeroize();
        return Err(Error::Decrypt);
    };
    out.extend_from_slice(&tag);
    Ok(out)
}

pub(crate) fn open_record(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let split = ciphertext
        .len()
        .checked_sub(TAG_LEN)
        .ok_or(Error::Decrypt)?;
    let (sealed, tag) = ciphertext.split_at(split);
    let mut out = Zeroizing::new(sealed.to_vec());
    cipher(key)
        .decrypt_inout_detached(
            nonce.into(),
            aad,
            out.as_mut_slice().into(),
            tag.try_into().map_err(|_| Error::Decrypt)?,
        )
        .map_err(|_| Error::Decrypt)?;
    Ok(out)
}

fn chunk_index(index: usize) -> Result<u32, Error> {
    u32::try_from(index).map_err(|_| Error::Decrypt)
}

fn seal_body(
    key: &[u8; KEY_LEN],
    header: &[u8],
    prefix: [u8; NONCE_PREFIX_LEN],
    body: &[u8],
) -> Result<Vec<u8>, Error> {
    let chunks = chunk_count(body.len());
    let cipher = cipher(key);
    let mut out = Vec::with_capacity(body_ciphertext_len(body.len()));
    for (index, chunk) in body.chunks(CHUNK_LEN).enumerate() {
        let position = chunk_index(index)?;
        let nonce = chunk_nonce(prefix, position, index + 1 == chunks);
        let start = out.len();
        out.extend_from_slice(chunk);
        let Ok(tag) = cipher.encrypt_inout_detached(
            (&nonce).into(),
            &chunk_aad(header, position),
            (&mut out[start..]).into(),
        ) else {
            out.zeroize();
            return Err(Error::Decrypt);
        };
        out.extend_from_slice(&tag);
    }
    Ok(out)
}

fn open_body(
    key: &[u8; KEY_LEN],
    header: &[u8],
    prefix: [u8; NONCE_PREFIX_LEN],
    ciphertext: &[u8],
    body_len: usize,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    if ciphertext.len() != body_ciphertext_len(body_len) {
        return Err(Error::Decrypt);
    }
    let chunks = chunk_count(body_len);
    let cipher = cipher(key);
    let mut out = Zeroizing::new(Vec::with_capacity(body_len));
    let mut offset = 0;
    for index in 0..chunks {
        let plain_len = CHUNK_LEN.min(body_len - index * CHUNK_LEN);
        let piece = ciphertext
            .get(offset..offset + plain_len + TAG_LEN)
            .ok_or(Error::Decrypt)?;
        offset += plain_len + TAG_LEN;
        let (sealed, tag) = piece.split_at(plain_len);
        let position = chunk_index(index)?;
        let nonce = chunk_nonce(prefix, position, index + 1 == chunks);
        let start = out.len();
        out.extend_from_slice(sealed);
        cipher
            .decrypt_inout_detached(
                (&nonce).into(),
                &chunk_aad(header, position),
                (&mut out[start..]).into(),
                tag.try_into().map_err(|_| Error::Decrypt)?,
            )
            .map_err(|_| Error::Decrypt)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{CONTENT_MAX_BYTES, PASTE_HEADER_LEN};

    const NOW: u64 = 1_800_000_000;

    fn key(byte: u8) -> MasterKey {
        MasterKey::new(Zeroizing::new([byte; 32]))
    }

    fn random(byte: u8) -> EnvelopeRandom {
        EnvelopeRandom {
            envelope_salt: [byte; 32],
            nonce_prefix: [byte; 7],
        }
    }

    fn input(content: &str) -> PasteInput<'_> {
        PasteInput {
            content,
            title: "notes",
            syntax: "text",
            expires_at: 0,
            burn_after_read: false,
        }
    }

    fn sealed(content: &str) -> (PasteKey, Vec<u8>) {
        let master = key(1);
        let paste = PasteKey::create(&Protection::Key(&master), [2; 32]);
        assert!(paste.is_ok());
        let Ok(paste) = paste else { unreachable!() };
        let envelope = paste.seal(&input(content), None, &random(3));
        assert!(envelope.is_ok());
        (paste, envelope.unwrap_or_default())
    }

    #[test]
    fn key_mode_round_trip() {
        let (paste, envelope) = sealed("hello\nworld");
        let opened = paste.open(&envelope, NOW);
        assert!(opened.is_ok());
        let Ok(opened) = opened else { unreachable!() };
        assert_eq!(opened.content.as_str(), "hello\nworld");
        assert_eq!(opened.title.as_str(), "notes");
        assert_eq!(opened.syntax.as_str(), "text");
        assert_eq!(opened.revision, 0);
        assert_eq!(envelope.len(), PASTE_FIXED_LEN + 4096 + 16);
    }

    #[test]
    fn derive_from_the_link_matches_create() {
        let (_, envelope) = sealed("abc");
        let parsed = parse_paste(&envelope);
        assert!(parsed.is_ok());
        let Ok(parsed) = parsed else { unreachable!() };
        let master = key(1);
        let derived = PasteKey::derive(&parsed.header, &Secret::Key(&master));
        assert!(derived.is_ok_and(|k| k.open(&envelope, NOW).is_ok()));
        let wrong = key(9);
        let derived = PasteKey::derive(&parsed.header, &Secret::Key(&wrong));
        assert!(matches!(
            derived.map(|k| k.open(&envelope, NOW).err()),
            Ok(Some(Error::Decrypt))
        ));
        let Ok(ignored) = Passphrase::new("not needed for a key paste") else {
            unreachable!()
        };
        let derived = PasteKey::derive(&parsed.header, &Secret::KeyPassphrase(&master, &ignored));
        assert!(derived.is_ok_and(|k| k.open(&envelope, NOW).is_ok()));
        let anchor = parsed.header.anchor();
        assert_eq!(
            PasteKey::derive(&parsed.header, &Secret::Passphrase(&ignored, anchor)).err(),
            Some(Error::Decrypt)
        );
    }

    #[test]
    fn every_bit_of_the_envelope_is_protected() {
        let (paste, envelope) = sealed("x");
        for index in 0..envelope.len() {
            for bit in [0u8, 7] {
                let mut flipped = envelope.clone();
                flipped[index] ^= 1 << bit;
                assert!(paste.open(&flipped, NOW).is_err(), "byte {index} bit {bit}");
            }
        }
    }

    #[test]
    fn header_changes_fail_before_any_decryption() {
        let (paste, envelope) = sealed("x");
        let mut changed = envelope.clone();
        changed[PASTE_HEADER_LEN - 5] ^= 1;
        assert_eq!(paste.open(&changed, NOW).err(), Some(Error::Decrypt));
    }

    #[test]
    fn chunks_cannot_be_swapped_truncated_or_extended() {
        let content = "a".repeat(CHUNK_LEN * 2);
        let (paste, envelope) = sealed(&content);
        assert!(paste.open(&envelope, NOW).is_ok());
        let body_start = PASTE_FIXED_LEN;
        let chunk = CHUNK_LEN + TAG_LEN;
        let mut swapped = envelope.clone();
        let (first, second) = swapped[body_start..].split_at_mut(chunk);
        first.swap_with_slice(&mut second[..chunk]);
        assert!(paste.open(&swapped, NOW).is_err());
        assert!(paste.open(&envelope[..envelope.len() - 1], NOW).is_err());
        let mut longer = envelope.clone();
        longer.push(0);
        assert!(paste.open(&longer, NOW).is_err());
    }

    #[test]
    fn passphrase_modes() {
        let master = key(4);
        let pass = Passphrase::new("correct horse");
        assert!(pass.is_ok());
        let Ok(pass) = pass else { unreachable!() };
        let params = ArgonParams::new(Mode::KeyPassphrase, 32_768, 2);
        assert!(params.is_ok());
        let Ok(params) = params else { unreachable!() };
        let created = PasteKey::create(&Protection::KeyPassphrase(&master, &pass, params), [5; 32]);
        let Ok(created) = created else { unreachable!() };
        let envelope = created.seal(&input("two factors"), None, &random(6));
        let Ok(envelope) = envelope else {
            unreachable!()
        };
        let Ok(parsed) = parse_paste(&envelope) else {
            unreachable!()
        };
        assert_eq!(
            PasteKey::derive(&parsed.header, &Secret::Key(&master)).err(),
            Some(Error::PassphraseRequired)
        );
        let Ok(wrong) = Passphrase::new("correct horsf") else {
            unreachable!()
        };
        let failure = PasteKey::derive(&parsed.header, &Secret::KeyPassphrase(&master, &wrong))
            .and_then(|k| k.open(&envelope, NOW));
        assert_eq!(failure.err(), Some(Error::Decrypt));
        let wrong_key = key(5);
        let failure = PasteKey::derive(&parsed.header, &Secret::KeyPassphrase(&wrong_key, &pass))
            .and_then(|k| k.open(&envelope, NOW));
        assert_eq!(failure.err(), Some(Error::Decrypt));
        let success = PasteKey::derive(&parsed.header, &Secret::KeyPassphrase(&master, &pass))
            .and_then(|k| k.open(&envelope, NOW));
        assert_eq!(
            success.map(|o| o.content.to_string()),
            Ok("two factors".to_owned())
        );
    }

    #[test]
    fn passphrase_only_mode_needs_the_anchor_and_a_long_passphrase() {
        let Ok(short) = Passphrase::new("short pass") else {
            unreachable!()
        };
        let Ok(params) = ArgonParams::new(Mode::Passphrase, 131_072, 3) else {
            unreachable!()
        };
        assert_eq!(
            PasteKey::create(&Protection::Passphrase(&short, params), [7; 32]).err(),
            Some(Error::Input(InputError::PassphraseShort))
        );
        let Ok(weak) = ArgonParams::new(Mode::KeyPassphrase, 65_536, 3) else {
            unreachable!()
        };
        let Ok(pass) = Passphrase::new("a long enough passphrase") else {
            unreachable!()
        };
        assert_eq!(
            PasteKey::create(&Protection::Passphrase(&pass, weak), [7; 32]).err(),
            Some(Error::Input(InputError::Params))
        );
        let Ok(created) = PasteKey::create(&Protection::Passphrase(&pass, params), [7; 32]) else {
            unreachable!()
        };
        let Ok(envelope) = created.seal(&input("only words"), None, &random(8)) else {
            unreachable!()
        };
        let Ok(parsed) = parse_paste(&envelope) else {
            unreachable!()
        };
        let mut other_anchor = created.anchor();
        other_anchor[0] ^= 1;
        assert_eq!(
            PasteKey::derive(&parsed.header, &Secret::Passphrase(&pass, other_anchor)).err(),
            Some(Error::Decrypt)
        );
        let master = key(1);
        assert_eq!(
            PasteKey::derive(&parsed.header, &Secret::Key(&master)).err(),
            Some(Error::Decrypt)
        );
        let opened = PasteKey::derive(&parsed.header, &Secret::Passphrase(&pass, created.anchor()))
            .and_then(|k| k.open(&envelope, NOW));
        assert_eq!(
            opened.map(|o| o.content.to_string()),
            Ok("only words".to_owned())
        );
    }

    #[test]
    fn revisions_form_a_verified_chain() {
        let (paste, first) = sealed("v0");
        let Ok(second) = paste.seal(&input("v1"), Some(&first), &random(4)) else {
            unreachable!()
        };
        let Ok(third) = paste.seal(&input("v2"), Some(&second), &random(5)) else {
            unreachable!()
        };
        let ids = paste.verify_history(&[Some(&first), Some(&second), Some(&third)]);
        assert!(ids.is_ok());
        let ids = ids.unwrap_or_default();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[1], Some(envelope_id_of(&second)));
        assert_eq!(
            paste.open(&third, NOW).map(|o| (o.revision, o.parent)),
            Ok((2, envelope_id_of(&second)))
        );
        let gap = paste.verify_history(&[Some(&first), None, Some(&third)]);
        assert_eq!(gap.map(|ids| ids[1]), Ok(Some(envelope_id_of(&second))));
        let root_removed = paste.verify_history(&[None, Some(&second), Some(&third)]);
        assert_eq!(
            root_removed.map(|ids| ids[0]),
            Ok(Some(envelope_id_of(&first)))
        );
        assert_eq!(
            paste.verify_history(&[Some(&first), Some(&third)]),
            Err(Error::History)
        );
        assert_eq!(
            paste.verify_history(&[Some(&second), Some(&first)]),
            Err(Error::History)
        );
        assert_eq!(paste.verify_history(&[Some(&second)]), Err(Error::History));
        assert_eq!(
            paste.verify_history(&[Some(&first), None, Some(&second)]),
            Err(Error::History)
        );
        assert_eq!(
            paste.verify_history(&[Some(&first), None]),
            Err(Error::History)
        );
        assert_eq!(paste.verify_history(&[]), Err(Error::History));
        let (other, foreign) = sealed("other");
        assert!(other.verify_history(&[Some(&foreign)]).is_ok());
        let Ok(other_key) = PasteKey::create(&Protection::Key(&key(8)), [9; 32]) else {
            unreachable!()
        };
        assert_eq!(
            other_key.seal(&input("x"), Some(&first), &random(6)).err(),
            Some(Error::Decrypt)
        );
    }

    fn envelope_id_of(bytes: &[u8]) -> Id {
        crate::format::envelope_id(bytes)
    }

    #[test]
    fn expiry_hint_is_enforced_after_authentication() {
        let master = key(1);
        let Ok(paste) = PasteKey::create(&Protection::Key(&master), [2; 32]) else {
            unreachable!()
        };
        let mut timed = input("soon gone");
        timed.expires_at = NOW;
        let Ok(envelope) = paste.seal(&timed, None, &random(3)) else {
            unreachable!()
        };
        assert!(paste.open(&envelope, NOW - 1).is_ok());
        assert_eq!(paste.open(&envelope, NOW).err(), Some(Error::Expired));
    }

    #[test]
    fn inputs_are_validated() {
        let (paste, _) = sealed("x");
        let mut bad = input("a\0b");
        assert_eq!(
            paste.seal(&bad, None, &random(3)).err(),
            Some(Error::Input(InputError::Content))
        );
        bad = input("ok");
        bad.syntax = "Rust";
        assert_eq!(
            paste.seal(&bad, None, &random(3)).err(),
            Some(Error::Input(InputError::Syntax))
        );
        bad = input("ok");
        bad.expires_at = EXPIRES_AT_MAX + 1;
        assert_eq!(
            paste.seal(&bad, None, &random(3)).err(),
            Some(Error::Input(InputError::Expiry))
        );
        let title = "t".repeat(121);
        bad = input("ok");
        bad.title = &title;
        assert_eq!(
            paste.seal(&bad, None, &random(3)).err(),
            Some(Error::Input(InputError::Title))
        );
        let big = "a".repeat(CONTENT_MAX_BYTES + 1);
        assert_eq!(
            paste.seal(&input(&big), None, &random(3)).err(),
            Some(Error::Input(InputError::Content))
        );
        assert_eq!(
            paste.seal(&input("ok"), None, &random(0)).err(),
            Some(Error::Invalid(Invalid::Random))
        );
        assert!(PasteKey::create(&Protection::Key(&key(1)), [0; 32]).is_err());
    }

    #[test]
    fn maximum_size_round_trip() {
        let content = "\u{00E9}".repeat(CONTENT_MAX_BYTES / 2);
        let (paste, envelope) = sealed(&content);
        assert_eq!(envelope.len(), crate::limits::PASTE_ENVELOPE_MAX);
        assert_eq!(
            paste.open(&envelope, NOW).map(|o| o.content.len()),
            Ok(CONTENT_MAX_BYTES)
        );
    }
}
