#![no_main]

use doxland_messages::group::message::{GroupRecord, message_header, parse_message};
use doxland_messages::group::report::check_report_record;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(envelope) = parse_message(data) {
        assert_eq!(envelope.encode().ok().as_deref(), Some(data));
        if let Ok(header) = message_header(data) {
            assert_eq!(header.session_id, envelope.session_id);
        }
    }
    if let Ok(record) = GroupRecord::parse(data) {
        assert_eq!(
            record.encode().ok().as_deref().map(Vec::as_slice),
            Some(data)
        );
    }
    let _ = check_report_record(data, &[5; 32], &[6; 32]);
});
