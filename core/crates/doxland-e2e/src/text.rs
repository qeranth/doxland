use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::error::InputError;
use crate::limits::{
    COMMENT_MAX_BYTES, COMMENT_MAX_CHARS, CONTENT_MAX_BYTES, SYNTAX_MAX_BYTES, TITLE_MAX_BYTES,
    TITLE_MAX_CHARS,
};

const fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

const fn is_control(c: char) -> bool {
    matches!(c, '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}')
}

const fn is_trimmed(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{0085}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

const fn forbidden_in_title(c: char) -> bool {
    is_control(c) || is_bidi_control(c)
}

pub(crate) const fn forbidden_in_comment(c: char) -> bool {
    (is_control(c) && !matches!(c, '\t' | '\n' | '\r')) || is_bidi_control(c)
}

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_trimmed)
}

pub fn normalize_title(raw: &str) -> Result<Zeroizing<String>, InputError> {
    if raw.len() > TITLE_MAX_BYTES * 16 {
        return Err(InputError::Title);
    }
    let mut cleaned = Zeroizing::new(String::with_capacity(raw.len() * 3));
    cleaned.extend(raw.chars().filter(|c| !forbidden_in_title(*c)).nfc());
    let trimmed = trim(&cleaned);
    if trimmed.chars().count() > TITLE_MAX_CHARS || trimmed.len() > TITLE_MAX_BYTES {
        return Err(InputError::Title);
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

pub fn is_valid_title(title: &str) -> bool {
    title.len() <= TITLE_MAX_BYTES
        && title.chars().count() <= TITLE_MAX_CHARS
        && !title.chars().any(forbidden_in_title)
}

pub fn normalize_comment(raw: &str) -> Result<Zeroizing<String>, InputError> {
    if raw.len() > COMMENT_MAX_BYTES * 4 {
        return Err(InputError::Comment);
    }
    let trimmed = trim(raw);
    if is_valid_comment(trimmed) {
        Ok(Zeroizing::new(trimmed.to_owned()))
    } else {
        Err(InputError::Comment)
    }
}

pub fn is_valid_comment(text: &str) -> bool {
    let chars = text.chars().count();
    (1..=COMMENT_MAX_CHARS).contains(&chars)
        && text.len() <= COMMENT_MAX_BYTES
        && !text.chars().any(forbidden_in_comment)
}

pub fn is_valid_content(content: &str) -> bool {
    content.len() <= CONTENT_MAX_BYTES && !content.contains('\0')
}

pub fn is_valid_syntax(syntax: &[u8]) -> bool {
    (1..=SYNTAX_MAX_BYTES).contains(&syntax.len())
        && syntax
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_follow_the_server_rules() {
        assert_eq!(
            normalize_title("  a\u{202E}b\u{0007}c\u{00A0}").map(|t| t.to_string()),
            Ok("abc".to_owned())
        );
        assert_eq!(
            normalize_title("e\u{0301}").map(|t| t.to_string()),
            Ok("\u{00E9}".to_owned())
        );
        assert!(normalize_title(&"x".repeat(120)).is_ok());
        assert_eq!(normalize_title(&"x".repeat(121)), Err(InputError::Title));
        assert!(normalize_title(&"\u{1F600}".repeat(120)).is_ok());
        assert!(is_valid_title("\u{1F600}".repeat(120).as_str()));
        assert!(!is_valid_title("a\u{2066}"));
        assert!(!is_valid_title("a\nb"));
        assert!(is_valid_title(""));
    }

    #[test]
    fn comments_follow_the_server_rules() {
        assert_eq!(
            normalize_comment("  hi\n there \t").map(|t| t.to_string()),
            Ok("hi\n there".to_owned())
        );
        assert_eq!(normalize_comment("   "), Err(InputError::Comment));
        assert_eq!(normalize_comment("a\u{0000}"), Err(InputError::Comment));
        assert_eq!(normalize_comment("a\u{200F}b"), Err(InputError::Comment));
        assert_eq!(normalize_comment("a\u{0085}b"), Err(InputError::Comment));
        assert!(normalize_comment(&"\u{1F600}".repeat(2000)).is_ok());
        assert!(normalize_comment(&"x".repeat(2001)).is_err());
        assert!(is_valid_comment("a\r\nb\tc"));
        assert!(!is_valid_comment(""));
    }

    #[test]
    fn content_and_syntax_rules() {
        assert!(is_valid_content(""));
        assert!(is_valid_content("\u{FEFF}text"));
        assert!(!is_valid_content("a\0b"));
        assert!(is_valid_syntax(b"text"));
        assert!(is_valid_syntax(b"cpp"));
        assert!(!is_valid_syntax(b""));
        assert!(!is_valid_syntax(b"Python"));
        assert!(!is_valid_syntax(b"c-sharp"));
        assert!(!is_valid_syntax(&[b'a'; 33]));
    }
}
