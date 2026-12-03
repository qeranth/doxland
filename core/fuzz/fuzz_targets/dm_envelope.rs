#![no_main]

use doxland_messages::crew::{EpochRecord, LogState};
use doxland_messages::envelope::{build_envelope, olm_header, parse_envelope};
use doxland_messages::prekey::verify_prekey;
use doxland_messages::record::{Record, unpad};
use doxland_messages::roster::parse_roster;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(envelope) = parse_envelope(data) {
        let rebuilt = build_envelope(envelope.olm_type, &envelope.sender_device, envelope.olm);
        assert_eq!(rebuilt.as_deref().ok(), Some(data));
        let _ = olm_header(&envelope);
    }
    if let Ok((fk, record)) = unpad(data) {
        assert_eq!(fk.len(), 32);
        if let Ok(parsed) = Record::parse(record) {
            let encoded = parsed.encode().map(|bytes| bytes.to_vec()).ok();
            assert_eq!(encoded.as_deref(), Some(record));
        }
    }
    let _ = parse_roster(data);
    let _ = verify_prekey(data, &[1; 16], &[2; 16], &[3; 32]);
    let _ = EpochRecord::parse(data);
    let mut log = LogState::new([7; 16]);
    for entry in data.chunks(231) {
        if log.apply(entry).is_err() {
            break;
        }
    }
});
