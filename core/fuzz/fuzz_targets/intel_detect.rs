#![no_main]

use doxland_intel::{detect_syntax, language};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let (title, content) = text.split_once('\u{0}').unwrap_or(("", &text));
    let found = detect_syntax(title, content);
    assert!(language(found.syntax).is_some());
    assert!(found.confidence <= 100);
    assert_eq!(detect_syntax(title, content), found);
});
