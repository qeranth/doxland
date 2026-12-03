use super::Fault;
use crate::types::ErrorCode;

pub(crate) const DEPTH_MAX: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Root {
    Object,
    Array,
    Scalar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Value,
    FirstItem,
    FirstKey,
    Key,
    Colon,
    After,
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    pair_surrogates: bool,
}

fn fault(at: usize, code: ErrorCode) -> Fault {
    Fault { offset: at, code }
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn hex4(&self, at: usize) -> Result<u32, Fault> {
        let mut value = 0u32;
        for offset in 0..4 {
            let Some(&byte) = self.bytes.get(at + offset) else {
                return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd));
            };
            let digit = char::from(byte)
                .to_digit(16)
                .ok_or_else(|| fault(at + offset, ErrorCode::InvalidEscape))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn escape(&mut self) -> Result<(), Fault> {
        let start = self.at;
        match self.bytes.get(self.at + 1) {
            None => Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                self.at += 2;
                Ok(())
            }
            Some(b'u') => {
                let unit = self.hex4(self.at + 2)?;
                self.at += 6;
                if !self.pair_surrogates {
                    return Ok(());
                }
                if (0xDC00..=0xDFFF).contains(&unit) {
                    return Err(fault(start, ErrorCode::InvalidEscape));
                }
                if (0xD800..=0xDBFF).contains(&unit) {
                    if self.bytes.get(self.at..self.at + 2) != Some(b"\\u") {
                        return Err(fault(start, ErrorCode::InvalidEscape));
                    }
                    let low = self.hex4(self.at + 2)?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(fault(self.at, ErrorCode::InvalidEscape));
                    }
                    self.at += 6;
                }
                Ok(())
            }
            Some(_) => Err(fault(start, ErrorCode::InvalidEscape)),
        }
    }

    fn string(&mut self) -> Result<(), Fault> {
        self.at += 1;
        loop {
            let rest = &self.bytes[self.at.min(self.bytes.len())..];
            let run = rest
                .iter()
                .position(|b| matches!(b, b'"' | b'\\') || *b < 0x20)
                .ok_or_else(|| fault(self.bytes.len(), ErrorCode::UnexpectedEnd))?;
            self.at += run;
            match self.bytes[self.at] {
                b'"' => {
                    self.at += 1;
                    return Ok(());
                }
                b'\\' => self.escape()?,
                _ => return Err(fault(self.at, ErrorCode::ControlCharacter)),
            }
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        self.at - start
    }

    fn number(&mut self) -> Result<(), Fault> {
        let start = self.at;
        if self.bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        match self.bytes.get(self.at) {
            Some(b'0') => {
                self.at += 1;
                if self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    return Err(fault(start, ErrorCode::InvalidNumber));
                }
            }
            Some(b'1'..=b'9') => {
                self.digits();
            }
            None => return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
            Some(_) => return Err(fault(start, ErrorCode::InvalidNumber)),
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return Err(fault(start, ErrorCode::InvalidNumber));
            }
        }
        if matches!(self.bytes.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.bytes.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return Err(fault(start, ErrorCode::InvalidNumber));
            }
        }
        Ok(())
    }

    fn literal(&mut self, word: &[u8]) -> Result<(), Fault> {
        for (offset, expected) in word.iter().enumerate() {
            match self.bytes.get(self.at + offset) {
                None => return Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
                Some(byte) if byte == expected => {}
                Some(_) => return Err(fault(self.at + offset, ErrorCode::UnexpectedCharacter)),
            }
        }
        self.at += word.len();
        Ok(())
    }

    fn value(&mut self, byte: u8, stack: &mut Vec<u8>) -> Result<Expect, Fault> {
        match byte {
            b'{' | b'[' => {
                if stack.len() >= DEPTH_MAX {
                    return Err(fault(self.at, ErrorCode::Depth));
                }
                stack.push(byte);
                self.at += 1;
                Ok(if byte == b'{' {
                    Expect::FirstKey
                } else {
                    Expect::FirstItem
                })
            }
            b'"' => self.string().map(|()| Expect::After),
            b't' => self.literal(b"true").map(|()| Expect::After),
            b'f' => self.literal(b"false").map(|()| Expect::After),
            b'n' => self.literal(b"null").map(|()| Expect::After),
            b'-' | b'0'..=b'9' => self.number().map(|()| Expect::After),
            _ => Err(fault(self.at, ErrorCode::UnexpectedCharacter)),
        }
    }

    fn run(&mut self) -> Result<Root, Fault> {
        let mut stack: Vec<u8> = Vec::new();
        let mut expect = Expect::Value;
        let mut root = None;
        loop {
            self.skip_space();
            let Some(&byte) = self.bytes.get(self.at) else {
                return match root {
                    Some(root) if expect == Expect::After && stack.is_empty() => Ok(root),
                    _ => Err(fault(self.bytes.len(), ErrorCode::UnexpectedEnd)),
                };
            };
            if expect == Expect::After && stack.is_empty() {
                return Err(fault(self.at, ErrorCode::TrailingContent));
            }
            expect = match expect {
                Expect::FirstItem if byte == b']' => {
                    stack.pop();
                    self.at += 1;
                    Expect::After
                }
                Expect::Value | Expect::FirstItem => {
                    if root.is_none() {
                        root = Some(match byte {
                            b'{' => Root::Object,
                            b'[' => Root::Array,
                            _ => Root::Scalar,
                        });
                    }
                    self.value(byte, &mut stack)?
                }
                Expect::FirstKey if byte == b'}' => {
                    stack.pop();
                    self.at += 1;
                    Expect::After
                }
                Expect::FirstKey | Expect::Key if byte == b'"' => {
                    self.string()?;
                    Expect::Colon
                }
                Expect::Colon if byte == b':' => {
                    self.at += 1;
                    Expect::Value
                }
                Expect::After => match (stack.last(), byte) {
                    (Some(b'{'), b',') => {
                        self.at += 1;
                        Expect::Key
                    }
                    (Some(b'['), b',') => {
                        self.at += 1;
                        Expect::Value
                    }
                    (Some(b'{'), b'}') | (Some(b'['), b']') => {
                        stack.pop();
                        self.at += 1;
                        Expect::After
                    }
                    _ => return Err(fault(self.at, ErrorCode::UnexpectedCharacter)),
                },
                Expect::FirstKey | Expect::Key | Expect::Colon => {
                    return Err(fault(self.at, ErrorCode::UnexpectedCharacter));
                }
            };
        }
    }
}

pub(crate) fn check(text: &str) -> Result<Root, Fault> {
    Parser {
        bytes: text.as_bytes(),
        at: 0,
        pair_surrogates: true,
    }
    .run()
}

pub(crate) fn check_lenient(text: &str) -> Option<Root> {
    Parser {
        bytes: text.as_bytes(),
        at: 0,
        pair_surrogates: false,
    }
    .run()
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(text: &str) -> Option<(usize, ErrorCode)> {
        check(text).err().map(|f| (f.offset, f.code))
    }

    #[test]
    fn strict_json_passes() {
        assert_eq!(
            check(r#"{"a": [1, -2.5e3, true, null, "x\u00e9"]}"#),
            Ok(Root::Object)
        );
        assert_eq!(check(" [ ] "), Ok(Root::Array));
        assert_eq!(check("{}"), Ok(Root::Object));
        assert_eq!(check("\"x\""), Ok(Root::Scalar));
        assert_eq!(check("0"), Ok(Root::Scalar));
        assert_eq!(check(r#"["\ud83d\ude00"]"#), Ok(Root::Array));
        let deep = format!("{}{}", "[".repeat(64), "]".repeat(64));
        assert_eq!(check(&deep), Ok(Root::Array));
    }

    #[test]
    fn errors_carry_their_code_and_offset() {
        assert_eq!(code(""), Some((0, ErrorCode::UnexpectedEnd)));
        assert_eq!(code("{"), Some((1, ErrorCode::UnexpectedEnd)));
        assert_eq!(code("[1,]"), Some((3, ErrorCode::UnexpectedCharacter)));
        assert_eq!(
            code("{\"a\":1,}"),
            Some((7, ErrorCode::UnexpectedCharacter))
        );
        assert_eq!(code("{'a':1}"), Some((1, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[01]"), Some((1, ErrorCode::InvalidNumber)));
        assert_eq!(code("[1.]"), Some((1, ErrorCode::InvalidNumber)));
        assert_eq!(code("[.5]"), Some((1, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[1e]"), Some((1, ErrorCode::InvalidNumber)));
        assert_eq!(code("[-]"), Some((1, ErrorCode::InvalidNumber)));
        assert_eq!(code("[tru]"), Some((4, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[tr"), Some((3, ErrorCode::UnexpectedEnd)));
        assert_eq!(code("{\"a\" 1}"), Some((5, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[1] [2]"), Some((4, ErrorCode::TrailingContent)));
        assert_eq!(code("[\"\t\"]"), Some((2, ErrorCode::ControlCharacter)));
        assert_eq!(code("[\"\\x\"]"), Some((2, ErrorCode::InvalidEscape)));
        assert_eq!(code("[\"\\u12g4\"]"), Some((6, ErrorCode::InvalidEscape)));
        assert_eq!(code(r#"["\ud83d"]"#), Some((2, ErrorCode::InvalidEscape)));
        assert_eq!(code(r#"["\ude00"]"#), Some((2, ErrorCode::InvalidEscape)));
        assert_eq!(
            code(r#"["\ud83d\u0041"]"#),
            Some((8, ErrorCode::InvalidEscape))
        );
        assert_eq!(code("{1:2}"), Some((1, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[NaN]"), Some((1, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("/* */ {}"), Some((0, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("{\"a\":1}}"), Some((7, ErrorCode::TrailingContent)));
        assert_eq!(code("[1,,2]"), Some((3, ErrorCode::UnexpectedCharacter)));
        assert_eq!(code("[\"abc"), Some((5, ErrorCode::UnexpectedEnd)));
        let deeper = format!("{}{}", "[".repeat(65), "]".repeat(65));
        assert_eq!(code(&deeper), Some((64, ErrorCode::Depth)));
    }

    #[test]
    fn detection_keeps_the_round_three_acceptance() {
        assert_eq!(check_lenient(r#"["\ud83d"]"#), Some(Root::Array));
        assert_eq!(check_lenient("[1,]"), None);
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let text = "[".repeat(1_000_000);
        assert_eq!(check(&text).err().map(|f| f.code), Some(ErrorCode::Depth));
    }
}
