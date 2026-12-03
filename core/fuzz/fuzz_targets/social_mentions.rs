#![no_main]

use doxland_store::Username;
use doxland_store::social::mentions::{PARSED_MAX, parse};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|body: &str| {
    let names = parse(body);
    assert!(names.len() <= PARSED_MAX);
    for (at, name) in names.iter().enumerate() {
        assert!(Username::parse(name).is_ok());
        assert!(!names[..at].contains(name));
        assert!(body.to_ascii_lowercase().contains(&format!("@{name}")));
    }
});
