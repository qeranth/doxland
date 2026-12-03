#![no_main]

use doxland_seal::dxw1::{self, WrapKey, Wrapped};
use doxland_seal::{Domain, Kek, Ref};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&domain, rest)) = data.split_first() else {
        return;
    };
    let Ok(wrapped) = Wrapped::parse(rest) else {
        return;
    };
    assert_eq!(wrapped.as_bytes().as_slice(), rest);
    assert!(wrapped.generation() >= 1);
    let key = WrapKey::derive(&Kek::from_bytes([0x21; 32]).unwrap()).unwrap();
    let reference = Ref::new("AbCdEfGh1234").unwrap();
    let mut out = [0u8; 32];
    if dxw1::unwrap_into(&key, Domain::new(domain), reference, &wrapped, &mut out).is_err() {
        assert_eq!(out, [0u8; 32]);
    }
});
