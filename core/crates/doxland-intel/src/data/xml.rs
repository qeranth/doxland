use unicode_script::{Script as Sc, UnicodeScript};

use super::Fault;
use crate::types::ErrorCode;

pub(crate) const DEPTH_MAX: usize = 256;
const ATTRIBUTES_MAX: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Info {
    pub(crate) declaration: bool,
    pub(crate) elements: usize,
    pub(crate) root_children: usize,
    pub(crate) html_root: bool,
}

pub(crate) fn html_element(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    crate::detect::model::HTML_TAGS
        .binary_search(&lower.as_str())
        .is_ok()
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    stack: Vec<(usize, usize, usize)>,
    info: Info,
    root_closed: bool,
}

fn fault(offset: usize, code: ErrorCode) -> Fault {
    Fault { offset, code }
}

fn name_start(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic() || c == '_' || c == ':'
    } else {
        c.is_alphabetic()
    }
}

fn name_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.')
    } else {
        c.is_alphanumeric() || c == '\u{b7}' || c.script() == Sc::Inherited
    }
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn starts(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn skip_space(&mut self) -> usize {
        let start = self.at;
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
        self.at - start
    }

    fn until(&mut self, end: &str, code_at: usize) -> Result<(), Fault> {
        match self.rest().find(end) {
            Some(found) => {
                self.at += found + end.len();
                Ok(())
            }
            None => Err(fault(code_at, ErrorCode::UnexpectedEnd)),
        }
    }

    fn name(&mut self) -> Option<(usize, usize)> {
        let start = self.at;
        let mut chars = self.rest().char_indices();
        let (_, first) = chars.next()?;
        if !name_start(first) {
            return None;
        }
        let end = chars
            .find(|(_, c)| !name_char(*c))
            .map_or(self.text.len(), |(offset, _)| start + offset);
        self.at = end;
        Some((start, end))
    }

    fn reference(&mut self) -> Result<(), Fault> {
        let start = self.at;
        let rest = &self.rest()[1..];
        let end = rest
            .bytes()
            .take(12)
            .position(|b| b == b';')
            .ok_or_else(|| fault(start, ErrorCode::BadReference))?;
        let body = &rest[..end];
        let ok = match body.strip_prefix('#') {
            Some(number) => {
                let value = match number.strip_prefix('x') {
                    Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                        u32::from_str_radix(hex, 16).ok()
                    }
                    None if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
                        number.parse::<u32>().ok()
                    }
                    _ => None,
                };
                value.and_then(char::from_u32).is_some_and(|c| c != '\0')
            }
            None => matches!(body, "lt" | "gt" | "amp" | "apos" | "quot"),
        };
        if !ok {
            return Err(fault(start, ErrorCode::BadReference));
        }
        self.at += end + 2;
        Ok(())
    }

    fn attribute_value(&mut self) -> Result<(), Fault> {
        let quote = match self.bytes.get(self.at) {
            Some(&q @ (b'"' | b'\'')) => q,
            None => return Err(fault(self.at, ErrorCode::UnexpectedEnd)),
            Some(_) => return Err(fault(self.at, ErrorCode::BadAttribute)),
        };
        self.at += 1;
        loop {
            match self.bytes.get(self.at) {
                None => return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
                Some(&b) if b == quote => {
                    self.at += 1;
                    return Ok(());
                }
                Some(b'<') => return Err(fault(self.at, ErrorCode::BadAttribute)),
                Some(b'&') => self.reference()?,
                Some(_) => self.at += 1,
            }
        }
    }

    fn start_tag(&mut self) -> Result<(), Fault> {
        let tag = self.at;
        self.at += 1;
        let (name_start, name_end) = self
            .name()
            .ok_or_else(|| fault(self.at, ErrorCode::UnexpectedCharacter))?;
        let mut names: Vec<&'a str> = Vec::new();
        loop {
            let spaced = self.skip_space() > 0;
            match self.bytes.get(self.at) {
                None => return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
                Some(b'>') => {
                    self.at += 1;
                    self.open(tag, name_start, name_end)?;
                    break;
                }
                Some(b'/') => {
                    if self.bytes.get(self.at + 1) != Some(&b'>') {
                        return Err(fault(self.at, ErrorCode::UnexpectedCharacter));
                    }
                    self.at += 2;
                    self.element(name_start, name_end);
                    if self.stack.is_empty() {
                        self.root_closed = true;
                    }
                    break;
                }
                Some(_) => {
                    let at = self.at;
                    if !spaced {
                        return Err(fault(at, ErrorCode::BadAttribute));
                    }
                    let (start, end) = self
                        .name()
                        .ok_or_else(|| fault(at, ErrorCode::BadAttribute))?;
                    self.skip_space();
                    if self.bytes.get(self.at) != Some(&b'=') {
                        return Err(fault(
                            self.at.min(self.bytes.len()),
                            ErrorCode::BadAttribute,
                        ));
                    }
                    self.at += 1;
                    self.skip_space();
                    self.attribute_value()?;
                    if names.len() >= ATTRIBUTES_MAX {
                        return Err(fault(at, ErrorCode::BadAttribute));
                    }
                    names.push(&self.text[start..end]);
                }
            }
        }
        if names.len() > 1 {
            let mut sorted = names.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|w| w[0] == w[1]) {
                return Err(fault(tag, ErrorCode::DuplicateAttribute));
            }
        }
        Ok(())
    }

    fn element(&mut self, name_start: usize, name_end: usize) {
        self.info.elements += 1;
        if self.stack.len() == 1 {
            self.info.root_children += 1;
        }
        if self.stack.is_empty() {
            self.info.html_root = html_element(&self.text[name_start..name_end]);
        }
    }

    fn open(&mut self, tag: usize, name_start: usize, name_end: usize) -> Result<(), Fault> {
        if self.stack.len() >= DEPTH_MAX {
            return Err(fault(tag, ErrorCode::Depth));
        }
        self.element(name_start, name_end);
        self.stack.push((tag, name_start, name_end));
        Ok(())
    }

    fn end_tag(&mut self) -> Result<(), Fault> {
        let tag = self.at;
        self.at += 2;
        let (start, end) = self
            .name()
            .ok_or_else(|| fault(self.at, ErrorCode::UnexpectedCharacter))?;
        self.skip_space();
        match self.bytes.get(self.at) {
            Some(b'>') => self.at += 1,
            None => return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
            Some(_) => return Err(fault(self.at, ErrorCode::UnexpectedCharacter)),
        }
        let Some(&(_, open_start, open_end)) = self.stack.last() else {
            return Err(fault(tag, ErrorCode::MismatchedTag));
        };
        if self.text[open_start..open_end] != self.text[start..end] {
            return Err(fault(tag, ErrorCode::MismatchedTag));
        }
        self.stack.pop();
        if self.stack.is_empty() {
            self.root_closed = true;
        }
        Ok(())
    }

    fn doctype(&mut self) -> Result<(), Fault> {
        let start = self.at;
        self.at += 2;
        let mut depth = 1usize;
        let mut quote: Option<u8> = None;
        while let Some(&b) = self.bytes.get(self.at) {
            self.at += 1;
            match (quote, b) {
                (Some(q), _) => {
                    if b == q {
                        quote = None;
                    }
                }
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'<' | b'[') => depth += 1,
                (None, b'>' | b']') => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                (None, _) => {}
            }
        }
        Err(fault(start, ErrorCode::UnexpectedEnd))
    }

    fn markup(&mut self) -> Result<(), Fault> {
        let start = self.at;
        let open = !self.stack.is_empty();
        if self.starts("<?") {
            if start == 0 && self.starts("<?xml") {
                self.info.declaration = true;
            }
            return self.until("?>", start);
        }
        if self.starts("<!--") {
            self.at += 4;
            return self.until("-->", start);
        }
        if self.starts("<![CDATA[") {
            if !open {
                return Err(fault(start, ErrorCode::UnexpectedCharacter));
            }
            return self.until("]]>", start);
        }
        if self.starts("<!") {
            if open || self.root_closed || self.info.elements > 0 {
                return Err(fault(start, ErrorCode::UnexpectedCharacter));
            }
            return self.doctype();
        }
        if self.starts("</") {
            return self.end_tag();
        }
        if self.root_closed {
            return Err(fault(start, ErrorCode::TrailingContent));
        }
        self.start_tag()
    }

    fn run(&mut self) -> Result<Info, Fault> {
        while let Some(&b) = self.bytes.get(self.at) {
            match b {
                b'<' => self.markup()?,
                b'&' if !self.stack.is_empty() => self.reference()?,
                _ if !self.stack.is_empty() => {
                    let run = self.rest().bytes().position(|b| b == b'<' || b == b'&');
                    self.at = run.map_or(self.bytes.len(), |n| self.at + n);
                }
                b' ' | b'\t' | b'\n' | b'\r' => self.at += 1,
                _ if self.root_closed => return Err(fault(self.at, ErrorCode::TrailingContent)),
                _ => return Err(fault(self.at, ErrorCode::UnexpectedCharacter)),
            }
        }
        if let Some(&(tag, _, _)) = self.stack.last() {
            return Err(fault(tag, ErrorCode::UnclosedTag));
        }
        if !self.root_closed {
            return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd));
        }
        Ok(self.info)
    }
}

pub(crate) fn check(text: &str) -> Result<Info, Fault> {
    Parser {
        text,
        bytes: text.as_bytes(),
        at: 0,
        stack: Vec::new(),
        info: Info::default(),
        root_closed: false,
    }
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    fn code(text: &str) -> Option<(usize, ErrorCode)> {
        check(text).err().map(|f| (f.offset, f.code))
    }

    #[test]
    fn well_formed_documents_pass() {
        let info = check("<?xml version=\"1.0\"?>\n<!DOCTYPE note [<!ENTITY x \"y\">]>\n<note a='1' b=\"&amp;&#65;&#x42;\"><to>x</to><!-- c --><![CDATA[<raw>]]><?pi x?><br/></note>\n").unwrap();
        assert!(info.declaration);
        assert_eq!(info.elements, 3);
        assert_eq!(info.root_children, 2);
        assert!(!info.html_root);
        assert!(check("<HTML><body></body></HTML>").unwrap().html_root);
        assert!(check("<div><p>x</p></div>").unwrap().html_root);
        assert!(!check("<config><item/></config>").unwrap().html_root);
        assert_eq!(check("<a/>").unwrap().elements, 1);
        assert!(check("  <ünï:x-y.z>t</ünï:x-y.z>  ").is_ok());
    }

    #[test]
    fn errors_name_their_cause() {
        assert_eq!(code(""), Some((0, ErrorCode::UnexpectedEnd)));
        assert_eq!(code("<a>"), Some((0, ErrorCode::UnclosedTag)));
        assert_eq!(code("<a><b></a>"), Some((6, ErrorCode::MismatchedTag)));
        assert_eq!(code("<a x=1/>"), Some((5, ErrorCode::BadAttribute)));
        assert_eq!(code("<a x='1'y='2'/>"), Some((8, ErrorCode::BadAttribute)));
        assert_eq!(code("<a x='<'/>"), Some((6, ErrorCode::BadAttribute)));
        assert_eq!(
            code("<a x='1' x='2'/>"),
            Some((0, ErrorCode::DuplicateAttribute))
        );
        assert_eq!(code("<a>&nbsp;</a>"), Some((3, ErrorCode::BadReference)));
        assert_eq!(code("<a>&#0;</a>"), Some((3, ErrorCode::BadReference)));
        assert_eq!(code("<a>& b</a>"), Some((3, ErrorCode::BadReference)));
        assert_eq!(code("<a></a><b/>"), Some((7, ErrorCode::TrailingContent)));
        assert_eq!(code("<a></a>x"), Some((7, ErrorCode::TrailingContent)));
        assert_eq!(code("x<a/>"), Some((0, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("<a><!-- x</a>"), Some((3, ErrorCode::UnexpectedEnd)));
        assert_eq!(code("< a/>"), Some((1, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("</a>"), Some((0, ErrorCode::MismatchedTag)));
        assert_eq!(
            code("<a><![CDATA[x</a>"),
            Some((3, ErrorCode::UnexpectedEnd))
        );
    }

    #[test]
    fn entities_are_never_expanded() {
        let laughs = "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n <!ENTITY lol \"lol\">\n <!ENTITY lol2 \"&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;\">\n]>\n<lolz>&lol2;</lolz>\n";
        assert_eq!(
            check(laughs).err().map(|f| f.code),
            Some(ErrorCode::BadReference)
        );
    }

    #[test]
    fn depth_and_attribute_counts_are_bounded() {
        let deep = "<a>".repeat(DEPTH_MAX + 1);
        assert_eq!(check(&deep).err().map(|f| f.code), Some(ErrorCode::Depth));
        let ok = format!("{}{}", "<a>".repeat(DEPTH_MAX), "</a>".repeat(DEPTH_MAX));
        assert!(check(&ok).is_ok());
        let attrs: String = (0..=ATTRIBUTES_MAX).fold(String::new(), |mut text, i| {
            let _ = write!(text, " a{i}='x'");
            text
        });
        assert_eq!(
            check(&format!("<e{attrs}/>")).err().map(|f| f.code),
            Some(ErrorCode::BadAttribute)
        );
    }
}
