use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{
    Built, NOW, Patch, bad, negative, op_splice, op_zeros, patches, pattern, sha256_hex, synth,
    synth_array,
};
use crate::encoding::{armor, decode_bounded, encode};
use crate::error::{Error, Invalid};
use crate::format::{
    CommentHeader, Label, PasteHeader, chunk_aad, chunk_nonce, header_digest, meta_nonce,
    parse_comment, parse_paste, push_field, record_aad, title_nonce,
};
use crate::kdf::{Passphrase, argon2id, hkdf, hmac};
use crate::limits::{
    CHUNK_LEN, COMMENT_ENVELOPE_MAX, CONTEXT_LEN, ID_LEN, KEY_LEN, TAG_BODY, TAG_COMMIT, TAG_META,
    TAG_TEXT, TAG_TITLE,
};
use crate::padme::{body_len, chunk_count};
use crate::paste::{EnvelopeRandom, PasteInput, seal_record};
use crate::records::{Meta, comment_record, content_body, meta_record, title_record};

const DEVIANT_NOTE: &str = "sealed under the case secret by an encoder that breaks one key schedule, nonce or associated data rule; a conforming opener refuses it";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deviation {
    Faithful,
    CommitOtherKey,
    CommitOverContext,
    CommitWithoutLabel,
    InfoWithoutDigest,
    InfoFromContext,
    HkdfWithoutSalt,
    TitleUnderContentKey,
    RecordNoncesSwapped,
    TitleAadMetaLabel,
    MetaAadWithoutHeader,
    LastFlagMissing,
    CounterFromOne,
    ChunkAadWithoutIndex,
    ChunkAadIndexShifted,
    EarlyLastFlag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommentDeviation {
    Faithful,
    TextKeyFromDigest,
    TextUnderContentKey,
    CommitOtherKey,
    CommitLabel,
    AadWithoutHeader,
}

fn other_ikm() -> Vec<u8> {
    synth("other", "master_key", KEY_LEN)
}

fn seal_deviant(
    source: &Built,
    name: &str,
    ikm: &[u8],
    content: &str,
    deviation: Deviation,
) -> Result<Vec<u8>, Error> {
    let parsed = parse_paste(&source.envelope)?;
    let content_len = u32::try_from(content.len()).map_err(|_| Error::Decrypt)?;
    let header = PasteHeader {
        revision: 0,
        parent: [0; ID_LEN],
        body_len: u32::try_from(body_len(content.len())).map_err(|_| Error::Decrypt)?,
        envelope_salt: synth_array(name, "envelope_salt"),
        nonce_prefix: synth_array(name, "nonce_prefix"),
        ..parsed.header
    };
    let bytes = header.encode();
    let header_context = &bytes[..CONTEXT_LEN];
    let digest = header_digest(&bytes);
    let salt: &[u8] = if deviation == Deviation::HkdfWithoutSalt {
        &[]
    } else {
        &header.paste_salt
    };
    let suffix: &[u8] = match deviation {
        Deviation::InfoWithoutDigest => &[],
        Deviation::InfoFromContext => header_context,
        _ => &digest,
    };
    let record_key = |label: Label| hkdf(ikm, salt, label, suffix);
    let commit_key = if deviation == Deviation::CommitOtherKey {
        hkdf(&other_ikm(), &header.paste_salt, Label::Commit, &digest)?
    } else {
        hkdf(ikm, &header.paste_salt, Label::Commit, &digest)?
    };
    let commitment = match deviation {
        Deviation::CommitOverContext => hmac(&commit_key, &[Label::Commit.tag(), header_context])?,
        Deviation::CommitWithoutLabel => hmac(&commit_key, &[&bytes])?,
        _ => hmac(&commit_key, &[Label::Commit.tag(), &bytes])?,
    };
    let title_key = record_key(if deviation == Deviation::TitleUnderContentKey {
        Label::Content
    } else {
        Label::Title
    })?;
    let meta_key = record_key(Label::Meta)?;
    let content_key = record_key(Label::Content)?;
    let prefix = header.nonce_prefix;
    let (first_nonce, second_nonce) = if deviation == Deviation::RecordNoncesSwapped {
        (meta_nonce(prefix), title_nonce(prefix))
    } else {
        (title_nonce(prefix), meta_nonce(prefix))
    };
    let title_aad = record_aad(
        if deviation == Deviation::TitleAadMetaLabel {
            Label::Meta
        } else {
            Label::Title
        },
        &bytes,
    );
    let meta_aad = if deviation == Deviation::MetaAadWithoutHeader {
        Label::Meta.tag().to_vec()
    } else {
        record_aad(Label::Meta, &bytes)
    };
    let title_plain = title_record("deviant").ok_or(Error::Decrypt)?;
    let meta_plain = meta_record(&Meta {
        content_len,
        expires_at: 0,
        burn_after_read: false,
        syntax: "text".to_owned(),
    })
    .ok_or(Error::Decrypt)?;
    let body = content_body(content).ok_or(Error::Decrypt)?;
    let title_ct = seal_record(&title_key, &first_nonce, &title_aad, &title_plain)?;
    let meta_ct = seal_record(&meta_key, &second_nonce, &meta_aad, &meta_plain)?;
    let chunks = chunk_count(body.len());
    let mut body_ct = Vec::new();
    for (index, piece) in body.chunks(CHUNK_LEN).enumerate() {
        let position = u32::try_from(index).map_err(|_| Error::Decrypt)?;
        let numbered = if deviation == Deviation::CounterFromOne {
            position + 1
        } else {
            position
        };
        let last = match deviation {
            Deviation::LastFlagMissing => false,
            Deviation::EarlyLastFlag => true,
            _ => index + 1 == chunks,
        };
        let aad = match deviation {
            Deviation::ChunkAadWithoutIndex => record_aad(Label::Content, &bytes),
            Deviation::ChunkAadIndexShifted => chunk_aad(&bytes, position + 1),
            _ => chunk_aad(&bytes, numbered),
        };
        body_ct.extend(seal_record(
            &content_key,
            &chunk_nonce(prefix, numbered, last),
            &aad,
            piece,
        )?);
    }
    let mut out = Vec::with_capacity(bytes.len() + body_ct.len() + 1024);
    out.extend_from_slice(&bytes);
    push_field(&mut out, TAG_COMMIT, &commitment);
    push_field(&mut out, TAG_TITLE, &title_ct);
    push_field(&mut out, TAG_META, &meta_ct);
    push_field(&mut out, TAG_BODY, &body_ct);
    parse_paste(&out)?;
    Ok(out)
}

fn seal_comment_deviant(
    source: &Built,
    name: &str,
    deviation: CommentDeviation,
) -> Result<Vec<u8>, Error> {
    let paste = parse_paste(&source.envelope)?;
    let ikm = source.paste.ikm();
    let salt = paste.header.paste_salt;
    let context = paste.header.context();
    let digest = header_digest(paste.header_bytes());
    let record = comment_record("deviant comment").ok_or(Error::Decrypt)?;
    let nonce: [u8; 12] = synth_array(name, "nonce");
    let header = CommentHeader {
        paste_envelope_id: paste.id(),
        nonce,
        body_len: u32::try_from(record.len()).map_err(|_| Error::Decrypt)?,
    }
    .encode();
    let commit_key = if deviation == CommentDeviation::CommitOtherKey {
        hkdf(&other_ikm(), &salt, Label::CommentCommit, &context)?
    } else {
        hkdf(ikm, &salt, Label::CommentCommit, &context)?
    };
    let commit_label = if deviation == CommentDeviation::CommitLabel {
        Label::CommentCommit
    } else {
        Label::Commit
    };
    let commitment = hmac(&commit_key, &[commit_label.tag(), &header])?;
    let text_key = match deviation {
        CommentDeviation::TextKeyFromDigest => hkdf(ikm, &salt, Label::Comment, &digest)?,
        CommentDeviation::TextUnderContentKey => hkdf(ikm, &salt, Label::Content, &digest)?,
        _ => hkdf(ikm, &salt, Label::Comment, &context)?,
    };
    let aad = if deviation == CommentDeviation::AadWithoutHeader {
        Label::Comment.tag().to_vec()
    } else {
        record_aad(Label::Comment, &header)
    };
    let sealed = seal_record(&text_key, &nonce, &aad, &record)?;
    let mut out = Vec::with_capacity(header.len() + sealed.len() + 64);
    out.extend_from_slice(&header);
    push_field(&mut out, TAG_COMMIT, &commitment);
    push_field(&mut out, TAG_TEXT, &sealed);
    parse_comment(&out)?;
    Ok(out)
}

fn deviant_case(name: &str, source: &Built, envelope: &[u8]) -> Value {
    negative(
        name,
        "open",
        Error::Decrypt,
        &json!({
            "armored": armor(envelope),
            "fragment": source.fragment,
            "passphrase": source.case.passphrase,
            "note": DEVIANT_NOTE,
        }),
    )
}

fn controlled(source: &Built, envelope: &[u8]) -> Result<(), Error> {
    source.paste.open(envelope, NOW).map(|_| ())
}

fn paste_deviants(built: &BTreeMap<&'static str, Built>) -> Result<Vec<Value>, Error> {
    let one = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let ikm = one.paste.ikm().to_vec();
    let short = "deviant\n";
    let long = pattern(CHUNK_LEN + 1);
    controlled(
        one,
        &seal_deviant(one, "deviant_control", &ikm, short, Deviation::Faithful)?,
    )?;
    controlled(
        one,
        &seal_deviant(one, "deviant_control_two", &ikm, &long, Deviation::Faithful)?,
    )?;
    let table: [(&str, &str, Deviation); 15] = [
        (
            "deviant_commitment_from_other_key",
            short,
            Deviation::CommitOtherKey,
        ),
        (
            "deviant_commitment_over_context",
            short,
            Deviation::CommitOverContext,
        ),
        (
            "deviant_commitment_without_label",
            short,
            Deviation::CommitWithoutLabel,
        ),
        (
            "deviant_subkeys_without_header_digest",
            short,
            Deviation::InfoWithoutDigest,
        ),
        (
            "deviant_subkeys_from_context",
            short,
            Deviation::InfoFromContext,
        ),
        (
            "deviant_subkeys_without_salt",
            short,
            Deviation::HkdfWithoutSalt,
        ),
        (
            "deviant_title_under_content_key",
            short,
            Deviation::TitleUnderContentKey,
        ),
        (
            "deviant_record_nonces_swapped",
            short,
            Deviation::RecordNoncesSwapped,
        ),
        (
            "deviant_title_aad_meta_label",
            short,
            Deviation::TitleAadMetaLabel,
        ),
        (
            "deviant_meta_aad_without_header",
            short,
            Deviation::MetaAadWithoutHeader,
        ),
        (
            "deviant_stream_last_flag_missing",
            short,
            Deviation::LastFlagMissing,
        ),
        (
            "deviant_stream_counter_from_one",
            short,
            Deviation::CounterFromOne,
        ),
        (
            "deviant_stream_aad_without_index",
            short,
            Deviation::ChunkAadWithoutIndex,
        ),
        (
            "deviant_stream_aad_index_shifted",
            short,
            Deviation::ChunkAadIndexShifted,
        ),
        (
            "deviant_stream_early_last_flag",
            long.as_str(),
            Deviation::EarlyLastFlag,
        ),
    ];
    let mut list = Vec::with_capacity(table.len() + 3);
    for (name, content, deviation) in table {
        let envelope = seal_deviant(one, name, &ikm, content, deviation)?;
        if controlled(one, &envelope) != Err(Error::Decrypt) {
            return Err(Error::Decrypt);
        }
        list.push(deviant_case(name, one, &envelope));
    }
    let two = built.get("key_passphrase_min").ok_or(Error::Decrypt)?;
    let parsed = parse_paste(&two.envelope)?;
    let params = parsed.header.argon.ok_or(Error::Decrypt)?;
    let pass = Passphrase::new(two.case.passphrase.ok_or(Error::Decrypt)?)?;
    let stretched = argon2id(pass.bytes(), &parsed.header.paste_salt, params)?;
    let key = two.key.as_ref().ok_or(Error::Decrypt)?.bytes().to_vec();
    let joined = |first: &[u8], second: &[u8]| [first, second].concat();
    let faithful = joined(&key, stretched.as_slice());
    controlled(
        two,
        &seal_deviant(
            two,
            "deviant_control_passphrase",
            &faithful,
            short,
            Deviation::Faithful,
        )?,
    )?;
    let variants: [(&str, Vec<u8>); 3] = [
        (
            "deviant_ikm_order_swapped",
            joined(stretched.as_slice(), &key),
        ),
        ("deviant_ikm_without_passphrase", key.clone()),
        ("deviant_ikm_without_key", stretched.to_vec()),
    ];
    for (name, ikm) in variants {
        let envelope = seal_deviant(two, name, &ikm, short, Deviation::Faithful)?;
        if controlled(two, &envelope) != Err(Error::Decrypt) {
            return Err(Error::Decrypt);
        }
        list.push(deviant_case(name, two, &envelope));
    }
    Ok(list)
}

fn comment_deviants(built: &BTreeMap<&'static str, Built>) -> Result<Vec<Value>, Error> {
    let target = built.get("key_unicode").ok_or(Error::Decrypt)?;
    let control = seal_comment_deviant(
        target,
        "deviant_comment_control",
        CommentDeviation::Faithful,
    )?;
    target.paste.open_comment(&control)?;
    let table: [(&str, CommentDeviation); 5] = [
        (
            "deviant_comment_key_from_header_digest",
            CommentDeviation::TextKeyFromDigest,
        ),
        (
            "deviant_comment_under_content_key",
            CommentDeviation::TextUnderContentKey,
        ),
        (
            "deviant_comment_commitment_from_other_key",
            CommentDeviation::CommitOtherKey,
        ),
        (
            "deviant_comment_commitment_label",
            CommentDeviation::CommitLabel,
        ),
        (
            "deviant_comment_aad_without_header",
            CommentDeviation::AadWithoutHeader,
        ),
    ];
    let mut list = Vec::with_capacity(table.len());
    for (name, deviation) in table {
        let comment = seal_comment_deviant(target, name, deviation)?;
        if target.paste.open_comment(&comment).err() != Some(Error::Decrypt) {
            return Err(Error::Decrypt);
        }
        list.push(negative(
            name,
            "comment",
            Error::Decrypt,
            &json!({ "paste": "key_unicode", "armored": armor(&comment), "note": DEVIANT_NOTE }),
        ));
    }
    Ok(list)
}

fn header_patches() -> Vec<Patch> {
    let one = "key_one_byte";
    let min = "key_passphrase_min";
    vec![
        (
            "argon_time_above_maximum",
            min,
            vec![op_splice(11, 1, &[11])],
            bad(Invalid::Kdf),
        ),
        (
            "argon_memory_above_maximum",
            min,
            vec![op_splice(7, 4, &1_049_600u32.to_be_bytes())],
            bad(Invalid::Kdf),
        ),
        (
            "argon_parallelism_zero",
            min,
            vec![op_splice(12, 1, &[0])],
            bad(Invalid::Kdf),
        ),
        (
            "passphrase_only_time_below_floor",
            "passphrase_min",
            vec![op_splice(11, 1, &[2])],
            bad(Invalid::Kdf),
        ),
        (
            "key_passphrase_relabelled_passphrase_only",
            "key_passphrase_default",
            vec![op_splice(6, 1, &[3])],
            bad(Invalid::Kdf),
        ),
        (
            "body_len_above_maximum",
            one,
            vec![op_splice(120, 4, &4_194_304u32.to_be_bytes())],
            bad(Invalid::Size),
        ),
        (
            "body_len_zero",
            one,
            vec![op_splice(120, 4, &[0; 4])],
            bad(Invalid::Size),
        ),
    ]
}

fn comment_patches(simple_len: usize) -> Vec<Value> {
    let case = |name: &str, ops: Vec<Value>, error: Error| {
        negative(
            name,
            "comment",
            error,
            &json!({ "paste": "key_unicode", "base_comment": "comment_simple", "ops": ops }),
        )
    };
    vec![
        case(
            "comment_too_large",
            vec![op_zeros(simple_len, COMMENT_ENVELOPE_MAX + 1 - simple_len)],
            bad(Invalid::TooLarge),
        ),
        case(
            "comment_body_len_above_maximum",
            vec![op_splice(50, 4, &16_384u32.to_be_bytes())],
            bad(Invalid::Size),
        ),
        case(
            "comment_body_len_below_minimum",
            vec![op_splice(50, 4, &128u32.to_be_bytes())],
            bad(Invalid::Size),
        ),
        case(
            "comment_zero_paste_envelope_id",
            vec![op_splice(6, ID_LEN, &[0; ID_LEN])],
            bad(Invalid::Random),
        ),
    ]
}

fn confusion(built: &BTreeMap<&'static str, Built>, simple: &[u8]) -> Result<Vec<Value>, Error> {
    let target = built.get("key_unicode").ok_or(Error::Decrypt)?;
    let one = built.get("key_one_byte").ok_or(Error::Decrypt)?;
    let wide = pattern(8193);
    let paste = target.paste.seal(
        &PasteInput {
            content: &wide,
            title: "",
            syntax: "text",
            expires_at: 0,
            burn_after_read: false,
        },
        None,
        &EnvelopeRandom {
            envelope_salt: synth_array("paste_envelope_offered_as_comment", "envelope_salt"),
            nonce_prefix: synth_array("paste_envelope_offered_as_comment", "nonce_prefix"),
        },
    )?;
    if paste.len() <= COMMENT_ENVELOPE_MAX {
        return Err(Error::Decrypt);
    }
    let base = armor(&one.envelope);
    let mut odd = base.clone();
    while odd.len() % 4 != 1 {
        odd.push('A');
    }
    let mut foreign = base.clone();
    foreign.replace_range(100..101, "\u{e9}");
    Ok(vec![
        negative(
            "comment_envelope_offered_as_paste",
            "open",
            bad(Invalid::Kind),
            &json!({ "armored": armor(simple), "fragment": target.fragment, "passphrase": null }),
        ),
        negative(
            "paste_envelope_offered_as_comment",
            "comment",
            bad(Invalid::Kind),
            &json!({ "paste": "key_unicode", "armored": armor(&paste), "note": "a paste envelope larger than the comment maximum: the kind check comes first" }),
        ),
        negative(
            "armor_length_one_mod_four",
            "open",
            bad(Invalid::Encoding),
            &json!({ "text": odd, "fragment": one.fragment }),
        ),
        negative(
            "armor_non_ascii",
            "open",
            bad(Invalid::Encoding),
            &json!({ "text": foreign, "fragment": one.fragment }),
        ),
        negative(
            "armor_empty",
            "open",
            bad(Invalid::Truncated),
            &json!({ "text": "", "fragment": one.fragment }),
        ),
        negative(
            "key_relabelled_key_passphrase",
            "open",
            Error::Decrypt,
            &json!({
                "base": "key_one_byte",
                "ops": [op_splice(6, 7, &[2, 0, 0, 0x80, 0, 2, 1])],
                "passphrase": "a passphrase the author never set",
                "note": "a key-only envelope relabelled to key and passphrase with the minimum cost",
            }),
        ),
    ])
}

fn token_bytes(text: &str) -> Result<Vec<u8>, Error> {
    decode_bounded(text, 178)
        .map(|bytes| bytes.to_vec())
        .ok_or(Error::Link)
}

fn review_cases(built: &BTreeMap<&'static str, Built>) -> Result<(Value, Vec<Value>), Error> {
    let timed = built.get("key_metadata").ok_or(Error::Decrypt)?;
    let token = timed.paste.review_token(&timed.envelope)?;
    let positive = json!({
        "name": "review_paste_after_expiry_hint",
        "paste": "key_metadata",
        "token": token.encode().as_str(),
        "now": timed.case.expires_at + 3600,
        "expected_content_sha256_hex": sha256_hex(timed.case.content.text().as_bytes()),
        "note": "moderators read the reported envelope whatever the author's expiry hint says (E2E-V2 16: steps 7 to 10 of 12, never step 11)",
    });
    let two = built.get("key_passphrase_min").ok_or(Error::Decrypt)?;
    let base = token_bytes(two.paste.review_token(&two.envelope)?.encode().as_str())?;
    let keys_at = 5 + ID_LEN;
    let mut swapped = base.clone();
    swapped[keys_at..keys_at + 2 * KEY_LEN].rotate_left(KEY_LEN);
    let mut kind = base.clone();
    kind[4] = 3;
    let mut magic = base;
    magic[3] = b'3';
    let review = |name: &str, bytes: &[u8], error: Error| {
        negative(
            name,
            "review",
            error,
            &json!({ "token": encode(bytes), "envelope": "key_passphrase_min" }),
        )
    };
    Ok((
        positive,
        vec![
            review("review_token_keys_swapped", &swapped, Error::Decrypt),
            review("review_token_unknown_kind", &kind, Error::Link),
            review("review_token_wrong_magic", &magic, Error::Link),
        ],
    ))
}

pub(super) fn generate(
    built: &BTreeMap<&'static str, Built>,
    simple_comment: &[u8],
) -> Result<(Value, Vec<Value>), Error> {
    let mut list = patches("open", header_patches());
    list.extend(paste_deviants(built)?);
    list.extend(comment_deviants(built)?);
    list.extend(comment_patches(simple_comment.len()));
    list.extend(confusion(built, simple_comment)?);
    let (review_positive, review_negatives) = review_cases(built)?;
    list.extend(review_negatives);
    Ok((review_positive, list))
}

pub(super) fn links(key: &str, pin: &str) -> (Vec<Value>, Vec<String>) {
    let base = format!("k2={key}");
    let fill = |total: usize| format!("{base}&{}", "x".repeat(total - base.len() - 1));
    let valid = vec![
        json!({ "fragment": format!("##k2={key}"), "secret": null, "pin": null }),
        json!({ "fragment": format!("K2={key}"), "secret": null, "pin": null }),
        json!({ "fragment": format!("k2%3D{key}"), "secret": null, "pin": null }),
        json!({ "fragment": format!("h2={pin}&k2={key}"), "secret": "key", "pin": pin }),
        json!({ "fragment": format!("&&k2={key}&&"), "secret": "key", "pin": null }),
        json!({ "fragment": fill(8192), "secret": "key", "pin": null }),
        json!({ "fragment": format!("#{}", fill(8192)), "secret": "key", "pin": null }),
    ];
    let invalid = vec![
        format!("k2={key}&h2="),
        format!("k2={key}&p2="),
        format!("k={key}&k={key}"),
        format!("h2={pin}&h2={pin}&k2={key}"),
        format!("k2={key}&k"),
        fill(8193),
    ];
    (valid, invalid)
}
