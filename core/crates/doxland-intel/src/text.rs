use unicode_script::Script as Sc;

use crate::document::{Observations, Stats};
use crate::script::{Class, Memo};
use crate::types::LineEndings;

pub(crate) const BOM: char = '\u{feff}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Control,
    Bidi,
    Invisible,
}

pub(crate) fn marker(c: char) -> Option<Marker> {
    match c {
        '\u{1}'..='\u{8}' | '\u{b}' | '\u{c}' | '\r' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}' => {
            Some(Marker::Control)
        }
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
            Some(Marker::Bidi)
        }
        '\u{ad}'
        | '\u{34f}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200d}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{2060}'..='\u{2064}'
        | '\u{206a}'..='\u{206f}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e007f}'
        | '\u{e0100}'..='\u{e01ef}' => Some(Marker::Invisible),
        _ => None,
    }
}

pub(crate) fn is_marker(c: char) -> bool {
    marker(c).is_some()
}

fn ascii_control_marker(b: u8) -> bool {
    matches!(b, 0x01..=0x08 | 0x0b..=0x1f | 0x7f)
}

pub(crate) fn prose_exception(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe0e}' | '\u{fe0f}')
}

pub(crate) fn visible(c: char) -> bool {
    !c.is_whitespace() && !is_marker(c)
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProseState {
    last_visible: bool,
}

impl ProseState {
    pub(crate) fn after_visible(self) -> bool {
        self.last_visible
    }

    pub(crate) fn is_marker(&mut self, c: char, next: Option<char>) -> bool {
        let marked = match c {
            '\u{200c}' | '\u{200d}' => !(self.last_visible && next.is_some_and(visible)),
            '\u{fe0e}' | '\u{fe0f}' => !self.last_visible,
            _ => is_marker(c),
        };
        match c {
            _ if marked => self.last_visible = false,
            '\u{200c}' | '\u{200d}' => self.last_visible = false,
            '\u{fe0e}' | '\u{fe0f}' => {}
            _ => self.last_visible = !c.is_whitespace(),
        }
        marked
    }
}

pub(crate) fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

pub(crate) fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawLine<'a> {
    pub(crate) text: &'a str,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) crlf: bool,
    pub(crate) newline: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Lines<'a> {
    content: &'a str,
    at: usize,
    done: bool,
}

pub(crate) fn lines(content: &str) -> Lines<'_> {
    let at = if content.starts_with(BOM) {
        BOM.len_utf8()
    } else {
        0
    };
    Lines {
        content,
        at,
        done: false,
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = RawLine<'a>;

    fn next(&mut self) -> Option<RawLine<'a>> {
        if self.done {
            return None;
        }
        let rest = self.content.get(self.at..).unwrap_or("");
        let start = self.at;
        let Some(newline) = rest.find('\n') else {
            self.done = true;
            return Some(RawLine {
                text: rest,
                start,
                end: self.content.len(),
                crlf: false,
                newline: false,
            });
        };
        let raw = &rest[..newline];
        let (text, crlf) = match raw.strip_suffix('\r') {
            Some(text) => (text, true),
            None => (raw, false),
        };
        self.at = start + newline + 1;
        if self.at >= self.content.len() {
            self.done = true;
        }
        Some(RawLine {
            text,
            start,
            end: self.at,
            crlf,
            newline: true,
        })
    }
}

pub(crate) fn line_count(content: &str) -> usize {
    newlines(content) + usize::from(!content.ends_with('\n'))
}

pub(crate) fn newlines(text: &str) -> usize {
    let mut count = 0;
    for byte in text.as_bytes() {
        count += usize::from(*byte == b'\n');
    }
    count
}

pub(crate) fn is_cjk(script: Sc) -> bool {
    matches!(script, Sc::Han | Sc::Hiragana | Sc::Katakana)
}

fn is_sea(script: Sc) -> bool {
    matches!(script, Sc::Thai | Sc::Lao | Sc::Khmer | Sc::Myanmar)
}

fn is_mark(class: Class) -> bool {
    class.script == Sc::Inherited
        || (!class.whitespace
            && !class.alphanumeric
            && !matches!(class.script, Sc::Common | Sc::Unknown))
}

fn connector(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '-' | '\u{200c}' | '\u{200d}')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Run {
    #[default]
    None,
    Word,
    Pending,
    Sea(u32),
}

#[derive(Debug, Default)]
pub(crate) struct WordCounter {
    run: Run,
    pub(crate) words: u32,
    pub(crate) cjk: u32,
}

impl WordCounter {
    fn close(&mut self) {
        match self.run {
            Run::Word | Run::Pending => self.words = self.words.saturating_add(1),
            Run::Sea(n) => self.words = self.words.saturating_add(n.div_ceil(5)),
            Run::None => {}
        }
        self.run = Run::None;
    }

    fn word(&mut self) {
        if !matches!(self.run, Run::Word | Run::Pending) {
            self.close();
        }
        self.run = Run::Word;
    }

    fn push_ascii(&mut self, b: u8) {
        if b.is_ascii_alphanumeric() {
            self.word();
        } else if matches!(b, b'\'' | b'-') && self.run == Run::Word {
            self.run = Run::Pending;
        } else {
            self.close();
        }
    }

    pub(crate) fn push(&mut self, c: char, memo: &mut Memo) {
        if let Ok(b) = u8::try_from(c)
            && b.is_ascii()
        {
            self.push_ascii(b);
            return;
        }
        let class = memo.class(c);
        if is_cjk(class.script) {
            self.close();
            self.words = self.words.saturating_add(1);
            self.cjk = self.cjk.saturating_add(1);
        } else if is_sea(class.script) && (class.alphanumeric || is_mark(class)) {
            if let Run::Sea(n) = self.run {
                self.run = Run::Sea(n.saturating_add(1));
            } else {
                self.close();
                self.run = Run::Sea(1);
            }
        } else if class.alphanumeric {
            self.word();
        } else if connector(c) && self.run == Run::Word {
            self.run = Run::Pending;
        } else if !(is_mark(class) && self.run == Run::Word) {
            self.close();
        }
    }

    pub(crate) fn finish(&mut self) {
        self.close();
    }
}

pub(crate) fn reading_seconds(words: u32, cjk: u32) -> u32 {
    if words == 0 {
        return 0;
    }
    let latin = u64::from(words.saturating_sub(cjk));
    let numerator = 60 * latin * 500 + 60 * u64::from(cjk) * 230;
    u32::try_from(numerator.div_ceil(115_000)).unwrap_or(u32::MAX)
}

#[derive(Debug, Default)]
struct MarkerTally {
    count: u32,
    first: Option<u32>,
}

impl MarkerTally {
    fn add(&mut self, line: u32) {
        self.count = self.count.saturating_add(1);
        if self.first.is_none() {
            self.first = Some(line);
        }
    }
}

pub(crate) fn measure(content: &str, memo: &mut Memo) -> (Stats, Observations) {
    let bom = content.starts_with(BOM);
    let mut words = WordCounter::default();
    let mut chars = 0usize;
    let (mut lf, mut crlf, mut tabs, mut trailing) = (0u32, 0u32, 0u32, 0u32);
    let mut tallies = [
        MarkerTally::default(),
        MarkerTally::default(),
        MarkerTally::default(),
    ];
    let mut number = 0u32;
    for line in lines(content) {
        number = number.saturating_add(1);
        if line.newline {
            if line.crlf {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
        if line.text.contains('\t') {
            tabs += 1;
        }
        let bare = if line.newline {
            line.text
        } else {
            line.text.strip_suffix('\r').unwrap_or(line.text)
        };
        if bare.ends_with([' ', '\t']) {
            trailing += 1;
        }
        if line.text.is_ascii() {
            for &b in line.text.as_bytes() {
                words.push_ascii(b);
                if ascii_control_marker(b) {
                    tallies[2].add(number);
                }
            }
            chars += line.text.len();
            words.push_ascii(b'\n');
            continue;
        }
        let mut prose = ProseState::default();
        let mut iter = line.text.chars().peekable();
        while let Some(c) = iter.next() {
            chars += 1;
            words.push(c, memo);
            if c.is_ascii() && !c.is_ascii_control() {
                prose.is_marker(c, None);
                continue;
            }
            if prose.is_marker(c, iter.peek().copied()) {
                let slot = match marker(c) {
                    Some(Marker::Control) => 2,
                    Some(Marker::Bidi) => 1,
                    _ => 0,
                };
                tallies[slot].add(number);
            }
        }
        words.push_ascii(b'\n');
    }
    words.finish();
    let total_chars =
        chars + usize::from(bom) + newlines(content) + usize::try_from(crlf).unwrap_or(0);
    let line_endings = match (lf, crlf) {
        (0, 0) => LineEndings::None,
        (_, 0) => LineEndings::Lf,
        (0, _) => LineEndings::Crlf,
        _ => LineEndings::Mixed,
    };
    let [invisible, bidi, controls] = tallies;
    let stats = Stats {
        bytes: to_u32(content.len()),
        chars: to_u32(total_chars),
        words: words.words,
        lines: to_u32(line_count(content)),
        cjk_chars: words.cjk,
        reading_seconds: reading_seconds(words.words, words.cjk),
    };
    let observations = Observations {
        bom,
        line_endings,
        final_newline: content.ends_with('\n'),
        tabs,
        trailing_spaces: trailing,
        invisible: invisible.count,
        invisible_line: invisible.first,
        bidi: bidi.count,
        bidi_line: bidi.first,
        controls: controls.count,
        controls_line: controls.first,
    };
    (stats, observations)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(content: &str) -> Vec<&str> {
        lines(content).map(|line| line.text).collect()
    }

    #[test]
    fn lines_split_like_the_spec() {
        assert_eq!(split("a\nb\n"), ["a", "b"]);
        assert_eq!(split("a\r\nb"), ["a", "b"]);
        assert_eq!(split("a\r\r\n"), ["a\r"]);
        assert_eq!(split("\n"), [""]);
        assert_eq!(split(""), [""]);
        assert_eq!(split("x\n\ny"), ["x", "", "y"]);
        assert_eq!(split("x\r"), ["x\r"]);
        assert_eq!(split("\u{feff}a\nb"), ["a", "b"]);
        for content in ["", "\n", "a", "a\n", "a\n\n", "\r\n\r\n", "\u{feff}"] {
            assert_eq!(split(content).len(), line_count(content), "{content:?}");
        }
    }

    #[test]
    fn markers_follow_the_set() {
        for c in [
            '\u{1}', '\u{8}', '\u{b}', '\u{c}', '\r', '\u{1b}', '\u{7f}', '\u{85}', '\u{9f}',
        ] {
            assert_eq!(marker(c), Some(Marker::Control), "{c:?}");
        }
        for c in [
            '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}',
        ] {
            assert_eq!(marker(c), Some(Marker::Bidi), "{c:?}");
        }
        for c in [
            '\u{ad}',
            '\u{34f}',
            '\u{115f}',
            '\u{1160}',
            '\u{17b4}',
            '\u{17b5}',
            '\u{180b}',
            '\u{180e}',
            '\u{180f}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{2028}',
            '\u{2029}',
            '\u{2060}',
            '\u{2064}',
            '\u{206a}',
            '\u{206f}',
            '\u{3164}',
            '\u{fe00}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{ffa0}',
            '\u{fff9}',
            '\u{fffb}',
            '\u{1d173}',
            '\u{1d17a}',
            '\u{e0000}',
            '\u{e007f}',
            '\u{e0100}',
            '\u{e01ef}',
        ] {
            assert_eq!(marker(c), Some(Marker::Invisible), "{c:?}");
        }
        for c in [
            '\t',
            '\n',
            ' ',
            'a',
            '\u{0}',
            '\u{a0}',
            '\u{2065}',
            '\u{e0080}',
            '\u{fffc}',
        ] {
            assert_eq!(marker(c), None, "{c:?}");
        }
    }

    fn prose_markers(text: &str) -> Vec<char> {
        let mut state = ProseState::default();
        let chars: Vec<char> = text.chars().collect();
        chars
            .iter()
            .enumerate()
            .filter(|(at, c)| state.is_marker(**c, chars.get(at + 1).copied()))
            .map(|(_, c)| *c)
            .collect()
    }

    #[test]
    fn joiners_stay_in_prose_between_visible_characters() {
        assert!(prose_markers("می\u{200c}خواهم").is_empty());
        assert!(prose_markers("👨\u{200d}👩\u{200d}👧").is_empty());
        assert!(prose_markers("❤\u{fe0f}").is_empty());
        assert!(prose_markers("🏳\u{fe0f}\u{200d}🌈").is_empty());
        assert_eq!(prose_markers("\u{200d}a"), ['\u{200d}']);
        assert_eq!(prose_markers("a\u{200d}"), ['\u{200d}']);
        assert_eq!(prose_markers("a \u{200d}b"), ['\u{200d}']);
        assert_eq!(
            prose_markers("a\u{200d}\u{200d}b"),
            ['\u{200d}', '\u{200d}']
        );
        assert_eq!(prose_markers("\u{fe0f}"), ['\u{fe0f}']);
        assert_eq!(prose_markers(" \u{fe0e}"), ['\u{fe0e}']);
        assert_eq!(prose_markers("a\u{fe0d}"), ['\u{fe0d}']);
        assert_eq!(prose_markers("a\u{200b}b"), ['\u{200b}']);
        assert_eq!(prose_markers("a\u{202e}b"), ['\u{202e}']);
    }

    #[test]
    fn words_follow_the_counting_rules() {
        let count = |text: &str| {
            let mut counter = WordCounter::default();
            let mut memo = Memo::new();
            text.chars().for_each(|c| counter.push(c, &mut memo));
            counter.finish();
            (counter.words, counter.cjk)
        };
        assert_eq!(count("hello world"), (2, 0));
        assert_eq!(count("don't stop-gap rock’n’roll"), (3, 0));
        assert_eq!(count("trailing- 'quoted'"), (2, 0));
        assert_eq!(count("日本語です"), (5, 5));
        assert_eq!(count("東京 tower"), (3, 2));
        assert_eq!(count("สวัสดีครับ"), (2, 0));
        assert_eq!(count("안녕하세요 세계"), (2, 0));
        assert_eq!(count("नमस्ते दुनिया"), (2, 0));
        assert_eq!(count("می‌خواهم بروم"), (2, 0));
        assert_eq!(count("a1 2b 3.14"), (4, 0));
        assert_eq!(count("   "), (0, 0));
    }

    #[test]
    fn reading_time_uses_integer_rounding() {
        assert_eq!(reading_seconds(0, 0), 0);
        assert_eq!(reading_seconds(1, 0), 1);
        assert_eq!(reading_seconds(230, 0), 60);
        assert_eq!(reading_seconds(231, 0), 61);
        assert_eq!(reading_seconds(500, 500), 60);
        assert_eq!(reading_seconds(u32::MAX, 0), 1_120_426_251);
    }

    fn measure_with(content: &str) -> (Stats, Observations) {
        measure(content, &mut Memo::new())
    }

    #[test]
    fn stats_and_observations_cover_the_whole_content() {
        let (stats, observations) =
            measure_with("\u{feff}one two\r\nthree\t \nfour\u{200b}five\u{202e}\n\u{7}x");
        assert_eq!(stats.lines, 4);
        assert_eq!(stats.words, 6);
        assert_eq!(stats.bytes, 37);
        assert_eq!(stats.chars, 31);
        assert!(observations.bom);
        assert_eq!(observations.line_endings, LineEndings::Mixed);
        assert!(!observations.final_newline);
        assert_eq!(observations.tabs, 1);
        assert_eq!(observations.trailing_spaces, 1);
        assert_eq!(
            (observations.invisible, observations.invisible_line),
            (1, Some(3))
        );
        assert_eq!((observations.bidi, observations.bidi_line), (1, Some(3)));
        assert_eq!(
            (observations.controls, observations.controls_line),
            (1, Some(4))
        );
        let (_, single) = measure_with("no newline");
        assert_eq!(single.line_endings, LineEndings::None);
        assert_eq!(single.invisible_line, None);
        let (_, crlf) = measure_with("a\r\nb\r\n");
        assert_eq!(crlf.line_endings, LineEndings::Crlf);
        assert!(crlf.final_newline);
        let (_, lone_cr) = measure_with("a\rb\r");
        assert_eq!(lone_cr.controls, 2);
        let (_, persian) = measure_with("می\u{200c}خواهم");
        assert_eq!(persian.invisible, 0);
    }
}
