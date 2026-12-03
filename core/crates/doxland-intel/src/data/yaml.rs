use std::collections::BTreeSet;

use super::Fault;
use crate::types::ErrorCode;

pub(crate) const DEPTH_MAX: usize = 64;
const KEYS_TRACKED_MAX: usize = 10_000;
const KEY_BYTES_MAX: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Shape {
    pub(crate) nonblank: usize,
    pub(crate) keys: usize,
    pub(crate) items: usize,
    pub(crate) structural: usize,
    pub(crate) prose: usize,
    pub(crate) nested: usize,
    pub(crate) spaced_keys: usize,
    pub(crate) typed_values: usize,
    pub(crate) doc_start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Map,
    Seq,
}

struct Container<'a> {
    indent: usize,
    kind: Kind,
    keys: BTreeSet<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Block(usize),
    Flow(usize),
}

struct Checker<'a> {
    stack: Vec<Container<'a>>,
    mode: Mode,
    open: Option<usize>,
    shape: Shape,
    fault: Option<Fault>,
}

fn indicator(c: char) -> bool {
    "-?:,[]{}#&*!|>'\"%@`".contains(c)
}

fn quoted_end(text: &str, quote: char) -> Option<usize> {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            if quote == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') {
                chars.next();
                continue;
            }
            return Some(at + c.len_utf8());
        }
    }
    None
}

fn key(content: &str) -> Option<(&str, &str)> {
    let first = content.chars().next()?;
    if first == '"' || first == '\'' {
        let end = quoted_end(content, first)?;
        let rest = content[end..].trim_start_matches(' ');
        let value = rest.strip_prefix(':')?;
        return (value.is_empty() || value.starts_with([' ', '\t']))
            .then_some((&content[..end], value));
    }
    if indicator(first) {
        return None;
    }
    let bytes = content.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b':' if matches!(bytes.get(at + 1), None | Some(b' ' | b'\t')) => {
                let name = content[..at].trim_end();
                return plain_key(name).then_some((name, &content[at + 1..]));
            }
            b'#' if at > 0 && bytes[at - 1] == b' ' => return None,
            _ => at += 1,
        }
    }
    None
}

fn plain_key(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= KEY_BYTES_MAX
        && name.split(' ').count() <= 3
        && name.chars().all(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ' ' | '$' | '@' | '~' | '<')
        })
}

fn typed(value: &str) -> bool {
    let v = value.trim();
    matches!(
        v,
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    ) || v.starts_with(['"', '\'', '[', '{', '&', '*', '!', '|', '>'])
        || (!v.is_empty()
            && v.bytes()
                .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-'))
}

fn prose(content: &str) -> bool {
    let mut words = 0;
    for word in content.split_whitespace() {
        if command_word(word) {
            return false;
        }
        words += 1;
    }
    words >= 4
        && content.chars().filter(|c| c.is_alphabetic()).count() * 2 > content.chars().count()
}

fn command_word(word: &str) -> bool {
    word.contains('$')
        || matches!(word, "|" | "&&" | "||")
        || word
            .strip_prefix('-')
            .and_then(|rest| rest.trim_start_matches('-').chars().next())
            .is_some_and(|c| c.is_ascii_alphabetic())
}

fn flow(text: &str, mut depth: usize, base: usize) -> Result<usize, Fault> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' | '\'' => {
                let end = quoted_end(&text[at..], c).ok_or(Fault {
                    offset: base + at,
                    code: ErrorCode::UnclosedQuote,
                })?;
                let skip = text[at..at + end].chars().count() - 1;
                for _ in 0..skip {
                    chars.next();
                }
            }
            '[' | '{' => {
                depth += 1;
                if depth > DEPTH_MAX {
                    return Err(Fault {
                        offset: base + at,
                        code: ErrorCode::Depth,
                    });
                }
            }
            ']' | '}' => {
                if depth == 0 {
                    return Err(Fault {
                        offset: base + at,
                        code: ErrorCode::UnclosedFlow,
                    });
                }
                depth -= 1;
            }
            '#' if at == 0 || text[..at].ends_with(' ') => break,
            _ => {}
        }
    }
    Ok(depth)
}

impl<'a> Checker<'a> {
    fn flag(&mut self, offset: usize, code: ErrorCode) {
        if self.fault.is_none() {
            self.fault = Some(Fault { offset, code });
        }
        self.stack.clear();
        self.open = None;
        self.mode = Mode::Normal;
    }

    fn value(&mut self, value: &'a str, indent: usize, base: usize) -> Result<(), Fault> {
        let trimmed = value.trim_start();
        let offset = base + (value.len() - trimmed.len());
        let first = trimmed.chars().next();
        if typed(trimmed) {
            self.shape.typed_values += 1;
        }
        match first {
            None | Some('#') => self.open = Some(indent),
            Some('|' | '>') => self.mode = Mode::Block(indent),
            Some(q @ ('"' | '\'')) => {
                if quoted_end(trimmed, q).is_none() {
                    return Err(Fault {
                        offset,
                        code: ErrorCode::UnclosedQuote,
                    });
                }
            }
            Some('[' | '{') => {
                let depth = flow(trimmed, 0, offset)?;
                if depth > 0 {
                    self.mode = Mode::Flow(depth);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }

    fn place(&mut self, indent: usize, kind: Kind, offset: usize) -> Result<(), Fault> {
        while self.stack.last().is_some_and(|top| top.indent > indent) {
            self.stack.pop();
        }
        let opened = self.open.take();
        let top = self.stack.last().map(|c| (c.indent, c.kind));
        let push = match top {
            Some((at, existing)) if at == indent => {
                if existing == kind {
                    false
                } else if existing == Kind::Map && kind == Kind::Seq && opened == Some(indent) {
                    true
                } else {
                    return Err(Fault {
                        offset,
                        code: ErrorCode::BadIndent,
                    });
                }
            }
            Some((at, _)) => {
                if opened.is_some_and(|open| open < indent || open == at) {
                    true
                } else {
                    return Err(Fault {
                        offset,
                        code: ErrorCode::BadIndent,
                    });
                }
            }
            None => true,
        };
        if push {
            if self.stack.len() >= DEPTH_MAX {
                return Err(Fault {
                    offset,
                    code: ErrorCode::Depth,
                });
            }
            if indent > 0 {
                self.shape.nested += 1;
            }
            self.stack.push(Container {
                indent,
                kind,
                keys: BTreeSet::new(),
            });
        }
        Ok(())
    }

    fn mapping(
        &mut self,
        name: &'a str,
        value: &'a str,
        indent: usize,
        offset: usize,
    ) -> Result<(), Fault> {
        self.place(indent, Kind::Map, offset)?;
        self.shape.keys += 1;
        if name.contains(' ') {
            self.shape.spaced_keys += 1;
        }
        if let Some(top) = self.stack.last_mut() {
            if top.keys.contains(name) {
                return Err(Fault {
                    offset,
                    code: ErrorCode::DuplicateKey,
                });
            }
            if top.keys.len() < KEYS_TRACKED_MAX {
                top.keys.insert(name);
            }
        }
        let value_offset = offset + name.len() + 1;
        self.value(value, indent, value_offset)
    }

    fn content(&mut self, content: &'a str, indent: usize, offset: usize) -> Result<(), Fault> {
        if let Some(rest) = content
            .strip_prefix('-')
            .filter(|r| r.is_empty() || r.starts_with(' '))
        {
            self.place(indent, Kind::Seq, offset)?;
            self.shape.items += 1;
            let inner = rest.trim_start();
            let inner_indent = indent + 1 + (rest.len() - inner.len());
            let inner_offset = offset + 1 + (rest.len() - inner.len());
            if inner.is_empty() {
                self.open = Some(indent);
                return Ok(());
            }
            if let Some((name, value)) = key(inner) {
                self.open = Some(indent);
                return self.mapping(name, value, inner_indent, inner_offset);
            }
            self.shape.prose += usize::from(prose(inner));
            return self.value(inner, inner_indent, inner_offset);
        }
        if let Some((name, value)) = key(content) {
            return self.mapping(name, value, indent, offset);
        }
        let continuation = self.stack.last().is_some_and(|top| indent > top.indent)
            || self.open.is_some_and(|open| indent > open);
        if continuation {
            self.open = None;
            self.shape.prose += usize::from(prose(content));
            return self.value(content, indent, offset);
        }
        if self.stack.is_empty() && self.shape.keys == 0 && self.shape.items == 0 {
            self.shape.prose += usize::from(prose(content));
            return self.value(content, indent, offset);
        }
        self.shape.prose += usize::from(prose(content));
        Err(Fault {
            offset,
            code: ErrorCode::BadMapping,
        })
    }

    fn line(&mut self, line: &'a str, start: usize) {
        let indent = line.bytes().take_while(|b| *b == b' ').count();
        let blank = line.trim().is_empty();
        match self.mode {
            Mode::Block(parent) => {
                if blank || indent > parent {
                    self.shape.structural += usize::from(!blank);
                    self.shape.nonblank += usize::from(!blank);
                    return;
                }
                self.mode = Mode::Normal;
            }
            Mode::Flow(depth) => {
                if blank {
                    return;
                }
                self.shape.nonblank += 1;
                self.shape.structural += 1;
                match flow(line, depth, start) {
                    Ok(0) => self.mode = Mode::Normal,
                    Ok(left) => self.mode = Mode::Flow(left),
                    Err(fault) => self.flag(fault.offset, fault.code),
                }
                return;
            }
            Mode::Normal => {}
        }
        if blank {
            return;
        }
        self.shape.nonblank += 1;
        let rest = &line[indent..];
        if rest.starts_with('\t') {
            self.flag(start + indent, ErrorCode::TabIndent);
            return;
        }
        let content = rest.trim_end();
        if content.starts_with('#') {
            self.shape.structural += 1;
            return;
        }
        if indent == 0 && (content == "---" || content.starts_with("--- ") || content == "...") {
            if self.shape.nonblank == 1 && content == "---" {
                self.shape.doc_start = true;
            }
            self.shape.structural += 1;
            self.stack.clear();
            self.open = None;
            return;
        }
        let prose_before = self.shape.prose;
        match self.content(content, indent, start + indent) {
            Ok(()) => {
                if self.shape.prose == prose_before {
                    self.shape.structural += 1;
                }
            }
            Err(fault) => self.flag(fault.offset, fault.code),
        }
    }
}

fn scan(text: &str, stop: impl Fn(&Shape) -> bool) -> Option<(Shape, Option<Fault>)> {
    let mut checker = Checker {
        stack: Vec::new(),
        mode: Mode::Normal,
        open: None,
        shape: Shape::default(),
        fault: None,
    };
    let mut start = 0usize;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        checker.line(line, start);
        if stop(&checker.shape) {
            return None;
        }
        start += raw.len() + 1;
    }
    if let Mode::Flow(_) = checker.mode {
        let end = text.len();
        checker.flag(end, ErrorCode::UnclosedFlow);
    }
    Some((checker.shape, checker.fault))
}

pub(crate) fn check(text: &str) -> Option<(Shape, Option<Fault>)> {
    let total = crate::text::newlines(text) + 1;
    scan(text, |shape| {
        shape.prose > 0
            || shape
                .nonblank
                .saturating_sub(shape.structural)
                .saturating_mul(5)
                > total
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(text: &str) -> Option<(usize, ErrorCode)> {
        scan(text, |_| false)
            .and_then(|(_, fault)| fault)
            .map(|f| (f.offset, f.code))
    }

    #[test]
    fn structured_documents_pass() {
        let text = "---\nname: doxland\nversion: 1\nservices:\n  web:\n    image: \"x:1\"\n    ports: [80, 443]\n  list:\n  - a\n  - b: c\n    d: e\nscript: |\n  echo one\n\n  echo two\nflow: {a: [1,\n  2]}\nend: ok # note\n";
        let (shape, fault) = check(text).unwrap();
        assert_eq!(fault, None);
        assert!(shape.doc_start);
        assert_eq!(shape.prose, 0);
        assert!(shape.keys >= 10);
        assert!(shape.nested > 0);
        assert_eq!(shape.structural, shape.nonblank);
    }

    #[test]
    fn errors_are_located() {
        assert_eq!(code("a: 1\n\tb: 2\n"), Some((5, ErrorCode::TabIndent)));
        assert_eq!(code("a: 1\n  b: 2\n"), Some((7, ErrorCode::BadIndent)));
        assert_eq!(
            code("a:\n    b: 1\n  c: 2\n"),
            Some((14, ErrorCode::BadIndent))
        );
        assert_eq!(
            code("a: \"open\nb: 1\n"),
            Some((3, ErrorCode::UnclosedQuote))
        );
        assert_eq!(code("a: [1, 2\nb: 3"), Some((13, ErrorCode::UnclosedFlow)));
        assert_eq!(code("a: 1\na: 2\n"), Some((5, ErrorCode::DuplicateKey)));
        assert_eq!(code("a: 1\njust words\n"), Some((5, ErrorCode::BadMapping)));
        assert!(check("a: 1\njust words\nmore words\n").is_none());
        assert!(
            check("a: 1\nb: 2\nc: 3\nd: 4\njust words\n").is_some_and(|(_, fault)| fault.is_some())
        );
        let deep = format!("a: {}\n", "[".repeat(DEPTH_MAX + 1));
        assert_eq!(code(&deep).map(|(_, code)| code), Some(ErrorCode::Depth));
    }

    #[test]
    fn duplicate_keys_are_per_mapping() {
        assert_eq!(code("a:\n  x: 1\nb:\n  x: 2\n"), None);
        assert_eq!(code("- x: 1\n- x: 2\n"), None);
        assert_eq!(code("- x: 1\n  x: 2\n"), Some((9, ErrorCode::DuplicateKey)));
    }

    #[test]
    fn prose_stops_the_check() {
        assert!(check("Dear team,\nthe meeting moved to friday afternoon.\n").is_none());
    }
}
