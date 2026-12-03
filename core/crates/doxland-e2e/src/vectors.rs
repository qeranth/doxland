#![allow(clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::encoding::{armor, encode};
use crate::error::{Error, Invalid};
use crate::format::{
    Label, PasteHeader, chunk_nonce, envelope_id, header_digest, meta_nonce, parse_paste,
    title_nonce,
};
use crate::fragment::{key_fragment, passphrase_fragment};
use crate::kdf::{ArgonParams, MasterKey, Mode, Passphrase, argon2id};
use crate::limits::{
    ARGON_COST_MAX, ARGON_M_MAX_KIB, ARGON_M_MIN_KIB, ARGON_M_STEP_KIB, ARGON_T_MAX, ARGON_T_MIN,
    BODY_MIN_LEN, CHUNK_LEN, COMMENT_BODY_MAX_LEN, COMMENT_BODY_MIN_LEN, COMMENT_HEADER_LEN,
    CONTENT_MAX_BYTES, KEY_PASSPHRASE_DEFAULT, PASSPHRASE_ONLY_DEFAULT, PASSPHRASE_ONLY_M_MIN_KIB,
    PASSPHRASE_ONLY_MIN_CHARS, PASSPHRASE_ONLY_T_MIN, PASTE_ENVELOPE_MAX, PASTE_FIXED_LEN,
    PASTE_HEADER_LEN, TAG_LEN,
};
use crate::padme::{body_len, chunk_count, comment_body_len, padme};
use crate::paste::{EnvelopeRandom, PasteInput, PasteKey, Protection};
use crate::records::{Meta, comment_record, content_body, meta_record, title_record};
use crate::text::normalize_title;

mod adversarial;
mod photos;

pub const NOW: u64 = 1_800_000_000;
const INLINE_ARMOR_MAX: usize = 140_000;
const PATTERN: &str = "doxland e2e v2 vector line 0123456789\n";

fn synth(name: &str, field: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 32);
    let mut counter = 0u32;
    while out.len() < len {
        let mut hasher = Sha256::new();
        hasher.update(b"doxland-e2e-v2 vectors\0");
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(field.as_bytes());
        hasher.update([0]);
        hasher.update(counter.to_be_bytes());
        out.extend_from_slice(&hasher.finalize());
        counter += 1;
    }
    out.truncate(len);
    out
}

fn synth_array<const N: usize>(name: &str, field: &str) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&synth(name, field, N));
    out
}

fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn pattern(len: usize) -> String {
    PATTERN.repeat(len / PATTERN.len() + 1)[..len].to_owned()
}

#[derive(Clone)]
enum Content {
    Inline(String),
    Pattern(usize),
}

impl Content {
    fn text(&self) -> String {
        match self {
            Self::Inline(text) => text.clone(),
            Self::Pattern(len) => pattern(*len),
        }
    }

    fn describe(&self) -> Value {
        match self {
            Self::Inline(text) => json!({ "content": text }),
            Self::Pattern(len) => json!({ "content_pattern": { "repeat": PATTERN, "bytes": len } }),
        }
    }
}

#[derive(Clone)]
struct Case {
    name: &'static str,
    mode: Mode,
    argon: Option<(u32, u32)>,
    passphrase: Option<&'static str>,
    material: &'static str,
    title: &'static str,
    syntax: &'static str,
    expires_at: u64,
    burn_after_read: bool,
    content: Content,
    previous: Option<&'static str>,
}

struct Built {
    case: Case,
    key: Option<MasterKey>,
    paste: PasteKey,
    envelope: Vec<u8>,
    fragment: String,
}

fn base(name: &'static str, content: Content) -> Case {
    Case {
        name,
        mode: Mode::Key,
        argon: None,
        passphrase: None,
        material: name,
        title: "",
        syntax: "text",
        expires_at: 0,
        burn_after_read: false,
        content,
        previous: None,
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Key => "key",
        Mode::KeyPassphrase => "key_passphrase",
        Mode::Passphrase => "passphrase",
    }
}

fn cases() -> Vec<Case> {
    let unicode = "Merhaba d\u{fc}nya \u{15f}\u{11f}\u{131}\n\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}, \u{43c}\u{438}\u{440}\n\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}\n\u{4f60}\u{597d}\u{ff0c}\u{4e16}\u{754c}\n\u{1f642} e\u{301} \u{202e}rtl\u{202c}\n";
    let mut list = vec![
        base("key_empty", Content::Inline(String::new())),
        base("key_one_byte", Content::Inline("a".to_owned())),
        Case {
            title: "  \u{202e}Cafe\u{301} notlar\u{131}  ",
            syntax: "markdown",
            ..base("key_unicode", Content::Inline(unicode.to_owned()))
        },
        base("key_body_min", Content::Pattern(BODY_MIN_LEN)),
        base("key_body_min_plus_one", Content::Pattern(BODY_MIN_LEN + 1)),
        base("key_chunk_full", Content::Pattern(CHUNK_LEN)),
        base("key_chunk_two", Content::Pattern(CHUNK_LEN + 1)),
        base("key_chunk_two_full", Content::Pattern(2 * CHUNK_LEN)),
        base("key_max", Content::Pattern(CONTENT_MAX_BYTES)),
        Case {
            title: "\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}\u{15f}",
            syntax: "rust",
            expires_at: NOW + 3600,
            burn_after_read: true,
            ..base("key_metadata", Content::Inline("fn main() {}\n".to_owned()))
        },
        Case {
            mode: Mode::KeyPassphrase,
            argon: Some((ARGON_M_MIN_KIB, ARGON_T_MIN)),
            passphrase: Some("correct horse battery staple"),
            title: "two factors",
            ..base(
                "key_passphrase_min",
                Content::Inline("protected by a key and a passphrase\n".to_owned()),
            )
        },
        Case {
            mode: Mode::KeyPassphrase,
            argon: Some(KEY_PASSPHRASE_DEFAULT),
            passphrase: Some("U\u{308}ni\u{308}co\u{308}de\u{301} pa\u{308}ssphrase"),
            ..base(
                "key_passphrase_default",
                Content::Inline("default parameters\n".to_owned()),
            )
        },
        Case {
            mode: Mode::Passphrase,
            argon: Some((PASSPHRASE_ONLY_M_MIN_KIB, PASSPHRASE_ONLY_T_MIN)),
            passphrase: Some("a long passphrase for the vectors"),
            ..base(
                "passphrase_min",
                Content::Inline("passphrase only\n".to_owned()),
            )
        },
        Case {
            mode: Mode::Passphrase,
            argon: Some(PASSPHRASE_ONLY_DEFAULT),
            passphrase: Some("another long passphrase, default cost"),
            title: "words only",
            ..base(
                "passphrase_default",
                Content::Inline("passphrase only, default cost\n".to_owned()),
            )
        },
    ];
    list.push(Case {
        material: "key_unicode",
        previous: Some("key_unicode"),
        title: "Caf\u{e9} notlar\u{131}",
        syntax: "markdown",
        ..base(
            "key_revision_1",
            Content::Inline(format!("{unicode}second revision\n")),
        )
    });
    list.push(Case {
        material: "key_unicode",
        previous: Some("key_revision_1"),
        title: "Caf\u{e9} notlar\u{131}",
        syntax: "text",
        ..base(
            "key_revision_2",
            Content::Inline("third revision\n".to_owned()),
        )
    });
    list
}

fn build(case: &Case, built: &BTreeMap<&'static str, Built>) -> Result<Built, Error> {
    let material = case.material;
    let paste_salt = synth_array::<32>(material, "paste_salt");
    let random = EnvelopeRandom {
        envelope_salt: synth_array(case.name, "envelope_salt"),
        nonce_prefix: synth_array(case.name, "nonce_prefix"),
    };
    let key = case
        .mode
        .uses_key()
        .then(|| MasterKey::new(Zeroizing::new(synth_array(material, "master_key"))));
    let passphrase = case.passphrase.map(Passphrase::new).transpose()?;
    let params = case
        .argon
        .map(|(m, t)| ArgonParams::new(case.mode, m, t))
        .transpose()?;
    let protection = match (key.as_ref(), passphrase.as_ref(), params) {
        (Some(key), None, None) => Protection::Key(key),
        (Some(key), Some(pass), Some(params)) => Protection::KeyPassphrase(key, pass, params),
        (None, Some(pass), Some(params)) => Protection::Passphrase(pass, params),
        _ => return Err(Error::Decrypt),
    };
    let paste = PasteKey::create(&protection, paste_salt)?;
    let content = case.content.text();
    let input = PasteInput {
        content: &content,
        title: case.title,
        syntax: case.syntax,
        expires_at: case.expires_at,
        burn_after_read: case.burn_after_read,
    };
    let previous = case
        .previous
        .and_then(|name| built.get(name))
        .map(|b| b.envelope.as_slice());
    let envelope = paste.seal(&input, previous, &random)?;
    let fragment = match &key {
        Some(key) => key_fragment(key, None).to_string(),
        None => passphrase_fragment(&paste.anchor(), None),
    };
    Ok(Built {
        case: case.clone(),
        key,
        paste,
        envelope,
        fragment,
    })
}

fn describe(built: &Built, large: &mut BTreeMap<String, Value>) -> Result<Value, Error> {
    let case = &built.case;
    let parsed = parse_paste(&built.envelope)?;
    let header = parsed.header_bytes();
    let digest = header_digest(header);
    let keys = built.paste.envelope_keys(header)?;
    let comment_keys = built.paste.comment_keys()?;
    let content = case.content.text();
    let title = normalize_title(case.title)?;
    let meta = Meta {
        content_len: u32::try_from(content.len()).map_err(|_| Error::Decrypt)?,
        expires_at: case.expires_at,
        burn_after_read: case.burn_after_read,
        syntax: case.syntax.to_owned(),
    };
    let chunks = chunk_count(parsed.header.body_len_usize());
    let prefix = parsed.header.nonce_prefix;
    let last = u32::try_from(chunks - 1).map_err(|_| Error::Decrypt)?;
    let passphrase = case.passphrase.map(Passphrase::new).transpose()?;
    let stretched = match (&passphrase, parsed.header.argon) {
        (Some(pass), Some(params)) => Some(hex(argon2id(
            pass.bytes(),
            &parsed.header.paste_salt,
            params,
        )?
        .as_slice())),
        _ => None,
    };
    let armored = armor(&built.envelope);
    let mut out = json!({
        "name": case.name,
        "mode": mode_name(case.mode),
        "master_key": built.key.as_ref().map(|k| k.encode().to_string()),
        "passphrase": case.passphrase,
        "passphrase_nfc_hex": passphrase.as_ref().map(|p| hex(p.bytes())),
        "argon2id": parsed.header.argon.map(|p| json!({ "m_kib": p.m_kib(), "t": p.t(), "p": p.p() })),
        "paste_salt_hex": hex(&parsed.header.paste_salt),
        "envelope_salt_hex": hex(&parsed.header.envelope_salt),
        "nonce_prefix_hex": hex(&prefix),
        "revision": parsed.header.revision,
        "parent_hex": hex(&parsed.header.parent),
        "previous": case.previous,
        "fragment": built.fragment,
        "input": {
            "title": case.title,
            "syntax": case.syntax,
            "expires_at": case.expires_at,
            "burn_after_read": case.burn_after_read,
        },
        "expected": {
            "title": title.as_str(),
            "syntax": case.syntax,
            "expires_at": case.expires_at,
            "burn_after_read": case.burn_after_read,
            "content_len": content.len(),
            "content_sha256_hex": sha256_hex(content.as_bytes()),
        },
        "intermediate": {
            "argon2id_output_hex": stretched,
            "ikm_hex": hex(built.paste.ikm()),
            "context_hex": hex(&parsed.header.context()),
            "header_hex": hex(header),
            "header_digest_hex": hex(&digest),
            "commit_key_hex": hex(keys.commit.as_slice()),
            "title_key_hex": hex(keys.read.title.as_slice()),
            "meta_key_hex": hex(keys.read.meta.as_slice()),
            "content_key_hex": hex(keys.read.content.as_slice()),
            "comment_key_hex": hex(comment_keys.text.as_slice()),
            "comment_commit_key_hex": hex(comment_keys.commit.as_slice()),
            "commitment_hex": hex(parsed.commitment()),
            "title_record_hex": title_record(&title).map(|r| hex(&r)),
            "meta_record_hex": meta_record(&meta).map(|r| hex(&r)),
            "title_nonce_hex": hex(&title_nonce(prefix)),
            "meta_nonce_hex": hex(&meta_nonce(prefix)),
            "first_chunk_nonce_hex": hex(&chunk_nonce(prefix, 0, chunks == 1)),
            "last_chunk_nonce_hex": hex(&chunk_nonce(prefix, last, true)),
            "body_len": parsed.header.body_len,
            "chunk_count": chunks,
            "body_sha256_hex": content_body(&content).map(|b| sha256_hex(&b)),
        },
        "envelope_len": built.envelope.len(),
        "envelope_id_hex": hex(&envelope_id(&built.envelope)),
    });
    if let Value::Object(map) = &mut out {
        if let Content::Inline(text) = &case.content {
            map.insert("content".to_owned(), json!(text));
        } else if let Value::Object(described) = case.content.describe() {
            map.extend(described);
        }
        if armored.len() <= INLINE_ARMOR_MAX {
            map.insert("armored".to_owned(), json!(armored));
        } else if built.envelope.len() < PASTE_ENVELOPE_MAX {
            large.insert(case.name.to_owned(), json!(armored));
            map.insert("armored_in".to_owned(), json!("e2e-v2-large.json"));
        }
    }
    Ok(out)
}

fn op_flip(at: usize, bit: u8) -> Value {
    json!({ "op": "flip", "at": at, "bit": bit })
}

fn op_splice(at: usize, delete: usize, insert: &[u8]) -> Value {
    json!({ "op": "splice", "at": at, "delete": delete, "insert_hex": hex(insert) })
}

fn op_swap(a: usize, b: usize, len: usize) -> Value {
    json!({ "op": "swap", "a": a, "b": b, "len": len })
}

fn op_zeros(at: usize, len: usize) -> Value {
    json!({ "op": "zeros", "at": at, "len": len })
}

fn negative(name: &str, operation: &str, error: Error, extra: &Value) -> Value {
    let mut out = json!({
        "name": name,
        "operation": operation,
        "expect": { "error": error.code(), "public": error.public().code() },
    });
    if let (Value::Object(map), Value::Object(more)) = (&mut out, extra) {
        map.extend(more.clone());
    }
    out
}

fn crafted(
    name: &str,
    source: &Built,
    title: &[u8],
    meta: &[u8],
    body: &[u8],
    error: Error,
) -> Result<Value, Error> {
    let parsed = parse_paste(&source.envelope)?;
    let header = PasteHeader {
        body_len: u32::try_from(body.len()).map_err(|_| Error::Decrypt)?,
        envelope_salt: synth_array(name, "envelope_salt"),
        nonce_prefix: synth_array(name, "nonce_prefix"),
        ..parsed.header
    };
    let envelope = source.paste.seal_records(&header, title, meta, body)?;
    Ok(negative(
        name,
        "open",
        error,
        &json!({
            "armored": armor(&envelope),
            "fragment": source.fragment,
            "passphrase": source.case.passphrase,
            "note": "authenticated under the case key, with a plaintext record that breaks a canonical rule",
        }),
    ))
}

fn record_negatives(built: &BTreeMap<&'static str, Built>) -> Result<Vec<Value>, Error> {
    let source = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let good_title = title_record("").ok_or(Error::Decrypt)?;
    let meta = |content_len: u32, syntax: &str| {
        meta_record(&Meta {
            content_len,
            expires_at: 0,
            burn_after_read: false,
            syntax: syntax.to_owned(),
        })
        .ok_or(Error::Decrypt)
    };
    let good_meta = meta(1, "text")?;
    let good_body = content_body("a").ok_or(Error::Decrypt)?;
    let mut list = Vec::new();

    let mut dirty_title = good_title.clone();
    dirty_title[511] = 1;
    list.push(crafted(
        "record_title_padding",
        source,
        &dirty_title,
        &good_meta,
        &good_body,
        Error::Decrypt,
    )?);

    let mut bidi_title = good_title.clone();
    bidi_title[..2].copy_from_slice(&3u16.to_be_bytes());
    bidi_title[2..5].copy_from_slice("\u{202e}".as_bytes());
    list.push(crafted(
        "record_title_bidi",
        source,
        &bidi_title,
        &good_meta,
        &good_body,
        Error::Decrypt,
    )?);

    let mut long_title = good_title.clone();
    long_title[..2].copy_from_slice(&481u16.to_be_bytes());
    long_title[2..483].fill(b'a');
    list.push(crafted(
        "record_title_too_long",
        source,
        &long_title,
        &good_meta,
        &good_body,
        Error::Decrypt,
    )?);

    let mut dirty_meta = good_meta.clone();
    dirty_meta[63] = 1;
    list.push(crafted(
        "record_meta_padding",
        source,
        &good_title,
        &dirty_meta,
        &good_body,
        Error::Decrypt,
    )?);

    let wrong_len = meta(5000, "text")?;
    list.push(crafted(
        "record_meta_length_mismatch",
        source,
        &good_title,
        &wrong_len,
        &good_body,
        Error::Decrypt,
    )?);

    let mut flags = good_meta.clone();
    flags[12] = 2;
    list.push(crafted(
        "record_meta_reserved_flag",
        source,
        &good_title,
        &flags,
        &good_body,
        Error::Decrypt,
    )?);

    let mut upper = good_meta.clone();
    upper[14] = b'T';
    list.push(crafted(
        "record_meta_syntax_uppercase",
        source,
        &good_title,
        &upper,
        &good_body,
        Error::Decrypt,
    )?);

    let mut far = good_meta.clone();
    far[4..12].copy_from_slice(&(crate::limits::EXPIRES_AT_MAX + 1).to_be_bytes());
    list.push(crafted(
        "record_meta_expiry_out_of_range",
        source,
        &good_title,
        &far,
        &good_body,
        Error::Decrypt,
    )?);

    let mut body_padding = good_body.clone();
    body_padding[4095] = 1;
    list.push(crafted(
        "record_body_padding",
        source,
        &good_title,
        &good_meta,
        &body_padding,
        Error::Decrypt,
    )?);

    let mut nul = good_body.clone();
    nul[0] = 0;
    list.push(crafted(
        "record_body_nul",
        source,
        &good_title,
        &good_meta,
        &nul,
        Error::Decrypt,
    )?);

    let mut broken = good_body.clone();
    broken[0] = 0xC3;
    list.push(crafted(
        "record_body_invalid_utf8",
        source,
        &good_title,
        &good_meta,
        &broken,
        Error::Decrypt,
    )?);

    let comment_source = built.get("key_unicode").ok_or(Error::Decrypt)?;
    let paste_id = envelope_id(&comment_source.envelope);
    let mut empty = comment_record("x").ok_or(Error::Decrypt)?;
    empty[..3].fill(0);
    let comment = comment_source.paste.seal_comment_record(
        paste_id,
        synth_array("record_comment_empty", "nonce"),
        &empty,
    )?;
    list.push(negative(
        "record_comment_empty",
        "comment",
        Error::Decrypt,
        &json!({
            "paste": "key_unicode",
            "armored": armor(&comment),
            "note": "authenticated comment record with a zero length",
        }),
    ));
    Ok(list)
}

type Patch = (&'static str, &'static str, Vec<Value>, Error);

const FIXED: usize = PASTE_FIXED_LEN;
const BODY_FIELD: usize = PASTE_FIXED_LEN - 5;
const CHUNK: usize = CHUNK_LEN + TAG_LEN;
const ONE_BYTE_LEN: usize = PASTE_FIXED_LEN + BODY_MIN_LEN + TAG_LEN;

const fn bad(invalid: Invalid) -> Error {
    Error::Invalid(invalid)
}

fn patches(operation: &str, table: Vec<Patch>) -> Vec<Value> {
    table
        .into_iter()
        .map(|(name, base, ops, error)| {
            negative(name, operation, error, &json!({ "base": base, "ops": ops }))
        })
        .collect()
}

fn header_negatives() -> Vec<Patch> {
    let one = "key_one_byte";
    let h = PASTE_HEADER_LEN;
    vec![
        ("flip_magic", one, vec![op_flip(0, 0)], bad(Invalid::Magic)),
        (
            "flip_version",
            one,
            vec![op_flip(4, 1)],
            bad(Invalid::Version),
        ),
        ("flip_kind", one, vec![op_flip(5, 1)], bad(Invalid::Kind)),
        (
            "flip_mode_to_invalid",
            one,
            vec![op_flip(6, 2)],
            bad(Invalid::Mode),
        ),
        (
            "flip_argon_memory",
            "key_passphrase_min",
            vec![op_flip(9, 0)],
            bad(Invalid::Kdf),
        ),
        ("flip_paste_salt", one, vec![op_flip(20, 3)], Error::Decrypt),
        (
            "flip_revision",
            one,
            vec![op_flip(48, 0)],
            bad(Invalid::Chain),
        ),
        (
            "flip_parent",
            "key_revision_1",
            vec![op_flip(60, 5)],
            Error::Decrypt,
        ),
        (
            "flip_envelope_salt",
            one,
            vec![op_flip(90, 7)],
            Error::Decrypt,
        ),
        (
            "flip_nonce_prefix",
            one,
            vec![op_flip(115, 4)],
            Error::Decrypt,
        ),
        (
            "flip_body_len",
            one,
            vec![op_flip(123, 0)],
            bad(Invalid::Size),
        ),
        (
            "flip_commit_tag",
            one,
            vec![op_flip(h, 1)],
            bad(Invalid::Field),
        ),
        (
            "flip_commit_length",
            one,
            vec![op_flip(h + 4, 0)],
            bad(Invalid::Field),
        ),
        (
            "flip_commitment",
            one,
            vec![op_flip(h + 5, 0)],
            Error::Decrypt,
        ),
        (
            "flip_title_ciphertext",
            one,
            vec![op_flip(h + 47, 2)],
            Error::Decrypt,
        ),
        (
            "flip_title_tag",
            one,
            vec![op_flip(h + 562, 6)],
            Error::Decrypt,
        ),
        (
            "flip_meta_ciphertext",
            one,
            vec![op_flip(h + 580, 0)],
            Error::Decrypt,
        ),
        (
            "flip_body_field_tag",
            one,
            vec![op_flip(BODY_FIELD, 2)],
            bad(Invalid::Field),
        ),
        (
            "zero_commitment",
            one,
            vec![op_splice(h + 5, 32, &[0; 32])],
            Error::Decrypt,
        ),
        (
            "field_order_swapped",
            one,
            vec![op_swap(h, h + 37, 1)],
            bad(Invalid::Field),
        ),
        (
            "key_mode_with_argon_fields",
            one,
            vec![op_splice(11, 1, &[3])],
            bad(Invalid::Kdf),
        ),
        (
            "root_with_parent",
            one,
            vec![op_flip(80, 0)],
            bad(Invalid::Chain),
        ),
        (
            "child_without_parent",
            "key_revision_1",
            vec![op_splice(49, 32, &[0; 32])],
            bad(Invalid::Chain),
        ),
        (
            "zero_paste_salt",
            one,
            vec![op_splice(13, 32, &[0; 32])],
            bad(Invalid::Random),
        ),
        (
            "zero_nonce_prefix",
            one,
            vec![op_splice(113, 7, &[0; 7])],
            bad(Invalid::Random),
        ),
        (
            "body_len_not_padme",
            one,
            vec![op_splice(120, 4, &4100u32.to_be_bytes())],
            bad(Invalid::Size),
        ),
        (
            "body_len_below_minimum",
            one,
            vec![op_splice(120, 4, &2048u32.to_be_bytes())],
            bad(Invalid::Size),
        ),
    ]
}

fn body_negatives() -> Vec<Patch> {
    let two = "key_chunk_two";
    let full = "key_chunk_two_full";
    let last = FIXED + CHUNK;
    vec![
        (
            "flip_first_chunk",
            two,
            vec![op_flip(FIXED + 100, 1)],
            Error::Decrypt,
        ),
        (
            "flip_last_chunk_tag",
            two,
            vec![op_flip(last + 2063, 7)],
            Error::Decrypt,
        ),
        (
            "swap_chunks",
            full,
            vec![op_swap(FIXED, last, CHUNK)],
            Error::Decrypt,
        ),
        (
            "swap_chunk_tags",
            full,
            vec![op_swap(FIXED + CHUNK_LEN, last + CHUNK_LEN, TAG_LEN)],
            Error::Decrypt,
        ),
        (
            "truncate_one_byte",
            two,
            vec![op_splice(last + 2063, 1, &[])],
            bad(Invalid::Truncated),
        ),
        (
            "truncate_last_chunk",
            two,
            vec![op_splice(last, 2064, &[])],
            bad(Invalid::Truncated),
        ),
        (
            "truncate_last_chunk_and_lengths",
            two,
            vec![
                op_splice(120, 4, &65_536u32.to_be_bytes()),
                op_splice(BODY_FIELD + 1, 4, &65_552u32.to_be_bytes()),
                op_splice(last, 2064, &[]),
            ],
            Error::Decrypt,
        ),
        (
            "extend_one_byte",
            "key_one_byte",
            vec![op_splice(ONE_BYTE_LEN, 0, &[0])],
            bad(Invalid::Trailing),
        ),
        (
            "extend_last_chunk_and_lengths",
            two,
            vec![
                op_splice(120, 4, &69_632u32.to_be_bytes()),
                op_splice(BODY_FIELD + 1, 4, &69_664u32.to_be_bytes()),
                op_splice(last + 2064, 0, &synth("extend", "bytes", 2048)),
            ],
            Error::Decrypt,
        ),
    ]
}

fn downgrade_negatives() -> Vec<Patch> {
    let min = "key_passphrase_min";
    let default = "key_passphrase_default";
    let only = "passphrase_min";
    let to_key = [1, 0, 0, 0, 0, 0, 0];
    vec![
        (
            "downgrade_memory_within_bounds",
            default,
            vec![op_splice(7, 4, &ARGON_M_MIN_KIB.to_be_bytes())],
            Error::Decrypt,
        ),
        (
            "downgrade_time_within_bounds",
            default,
            vec![op_splice(11, 1, &[2])],
            Error::Decrypt,
        ),
        (
            "downgrade_memory_below_bounds",
            min,
            vec![op_splice(7, 4, &16_384u32.to_be_bytes())],
            bad(Invalid::Kdf),
        ),
        (
            "downgrade_time_below_bounds",
            min,
            vec![op_splice(11, 1, &[1])],
            bad(Invalid::Kdf),
        ),
        (
            "downgrade_parallelism",
            min,
            vec![op_splice(12, 1, &[2])],
            bad(Invalid::Kdf),
        ),
        (
            "downgrade_passphrase_only_memory",
            only,
            vec![op_splice(7, 4, &65_536u32.to_be_bytes())],
            bad(Invalid::Kdf),
        ),
        (
            "downgrade_drop_passphrase",
            min,
            vec![op_splice(6, 7, &to_key)],
            Error::Decrypt,
        ),
        (
            "downgrade_passphrase_only_to_key",
            only,
            vec![op_splice(6, 7, &to_key)],
            Error::Decrypt,
        ),
        (
            "cost_above_cap",
            min,
            vec![op_splice(7, 5, &[0, 16, 0, 0, 5])],
            bad(Invalid::Kdf),
        ),
        (
            "memory_not_whole_mebibytes",
            min,
            vec![op_splice(7, 4, &33_000u32.to_be_bytes())],
            bad(Invalid::Kdf),
        ),
    ]
}

fn validate_negatives() -> Vec<Patch> {
    let one = "key_one_byte";
    vec![
        (
            "validate_trailing",
            one,
            vec![op_splice(ONE_BYTE_LEN, 0, &[1, 2])],
            bad(Invalid::Trailing),
        ),
        (
            "validate_truncated_header",
            one,
            vec![op_splice(100, ONE_BYTE_LEN - 100, &[])],
            bad(Invalid::Truncated),
        ),
        (
            "validate_version_one",
            one,
            vec![op_splice(4, 1, &[1])],
            bad(Invalid::Version),
        ),
        (
            "validate_too_large",
            one,
            vec![op_zeros(
                ONE_BYTE_LEN,
                PASTE_ENVELOPE_MAX + 1 - ONE_BYTE_LEN,
            )],
            bad(Invalid::TooLarge),
        ),
    ]
}

fn structural_negatives() -> Vec<Value> {
    let mut list = patches("open", header_negatives());
    list.extend(patches("open", body_negatives()));
    list.extend(patches("open", downgrade_negatives()));
    list.extend(patches("validate", validate_negatives()));
    list
}

fn link_negatives(built: &BTreeMap<&'static str, Built>, v1: &Value) -> Result<Vec<Value>, Error> {
    let other_key = MasterKey::new(Zeroizing::new(synth_array("other", "master_key")));
    let wrong_key = key_fragment(&other_key, None).to_string();
    let one = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let tail = built.get("key_body_min_plus_one").ok_or(Error::Decrypt)?;
    if tail.envelope.len() % 3 == 0 {
        return Err(Error::Decrypt);
    }
    let only = built.get("passphrase_min").ok_or(Error::Decrypt)?;
    let two = built.get("key_passphrase_min").ok_or(Error::Decrypt)?;
    let v1_envelope = v1.get("envelope").cloned().unwrap_or(Value::Null);
    let mut wrong_anchor = only.paste.anchor();
    wrong_anchor[0] ^= 1;
    let pinned_other = key_fragment(
        one.key.as_ref().ok_or(Error::Decrypt)?,
        Some(&envelope_id(
            &built.get("key_empty").ok_or(Error::Decrypt)?.envelope,
        )),
    )
    .to_string();
    let open = |name: &str, base: &str, fragment: &str, passphrase: Option<&str>, error: Error| {
        negative(
            name,
            "open",
            error,
            &json!({ "base": base, "ops": [], "fragment": fragment, "passphrase": passphrase }),
        )
    };
    Ok(vec![
        open(
            "wrong_key",
            "key_one_byte",
            &wrong_key,
            None,
            Error::Decrypt,
        ),
        open(
            "wrong_passphrase",
            "key_passphrase_min",
            &two.fragment,
            Some("correct horse battery stapler"),
            Error::Decrypt,
        ),
        open(
            "wrong_key_right_passphrase",
            "key_passphrase_min",
            &wrong_key,
            two.case.passphrase,
            Error::Decrypt,
        ),
        open(
            "missing_passphrase",
            "key_passphrase_min",
            &two.fragment,
            None,
            Error::PassphraseRequired,
        ),
        open(
            "wrong_passphrase_only",
            "passphrase_min",
            &only.fragment,
            Some("a long passphrase for the vectorz"),
            Error::Decrypt,
        ),
        open(
            "passphrase_only_without_anchor",
            "passphrase_min",
            "",
            only.case.passphrase,
            Error::KeyMissing,
        ),
        open(
            "passphrase_only_wrong_anchor",
            "passphrase_min",
            &passphrase_fragment(&wrong_anchor, None),
            only.case.passphrase,
            Error::Decrypt,
        ),
        open(
            "passphrase_only_with_key_link",
            "passphrase_min",
            &one.fragment,
            only.case.passphrase,
            Error::Decrypt,
        ),
        open(
            "key_paste_with_anchor_link",
            "key_one_byte",
            &only.fragment,
            only.case.passphrase,
            Error::Decrypt,
        ),
        open(
            "key_paste_without_key",
            "key_one_byte",
            "L1",
            None,
            Error::KeyMissing,
        ),
        open(
            "pin_mismatch",
            "key_one_byte",
            &pinned_other,
            None,
            Error::History,
        ),
        open(
            "v2_envelope_with_v1_link",
            "key_one_byte",
            &format!("k={}", &one.fragment[3..]),
            None,
            Error::Decrypt,
        ),
        negative(
            "v1_envelope_with_v2_link",
            "open",
            Error::Decrypt,
            &json!({ "text": v1_envelope, "fragment": one.fragment, "passphrase": null }),
        ),
        negative(
            "v1_envelope_through_v2_validator",
            "validate",
            Error::Invalid(Invalid::Magic),
            &json!({ "text": v1_envelope, "note": "the UTF-8 bytes of a v1 JSON envelope given to validate_envelope" }),
        ),
        negative(
            "v1_link_without_key",
            "open",
            Error::KeyMissing,
            &json!({ "text": v1_envelope, "fragment": "", "passphrase": null }),
        ),
        negative(
            "armor_padding",
            "open",
            Error::Invalid(Invalid::Encoding),
            &json!({ "text": format!("{}=", armor(&one.envelope)), "fragment": one.fragment }),
        ),
        negative(
            "armor_whitespace",
            "open",
            Error::Invalid(Invalid::Encoding),
            &json!({ "text": format!("{}\n", armor(&one.envelope)), "fragment": one.fragment }),
        ),
        negative(
            "armor_standard_alphabet",
            "open",
            Error::Invalid(Invalid::Encoding),
            &json!({ "text": format!("+{}", &armor(&one.envelope)[1..]), "fragment": one.fragment, "note": "the first character replaced by one of the standard alphabet" }),
        ),
        negative(
            "armor_trailing_bits",
            "open",
            Error::Invalid(Invalid::Encoding),
            &json!({ "text": non_canonical_tail(&armor(&tail.envelope)), "fragment": tail.fragment, "note": "the lowest unused bit of the last character is set" }),
        ),
        negative(
            "armor_braced_v2",
            "open",
            Error::Invalid(Invalid::Magic),
            &json!({ "text": format!("{{{}", armor(&one.envelope)), "fragment": format!("k={}", &one.fragment[3..]), "note": "a leading brace selects the v1 rules; with a v1 link the v1 parser refuses the text" }),
        ),
    ])
}

fn non_canonical_tail(armored: &str) -> String {
    let mut chars: Vec<char> = armored.chars().collect();
    if let Some(last) = chars.last_mut() {
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        if let Some(index) = alphabet.find(*last) {
            *last = alphabet.chars().nth(index ^ 1).unwrap_or(*last);
        }
    }
    chars.into_iter().collect()
}

fn comments(built: &BTreeMap<&'static str, Built>) -> Result<(Vec<Value>, Vec<Value>), Error> {
    let target = built.get("key_unicode").ok_or(Error::Decrypt)?;
    let second = built.get("key_revision_1").ok_or(Error::Decrypt)?;
    let only = built.get("passphrase_min").ok_or(Error::Decrypt)?;
    let other = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let specs: [(&str, &Built, &Built, String); 4] = [
        (
            "comment_simple",
            target,
            target,
            "  first comment \n".to_owned(),
        ),
        (
            "comment_on_revision",
            target,
            second,
            "about the second revision".to_owned(),
        ),
        (
            "comment_max_two_byte",
            target,
            target,
            "\u{11f}".repeat(2000),
        ),
        (
            "comment_passphrase_only",
            only,
            only,
            "w\u{f6}rds\r\nonly\tcomment".to_owned(),
        ),
    ];
    let mut positives = Vec::new();
    let mut sealed = BTreeMap::new();
    for (name, owner, revision, text) in specs {
        let nonce: [u8; 12] = synth_array(name, "nonce");
        let comment = owner.paste.seal_comment(&revision.envelope, &text, nonce)?;
        let opened = owner.paste.open_comment(&comment)?;
        let parsed = crate::format::parse_comment(&comment)?;
        let record = comment_record(&opened.text).ok_or(Error::Decrypt)?;
        positives.push(json!({
            "name": name,
            "paste": owner.case.name,
            "revision": revision.case.name,
            "input": text,
            "expected": opened.text.as_str(),
            "nonce_hex": hex(&nonce),
            "paste_envelope_id_hex": hex(&opened.paste_envelope_id),
            "body_len": parsed.header.body_len,
            "header_hex": hex(parsed.header_bytes()),
            "record_hex": hex(&record),
            "commitment_hex": hex(parsed.commitment()),
            "comment_id_hex": hex(&opened.id),
            "armored": armor(&comment),
        }));
        sealed.insert(name, comment);
    }
    let simple = sealed.get("comment_simple").ok_or(Error::Decrypt)?;
    let comment_negative = |name: &str, paste: &str, ops: Vec<Value>, error: Error| {
        negative(
            name,
            "comment",
            error,
            &json!({ "paste": paste, "base_comment": "comment_simple", "ops": ops }),
        )
    };
    let mut negatives = vec![
        comment_negative(
            "comment_flip_kind",
            "key_unicode",
            vec![op_flip(5, 0)],
            Error::Invalid(Invalid::Kind),
        ),
        comment_negative(
            "comment_flip_paste_envelope_id",
            "key_unicode",
            vec![op_flip(10, 3)],
            Error::Decrypt,
        ),
        comment_negative(
            "comment_flip_nonce",
            "key_unicode",
            vec![op_flip(40, 0)],
            Error::Decrypt,
        ),
        comment_negative(
            "comment_flip_commitment",
            "key_unicode",
            vec![op_flip(COMMENT_HEADER_LEN + 5, 4)],
            Error::Decrypt,
        ),
        comment_negative(
            "comment_flip_text",
            "key_unicode",
            vec![op_flip(COMMENT_HEADER_LEN + 37 + 5, 1)],
            Error::Decrypt,
        ),
        comment_negative(
            "comment_zero_nonce",
            "key_unicode",
            vec![op_splice(38, 12, &[0; 12])],
            Error::Invalid(Invalid::Random),
        ),
        comment_negative(
            "comment_body_len_not_padme",
            "key_unicode",
            vec![op_splice(50, 4, &300u32.to_be_bytes())],
            Error::Invalid(Invalid::Size),
        ),
        comment_negative(
            "comment_truncated",
            "key_unicode",
            vec![op_splice(simple.len() - 1, 1, &[])],
            Error::Invalid(Invalid::Truncated),
        ),
        comment_negative(
            "comment_trailing",
            "key_unicode",
            vec![op_splice(simple.len(), 0, &[0])],
            Error::Invalid(Invalid::Trailing),
        ),
        comment_negative(
            "comment_moved_to_other_paste",
            "key_one_byte",
            vec![],
            Error::Decrypt,
        ),
        comment_negative(
            "comment_moved_to_passphrase_paste",
            "passphrase_min",
            vec![],
            Error::Decrypt,
        ),
    ];
    let foreign = other.paste.seal_comment(
        &other.envelope,
        "foreign",
        synth_array("comment_foreign", "nonce"),
    )?;
    negatives.push(negative(
        "comment_from_other_paste",
        "comment",
        Error::Decrypt,
        &json!({ "paste": "key_unicode", "armored": armor(&foreign), "note": "a valid comment of key_one_byte offered on key_unicode" }),
    ));
    Ok((positives, negatives))
}

fn reviews(
    built: &BTreeMap<&'static str, Built>,
    comment: &Value,
) -> Result<(Vec<Value>, Vec<Value>), Error> {
    let two = built.get("key_passphrase_min").ok_or(Error::Decrypt)?;
    let target = built.get("key_unicode").ok_or(Error::Decrypt)?;
    let token = two.paste.review_token(&two.envelope)?;
    let comment_bytes = comment
        .get("armored")
        .and_then(Value::as_str)
        .map(crate::encoding::dearmor)
        .transpose()?
        .ok_or(Error::Decrypt)?;
    let comment_token = target.paste.comment_review_token(&comment_bytes)?;
    let unicode_token = target.paste.review_token(&target.envelope)?;
    let positives = vec![
        json!({ "name": "review_paste_key_passphrase", "paste": "key_passphrase_min", "token": token.encode().as_str(), "expected_content_sha256_hex": sha256_hex("protected by a key and a passphrase\n".as_bytes()) }),
        json!({ "name": "review_comment", "paste": "key_unicode", "comment": "comment_simple", "token": comment_token.encode().as_str(), "expected": "first comment" }),
    ];
    let negatives = vec![
        negative(
            "review_other_revision",
            "review",
            Error::Decrypt,
            &json!({ "token": unicode_token.encode().as_str(), "envelope": "key_revision_1" }),
        ),
        negative(
            "review_comment_token_on_paste",
            "review",
            Error::Link,
            &json!({ "token": comment_token.encode().as_str(), "envelope": "key_unicode" }),
        ),
        negative(
            "review_paste_token_on_comment",
            "review_comment",
            Error::Link,
            &json!({ "token": unicode_token.encode().as_str(), "comment": "comment_simple" }),
        ),
        negative(
            "review_token_malformed",
            "review",
            Error::Link,
            &json!({ "token": format!("{}A", token.encode().as_str()), "envelope": "key_passphrase_min" }),
        ),
    ];
    Ok((positives, negatives))
}

fn histories() -> (Vec<Value>, Vec<Value>) {
    let positives = vec![
        json!({
            "name": "history_three_revisions",
            "paste": "key_unicode",
            "envelopes": ["key_unicode", "key_revision_1", "key_revision_2"],
        }),
        json!({
            "name": "history_removed_middle",
            "paste": "key_unicode",
            "envelopes": ["key_unicode", null, "key_revision_2"],
            "attested": [null, "key_revision_1", null],
            "note": "a removed revision is null; its id is attested by the parent field of the next revision",
        }),
        json!({
            "name": "history_removed_root",
            "paste": "key_unicode",
            "envelopes": [null, "key_revision_1", "key_revision_2"],
            "attested": ["key_unicode", null, null],
        }),
    ];
    let history = |name: &str, envelopes: &[Option<&str>], error: Error| {
        negative(
            name,
            "history",
            error,
            &json!({ "paste": "key_unicode", "envelopes": envelopes }),
        )
    };
    let negatives = vec![
        history(
            "history_reordered",
            &[
                Some("key_unicode"),
                Some("key_revision_2"),
                Some("key_revision_1"),
            ],
            Error::History,
        ),
        history(
            "history_skipped",
            &[Some("key_unicode"), Some("key_revision_2")],
            Error::History,
        ),
        history(
            "history_without_root",
            &[Some("key_revision_1"), Some("key_revision_2")],
            Error::History,
        ),
        history(
            "history_gap_misnumbered",
            &[Some("key_unicode"), None, Some("key_revision_1")],
            Error::History,
        ),
        history(
            "history_current_removed",
            &[Some("key_unicode"), Some("key_revision_1"), None],
            Error::History,
        ),
        history(
            "history_foreign_revision",
            &[
                Some("key_unicode"),
                Some("key_revision_1"),
                Some("key_one_byte"),
            ],
            Error::Decrypt,
        ),
        history("history_empty", &[], Error::History),
    ];
    (positives, negatives)
}

fn links(built: &BTreeMap<&'static str, Built>) -> Result<Value, Error> {
    let one = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let only = built.get("passphrase_min").ok_or(Error::Decrypt)?;
    let key = &one.fragment[3..];
    let anchor = &only.fragment[3..];
    let pin = encode(&envelope_id(&one.envelope));
    let (more_valid, more_invalid) = adversarial::links(key, &pin);
    let mut out = json!({
        "valid": [
            { "fragment": format!("#k2={key}"), "secret": "key", "pin": null },
            { "fragment": format!("k2={key}&L12-L20"), "secret": "key", "pin": null },
            { "fragment": format!("L4&k2={key}&h2={pin}"), "secret": "key", "pin": pin },
            { "fragment": format!("p2={anchor}"), "secret": "passphrase", "pin": null },
            { "fragment": format!("p2={anchor}&h2={pin}"), "secret": "passphrase", "pin": pin },
            { "fragment": format!("k={key}"), "secret": "v1", "pin": null },
            { "fragment": "L7", "secret": null, "pin": null },
            { "fragment": "", "secret": null, "pin": null },
            { "fragment": "x=1&&L3", "secret": null, "pin": null },
        ],
        "invalid": [
            format!("k2={key}&k2={key}"),
            format!("k={key}&k2={key}"),
            format!("k2={key}&p2={anchor}"),
            format!("h2={pin}"),
            format!("k={key}&h2={pin}"),
            format!("k2={key}&h2={pin}&h2={pin}"),
            format!("k2={key}A"),
            format!("k2={}", &key[..42]),
            format!("k2={}=", key),
            format!("p2={}", non_canonical_tail(anchor)),
            format!("k2=+{}", &key[1..]),
            "k2=".to_owned(),
            "p2=".to_owned(),
            "x=1&&k2".to_owned(),
        ],
        "note": "valid fragments parse to the given secret kind and pin; every invalid fragment is refused as a whole (bad_link). An item `k2` without `=` is a malformed key. Unknown items are ignored, item names are case-sensitive and never percent-decoded, one leading `#` is removed before the 8192-byte limit applies.",
    });
    if let Some(valid) = out.get_mut("valid").and_then(Value::as_array_mut) {
        valid.extend(more_valid);
    }
    if let Some(invalid) = out.get_mut("invalid").and_then(Value::as_array_mut) {
        invalid.extend(more_invalid.into_iter().map(Value::String));
    }
    Ok(out)
}

fn padme_table() -> Value {
    let lengths = [
        0usize, 1, 4095, 4096, 4097, 4352, 4353, 8191, 8192, 8193, 65_535, 65_536, 65_537, 100_000,
        1_048_575, 1_048_576, 1_048_577, 2_097_151, 2_097_152,
    ];
    let body: Vec<Value> = lengths
        .iter()
        .map(|&len| json!([len, body_len(len)]))
        .collect();
    let comment: Vec<Value> = [1usize, 2, 253, 254, 255, 1000, 4000, 4094, 4095, 8000]
        .iter()
        .map(|&len| json!([len, comment_body_len(len)]))
        .collect();
    let raw: Vec<Value> = [2usize, 3, 9, 17, 100, 1000, 10_000, 1_000_000]
        .iter()
        .map(|&len| json!([len, padme(len)]))
        .collect();
    json!({ "padme": raw, "body_len_from_content_len": body, "comment_body_len_from_text_len": comment })
}

fn constants() -> Value {
    json!({
        "magic": "DXE2",
        "version": 2,
        "paste_header_len": PASTE_HEADER_LEN,
        "comment_header_len": COMMENT_HEADER_LEN,
        "paste_fixed_len": PASTE_FIXED_LEN,
        "paste_envelope_max": PASTE_ENVELOPE_MAX,
        "chunk_len": CHUNK_LEN,
        "content_max_bytes": CONTENT_MAX_BYTES,
        "site_content_max_bytes": crate::limits::SITE_CONTENT_MAX_BYTES,
        "site_armor_max_chars": crate::limits::SITE_ARMOR_MAX_CHARS,
        "comment_armor_min_chars": crate::limits::COMMENT_ARMOR_MIN_CHARS,
        "comment_armor_max_chars": crate::limits::COMMENT_ARMOR_MAX_CHARS,
        "body_min_len": BODY_MIN_LEN,
        "comment_body_min_len": COMMENT_BODY_MIN_LEN,
        "comment_body_max_len": COMMENT_BODY_MAX_LEN,
        "argon2id": {
            "m_min_kib": ARGON_M_MIN_KIB,
            "m_max_kib": ARGON_M_MAX_KIB,
            "m_step_kib": ARGON_M_STEP_KIB,
            "t_min": ARGON_T_MIN,
            "t_max": ARGON_T_MAX,
            "p": 1,
            "cost_max_kib_passes": ARGON_COST_MAX,
            "passphrase_only_m_min_kib": PASSPHRASE_ONLY_M_MIN_KIB,
            "passphrase_only_t_min": PASSPHRASE_ONLY_T_MIN,
            "key_passphrase_default": KEY_PASSPHRASE_DEFAULT,
            "passphrase_only_default": PASSPHRASE_ONLY_DEFAULT,
            "passphrase_only_min_chars": PASSPHRASE_ONLY_MIN_CHARS,
        },
        "labels": {
            "header": String::from_utf8_lossy(Label::Header.tag()),
            "id": String::from_utf8_lossy(Label::Id.tag()),
            "commit": String::from_utf8_lossy(Label::Commit.tag()),
            "title": String::from_utf8_lossy(Label::Title.tag()),
            "meta": String::from_utf8_lossy(Label::Meta.tag()),
            "content": String::from_utf8_lossy(Label::Content.tag()),
            "comment": String::from_utf8_lossy(Label::Comment.tag()),
            "comment-commit": String::from_utf8_lossy(Label::CommentCommit.tag()),
        },
    })
}

pub fn generate(v1_vectors: &Value) -> Result<(Value, Value), Error> {
    let mut built: BTreeMap<&'static str, Built> = BTreeMap::new();
    for case in cases() {
        let made = build(&case, &built)?;
        built.insert(case.name, made);
    }
    let mut large = BTreeMap::new();
    let mut pastes = Vec::new();
    for case in cases() {
        let made = built.get(case.name).ok_or(Error::Decrypt)?;
        pastes.push(describe(made, &mut large)?);
    }
    let v1 = v1_vectors
        .get("vectors")
        .and_then(|v| v.get(0))
        .cloned()
        .unwrap_or(Value::Null);
    let (comment_positive, comment_negative) = comments(&built)?;
    let simple_comment = comment_positive.first().ok_or(Error::Decrypt)?;
    let (mut review_positive, review_negative) = reviews(&built, simple_comment)?;
    let simple_bytes = simple_comment
        .get("armored")
        .and_then(Value::as_str)
        .map(crate::encoding::dearmor)
        .transpose()?
        .ok_or(Error::Decrypt)?;
    let (expiry_review, adversarial_negative) = adversarial::generate(&built, &simple_bytes)?;
    review_positive.push(expiry_review);
    let (history_positive, history_negative) = histories();
    let (photo_vectors, photo_large) = photos::generate(&built)?;
    let mut negatives = structural_negatives();
    negatives.extend(link_negatives(&built, &v1)?);
    negatives.extend(record_negatives(&built)?);
    negatives.extend(comment_negative);
    negatives.extend(history_negative);
    negatives.extend(review_negative);
    negatives.extend(adversarial_negative);
    negatives.push(negative(
        "expired",
        "open",
        Error::Expired,
        &json!({ "base": "key_metadata", "ops": [], "fragment": built.get("key_metadata").map(|b| b.fragment.clone()), "now": NOW + 3600, "note": "opened at the expiry hint itself" }),
    ));
    let main = json!({
        "description": "E2E v2 test vectors (docs/crypto/E2E-V2.md). Every key, salt, nonce and passphrase is synthetic: SHA-256 over \"doxland-e2e-v2 vectors\\0\" || case || \"\\0\" || field || \"\\0\" || counter. Generated by core/crates/doxland-e2e (cargo run --release --features vectors --example vectors).",
        "now": NOW,
        "constants": constants(),
        "sizes": padme_table(),
        "pastes": pastes,
        "comments": comment_positive,
        "histories": history_positive,
        "reviews": review_positive,
        "v1": [{
            "name": "v1_no_passphrase",
            "text": v1.get("envelope"),
            "fragment": v1.get("fragment").and_then(Value::as_str).map(|f| f.trim_start_matches('#')),
            "passphrase": null,
            "expected": v1.get("plaintext"),
            "note": "read compatibility: docs/vectors/e2e.json vectors[0] opened through the v2 dispatch rules",
        }],
        "links": links(&built)?,
        "photos": photo_vectors,
        "negative": negatives,
        "ops": "Negative cases with a base start from the binary envelope of that paste (decode its armored text, or seal it again from its inputs when it is stored in e2e-v2-large.json or only described by its envelope id) and apply ops in order: flip xors byte `at` with 1 << bit; splice replaces `delete` bytes at `at` with insert_hex; swap exchanges two non-overlapping ranges of `len` bytes starting at a and b (a < b); zeros inserts `len` zero bytes at `at`. Operation open armors the result (or uses `text`) and opens it with the fragment and passphrase of the base case unless the case gives its own, at `now` (default the top-level now); validate runs validate_envelope on the bytes; comment opens a comment (base_comment patched by ops, or `armored`) with the key of `paste`; history verifies the listed revisions in order with the key of `paste`; review and review_comment open the named envelope or comment with `token`.",
    });
    Ok((
        main,
        json!({ "description": "Armored envelopes of e2e-v2.json cases too large to inline, and the photo cases compared by envelope id.", "armored": large, "photos": photo_large }),
    ))
}

pub fn write(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let v1: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("e2e.json"))?)?;
    let (main, large) = generate(&v1)?;
    std::fs::write(
        dir.join("e2e-v2.json"),
        format!("{}\n", serde_json::to_string_pretty(&main)?),
    )?;
    std::fs::write(
        dir.join("e2e-v2-large.json"),
        format!("{}\n", serde_json::to_string_pretty(&large)?),
    )?;
    Ok(())
}
