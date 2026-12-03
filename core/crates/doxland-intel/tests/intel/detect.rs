use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use doxland_intel::{Source, detect_syntax, language};
use serde_json::Value;

struct Case {
    file: String,
    title: String,
    expect: String,
    content: String,
}

fn corpus() -> Vec<Case> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("corpus/dev");
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    manifest["samples"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|sample| {
            let expect = sample.get("syntax")?.as_str()?.to_owned();
            let file = sample["file"].as_str().unwrap().to_owned();
            Some(Case {
                content: fs::read_to_string(dir.join(&file)).unwrap(),
                title: sample["title"].as_str().unwrap().to_owned(),
                expect,
                file,
            })
        })
        .collect()
}

fn marked(content: &str) -> bool {
    let lines: Vec<&str> = content.lines().collect();
    let head = lines.iter().take(5);
    let tail = lines.iter().rev().take(5);
    content.starts_with("#!")
        || lines.iter().take(2).any(|line| line.contains("-*-"))
        || head
            .chain(tail)
            .any(|line| [" vim:", " vi:", " ex:"].iter().any(|m| line.contains(m)))
}

#[test]
fn the_round_three_corpus_meets_the_acceptance_numbers() {
    let cases = corpus();
    let mut code = (0usize, 0usize);
    let mut text = (0usize, 0usize);
    let mut per_language: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut marked_failures = Vec::new();
    let mut failures = Vec::new();
    for case in &cases {
        let found = detect_syntax(&case.title, &case.content);
        assert!(language(found.syntax).is_some(), "{}", case.file);
        assert!(found.confidence <= 100);
        let hit = found.syntax == case.expect;
        if !hit {
            failures.push(format!(
                "{} expected {} got {} via {} ({})",
                case.file,
                case.expect,
                found.syntax,
                found.source.as_str(),
                found.confidence
            ));
        }
        if case.file.starts_with("detect/text/") {
            text.0 += 1;
            text.1 += usize::from(hit);
            continue;
        }
        if marked(&case.content) {
            assert!(
                matches!(found.source, Source::Shebang | Source::Modeline) || !hit,
                "{}",
                case.file
            );
            if !hit {
                marked_failures.push(case.file.clone());
            }
        }
        if case.expect != "text" {
            code.0 += 1;
            code.1 += usize::from(hit);
        }
        if !case.file.starts_with("detect/hard/") {
            let slot = per_language.entry(case.expect.clone()).or_default();
            slot.0 += 1;
            slot.1 += usize::from(hit);
        }
    }
    let report = failures.join("\n");
    assert!(marked_failures.is_empty(), "{marked_failures:?}");
    assert!(code.0 >= 380 && text.0 >= 60, "corpus too small");
    assert!(
        code.1 * 100 >= code.0 * 90,
        "code accuracy {}/{}\n{report}",
        code.1,
        code.0
    );
    assert!(
        text.1 * 100 >= text.0 * 95,
        "text accuracy {}/{}\n{report}",
        text.1,
        text.0
    );
    for (name, (total, hits)) in &per_language {
        assert!(*total >= 10, "{name} has {total} samples");
        assert!(*hits >= 7, "{name} {hits}/{total}\n{report}");
    }
    assert!(
        cases
            .iter()
            .filter(|c| c.file.starts_with("detect/hard/"))
            .count()
            >= 40
    );
}

#[test]
fn stages_report_their_source() {
    assert_eq!(
        detect_syntax("", "#!/usr/bin/env python3\nprint(1)\n").source,
        Source::Shebang
    );
    assert_eq!(
        detect_syntax("", "# vim: set ft=ruby:\nputs 1\n").source,
        Source::Modeline
    );
    assert_eq!(
        detect_syntax("", "{\"a\": [1, 2]}").source,
        Source::Structure
    );
    let titled = detect_syntax("notes.rs", "hello");
    assert_eq!((titled.syntax, titled.source), ("rust", Source::Filename));
    let fallback = detect_syntax("", "hello there");
    assert_eq!(
        (fallback.syntax, fallback.source),
        ("text", Source::Fallback)
    );
    assert!(!fallback.detected());
}
