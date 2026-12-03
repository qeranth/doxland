use doxland_intel::{Block, Document, Kind, Span, View};

use crate::common::{check, marker, run};

fn marker_set() -> Vec<char> {
    (0u32..=0xe01ef)
        .filter_map(char::from_u32)
        .filter(|c| marker(*c))
        .collect()
}

fn markers_in(document: &Document) -> Vec<char> {
    let mut found = Vec::new();
    let mut push = |line: &Vec<Span>| {
        for span in line {
            if let Span::Marker(c) = span {
                found.push(*c);
            }
        }
    };
    for block in &document.blocks {
        match block {
            Block::Paragraph(b) => b.lines.iter().for_each(&mut push),
            Block::Pre(b) => b.lines.iter().for_each(&mut push),
            Block::Code(b) => b.lines.iter().for_each(&mut push),
            Block::Data(b) => b.lines.iter().for_each(&mut push),
            Block::Log(b) => b.lines.iter().for_each(&mut push),
            Block::Diff(b) => b.lines.iter().for_each(&mut push),
            Block::Heading(b) => push(&b.spans),
            Block::List(b) => b
                .items
                .iter()
                .flat_map(|i| i.lines.iter())
                .for_each(&mut push),
            Block::Quote(b) => b.lines.iter().for_each(&mut push),
            Block::Rule(_) => {}
        }
    }
    found
}

fn family_samples(c: char) -> Vec<(String, &'static str)> {
    let s = c.to_string();
    vec![
        (
            format!("We met on Friday {s}x and talked about the garden.\n"),
            "paragraph",
        ),
        (format!("┌──────┐\n│ x {s}y │\n└──────┘\n"), "pre"),
        (
            format!("#!/bin/sh\nset -e\necho \"a {s}b\"\nexit 0\n"),
            "code",
        ),
        (format!("{{\"a\": \"x {s}y\", \"b\": [1, 2]}}\n"), "data"),
        (
            format!(
                "2026-11-02T09:14:01Z INFO a {s}b\n2026-11-02T09:14:02Z WARN c\n2026-11-02T09:14:03Z ERROR d\n"
            ),
            "log",
        ),
        (
            format!("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new {s}x\n"),
            "diff",
        ),
        (
            format!(
                "# Title {s}x\n\nSome text with **bold** and `code` here.\n\n- item {s}y\n- [x] done\n\n> quoted {s}z\n"
            ),
            "markdown",
        ),
    ]
}

#[test]
fn every_marker_character_is_marked_in_every_block_family() {
    let set = marker_set();
    assert!(set.len() > 400);
    for c in set {
        if c == '\u{feff}' || c == '\r' {
            continue;
        }
        for (content, family) in family_samples(c) {
            for view in [View::Auto, View::Text, View::Code] {
                let document = run(&content, "", view);
                assert_eq!(check(&document, &content), Ok(()), "{family} {c:?}");
                let found = markers_in(&document);
                assert!(
                    !found.is_empty() && found.iter().all(|m| *m == c),
                    "{family} {view:?} U+{:04X}: {found:?}",
                    u32::from(c)
                );
            }
        }
    }
}

#[test]
fn carriage_returns_and_byte_order_marks_follow_their_rules() {
    let document = run("a\rb\r\nc\r", "", View::Auto);
    assert_eq!(markers_in(&document), ['\r', '\r']);
    assert_eq!(document.observations.controls, 2);
    let bom = run("\u{feff}hello\u{feff}world", "", View::Auto);
    assert!(bom.observations.bom);
    assert_eq!(markers_in(&bom), ['\u{feff}']);
    assert_eq!(bom.observations.invisible, 1);
}

#[test]
fn joiners_and_variation_selectors_stay_in_prose_only() {
    let persian = "می\u{200c}خواهم امروز به بازار بروم و کمی میوه بخرم\n";
    let document = run(persian, "", View::Auto);
    assert!(markers_in(&document).is_empty());
    assert_eq!(document.observations.invisible, 0);
    let emoji = "We had fun 👨\u{200d}👩\u{200d}👧 at the lake ❤\u{fe0f} really.\n";
    assert!(markers_in(&run(emoji, "", View::Auto)).is_empty());
    let code_view = run(emoji, "", View::Code);
    assert_eq!(markers_in(&code_view), ['\u{200d}', '\u{200d}', '\u{fe0f}']);
    let art = run(
        "┌─────────┐\n│ می\u{200c}خ │\n└─────────┘\n",
        "",
        View::Auto,
    );
    assert!(matches!(art.blocks[0], Block::Pre(_)));
    assert_eq!(markers_in(&art), ['\u{200c}']);
    let edges = run(
        "\u{200d}lead and a\u{200c} b and \u{fe0f}\n",
        "",
        View::Auto,
    );
    assert_eq!(markers_in(&edges), ['\u{200d}', '\u{200c}', '\u{fe0f}']);
    assert_eq!(edges.observations.invisible, 3);
}

#[test]
fn marker_like_author_text_stays_literal() {
    let content = "The sign said [U+202E] and \\u202e and &#x202e; literally.\n";
    let document = run(content, "", View::Auto);
    assert!(markers_in(&document).is_empty());
    assert_eq!(document.observations.bidi, 0);
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("expected a paragraph");
    };
    assert_eq!(
        paragraph.lines[0],
        vec![Span::Text(content.trim_end().to_owned())]
    );
}

#[test]
fn observations_count_what_the_reader_sees() {
    let content = "line one \u{202e}x\nline two \u{200b}y\u{7}\n\u{2066}z\u{2069}\n";
    let document = run(content, "", View::Auto);
    assert_eq!(document.kind, Kind::Text);
    let o = document.observations;
    assert_eq!((o.bidi, o.bidi_line), (3, Some(1)));
    assert_eq!((o.invisible, o.invisible_line), (1, Some(2)));
    assert_eq!((o.controls, o.controls_line), (1, Some(2)));
    assert_eq!(markers_in(&document).len(), 5);
}
