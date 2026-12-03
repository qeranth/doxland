#![no_main]

use doxland_core::crews::names::{
    NAME_MAX_CHARS, clean_description, clean_name, name_reserved, skeleton, tag_reserved,
};
use doxland_messages::text::{clean_text, is_valid_text};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(name) = clean_name(text) {
        assert!((3..=NAME_MAX_CHARS).contains(&name.chars().count()));
        assert_eq!(clean_name(&name).as_deref(), Ok(name.as_str()));
        let _ = name_reserved(&name, &[]);
    }
    if let Ok(description) = clean_description(text) {
        assert_eq!(
            clean_description(&description).as_deref(),
            Ok(description.as_str())
        );
    }
    let folded = skeleton(text);
    assert_eq!(skeleton(&folded), folded);
    let _ = tag_reserved(text, &[folded]);
    if let Ok(clean) = clean_text(text, false) {
        assert!(is_valid_text(&clean));
    }
});
