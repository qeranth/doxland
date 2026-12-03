use zeroize::Zeroizing;

use crate::bytes::is_zero;
use crate::error::{Error, Result};

pub const TEXT_MAX_CHARS: usize = 4_000;
pub const TEXT_MAX_BYTES: usize = 16_000;
pub const TEXT_RAW_MAX_BYTES: usize = 4 * TEXT_MAX_BYTES;
pub const ALT_MAX_CHARS: usize = 280;
pub const ALT_MAX_BYTES: usize = 1_024;
pub const TITLE_RECORD_LEN: usize = 512;
pub const TITLE_MAX_CHARS: usize = 120;
pub const TITLE_MAX_BYTES: usize = 480;
pub const GROUP_NAME_MAX_CHARS: usize = 64;
pub const GROUP_NAME_MAX_BYTES: usize = 256;
pub const GROUP_TOPIC_MAX_CHARS: usize = 300;
pub const GROUP_TOPIC_MAX_BYTES: usize = 1_200;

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

const fn forbidden_in_text(c: char) -> bool {
    (is_control(c) && !matches!(c, '\t' | '\n' | '\r')) || is_bidi_control(c)
}

const fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

const fn forbidden_in_title(c: char) -> bool {
    is_control(c) || is_bidi_control(c)
}

fn trimmed(text: &str) -> bool {
    text.chars().next().is_none_or(|c| !is_trimmed(c))
        && text.chars().next_back().is_none_or(|c| !is_trimmed(c))
}

fn within(text: &str, min_chars: usize, max_chars: usize, max_bytes: usize) -> bool {
    text.len() <= max_bytes && (min_chars..=max_chars).contains(&text.chars().count())
}

pub fn is_valid_text(text: &str) -> bool {
    trimmed(text)
        && within(text, 1, TEXT_MAX_CHARS, TEXT_MAX_BYTES)
        && !text.chars().any(forbidden_in_text)
}

pub fn is_valid_photo_text(text: &str) -> bool {
    trimmed(text)
        && within(text, 0, TEXT_MAX_CHARS, TEXT_MAX_BYTES)
        && !text.chars().any(forbidden_in_text)
}

pub fn is_valid_alt(alt: &str) -> bool {
    trimmed(alt)
        && within(alt, 0, ALT_MAX_CHARS, ALT_MAX_BYTES)
        && !alt.chars().any(forbidden_in_text)
}

pub fn is_valid_group_name(name: &str) -> bool {
    trimmed(name)
        && within(name, 1, GROUP_NAME_MAX_CHARS, GROUP_NAME_MAX_BYTES)
        && !name
            .chars()
            .any(|c| forbidden_in_text(c) || is_line_break(c))
}

pub fn is_valid_group_topic(topic: &str) -> bool {
    trimmed(topic)
        && within(topic, 0, GROUP_TOPIC_MAX_CHARS, GROUP_TOPIC_MAX_BYTES)
        && !topic.chars().any(forbidden_in_text)
}

fn clean_with(raw: &str, max_bytes: usize, valid: fn(&str) -> bool) -> Result<Zeroizing<String>> {
    if raw.len() > 4 * max_bytes {
        return Err(Error::Text);
    }
    let text = raw.trim_matches(is_trimmed);
    if valid(text) {
        Ok(Zeroizing::new(text.to_owned()))
    } else {
        Err(Error::Text)
    }
}

pub fn clean_group_name(raw: &str) -> Result<Zeroizing<String>> {
    clean_with(raw, GROUP_NAME_MAX_BYTES, is_valid_group_name)
}

pub fn clean_group_topic(raw: &str) -> Result<Zeroizing<String>> {
    clean_with(raw, GROUP_TOPIC_MAX_BYTES, is_valid_group_topic)
}

pub fn clean_text(raw: &str, photos: bool) -> Result<Zeroizing<String>> {
    if raw.len() > TEXT_RAW_MAX_BYTES {
        return Err(Error::Text);
    }
    let text = raw.trim_matches(is_trimmed);
    let valid = if photos {
        is_valid_photo_text(text)
    } else {
        is_valid_text(text)
    };
    if valid {
        Ok(Zeroizing::new(text.to_owned()))
    } else {
        Err(Error::Text)
    }
}

pub fn clean_alt(raw: &str) -> Result<Zeroizing<String>> {
    clean_with(raw, ALT_MAX_BYTES, is_valid_alt)
}

pub fn title_record(title: &str) -> Result<Zeroizing<[u8; TITLE_RECORD_LEN]>> {
    let valid = title.len() <= TITLE_MAX_BYTES
        && title.chars().count() <= TITLE_MAX_CHARS
        && !title.chars().any(forbidden_in_title);
    if !valid {
        return Err(Error::Text);
    }
    let mut out = Zeroizing::new([0u8; TITLE_RECORD_LEN]);
    let len = u16::try_from(title.len()).map_err(|_| Error::Text)?;
    out[..2].copy_from_slice(&len.to_be_bytes());
    out[2..2 + title.len()].copy_from_slice(title.as_bytes());
    Ok(out)
}

pub fn parse_title_record(record: &[u8]) -> Result<Zeroizing<String>> {
    if record.len() != TITLE_RECORD_LEN {
        return Err(Error::Decrypt);
    }
    let len = usize::from(u16::from_be_bytes([record[0], record[1]]));
    if len > TITLE_MAX_BYTES || !is_zero(&record[2 + len..]) {
        return Err(Error::Decrypt);
    }
    let title = core::str::from_utf8(&record[2..2 + len]).map_err(|_| Error::Decrypt)?;
    let valid = title.chars().count() <= TITLE_MAX_CHARS && !title.chars().any(forbidden_in_title);
    if valid {
        Ok(Zeroizing::new(title.to_owned()))
    } else {
        Err(Error::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_text_follows_the_comment_rules() {
        assert_eq!(
            clean_text("  hello\u{3000}", false).map(|t| t.to_string()),
            Ok("hello".to_owned())
        );
        assert_eq!(
            clean_text("line\none\ttab\r", false).map(|t| t.to_string()),
            Ok("line\none\ttab".to_owned())
        );
        for bad in [
            "",
            "   ",
            "a\u{0000}b",
            "a\u{0007}b",
            "a\u{202E}b",
            "a\u{2066}b",
        ] {
            assert_eq!(clean_text(bad, false), Err(Error::Text), "{bad:?}");
        }
        assert!(clean_text("", true).is_ok());
        assert!(clean_text(&"x".repeat(TEXT_MAX_CHARS), false).is_ok());
        assert_eq!(
            clean_text(&"x".repeat(TEXT_MAX_CHARS + 1), false),
            Err(Error::Text)
        );
        assert_eq!(
            clean_text(&"\u{1F600}".repeat(TEXT_MAX_CHARS), false).map(|t| t.len()),
            Ok(TEXT_MAX_BYTES)
        );
        assert_eq!(
            clean_text(&"x".repeat(TEXT_RAW_MAX_BYTES + 1), false),
            Err(Error::Text)
        );
        assert!(!is_valid_text(" padded"));
        assert!(!is_valid_text("padded\u{00A0}"));
    }

    #[test]
    fn descriptions_allow_empty_and_cap_at_280() {
        assert!(is_valid_alt(""));
        assert!(is_valid_alt(&"a".repeat(ALT_MAX_CHARS)));
        assert!(!is_valid_alt(&"a".repeat(ALT_MAX_CHARS + 1)));
        assert!(!is_valid_alt("a\u{200F}"));
        assert_eq!(
            clean_alt(" a cat ").map(|t| t.to_string()),
            Ok("a cat".to_owned())
        );
    }

    #[test]
    fn group_names_and_topics_follow_their_limits() {
        assert_eq!(
            clean_group_name("  night owls \u{3000}").map(|t| t.to_string()),
            Ok("night owls".to_owned())
        );
        assert!(is_valid_group_name(&"g".repeat(GROUP_NAME_MAX_CHARS)));
        assert!(!is_valid_group_name(&"g".repeat(GROUP_NAME_MAX_CHARS + 1)));
        assert!(!is_valid_group_name(""));
        for bad in [
            "two\nlines",
            "two\rlines",
            "a\u{2028}b",
            "a\u{0085}b",
            "a\u{202E}b",
            "a\u{0000}b",
        ] {
            assert!(!is_valid_group_name(bad), "{bad:?}");
        }
        assert!(is_valid_group_name("tab\tinside"));
        assert!(is_valid_group_name(
            &"\u{1F989}".repeat(GROUP_NAME_MAX_CHARS)
        ));
        assert_eq!(
            clean_group_name(&"x".repeat(4 * GROUP_NAME_MAX_BYTES + 1)),
            Err(Error::Text)
        );
        assert!(is_valid_group_topic(""));
        assert!(is_valid_group_topic("line one\nline two"));
        assert!(is_valid_group_topic(&"t".repeat(GROUP_TOPIC_MAX_CHARS)));
        assert!(!is_valid_group_topic(
            &"t".repeat(GROUP_TOPIC_MAX_CHARS + 1)
        ));
        assert!(is_valid_group_topic(
            &"\u{1F600}".repeat(GROUP_TOPIC_MAX_CHARS)
        ));
        assert!(!is_valid_group_topic("a\u{2066}b"));
        assert_eq!(
            clean_group_topic(" spaced ").map(|t| t.to_string()),
            Ok("spaced".to_owned())
        );
    }

    #[test]
    fn title_records_round_trip_and_refuse_bad_padding() {
        let record = title_record("the night bus").unwrap_or_else(|_| unreachable!());
        assert_eq!(
            parse_title_record(record.as_slice()).map(|t| t.to_string()),
            Ok("the night bus".to_owned())
        );
        let mut padded = *record;
        padded[TITLE_RECORD_LEN - 1] = 1;
        assert_eq!(parse_title_record(&padded), Err(Error::Decrypt));
        let mut long = [0u8; TITLE_RECORD_LEN];
        long[..2].copy_from_slice(&481u16.to_be_bytes());
        assert_eq!(parse_title_record(&long), Err(Error::Decrypt));
        assert_eq!(title_record("a\u{0001}"), Err(Error::Text));
        assert_eq!(parse_title_record(&[0u8; 10]), Err(Error::Decrypt));
        assert!(title_record("").is_ok());
    }
}
