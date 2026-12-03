#![no_main]

use doxland_messages::crew::{LogKind, LogState};
use doxland_messages::group::epoch::{EPOCH_LEN, EpochRecord, Previous};
use doxland_messages::group::{encode_members, members_digest, parse_members};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok((record, _)) = EpochRecord::parse(data) {
        assert_eq!(data.len(), EPOCH_LEN);
        assert!(record.epoch >= 1);
    }
    if let Ok(members) = parse_members(data) {
        assert_eq!(encode_members(&members).ok().as_deref(), Some(data));
        assert!(members_digest(&[7; 16], 1, &members).is_ok());
    }
    let (record, list) = data.split_at(data.len().min(EPOCH_LEN));
    if let Ok(members) = parse_members(list) {
        let at = LogState::with_kind(LogKind::Group, [7; 16]);
        let previous = Some(Previous {
            epoch: 1,
            minute: 0,
        });
        assert!(EpochRecord::verify(record, &[7; 16], &members, &at, 0, previous).is_err());
    }
});
