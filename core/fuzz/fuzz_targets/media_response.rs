#![no_main]

use doxland_media::Role;
use doxland_media::response::{parse_ascii, parse_probe, parse_strip, parse_transcode, status};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u8, Vec<u8>)| {
    let (selector, bytes) = input;
    let _ = status(&bytes);
    let _ = parse_probe(&bytes);
    let _ = parse_strip(&bytes);
    let _ = parse_ascii(&bytes, 40 + u16::from(selector % 121));
    for role in [Role::ProtectedPhoto, Role::PublicPhoto, Role::MessagePhoto] {
        if let Ok(done) = parse_transcode(&bytes, role) {
            assert!(!done.variants.is_empty());
            assert!(
                done.variants
                    .iter()
                    .all(|variant| variant.bytes.len() <= variant.variant.byte_cap())
            );
        }
    }
});
