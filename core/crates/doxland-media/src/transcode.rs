use crate::decode;
use crate::document;
use crate::encode;
use crate::frame::{MediaResult, Request, Status};
use crate::hash;
use crate::limits::{
    ContentType, Format, GRAPHIC_MAX_COLOURS, JPEG_QUALITY_FLOOR, JPEG_QUALITY_STEP, Variant, plan,
    target_size,
};
use crate::pixels::Image;
use crate::probe::Probe;
use crate::resample::resize;
use crate::response::{Encoded, Transcoded};

fn encode_jpeg(composited: &Image, variant: Variant) -> MediaResult<Vec<u8>> {
    let cap = variant.byte_cap();
    let mut quality = variant.quality();
    loop {
        let bytes = encode::jpeg(composited, quality, variant.progressive())?;
        if bytes.len() <= cap {
            return Ok(bytes);
        }
        if quality <= JPEG_QUALITY_FLOOR {
            return Err(Status::Output);
        }
        quality = quality
            .saturating_sub(JPEG_QUALITY_STEP)
            .max(JPEG_QUALITY_FLOOR);
    }
}

fn encode_webp(premultiplied: &Image) -> MediaResult<Vec<u8>> {
    if premultiplied.channels != 4 {
        return encode::webp(premultiplied);
    }
    let mut straight = premultiplied.try_clone()?;
    straight.unpremultiply();
    encode::webp(&straight)
}

enum Sized<'a> {
    Borrowed(&'a Image),
    Owned(Image),
}

impl Sized<'_> {
    fn image(&self) -> &Image {
        match self {
            Sized::Borrowed(image) => image,
            Sized::Owned(image) => image,
        }
    }
}

fn sized<'a>(
    working: &'a Image,
    display: Option<&'a Image>,
    width: u32,
    height: u32,
) -> MediaResult<Sized<'a>> {
    if (working.width, working.height) == (width, height) {
        return Ok(Sized::Borrowed(working));
    }
    if let Some(display) = display.filter(|image| (image.width, image.height) == (width, height)) {
        return Ok(Sized::Borrowed(display));
    }
    resize(working, width, height).map(Sized::Owned)
}

fn encode_variants(
    working: &Image,
    display: Option<&Image>,
    lossless: bool,
) -> MediaResult<(ContentType, Vec<Encoded>)> {
    let mut largest_first = plan(working.width, working.height);
    largest_first.sort_by_key(|&(variant, w, h)| {
        (
            core::cmp::Reverse(u64::from(w) * u64::from(h)),
            variant.wire_code(),
        )
    });
    let mut content = if lossless {
        ContentType::Webp
    } else {
        ContentType::Jpeg
    };
    'attempt: loop {
        let mut out = Vec::new();
        out.try_reserve_exact(largest_first.len())
            .map_err(|_| Status::Memory)?;
        for &(variant, width, height) in &largest_first {
            let source = sized(working, display, width, height)?;
            let bytes = match content {
                ContentType::Webp => {
                    let bytes = encode_webp(source.image())?;
                    if bytes.len() > variant.byte_cap() {
                        content = ContentType::Jpeg;
                        continue 'attempt;
                    }
                    bytes
                }
                ContentType::Jpeg => encode_jpeg(source.image(), variant)?,
            };
            out.push(Encoded {
                variant,
                width,
                height,
                bytes,
            });
        }
        out.sort_by_key(|encoded| encoded.variant.wire_code());
        return Ok((content, out));
    }
}

fn graphic_source(probe: &Probe) -> bool {
    match probe.format {
        Format::Png | Format::Gif => true,
        Format::Webp => probe.lossless,
        Format::Jpeg => false,
    }
}

pub fn transcode(request: &Request<'_>, probe: &Probe, orientation: u8) -> MediaResult<Transcoded> {
    let role = request.role.ok_or(Status::Options)?;
    let public = role.is_public();
    let oriented = decode::first_frame(request.input, probe)?.orient(orientation)?;
    let (width, height) = (oriented.width, oriented.height);
    let (pixel_digest, phash) = if public {
        (hash::pixel_digest(&oriented)?, hash::phash(&oriented)?)
    } else {
        ([0; 32], 0)
    };
    let lossless = oriented.channels == 4
        || (graphic_source(probe) && oriented.distinct_colours_at_most(GRAPHIC_MAX_COLOURS)?);
    let mut working = oriented;
    working.premultiply();
    let (doc_score, display) = if public {
        let (w, h) = target_size(width, height, Variant::Display.edge());
        let display = sized(&working, None, w, h)?;
        let score = document::score(&display.image().luma()?)?;
        match display {
            Sized::Owned(image) => (score, Some(image)),
            Sized::Borrowed(_) => (score, None),
        }
    } else {
        (0, None)
    };
    let (content_type, variants) = encode_variants(&working, display.as_ref(), lossless)?;
    Ok(Transcoded {
        content_type,
        width,
        height,
        pixel_digest,
        phash,
        doc_score,
        variants,
    })
}
