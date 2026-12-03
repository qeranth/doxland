use proptest::prelude::*;

use super::*;

fn run<'a>(old: &'a str, new: &'a str) -> Diff<'a> {
    diff(old, new, &mut || false)
}

fn display(text: &str) -> Vec<String> {
    let lines = Lines::new(text);
    (0..lines.len())
        .map(|i| lines.display(i).to_owned())
        .collect()
}

fn joined(line: &Line<'_>) -> String {
    line.segments.iter().map(|s| s.text).collect()
}

fn apply(old: &str, result: &Diff<'_>) -> Vec<String> {
    let old_lines = display(old);
    let mut out = Vec::new();
    let mut pos = 0;
    for hunk in &result.hunks {
        let start = if hunk.old_count == 0 {
            hunk.old_start
        } else {
            hunk.old_start - 1
        };
        assert!(start >= pos, "hunks overlap");
        out.extend(old_lines[pos..start].iter().cloned());
        pos = start;
        for line in &hunk.lines {
            match line.kind {
                Kind::Equal => {
                    assert_eq!(line.old, Some(pos + 1));
                    assert_eq!(joined(line), old_lines[pos]);
                    out.push(joined(line));
                    pos += 1;
                }
                Kind::Delete => {
                    assert_eq!(line.old, Some(pos + 1));
                    assert_eq!(joined(line), old_lines[pos]);
                    pos += 1;
                }
                Kind::Insert => {
                    assert_eq!(line.new, Some(out.len() + 1));
                    out.push(joined(line));
                }
            }
        }
    }
    out.extend(old_lines[pos..].iter().cloned());
    out
}

fn kinds(result: &Diff<'_>) -> Vec<(&'static str, String)> {
    result
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .map(|l| (l.kind.as_str(), joined(l)))
        .collect()
}

fn changed(result: &Diff<'_>) -> Vec<(&'static str, String)> {
    kinds(result)
        .into_iter()
        .filter(|(kind, _)| *kind != "eq")
        .collect()
}

#[test]
fn identical_inputs_have_no_hunks() {
    let result = run("a\nb\n", "a\nb\n");
    assert!(result.identical);
    assert!(result.hunks.is_empty());
    assert_eq!(result.stats.unchanged, 2);
    assert_eq!(
        result.to_json(1, 2),
        r#"{"from":1,"to":2,"mode":"lines","identical":true,"stats":{"added":0,"removed":0,"unchanged":2},"hunks":[],"truncated":false}"#
    );
    assert!(run("", "").identical);
}

#[test]
fn insertions_and_deletions_get_context_and_numbers() {
    let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    let new = "1\n2\n3\n4\n5\nnew\n6\n7\n8\n9\n10\n";
    let result = run(old, new);
    assert_eq!(result.mode, Mode::Lines);
    assert_eq!(
        result.stats,
        Stats {
            added: 1,
            removed: 0,
            unchanged: 10
        }
    );
    let hunk = &result.hunks[0];
    assert_eq!(
        (
            hunk.old_start,
            hunk.old_count,
            hunk.new_start,
            hunk.new_count
        ),
        (3, 6, 3, 7)
    );
    assert_eq!(hunk.lines[3].kind, Kind::Insert);
    assert_eq!(hunk.lines[3].new, Some(6));
    assert_eq!(hunk.lines[3].old, None);
    let gone = run(old, "1\n2\n3\n4\n6\n7\n8\n9\n10\n");
    assert_eq!(changed(&gone), [("del", "5".to_owned())]);
}

#[test]
fn empty_sides_are_whole_insertions_or_deletions() {
    let created = run("", "a\nb\n");
    let hunk = &created.hunks[0];
    assert_eq!(
        (
            hunk.old_start,
            hunk.old_count,
            hunk.new_start,
            hunk.new_count
        ),
        (0, 0, 1, 2)
    );
    let erased = run("a\nb\n", "");
    let hunk = &erased.hunks[0];
    assert_eq!(
        (
            hunk.old_start,
            hunk.old_count,
            hunk.new_start,
            hunk.new_count
        ),
        (1, 2, 0, 0)
    );
    assert_eq!(erased.stats.removed, 2);
}

#[test]
fn a_missing_final_newline_is_a_change() {
    let result = run("a\nb\n", "a\nb");
    assert!(!result.identical);
    assert_eq!(
        changed(&result),
        [("del", "b".to_owned()), ("ins", "b".to_owned())]
    );
}

#[test]
fn crlf_lines_differ_but_display_without_the_carriage_return() {
    let result = run("a\r\nb\r\n", "a\nb\n");
    assert_eq!(result.stats.removed, 2);
    for line in result.hunks.iter().flat_map(|h| &h.lines) {
        assert!(line.segments.iter().all(|s| !s.text.contains(['\r', '\n'])));
    }
}

#[test]
fn whitespace_changes_show_as_word_segments() {
    let result = run(
        "fn main() {\n    let x = 1;\n}\n",
        "fn main() {\n    let x =  1;\n}\n",
    );
    let lines: Vec<&Line<'_>> = result.hunks[0].lines.iter().collect();
    let del = lines.iter().find(|l| l.kind == Kind::Delete).unwrap();
    let ins = lines.iter().find(|l| l.kind == Kind::Insert).unwrap();
    assert!(
        del.segments
            .iter()
            .any(|s| s.class == Class::Deleted && s.text == " ")
    );
    assert!(
        ins.segments
            .iter()
            .any(|s| s.class == Class::Added && s.text == "  ")
    );
}

#[test]
fn moved_blocks_are_a_deletion_and_an_insertion() {
    let old = "a\nb\nc\nd\ne\nf\n";
    let new = "d\ne\nf\na\nb\nc\n";
    let result = run(old, new);
    assert_eq!(result.stats.added, 3);
    assert_eq!(result.stats.removed, 3);
    assert_eq!(apply(old, &result), display(new));
}

#[test]
fn distant_changes_become_separate_hunks_and_near_ones_merge() {
    let old = (1..=40)
        .map(|i| format!("{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let mut new = old
        .replace("\n5\n", "\nfive\n")
        .replace("\n30\n", "\nthirty\n");
    let result = run(&old, &new);
    assert_eq!(result.hunks.len(), 2);
    new = old
        .replace("\n5\n", "\nfive\n")
        .replace("\n12\n", "\ntwelve\n");
    assert_eq!(run(&old, &new).hunks.len(), 1);
    new = old
        .replace("\n5\n", "\nfive\n")
        .replace("\n13\n", "\nthirteen\n");
    assert_eq!(run(&old, &new).hunks.len(), 2);
}

#[test]
fn insertions_slide_to_end_on_a_blank_line() {
    let old = "fn a() {\n}\n\nfn c() {\n}\n";
    let new = "fn a() {\n}\n\nfn b() {\n}\n\nfn c() {\n}\n";
    let inserted: Vec<String> = changed(&run(old, new))
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert_eq!(inserted, ["fn b() {", "}", ""]);
}

#[test]
fn unpaired_and_dissimilar_lines_are_whole_segments() {
    let result = run("alpha beta gamma\n", "one two three\nfour\n");
    for line in result.hunks.iter().flat_map(|h| &h.lines) {
        assert_eq!(line.segments.len(), 1);
    }
}

#[test]
fn long_lines_are_cut_at_a_character_boundary() {
    let old = format!("{}\n", "é".repeat(3000));
    let result = run(&old, "x\n");
    let line = &result.hunks[0].lines[0];
    assert!(line.cut);
    assert_eq!(joined(line).chars().count(), MAX_LINE_CHARS);
    let many = (0..200)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let other = (0..200)
        .map(|i| {
            if i % 2 == 0 {
                format!("w{i}")
            } else {
                format!("v{i}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let paired = run(&many, &other);
    for line in paired.hunks.iter().flat_map(|h| &h.lines) {
        assert!(line.segments.len() <= MAX_LINE_SEGMENTS);
    }
}

#[test]
fn output_is_truncated_after_the_line_cap() {
    let new = (0..6000)
        .map(|i| format!("{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let result = run("", &new);
    assert!(result.truncated);
    let emitted: usize = result.hunks.iter().map(|h| h.lines.len()).sum();
    assert_eq!(emitted, MAX_OUTPUT_LINES);
    assert_eq!(result.stats.added, 6000);
    assert_eq!(result.hunks[0].new_count, MAX_OUTPUT_LINES);
}

#[test]
fn large_middles_fall_back_to_coarse() {
    let old = (0..20_001)
        .map(|i| format!("o{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let new = (0..10)
        .map(|i| format!("n{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let result = run(&old, &new);
    assert_eq!(result.mode, Mode::Coarse);
    assert_eq!(result.stats.removed, 20_001);
    assert_eq!(result.stats.added, 10);
}

#[test]
fn inputs_over_the_size_bound_are_coarse() {
    let line = "x".repeat(1023) + "\n";
    let old = line.repeat(MAX_INPUT_BYTES / line.len() + 1);
    let new = format!("{old}tail\n");
    let result = run(&old, &new);
    assert_eq!(result.mode, Mode::Coarse);
    assert_eq!(apply(&old, &result), display(&new));
    let small = run(&old[..line.len() * 8], &new[old.len() - line.len() * 8..]);
    assert_eq!(small.mode, Mode::Lines);
}

#[test]
fn pathological_inputs_finish_coarse_within_the_step_cap() {
    let old = (0..20_000)
        .map(|i| format!("{}\n", i % 2))
        .collect::<Vec<_>>()
        .concat();
    let new = (0..20_000)
        .map(|i| format!("{}\n", (i / 7) % 3))
        .collect::<Vec<_>>()
        .concat();
    let started = std::time::Instant::now();
    let result = run(&old, &new);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    assert!(matches!(result.mode, Mode::Coarse | Mode::Lines));
    let distinct = (0..15_000)
        .map(|i| format!("a{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let other = (0..15_000)
        .map(|i| format!("b{i}\n"))
        .collect::<Vec<_>>()
        .concat();
    assert_eq!(run(&distinct, &other).mode, Mode::Coarse);
}

#[test]
fn an_expired_deadline_gives_a_coarse_result() {
    let old = (0..2000)
        .map(|i| format!("{}\n", i % 5))
        .collect::<Vec<_>>()
        .concat();
    let new = (0..2000)
        .map(|i| format!("{}\n", i % 7))
        .collect::<Vec<_>>()
        .concat();
    let result = diff(&old, &new, &mut || true);
    assert_eq!(result.mode, Mode::Coarse);
    assert_eq!(apply(&old, &result), display(&new));
}

#[test]
fn json_matches_the_contract_shape() {
    let result = run(
        "server {\n    listen 8080;\n}\n",
        "server {\n    listen 127.0.0.1:8080;\n}\n",
    );
    let json = result.to_json(2, 3);
    assert!(json.starts_with(r#"{"from":2,"to":3,"mode":"lines","identical":false,"stats":{"added":1,"removed":1,"unchanged":2},"hunks":[{"old_start":1,"old_count":3,"new_start":1,"new_count":3,"lines":[["eq",1,1,[["t","server {"]],false],["del",2,null,"#));
    assert!(json.ends_with(r#"],"truncated":false}"#));
    assert!(json.contains(r#"["a","127.0.0.1:"]"#));
}

fn texts() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("a\n".to_owned()),
            Just("b\n".to_owned()),
            Just("\n".to_owned()),
            Just("c d\n".to_owned()),
            Just("c  d\r\n".to_owned()),
            Just("é\u{202e}x\n".to_owned()),
            "[a-c ]{0,6}\n",
            "[a-c]{0,3}",
        ],
        0..40,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn applying_the_hunks_gives_the_new_text(old in texts(), new in texts()) {
        let result = run(&old, &new);
        prop_assert!(!result.truncated);
        prop_assert_eq!(apply(&old, &result), display(&new));
        prop_assert_eq!(result.stats.unchanged + result.stats.removed, Lines::new(&old).len());
        prop_assert_eq!(result.stats.unchanged + result.stats.added, Lines::new(&new).len());
        for line in result.hunks.iter().flat_map(|h| &h.lines) {
            prop_assert!(line.segments.iter().all(|s| !s.text.contains('\n') && !s.text.is_empty()));
            prop_assert!(line.segments.windows(2).all(|w| w[0].class != w[1].class));
        }
    }

    #[test]
    fn diffs_are_deterministic(old in texts(), new in texts()) {
        prop_assert_eq!(run(&old, &new).to_json(1, 2), run(&old, &new).to_json(1, 2));
    }

    #[test]
    fn arbitrary_strings_never_panic(old in ".{0,200}", new in ".{0,200}") {
        let json = run(&old, &new).to_json(1, 2);
        let head = r#"{"from":1,"to":2,"mode":""#;
        prop_assert!(json.starts_with(head));
    }
}
