#![no_main]

use std::sync::LazyLock;

use doxland_e2e::photo::{
    MANIFEST_FIXED_LEN, PHOTO_MAX_COUNT, PhotoSet, parse_manifest_record, validate_manifest,
    validate_photo,
};
use doxland_e2e::{MasterKey, PasteKey, Protection, validate_envelope};
use libfuzzer_sys::fuzz_target;
use zeroize::Zeroizing;

static KEY: LazyLock<PasteKey> = LazyLock::new(|| {
    let master = MasterKey::new(Zeroizing::new([0x5a; 32]));
    PasteKey::create(&Protection::Key(&master), [0xa5; 32]).expect("fixed key")
});

fuzz_target!(|bytes: &[u8]| {
    match validate_manifest(bytes) {
        Ok(manifest) => {
            assert_eq!(manifest.header.encode().as_slice(), manifest.header_bytes());
            assert_eq!(
                bytes.len(),
                MANIFEST_FIXED_LEN + manifest.header.body_len_usize()
            );
            assert!(validate_photo(bytes).is_err());
            assert!(validate_envelope(bytes).is_err());
            assert!(
                KEY.open_manifest(bytes, &manifest.header.paste_envelope_id, PHOTO_MAX_COUNT)
                    .is_err()
            );
        }
        Err(invalid) => assert!(!invalid.code().is_empty()),
    }
    if let Some(set) = parse_manifest_record(bytes) {
        assert!(set.len() + 4 <= bytes.len());
    }
    if let Some(set) = PhotoSet::decode(bytes, PHOTO_MAX_COUNT) {
        let again = set.encode(PHOTO_MAX_COUNT).expect("a decoded set encodes");
        assert_eq!(again.as_slice(), bytes);
    }
});
