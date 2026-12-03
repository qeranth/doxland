use doxland_store::{CONTENT_MAX_BYTES, TITLE_MAX_CHARS};
use unicode_normalization::UnicodeNormalization;

pub const PASSWORD_MAX_CHARS: usize = 128;
pub const SEARCH_MIN_CHARS: usize = 2;
pub const SEARCH_MAX_CHARS: usize = 100;
pub const SEARCH_MAX_INPUT_BYTES: usize = 1024;
pub const DETECTOR_MAX_CHARS: usize = 64;

fn is_bidi_control(c: char) -> bool {
    matches!(c,
        '\u{061C}'
        | '\u{200E}'
        | '\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}')
}

fn is_removed_from_title(c: char) -> bool {
    matches!(c, '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}') || is_bidi_control(c)
}

pub fn title(raw: &str) -> Result<String, &'static str> {
    if raw.len() > TITLE_MAX_CHARS * 16 {
        return Err("too_long");
    }
    let cleaned: String = raw
        .chars()
        .filter(|c| !is_removed_from_title(*c))
        .nfc()
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > TITLE_MAX_CHARS {
        return Err("too_long");
    }
    Ok(trimmed.to_owned())
}

pub fn content(raw: &str) -> Result<(), &'static str> {
    if raw.is_empty() {
        Err("required")
    } else if raw.len() > CONTENT_MAX_BYTES {
        Err("too_long")
    } else if raw.contains('\0') {
        Err("contains_nul")
    } else {
        Ok(())
    }
}

pub fn search_query(raw: &str) -> Result<String, &'static str> {
    if raw.len() > SEARCH_MAX_INPUT_BYTES {
        return Err("too_long");
    }
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for c in raw.chars().filter(|c| !c.is_control()).nfc() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    let chars = out.chars().count();
    if chars == 0 {
        Err("required")
    } else if chars < SEARCH_MIN_CHARS {
        Err("too_short")
    } else if chars > SEARCH_MAX_CHARS {
        Err("too_long")
    } else {
        Ok(out)
    }
}

pub fn text(raw: &str, min: usize, max: usize, multiline: bool) -> Result<String, &'static str> {
    if raw.len() > max * 4 + 1024 {
        return Err("too_long");
    }
    let trimmed = raw.trim();
    if trimmed.contains('\0') {
        return Err("contains_nul");
    }
    let allowed_control = |c: char| multiline && matches!(c, '\n' | '\t' | '\r');
    if trimmed
        .chars()
        .any(|c| (c.is_control() && !allowed_control(c)) || is_bidi_control(c))
    {
        return Err("invalid");
    }
    let chars = trimmed.chars().count();
    if chars == 0 && min > 0 {
        Err("required")
    } else if chars < min {
        Err("too_short")
    } else if chars > max {
        Err("too_long")
    } else {
        Ok(trimmed.to_owned())
    }
}

pub fn detector(raw: &str) -> bool {
    raw.len() <= DETECTOR_MAX_CHARS
        && !raw.is_empty()
        && raw.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

pub fn lowercase_uuid(raw: &str) -> Option<uuid::Uuid> {
    let parsed = uuid::Uuid::parse_str(raw).ok()?;
    (parsed.hyphenated().to_string() == raw).then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_strips_controls_and_bidi_then_trims() {
        assert_eq!(
            title("  hello\u{202E}\u{0007} world \t").unwrap(),
            "hello world"
        );
        assert_eq!(title("e\u{0301}").unwrap(), "\u{00e9}");
        assert_eq!(title("").unwrap(), "");
        assert_eq!(title(&"a".repeat(120)).unwrap().len(), 120);
        assert_eq!(title(&"a".repeat(121)), Err("too_long"));
        assert_eq!(title(&"\u{00e9}".repeat(120)).unwrap().chars().count(), 120);
        assert_eq!(
            title(&format!("{}\u{200F}", "b".repeat(120)))
                .unwrap()
                .len(),
            120
        );
        assert_eq!(
            title("<script>alert(1)</script>").unwrap(),
            "<script>alert(1)</script>"
        );
    }

    #[test]
    fn cleaned_titles_are_always_nfc_and_free_of_bidi_controls() {
        assert_eq!(title("e\u{200E}\u{0301}").unwrap(), "\u{00e9}");
        assert_eq!(title("e\u{0007}\u{0301}x").unwrap(), "\u{00e9}x");
        assert_eq!(title("a\u{061C}b").unwrap(), "ab");
        for raw in [
            "e\u{200E}\u{0301}",
            "A\u{202E}\u{030A}",
            "\u{1100}\u{0085}\u{1161}",
            "x\u{061C}\u{0308}",
        ] {
            let cleaned = title(raw).unwrap();
            assert!(
                unicode_normalization::is_nfc(&cleaned),
                "{raw:?} -> {cleaned:?}"
            );
            assert!(!cleaned.chars().any(is_removed_from_title), "{raw:?}");
        }
        assert_eq!(text("a\u{061C}b", 1, 500, true), Err("invalid"));
    }

    #[test]
    fn content_limits() {
        assert_eq!(content(""), Err("required"));
        assert_eq!(content("a\0b"), Err("contains_nul"));
        assert!(content(&"x".repeat(CONTENT_MAX_BYTES)).is_ok());
        assert_eq!(content(&"x".repeat(CONTENT_MAX_BYTES + 1)), Err("too_long"));
    }

    #[test]
    fn search_normalisation() {
        assert_eq!(search_query("  hello \t\n world  ").unwrap(), "hello world");
        assert_eq!(search_query("a\u{0000}b\u{0007}").unwrap(), "ab");
        assert_eq!(search_query("x"), Err("too_short"));
        assert_eq!(search_query("   "), Err("required"));
        assert_eq!(search_query(&"q".repeat(101)), Err("too_long"));
        assert_eq!(search_query("s\u{0327}ifre").unwrap(), "\u{015f}ifre");
        assert_eq!(search_query("e\u{0007}\u{0301}x").unwrap(), "\u{00e9}x");
    }

    #[test]
    fn free_text_rules() {
        assert_eq!(text("  spam  ", 1, 500, true).unwrap(), "spam");
        assert_eq!(text("   ", 1, 500, true), Err("required"));
        assert_eq!(text("", 0, 500, true).unwrap(), "");
        assert_eq!(text("a\0", 1, 500, true), Err("contains_nul"));
        assert_eq!(text("a\u{202E}b", 1, 500, true), Err("invalid"));
        assert_eq!(text("a\nb", 1, 64, false), Err("invalid"));
        assert!(text("a\nb", 1, 64, true).is_ok());
        assert_eq!(text(&"r".repeat(501), 1, 500, true), Err("too_long"));
    }

    #[test]
    fn detector_names() {
        assert!(detector("secret.aws_access_key"));
        assert!(detector("core.blocklist"));
        assert!(!detector("Secret.aws"));
        assert!(!detector("secret..aws"));
        assert!(!detector(".x"));
        assert!(!detector(&"a".repeat(65)));
    }

    #[test]
    fn uuids_must_be_lowercase_hyphenated() {
        assert!(lowercase_uuid("0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b").is_some());
        assert!(lowercase_uuid("0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B").is_none());
        assert!(lowercase_uuid("0199a2b41c3d7e5f8a9b0c1d2e3f4a5b").is_none());
        assert!(lowercase_uuid("{0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b}").is_none());
    }
}
