#![no_main]

use doxland_core::secret::Secret32;
use doxland_core::signature::{self, QueryError, Signed};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    assert_eq!(
        signature::percent_decode(&signature::percent_encode(text)).as_deref(),
        Some(text)
    );
    if let Some(decoded) = signature::percent_decode(text) {
        assert!(decoded.len() <= text.len());
    }
    let _ = signature::path_allowed(text);
    match signature::parse_query(Some(text)) {
        Ok((canonical, pairs)) => {
            let (again, reparsed) =
                signature::parse_query(Some(&canonical)).expect("canonical queries parse");
            assert_eq!(again, canonical);
            assert_eq!(reparsed, pairs);
            assert!(canonical.bytes().all(|b| b.is_ascii_alphanumeric()
                || matches!(b, b'-' | b'.' | b'_' | b'~' | b'%' | b'=' | b'&')));
        }
        Err(QueryError::Invalid | QueryError::Duplicate) => {}
    }
    let fields: Vec<&str> = text.splitn(10, '\n').collect();
    let field = |index: usize| fields.get(index).copied().unwrap_or("");
    let signed = Signed {
        method: field(0),
        path: field(1),
        canonical_query: field(2),
        timestamp: field(3),
        nonce: field(4),
        key_id: field(5),
        actor: field(6),
        actor_name: field(7),
        client_ip: field(8),
        page: fields.get(9).copied(),
    };
    let key = Secret32::from_hex(&"5a".repeat(32)).expect("fixed key");
    let other = Secret32::from_hex(&"a5".repeat(32)).expect("fixed key");
    let canonical = signed.canonical(data);
    assert!(canonical.starts_with("DOXLAND-HMAC-SHA256\n"));
    let signature = signed.sign(&key, data);
    assert_eq!(signature.len(), 64);
    assert!(signed.verify(&key, data, &signature));
    assert!(!signed.verify(&other, data, &signature));
    assert!(
        !signed.verify(&key, data, &signature.to_uppercase())
            || !signature.bytes().any(|b| b.is_ascii_alphabetic())
    );
    assert!(!signed.verify(&key, data, text));
    let unpaged = Signed {
        page: None,
        ..signed
    };
    if signed.page.is_some() {
        assert!(!unpaged.verify(&key, data, &signature));
    }
    let mut tampered = data.to_vec();
    tampered.push(b'x');
    assert!(!signed.verify(&key, &tampered, &signature));
});
