#![no_main]

use doxland_core::api::cursor::{Binding, open, seal};
use doxland_core::secret::Secret32;
use libfuzzer_sys::fuzz_target;

const NOW: i64 = 1_793_426_600;

fuzz_target!(|data: &[u8]| {
    let Some(key) = Secret32::from_hex(&"d3".repeat(32)) else {
        return;
    };
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let binding = Binding {
        operation: "listComments",
        filters: "kind=a",
        viewer: "anon",
    };
    let text = String::from_utf8_lossy(rest);
    if selector & 1 == 0 {
        if let Ok(inner) = open(&key, &binding, &text, NOW) {
            assert!(!inner.is_empty() && inner.len() <= doxland_core::api::cursor::INNER_MAX);
            let other = Binding {
                viewer: "u:x",
                ..binding
            };
            assert!(open(&key, &other, &text, NOW).is_err());
        }
    } else if let Some(outer) = seal(&key, &binding, &text, NOW) {
        assert_eq!(
            open(&key, &binding, &outer, NOW).as_deref(),
            Ok(text.as_ref())
        );
        assert!(open(&key, &binding, &outer, NOW + 86_401).is_err());
    }
});
