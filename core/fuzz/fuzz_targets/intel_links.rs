#![no_main]

use doxland_intel::{Block, Request, Span, View, analyze};
use libfuzzer_sys::fuzz_target;

fn href_ok(href: &str) -> bool {
    let Some(rest) = href
        .strip_prefix("https://")
        .or_else(|| href.strip_prefix("http://"))
    else {
        return false;
    };
    let end = rest.find([':', '/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    let mut tail = &rest[end..];
    if let Some(after) = tail.strip_prefix(':') {
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=5).contains(&digits) {
            return false;
        }
        tail = &after[digits..];
    }
    tail.is_empty()
        || (tail.starts_with(['/', '?', '#'])
            && tail
                .bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && !b"\"'<>\\`".contains(&b)))
}

fuzz_target!(|data: &[u8]| {
    let fragment = String::from_utf8_lossy(data);
    for content in [
        format!("Please read {fragment} before Friday."),
        format!(
            "# Notes\n\n- see [label]({fragment}) and <{fragment}>\n- **{fragment}**\n> {fragment}\n"
        ),
        fragment.to_string(),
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
            let (lines, prose): (Vec<&Vec<Span>>, bool) = match block {
                Block::Paragraph(b) => (b.lines.iter().collect(), true),
                Block::Pre(b) => (b.lines.iter().collect(), true),
                Block::Heading(b) => (vec![&b.spans], true),
                Block::List(b) => (b.items.iter().flat_map(|i| i.lines.iter()).collect(), true),
                Block::Quote(b) => (b.lines.iter().collect(), true),
                Block::Code(b) => (b.lines.iter().collect(), false),
                Block::Data(b) => (b.lines.iter().collect(), false),
                Block::Log(b) => (b.lines.iter().collect(), false),
                Block::Diff(b) => (b.lines.iter().collect(), false),
                Block::Rule(_) => (Vec::new(), false),
            };
            for span in lines.into_iter().flatten() {
                if let Span::Link(link) = span {
                    assert!(prose);
                    assert!(href_ok(&link.href), "{}", link.href);
                    assert!(link.href.len() <= 2_048);
                    assert!(content.contains(&link.source));
                    assert!(!link.display.is_empty() && !link.display.contains(['\n', '\r']));
                }
            }
        }
    }
});
