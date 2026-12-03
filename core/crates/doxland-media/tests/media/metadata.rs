use doxland_media::fixtures::{self, JpegColour, Planted, PngColour, PngOptions};
use doxland_media::{Op, Role};

use super::common::{photo, strip, transcode};

fn planted_inputs(planted: &Planted) -> Vec<(&'static str, Vec<u8>)> {
    let image = photo();
    vec![
        (
            "jpeg",
            fixtures::jpeg(&image, 88, true, JpegColour::Rgb, Some(planted), 6),
        ),
        (
            "png",
            fixtures::png(
                &image,
                PngOptions {
                    colour: PngColour::Rgb,
                    planted: Some(planted),
                    orientation: 8,
                    ..PngOptions::default()
                },
            ),
        ),
        ("webp", fixtures::webp_extended(&image, Some(planted), 3)),
        (
            "gif",
            fixtures::gif(&[fixtures::bars(160, 120)], &[0], Some(planted)),
        ),
    ]
}

#[test]
fn planted_markers_are_present_in_the_inputs() {
    let planted = Planted::new("markers present");
    for (name, input) in planted_inputs(&planted) {
        assert!(!planted.found_in(&input).is_empty(), "{name}");
    }
}

#[test]
fn no_planted_marker_survives_strip_or_transcode() {
    let planted = Planted::new("metadata markers");
    for (name, input) in planted_inputs(&planted) {
        let stripped = strip(&input).unwrap();
        assert_eq!(
            planted.found_in(&stripped.bytes),
            Vec::<String>::new(),
            "{name} strip"
        );
        for role in [Role::ProtectedPhoto, Role::PublicPhoto, Role::MessagePhoto] {
            let out = transcode(role, &input).unwrap();
            for variant in &out.variants {
                assert_eq!(
                    planted.found_in(&variant.bytes),
                    Vec::<String>::new(),
                    "{name}"
                );
                assert!(!variant.bytes.windows(4).any(|w| w == b"Exif"), "{name}");
                assert!(!variant.bytes.windows(4).any(|w| w == b"ICC_"), "{name}");
                assert!(!variant.bytes.windows(4).any(|w| w == b"XMP "), "{name}");
            }
        }
        let raw = doxland_media::run(&fixtures::request(Op::Probe, None, &input));
        assert_eq!(planted.found_in(&raw), Vec::<String>::new(), "{name} probe");
    }
}

#[test]
fn the_orientation_is_the_only_field_read() {
    let planted = Planted::new("orientation read");
    for (name, input) in planted_inputs(&planted) {
        let stripped = strip(&input).unwrap();
        let expected = match name {
            "jpeg" => 6,
            "png" => 8,
            "webp" => 3,
            _ => 1,
        };
        assert_eq!(stripped.orientation, expected, "{name}");
    }
}
