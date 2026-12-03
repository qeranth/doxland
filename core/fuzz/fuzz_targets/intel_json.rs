#![no_main]

use doxland_intel::Document;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(document) = Document::from_json(text) {
        assert!(document.validate().is_ok());
        assert_eq!(document.to_json(), text);
    }
});
