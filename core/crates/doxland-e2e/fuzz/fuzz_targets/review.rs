#![no_main]

use doxland_e2e::{ReviewToken, review_comment, review_paste};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (&str, &[u8])| {
    let (text, bytes) = input;
    let Ok(token) = ReviewToken::parse(text) else {
        return;
    };
    assert_eq!(token.encode().as_str(), text);
    assert!(review_paste(&token, bytes).is_err());
    assert!(review_comment(&token, bytes).is_err());
    let again = ReviewToken::parse(&token.encode()).expect("an encoded token parses");
    assert_eq!(again.target(), token.target());
    assert_eq!(again.is_paste(), token.is_paste());
});
