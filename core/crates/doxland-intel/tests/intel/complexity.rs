use std::fmt::Write;
use std::time::{Duration, Instant};

use doxland_intel::limits::{CONTENT_BYTES_MAX, SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use doxland_intel::{Request, View, analyze, detect_syntax, summarize};

use crate::common::{check, marker};

const BUDGET: Duration = Duration::from_millis(50);

fn adversarial() -> Vec<(&'static str, String)> {
    let markers: String = (0u32..=0xe01ef)
        .filter_map(char::from_u32)
        .filter(|c| marker(*c))
        .collect();
    let mut cases = vec![
        ("2 MiB single line", "a".repeat(CONTENT_BYTES_MAX)),
        ("2 MiB single code line", "x = f(y); ".repeat(CONTENT_BYTES_MAX / 10)),
        ("2 MiB of spaces and tabs", " \t".repeat(CONTENT_BYTES_MAX / 2)),
        ("a million brackets", "[".repeat(1_000_000)),
        ("balanced brackets", format!("{}{}", "(".repeat(500_000), ")".repeat(500_000))),
        ("nested JSON past the depth limit", format!("{}{}", "[".repeat(200_000), "]".repeat(200_000))),
        ("nested JSON objects", "{\"a\":".repeat(100_000)),
        ("nested XML past the depth limit", "<a>".repeat(200_000)),
        ("billion laughs", "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [<!ENTITY lol \"lol\"><!ENTITY lol2 \"&lol;&lol;&lol;\">]>\n<lolz>&lol2;</lolz>\n".to_owned()),
        ("YAML with deep flow nesting", format!("key: {}\n", "[".repeat(300_000))),
        ("YAML with many keys", (0..60_000).fold(String::new(), |mut text, i| {
            let _ = writeln!(text, "k{i}: v");
            text
        })),
        ("CSV with unbalanced quotes", "\"a,b,c\n".repeat(200_000)),
        ("CSV wide rows", format!("{}\n", ",".repeat(1_500_000))),
        ("runs of stars", "*".repeat(1_000_000)),
        ("runs of underscores", "_a ".repeat(400_000)),
        ("runs of backticks", "`".repeat(1_000_000)),
        ("thousands of fences", "```\n".repeat(200_000)),
        ("alternating fences", "```x\n~~~\n".repeat(100_000)),
        ("a million short lines", "a\n".repeat(1_000_000)),
        ("a million blank lines", "\n".repeat(1_000_000)),
        ("many links", "https://example.org/a ".repeat(90_000)),
        ("long URL", format!("https://example.org/{}", "a/".repeat(500_000))),
        ("many IDN hosts", "https://ümläüt.example/ ".repeat(60_000)),
        ("markdown links", "[x](https://example.org/a) ".repeat(70_000)),
        ("markdown document", "# h\n- a\n> q\n**b** *i* `c`\n\n".repeat(40_000)),
        ("log lines", "2026-11-02T09:14:01.123456789+02:00 ERROR [worker-1] failed at step 3\n".repeat(25_000)),
        ("diff hunks", "@@ -1,2 +1,2 @@\n-a\n+b\n c\n".repeat(80_000)),
        ("box art", "┌─┬─┐│ │ │└─┴─┘\n".repeat(40_000)),
        ("CJK text", "日本語のテキストです。".repeat(60_000)),
        ("RTL paragraphs", "مرحبا بكم في الموقع وشكرا\n\n".repeat(40_000)),
        ("every marker character", markers.repeat(1_000)),
        ("mixed prose and code", "We met on Friday.\n\nfn main() {\n    let x = 1;\n}\n\n".repeat(30_000)),
    ];
    cases.push(("lone carriage returns", "a\r".repeat(900_000)));
    cases.push(("CRLF short lines", "x\r\n".repeat(600_000)));
    cases
}

fn timed<T>(mut work: impl FnMut() -> T) -> (T, Duration) {
    let mut fastest = Duration::MAX;
    let mut attempts = 0;
    loop {
        let start = Instant::now();
        let value = work();
        fastest = fastest.min(start.elapsed());
        attempts += 1;
        if fastest <= BUDGET || attempts == 3 {
            return (value, fastest);
        }
    }
}

#[test]
fn adversarial_inputs_stay_within_the_budget() {
    let mut slow = Vec::new();
    for (name, content) in adversarial() {
        for view in [View::Auto, View::Text, View::Code] {
            let request = Request {
                content: &content,
                title: "",
                view,
                syntax: None,
                max_lines: SHOWN_LINES_MAX,
                max_bytes: SHOWN_BYTES_MAX,
            };
            let (document, elapsed) = timed(|| analyze(&request, &mut || false));
            assert_eq!(check(&document, &content), Ok(()), "{name} {view:?}");
            if elapsed > BUDGET {
                slow.push(format!("{name} {view:?}: {elapsed:?}"));
            }
        }
        let (_, elapsed) = timed(|| summarize(&content, "", &mut || false));
        if elapsed > BUDGET {
            slow.push(format!("{name} summarize: {elapsed:?}"));
        }
        let (_, elapsed) = timed(|| detect_syntax("", &content));
        if elapsed > BUDGET {
            slow.push(format!("{name} detect_syntax: {elapsed:?}"));
        }
    }
    if !cfg!(debug_assertions) {
        assert!(slow.is_empty(), "{}", slow.join("\n"));
    }
}
