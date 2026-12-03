#![no_main]

use doxland_store::social::{BANNER_COLUMNS_MAX, BANNER_LINES_MAX, check_banner};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if check_banner(text).is_ok() {
        assert!(text.len() <= 3900);
        let lines: Vec<&str> = text.split('\n').collect();
        assert!(lines.len() <= BANNER_LINES_MAX);
        for line in lines {
            assert!(line.chars().count() <= BANNER_COLUMNS_MAX);
            assert!(
                line.chars()
                    .all(|c| (' '..='~').contains(&c) || ('\u{2500}'..='\u{257F}').contains(&c))
            );
        }
        assert!(!text.trim().is_empty());
    }
});
