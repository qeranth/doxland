use doxland_media::fixtures::{self, JpegColour, PngColour, PngOptions};
use doxland_media::limits::{ContentType, Format, Variant, plan};
use doxland_media::{Role, Status};

use super::common::{ascii, corpus, photo, probe, strip, transcode, transcode_public};

#[test]
fn every_accepted_format_transcodes_in_every_role() {
    for (name, input) in corpus() {
        let probed = probe(&input).unwrap_or_else(|status| panic!("{name}: {status}"));
        for role in [Role::ProtectedPhoto, Role::PublicPhoto, Role::MessagePhoto] {
            let out = transcode(role, &input).unwrap_or_else(|status| panic!("{name}: {status}"));
            assert_eq!(
                (out.width, out.height),
                (probed.width, probed.height),
                "{name}"
            );
            assert_eq!(
                out.variants.len(),
                plan(out.width, out.height).len(),
                "{name}"
            );
            for variant in &out.variants {
                let again = probe(&variant.bytes).unwrap();
                assert_eq!(
                    (again.width, again.height),
                    (variant.width, variant.height),
                    "{name}"
                );
                assert_eq!(again.frames, 1);
                assert_eq!(
                    again.format,
                    match out.content_type {
                        ContentType::Jpeg => Format::Jpeg,
                        ContentType::Webp => Format::Webp,
                    },
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn photographs_become_jpeg_and_graphics_or_transparency_lossless_webp() {
    let photo_jpeg = fixtures::jpeg(&photo(), 85, false, JpegColour::Rgb, None, 1);
    assert_eq!(
        transcode(Role::PublicPhoto, &photo_jpeg)
            .unwrap()
            .content_type,
        ContentType::Jpeg
    );
    let graphic = fixtures::png(&fixtures::bars(400, 200), PngOptions::default());
    assert_eq!(
        transcode(Role::PublicPhoto, &graphic).unwrap().content_type,
        ContentType::Webp
    );
    let busy = fixtures::png(
        &fixtures::noise(400, 300, "busy png"),
        PngOptions::default(),
    );
    assert_eq!(
        transcode(Role::PublicPhoto, &busy).unwrap().content_type,
        ContentType::Jpeg
    );
    let clear = fixtures::png(
        &fixtures::shapes(400, 300, true),
        PngOptions {
            colour: PngColour::Rgba,
            ..PngOptions::default()
        },
    );
    let out = transcode(Role::ProtectedPhoto, &clear).unwrap();
    assert_eq!(out.content_type, ContentType::Webp);
    let bars_jpeg = fixtures::jpeg(
        &fixtures::bars(400, 200),
        90,
        false,
        JpegColour::Rgb,
        None,
        1,
    );
    assert_eq!(
        transcode(Role::PublicPhoto, &bars_jpeg)
            .unwrap()
            .content_type,
        ContentType::Jpeg
    );
}

#[test]
fn large_sources_get_every_variant_at_its_edge() {
    let input = fixtures::jpeg(
        &fixtures::gradient(3000, 2000),
        80,
        false,
        JpegColour::Rgb,
        None,
        1,
    );
    let out = transcode(Role::ProtectedPhoto, &input).unwrap();
    let sizes: Vec<(Variant, u32, u32)> = out
        .variants
        .iter()
        .map(|item| (item.variant, item.width, item.height))
        .collect();
    assert_eq!(
        sizes,
        vec![
            (Variant::Thumb, 320, 213),
            (Variant::Display, 1600, 1067),
            (Variant::Full, 3000, 2000),
            (Variant::Medium, 800, 533),
        ]
    );
}

#[test]
fn orientation_is_applied_to_the_pixels_and_forgotten() {
    let image = fixtures::gradient(120, 80);
    for orientation in 1..=8u16 {
        let input = fixtures::jpeg(&image, 90, false, JpegColour::Rgb, None, orientation);
        let probed = probe(&input).unwrap();
        assert_eq!(probed.orientation, u8::try_from(orientation).unwrap());
        let expected = if orientation >= 5 {
            (80, 120)
        } else {
            (120, 80)
        };
        assert_eq!((probed.width, probed.height), expected);
        let out = transcode(Role::ProtectedPhoto, &input).unwrap();
        assert_eq!((out.width, out.height), expected);
        let display = &out.variant(Variant::Display).unwrap().bytes;
        assert_eq!(probe(display).unwrap().orientation, 1);
    }
}

#[test]
fn stripping_is_lossless_and_keeps_the_orientation_apart() {
    for (name, input) in corpus() {
        let stripped = strip(&input).unwrap_or_else(|status| panic!("{name}: {status}"));
        assert!(stripped.bytes.len() <= input.len(), "{name}");
        let original = transcode(Role::PublicPhoto, &input).unwrap();
        let again = transcode_public(&stripped.bytes, stripped.orientation).unwrap();
        assert_eq!(original.pixel_digest, again.pixel_digest, "{name}");
        assert_eq!(original, again, "{name}");
        assert_eq!(probe(&stripped.bytes).unwrap().frames, 1, "{name}");
    }
    let rotated = fixtures::jpeg(&photo(), 85, false, JpegColour::Rgb, None, 6);
    let stripped = strip(&rotated).unwrap();
    assert_eq!(stripped.orientation, 6);
    assert_eq!(probe(&stripped.bytes).unwrap().orientation, 1);
    assert_eq!(
        transcode(Role::PublicPhoto, &rotated).unwrap(),
        transcode_public(&stripped.bytes, 6).unwrap()
    );
}

#[test]
fn only_the_first_frame_of_an_animation_is_kept() {
    let frames = [fixtures::bars(64, 48), fixtures::gradient(64, 48)];
    let animated = fixtures::gif(&frames, &[10, 10], None);
    let still = fixtures::gif(&frames[..1], &[0], None);
    assert_eq!(probe(&animated).unwrap().frames, 2);
    let a = transcode(Role::PublicPhoto, &animated).unwrap();
    let b = transcode(Role::PublicPhoto, &still).unwrap();
    assert_eq!(a.pixel_digest, b.pixel_digest);
    assert_eq!(a.variants, b.variants);
}

#[test]
fn animated_webp_is_refused_as_a_format() {
    let input = fixtures::webp_animated(
        &[fixtures::gradient(80, 60), fixtures::bars(80, 60)],
        &[100, 200],
    );
    assert_eq!(probe(&input).err(), Some(Status::Format));
}

#[test]
fn secondary_images_are_dropped() {
    let input = fixtures::with_secondary_image(&photo(), &fixtures::gradient(40, 30));
    let primary = fixtures::jpeg(&photo(), 85, false, JpegColour::Rgb, None, 1);
    assert_eq!(probe(&input).unwrap().container_len as usize, input.len());
    let stripped = strip(&input).unwrap();
    assert_eq!(stripped.bytes, strip(&primary).unwrap().bytes);
    assert!(!stripped.bytes.windows(4).any(|w| w == b"MPF\0"));
    assert_eq!(
        transcode(Role::PublicPhoto, &input).unwrap(),
        transcode(Role::PublicPhoto, &primary).unwrap()
    );
}

#[test]
fn protected_roles_compute_nothing_the_server_could_use() {
    let input = fixtures::jpeg(&photo(), 85, false, JpegColour::Rgb, None, 1);
    for role in [Role::ProtectedPhoto, Role::MessagePhoto] {
        let out = transcode(role, &input).unwrap();
        assert_eq!(out.pixel_digest, [0; 32]);
        assert_eq!(out.phash, 0);
        assert_eq!(out.doc_score, 0);
    }
    let public = transcode(Role::PublicPhoto, &input).unwrap();
    assert_ne!(public.pixel_digest, [0; 32]);
    assert_ne!(public.phash, 0);
}

#[test]
fn ascii_art_fills_the_requested_columns() {
    let input = fixtures::png(&fixtures::shapes(400, 300, false), PngOptions::default());
    for cols in [40u16, 80, 160] {
        let art = ascii(&input, cols).unwrap();
        assert_eq!(art.cols, cols);
        let lines: Vec<&str> = art.text.split('\n').collect();
        assert_eq!(lines.len(), usize::from(art.rows));
        assert!(lines.iter().all(|line| line.len() == usize::from(cols)));
    }
    assert_eq!(ascii(&input, 39).err(), Some(Status::Options));
}

#[test]
fn transcoding_is_deterministic() {
    for (name, input) in corpus().into_iter().take(6) {
        let a = doxland_media::run(&fixtures::request(
            doxland_media::Op::Transcode,
            Some(Role::PublicPhoto),
            &input,
        ));
        let b = doxland_media::run(&fixtures::request(
            doxland_media::Op::Transcode,
            Some(Role::PublicPhoto),
            &input,
        ));
        assert_eq!(a, b, "{name}");
    }
}
