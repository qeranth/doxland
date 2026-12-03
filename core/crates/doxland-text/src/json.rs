use core::fmt::Write;

pub(crate) fn push_string(out: &mut String, text: &str) {
    out.push('"');
    let mut plain = 0;
    for (at, c) in text.char_indices() {
        let escaped = match c {
            '"' => "\\\"",
            '\\' => "\\\\",
            '\n' => "\\n",
            '\r' => "\\r",
            '\t' => "\\t",
            '\u{8}' => "\\b",
            '\u{c}' => "\\f",
            '\u{2028}' => "\\u2028",
            '\u{2029}' => "\\u2029",
            c if c < ' ' => "",
            _ => continue,
        };
        out.push_str(&text[plain..at]);
        if escaped.is_empty() {
            let _ = write!(out, "\\u{:04x}", u32::from(c));
        } else {
            out.push_str(escaped);
        }
        plain = at + c.len_utf8();
    }
    out.push_str(&text[plain..]);
    out.push('"');
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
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

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        at += 1;
    }
    at
}

fn string_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    at += 1;
    loop {
        match *bytes.get(at)? {
            b'"' => return Some(at + 1),
            b'\\' => match *bytes.get(at + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => at += 2,
                b'u' => {
                    let hex = bytes.get(at + 2..at + 6)?;
                    if !hex.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    at += 6;
                }
                _ => return None,
            },
            0..=0x1f => return None,
            _ => at += 1,
        }
    }
}

fn digits(bytes: &[u8], at: usize) -> usize {
    bytes[at.min(bytes.len())..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count()
}

fn number_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    if bytes.get(at) == Some(&b'-') {
        at += 1;
    }
    match bytes.get(at)? {
        b'0' => at += 1,
        b'1'..=b'9' => at += digits(bytes, at),
        _ => return None,
    }
    if bytes.get(at) == Some(&b'.') {
        let fraction = digits(bytes, at + 1);
        if fraction == 0 {
            return None;
        }
        at += 1 + fraction;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exponent = digits(bytes, at);
        if exponent == 0 {
            return None;
        }
        at += exponent;
    }
    Some(at)
}

fn literal_end(bytes: &[u8], at: usize, word: &[u8]) -> Option<usize> {
    let end = at.checked_add(word.len())?;
    (bytes.get(at..end)? == word).then_some(end)
}

pub fn check(text: &str, max_depth: usize) -> Option<Root> {
    let bytes = text.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut expect = Expect::Value;
    let mut root = None;
    let mut at = 0;
    loop {
        at = skip_space(bytes, at);
        let Some(&byte) = bytes.get(at) else {
            return (expect == Expect::After && stack.is_empty())
                .then_some(root)
                .flatten();
        };
        expect = match expect {
            Expect::Value | Expect::FirstItem => {
                if expect == Expect::FirstItem && byte == b']' {
                    stack.pop();
                    at += 1;
                    Expect::After
                } else {
                    if root.is_none() {
                        root = Some(match byte {
                            b'{' => Root::Object,
                            b'[' => Root::Array,
                            _ => Root::Scalar,
                        });
                    }
                    match byte {
                        b'{' | b'[' => {
                            if stack.len() >= max_depth {
                                return None;
                            }
                            stack.push(byte);
                            at += 1;
                            if byte == b'{' {
                                Expect::FirstKey
                            } else {
                                Expect::FirstItem
                            }
                        }
                        b'"' => {
                            at = string_end(bytes, at)?;
                            Expect::After
                        }
                        b't' => {
                            at = literal_end(bytes, at, b"true")?;
                            Expect::After
                        }
                        b'f' => {
                            at = literal_end(bytes, at, b"false")?;
                            Expect::After
                        }
                        b'n' => {
                            at = literal_end(bytes, at, b"null")?;
                            Expect::After
                        }
                        b'-' | b'0'..=b'9' => {
                            at = number_end(bytes, at)?;
                            Expect::After
                        }
                        _ => return None,
                    }
                }
            }
            Expect::FirstKey | Expect::Key => match byte {
                b'}' if expect == Expect::FirstKey => {
                    stack.pop();
                    at += 1;
                    Expect::After
                }
                b'"' => {
                    at = string_end(bytes, at)?;
                    Expect::Colon
                }
                _ => return None,
            },
            Expect::Colon if byte == b':' => {
                at += 1;
                Expect::Value
            }
            Expect::Colon => return None,
            Expect::After => match (stack.last(), byte) {
                (Some(b'{'), b',') => {
                    at += 1;
                    Expect::Key
                }
                (Some(b'['), b',') => {
                    at += 1;
                    Expect::Value
                }
                (Some(b'{'), b'}') | (Some(b'['), b']') => {
                    stack.pop();
                    at += 1;
                    Expect::After
                }
                _ => return None,
            },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_are_read_only_inside_the_input() {
        assert_eq!(literal_end(b"true", 0, b"true"), Some(4));
        assert_eq!(literal_end(b" null", 1, b"null"), Some(5));
        assert_eq!(literal_end(b"nul", 0, b"null"), None);
        assert_eq!(literal_end(b"false", 4, b"false"), None);
        assert_eq!(literal_end(b"true", usize::MAX, b"true"), None);
        assert_eq!(literal_end(b"true", usize::MAX - 1, b"true"), None);
        assert_eq!(digits(b"12a", 0), 2);
        assert_eq!(digits(b"12", 9), 0);
        assert_eq!(skip_space(b" \t\n\rx", 0), 4);
        assert_eq!(skip_space(b"  ", 5), 5);
    }

    #[test]
    fn strings_are_escaped_for_json() {
        let mut out = String::new();
        push_string(&mut out, "a\"b\\c\nd\u{1}e\u{2028}é\t");
        assert_eq!(out, r#""a\"b\\c\nd\u0001e\u2028é\t""#);
    }

    #[test]
    fn only_strict_json_passes() {
        assert_eq!(
            check(r#"{"a": [1, -2.5e3, true, null, "x\u00e9"]}"#, 64),
            Some(Root::Object)
        );
        assert_eq!(check(" [ ] ", 64), Some(Root::Array));
        assert_eq!(check("{}", 64), Some(Root::Object));
        assert_eq!(check("\"x\"", 64), Some(Root::Scalar));
        assert_eq!(check("0", 64), Some(Root::Scalar));
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "{'a':1}",
            "[01]",
            "[1.]",
            "[.5]",
            "[1e]",
            "[tru]",
            "{\"a\" 1}",
            "[1] [2]",
            "[\"\t\"]",
            "[\"\\x\"]",
            "[\"\\u12g4\"]",
            "{1:2}",
            "[NaN]",
            "[+1]",
            "/* */ {}",
            "{\"a\":1}}",
            "]",
            "[1,,2]",
        ] {
            assert_eq!(check(bad, 64), None, "{bad}");
        }
        let deep = format!("{}{}", "[".repeat(64), "]".repeat(64));
        assert_eq!(check(&deep, 64), Some(Root::Array));
        let deeper = format!("{}{}", "[".repeat(65), "]".repeat(65));
        assert_eq!(check(&deeper, 64), None);
    }
}
