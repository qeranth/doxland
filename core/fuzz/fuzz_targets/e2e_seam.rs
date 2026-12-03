#![no_main]

use doxland_core::e2e::{
    ENVELOPE_VERSION, INVALID_ENVELOPE, ReviewTarget, check_create, check_envelope,
    check_review_token, parse_envelope_id, stored,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (&str, &str)| {
    let (raw, token) = input;
    match check_envelope(raw) {
        Ok(info) => {
            assert!(raw.len() <= doxland_store::CONTENT_MAX_BYTES);
            match check_create(&info, None) {
                Ok(Some(object)) => {
                    assert_eq!(info.revision, 0);
                    assert_eq!(stored(&object).map(|s| s.id), Some(info.envelope_id));
                }
                Ok(None) => panic!("a sealed create always stores an object"),
                Err(errors) => {
                    assert_ne!(info.revision, 0);
                    assert_eq!(errors, vec![("content", "envelope_chain")]);
                }
            }
        }
        Err(code) => assert!(code == INVALID_ENVELOPE || code == ENVELOPE_VERSION),
    }
    if let Some(id) = parse_envelope_id(token) {
        assert_eq!(doxland_core::crypto::b64url(&id), token);
    }
    assert!(check_review_token(token, ReviewTarget::Comment(Some(raw))).is_err());
    assert!(check_review_token(token, ReviewTarget::Paste(&[])).is_err());
});
