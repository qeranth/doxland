#![no_main]

use doxland_intel::{Block, Document, Request, Span, View, analyze, highlight, plain, summarize};
use libfuzzer_sys::fuzz_target;

fn source_lines(content: &str) -> Vec<&str> {
    let body = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines: Vec<&str> = body.split('\n').collect();
    if body.ends_with('\n') {
        lines.pop();
    }
    let last = lines.len().saturating_sub(1);
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            if at < last || body.ends_with('\n') {
                line.strip_suffix('\r').unwrap_or(line)
            } else {
                line
            }
        })
        .collect()
}

fn rebuilt(line: &[Span]) -> String {
    line.iter()
        .map(|span| match span {
            Span::Text(t)
            | Span::Em(t)
            | Span::Strong(t)
            | Span::StrongEm(t)
            | Span::Code(t)
            | Span::Seg(_, t)
            | Span::Ts(t)
            | Span::Lv(t, _) => t.clone(),
            Span::Marker(c) => c.to_string(),
            Span::Link(found) => found.source.clone(),
        })
        .collect()
}

fn verify(document: &Document, content: &str) {
    assert!(document.validate().is_ok());
    let json = document.to_json();
    let decoded = Document::from_json(&json).expect("documents written by the engine decode");
    assert_eq!(&decoded, document);
    let markdown = document.kind == doxland_intel::Kind::Markdown;
    if markdown || document.degraded == Some(doxland_intel::Degraded::Spans) {
        return;
    }
    let source = source_lines(content);
    for block in &document.blocks {
        let lines = match block {
            Block::Paragraph(b) => &b.lines,
            Block::Pre(b) => &b.lines,
            Block::Code(b) => &b.lines,
            Block::Log(b) => &b.lines,
            Block::Diff(b) => &b.lines,
            Block::Data(b) if !b.lines.is_empty() => &b.lines,
            _ => continue,
        };
        let first = usize::try_from(block.from()).unwrap_or(1) - 1;
        for (offset, line) in lines.iter().enumerate() {
            assert_eq!(rebuilt(line), source[first + offset]);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&shape, rest)) = data.split_first() else {
        return;
    };
    let content = String::from_utf8_lossy(rest);
    let max_lines = if shape & 1 == 0 {
        10_000
    } else {
        u32::from(shape >> 1)
    };
    let max_bytes = if shape & 2 == 0 {
        1_048_576
    } else {
        u32::from(shape) * 64
    };
    for view in [View::Auto, View::Text, View::Code] {
        let request = Request {
            content: &content,
            title: "",
            view,
            syntax: None,
            max_lines,
            max_bytes,
        };
        let document = analyze(&request, &mut || false);
        verify(&document, &content);
        assert_eq!(
            analyze(&request, &mut || false).to_json(),
            document.to_json()
        );
        let mut highlighted = document.clone();
        highlight(&mut highlighted, &mut || false);
        assert!(highlighted.validate().is_ok());
        verify(&plain(&request), &content);
        let mut polls = 0u32;
        let cancelled = analyze(&request, &mut || {
            polls += 1;
            polls > u32::from(shape % 4)
        });
        verify(&cancelled, &content);
        assert_eq!(cancelled.summary().stats, document.summary().stats);
    }
    let summary = summarize(&content, "", &mut || false);
    assert_eq!(
        summary.kind,
        analyze(
            &Request {
                content: &content,
                title: "",
                view: View::Auto,
                syntax: None,
                max_lines: 10_000,
                max_bytes: 1_048_576
            },
            &mut || false
        )
        .kind
    );
});
