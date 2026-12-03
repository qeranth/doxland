use std::fs;
use std::path::PathBuf;

use proptest::prelude::*;
use serde_json::Value;

use crate::common::{VIEWS, check, check_views, run};

const FRAGMENTS: &[&str] = &[
    "The meeting moved to Friday, bring the notes.",
    "we can talk about it tomorrow at the market",
    "def load(path):",
    "    return json.load(open(path))",
    "fn main() { println!(\"{}\", 1 + 2); }",
    "if (a == b && c) { x->y(); }",
    "SELECT name FROM users WHERE id = 1;",
    "```python",
    "```",
    "~~~",
    "# Heading",
    "## Second heading",
    "- item one",
    "1. first",
    "- [x] done",
    "> quoted words",
    "> > nested",
    "---",
    "***",
    "| a | b |",
    "|---|---|",
    "name,qty,price",
    "apple,3,1.20",
    "a\tb\tc",
    "{\"a\": [1, 2, {\"b\": null}]}",
    "[1, 2,",
    "<?xml version=\"1.0\"?>",
    "<root><item a=\"1\"/></root>",
    "key: value",
    "  nested: [1, 2]",
    "2026-11-02T09:14:01Z INFO started worker",
    "2026-11-02 09:14:02,123 ERROR failed to open",
    "    at com.example.Main.run(Main.java:12)",
    "diff --git a/x b/x",
    "--- a/x",
    "+++ b/x",
    "@@ -1,2 +1,2 @@",
    "-old line",
    "+new line",
    " context",
    "\\ No newline at end of file",
    "┌──────┐",
    "│ box  │",
    "└──────┘",
    "  /\\_/\\  ",
    " ( o.o ) ",
    "Name     Age    City",
    "see https://example.org/a_(b)?q=1, thanks",
    "visit https://münchen.example/x and http://127.0.0.1/",
    "[docs](https://example.org/docs) and <https://example.org/x>",
    "*em* **strong** ***both*** `code` _under_",
    "مرحبا بكم في الموقع",
    "می\u{200c}خواهم بروم",
    "שלום עולם 123",
    "日本語のテキストです。漢字とかなが混ざっています。",
    "今天天气很好，我们一起去公园散步吧。",
    "สวัสดีครับ วันนี้อากาศดี",
    "안녕하세요 세계",
    "नमस्ते दुनिया",
    "a\u{202e}b\u{200b}c\u{7}d\u{feff}e\u{2066}f\u{2069}",
    "👨\u{200d}👩\u{200d}👧 ❤\u{fe0f}",
    "\u{200d}lead and trail\u{200c}",
    "#!/bin/sh",
    "echo \"$HOME\" | grep x",
    "\t\tindented with tabs",
    "trailing spaces   ",
    "\r",
    "",
    "    ",
    "\u{0}",
];

fn document() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => prop::sample::select(FRAGMENTS).prop_map(str::to_owned),
        1 => "[ -~]{0,40}",
        1 => any::<String>().prop_map(|s| s.chars().take(30).collect()),
        1 => "[`*_\\[\\]()<>#|{}:;,\\-\\\\ ]{0,24}",
    ];
    let separator = prop::sample::select(&["\n", "\n", "\n", "\r\n", "\n\n", "\n\n\n", " "][..]);
    (
        prop::collection::vec((piece, separator), 0..40),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(|(parts, bom, end)| {
            let mut text = String::new();
            if bom {
                text.push('\u{feff}');
            }
            for (piece, separator) in parts {
                text.push_str(&piece);
                text.push_str(separator);
            }
            if !end {
                while text.ends_with(['\n', '\r']) {
                    text.pop();
                }
            }
            text
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn invariants_hold_on_generated_documents(content in document(), title in prop::sample::select(&["", "notes.txt", "main.py", "data.csv", "x.json", "build.log", "a.m"][..])) {
        prop_assert_eq!(check_views(&content, title), Ok(()));
    }

    #[test]
    fn invariants_hold_on_arbitrary_strings(content in any::<String>()) {
        prop_assert_eq!(check_views(&content, ""), Ok(()));
    }
}

#[test]
fn invariants_hold_on_the_development_corpus() {
    corpus_invariants("dev", 600);
}

#[test]
fn invariants_hold_on_the_adversarial_corpus() {
    corpus_invariants("adversarial", 250);
}

fn corpus_invariants(split: &str, minimum: usize) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("corpus")
        .join(split);
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    let samples = manifest["samples"].as_array().unwrap();
    assert!(samples.len() >= minimum);
    let mut failures = Vec::new();
    for sample in samples {
        let file = sample["file"].as_str().unwrap();
        let title = sample["title"].as_str().unwrap();
        let content = fs::read_to_string(dir.join(file)).unwrap();
        if let Err(error) = check_views(&content, title) {
            failures.push(format!("{file}: {error}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_view_of_an_empty_document_is_valid() {
    for view in VIEWS {
        let document = run("", "", view);
        assert_eq!(check(&document, ""), Ok(()));
        assert_eq!(document.stats.lines, 1);
    }
}
