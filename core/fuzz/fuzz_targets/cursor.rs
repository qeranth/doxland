#![no_main]

use doxland_store::fuzzing::seal_cursor;
use doxland_store::{
    CursorKey, decode_cursor, decode_search_cursor, encode_cursor, encode_search_cursor,
};
use libfuzzer_sys::fuzz_target;

fn check(key: &CursorKey, purpose: &str, cursor: &str) {
    if let Ok(keyset) = decode_cursor(key, purpose, cursor) {
        assert_eq!(
            encode_cursor(key, purpose, &keyset).as_deref(),
            Ok(cursor),
            "listing cursors must be canonical"
        );
        assert!(decode_search_cursor(key, purpose, cursor).is_err());
        assert!(decode_cursor(key, &format!("{purpose}x"), cursor).is_err());
    }
    if let Ok(keyset) = decode_search_cursor(key, purpose, cursor) {
        assert_eq!(
            encode_search_cursor(key, purpose, &keyset).as_deref(),
            Ok(cursor),
            "search cursors must be canonical"
        );
        assert!((0.0..=1.0).contains(&keyset.score) && !keyset.score.is_sign_negative());
        assert!(decode_search_cursor(&CursorKey::new([8u8; 32]), purpose, cursor).is_err());
    }
}

fuzz_target!(|data: &[u8]| {
    let key = CursorKey::new([7u8; 32]);
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let split = rest.len().min(usize::from(selector & 0x3f));
    let (purpose, body) = rest.split_at(split);
    let purpose = String::from_utf8_lossy(purpose);
    if selector & 0x80 == 0 {
        if let Ok(text) = std::str::from_utf8(body) {
            check(&key, &purpose, text);
        }
    } else {
        let cursor = seal_cursor(&key, &purpose, body.to_vec());
        check(&key, &purpose, &cursor);
    }
});
