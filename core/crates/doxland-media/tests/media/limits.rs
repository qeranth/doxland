use doxland_media::fixtures::{self, JpegColour, PngOptions};
use doxland_media::frame::{REQUEST_HEAD_LEN, REQUEST_MAGIC, VERSION};
use doxland_media::limits::{MEDIA_MAX_INPUT, MEDIA_MAX_PIXELS};
use doxland_media::{Op, Request, Role, Status};

use super::common::{corpus, photo, refused, status};

#[test]
fn every_limit_is_refused_with_its_status() {
    assert_eq!(refused(&fixtures::over_dimension_limit()), Status::Pixels);
    assert_eq!(refused(&fixtures::over_pixel_limit()), Status::Pixels);
    assert_eq!(refused(&fixtures::too_many_frames()), Status::Pixels);
    assert_eq!(refused(&fixtures::too_many_scans()), Status::Pixels);
}

#[test]
fn the_host_pixel_cap_applies() {
    let input = fixtures::png(&fixtures::gradient(100, 100), PngOptions::default());
    let mut request = Request::new(Op::Probe, None, &input);
    request.max_pixels = 9_999;
    assert_eq!(
        status(&doxland_media::run(&request.encode().unwrap())),
        Status::Pixels
    );
    request.max_pixels = 10_000;
    assert_eq!(
        status(&doxland_media::run(&request.encode().unwrap())),
        Status::Ok
    );
}

#[test]
fn oversized_input_is_refused_before_anything_else() {
    let input = fixtures::oversized();
    assert!(input.len() > MEDIA_MAX_INPUT as usize);
    let mut frame = REQUEST_MAGIC.to_vec();
    frame.extend_from_slice(&[VERSION, Op::Probe.code(), 0, 0]);
    frame.extend_from_slice(&MEDIA_MAX_INPUT.to_be_bytes());
    frame.extend_from_slice(&MEDIA_MAX_PIXELS.to_be_bytes());
    frame.extend_from_slice(&0u16.to_be_bytes());
    frame.extend_from_slice(&u32::try_from(input.len()).unwrap().to_be_bytes());
    assert_eq!(frame.len(), REQUEST_HEAD_LEN);
    frame.extend_from_slice(&input);
    assert_eq!(status(&doxland_media::run(&frame)), Status::TooLarge);
    assert_eq!(
        Request::new(Op::Probe, None, &input).encode().err(),
        Some(Status::TooLarge)
    );
}

#[test]
fn truncated_and_malformed_files_are_decode_failures() {
    for (name, input) in corpus() {
        let cut = fixtures::truncated(&input);
        let got = refused(&cut);
        assert!(
            matches!(got, Status::Decode | Status::Trailing),
            "{name}: {got}"
        );
    }
    let png = fixtures::png(&photo(), PngOptions::default());
    assert_eq!(refused(&fixtures::malformed(&png)), Status::Decode);
    let mut gif = fixtures::gif(&[fixtures::bars(120, 80)], &[0], None);
    let screen = 13 + doxland_media::probe::gif_palette_len(gif[10]);
    gif[screen] = 0x00;
    assert_eq!(refused(&gif), Status::Decode);
    assert_eq!(refused(&fixtures::magic_mismatch()), Status::Decode);
}

#[test]
fn bytes_after_the_container_are_refused() {
    for (name, input) in corpus() {
        assert_eq!(
            refused(&fixtures::with_trailing(&input)),
            Status::Trailing,
            "{name}"
        );
    }
    let jpeg = fixtures::jpeg(&photo(), 80, false, JpegColour::Rgb, None, 1);
    let mut two = jpeg.clone();
    two.extend_from_slice(&jpeg);
    assert_eq!(refused(&two), Status::Trailing);
}

#[test]
fn markup_vector_and_unsupported_formats_are_refused() {
    for input in [
        fixtures::svg(),
        fixtures::bmp(),
        fixtures::heic(),
        fixtures::avif(),
        b"%PDF-1.7\n".to_vec(),
        Vec::from(&b"<html><body>photo</body></html>"[..]),
    ] {
        assert_eq!(refused(&input), Status::Format);
    }
    let arithmetic = {
        let mut out = fixtures::jpeg(&photo(), 80, false, JpegColour::Rgb, None, 1);
        let sof = out.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        out[sof + 1] = 0xC9;
        out
    };
    assert_eq!(refused(&arithmetic), Status::Format);
}

#[test]
fn malformed_request_frames_are_options_failures() {
    let input = fixtures::png(&photo(), PngOptions::default());
    let good = fixtures::request(Op::Transcode, Some(Role::ProtectedPhoto), &input);
    for at in [0usize, 4, 5, 6, 7, 16, 18] {
        let mut bad = good.clone();
        bad[at] = bad[at].wrapping_add(0x55);
        assert_eq!(status(&doxland_media::run(&bad)), Status::Options, "{at}");
    }
    assert_eq!(status(&doxland_media::run(&good[..10])), Status::Options);
    assert_eq!(status(&doxland_media::run(&[])), Status::Options);
}
