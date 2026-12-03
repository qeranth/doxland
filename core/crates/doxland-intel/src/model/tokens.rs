pub const IDENT: u8 = 0;
pub const KEYWORD: u8 = 1;
pub const NUMBER: u8 = 2;
pub const STRING: u8 = 3;
pub const COMMENT: u8 = 4;
pub const NEWLINE: u8 = 5;
pub const INDENT: u8 = 6;
pub const DEDENT: u8 = 7;
pub const OTHER: u8 = 63;
pub const CLASSES: u8 = 64;

const PUNCT: &[&str] = &[
    "===", "!==", "...", "==", "!=", "<=", ">=", "=>", "->", "::", ":=", "&&", "||", "++", "--",
    "+=", "-=", "*=", "/=", "<<", ">>", "|>", "<-", "**", "..", "(", ")", "[", "]", "{", "}", ";",
    ",", ".", ":", "=", "+", "-", "*", "/", "%", "<", ">", "!", "&", "|", "^", "~", "?", "@", "$",
    "#", "\\", "`",
];
const STRING_MAX: usize = 256;

pub fn key(window: [u8; 3]) -> u32 {
    (u32::from(window[0]) << 12) | (u32::from(window[1]) << 6) | u32::from(window[2])
}

fn punct(rest: &str) -> (u8, usize) {
    let bytes = rest.as_bytes();
    let first = bytes.first().copied();
    let found = PUNCT.iter().position(|op| {
        let op = op.as_bytes();
        first == op.first().copied() && bytes.starts_with(op)
    });
    match found {
        Some(index) => (u8::try_from(8 + index).unwrap_or(OTHER), PUNCT[index].len()),
        None => (OTHER, rest.chars().next().map_or(1, char::len_utf8)),
    }
}

fn string_end(rest: &str, quote: u8) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut at = 1;
    while at < bytes.len().min(STRING_MAX) {
        match bytes[at] {
            b'\\' => at += 2,
            b if b == quote => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

fn word_len(rest: &str) -> usize {
    let ascii = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if rest.as_bytes().get(ascii).is_none_or(u8::is_ascii) {
        return ascii;
    }
    rest[ascii..]
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(rest.len(), |(at, _)| ascii + at)
}

#[derive(Debug, Default)]
pub struct Tokens<'a> {
    pub classes: Vec<u8>,
    pub words: Vec<&'a str>,
    max: usize,
}

impl<'a> Tokens<'a> {
    pub fn new(max: usize) -> Tokens<'a> {
        Tokens {
            classes: Vec::new(),
            words: Vec::new(),
            max,
        }
    }

    fn push(&mut self, class: u8) -> bool {
        if self.classes.len() >= self.max {
            return false;
        }
        self.classes.push(class);
        true
    }

    fn line(&mut self, line: &'a str, block: &mut bool) -> bool {
        let mut at = 0;
        let bytes = line.as_bytes();
        let start = line.len() - line.trim_start().len();
        while at < line.len() {
            let rest = &line[at..];
            if *block {
                match rest.find("*/") {
                    Some(end) => {
                        *block = false;
                        at += end + 2;
                        continue;
                    }
                    None => return true,
                }
            }
            let b = bytes[at];
            if b == b' ' || b == b'\t' {
                at += 1;
                continue;
            }
            let line_start = at == start;
            let spaced = at == 0 || matches!(bytes[at - 1], b' ' | b'\t');
            let comment = rest.starts_with("//")
                || (b == b'#'
                    && spaced
                    && matches!(bytes.get(at + 1), None | Some(b' ' | b'!' | b'#')))
                || (rest.starts_with("-- ") && spaced)
                || (line_start && matches!(b, b';' | b'%'));
            if comment {
                return self.push(COMMENT);
            }
            if rest.starts_with("/*") {
                if !self.push(COMMENT) {
                    return false;
                }
                *block = true;
                at += 2;
                continue;
            }
            let (class, used) = if matches!(b, b'"' | b'\'' | b'`') {
                match string_end(rest, b) {
                    Some(end) => (STRING, end),
                    None => punct(rest),
                }
            } else if b.is_ascii_digit() {
                (NUMBER, word_len(rest).max(1))
            } else if b.is_ascii_alphabetic()
                || b == b'_'
                || (!b.is_ascii() && rest.chars().next().is_some_and(char::is_alphabetic))
            {
                let len = word_len(rest);
                if self.classes.len() < self.max {
                    self.words.push(&rest[..len]);
                }
                (IDENT, len)
            } else {
                punct(rest)
            };
            if !self.push(class) {
                return false;
            }
            at += used;
        }
        true
    }

    pub fn run(&mut self, lines: impl IntoIterator<Item = &'a str>) {
        let mut block = false;
        let mut indent: Option<usize> = None;
        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            if !block {
                let width = line
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .map(|b| if b == b'\t' { 4 } else { 1 })
                    .sum::<usize>();
                if let Some(previous) = indent {
                    let shift = match width.cmp(&previous) {
                        std::cmp::Ordering::Greater => Some(INDENT),
                        std::cmp::Ordering::Less => Some(DEDENT),
                        std::cmp::Ordering::Equal => None,
                    };
                    if let Some(class) = shift
                        && !self.push(class)
                    {
                        return;
                    }
                }
                indent = Some(width);
            }
            if !self.line(line, &mut block) || !self.push(NEWLINE) {
                return;
            }
        }
    }
}
