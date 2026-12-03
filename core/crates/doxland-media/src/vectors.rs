use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::fixtures::{self, JpegColour, Planted, PngColour, PngOptions};
use crate::frame::{Op, Request, Role, Status};
use crate::hash::DCT;
use crate::limits::Variant;
use crate::response;

const INLINE_MAX: usize = 2_048;

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        let symbols = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (at, symbol) in symbols.iter().enumerate() {
            if at <= chunk.len() {
                out.push(char::from(ALPHABET[usize::try_from(*symbol).unwrap_or(0)]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn summary(op: Op, role: Option<Role>, out: &[u8], cols: u16) -> Value {
    let status = response::status(out).unwrap_or(Status::Options);
    let mut entry = json!({
        "status": status.name(),
        "response_len": out.len(),
        "response_sha256": sha(out),
    });
    if status != Status::Ok {
        return entry;
    }
    let detail = match (op, role) {
        (Op::Probe, _) => response::parse_probe(out).ok().map(|info| {
            json!({
                "format": info.format.code(),
                "width": info.width,
                "height": info.height,
                "frames": info.frames,
                "alpha": info.alpha,
                "orientation": info.orientation,
                "container_len": info.container_len,
            })
        }),
        (Op::Strip, _) => response::parse_strip(out).ok().map(|stripped| {
            json!({
                "format": stripped.format.code(),
                "orientation": stripped.orientation,
                "len": stripped.bytes.len(),
                "sha256": sha(&stripped.bytes),
            })
        }),
        (Op::Ascii, _) => response::parse_ascii(out, cols)
            .ok()
            .map(|art| json!({ "cols": art.cols, "rows": art.rows, "text": art.text })),
        (Op::Transcode, Some(role)) => response::parse_transcode(out, role).ok().map(|done| {
            json!({
                "content_type": done.content_type.code(),
                "width": done.width,
                "height": done.height,
                "pixel_digest": hex::encode(done.pixel_digest),
                "phash": format!("{:016x}", done.phash),
                "doc_score": done.doc_score,
                "variants": done.variants.iter().map(|item| json!({
                    "variant": item.variant.wire_code(),
                    "name": item.variant.name(),
                    "width": item.width,
                    "height": item.height,
                    "len": item.bytes.len(),
                    "sha256": sha(&item.bytes),
                    "bytes": (item.bytes.len() <= INLINE_MAX).then(|| b64(&item.bytes)),
                })).collect::<Vec<_>>(),
            })
        }),
        (Op::Transcode, None) => None,
    };
    if let (Some(detail), Some(object)) = (detail, entry.as_object_mut()) {
        object.insert("result".to_owned(), detail);
    }
    entry
}

fn case(name: &str, request: &Request<'_>) -> Value {
    let frame = request.encode().unwrap_or_default();
    let out = crate::run(&frame);
    json!({
        "name": name,
        "op": request.op.code(),
        "role": request.role.map_or(0, Role::code),
        "orientation": request.orientation,
        "cols": request.cols,
        "request": b64(&frame),
        "expect": summary(request.op, request.role, &out, request.cols),
    })
}

fn inputs() -> Vec<(&'static str, Vec<u8>)> {
    let photo = fixtures::noise(400, 300, "vector photo");
    let small = fixtures::gradient(160, 100);
    let alpha = fixtures::shapes(360, 240, true);
    let planted = Planted::new("vector markers");
    vec![
        (
            "jpeg-baseline",
            fixtures::jpeg(&photo, 85, false, JpegColour::Rgb, None, 1),
        ),
        (
            "jpeg-progressive-rotated",
            fixtures::jpeg(&photo, 80, true, JpegColour::Rgb, Some(&planted), 6),
        ),
        (
            "jpeg-grey",
            fixtures::jpeg(&small, 90, false, JpegColour::Grey, None, 1),
        ),
        (
            "jpeg-cmyk",
            fixtures::jpeg(&small, 90, false, JpegColour::Cmyk, None, 1),
        ),
        (
            "jpeg-secondary-image",
            fixtures::with_secondary_image(&small, &fixtures::gradient(32, 24)),
        ),
        (
            "png-rgb",
            fixtures::png(&fixtures::bars(400, 120), PngOptions::default()),
        ),
        (
            "png-rgba16-interlaced",
            fixtures::png(
                &alpha,
                PngOptions {
                    colour: PngColour::Rgba,
                    sixteen: true,
                    interlaced: true,
                    ..PngOptions::default()
                },
            ),
        ),
        (
            "png-palette-planted",
            fixtures::png(
                &fixtures::bars(200, 100),
                PngOptions {
                    colour: PngColour::Palette,
                    planted: Some(&planted),
                    orientation: 8,
                    ..PngOptions::default()
                },
            ),
        ),
        ("webp-lossless", fixtures::webp_lossless(&small)),
        (
            "webp-extended-alpha",
            fixtures::webp_extended(&alpha, Some(&planted), 3),
        ),
        (
            "gif-animated",
            fixtures::gif(
                &[fixtures::bars(120, 80), fixtures::gradient(120, 80)],
                &[10, 10],
                Some(&planted),
            ),
        ),
    ]
}

fn refusals() -> Vec<(&'static str, Vec<u8>)> {
    let jpeg = fixtures::jpeg(
        &fixtures::gradient(64, 48),
        80,
        false,
        JpegColour::Rgb,
        None,
        1,
    );
    vec![
        ("over the dimension limit", fixtures::over_dimension_limit()),
        ("over the pixel limit", fixtures::over_pixel_limit()),
        ("too many scans", fixtures::too_many_scans()),
        ("truncated", fixtures::truncated(&jpeg)),
        ("magic and body disagreeing", fixtures::magic_mismatch()),
        ("trailing bytes", fixtures::with_trailing(&jpeg)),
        ("svg", fixtures::svg()),
        ("bmp", fixtures::bmp()),
        ("heic", fixtures::heic()),
        ("avif", fixtures::avif()),
        (
            "animated webp",
            fixtures::webp_animated(
                &[fixtures::gradient(16, 16), fixtures::bars(16, 16)],
                &[50, 50],
            ),
        ),
    ]
}

fn weights() -> Vec<Value> {
    [(1000u32, 320u32), (320, 213), (37, 37), (64, 384), (3, 1)]
        .into_iter()
        .filter_map(|(input, output)| {
            crate::resample::weights(input, output).ok().map(|taps| {
                json!({
                    "input": input,
                    "output": output,
                    "count": taps.count,
                    "first": taps.first,
                    "weights": taps.weights,
                })
            })
        })
        .collect()
}

pub fn vectors() -> Value {
    let mut cases = Vec::new();
    for (name, input) in inputs() {
        cases.push(case(
            &format!("{name} probe"),
            &Request::new(Op::Probe, None, &input),
        ));
        cases.push(case(
            &format!("{name} strip"),
            &Request::new(Op::Strip, None, &input),
        ));
        for role in [Role::ProtectedPhoto, Role::PublicPhoto] {
            cases.push(case(
                &format!("{name} transcode {}", role.code()),
                &Request::new(Op::Transcode, Some(role), &input),
            ));
        }
        let mut ascii = Request::new(Op::Ascii, None, &input);
        ascii.cols = 64;
        cases.push(case(&format!("{name} ascii"), &ascii));
    }
    let rotated = fixtures::jpeg(
        &fixtures::gradient(400, 240),
        85,
        false,
        JpegColour::Rgb,
        None,
        1,
    );
    let mut public = Request::new(Op::Transcode, Some(Role::PublicPhoto), &rotated);
    public.orientation = 6;
    cases.push(case(
        "stripped jpeg with orientation 6 from the client",
        &public,
    ));
    let message = Request::new(Op::Transcode, Some(Role::MessagePhoto), &rotated);
    cases.push(case("message photo", &message));
    let refused: Vec<Value> = refusals()
        .into_iter()
        .map(|(name, input)| {
            case(
                name,
                &Request::new(Op::Transcode, Some(Role::PublicPhoto), &input),
            )
        })
        .collect();
    json!({
        "version": 1,
        "module": "doxland-media",
        "variants": Variant::ALL.iter().map(|v| json!({
            "name": v.name(),
            "wire": v.wire_code(),
            "db": v.db_code(),
            "edge": v.edge(),
            "byte_cap": v.byte_cap(),
            "quality": v.quality(),
            "progressive": v.progressive(),
        })).collect::<Vec<_>>(),
        "cases": cases,
        "refusals": refused,
        "resampler": weights(),
        "dct": DCT.iter().map(|row| row.to_vec()).collect::<Vec<_>>(),
    })
}
