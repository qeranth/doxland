#![no_main]

use doxland_store::SearchMode;
use doxland_store::fuzzing::search_terms;
use doxland_store::snippet::{self, SegmentClass};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (String, String, bool)| {
    let (content, query, fts) = input;
    let mode = if fts {
        SearchMode::Fts
    } else {
        SearchMode::Fuzzy
    };
    let Some((text, bigrams, terms)) = search_terms(&query, mode) else {
        return;
    };
    assert!(text.split(' ').count() <= 8);
    assert!(bigrams.iter().all(|pair| pair.chars().count() == 2));
    assert!(terms.len() <= snippet::TERMS_MAX);
    let Some(segments) = snippet::build(&content, &terms, mode) else {
        return;
    };
    assert!(segments.len() <= snippet::SEGMENTS_MAX);
    let marks = segments
        .iter()
        .filter(|segment| segment.class == SegmentClass::Match)
        .count();
    assert!((1..=snippet::MARKS_MAX).contains(&marks));
    let body: usize = segments
        .iter()
        .filter(|segment| segment.text != "\u{2026}")
        .map(|segment| segment.text.chars().count())
        .sum();
    assert!(body <= snippet::WINDOW_MAX_CHARS);
    for segment in &segments {
        assert!(!segment.text.is_empty());
        assert!(!segment.text.chars().any(char::is_control));
        assert!(!segment.text.chars().any(|c| matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )));
    }
});
