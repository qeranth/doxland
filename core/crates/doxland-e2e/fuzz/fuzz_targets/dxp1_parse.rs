#![no_main]

use std::sync::LazyLock;

use doxland_e2e::photo::{
    KIND_PHOTO_REVIEW, PHOTO_FIXED_LEN, PhotoRoot, photo_envelope_id, review_photo,
    validate_manifest, validate_photo,
};
use doxland_e2e::{ReviewToken, body_ciphertext_len, validate_envelope};
use libfuzzer_sys::fuzz_target;

static ROOT: LazyLock<PhotoRoot> =
    LazyLock::new(|| PhotoRoot::new([0x5a; 32]).expect("fixed root"));

fuzz_target!(|bytes: &[u8]| {
    match validate_photo(bytes) {
        Ok(photo) => {
            assert_eq!(photo.header.encode().as_slice(), photo.header_bytes());
            assert_eq!(
                bytes.len(),
                PHOTO_FIXED_LEN + body_ciphertext_len(photo.header.body_len_usize())
            );
            assert_eq!(photo.id(), photo_envelope_id(bytes));
            assert!(validate_manifest(bytes).is_err());
            assert!(validate_envelope(bytes).is_err());
            assert!(ROOT.open_variant(bytes, &photo.id()).is_err());
        }
        Err(invalid) => {
            assert!(!invalid.code().is_empty());
            assert!(ROOT.open_variant(bytes, &photo_envelope_id(bytes)).is_err());
        }
    }
    let mut token = b"DXR2\x03".to_vec();
    token.extend_from_slice(&photo_envelope_id(bytes));
    token.extend_from_slice(&[0x11; 32]);
    let parsed = ReviewToken::parse(&doxland_e2e::armor(&token)).expect("well-formed token");
    assert_eq!(parsed.kind(), KIND_PHOTO_REVIEW);
    assert!(review_photo(&parsed, bytes).is_err());
});
