#![no_main]

use doxland_seal::search::{self, QUERY_TERMS_MAX, parse_query};
use doxland_seal::similar;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let query = parse_query(text);
    assert!(query.all_terms().len() <= QUERY_TERMS_MAX);
    for term in query.all_terms() {
        assert!(!term.is_empty());
        assert!(!term.contains(char::is_whitespace));
        assert!(!term.contains('"'));
    }
    assert!(query.groups.iter().all(|group| !group.is_empty()));
    let trigrams = search::trigrams(text);
    assert!(trigrams.windows(2).all(|w| w[0] < w[1]));
    assert!(trigrams.iter().all(|t| t.chars().count() == 3));
    let bigrams = search::bigrams(text);
    assert!(bigrams.iter().all(|b| b.chars().count() == 2));
    let normalised = similar::normalise(text);
    assert!(normalised.len() <= similar::WINDOW_BYTES * 3);
    assert!(!normalised.starts_with(' ') && !normalised.ends_with(' '));
    let _ = similar::shingles(&normalised);
});
