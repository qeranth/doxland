#![no_main]

use doxland_messages::group::copy::{
    Invitation, KeyShare, build_copy, copy_header, pad_control, parse_copy, unpad_control,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(copy) = parse_copy(data) {
        let rebuilt = build_copy(copy.olm_type, &copy.sender_device, &copy.group, copy.olm);
        assert_eq!(rebuilt.ok().as_deref(), Some(data));
        let _ = copy_header(data);
    }
    if let Ok(record) = unpad_control(data) {
        assert_eq!(
            pad_control(record).ok().as_deref().map(Vec::as_slice),
            Some(data)
        );
    }
    if let Ok(share) = KeyShare::parse(data) {
        assert_eq!(
            share.encode().ok().as_deref().map(Vec::as_slice),
            Some(data)
        );
    }
    if let Ok(invitation) = Invitation::parse(data) {
        assert_eq!(
            invitation.encode().ok().as_deref().map(Vec::as_slice),
            Some(data)
        );
    }
});
