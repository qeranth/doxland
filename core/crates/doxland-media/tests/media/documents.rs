use doxland_media::fixtures::{self, JpegColour, PngOptions};
use doxland_media::{Role, document};

use super::common::transcode;

const THRESHOLD: u16 = 400;

#[test]
fn mrz_specimen_lines_have_icao_lengths() {
    assert!(fixtures::TD1_LINES.iter().all(|line| line.len() == 30));
    assert!(fixtures::TD3_LINES.iter().all(|line| line.len() == 44));
}

#[test]
fn synthetic_identity_documents_reach_the_threshold() {
    for (name, image) in fixtures::specimens() {
        let direct = document::score(&image.luma().unwrap()).unwrap();
        assert!(direct >= THRESHOLD, "{name}: {direct}");
        for input in [
            fixtures::png(&image, PngOptions::default()),
            fixtures::jpeg(&image, 90, true, JpegColour::Rgb, None, 1),
        ] {
            let out = transcode(Role::PublicPhoto, &input).unwrap();
            assert!(out.doc_score >= THRESHOLD, "{name}: {}", out.doc_score);
        }
    }
}

#[test]
fn the_card_shape_and_the_machine_readable_lines_both_count() {
    assert!(document::score(&fixtures::card_specimen().luma().unwrap()).unwrap() >= 700);
    assert_eq!(
        document::score(&fixtures::mrz_slip().luma().unwrap()).unwrap(),
        600
    );
}

#[test]
fn synthetic_non_documents_stay_below_the_threshold() {
    for (name, image) in fixtures::non_documents() {
        let score = document::score(&image.luma().unwrap()).unwrap();
        assert!(score < THRESHOLD, "{name}: {score}");
        let input = fixtures::jpeg(&image, 90, false, JpegColour::Rgb, None, 1);
        let out = transcode(Role::PublicPhoto, &input).unwrap();
        assert!(out.doc_score < THRESHOLD, "{name}: {}", out.doc_score);
    }
}

#[test]
fn protected_photos_are_never_scored() {
    let input = fixtures::png(&fixtures::card_specimen(), PngOptions::default());
    assert_eq!(
        transcode(Role::ProtectedPhoto, &input).unwrap().doc_score,
        0
    );
    assert_eq!(transcode(Role::MessagePhoto, &input).unwrap().doc_score, 0);
}
