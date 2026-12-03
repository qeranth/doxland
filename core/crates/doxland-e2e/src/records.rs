use zeroize::Zeroizing;

use crate::encoding::{is_zero, read_u16, read_u32, read_u64};
use crate::limits::{
    COMMENT_MAX_BYTES, CONTENT_MAX_BYTES, EXPIRES_AT_MAX, FLAG_BURN_AFTER_READ, META_RECORD_LEN,
    SYNTAX_MAX_BYTES, TITLE_MAX_BYTES, TITLE_RECORD_LEN,
};
use crate::padme::{body_len, comment_body_len};
use crate::text::{is_valid_comment, is_valid_content, is_valid_syntax, is_valid_title};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Meta {
    pub content_len: u32,
    pub expires_at: u64,
    pub burn_after_read: bool,
    pub syntax: String,
}

pub fn title_record(title: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !is_valid_title(title) {
        return None;
    }
    let len = u16::try_from(title.len()).ok()?;
    let mut record = Zeroizing::new(vec![0u8; TITLE_RECORD_LEN]);
    record[..2].copy_from_slice(&len.to_be_bytes());
    record[2..2 + title.len()].copy_from_slice(title.as_bytes());
    Some(record)
}

pub fn parse_title_record(record: &[u8]) -> Option<Zeroizing<String>> {
    if record.len() != TITLE_RECORD_LEN {
        return None;
    }
    let len = usize::from(read_u16(record, 0).ok()?);
    if len > TITLE_MAX_BYTES || !is_zero(&record[2 + len..]) {
        return None;
    }
    let title = core::str::from_utf8(&record[2..2 + len]).ok()?;
    is_valid_title(title).then(|| Zeroizing::new(title.to_owned()))
}

pub fn meta_record(meta: &Meta) -> Option<Zeroizing<Vec<u8>>> {
    let syntax = meta.syntax.as_bytes();
    if !is_valid_syntax(syntax)
        || meta.expires_at > EXPIRES_AT_MAX
        || !usize::try_from(meta.content_len).is_ok_and(|len| len <= CONTENT_MAX_BYTES)
    {
        return None;
    }
    let mut record = Zeroizing::new(vec![0u8; META_RECORD_LEN]);
    record[..4].copy_from_slice(&meta.content_len.to_be_bytes());
    record[4..12].copy_from_slice(&meta.expires_at.to_be_bytes());
    record[12] = if meta.burn_after_read {
        FLAG_BURN_AFTER_READ
    } else {
        0
    };
    record[13] = u8::try_from(syntax.len()).ok()?;
    record[14..14 + syntax.len()].copy_from_slice(syntax);
    Some(record)
}

pub fn parse_meta_record(record: &[u8], expected_body_len: usize) -> Option<Meta> {
    if record.len() != META_RECORD_LEN {
        return None;
    }
    let content_len = read_u32(record, 0).ok()?;
    let expires_at = read_u64(record, 4).ok()?;
    let flags = record[12];
    let syntax_len = usize::from(record[13]);
    let content = usize::try_from(content_len).ok()?;
    if content > CONTENT_MAX_BYTES
        || body_len(content) != expected_body_len
        || expires_at > EXPIRES_AT_MAX
        || flags & !FLAG_BURN_AFTER_READ != 0
        || syntax_len > SYNTAX_MAX_BYTES
        || !is_zero(&record[14 + syntax_len..])
    {
        return None;
    }
    let syntax = &record[14..14 + syntax_len];
    if !is_valid_syntax(syntax) {
        return None;
    }
    Some(Meta {
        content_len,
        expires_at,
        burn_after_read: flags & FLAG_BURN_AFTER_READ != 0,
        syntax: String::from_utf8(syntax.to_vec()).ok()?,
    })
}

pub fn content_body(content: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !is_valid_content(content) {
        return None;
    }
    let mut body = Zeroizing::new(vec![0u8; body_len(content.len())]);
    body[..content.len()].copy_from_slice(content.as_bytes());
    Some(body)
}

pub fn parse_content_body(body: &[u8], content_len: usize) -> Option<Zeroizing<String>> {
    if content_len > body.len() || body.len() != body_len(content_len) {
        return None;
    }
    let padding_clean = is_zero(&body[content_len..]);
    let text = core::str::from_utf8(&body[..content_len]).ok()?;
    (padding_clean && is_valid_content(text)).then(|| Zeroizing::new(text.to_owned()))
}

pub fn comment_record(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !is_valid_comment(text) {
        return None;
    }
    let len = u16::try_from(text.len()).ok()?;
    let mut record = Zeroizing::new(vec![0u8; comment_body_len(text.len())]);
    record[..2].copy_from_slice(&len.to_be_bytes());
    record[2..2 + text.len()].copy_from_slice(text.as_bytes());
    Some(record)
}

pub fn parse_comment_record(record: &[u8]) -> Option<Zeroizing<String>> {
    if record.len() < 2 {
        return None;
    }
    let len = usize::from(read_u16(record, 0).ok()?);
    if len > COMMENT_MAX_BYTES
        || comment_body_len(len) != record.len()
        || !is_zero(&record[2 + len..])
    {
        return None;
    }
    let text = core::str::from_utf8(&record[2..2 + len]).ok()?;
    is_valid_comment(text).then(|| Zeroizing::new(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> Meta {
        Meta {
            content_len: 5,
            expires_at: 1_800_000_000,
            burn_after_read: true,
            syntax: "rust".to_owned(),
        }
    }

    #[test]
    fn title_records_round_trip_and_are_strict() {
        let record = title_record("h\u{00E9}llo");
        assert!(record.is_some());
        let record = record.unwrap_or_default();
        assert_eq!(record.len(), 512);
        assert_eq!(
            parse_title_record(&record).map(|t| t.to_string()),
            Some("h\u{00E9}llo".to_owned())
        );
        let mut dirty = record.clone();
        dirty[511] = 1;
        assert!(parse_title_record(&dirty).is_none());
        let mut long = record.clone();
        long[..2].copy_from_slice(&481u16.to_be_bytes());
        assert!(parse_title_record(&long).is_none());
        let mut split = record.clone();
        split[..2].copy_from_slice(&2u16.to_be_bytes());
        assert!(parse_title_record(&split).is_none());
        assert!(title_record("a\u{202E}").is_none());
        let empty = title_record("").unwrap_or_default();
        assert_eq!(parse_title_record(&empty).map(|t| t.len()), Some(0));
    }

    #[test]
    fn meta_records_round_trip_and_are_strict() {
        let record = meta_record(&meta()).unwrap_or_default();
        assert_eq!(record.len(), 64);
        assert_eq!(parse_meta_record(&record, 4096), Some(meta()));
        assert_eq!(parse_meta_record(&record, 4352), None);
        let mut flags = record.clone();
        flags[12] = 3;
        assert_eq!(parse_meta_record(&flags, 4096), None);
        let mut pad = record.clone();
        pad[63] = 1;
        assert_eq!(parse_meta_record(&pad, 4096), None);
        let mut upper = record.clone();
        upper[14] = b'R';
        assert_eq!(parse_meta_record(&upper, 4096), None);
        let mut empty_syntax = record.clone();
        empty_syntax[13] = 0;
        empty_syntax[14..18].fill(0);
        assert_eq!(parse_meta_record(&empty_syntax, 4096), None);
        let mut far = meta();
        far.expires_at = EXPIRES_AT_MAX + 1;
        assert!(meta_record(&far).is_none());
    }

    #[test]
    fn content_bodies_are_padded_with_zeros_only() {
        let body = content_body("hello").unwrap_or_default();
        assert_eq!(body.len(), 4096);
        assert_eq!(
            parse_content_body(&body, 5).map(|t| t.to_string()),
            Some("hello".to_owned())
        );
        assert!(parse_content_body(&body, 4).is_none());
        let mut dirty = body.clone();
        dirty[4095] = 1;
        assert!(parse_content_body(&dirty, 5).is_none());
        let mut nul = body.clone();
        nul[1] = 0;
        assert!(parse_content_body(&nul, 5).is_none());
        let mut broken = body.clone();
        broken[0] = 0xFF;
        assert!(parse_content_body(&broken, 5).is_none());
        assert!(content_body("a\0").is_none());
    }

    #[test]
    fn comment_records_round_trip_and_are_strict() {
        let record = comment_record("nice paste").unwrap_or_default();
        assert_eq!(record.len(), 256);
        assert_eq!(
            parse_comment_record(&record).map(|t| t.to_string()),
            Some("nice paste".to_owned())
        );
        let mut empty = record.clone();
        empty[..2].fill(0);
        empty[2..12].fill(0);
        assert!(parse_comment_record(&empty).is_none());
        let mut dirty = record.clone();
        dirty[255] = 9;
        assert!(parse_comment_record(&dirty).is_none());
        assert!(parse_comment_record(&record[..255]).is_none());
        assert!(comment_record("").is_none());
    }
}
