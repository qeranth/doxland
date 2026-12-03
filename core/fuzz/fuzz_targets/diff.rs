#![no_main]

use doxland_text::diff::{self, Kind, MAX_LINE_CHARS, MAX_LINE_SEGMENTS, MAX_OUTPUT_LINES};
use doxland_text::json;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (String, String)| {
    let (old, new) = input;
    let result = diff::diff(&old, &new, &mut || false);
    let emitted: usize = result.hunks.iter().map(|hunk| hunk.lines.len()).sum();
    assert!(emitted <= MAX_OUTPUT_LINES);
    assert_eq!(result.identical, old == new);
    for hunk in &result.hunks {
        assert!(!hunk.lines.is_empty());
        for line in &hunk.lines {
            assert!(line.segments.len() <= MAX_LINE_SEGMENTS);
            let chars: usize = line.segments.iter().map(|s| s.text.chars().count()).sum();
            assert!(chars <= MAX_LINE_CHARS);
            assert!(
                line.segments
                    .iter()
                    .all(|s| !s.text.contains('\n') && !s.text.is_empty())
            );
            match line.kind {
                Kind::Equal => assert!(line.old.is_some() && line.new.is_some()),
                Kind::Delete => assert!(line.old.is_some() && line.new.is_none()),
                Kind::Insert => assert!(line.old.is_none() && line.new.is_some()),
            }
        }
    }
    let encoded = result.to_json(1, 2);
    assert!(json::check(&encoded, 64).is_some());
});
