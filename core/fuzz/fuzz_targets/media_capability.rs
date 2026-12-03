#![no_main]

use doxland_seal::PurposeKey;
use doxland_seal::capabilities::{self, Capability, Kind};
use doxland_seal::media::MediaIds;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (String, u8, [u8; 16], [u8; 16], u8, u32, u64)| {
    let (text, kind, object, item, variant, expiry, now) = input;
    let ids = MediaIds::new(&PurposeKey::from_bytes([0x42; 32]).unwrap(), 1).unwrap();
    if let Ok(found) = capabilities::verify(&ids, &text, now) {
        assert_eq!(text.len(), capabilities::CAPABILITY_TEXT_LEN);
        assert!(u64::from(found.expiry) > now);
        assert_eq!(capabilities::mint(&ids, &found).unwrap(), text);
    }
    let Some(kind) = Kind::from_code(kind % 8) else {
        return;
    };
    let capability = Capability {
        kind,
        object,
        item,
        variant,
        expiry,
    };
    if let Ok(minted) = capabilities::mint(&ids, &capability) {
        let checked = capabilities::verify(&ids, &minted, u64::from(expiry).saturating_sub(1));
        assert_eq!(checked, Ok(capability));
        let other = MediaIds::new(&PurposeKey::from_bytes([0x43; 32]).unwrap(), 2).unwrap();
        assert!(capabilities::verify(&other, &minted, 0).is_err());
    }
});
