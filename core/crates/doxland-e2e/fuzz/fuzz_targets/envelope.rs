#![no_main]

use std::sync::LazyLock;

use doxland_e2e::{
    Envelope, MasterKey, PasteKey, Protection, armor, dearmor, envelope_id, parse_comment,
    parse_paste, validate_envelope,
};
use libfuzzer_sys::fuzz_target;
use zeroize::Zeroizing;

static KEY: LazyLock<PasteKey> = LazyLock::new(|| {
    let master = MasterKey::new(Zeroizing::new([0x5a; 32]));
    PasteKey::create(&Protection::Key(&master), [0xa5; 32]).expect("fixed key")
});

fuzz_target!(|bytes: &[u8]| {
    let armored = armor(bytes);
    if bytes.len() <= doxland_e2e::PASTE_ENVELOPE_MAX {
        assert_eq!(dearmor(&armored).as_deref(), Ok(bytes));
    }
    match validate_envelope(bytes) {
        Ok(Envelope::Paste(paste)) => {
            assert_eq!(parse_paste(bytes), Ok(paste));
            assert_eq!(paste.header.encode().as_slice(), paste.header_bytes());
            assert_eq!(paste.id(), envelope_id(bytes));
            assert_eq!(
                paste.bytes().len(),
                doxland_e2e::PASTE_FIXED_LEN
                    + doxland_e2e::body_ciphertext_len(paste.header.body_len_usize())
            );
            assert!(parse_comment(bytes).is_err());
            assert!(KEY.open(bytes, 0).is_err());
            assert!(KEY.verify_history(&[Some(bytes)]).is_err());
        }
        Ok(Envelope::Comment(comment)) => {
            assert_eq!(parse_comment(bytes), Ok(comment));
            assert_eq!(comment.header.encode().as_slice(), comment.header_bytes());
            assert!(parse_paste(bytes).is_err());
            assert!(KEY.open_comment(bytes).is_err());
        }
        Err(invalid) => {
            assert!(parse_paste(bytes).is_err());
            assert!(parse_comment(bytes).is_err());
            assert!(!invalid.code().is_empty());
            assert!(KEY.open(bytes, 0).is_err());
        }
    }
});
