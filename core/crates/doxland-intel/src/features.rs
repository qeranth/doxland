use crate::logs;
use crate::markdown;
use crate::text::cut;

pub(crate) const FEATURE_BYTES: usize = 4_096;
pub(crate) const GAPS_MAX: usize = 8;

pub(crate) const SEMI_END: u32 = 1;
pub(crate) const BRACE: u32 = 1 << 1;
pub(crate) const COLON_BLOCK: u32 = 1 << 2;
pub(crate) const OPERATOR: u32 = 1 << 3;
pub(crate) const CALL: u32 = 1 << 4;
pub(crate) const MEMBER: u32 = 1 << 5;
pub(crate) const ASSIGN: u32 = 1 << 6;
pub(crate) const COMMENT: u32 = 1 << 7;
pub(crate) const STRING: u32 = 1 << 8;
pub(crate) const CAMEL: u32 = 1 << 9;
pub(crate) const SNAKE: u32 = 1 << 10;
pub(crate) const KEYWORD: u32 = 1 << 11;
pub(crate) const TAG: u32 = 1 << 12;
pub(crate) const SIGIL: u32 = 1 << 13;
pub(crate) const BRACKETS: u32 = 1 << 14;
pub(crate) const CONTINUED: u32 = 1 << 15;
pub(crate) const TIGHT_COMMA: u32 = 1 << 16;
pub(crate) const PREPROCESSOR: u32 = 1 << 17;
pub(crate) const COMMAND: u32 = 1 << 18;

const STRONG_KEYWORDS: &[&str] = &[
    "#define",
    "#endif",
    "#ifdef",
    "#ifndef",
    "#include",
    "#pragma",
    "async",
    "await",
    "const",
    "def",
    "defer",
    "defn",
    "defun",
    "elif",
    "elsif",
    "enum",
    "esac",
    "export",
    "extern",
    "fi",
    "fn",
    "foreach",
    "func",
    "function",
    "impl",
    "import",
    "interface",
    "lambda",
    "let",
    "namespace",
    "package",
    "printf",
    "println",
    "private",
    "protected",
    "pub",
    "public",
    "require",
    "static",
    "struct",
    "sub",
    "typedef",
    "unless",
    "use",
    "using",
    "var",
    "void",
    "yield",
];
const KEYWORD_BYTES_MAX: usize = 9;
const WEAK_KEYWORDS: &[&str] = &[
    "alter", "begin", "break", "case", "catch", "class", "continue", "create", "delete", "do",
    "done", "drop", "echo", "else", "end", "except", "finally", "for", "from", "if", "insert",
    "local", "match", "module", "my", "new", "print", "raise", "return", "select", "set", "switch",
    "then", "throw", "try", "update", "val", "when", "where", "while", "with",
];
const SENTENCE_END: &[char] = &[
    '.', '!', '?', '\u{2026}', '\u{3002}', '\u{ff01}', '\u{ff1f}', '\u{61f}', '\u{964}', '\u{965}',
    '\u{104b}', '\u{1362}',
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Gaps {
    columns: [u16; GAPS_MAX],
    count: u8,
}

impl Gaps {
    fn push(&mut self, column: usize) {
        if usize::from(self.count) < GAPS_MAX {
            self.columns[usize::from(self.count)] = u16::try_from(column).unwrap_or(u16::MAX);
            self.count += 1;
        }
    }

    pub(crate) fn len(&self) -> usize {
        usize::from(self.count)
    }

    pub(crate) fn columns(&self) -> &[u16] {
        &self.columns[..self.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct LineInfo {
    pub(crate) blank: bool,
    pub(crate) indent: u16,
    pub(crate) chars: u32,
    pub(crate) letters: u32,
    pub(crate) nonascii_letters: u32,
    pub(crate) digits: u32,
    pub(crate) nonspace: u32,
    pub(crate) symbols: u32,
    pub(crate) boxes: u32,
    pub(crate) words: u32,
    pub(crate) word_letters: u32,
    pub(crate) tokens: u32,
    pub(crate) plain_words: u32,
    pub(crate) sentence_end: bool,
    pub(crate) cap_start: bool,
    pub(crate) list: bool,
    pub(crate) gaps: Gaps,
    pub(crate) triple: bool,
    pub(crate) pipe_row: bool,
    pub(crate) border: bool,
    pub(crate) timestamp: bool,
    pub(crate) log: bool,
    pub(crate) log_continuation: bool,
    pub(crate) code: u32,
    pub(crate) operators: u32,
    pub(crate) brackets: u32,
    pub(crate) depth: i32,
    pub(crate) depth_min: i32,
    pub(crate) key_value: bool,
    pub(crate) shebang: bool,
}

const ART: [bool; 128] = {
    let mut table = [false; 128];
    let symbols = b"/\\|_-=+*#<>()[]{}~^.:'\"";
    let mut at = 0;
    while at < symbols.len() {
        table[symbols[at] as usize] = true;
        at += 1;
    }
    table
};

fn art_symbol(c: char) -> bool {
    c.is_ascii() && ART[usize::from(u8::try_from(c).unwrap_or(0))]
}

fn box_char(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{25ff}' | '\u{2800}'..='\u{28ff}')
}

fn ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn plain_ascii(token: &[u8]) -> bool {
    let start = token
        .iter()
        .take_while(|b| matches!(b, b'(' | b'"' | b'\''))
        .count();
    let end = token.len()
        - token
            .iter()
            .rev()
            .take_while(|b| {
                matches!(
                    b,
                    b',' | b'.' | b'!' | b'?' | b';' | b':' | b')' | b'"' | b'\''
                )
            })
            .count();
    if start >= end {
        return false;
    }
    let core = &token[start..end];
    core[0].is_ascii_alphabetic()
        && core
            .iter()
            .all(|b| b.is_ascii_alphabetic() || matches!(b, b'\'' | b'-'))
        && !core[1..].iter().any(u8::is_ascii_uppercase)
}

fn plain_word(token: &str) -> bool {
    if token.is_ascii() {
        return plain_ascii(token.as_bytes());
    }
    let core = token
        .trim_start_matches([
            '(', '"', '\'', '\u{201c}', '\u{2018}', '\u{ab}', '\u{bf}', '\u{a1}',
        ])
        .trim_end_matches([
            ',', '.', '!', '?', ';', ':', ')', '"', '\'', '\u{201d}', '\u{2019}', '\u{bb}',
            '\u{2026}', '\u{3002}', '\u{ff0c}', '\u{60c}', '\u{61f}',
        ]);
    !core.is_empty()
        && core.chars().all(|c| {
            c.is_alphabetic() || matches!(c, '\'' | '\u{2019}' | '-' | '\u{200c}' | '\u{200d}')
        })
        && core.chars().next().is_some_and(char::is_alphabetic)
        && !core.chars().skip(1).any(char::is_uppercase)
}

fn tokens(trimmed: &str, info: &mut LineInfo) {
    for token in trimmed.split_whitespace() {
        info.tokens += 1;
        if plain_word(token) {
            info.plain_words += 1;
        }
    }
}

fn first_word(text: &str) -> &str {
    let end = text
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '#'))
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

fn identifiers(bytes: &[u8], info: &mut LineInfo) {
    let mut at = 0;
    while at < bytes.len() {
        if !ident_start(bytes[at]) || (at > 0 && ident(bytes[at - 1])) {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && ident(bytes[at]) {
            at += 1;
        }
        identifier(bytes, start, at, info);
    }
}

fn pair_operator(a: u8, b: u8) -> u32 {
    let index = match (a, b) {
        (b'=', b'=') => 0,
        (b'!', b'=') => 1,
        (b'<', b'=') => 2,
        (b'>', b'=') => 3,
        (b'=', b'>') => 4,
        (b'-', b'>') => 5,
        (b':', b':') => 6,
        (b':', b'=') => 7,
        (b'&', b'&') => 8,
        (b'|', b'|') => 9,
        (b'+', b'+') => 10,
        (b'+', b'=') => 11,
        (b'-', b'=') => 12,
        (b'*', b'=') => 13,
        (b'/', b'=') => 14,
        (b'<', b'<') => 15,
        (b'>', b'>') => 16,
        (b'|', b'>') => 17,
        (b'<', b'-') => 18,
        (b'*', b'*') => 19,
        _ => return 0,
    };
    1 << index
}

fn latex_command(bytes: &[u8], at: usize) -> bool {
    let end = bytes[at + 1..]
        .iter()
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    end > 0 && matches!(bytes.get(at + 1 + end), Some(b'{' | b'['))
}

#[derive(Debug, Default)]
struct Punctuation {
    operators: u32,
    brackets: u32,
    depth: i32,
    depth_min: i32,
    quotes: usize,
    string_context: bool,
    tag_open: bool,
    closing: bool,
}

impl Punctuation {
    fn byte(&mut self, bytes: &[u8], at: usize, info: &mut LineInfo) {
        let b = bytes[at];
        let next = bytes.get(at + 1).copied().unwrap_or(0);
        let previous = at.checked_sub(1).map_or(0, |p| bytes[p]);
        self.operators |= pair_operator(b, next);
        match b {
            b'(' | b'{' | b'[' => {
                self.brackets += 1;
                self.depth = self.depth.saturating_add(1);
            }
            b')' | b'}' | b']' => {
                self.brackets += 1;
                self.depth = self.depth.saturating_sub(1);
                self.depth_min = self.depth_min.min(self.depth);
            }
            b'"' => self.quotes += 1,
            b'>' => self.closing = true,
            _ => {}
        }
        if b == b'=' && next == b'=' && bytes.get(at + 2) == Some(&b'=') {
            self.operators |= 1 << 20;
        }
        if b == b'!' && next == b'=' && bytes.get(at + 2) == Some(&b'=') {
            self.operators |= 1 << 21;
        }
        if (b == b'-' && next == b'>' && ident(previous)) || (b == b':' && next == b':') {
            info.code |= MEMBER;
        }
        if b == b',' && ident(previous) && (ident(next) || next == b'"' || next == b'\'') {
            info.code |= TIGHT_COMMA;
        }
        if matches!(b, b'$' | b'@') && (ident_start(next) || next == b'{') {
            info.code |= SIGIL;
        }
        if matches!(
            (b, next),
            (b'(' | b'=' | b'[' | b',' | b':', b'"') | (b'"', b')' | b',' | b';' | b']' | b':')
        ) {
            self.string_context = true;
        }
        if b == b'<' && (next.is_ascii_alphabetic() || next == b'/') {
            self.tag_open = true;
        }
        if b == b'\\' && next.is_ascii_alphabetic() && latex_command(bytes, at) {
            info.code |= COMMAND;
        }
    }

    fn finish(&self, info: &mut LineInfo) {
        info.operators = self.operators.count_ones();
        if self.operators != 0 {
            info.code |= OPERATOR;
        }
        info.brackets = self.brackets;
        info.depth = self.depth;
        info.depth_min = self.depth_min;
        if self.brackets >= 3 {
            info.code |= BRACKETS;
        }
        if self.quotes >= 2 && self.quotes.is_multiple_of(2) && self.string_context {
            info.code |= STRING;
        }
        if self.tag_open && self.closing {
            info.code |= TAG;
        }
    }
}

fn punctuation(bytes: &[u8], info: &mut LineInfo) {
    let mut state = Punctuation::default();
    for at in 0..bytes.len() {
        if bytes[at].is_ascii_punctuation() {
            state.byte(bytes, at, info);
        }
    }
    state.finish(info);
}

fn identifier(bytes: &[u8], start: usize, at: usize, info: &mut LineInfo) {
    let word = &bytes[start..at];
    let inner_upper = word
        .windows(2)
        .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
    if inner_upper && word.len() >= 4 && word[0].is_ascii_lowercase() {
        info.code |= CAMEL;
    }
    if word.len() >= 3
        && word[1..word.len() - 1].contains(&b'_')
        && word
            .iter()
            .all(|b| !b.is_ascii_uppercase() || word.iter().all(|c| !c.is_ascii_lowercase()))
    {
        info.code |= SNAKE;
    }
    match bytes.get(at) {
        Some(b'(') => info.code |= CALL,
        Some(b'.') if bytes.get(at + 1).is_some_and(|b| ident_start(*b)) => {
            let end = at + 1 + bytes[at + 1..].iter().take_while(|b| ident(**b)).count();
            if bytes.get(end) == Some(&b'(') {
                info.code |= MEMBER;
            }
        }
        _ => {}
    }
}

fn token_space(b: u8) -> bool {
    b.is_ascii_whitespace() || b == 0x0b
}

fn ascii_features(bytes: &[u8], info: &mut LineInfo) {
    let mut column = 0usize;
    let mut run = 0usize;
    let mut tabbed = false;
    let mut leading = true;
    let mut in_word = false;
    let mut token: Option<usize> = None;
    let mut word: Option<usize> = None;
    let mut marks = Punctuation::default();
    for (at, &b) in bytes.iter().enumerate() {
        if token_space(b) {
            if let Some(start) = token.take() {
                info.tokens += 1;
                info.plain_words += u32::from(plain_ascii(&bytes[start..at]));
            }
        } else if token.is_none() {
            token = Some(at);
        }
        if ident(b) {
            if word.is_none() && ident_start(b) && (at == 0 || !ident(bytes[at - 1])) {
                word = Some(at);
            }
        } else if let Some(start) = word.take() {
            identifier(bytes, start, at, info);
        }
        if b.is_ascii_punctuation() {
            marks.byte(bytes, at, info);
        }
        if b == b' ' || b == b'\t' {
            let width = if b == b'\t' { 4 - column % 4 } else { 1 };
            if leading {
                info.indent = info
                    .indent
                    .saturating_add(u16::try_from(width).unwrap_or(4));
            } else {
                run += width;
                tabbed |= b == b'\t';
            }
            column += width;
            in_word = false;
            continue;
        }
        if !leading {
            if run >= 2 || tabbed {
                info.gaps.push(column);
            }
            if run >= 3 {
                info.triple = true;
            }
        }
        run = 0;
        tabbed = false;
        leading = false;
        column += 1;
        info.nonspace += 1;
        if b.is_ascii_alphabetic() {
            info.letters += 1;
            if !in_word {
                info.words += 1;
                in_word = true;
            }
            info.word_letters += 1;
        } else if b.is_ascii_digit() {
            info.digits += 1;
            in_word = false;
        } else {
            if ART[usize::from(b & 0x7f)] {
                info.symbols += 1;
            }
            if !matches!(b, b'\'' | b'-') {
                in_word = false;
            }
        }
    }
    if let Some(start) = token {
        info.tokens += 1;
        info.plain_words += u32::from(plain_ascii(&bytes[start..]));
    }
    if let Some(start) = word {
        identifier(bytes, start, bytes.len(), info);
    }
    marks.finish(info);
    info.chars = u32::try_from(column).unwrap_or(u32::MAX);
}

fn comment_start(text: &str, trimmed: &str, end: &str) -> bool {
    let indented = text.starts_with([' ', '\t']);
    trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with("*/")
        || (trimmed.starts_with("* ") || end == "*") && indented
        || trimmed.starts_with("-- ")
        || trimmed.starts_with(";;")
        || trimmed.starts_with("<!--")
        || (trimmed.starts_with("# ") || trimmed == "#") && !text.starts_with('#')
        || trimmed.starts_with('%') && !trimmed.starts_with("% ") && trimmed.len() > 1
}

fn shape(text: &str, trimmed: &str, info: &mut LineInfo) {
    let end = trimmed.trim_end();
    match end.as_bytes().last() {
        Some(b';') => info.code |= SEMI_END,
        Some(b'{' | b'}') => info.code |= BRACE,
        Some(b'\\') => info.code |= CONTINUED,
        _ => {}
    }
    if trimmed.starts_with('}') {
        info.code |= BRACE;
    }
    let word = first_word(trimmed);
    let rest = &trimmed[word.len()..];
    let keyword_shaped = (1..=KEYWORD_BYTES_MAX).contains(&word.len())
        && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'#');
    let strong = keyword_shaped && STRONG_KEYWORDS.binary_search(&word).is_ok();
    let weak = keyword_shaped && WEAK_KEYWORDS.binary_search(&word).is_ok();
    if end.ends_with(':')
        && (weak || strong || matches!(word, "class" | "def" | "elif" | "else" | "try" | "finally"))
    {
        info.code |= COLON_BLOCK;
    }
    let punct = || {
        trimmed.contains([
            '(', ')', '{', '}', '[', ']', '=', ';', '<', '>', ':', '"', '\'', '$',
        ])
    };
    let lower_word = !word.is_empty() && word.bytes().all(|b| !b.is_ascii_uppercase());
    let python_import = word == "from" && rest.contains(" import ");
    let sql_word = word.len() >= 3
        && word.bytes().all(|b| b.is_ascii_uppercase())
        && matches!(
            word,
            "SELECT"
                | "INSERT"
                | "UPDATE"
                | "DELETE"
                | "CREATE"
                | "ALTER"
                | "DROP"
                | "FROM"
                | "WHERE"
                | "JOIN"
                | "GROUP"
                | "ORDER"
                | "BEGIN"
                | "END"
                | "DECLARE"
                | "VALUES"
                | "SET"
        );
    if word.starts_with('#') {
        if strong {
            info.code |= PREPROCESSOR | KEYWORD;
        }
    } else if (lower_word
        && (strong && (rest.starts_with([' ', '(', '<', '!', '*']) || rest.is_empty())
            || weak && (rest.trim().is_empty() || word == "return" || punct())))
        || sql_word
        || python_import
    {
        info.code |= KEYWORD;
    }
    if comment_start(text, trimmed, end) {
        info.code |= COMMENT;
    }
    let bytes = trimmed.as_bytes();
    let name = bytes
        .iter()
        .take_while(|b| ident(**b) || **b == b'.')
        .count();
    if name > 0 && ident_start(bytes[0]) {
        let after = trimmed[name..].trim_start();
        let assign =
            (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
                || after.starts_with(":=")
                || after.starts_with("+=")
                || after.starts_with("-=")
                || after.starts_with("<-");
        let declared =
            matches!(
                word,
                "let" | "var" | "const" | "my" | "local" | "val" | "auto"
            ) && rest.trim_start().bytes().next().is_some_and(|b| {
                ident_start(b) || b == b'$' || b == b'(' || b == b'[' || b == b'{'
            });
        if assign
            && !after
                .trim_start_matches(['=', ':', '+', '-', '<'])
                .trim_start()
                .is_empty()
            || declared
        {
            info.code |= ASSIGN;
        }
        let colon = after
            .strip_prefix(':')
            .is_some_and(|v| v.is_empty() || v.starts_with(' '));
        info.key_value = name <= 40 && (colon || after.starts_with("= "));
    }
}

fn layout(line: &str, info: &mut LineInfo) {
    let mut column = 0usize;
    let mut run = 0usize;
    let mut tabbed = false;
    let mut leading = true;
    let mut in_word = false;
    for c in line.chars() {
        if c == ' ' || c == '\t' {
            let width = if c == '\t' { 4 - column % 4 } else { 1 };
            if leading {
                info.indent = info
                    .indent
                    .saturating_add(u16::try_from(width).unwrap_or(4));
            } else {
                run += width;
                tabbed |= c == '\t';
            }
            column += width;
            in_word = false;
            continue;
        }
        if !leading {
            if run >= 2 || tabbed {
                info.gaps.push(column);
            }
            if run >= 3 {
                info.triple = true;
            }
        }
        run = 0;
        tabbed = false;
        leading = false;
        column += 1;
        info.nonspace += 1;
        if c.is_alphabetic() {
            info.letters += 1;
            if !c.is_ascii() {
                info.nonascii_letters += 1;
            }
            if !in_word {
                info.words += 1;
                in_word = true;
            }
            info.word_letters += 1;
        } else if c.is_numeric() {
            info.digits += 1;
            in_word = false;
        } else {
            if art_symbol(c) {
                info.symbols += 1;
            } else if box_char(c) {
                info.boxes += 1;
            }
            if !matches!(c, '\'' | '\u{2019}' | '-') {
                in_word = false;
            }
        }
    }
    info.chars = u32::try_from(column).unwrap_or(u32::MAX);
}

pub(crate) fn line_info(full: &str) -> LineInfo {
    let line = cut(full, FEATURE_BYTES);
    let mut info = LineInfo::default();
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.trim_end().is_empty() {
        info.blank = true;
        return info;
    }
    let ascii = line.is_ascii();
    if ascii {
        ascii_features(line.as_bytes(), &mut info);
    } else {
        layout(line, &mut info);
    }
    if full.len() > line.len() {
        info.chars = info
            .chars
            .saturating_add(u32::try_from(full.len() - line.len()).unwrap_or(u32::MAX));
    }
    let end = trimmed.trim_end();
    info.sentence_end = end.ends_with(SENTENCE_END) || end.ends_with(".\"") || end.ends_with(".)");
    let mut chars = trimmed.chars();
    info.cap_start = chars.next().is_some_and(char::is_uppercase)
        && chars.next().is_some_and(|c| c.is_lowercase() || c == ' ');
    info.list = markdown::list_marker(line).is_some();
    let pipes = trimmed.bytes().filter(|b| *b == b'|').count();
    info.pipe_row = pipes >= 2 && (trimmed.starts_with('|') || end.ends_with('|'));
    info.border = trimmed.starts_with('+') && end.ends_with('+') && end.contains("--");
    let parsed = logs::parse(line);
    info.timestamp = parsed.ts.is_some();
    info.log = parsed.is_log();
    info.log_continuation = logs::continuation(line);
    info.shebang = line.starts_with("#!");
    if !ascii {
        tokens(trimmed, &mut info);
        identifiers(trimmed.as_bytes(), &mut info);
        punctuation(trimmed.as_bytes(), &mut info);
    }
    shape(line, trimmed, &mut info);
    info
}

impl LineInfo {
    pub(crate) fn prose_points(&self) -> u32 {
        let mut points = 0;
        let spaced = self.plain_words >= 4 && self.plain_words * 10 >= self.tokens * 7;
        if spaced {
            points += 2;
        }
        if spaced && self.plain_words >= 8 {
            points += 1;
        }
        if self.sentence_end && self.words >= 3 {
            points += 2;
        }
        if self.cap_start && self.words >= 3 {
            points += 1;
        }
        if self.letters * 4 >= self.nonspace * 3 && self.plain_words >= 3 {
            points += 1;
        }
        if self.nonascii_letters * 2 >= self.letters.max(1) && self.letters >= 6 {
            points += 3;
        }
        if self.plain_words >= 3
            && self.brackets == 0
            && self.operators == 0
            && self.code & (SEMI_END | BRACE | CALL | MEMBER | ASSIGN) == 0
        {
            points += 1;
        }
        points
    }

    pub(crate) fn code_points(&self) -> u32 {
        let weights: [(u32, u32); 19] = [
            (SEMI_END, 3),
            (BRACE, 3),
            (COLON_BLOCK, 2),
            (OPERATOR, 2),
            (CALL, 2),
            (MEMBER, 2),
            (ASSIGN, 2),
            (COMMENT, 1),
            (STRING, 1),
            (CAMEL, 1),
            (SNAKE, 1),
            (KEYWORD, 3),
            (TAG, 2),
            (SIGIL, 1),
            (BRACKETS, 1),
            (CONTINUED, 1),
            (TIGHT_COMMA, 1),
            (PREPROCESSOR, 3),
            (COMMAND, 2),
        ];
        let mut points = weights
            .iter()
            .filter(|(bit, _)| self.code & bit != 0)
            .map(|(_, weight)| weight)
            .sum::<u32>();
        if self.operators >= 2 {
            points += 1;
        }
        points
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(line: &str) -> u32 {
        line_info(line).code
    }

    #[test]
    fn code_shapes_are_found() {
        assert_ne!(bits("int main(void) {") & BRACE, 0);
        assert_ne!(bits("    return x;") & SEMI_END, 0);
        assert_ne!(bits("def load(path):") & COLON_BLOCK, 0);
        assert_ne!(bits("if (a == b && c) {") & OPERATOR, 0);
        assert_ne!(bits("console.log(x)") & MEMBER, 0);
        assert_ne!(bits("let total = 0;") & ASSIGN, 0);
        assert_ne!(bits("x := compute()") & ASSIGN, 0);
        assert_ne!(bits("// note") & COMMENT, 0);
        assert_ne!(bits("getElementById") & CAMEL, 0);
        assert_ne!(bits("load_config()") & SNAKE, 0);
        assert_ne!(bits("import os") & KEYWORD, 0);
        assert_ne!(bits("#include <stdio.h>") & PREPROCESSOR, 0);
        assert_ne!(bits("<div class=\"x\">") & TAG, 0);
        assert_ne!(bits("echo $HOME") & SIGIL, 0);
    }

    #[test]
    fn prose_is_not_code() {
        let line = "If you want to come, bring the wheelbarrow and some twine.";
        let info = line_info(line);
        assert!(info.prose_points() >= 6, "{}", info.prose_points());
        assert!(info.code_points() <= 1, "{}", info.code_points());
        let recipe = line_info("Mix 2 cups of flour with 1 tsp salt; then rest for 10 minutes.");
        assert!(recipe.prose_points() > recipe.code_points());
        let cjk = line_info("今日はとても良い天気ですね。散歩に行きましょう。");
        assert!(cjk.prose_points() >= 3);
    }

    fn general(line: &str) -> LineInfo {
        let mut info = LineInfo::default();
        let trimmed = line.trim_start_matches([' ', '\t']);
        layout(line, &mut info);
        tokens(trimmed, &mut info);
        identifiers(trimmed.as_bytes(), &mut info);
        punctuation(trimmed.as_bytes(), &mut info);
        info
    }

    fn fused(line: &str) -> LineInfo {
        let mut info = LineInfo::default();
        ascii_features(line.as_bytes(), &mut info);
        info
    }

    #[test]
    fn keyword_lists_are_sorted_and_bounded() {
        for list in [STRONG_KEYWORDS, WEAK_KEYWORDS] {
            assert!(list.windows(2).all(|w| w[0] < w[1]));
            assert!(list.iter().all(|w| w.len() <= KEYWORD_BYTES_MAX
                && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'#')));
        }
    }

    #[test]
    fn the_ascii_pass_matches_the_general_one() {
        let samples = [
            "  if (a == b && c) { return x->y; }",
            "\tfoo_bar(baz, \"q\"), getElementById('x');",
            "Mon    09:00   Math    Room 4",
            "\x0bvertical\x0ctab\rcr  end",
            "x.y(z) $HOME @{a} <div class=\"x\">, \\section{A}",
            "don't stop-gap -- 'quoted' a--b a-'b",
            "9abc a9b _x __init__ HELLO_WORLD Mixed_Case",
            "",
            "   ",
            "=== !== ::= |> <- ** -> a,b a,\"b\"",
        ];
        for line in samples {
            assert_eq!(fused(line), general(line), "{line:?}");
        }
    }

    proptest::proptest! {
        #[test]
        fn the_ascii_pass_matches_on_arbitrary_lines(line in "[ -~\t\x0b\x0c\r]{0,80}") {
            proptest::prop_assert_eq!(fused(&line), general(&line));
        }
    }

    #[test]
    fn layout_is_measured() {
        let info = line_info("Mon    09:00   Math    Room 4");
        assert_eq!(info.gaps.len(), 3);
        assert!(info.triple);
        assert_eq!(line_info("\t  x").indent, 6);
        assert!(line_info("| a | b |").pipe_row);
        assert!(line_info("+---+---+").border);
        assert!(line_info("   ").blank);
        assert!(line_info("- item").list);
        assert!(line_info("2026-11-02 09:14:01 INFO x").timestamp);
        assert!(line_info("A sentence ends here.").sentence_end);
    }
}
