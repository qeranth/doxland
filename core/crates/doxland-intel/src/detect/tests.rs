use proptest::prelude::*;

use super::*;

#[test]
fn every_detected_id_is_a_site_language() {
    for lang in table::LANGS {
        assert!(crate::language(lang.id).is_some(), "{}", lang.id);
    }
    assert_eq!(crate::languages().len(), table::LANGS.len() + 1);
}

#[test]
fn stages_run_in_order() {
    let shebang = detect_syntax("x.rb", "#!/usr/bin/env python3\n# vim: ft=ruby\n");
    assert_eq!(
        (shebang.syntax, shebang.source),
        ("python", Source::Shebang)
    );
    let modeline = detect_syntax("", "{\"a\": 1}\n// vim: ft=javascript\n");
    assert_eq!(
        (modeline.syntax, modeline.source),
        ("javascript", Source::Modeline)
    );
    let structure = detect_syntax("notes.yaml", "{\"a\": 1}");
    assert_eq!(
        (structure.syntax, structure.source),
        ("json", Source::Structure)
    );
    assert_eq!(structure.confidence, 99);
    let fallback = detect_syntax("", "");
    assert_eq!(
        (fallback.syntax, fallback.source),
        ("text", Source::Fallback)
    );
    assert!(!fallback.detected());
}

#[test]
fn a_filename_alone_decides_weak_content() {
    let found = detect_syntax("query.sql", "x\n");
    assert_eq!((found.syntax, found.source), ("sql", Source::Filename));
    assert_eq!(found.confidence, 70);
}

#[test]
fn the_bom_and_crlf_are_ignored() {
    let found = detect_syntax("", "\u{feff}#!/bin/sh\r\necho hi\r\n");
    assert_eq!(found.syntax, "bash");
}

#[test]
fn input_is_bounded() {
    let long = "a\n".repeat(10_000);
    assert_eq!(prefix(&long).matches('\n').count(), MAX_LINES - 1);
    let wide = "é".repeat(MAX_BYTES);
    assert!(prefix(&wide).len() <= MAX_BYTES);
    assert!(prefix(&wide).is_char_boundary(prefix(&wide).len()));
}

#[test]
fn detection_is_fast_on_large_inputs() {
    let sample = "fn main() {\n    let mut total = 0;\n    for i in 0..10 { total += i; }\n    println!(\"{total}\");\n}\n";
    let content = sample.repeat(MAX_BYTES / sample.len() + 1);
    let started = std::time::Instant::now();
    for _ in 0..10 {
        assert_eq!(detect_syntax("", &content).syntax, "rust");
    }
    let per_run = started.elapsed() / 10;
    let limit = if cfg!(debug_assertions) { 400 } else { 5 };
    assert!(per_run.as_millis() <= limit, "{per_run:?}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn arbitrary_input_never_panics(title in ".{0,40}", content in ".{0,600}") {
        let found = detect_syntax(&title, &content);
        prop_assert!(crate::language(found.syntax).is_some());
        prop_assert!(found.confidence <= 100);
        prop_assert_eq!(found, detect_syntax(&title, &content));
    }

    #[test]
    fn code_like_noise_never_panics(content in "[#!/a-z(){};:=\\\\\\[\\] \\t\\n-]{0,400}") {
        let found = detect_syntax("", &content);
        prop_assert!(crate::language(found.syntax).is_some());
    }
}
