use std::collections::BTreeMap;

use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{Built, hex, negative, sha256_hex, synth, synth_array};
use crate::encoding::armor;
use crate::error::{Error, InputError, Invalid};
use crate::format::{Id, Label, chunk_nonce, envelope_id, push_field, record_aad};
use crate::kdf::{hkdf, hmac};
use crate::limits::{CHUNK_LEN, KEY_LEN, TAG_BODY, TAG_COMMIT};
use crate::padme::chunk_count;
use crate::paste::{PasteKey, seal_record};
use crate::photo::{
    CONTENT_JPEG, CONTENT_WEBP, MESSAGE_PHOTO_MAX, ManifestRandom, PHOTO_HEADER_LEN, PaddingHeader,
    PhotoEntry, PhotoHeader, PhotoRandom, PhotoRoot, PhotoSet, VARIANT_DISPLAY, VARIANT_FULL,
    VARIANT_MEDIUM, VARIANT_THUMB, VariantEntry, manifest_context, manifest_digest,
    manifest_record, padding_fill_len, padding_variant, photo_body, photo_body_len,
    photo_chunk_aad, photo_digest, photo_envelope_id, review_photo, validate_photo,
};
use crate::review::ReviewToken;

const PASTE_CAP: usize = 8;
const LARGE_IMAGE_LEN: usize = 12_582_908;

struct Variant {
    code: u8,
    width: u16,
    height: u16,
    image: Vec<u8>,
}

struct Photo {
    label: &'static str,
    content_type: u8,
    orig: (u16, u16),
    alt: &'static str,
    variants: Vec<Variant>,
}

fn image(case: &str, field: &str, len: usize) -> Vec<u8> {
    let block = synth(case, field, 32);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        out.extend_from_slice(&block);
    }
    out.truncate(len);
    out
}

fn image_value(case: &str, field: &str, len: usize) -> Value {
    json!({
        "repeat_hex": hex(&synth(case, field, 32)),
        "bytes": len,
        "sha256_hex": sha256_hex(&image(case, field, len)),
    })
}

fn photos(case: &str) -> Vec<Photo> {
    let variant = |code: u8, width: u16, height: u16, len: usize, field: &str| Variant {
        code,
        width,
        height,
        image: image(case, field, len),
    };
    vec![
        Photo {
            label: "a",
            content_type: CONTENT_JPEG,
            orig: (3000, 2000),
            alt: "a red bike by the door",
            variants: vec![
                variant(VARIANT_THUMB, 320, 213, 3_000, "image a thumb"),
                variant(VARIANT_DISPLAY, 1600, 1067, 70_000, "image a display"),
                variant(VARIANT_FULL, 3000, 2000, 140_000, "image a full"),
                variant(VARIANT_MEDIUM, 800, 533, 9_000, "image a medium"),
            ],
        },
        Photo {
            label: "b",
            content_type: CONTENT_WEBP,
            orig: (900, 600),
            alt: "",
            variants: vec![
                variant(VARIANT_THUMB, 320, 213, 2_000, "image b thumb"),
                variant(VARIANT_DISPLAY, 900, 600, 20_000, "image b display"),
            ],
        },
        Photo {
            label: "c",
            content_type: CONTENT_JPEG,
            orig: (640, 480),
            alt: "Kar\u{131} \u{00e7}i\u{00e7}ekler",
            variants: vec![
                variant(VARIANT_THUMB, 320, 240, 1_500, "image c thumb"),
                variant(VARIANT_DISPLAY, 640, 480, 12_000, "image c display"),
            ],
        },
    ]
}

fn att_id(case: &str, label: &str) -> [u8; 16] {
    synth_array(case, &format!("att_id {label}"))
}

fn random(case: &str, label: &str, variant: u8) -> PhotoRandom {
    PhotoRandom {
        att_salt: synth_array(case, &format!("att_salt {label} {variant}")),
        nonce_prefix: synth_array(case, &format!("nonce_prefix {label} {variant}")),
    }
}

struct Sealed {
    entry: PhotoEntry,
    envelopes: Vec<Vec<u8>>,
    described: Value,
}

fn seal_photo(case: &str, root: &PhotoRoot, photo: &Photo) -> Result<Sealed, Error> {
    let id = att_id(case, photo.label);
    let mut entries = Vec::new();
    let mut envelopes = Vec::new();
    let mut described = Vec::new();
    let mut ordered: Vec<&Variant> = photo.variants.iter().collect();
    ordered.sort_by_key(|variant| variant.code);
    for variant in ordered {
        let draw = random(case, photo.label, variant.code);
        let envelope = root.seal_variant(id, variant.code, &variant.image, &draw)?;
        let parsed = validate_photo(&envelope)?;
        let header = parsed.header_bytes();
        let digest = photo_digest(header);
        let keys = root.keys(&parsed.header, header)?;
        let chunks = chunk_count(parsed.header.body_len_usize());
        let last = u32::try_from(chunks - 1).map_err(|_| Error::Decrypt)?;
        let envelope_id = parsed.id();
        let field = format!("image {} {}", photo.label, variant_name(variant.code));
        described.push(json!({
            "variant": variant.code,
            "width": variant.width,
            "height": variant.height,
            "image": image_value(case, &field, variant.image.len()),
            "att_salt_hex": hex(&draw.att_salt),
            "nonce_prefix_hex": hex(&draw.nonce_prefix),
            "header_hex": hex(header),
            "header_digest_hex": hex(&digest),
            "k_photo_hex": hex(keys.read.as_slice()),
            "k_photo_commit_hex": hex(keys.commit.as_slice()),
            "commitment_hex": hex(parsed.commitment()),
            "body_len": parsed.header.body_len,
            "chunk_count": chunks,
            "first_chunk_nonce_hex": hex(&chunk_nonce(draw.nonce_prefix, 0, chunks == 1)),
            "last_chunk_nonce_hex": hex(&chunk_nonce(draw.nonce_prefix, last, true)),
            "first_chunk_aad_hex": hex(&photo_chunk_aad(header, 0)),
            "envelope_len": envelope.len(),
            "envelope_sha256_hex": sha256_hex(&envelope),
            "envelope_id_hex": hex(&envelope_id),
        }));
        entries.push(VariantEntry {
            variant: variant.code,
            width: variant.width,
            height: variant.height,
            body_len: parsed.header.body_len,
            envelope_id,
        });
        envelopes.push(envelope);
    }
    Ok(Sealed {
        entry: PhotoEntry {
            att_id: id,
            content_type: photo.content_type,
            orig_width: photo.orig.0,
            orig_height: photo.orig.1,
            variants: entries,
            alt: Zeroizing::new(photo.alt.to_owned()),
        },
        envelopes,
        described: json!({
            "label": photo.label,
            "att_id_hex": hex(&id),
            "content_type": photo.content_type,
            "orig_width": photo.orig.0,
            "orig_height": photo.orig.1,
            "alt": photo.alt,
            "variants": described,
        }),
    })
}

fn variant_name(code: u8) -> &'static str {
    match code {
        VARIANT_THUMB => "thumb",
        VARIANT_DISPLAY => "display",
        VARIANT_FULL => "full",
        _ => "medium",
    }
}

fn manifest_value(
    paste: &PasteKey,
    revision: &Id,
    set: &PhotoSet,
    max_count: usize,
    random: &ManifestRandom,
) -> Result<(Vec<u8>, Value), Error> {
    let manifest = paste.seal_manifest(revision, set, max_count, random)?;
    let parsed = crate::photo::validate_manifest(&manifest)?;
    let header = parsed.header_bytes();
    let keys = paste.manifest_keys(header)?;
    let record = manifest_record(&set.encode(max_count)?)?;
    Ok((
        manifest.clone(),
        json!({
            "manifest_salt_hex": hex(&random.manifest_salt),
            "nonce_hex": hex(&random.nonce),
            "photo_set_hex": hex(&set.encode(max_count)?),
            "record_len": record.len(),
            "record_sha256_hex": sha256_hex(&record),
            "header_hex": hex(header),
            "header_digest_hex": hex(&manifest_digest(header)),
            "context_hex": hex(&manifest_context(&paste.context(), header)),
            "k_manifest_hex": hex(keys.read.as_slice()),
            "k_manifest_commit_hex": hex(keys.commit.as_slice()),
            "commitment_hex": hex(parsed.commitment()),
            "aad_hex": hex(&record_aad(Label::Manifest, header)),
            "armored": armor(&manifest),
        }),
    ))
}

fn manifest_random(case: &str, field: &str) -> ManifestRandom {
    ManifestRandom {
        manifest_salt: synth_array(case, &format!("manifest_salt {field}")),
        nonce: synth_array(case, &format!("manifest_nonce {field}")),
    }
}

fn paste_case<'a>(
    built: &'a BTreeMap<&'static str, Built>,
    name: &str,
) -> Result<&'a Built, Error> {
    built.get(name).ok_or(Error::Decrypt)
}

fn root_for(case: &str) -> Result<PhotoRoot, Error> {
    PhotoRoot::new(synth_array(case, "photo_root"))
}

fn positive(
    built: &Built,
    name: &'static str,
    labels: &[&str],
) -> Result<(Value, Vec<Sealed>), Error> {
    let root = root_for(name)?;
    let sealed: Vec<Sealed> = photos(name)
        .iter()
        .filter(|photo| labels.contains(&photo.label))
        .map(|photo| seal_photo(name, &root, photo))
        .collect::<Result<_, _>>()?;
    let set = PhotoSet {
        root: PhotoRoot::new(*root.bytes())?,
        photos: sealed.iter().map(|item| item.entry.clone()).collect(),
    };
    let revision = envelope_id(&built.envelope);
    let (_, manifest) = manifest_value(
        &built.paste,
        &revision,
        &set,
        PASTE_CAP,
        &manifest_random(name, "first"),
    )?;
    let envelopes: Vec<Value> = sealed
        .iter()
        .flat_map(|item| item.envelopes.iter())
        .map(|bytes| json!({ "id_hex": hex(&photo_envelope_id(bytes)), "armored": armor(bytes) }))
        .collect();
    Ok((
        json!({
            "name": name,
            "paste": built.case.name,
            "fragment": built.fragment,
            "passphrase": built.case.passphrase,
            "paste_envelope_id_hex": hex(&revision),
            "max_count": PASTE_CAP,
            "root_hex": hex(root.bytes()),
            "photos": sealed.iter().map(|item| item.described.clone()).collect::<Vec<_>>(),
            "envelopes": envelopes,
            "manifest": manifest,
        }),
        sealed,
    ))
}

fn second_revision(
    built: &BTreeMap<&'static str, Built>,
    first: &[Sealed],
) -> Result<Value, Error> {
    let case = "photos_key";
    let next = paste_case(built, "key_revision_1")?;
    let root = root_for(case)?;
    let added = seal_photo(case, &root, &photos(case)[2])?;
    let set = PhotoSet {
        root: PhotoRoot::new(*root.bytes())?,
        photos: vec![added.entry.clone(), first[0].entry.clone()],
    };
    let revision = envelope_id(&next.envelope);
    let (_, manifest) = manifest_value(
        &next.paste,
        &revision,
        &set,
        PASTE_CAP,
        &manifest_random(case, "second"),
    )?;
    Ok(json!({
        "name": "photos_key_second_revision",
        "paste": next.case.name,
        "fragment": next.fragment,
        "paste_envelope_id_hex": hex(&revision),
        "note": "keeps photo a (same att_id and envelopes), adds photo c in front, drops photo b",
        "added": added.described,
        "added_envelopes": added.envelopes.iter().map(|bytes| json!({ "id_hex": hex(&photo_envelope_id(bytes)), "armored": armor(bytes) })).collect::<Vec<_>>(),
        "kept_att_id_hex": hex(&first[0].entry.att_id),
        "dropped_att_id_hex": hex(&first[1].entry.att_id),
        "manifest": manifest,
    }))
}

fn padding(first: &[Sealed]) -> Result<Value, Error> {
    let case = "photos_padding";
    let mut slots = Vec::new();
    for (k, variant) in first[0].entry.variants.iter().enumerate() {
        let header = PaddingHeader {
            att_id: synth_array(case, "padding att_id"),
            variant: variant.variant,
            body_len: variant.body_len,
            att_salt: synth_array(case, &format!("padding att_salt {k}")),
            nonce_prefix: synth_array(case, &format!("padding nonce_prefix {k}")),
        };
        let fill_len =
            padding_fill_len(usize::try_from(variant.body_len).map_err(|_| Error::Decrypt)?);
        let fill = synth(case, &format!("padding fill {k}"), fill_len);
        let envelope = padding_variant(&header, &fill)?;
        slots.push(json!({
            "variant": variant.variant,
            "body_len": variant.body_len,
            "att_id_hex": hex(&header.att_id),
            "att_salt_hex": hex(&header.att_salt),
            "nonce_prefix_hex": hex(&header.nonce_prefix),
            "fill_synth": { "case": case, "field": format!("padding fill {k}"), "bytes": fill_len },
            "envelope_len": envelope.len(),
            "envelope_sha256_hex": sha256_hex(&envelope),
            "envelope_id_hex": hex(&photo_envelope_id(&envelope)),
        }));
    }
    Ok(json!({
        "name": "three_photos_in_four_slots",
        "slots": 4,
        "photos": 3,
        "copied_from": "photo a of photos_key (display index 0 = k mod n)",
        "positions": [2, 0, 3, 1],
        "position_note": "positions sent to the server: a uniformly random permutation per revision; this one is fixed for the vectors",
        "padding_slot": slots,
    }))
}

fn review(first: &[Sealed]) -> Result<(Value, Vec<Value>), Error> {
    let root = root_for("photos_key")?;
    let display = first[0]
        .envelopes
        .iter()
        .find(|bytes| {
            validate_photo(bytes).is_ok_and(|parsed| parsed.header.variant == VARIANT_DISPLAY)
        })
        .ok_or(Error::Decrypt)?;
    let id = photo_envelope_id(display);
    let token = root.review_token(display, &id)?;
    let text = token.encode().to_string();
    let other = first[1]
        .envelopes
        .iter()
        .find(|bytes| {
            validate_photo(bytes).is_ok_and(|parsed| parsed.header.variant == VARIANT_DISPLAY)
        })
        .ok_or(Error::Decrypt)?;
    let parsed = ReviewToken::parse(&text)?;
    let opened = review_photo(&parsed, display)?;
    let negatives = vec![negative(
        "photo_token_other_target",
        "review_photo",
        review_photo(&parsed, other).err().unwrap_or(Error::Decrypt),
        &json!({ "token": text, "armored": armor(other) }),
    )];
    Ok((
        json!({
            "name": "photo_review_token",
            "token": text,
            "target_hex": hex(&id),
            "display_armored": armor(display),
            "expected_image_sha256_hex": sha256_hex(&opened),
        }),
        negatives,
    ))
}

fn message() -> Result<Value, Error> {
    let case = "photos_message";
    let root = root_for(case)?;
    let sealed = seal_photo(case, &root, &photos(case)[1])?;
    let set = PhotoSet {
        root: PhotoRoot::new(*root.bytes())?,
        photos: vec![sealed.entry.clone()],
    };
    Ok(json!({
        "name": "message_photo_set",
        "max_count": MESSAGE_PHOTO_MAX,
        "root_hex": hex(root.bytes()),
        "photo": sealed.described,
        "photo_set_hex": hex(&set.encode(MESSAGE_PHOTO_MAX)?),
        "envelopes": sealed.envelopes.iter().map(|bytes| json!({ "id_hex": hex(&photo_envelope_id(bytes)), "armored": armor(bytes) })).collect::<Vec<_>>(),
    }))
}

fn large() -> Result<(Value, Value), Error> {
    let case = "photos_large";
    let root = root_for(case)?;
    let draw = random(case, "full", VARIANT_FULL);
    let image = image(case, "image full max", LARGE_IMAGE_LEN);
    let envelope = root.seal_variant(att_id(case, "full"), VARIANT_FULL, &image, &draw)?;
    let id = photo_envelope_id(&envelope);
    let compared = json!({ "photo_full_max": { "envelope_len": envelope.len(), "envelope_id_hex": hex(&id), "envelope_sha256_hex": sha256_hex(&envelope) } });
    Ok((
        json!({
            "name": "photo_full_max",
            "root_hex": hex(root.bytes()),
            "att_id_hex": hex(&att_id(case, "full")),
            "variant": VARIANT_FULL,
            "image": image_value(case, "image full max", LARGE_IMAGE_LEN),
            "att_salt_hex": hex(&draw.att_salt),
            "nonce_prefix_hex": hex(&draw.nonce_prefix),
            "body_len": photo_body_len(LARGE_IMAGE_LEN, VARIANT_FULL)?,
            "compared_in": "e2e-v2-large.json photos.photo_full_max (by envelope id)",
        }),
        compared,
    ))
}

enum Deviant {
    NoDigest,
    WrongLabel,
    WrongSalt,
    AadWithoutIndex,
    NoLastFlag,
    CommitOtherHeader,
}

fn deviant(root: &PhotoRoot, kind: &Deviant, image: &[u8], case: &str) -> Result<Vec<u8>, Error> {
    let draw = random(case, "deviant", VARIANT_DISPLAY);
    let body_len = photo_body_len(image.len(), VARIANT_DISPLAY)?;
    let header = PhotoHeader {
        att_id: att_id(case, "deviant"),
        variant: VARIANT_DISPLAY,
        att_salt: draw.att_salt,
        nonce_prefix: draw.nonce_prefix,
        body_len: u32::try_from(body_len).map_err(|_| Error::Decrypt)?,
    };
    let bytes = header.encode();
    let digest = photo_digest(&bytes);
    let ikm = root.bytes().as_slice();
    let (read_label, salt, context): (Label, &[u8], &[u8]) = match kind {
        Deviant::NoDigest => (Label::Photo, &draw.att_salt, &[]),
        Deviant::WrongLabel => (Label::Content, &draw.att_salt, &digest),
        Deviant::WrongSalt => (Label::Photo, &[], &digest),
        _ => (Label::Photo, &draw.att_salt, &digest),
    };
    let read: Zeroizing<[u8; KEY_LEN]> = hkdf(ikm, salt, read_label, context)?;
    let commit_key = hkdf(ikm, salt, Label::PhotoCommit, context)?;
    let mut committed = bytes;
    if matches!(kind, Deviant::CommitOtherHeader) {
        committed[21] = VARIANT_THUMB;
    }
    let commit = hmac(&commit_key, &[Label::PhotoCommit.tag(), &committed])?;
    let body = photo_body(image, body_len)?;
    let chunks = chunk_count(body_len);
    let mut sealed = Vec::new();
    for (index, chunk) in body.chunks(CHUNK_LEN).enumerate() {
        let position = u32::try_from(index).map_err(|_| Error::Decrypt)?;
        let last = index + 1 == chunks && !matches!(kind, Deviant::NoLastFlag);
        let aad = if matches!(kind, Deviant::AadWithoutIndex) {
            record_aad(Label::Photo, &bytes)
        } else {
            photo_chunk_aad(&bytes, position)
        };
        sealed.extend_from_slice(&seal_record(
            &read,
            &chunk_nonce(draw.nonce_prefix, position, last),
            &aad,
            chunk,
        )?);
    }
    let mut out = bytes.to_vec();
    push_field(&mut out, TAG_COMMIT, &commit);
    push_field(&mut out, TAG_BODY, &sealed);
    validate_photo(&out)?;
    Ok(out)
}

fn structure_negatives(display: &[u8]) -> Vec<Value> {
    let flip = |at: usize, value: u8| {
        let mut out = display.to_vec();
        out[at] = value;
        out
    };
    let set_len = |len: u32| {
        let mut out = display.to_vec();
        out[61..65].copy_from_slice(&len.to_be_bytes());
        out
    };
    let mut trailing = display.to_vec();
    trailing.push(0);
    let cases: Vec<(&str, Vec<u8>, Invalid)> = vec![
        ("photo_magic", flip(0, b'X'), Invalid::Magic),
        ("photo_short", display[..4].to_vec(), Invalid::Truncated),
        ("photo_version", flip(4, 2), Invalid::Version),
        (
            "photo_header_truncated",
            display[..PHOTO_HEADER_LEN - 1].to_vec(),
            Invalid::Truncated,
        ),
        (
            "photo_zero_att_id",
            {
                let mut out = display.to_vec();
                out[5..21].fill(0);
                out
            },
            Invalid::Random,
        ),
        (
            "photo_zero_salt",
            {
                let mut out = display.to_vec();
                out[22..54].fill(0);
                out
            },
            Invalid::Random,
        ),
        (
            "photo_zero_nonce_prefix",
            {
                let mut out = display.to_vec();
                out[54..61].fill(0);
                out
            },
            Invalid::Random,
        ),
        ("photo_variant", flip(21, 4), Invalid::Variant),
        ("photo_body_below_floor", set_len(4095), Invalid::Size),
        ("photo_body_not_padme", set_len(4_353), Invalid::Size),
        ("photo_body_above_cap", set_len(266_240), Invalid::Size),
        (
            "photo_field_tag",
            flip(PHOTO_HEADER_LEN, TAG_BODY),
            Invalid::Field,
        ),
        (
            "photo_truncated",
            display[..display.len() - 1].to_vec(),
            Invalid::Truncated,
        ),
        ("photo_trailing", trailing, Invalid::Trailing),
    ];
    cases
        .into_iter()
        .map(|(name, bytes, invalid)| {
            negative(
                name,
                "validate_photo",
                Error::Invalid(invalid),
                &json!({ "armored": armor(&bytes) }),
            )
        })
        .collect()
}

fn opening_negatives(root: &PhotoRoot, sealed: &[Sealed]) -> Result<Vec<Value>, Error> {
    let case = "photos_deviant";
    let image = image(case, "deviant image", 5_000);
    let mut out = Vec::new();
    for (name, kind) in [
        ("photo_deviant_no_digest", Deviant::NoDigest),
        ("photo_deviant_wrong_label", Deviant::WrongLabel),
        ("photo_deviant_wrong_salt", Deviant::WrongSalt),
        ("photo_deviant_aad_without_index", Deviant::AadWithoutIndex),
        ("photo_deviant_no_last_flag", Deviant::NoLastFlag),
        (
            "photo_deviant_commit_other_header",
            Deviant::CommitOtherHeader,
        ),
    ] {
        let bytes = deviant(root, &kind, &image, case)?;
        let id = photo_envelope_id(&bytes);
        let error = root
            .open_variant(&bytes, &id)
            .err()
            .unwrap_or(Error::Decrypt);
        out.push(negative(
            name,
            "open_photo",
            error,
            &json!({ "root_hex": hex(root.bytes()), "armored": armor(&bytes), "expected_id_hex": hex(&id) }),
        ));
    }
    let display = &sealed[0].envelopes[1];
    let thumb = &sealed[0].envelopes[0];
    out.push(negative(
        "photo_id_mismatch",
        "open_photo",
        root.open_variant(thumb, &photo_envelope_id(display)).err().unwrap_or(Error::Decrypt),
        &json!({ "root_hex": hex(root.bytes()), "armored": armor(thumb), "expected_id_hex": hex(&photo_envelope_id(display)) }),
    ));
    for (name, body) in [
        ("photo_body_nonzero_padding", {
            let mut body = photo_body(&image, 5_120)?;
            body[5_100] = 1;
            body
        }),
        ("photo_image_len_above_body", {
            let mut body = photo_body(&image, 5_120)?;
            body[..4].copy_from_slice(&5_117u32.to_be_bytes());
            body
        }),
    ] {
        out.push(negative(
            name,
            "photo_open_body",
            crate::photo::parse_photo_body(&body).err().unwrap_or(Error::Decrypt),
            &json!({ "body_hex": hex(&body), "note": "the image of photos_deviant (5 000 bytes) in a 5 120-byte body with one rule broken" }),
        ));
    }
    Ok(out)
}

fn manifest_negatives(
    built: &BTreeMap<&'static str, Built>,
    sealed: &[Sealed],
) -> Result<Vec<Value>, Error> {
    let paste = paste_case(built, "key_unicode")?;
    let next = paste_case(built, "key_revision_1")?;
    let root = root_for("photos_key")?;
    let revision = envelope_id(&paste.envelope);
    let set = PhotoSet {
        root: PhotoRoot::new(*root.bytes())?,
        photos: vec![sealed[0].entry.clone()],
    };
    let manifest = paste.paste.seal_manifest(
        &revision,
        &set,
        PASTE_CAP,
        &manifest_random("photos_key", "negative"),
    )?;
    let mut out = vec![negative(
        "manifest_other_revision",
        "open_manifest",
        paste
            .paste
            .open_manifest(&manifest, &envelope_id(&next.envelope), PASTE_CAP)
            .err()
            .unwrap_or(Error::Decrypt),
        &json!({ "armored": armor(&manifest), "fragment": paste.fragment, "paste_envelope_id_hex": hex(&envelope_id(&next.envelope)) }),
    )];
    let raw_cases: Vec<(&str, Vec<u8>)> = {
        let base = set.encode(PASTE_CAP)?.to_vec();
        let entry_at = 32 + 1;
        let mut duplicate = vec![];
        duplicate.extend_from_slice(&base[..32]);
        duplicate.push(2);
        duplicate.extend_from_slice(&base[entry_at..]);
        duplicate.extend_from_slice(&base[entry_at..]);
        let mut no_display = base.clone();
        no_display[entry_at + 21] &= !(1 << VARIANT_DISPLAY);
        let mut bidi = base.clone();
        let alt_at = base.len() - sealed[0].entry.alt.len();
        bidi[alt_at] = 0x1B;
        vec![
            ("manifest_duplicate_att_id", duplicate),
            ("manifest_without_display", no_display),
            ("manifest_alt_control", bidi),
        ]
    };
    for (name, set_bytes) in raw_cases {
        let record = manifest_record(&set_bytes)?;
        let forged = forge_manifest(&paste.paste, &revision, &record, name)?;
        out.push(negative(
            name,
            "open_manifest",
            paste.paste.open_manifest(&forged, &revision, PASTE_CAP).err().unwrap_or(Error::Decrypt),
            &json!({ "armored": armor(&forged), "fragment": paste.fragment, "paste_envelope_id_hex": hex(&revision) }),
        ));
    }
    let mut record = manifest_record(&set.encode(PASTE_CAP)?)?;
    let last = record.len() - 1;
    record[last] = 1;
    let forged = forge_manifest(&paste.paste, &revision, &record, "manifest_record_padding")?;
    out.push(negative(
        "manifest_record_padding",
        "open_manifest",
        paste.paste.open_manifest(&forged, &revision, PASTE_CAP).err().unwrap_or(Error::Decrypt),
        &json!({ "armored": armor(&forged), "fragment": paste.fragment, "paste_envelope_id_hex": hex(&revision) }),
    ));
    out.push(negative(
        "manifest_alt_too_long",
        "normalize_alt",
        crate::photo::normalize_alt(&"a".repeat(281))
            .err()
            .unwrap_or(Error::Input(InputError::Manifest)),
        &json!({ "alt": "a".repeat(281) }),
    ));
    out.push(negative(
        "manifest_alt_bidi",
        "normalize_alt",
        crate::photo::normalize_alt("left\u{202E}right")
            .err()
            .unwrap_or(Error::Input(InputError::Manifest)),
        &json!({ "alt": "left\u{202E}right" }),
    ));
    out.push(negative(
        "manifest_as_paste",
        "validate",
        crate::format::validate_envelope(&manifest)
            .err()
            .map_or(Error::Decrypt, Error::Invalid),
        &json!({ "armored": armor(&manifest) }),
    ));
    out.push(negative(
        "paste_as_manifest",
        "validate_manifest",
        crate::photo::validate_manifest(&paste.envelope)
            .err()
            .map_or(Error::Decrypt, Error::Invalid),
        &json!({ "base": paste.case.name }),
    ));
    out.push(negative(
        "photo_as_manifest",
        "validate_manifest",
        crate::photo::validate_manifest(&sealed[0].envelopes[0])
            .err()
            .map_or(Error::Decrypt, Error::Invalid),
        &json!({ "armored": armor(&sealed[0].envelopes[0]) }),
    ));
    out.push(negative(
        "manifest_as_photo",
        "validate_photo",
        validate_photo(&manifest)
            .err()
            .map_or(Error::Decrypt, Error::Invalid),
        &json!({ "armored": armor(&manifest) }),
    ));
    Ok(out)
}

fn forge_manifest(
    paste: &PasteKey,
    revision: &Id,
    record: &[u8],
    name: &str,
) -> Result<Vec<u8>, Error> {
    let random = manifest_random("photos_forged", name);
    let header = crate::photo::ManifestHeader {
        paste_envelope_id: *revision,
        manifest_salt: random.manifest_salt,
        nonce: random.nonce,
        body_len: u32::try_from(record.len()).map_err(|_| Error::Decrypt)?,
    }
    .encode();
    let keys = paste.manifest_keys(&header)?;
    let commit = hmac(&keys.commit, &[Label::ManifestCommit.tag(), &header])?;
    let ciphertext = seal_record(
        &keys.read,
        &random.nonce,
        &record_aad(Label::Manifest, &header),
        record,
    )?;
    let mut out = header.to_vec();
    push_field(&mut out, TAG_COMMIT, &commit);
    push_field(&mut out, crate::photo::TAG_MANIFEST, &ciphertext);
    Ok(out)
}

pub(super) fn generate(built: &BTreeMap<&'static str, Built>) -> Result<(Value, Value), Error> {
    let (key_case, key_sealed) =
        positive(paste_case(built, "key_unicode")?, "photos_key", &["a", "b"])?;
    let (passphrase_case, _) = positive(
        paste_case(built, "key_passphrase_min")?,
        "photos_key_passphrase",
        &["b", "c"],
    )?;
    let revision = second_revision(built, &key_sealed)?;
    let (review_case, review_negatives) = review(&key_sealed)?;
    let small = &key_sealed[1].envelopes[0];
    let mut negatives = structure_negatives(small);
    negatives.extend(opening_negatives(&root_for("photos_key")?, &key_sealed)?);
    negatives.extend(manifest_negatives(built, &key_sealed)?);
    negatives.extend(review_negatives);
    let (large_case, compared) = large()?;
    Ok((
        json!({
            "description": "E2E-V2 §26 photo vectors. Images are opaque to this layer: each is the 32-byte block repeat_hex repeated to `bytes`. Keys, salts, nonces and padding fill come from the SHA-256 counter construction of this file. Every positive case reseals byte for byte; every negative case is refused with its code.",
            "positive": [key_case, passphrase_case],
            "second_revision": revision,
            "padding": padding(&key_sealed)?,
            "review": review_case,
            "message": message()?,
            "large": large_case,
            "negative": negatives,
        }),
        compared,
    ))
}
