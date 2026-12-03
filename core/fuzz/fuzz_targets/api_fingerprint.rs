#![no_main]

use doxland_core::api::idem::{canonical, fingerprint, key_hash};
use doxland_core::service::idempotency::IdempotencyKey;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let params = vec![("id".to_owned(), "Ab3dE5gH9jK1".to_owned())];
    let first = canonical(data, &params);
    assert_eq!(first, canonical(data, &params));
    assert_eq!(fingerprint(data, &params), fingerprint(data, &params));
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&first) {
        assert!(value.get("body").is_some() && value.get("path").is_some());
    }
    if let Ok(text) = std::str::from_utf8(data)
        && let Some(key) = IdempotencyKey::parse(text)
    {
        assert_eq!(key.expose(), text);
        assert_ne!(
            key_hash("u:a", "addComment", key.expose()),
            key_hash("u:b", "addComment", key.expose())
        );
    }
});
