#![no_main]

use doxland_store::fuzzing::{check_fields, e2e_object_size};
use libfuzzer_sys::fuzz_target;

fn forbidden(c: char) -> bool {
    matches!(c,
        '\u{0000}'..='\u{0008}'
        | '\u{000B}'..='\u{000C}'
        | '\u{000E}'..='\u{001F}'
        | '\u{007F}'..='\u{009F}'
        | '\u{061C}'
        | '\u{200E}'
        | '\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}')
}

fn stored(value: Option<&String>, min: usize, max: usize, single_line: bool) {
    let Some(value) = value else {
        return;
    };
    let chars = value.chars().count();
    assert!((min..=max).contains(&chars));
    assert_eq!(value.trim(), value);
    assert!(!value.chars().any(forbidden));
    if single_line {
        assert!(!value.contains(['\n', '\r', '\t']));
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let fields = check_fields(text);
    stored(fields.revision_message.as_ref(), 0, 200, true);
    stored(fields.collection_title.as_ref(), 1, 120, true);
    stored(fields.collection_description.as_ref(), 0, 1000, false);
    stored(fields.collection_note.as_ref(), 0, 200, true);
    stored(fields.appeal_reason.as_ref(), 10, 2000, false);
    stored(fields.decision_note.as_ref(), 1, 1000, false);
    stored(fields.note_body.as_ref(), 1, 2000, false);
    if let Some(title) = &fields.collection_title {
        assert_eq!(title, text);
    }
    if fields.comment_envelope {
        assert!((491..=11_072).contains(&text.len()));
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
    }
    if fields.envelope_id {
        assert_eq!(text.len(), 43);
    }
    if let Some(size) = e2e_object_size(data) {
        assert!(size <= 4096);
    }
});
