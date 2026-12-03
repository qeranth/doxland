use std::fs;
use std::path::PathBuf;

use doxland_intel::limits::{SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use doxland_intel::{ENGINE, Request, View, analyze, highlight, language};
use serde_json::{Map, Value, json};

use crate::common::check;

const CASES: &[(&str, &str, &str, &str)] = &[
    ("empty", "", "", ""),
    ("one-line-note", "buy milk and bread", "", ""),
    (
        "letter-with-link",
        "Dear neighbours,\n\nthe garden party moves to Sunday because of the rain.\nDetails: https://example.org/garden-party?year=2026, see you there!\n\nThanks,\nthe committee\n",
        "letter",
        "",
    ),
    (
        "hard-wrapped-essay",
        "The archive keeps every version of the notes we wrote together, and it is\nsurprisingly pleasant to read them again after a long winter. Some pages are\nhalf finished, some are lists of chores, and a few are drafts of letters that\nwere never sent to anyone at all, which makes them oddly honest.\n",
        "",
        "",
    ),
    (
        "hyphenated-reflow",
        "This paragraph has a hyphen-\nated word that the renderer joins again when it re-\nflows the hard-wrapped lines into one readable block of\ntext for the reader on a narrow phone screen today.\n",
        "",
        "",
    ),
    (
        "arabic",
        "جيراننا الأعزاء، تم نقل حفلة الحديقة إلى يوم الأحد بسبب المطر.\nيرجى إحضار كرسي إذا استطعتم وشيء للمشاركة مع الجميع.\n",
        "",
        "",
    ),
    (
        "persian-joiners",
        "می\u{200c}خواهم امروز به بازار بروم و کمی میوه بخرم.\nلطفا فهرست خرید را برایم بفرستید.\n",
        "",
        "",
    ),
    (
        "hebrew-mixed",
        "שלום לכולם, הפגישה ב-10:30 בחדר 4B.\nנא להביא את הדו\"ח של Q3.\n",
        "",
        "",
    ),
    (
        "japanese",
        "今日はとても良い天気ですね。散歩に行きましょう。\n明日は雨が降るそうなので、傘を忘れないでください。\n",
        "",
        "",
    ),
    (
        "chinese",
        "今天天气很好，我们一起去公园散步吧，然后吃午饭。\n下午我们还要去图书馆看书。\n",
        "",
        "",
    ),
    (
        "mixed-question",
        "The importer stops at row two, see https://example.org/issues/12\nthis is the loop:\n\n```python\ndef load(path):\n    return open(path)\n```\n\nthanks\n",
        "",
        "",
    ),
    (
        "python-script",
        "#!/usr/bin/env python3\nimport json\n\ndef load(path):\n    with open(path) as handle:\n        return json.load(handle)\n\nprint(load(\"config.json\"))\n",
        "load.py",
        "",
    ),
    (
        "go-program",
        "package main\n\nimport \"fmt\"\n\ntype Point struct {\n\tX, Y int\n}\n\nfunc (p Point) Sum() int {\n\treturn p.X + p.Y\n}\n\nfunc main() {\n\tfmt.Println(Point{1, 2}.Sum())\n}\n",
        "",
        "",
    ),
    (
        "rust-crlf",
        "fn main() {\r\n    let total: u32 = (1..=10).sum();\r\n    println!(\"{total}\");\r\n}\r\n",
        "",
        "",
    ),
    (
        "json-valid",
        "{\n  \"name\": \"doxland\",\n  \"tags\": [\"paste\", \"text\"],\n  \"active\": true,\n  \"count\": 3\n}\n",
        "",
        "",
    ),
    (
        "json-invalid",
        "{\n  \"name\": \"doxland\",\n  \"tags\": [\"paste\", \"text\",],\n  \"count\": 3\n}\n",
        "",
        "",
    ),
    (
        "yaml",
        "---\nservice: web\nports:\n  - 80\n  - 443\nenv:\n  mode: production\n  debug: false\n",
        "",
        "",
    ),
    (
        "xml",
        "<?xml version=\"1.0\"?>\n<catalog>\n  <book id=\"1\">\n    <title>Notes</title>\n  </book>\n</catalog>\n",
        "",
        "",
    ),
    (
        "csv",
        "name,qty,price\napple,3,1.20\npear,4,2.10\nplum,5,0.90\nfig,2,3.40\n",
        "",
        "",
    ),
    (
        "tsv",
        "city\tdays\tbudget\nIzmir\t3\t400\nLyon\t2\t350\nPorto\t4\t500\n",
        "",
        "",
    ),
    (
        "log",
        "2026-11-02T09:14:01Z INFO worker started\n2026-11-02T09:14:02Z WARN queue is slow\n2026-11-02T09:14:03Z ERROR job 42 failed\nTraceback (most recent call last):\n  File \"run.py\", line 3, in <module>\n2026-11-02T09:14:04Z INFO retrying\n",
        "",
        "",
    ),
    (
        "diff",
        "diff --git a/notes.txt b/notes.txt\nindex 1111111..2222222 100644\n--- a/notes.txt\n+++ b/notes.txt\n@@ -1,3 +1,3 @@\n first line\n-second line\n+second line, edited\n third line\n\\ No newline at end of file\n",
        "",
        "",
    ),
    (
        "markdown",
        "# Release notes\n\nThis release brings **faster** search and *quieter* logs.\n\n## Changes\n\n- [x] new `search` index\n- [ ] dark mode\n  1. phase one\n\n> Read the [guide](https://example.org/guide) first.\n\n---\n\n```bash\nmake test\n```\n",
        "",
        "",
    ),
    (
        "box-art",
        "┌──────────────┐\n│  doxland 4   │\n├──────────────┤\n│ plain first  │\n└──────────────┘\n",
        "",
        "",
    ),
    (
        "ascii-art",
        "    /\\_/\\\n   ( o.o )\n    > ^ <\n   /     \\\n  (       )\n",
        "",
        "",
    ),
    (
        "aligned-table",
        "Day       Time    Room   Topic\nMonday    09:00   4      Planning\nTuesday   10:30   2      Review\nFriday    14:00   1      Demo\n",
        "",
        "",
    ),
    (
        "indented-outline",
        "Packing list\n\n  clothes\n    socks\n    jumper\n  documents\n    tickets\n",
        "",
        "",
    ),
    (
        "markers",
        "plain \u{202e}reversed\u{202c} text\nzero\u{200b}width and bell\u{7}\n\u{feff}inner bom and soft\u{ad}hyphen\nlone\rcarriage\n",
        "",
        "",
    ),
    (
        "links-idn-and-unsafe",
        "Visit https://münchen.example/weg or https://user:pw@example.org/ or http://192.0.2.1/x.\nAlso javascript:alert(1) and mailto:someone@example.org stay text.\n",
        "",
        "",
    ),
    (
        "prose-titled-as-code",
        "We met on Friday and talked about the garden.\nNext week we plant the tomatoes.\n",
        "notes.py",
        "",
    ),
    ("explicit-syntax", "x = 1\nprint(x)\n", "", "python"),
    (
        "bom-crlf-text",
        "\u{feff}First line\r\nSecond line\r\n\r\nNew paragraph\r\n",
        "",
        "",
    ),
    (
        "indented-code-after-prose",
        "Run this before the meeting:\n\n    make clean\n    make test\n    make deploy\n\nThen tell me how it went.\n",
        "",
        "",
    ),
    ("unknown-syntax", "hello", "", "klingon"),
];

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity.json")
}

fn analyze_json(content: &str, title: &str, syntax: &str, view: View) -> String {
    let request = Request {
        content,
        title,
        view,
        syntax: language(syntax).map(|l| l.id),
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    };
    let mut document = analyze(&request, &mut || false);
    highlight(&mut document, &mut || false);
    assert_eq!(check(&document, content), Ok(()), "{view:?} {content:?}");
    document.to_json()
}

fn expected() -> Value {
    let cases: Vec<Value> = CASES
        .iter()
        .map(|(name, content, title, syntax)| {
            let mut views = Map::new();
            for view in [View::Auto, View::Text, View::Code] {
                views.insert(view.as_str().to_owned(), Value::String(analyze_json(content, title, syntax, view)));
            }
            json!({"name": name, "content": content, "title": title, "syntax": syntax, "views": views})
        })
        .collect();
    json!({"engine": ENGINE, "cases": cases})
}

#[test]
fn the_parity_fixture_matches_the_engine_byte_for_byte() {
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(fixture_path()).unwrap()).unwrap();
    assert_eq!(fixture["engine"], json!(ENGINE));
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() >= 30);
    for case in cases {
        let field = |name: &str| case[name].as_str().unwrap();
        for view in [View::Auto, View::Text, View::Code] {
            let stored = case["views"][view.as_str()].as_str().unwrap();
            assert_eq!(
                analyze_json(field("content"), field("title"), field("syntax"), view),
                stored,
                "{} {view:?}",
                field("name")
            );
        }
    }
    assert_eq!(fixture, expected());
}

#[test]
#[ignore = "rewrites tests/fixtures/parity.json after an intended engine change"]
fn regenerate_the_parity_fixture() {
    let mut text = serde_json::to_string_pretty(&expected()).unwrap();
    text.push('\n');
    fs::write(fixture_path(), text).unwrap();
}

#[test]
fn highlighting_keeps_markers_and_bounds() {
    let code = "#!/usr/bin/env python3\nimport os\n\ndef run(path):\n    name = \"a\u{202e}b\u{200b}c\"  # note\u{7}\n    return os.path.join(path, name)\n";
    let content = format!("{code}{}", "x = 1\n".repeat(30));
    for view in [View::Auto, View::Code] {
        let request = Request {
            content: &content,
            title: "",
            view,
            syntax: None,
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        };
        let mut document = analyze(&request, &mut || false);
        let outcome = highlight(&mut document, &mut || false);
        assert_eq!((outcome.blocks, outcome.fallback), (1, None));
        assert_eq!(check(&document, &content), Ok(()));
        let doxland_intel::Block::Code(block) = &document.blocks[0] else {
            panic!("expected code");
        };
        assert!(block.highlighted);
        let markers: Vec<char> = block.lines[4]
            .iter()
            .filter_map(|s| match s {
                doxland_intel::Span::Marker(c) => Some(*c),
                _ => None,
            })
            .collect();
        assert_eq!(markers, ['\u{202e}', '\u{200b}', '\u{7}']);
    }
    let long = format!(
        "fn main() {{\n    let x = \"{}\";\n}}\n",
        "a".repeat(20_000)
    );
    let mut document = analyze(
        &Request {
            content: &long,
            title: "",
            view: View::Code,
            syntax: Some("rust"),
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || false,
    );
    let outcome = highlight(&mut document, &mut || false);
    assert_eq!(
        (outcome.blocks, outcome.fallback),
        (0, Some(doxland_intel::HighlightFallback::LongLine))
    );
    assert_eq!(check(&document, &long), Ok(()));
    let mut cancelled = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Code,
            syntax: Some("python"),
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || false,
    );
    let outcome = highlight(&mut cancelled, &mut || true);
    assert_eq!(
        outcome.fallback,
        Some(doxland_intel::HighlightFallback::Budget)
    );
    assert_eq!(check(&cancelled, &content), Ok(()));
}
