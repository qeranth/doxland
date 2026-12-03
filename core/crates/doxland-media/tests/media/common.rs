use doxland_media::fixtures::{self, JpegColour, PngColour, PngOptions};
use doxland_media::frame::{RESPONSE_MAGIC, Status};
use doxland_media::pixels::Image;
use doxland_media::response::{self, AsciiArt, ProbeInfo, Stripped};
use doxland_media::{Op, Request, Role, Transcoded};

pub fn status(response: &[u8]) -> Status {
    assert_eq!(&response[..4], &RESPONSE_MAGIC);
    Status::from_code(response[5]).unwrap()
}

pub fn probe(input: &[u8]) -> Result<ProbeInfo, Status> {
    response::parse_probe(&doxland_media::run(&fixtures::request(
        Op::Probe,
        None,
        input,
    )))
}

pub fn strip(input: &[u8]) -> Result<Stripped, Status> {
    response::parse_strip(&doxland_media::run(&fixtures::request(
        Op::Strip,
        None,
        input,
    )))
}

pub fn transcode(role: Role, input: &[u8]) -> Result<Transcoded, Status> {
    let out = doxland_media::run(&fixtures::request(Op::Transcode, Some(role), input));
    response::parse_transcode(&out, role)
}

pub fn transcode_public(input: &[u8], orientation: u8) -> Result<Transcoded, Status> {
    let out = doxland_media::run(&fixtures::public_request(input, orientation));
    response::parse_transcode(&out, Role::PublicPhoto)
}

pub fn ascii(input: &[u8], cols: u16) -> Result<AsciiArt, Status> {
    let mut request = Request::new(Op::Ascii, None, input);
    request.cols = cols;
    let frame = request.encode()?;
    response::parse_ascii(&doxland_media::run(&frame), cols)
}

pub fn refused(input: &[u8]) -> Status {
    status(&doxland_media::run(&fixtures::request(
        Op::Transcode,
        Some(Role::PublicPhoto),
        input,
    )))
}

pub fn photo() -> Image {
    fixtures::noise(320, 240, "common photo")
}

pub fn alpha_photo() -> Image {
    fixtures::shapes(300, 200, true)
}

fn png_corpus() -> Vec<(String, Vec<u8>)> {
    let small = fixtures::gradient(97, 61);
    let alpha = alpha_photo();
    let png = |name: &str, image: &Image, options: PngOptions<'_>| {
        (name.to_owned(), fixtures::png(image, options))
    };
    vec![
        png("png-rgb", &small, PngOptions::default()),
        png(
            "png-rgba16-interlaced",
            &alpha,
            PngOptions {
                colour: PngColour::Rgba,
                sixteen: true,
                interlaced: true,
                ..PngOptions::default()
            },
        ),
        png(
            "png-grey-alpha",
            &alpha,
            PngOptions {
                colour: PngColour::GreyAlpha,
                ..PngOptions::default()
            },
        ),
        png(
            "png-palette",
            &fixtures::bars(160, 90),
            PngOptions {
                colour: PngColour::Palette,
                ..PngOptions::default()
            },
        ),
        png(
            "png-grey16",
            &small,
            PngOptions {
                colour: PngColour::Grey,
                sixteen: true,
                ..PngOptions::default()
            },
        ),
    ]
}

pub fn corpus() -> Vec<(String, Vec<u8>)> {
    let photo = photo();
    let small = fixtures::gradient(97, 61);
    let alpha = alpha_photo();
    let named = |name: &str, bytes: Vec<u8>| (name.to_owned(), bytes);
    let mut out = vec![
        named(
            "jpeg-baseline",
            fixtures::jpeg(&photo, 85, false, JpegColour::Rgb, None, 1),
        ),
        named(
            "jpeg-progressive",
            fixtures::jpeg(&photo, 85, true, JpegColour::Rgb, None, 1),
        ),
        named(
            "jpeg-grey",
            fixtures::jpeg(&small, 90, false, JpegColour::Grey, None, 1),
        ),
        named(
            "jpeg-cmyk",
            fixtures::jpeg(&small, 90, false, JpegColour::Cmyk, None, 1),
        ),
        named(
            "jpeg-secondary-image",
            fixtures::with_secondary_image(&photo, &fixtures::gradient(80, 60)),
        ),
        named("webp-lossless", fixtures::webp_lossless(&small)),
        named("webp-alpha", fixtures::webp_lossless(&alpha)),
        named("webp-extended", fixtures::webp_extended(&small, None, 1)),
        named(
            "gif-still",
            fixtures::gif(&[fixtures::bars(120, 80)], &[0], None),
        ),
        named(
            "gif-animated",
            fixtures::gif(
                &[
                    fixtures::bars(120, 80),
                    fixtures::gradient(120, 80),
                    fixtures::shapes(120, 80, true),
                ],
                &[10, 20, 30],
                None,
            ),
        ),
    ];
    out.extend(png_corpus());
    out
}
