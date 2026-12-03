use serde::ser::{Serialize, SerializeTuple, Serializer};
use unicode_normalization::char::is_combining_mark;

use crate::types::SearchMode;

pub const SOURCE_MAX_BYTES: usize = 65_536;
pub const WINDOW_MAX_CHARS: usize = 160;
pub const MARKS_MAX: usize = 3;
pub const SEGMENTS_MAX: usize = 16;
pub const TERMS_MAX: usize = 16;
pub const TERM_MAX_CHARS: usize = 100;

const ELLIPSIS: &str = "\u{2026}";
const REPLACEMENT: char = '\u{FFFD}';
const SNAP_CHARS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentClass {
    Text,
    Match,
}

impl SegmentClass {
    pub fn as_str(self) -> &'static str {
        match self {
            SegmentClass::Text => "t",
            SegmentClass::Match => "m",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub class: SegmentClass,
    pub text: String,
}

impl Serialize for Segment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(2)?;
        tuple.serialize_element(self.class.as_str())?;
        tuple.serialize_element(&self.text)?;
        tuple.end()
    }
}

pub(crate) fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

fn source_prefix(content: &str) -> &str {
    if content.len() <= SOURCE_MAX_BYTES {
        return content;
    }
    let mut end = SOURCE_MAX_BYTES;
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    &content[..end]
}

fn prepared_terms(terms: &[String]) -> Vec<Vec<char>> {
    let mut out: Vec<Vec<char>> = Vec::new();
    for term in terms {
        let folded: Vec<char> = term.chars().map(fold).collect();
        if folded.is_empty()
            || folded.len() > TERM_MAX_CHARS
            || folded.first().is_some_and(|c| c.is_whitespace())
            || folded.last().is_some_and(|c| c.is_whitespace())
            || folded.iter().any(|c| c.is_control())
            || out.contains(&folded)
        {
            continue;
        }
        out.push(folded);
        if out.len() == TERMS_MAX {
            break;
        }
    }
    out.sort_by_key(|term| std::cmp::Reverse(term.len()));
    out
}

fn matches_at(folded: &[char], at: usize, term: &[char], mode: SearchMode) -> bool {
    let end = at + term.len();
    if end > folded.len() || folded[at..end] != *term {
        return false;
    }
    match mode {
        SearchMode::Fuzzy => true,
        SearchMode::Fts => {
            (at == 0 || !is_word(folded[at - 1])) && (end == folded.len() || !is_word(folded[end]))
        }
    }
}

fn first_match(folded: &[char], terms: &[Vec<char>], mode: SearchMode) -> Option<(usize, usize)> {
    let text: String = folded.iter().collect();
    let offsets: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
    let mut best: Option<(usize, usize)> = None;
    for term in terms {
        let needle: String = term.iter().collect();
        for (offset, _) in text.match_indices(needle.as_str()) {
            let Ok(at) = offsets.binary_search(&offset) else {
                continue;
            };
            if best.is_some_and(|(start, _)| start <= at) {
                break;
            }
            if matches_at(folded, at, term, mode) {
                best = Some((at, term.len()));
                break;
            }
        }
    }
    best
}

fn window(chars: &[char], start: usize, len: usize) -> (usize, usize) {
    let total = chars.len();
    let context = WINDOW_MAX_CHARS.saturating_sub(len) / 2;
    let mut from = start.saturating_sub(context);
    let mut to = (from + WINDOW_MAX_CHARS).min(total);
    from = to.saturating_sub(WINDOW_MAX_CHARS).min(from);
    if from > 0
        && let Some(space) = chars[from..start.min(from + SNAP_CHARS)]
            .iter()
            .position(|c| c.is_whitespace())
    {
        from += space + 1;
    }
    let match_end = start + len;
    if to < total
        && to > match_end
        && let Some(space) = chars[to.saturating_sub(SNAP_CHARS).max(match_end)..to]
            .iter()
            .rposition(|c| c.is_whitespace())
    {
        to = to.saturating_sub(SNAP_CHARS).max(match_end) + space;
    }
    (from, to)
}

fn marks(
    folded: &[char],
    from: usize,
    to: usize,
    terms: &[Vec<char>],
    mode: SearchMode,
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = from;
    while at < to && found.len() < MARKS_MAX {
        let hit = terms
            .iter()
            .find(|term| at + term.len() <= to && matches_at(folded, at, term, mode));
        if let Some(term) = hit {
            found.push((at, at + term.len()));
            at += term.len();
        } else {
            at += 1;
        }
    }
    found
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'
            | '\u{2060}'..='\u{2064}'
            | '\u{206A}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0D}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn is_visible(c: Option<char>) -> bool {
    c.is_some_and(|c| {
        !c.is_whitespace()
            && !c.is_control()
            && !is_bidi_control(c)
            && !is_invisible(c)
            && !matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE0E}' | '\u{FE0F}')
    })
}

fn sanitize(chars: &[char], from: usize, to: usize, out: &mut String) {
    for index in from..to {
        let c = chars[index];
        let before = index.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(index + 1).copied();
        let mapped = if c.is_whitespace() {
            ' '
        } else if c.is_control() || is_bidi_control(c) || is_invisible(c) {
            REPLACEMENT
        } else if matches!(c, '\u{200C}' | '\u{200D}') {
            if is_visible(before) && is_visible(after) {
                c
            } else {
                REPLACEMENT
            }
        } else if matches!(c, '\u{FE0E}' | '\u{FE0F}') {
            if is_visible(before) { c } else { REPLACEMENT }
        } else {
            c
        };
        if mapped == ' ' && out.ends_with(' ') {
            continue;
        }
        out.push(mapped);
    }
}

fn push(segments: &mut Vec<Segment>, class: SegmentClass, text: String) {
    if text.is_empty() {
        return;
    }
    if class == SegmentClass::Text
        && let Some(last) = segments.last_mut()
        && last.class == SegmentClass::Text
    {
        last.text.push_str(&text);
        return;
    }
    segments.push(Segment { class, text });
}

pub fn build(content: &str, terms: &[String], mode: SearchMode) -> Option<Vec<Segment>> {
    let source = source_prefix(content);
    let truncated = source.len() < content.len();
    let terms = prepared_terms(terms);
    if terms.is_empty() {
        return None;
    }
    let chars: Vec<char> = source.chars().collect();
    let folded: Vec<char> = chars.iter().copied().map(fold).collect();
    let (start, len) = first_match(&folded, &terms, mode)?;
    let (from, to) = window(&chars, start, len);
    let found = marks(&folded, from, to, &terms, mode);
    let mut body = Vec::new();
    let mut cursor = from;
    for (mark_start, mark_end) in found {
        let mut text = String::new();
        sanitize(&chars, cursor, mark_start, &mut text);
        push(&mut body, SegmentClass::Text, text);
        let mut text = String::new();
        sanitize(&chars, mark_start, mark_end, &mut text);
        push(&mut body, SegmentClass::Match, text);
        cursor = mark_end;
    }
    let mut text = String::new();
    sanitize(&chars, cursor, to, &mut text);
    push(&mut body, SegmentClass::Text, text);
    let ellipsis = || Segment {
        class: SegmentClass::Text,
        text: ELLIPSIS.to_owned(),
    };
    let mut segments = Vec::with_capacity(body.len() + 2);
    if from > 0 {
        segments.push(ellipsis());
    }
    segments.append(&mut body);
    if to < chars.len() || truncated {
        segments.push(ellipsis());
    }
    segments.truncate(SEGMENTS_MAX);
    segments
        .iter()
        .any(|segment| segment.class == SegmentClass::Match)
        .then_some(segments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn terms(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn flat(segments: &[Segment]) -> String {
        segments
            .iter()
            .map(|segment| match segment.class {
                SegmentClass::Text => segment.text.clone(),
                SegmentClass::Match => format!("[{}]", segment.text),
            })
            .collect()
    }

    #[test]
    fn short_content_is_marked_without_ellipses() {
        let segments = build(
            "deploy the Rust kernel today",
            &terms(&["rust"]),
            SearchMode::Fts,
        )
        .unwrap();
        assert_eq!(flat(&segments), "deploy the [Rust] kernel today");
        assert_eq!(
            serde_json::to_string(&segments).unwrap(),
            r#"[["t","deploy the "],["m","Rust"],["t"," kernel today"]]"#
        );
    }

    #[test]
    fn whole_words_for_fts_and_substrings_for_fuzzy() {
        let content = "trusty rust rusted";
        let fts = build(content, &terms(&["rust"]), SearchMode::Fts).unwrap();
        assert_eq!(flat(&fts), "trusty [rust] rusted");
        let fuzzy = build(content, &terms(&["rust"]), SearchMode::Fuzzy).unwrap();
        assert_eq!(flat(&fuzzy), "t[rust]y [rust] [rust]ed");
        assert!(build("trusty", &terms(&["rust"]), SearchMode::Fts).is_none());
    }

    #[test]
    fn long_content_gets_a_bounded_window_with_ellipses() {
        let before = "lorem ipsum ".repeat(40);
        let after = " dolor sit amet".repeat(40);
        let content = format!("{before}needle{after}");
        let segments = build(&content, &terms(&["needle"]), SearchMode::Fts).unwrap();
        assert_eq!(segments.first().unwrap().text, ELLIPSIS);
        assert_eq!(segments.last().unwrap().text, ELLIPSIS);
        assert_eq!(segments.first().unwrap().class, SegmentClass::Text);
        let visible: usize = segments[1..segments.len() - 1]
            .iter()
            .map(|segment| segment.text.chars().count())
            .sum();
        assert!(visible <= WINDOW_MAX_CHARS, "{visible}");
        assert!(flat(&segments).contains("[needle]"));
        let first = &segments[1].text;
        assert!(
            first.starts_with("lorem") || first.starts_with("ipsum"),
            "{first}"
        );
        let last = &segments[segments.len() - 2].text;
        assert!(
            last.ends_with("dolor") || last.ends_with("sit") || last.ends_with("amet"),
            "{last}"
        );
    }

    #[test]
    fn at_most_three_marks_and_sixteen_segments() {
        let content = "a b ".repeat(10) + &"cat ".repeat(20);
        let segments = build(&content, &terms(&["cat", "b"]), SearchMode::Fts).unwrap();
        let marks = segments
            .iter()
            .filter(|segment| segment.class == SegmentClass::Match)
            .count();
        assert_eq!(marks, MARKS_MAX);
        assert!(segments.len() <= SEGMENTS_MAX);
    }

    #[test]
    fn longest_term_wins_at_the_same_position() {
        let segments = build(
            "hello world peace",
            &terms(&["hello", "hello world"]),
            SearchMode::Fuzzy,
        )
        .unwrap();
        assert_eq!(flat(&segments), "[hello world] peace");
    }

    #[test]
    fn matching_is_case_insensitive_across_scripts() {
        let turkish = build(
            "Merhaba İSTANBUL şehri",
            &terms(&["istanbul"]),
            SearchMode::Fts,
        )
        .unwrap();
        assert_eq!(flat(&turkish), "Merhaba [İSTANBUL] şehri");
        let greek = build("ΚΑΛΗΜΕΡΑ κόσμε", &terms(&["καλημερα"]), SearchMode::Fts).unwrap();
        assert_eq!(flat(&greek), "[ΚΑΛΗΜΕΡΑ] κόσμε");
        let arabic = build("مرحبا بالعالم", &terms(&["بالعالم"]), SearchMode::Fts).unwrap();
        assert_eq!(flat(&arabic), "مرحبا [بالعالم]");
        let cjk = build("你好世界服务器", &terms(&["世界"]), SearchMode::Fuzzy).unwrap();
        assert_eq!(flat(&cjk), "你好[世界]服务器");
    }

    #[test]
    fn combining_marks_are_part_of_words() {
        assert!(build("हिन्दी भाषा", &terms(&["हिन"]), SearchMode::Fts).is_none());
        let whole = build("हिन्दी भाषा", &terms(&["हिन्दी"]), SearchMode::Fts).unwrap();
        assert_eq!(flat(&whole), "[हिन्दी] भाषा");
    }

    #[test]
    fn controls_bidi_and_invisible_characters_are_replaced() {
        let content = "a\u{202E}b\u{200B}c\u{0007}d\u{2066}needle\u{FEFF}e\u{E0041}f";
        let segments = build(content, &terms(&["needle"]), SearchMode::Fuzzy).unwrap();
        let text = flat(&segments);
        assert_eq!(
            text,
            "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}[needle]\u{FFFD}e\u{FFFD}f"
        );
        for segment in &segments {
            assert!(
                !segment
                    .text
                    .chars()
                    .any(|c| c.is_control() || is_bidi_control(c) || is_invisible(c))
            );
        }
    }

    #[test]
    fn whitespace_collapses_and_joiners_survive_only_between_letters() {
        let segments = build(
            "one\n\n\ttwo\r\nneedle",
            &terms(&["needle"]),
            SearchMode::Fts,
        )
        .unwrap();
        assert_eq!(flat(&segments), "one two [needle]");
        let persian = build(
            "می\u{200C}خواهم needle",
            &terms(&["needle"]),
            SearchMode::Fts,
        )
        .unwrap();
        assert_eq!(flat(&persian), "می\u{200C}خواهم [needle]");
        let stray = build("\u{200D} needle", &terms(&["needle"]), SearchMode::Fts).unwrap();
        assert_eq!(flat(&stray), "\u{FFFD} [needle]");
        let emoji = build(
            "love \u{2764}\u{FE0F} needle",
            &terms(&["needle"]),
            SearchMode::Fts,
        )
        .unwrap();
        assert_eq!(flat(&emoji), "love \u{2764}\u{FE0F} [needle]");
    }

    #[test]
    fn only_the_first_64_kib_are_searched() {
        let mut content = "x".repeat(SOURCE_MAX_BYTES - 1);
        content.push('é');
        content.push_str(" needle");
        assert!(build(&content, &terms(&["needle"]), SearchMode::Fuzzy).is_none());
        let near = format!(
            "{} needle {}",
            "y ".repeat(1000),
            "z".repeat(SOURCE_MAX_BYTES)
        );
        let segments = build(&near, &terms(&["needle"]), SearchMode::Fts).unwrap();
        assert_eq!(segments.last().unwrap().text, ELLIPSIS);
    }

    #[test]
    fn unusable_terms_are_ignored() {
        assert!(build("text", &[], SearchMode::Fts).is_none());
        assert!(
            build(
                "text",
                &terms(&["", " text", "text ", "\u{0}"]),
                SearchMode::Fuzzy
            )
            .is_none()
        );
        assert!(
            build(
                "text",
                &terms(&[&"t".repeat(TERM_MAX_CHARS + 1)]),
                SearchMode::Fuzzy
            )
            .is_none()
        );
        assert!(build("", &terms(&["text"]), SearchMode::Fuzzy).is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn snippets_are_always_bounded_and_clean(
            content in "\\PC{0,600}",
            raw_terms in proptest::collection::vec("\\PC{1,12}", 0..6),
            fts in any::<bool>(),
        ) {
            let mode = if fts { SearchMode::Fts } else { SearchMode::Fuzzy };
            if let Some(segments) = build(&content, &raw_terms, mode) {
                prop_assert!(segments.len() <= SEGMENTS_MAX);
                let marks = segments.iter().filter(|s| s.class == SegmentClass::Match).count();
                prop_assert!((1..=MARKS_MAX).contains(&marks));
                let body: usize = segments
                    .iter()
                    .filter(|s| s.text != ELLIPSIS)
                    .map(|s| s.text.chars().count())
                    .sum();
                prop_assert!(body <= WINDOW_MAX_CHARS);
                for segment in &segments {
                    prop_assert!(!segment.text.is_empty());
                    prop_assert!(!segment.text.chars().any(|c| c.is_control() || is_bidi_control(c) || is_invisible(c)));
                }
            }
        }

        #[test]
        fn a_present_term_is_always_found(
            prefix in "[a-z ]{0,300}",
            suffix in "[a-z ]{0,300}",
        ) {
            let content = format!("{prefix} needle {suffix}");
            let segments = build(&content, &terms(&["needle"]), SearchMode::Fts);
            prop_assert!(segments.is_some_and(|s| s.iter().any(|seg| seg.class == SegmentClass::Match && seg.text == "needle")));
        }
    }
}
