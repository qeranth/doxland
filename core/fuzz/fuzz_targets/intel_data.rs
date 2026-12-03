#![no_main]

use doxland_intel::{Block, Request, View, analyze};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let body = String::from_utf8_lossy(data);
    for content in [
        body.to_string(),
        format!("{{\n{body}\n}}\n"),
        format!("[{body}]"),
        format!("<?xml version=\"1.0\"?>\n<root>{body}</root>\n"),
        format!("---\nkey: value\n{body}\n"),
        format!("name,qty,price\n{body}\napple,3,1.20\npear,4,2.10\n"),
        format!("a\tb\tc\n{body}\n1\t2\t3\n"),
        format!("Some notes first.\n\n{body}\n\nAnd a closing line.\n"),
    ] {
        let request = Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: 10_000,
            max_bytes: 1_048_576,
        };
        let document = analyze(&request, &mut || false);
        assert!(document.validate().is_ok());
        for block in &document.blocks {
            if let Block::Data(data) = block {
                assert_eq!(data.valid, data.error.is_none());
                if let Some(error) = data.error {
                    assert!(
                        error.line >= data.from && error.line <= document.stats.lines.max(data.to)
                    );
                    assert!(error.column >= 1);
                    assert!(data.format.errors().contains(&error.code));
                }
                if let Some(table) = &data.table {
                    assert!(table.body.len() <= 50 && table.body.iter().all(|row| row.len() <= 20));
                }
            }
        }
    }
});
