#![no_main]

use doxland_e2e::{
    Fragment, LinkSecret, Passphrase, ReviewToken, dearmor, open_text, parse_fragment,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (&str, &str, &str)| {
    let (text, link, pass) = input;
    let _ = dearmor(text);
    let _ = doxland_e2e::v1::validate(text);
    if let Ok(token) = ReviewToken::parse(text) {
        assert_eq!(
            ReviewToken::parse(&token.encode()).map(|t| t.target()),
            Ok(token.target())
        );
    }
    let fragment = parse_fragment(link).unwrap_or_else(|_| Fragment::default());
    if let Some(LinkSecret::Key(key)) = &fragment.secret {
        let again = parse_fragment(&doxland_e2e::key_fragment(key, fragment.pin.as_ref()));
        assert!(again.is_ok_and(|f| f.pin == fragment.pin));
    }
    if let Ok(passphrase) = Passphrase::new(pass) {
        assert!(passphrase.chars() <= pass.chars().count() * 3);
    }
    let _ = open_text(text, &fragment, None, 0);
});
