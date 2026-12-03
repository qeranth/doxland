#![no_main]

use doxland_messages::crew::{ENTRY_LEN, LogEntry, LogKind, LogState};
use doxland_messages::group::GroupLog;
use doxland_messages::group::history::GroupHistory;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for kind in [LogKind::Crew, LogKind::Group] {
        if let Ok((entry, _)) = LogEntry::parse_as(kind, data) {
            assert_eq!(data.len(), ENTRY_LEN);
            assert!(LogEntry::parse_as(other(kind), data).is_err());
            let _ = entry;
        }
    }
    let mut group = GroupLog::new([7; 16]);
    let mut crew = LogState::new([7; 16]);
    for chunk in data.chunks(ENTRY_LEN) {
        let applied = group.apply(chunk).is_ok() | crew.apply(chunk).is_ok();
        if !applied {
            break;
        }
        assert!(group.owner().is_some() || group.next_seq == 0);
        assert!(
            group
                .successor()
                .is_none_or(|next| Some(next) != group.owner())
        );
    }
    if let Ok(history) = GroupHistory::resume(data) {
        assert_eq!(history.checkpoint().ok().as_deref(), Some(data));
    }
});

fn other(kind: LogKind) -> LogKind {
    match kind {
        LogKind::Crew => LogKind::Group,
        LogKind::Group => LogKind::Crew,
    }
}
