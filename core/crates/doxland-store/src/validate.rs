use serde_json::Value;
use time::{Duration, OffsetDateTime};
use unicode_normalization::is_nfc;

use crate::types::{
    API_KEY_NAME_MAX_CHARS, APPEAL_REASON_MAX_CHARS, APPEAL_REASON_MIN_CHARS, BIO_MAX_CHARS,
    COLLECTION_DESCRIPTION_MAX_CHARS, COLLECTION_NOTE_MAX_CHARS, COMMENT_ENVELOPE_MAX_CHARS,
    COMMENT_ENVELOPE_MIN_CHARS, COMMENT_MAX_CHARS, CONTENT_MAX_BYTES, DECISION_NOTE_MAX_CHARS,
    Display, E2E_OBJECT_MAX_BYTES, E2E_OBJECT_MAX_DEPTH, ENVELOPE_ID_CHARS, IntelRow, InvalidValue,
    Lang, MAX_VIEWS_LIMIT, ModActor, NOTE_BODY_MAX_CHARS, NewPaste, REASON_MAX_CHARS,
    REPORT_DETAILS_MAX_CHARS, REVISION_MESSAGE_MAX_CHARS, REVISIONS_MAX, Role, SearchConfig,
    TITLE_MAX_CHARS, Visibility,
};

pub(crate) const SEARCH_QUERY_MAX_CHARS: usize = 100;
const SYNTAX_MAX_LEN: usize = 16;
const DETECTOR_MAX_LEN: usize = 64;
const SUMMARY_MAX_CHARS: usize = 200;
const EVIDENCE_MAX_ITEMS: usize = 20;
const EVIDENCE_TEXT_MAX_CHARS: usize = 120;
const EVIDENCE_NUMBER_MAX: u64 = 2 * 1024 * 1024;
const MIN_EXPIRY: Duration = Duration::minutes(1);
const MAX_EXPIRY: Duration = Duration::days(366);
const TRACEPARENT_LEN: usize = 55;
const JOB_KIND_MAX_LEN: usize = 48;
const JOB_ERROR_MAX_LEN: usize = 64;
const LEASE_OWNER_MAX_LEN: usize = 64;
const DEDUPE_KEY_MAX_CHARS: usize = 128;
const CONFIDENCE_MAX: u8 = 100;
const LANG_CONFIDENCE_MIN: u8 = 50;

fn is_removed_from_titles(c: char) -> bool {
    matches!(c,
        '\u{0000}'..='\u{001F}'
        | '\u{007F}'..='\u{009F}'
        | '\u{061C}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}'
        | '\u{200E}'
        | '\u{200F}')
}

fn is_disallowed_in_text(c: char) -> bool {
    c != '\n' && c != '\r' && c != '\t' && is_removed_from_titles(c)
}

fn chars_between(value: &str, min: usize, max: usize) -> bool {
    let mut count = 0usize;
    for _ in value.chars() {
        count += 1;
        if count > max {
            return false;
        }
    }
    count >= min
}

pub(crate) fn text<'a>(
    value: &'a str,
    what: &'static str,
    min: usize,
    max: usize,
) -> Result<&'a str, InvalidValue> {
    let trimmed = value.trim();
    if chars_between(trimmed, min, max) && !trimmed.chars().any(is_disallowed_in_text) {
        Ok(trimmed)
    } else {
        Err(InvalidValue(what))
    }
}

pub(crate) fn line<'a>(
    value: &'a str,
    what: &'static str,
    min: usize,
    max: usize,
) -> Result<&'a str, InvalidValue> {
    let trimmed = text(value, what, min, max)?;
    if trimmed.contains(['\n', '\r', '\t']) {
        return Err(InvalidValue(what));
    }
    Ok(trimmed)
}

pub(crate) fn revision_message(value: &str) -> Result<&str, InvalidValue> {
    line(value, "message", 0, REVISION_MESSAGE_MAX_CHARS)
}

pub(crate) fn collection_title(value: &str) -> Result<&str, InvalidValue> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed != value {
        return Err(InvalidValue("title"));
    }
    title(value)?;
    Ok(value)
}

pub(crate) fn collection_description(value: &str) -> Result<&str, InvalidValue> {
    text(value, "description", 0, COLLECTION_DESCRIPTION_MAX_CHARS)
}

pub(crate) fn collection_note(value: &str) -> Result<&str, InvalidValue> {
    line(value, "note", 0, COLLECTION_NOTE_MAX_CHARS)
}

pub(crate) fn appeal_reason(value: &str) -> Result<&str, InvalidValue> {
    text(
        value,
        "reason",
        APPEAL_REASON_MIN_CHARS,
        APPEAL_REASON_MAX_CHARS,
    )
}

pub(crate) fn decision_note(value: &str, required: bool) -> Result<&str, InvalidValue> {
    text(
        value,
        "note",
        usize::from(required),
        DECISION_NOTE_MAX_CHARS,
    )
}

pub(crate) fn note_body(value: &str) -> Result<&str, InvalidValue> {
    text(value, "body", 1, NOTE_BODY_MAX_CHARS)
}

fn base64url(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn envelope_id(value: &str) -> Result<(), InvalidValue> {
    if value.len() == ENVELOPE_ID_CHARS && base64url(value) {
        Ok(())
    } else {
        Err(InvalidValue("envelope id"))
    }
}

pub(crate) fn comment_envelope(value: &str) -> Result<(), InvalidValue> {
    if (COMMENT_ENVELOPE_MIN_CHARS..=COMMENT_ENVELOPE_MAX_CHARS).contains(&value.len())
        && base64url(value)
    {
        Ok(())
    } else {
        Err(InvalidValue("envelope"))
    }
}

fn json_depth_ok(value: &Value, depth: usize) -> bool {
    match value {
        Value::Array(items) => {
            depth < E2E_OBJECT_MAX_DEPTH && items.iter().all(|item| json_depth_ok(item, depth + 1))
        }
        Value::Object(map) => {
            depth < E2E_OBJECT_MAX_DEPTH
                && map
                    .iter()
                    .all(|(key, item)| !key.contains('\0') && json_depth_ok(item, depth + 1))
        }
        Value::String(text) => !text.contains('\0'),
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
    }
}

pub(crate) fn e2e_object(value: &serde_json::Map<String, Value>) -> Result<(), InvalidValue> {
    let ok = value.keys().all(|key| !key.contains('\0'))
        && value.values().all(|item| json_depth_ok(item, 1))
        && serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= E2E_OBJECT_MAX_BYTES);
    if ok { Ok(()) } else { Err(InvalidValue("e2e")) }
}

pub(crate) fn revision_number(value: i32) -> Result<(), InvalidValue> {
    if (1..=REVISIONS_MAX).contains(&value) {
        Ok(())
    } else {
        Err(InvalidValue("revision"))
    }
}

pub(crate) fn expiry(
    expires_at: OffsetDateTime,
    now: OffsetDateTime,
    created_at: OffsetDateTime,
) -> Result<(), InvalidValue> {
    if expires_at < now + MIN_EXPIRY || expires_at > now + MAX_EXPIRY || expires_at <= created_at {
        Err(InvalidValue("expires_at"))
    } else {
        Ok(())
    }
}

pub(crate) const RANK_VERSION_MAX: i64 = 1 << 62;
const RULESET_MAX_LEN: usize = 10;

pub(crate) fn rank_version(value: i64) -> Result<(), InvalidValue> {
    if (1..=RANK_VERSION_MAX).contains(&value) {
        Ok(())
    } else {
        Err(InvalidValue("version"))
    }
}

pub(crate) fn ruleset(value: &str) -> Result<(), InvalidValue> {
    let mut parts = value.split('.');
    let shaped = |part: Option<&str>, min: usize, max: usize| {
        part.is_some_and(|p| {
            (min..=max).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let ok = value.len() <= RULESET_MAX_LEN
        && shaped(parts.next(), 4, 4)
        && shaped(parts.next(), 1, 2)
        && shaped(parts.next(), 1, 3)
        && parts.next().is_none();
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("ruleset"))
    }
}

pub(crate) fn bio(value: &str) -> Result<(), InvalidValue> {
    let ok = value == value.trim()
        && chars_between(value, 1, BIO_MAX_CHARS)
        && !value.contains('\r')
        && !value.chars().any(is_disallowed_in_text)
        && is_nfc(value);
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("content"))
    }
}

pub(crate) fn reason(value: &str) -> Result<&str, InvalidValue> {
    text(value, "reason", 1, REASON_MAX_CHARS)
}

pub(crate) fn note(value: &str) -> Result<Option<&str>, InvalidValue> {
    let note = text(value, "note", 0, REASON_MAX_CHARS)?;
    Ok((!note.is_empty()).then_some(note))
}

pub(crate) fn comment_body(value: &str) -> Result<&str, InvalidValue> {
    text(value, "body", 1, COMMENT_MAX_CHARS)
}

pub(crate) fn report_details(value: &str) -> Result<&str, InvalidValue> {
    text(value, "details", 0, REPORT_DETAILS_MAX_CHARS)
}

pub(crate) fn api_key_name(value: &str) -> Result<&str, InvalidValue> {
    let name = text(value, "name", 1, API_KEY_NAME_MAX_CHARS)?;
    if name.chars().any(char::is_control) {
        return Err(InvalidValue("name"));
    }
    Ok(name)
}

pub(crate) fn api_key_prefix(value: &str) -> Result<(), InvalidValue> {
    match value.strip_prefix("doxland_") {
        Some(rest) if rest.len() == 4 && rest.bytes().all(|b| b.is_ascii_alphanumeric()) => Ok(()),
        _ => Err(InvalidValue("prefix")),
    }
}

pub(crate) fn search_query(value: &str) -> Result<&str, InvalidValue> {
    if chars_between(value, 1, SEARCH_QUERY_MAX_CHARS)
        && !value.chars().any(char::is_control)
        && !value.trim().is_empty()
    {
        Ok(value)
    } else {
        Err(InvalidValue("search query"))
    }
}

pub(crate) fn staff(actor: &ModActor) -> Result<(), InvalidValue> {
    match actor.role {
        Role::Moderator | Role::Admin => Ok(()),
        Role::User => Err(InvalidValue("actor role")),
    }
}

pub(crate) fn admin(actor: &ModActor) -> Result<(), InvalidValue> {
    match actor.role {
        Role::Admin => Ok(()),
        Role::Moderator | Role::User => Err(InvalidValue("actor role")),
    }
}

pub(crate) fn syntax(value: &str) -> bool {
    (1..=SYNTAX_MAX_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(crate) fn title(value: &str) -> Result<(), InvalidValue> {
    if chars_between(value, 0, TITLE_MAX_CHARS)
        && !value.chars().any(is_removed_from_titles)
        && is_nfc(value)
    {
        Ok(())
    } else {
        Err(InvalidValue("title"))
    }
}

pub(crate) fn content(value: &str) -> Result<(), InvalidValue> {
    if value.is_empty() || value.len() > CONTENT_MAX_BYTES || value.as_bytes().contains(&0) {
        Err(InvalidValue("content"))
    } else {
        Ok(())
    }
}

pub(crate) fn searchable(paste: &NewPaste) -> bool {
    derived_searchable(
        paste.visibility,
        paste.encrypted,
        paste.burn_after_read || paste.max_views.is_some(),
    )
}

pub(crate) fn derived_searchable(visibility: Visibility, encrypted: bool, ephemeral: bool) -> bool {
    visibility == Visibility::Public && !encrypted && !ephemeral
}

fn marker_line(count: u32, line: Option<u32>, lines: u32) -> bool {
    match line {
        None => count == 0,
        Some(line) => count > 0 && (1..=lines).contains(&line),
    }
}

pub(crate) fn intel(row: &IntelRow) -> Result<(), InvalidValue> {
    let seen = &row.observations;
    let lines = row.stats.lines;
    let ok = row.engine >= 1
        && row.confidence <= CONFIDENCE_MAX
        && row.lang_confidence <= CONFIDENCE_MAX
        && (row.lang_confidence >= LANG_CONFIDENCE_MIN || row.lang == Lang::Und)
        && syntax(&row.code_lang)
        && marker_line(seen.invisible, seen.invisible_line, lines)
        && marker_line(seen.bidi, seen.bidi_line, lines)
        && marker_line(seen.controls, seen.controls_line, lines);
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("intel"))
    }
}

pub(crate) fn display(
    display: Display,
    syntax: &str,
    syntax_detected: bool,
    encrypted: bool,
) -> Result<(), InvalidValue> {
    let fits = match display {
        Display::Auto => syntax == "text" || syntax_detected,
        Display::Text => !encrypted && syntax == "text" && !syntax_detected,
        Display::Code => !encrypted,
    };
    if fits {
        Ok(())
    } else {
        Err(InvalidValue("display"))
    }
}

pub(crate) fn photographed(photos: &crate::media::PhotoInput) -> bool {
    !photos.items.is_empty()
}

pub(crate) fn new_paste(paste: &NewPaste, now: OffsetDateTime) -> Result<(), InvalidValue> {
    title(&paste.title)?;
    if !(paste.content.is_empty() && paste.photos.as_ref().is_some_and(photographed)) {
        content(&paste.content)?;
    }
    let members_only = paste
        .crew
        .as_ref()
        .is_some_and(|bound| bound.mode == crate::crews::PasteMode::Members);
    if (paste.visibility == Visibility::Crew) != members_only {
        return Err(InvalidValue("visibility"));
    }
    if !syntax(&paste.syntax) || (paste.encrypted && paste.syntax != "text") {
        return Err(InvalidValue("syntax"));
    }
    if paste.syntax_detected && paste.encrypted {
        return Err(InvalidValue("syntax"));
    }
    display(
        paste.display,
        &paste.syntax,
        paste.syntax_detected,
        paste.encrypted,
    )?;
    match &paste.intel {
        Some(_) if paste.encrypted => return Err(InvalidValue("intel")),
        Some(row) => intel(row)?,
        None if paste.search_config != SearchConfig::Simple => {
            return Err(InvalidValue("search_config"));
        }
        None => {}
    }
    if (paste.burn_after_read || paste.max_views.is_some()) && paste.comments_enabled {
        return Err(InvalidValue("comments_enabled"));
    }
    if let Some(max_views) = paste.max_views
        && (paste.burn_after_read || !(1..=MAX_VIEWS_LIMIT).contains(&max_views))
    {
        return Err(InvalidValue("max_views"));
    }
    match (&paste.e2e, paste.encrypted) {
        (Some(object), true) => e2e_object(object)?,
        (Some(_), false) => return Err(InvalidValue("e2e")),
        (None, _) => {}
    }
    if let Some(fork) = &paste.forked_from {
        revision_number(fork.revision)?;
        if fork.paste_id == paste.id {
            return Err(InvalidValue("forked_from"));
        }
    }
    if paste.visibility == Visibility::Private && paste.owner.is_none() {
        return Err(InvalidValue("visibility"));
    }
    if paste.owner.is_some() && paste.delete_token_hash.is_some() {
        return Err(InvalidValue("delete token"));
    }
    if let Some(expires_at) = paste.expires_at
        && (expires_at < now + MIN_EXPIRY || expires_at > now + MAX_EXPIRY)
    {
        return Err(InvalidValue("expires_at"));
    }
    if paste.searchable && !searchable(paste) {
        return Err(InvalidValue("searchable"));
    }
    Ok(())
}

fn lower_hex(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn traceparent(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == TRACEPARENT_LEN
        && bytes.starts_with(b"00-")
        && bytes[35] == b'-'
        && bytes[52] == b'-'
        && lower_hex(&bytes[3..35])
        && lower_hex(&bytes[36..52])
        && lower_hex(&bytes[53..55])
        && bytes[3..35].iter().any(|b| *b != b'0')
        && bytes[36..52].iter().any(|b| *b != b'0')
}

pub(crate) fn job_kind(value: &str) -> Result<(), InvalidValue> {
    let bytes = value.as_bytes();
    let ok = (2..=JOB_KIND_MAX_LEN).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("job kind"))
    }
}

pub(crate) fn job_error_code(value: &str) -> Result<(), InvalidValue> {
    let bytes = value.as_bytes();
    let ok = (1..=JOB_ERROR_MAX_LEN).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_');
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("job error code"))
    }
}

pub(crate) fn lease_owner(value: &str) -> Result<(), InvalidValue> {
    let ok = (1..=LEASE_OWNER_MAX_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("lease owner"))
    }
}

pub(crate) fn dedupe_key(value: &str) -> Result<(), InvalidValue> {
    if chars_between(value, 1, DEDUPE_KEY_MAX_CHARS) && !value.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(InvalidValue("dedupe key"))
    }
}

pub(crate) fn idempotency_scope(value: &str) -> Result<(), InvalidValue> {
    let ok = match value.split_once(':') {
        Some(("k" | "u", id)) => {
            id.len() == 36
                && id
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
        }
        Some(("ip", hash)) => hash.len() == 32 && lower_hex(hash.as_bytes()),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("idempotency scope"))
    }
}

pub(crate) fn line_count(content: &str) -> Result<i32, InvalidValue> {
    let newlines = content.bytes().filter(|&b| b == b'\n').count();
    let lines = newlines + usize::from(!content.ends_with('\n'));
    i32::try_from(lines).map_err(|_| InvalidValue("content"))
}

pub(crate) fn detector(value: &str) -> Result<(), InvalidValue> {
    let ok = !value.is_empty()
        && value.len() <= DETECTOR_MAX_LEN
        && value.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        });
    if ok {
        Ok(())
    } else {
        Err(InvalidValue("detector"))
    }
}

pub(crate) fn summary(value: &str) -> Result<(), InvalidValue> {
    if chars_between(value, 1, SUMMARY_MAX_CHARS)
        && !value.trim().is_empty()
        && !value.chars().any(is_removed_from_titles)
    {
        Ok(())
    } else {
        Err(InvalidValue("summary"))
    }
}

fn evidence_text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        chars_between(s, 0, EVIDENCE_TEXT_MAX_CHARS) && !s.chars().any(is_removed_from_titles)
    })
}

fn evidence_number(value: &Value) -> bool {
    value
        .as_u64()
        .is_some_and(|n| (1..=EVIDENCE_NUMBER_MAX).contains(&n))
}

pub(crate) fn evidence(value: &Value) -> Result<(), InvalidValue> {
    let invalid = InvalidValue("evidence");
    let items = value.as_array().ok_or(invalid)?;
    if items.len() > EVIDENCE_MAX_ITEMS {
        return Err(invalid);
    }
    for item in items {
        let object = item.as_object().ok_or(invalid)?;
        if object.len() != 2 {
            return Err(invalid);
        }
        let ok = match (object.get("line"), object.get("excerpt")) {
            (Some(line), Some(excerpt)) => evidence_number(line) && evidence_text(excerpt),
            _ => match (object.get("count"), object.get("sample")) {
                (Some(count), Some(sample)) => evidence_number(count) && evidence_text(sample),
                _ => false,
            },
        };
        if !ok {
            return Err(invalid);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_limit_is_exact() {
        let at = |n: usize| "a".repeat(n);
        assert!(chars_between("", 0, 0));
        assert!(!chars_between("a", 0, 0));
        assert!(chars_between("şş", 2, 2));
        assert!(!chars_between("şş", 3, 4));
        assert!(search_query(&at(SEARCH_QUERY_MAX_CHARS)).is_ok());
        assert!(search_query(&at(SEARCH_QUERY_MAX_CHARS + 1)).is_err());
        assert!(search_query("   ").is_err());
        assert!(syntax(&at(SYNTAX_MAX_LEN)));
        assert!(!syntax(&at(SYNTAX_MAX_LEN + 1)));
        assert!(!syntax(""));
        assert!(summary(&at(SUMMARY_MAX_CHARS)).is_ok());
        assert!(summary(&at(SUMMARY_MAX_CHARS + 1)).is_err());
        assert!(dedupe_key(&at(DEDUPE_KEY_MAX_CHARS)).is_ok());
        assert!(dedupe_key(&at(DEDUPE_KEY_MAX_CHARS + 1)).is_err());
        assert!(lease_owner(&at(LEASE_OWNER_MAX_LEN)).is_ok());
        assert!(lease_owner(&at(LEASE_OWNER_MAX_LEN + 1)).is_err());
        assert!(job_kind(&at(JOB_KIND_MAX_LEN)).is_ok());
        assert!(job_kind(&at(JOB_KIND_MAX_LEN + 1)).is_err());
        assert!(job_kind("a").is_err());
        assert!(job_error_code(&at(JOB_ERROR_MAX_LEN)).is_ok());
        assert!(job_error_code(&at(JOB_ERROR_MAX_LEN + 1)).is_err());
        assert!(job_error_code("").is_err());
        assert!(detector(&at(DETECTOR_MAX_LEN)).is_ok());
        assert!(detector(&at(DETECTOR_MAX_LEN + 1)).is_err());
        assert!(detector("a..b").is_err());
        assert!(envelope_id(&at(ENVELOPE_ID_CHARS)).is_ok());
        assert!(envelope_id(&at(ENVELOPE_ID_CHARS - 1)).is_err());
        assert!(envelope_id(&at(ENVELOPE_ID_CHARS + 1)).is_err());
        assert!(envelope_id(&format!("{}+", at(ENVELOPE_ID_CHARS - 1))).is_err());
        assert!(comment_envelope(&at(COMMENT_ENVELOPE_MIN_CHARS)).is_ok());
        assert!(comment_envelope(&at(COMMENT_ENVELOPE_MAX_CHARS)).is_ok());
        assert!(comment_envelope(&at(COMMENT_ENVELOPE_MIN_CHARS - 1)).is_err());
        assert!(comment_envelope(&at(COMMENT_ENVELOPE_MAX_CHARS + 1)).is_err());
        assert!(api_key_prefix("doxland_ab12").is_ok());
        assert!(api_key_prefix("doxland_ab1").is_err());
        assert!(api_key_prefix("doxland_ab123").is_err());
        assert!(api_key_prefix("doxland_ab-2").is_err());
        assert!(api_key_name(&at(API_KEY_NAME_MAX_CHARS)).is_ok());
        assert!(api_key_name(&at(API_KEY_NAME_MAX_CHARS + 1)).is_err());
        assert!(bio(&at(BIO_MAX_CHARS)).is_ok());
        assert!(bio(&at(BIO_MAX_CHARS + 1)).is_err());
        assert!(bio(" a").is_err());
        assert!(content(&at(CONTENT_MAX_BYTES)).is_ok());
        assert!(content(&at(CONTENT_MAX_BYTES + 1)).is_err());
        assert!(content("a\0b").is_err());
        assert!(title(&at(TITLE_MAX_CHARS)).is_ok());
        assert!(title(&at(TITLE_MAX_CHARS + 1)).is_err());
        assert!(comment_body(&at(COMMENT_MAX_CHARS)).is_ok());
        assert!(comment_body(&at(COMMENT_MAX_CHARS + 1)).is_err());
        assert!(report_details(&at(REPORT_DETAILS_MAX_CHARS)).is_ok());
        assert!(report_details(&at(REPORT_DETAILS_MAX_CHARS + 1)).is_err());
        assert!(note_body(&at(NOTE_BODY_MAX_CHARS)).is_ok());
        assert!(note_body(&at(NOTE_BODY_MAX_CHARS + 1)).is_err());
        assert!(note_body("").is_err());
        assert_eq!(note("  ").unwrap(), None);
        assert!(note(&at(REASON_MAX_CHARS + 1)).is_err());
        assert!(decision_note("", true).is_err());
        assert!(decision_note("", false).is_ok());
        assert!(collection_title(" a").is_err());
        assert!(collection_description(&at(COLLECTION_DESCRIPTION_MAX_CHARS + 1)).is_err());
        assert!(collection_note(&at(COLLECTION_NOTE_MAX_CHARS)).is_ok());
        assert!(collection_note(&at(COLLECTION_NOTE_MAX_CHARS + 1)).is_err());
        assert!(revision_message(&at(REVISION_MESSAGE_MAX_CHARS)).is_ok());
        assert!(revision_message(&at(REVISION_MESSAGE_MAX_CHARS + 1)).is_err());
        assert!(evidence_text(&json!(at(EVIDENCE_TEXT_MAX_CHARS))));
        assert!(!evidence_text(&json!(at(EVIDENCE_TEXT_MAX_CHARS + 1))));
        assert!(!evidence_text(&json!(5)));
        assert!(lower_hex(b"09af"));
        assert!(!lower_hex(b"09aF"));
        assert!(base64url("Az09-_"));
        assert!(!base64url("a+b"));
        assert_eq!(line_count("a\nb").unwrap(), 2);
        assert_eq!(line_count("a\n").unwrap(), 1);
        assert!(derived_searchable(Visibility::Public, false, false));
        assert!(!derived_searchable(Visibility::Public, true, false));
        assert!(!derived_searchable(Visibility::Public, false, true));
        assert!(!derived_searchable(Visibility::Unlisted, false, false));
    }

    #[test]
    fn titles_reject_controls_bidi_and_length() {
        assert!(title("hello world").is_ok());
        assert!(title("").is_ok());
        assert!(title(&"é".repeat(120)).is_ok());
        assert!(title(&"é".repeat(121)).is_err());
        for bad in [
            "a\u{0}b",
            "a\u{1b}b",
            "a\u{85}b",
            "a\u{202E}b",
            "a\u{2066}b",
            "a\u{200F}b",
            "a\u{061C}b",
            "e\u{301}",
        ] {
            assert!(title(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn text_trims_and_limits() {
        assert_eq!(reason("  spam  ").unwrap(), "spam");
        assert!(reason("   ").is_err());
        assert!(reason(&"x".repeat(501)).is_err());
        assert!(reason("a\u{0}").is_err());
        assert!(reason("line\nbreak").is_ok());
        assert_eq!(note("  ").unwrap(), None);
        assert!(comment_body(&"y".repeat(2000)).is_ok());
        assert!(comment_body(&"y".repeat(2001)).is_err());
        assert!(report_details("").is_ok());
        assert!(api_key_name("laptop").is_ok());
        assert!(api_key_name("lap\ttop").is_err());
        assert!(api_key_prefix("doxland_Ab12").is_ok());
        assert!(api_key_prefix("doxland_Ab1").is_err());
        assert!(api_key_prefix("lend_Ab12").is_err());
        assert!(search_query("ab").is_ok());
        assert!(search_query("").is_err());
        assert!(search_query(&"q".repeat(101)).is_err());
        assert!(search_query("a\u{7}").is_err());
    }

    #[test]
    fn detectors_and_evidence() {
        assert!(detector("secrets.aws_key").is_ok());
        assert!(detector("core.blocklist").is_ok());
        for bad in ["", ".a", "a.", "a..b", "A", "a-b", &"a".repeat(65)] {
            assert!(detector(bad).is_err(), "{bad}");
        }
        assert!(evidence(&json!([])).is_ok());
        assert!(
            evidence(&json!([{"line": 3, "excerpt": "AKIA****"}, {"count": 4, "sample": "x"}]))
                .is_ok()
        );
        for bad in [
            json!({}),
            json!([{"line": 0, "excerpt": "x"}]),
            json!([{"line": 1.5, "excerpt": "x"}]),
            json!([{"line": 1, "excerpt": "x", "extra": 1}]),
            json!([{"line": 1, "sample": "x"}]),
            json!([{"line": 1, "excerpt": "x".repeat(121)}]),
            json!([{"line": 1, "excerpt": "a\u{0}"}]),
            json!([1]),
            Value::Array(vec![json!({"line": 1, "excerpt": "x"}); 21]),
        ] {
            assert!(evidence(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn traceparents_follow_w3c_level_one() {
        let good = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        assert!(traceparent(good));
        for bad in [
            "",
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-1",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-",
            "00_4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e473g-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0\u{e9}",
        ] {
            assert!(!traceparent(bad), "{bad}");
        }
    }

    #[test]
    fn job_names_codes_owners_and_keys() {
        for good in ["views.flush", "outbox.relay", "a1", "mail_send.v2"] {
            assert!(job_kind(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "a",
            "Views",
            "1views",
            ".a",
            "a-b",
            "a b",
            &"a".repeat(49),
        ] {
            assert!(job_kind(bad).is_err(), "{bad}");
        }
        assert!(job_kind(&"a".repeat(48)).is_ok());
        for good in ["timeout", "lease_expired", "e", &"e".repeat(64)] {
            assert!(job_error_code(good).is_ok(), "{good}");
        }
        for bad in ["", "Timeout", "_x", "x.y", "x y", &"e".repeat(65)] {
            assert!(job_error_code(bad).is_err(), "{bad}");
        }
        assert!(lease_owner("core-1.example:4242:0a1b2c3d").is_ok());
        for bad in ["", "a b", "a/b", "ü", &"o".repeat(65)] {
            assert!(lease_owner(bad).is_err(), "{bad}");
        }
        assert!(dedupe_key("views.flush").is_ok());
        assert!(dedupe_key(&"é".repeat(128)).is_ok());
        assert!(dedupe_key(&"é".repeat(129)).is_err());
        assert!(dedupe_key("").is_err());
        assert!(dedupe_key("a\u{0}").is_err());
    }

    #[test]
    fn idempotency_scopes_match_the_table_check() {
        for good in [
            "k:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
            "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
            "ip:0123456789abcdef0123456789abcdef",
        ] {
            assert!(idempotency_scope(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "k:",
            "x:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
            "k:0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B",
            "ip:0123456789abcdef0123456789abcde",
            "ip:0123456789ABCDEF0123456789ABCDEF",
            "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5bb",
            "ip:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
        ] {
            assert!(idempotency_scope(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn round_three_fields_follow_their_ddl_limits() {
        assert_eq!(revision_message("  fix it  ").unwrap(), "fix it");
        assert!(revision_message("two\nlines").is_err());
        assert!(revision_message("tab\there").is_err());
        assert!(revision_message(&"m".repeat(201)).is_err());
        assert!(collection_title("links").is_ok());
        for bad in [
            "",
            " links",
            "links ",
            "a\u{202E}b",
            "e\u{301}",
            &"t".repeat(121),
        ] {
            assert!(collection_title(bad).is_err(), "{bad:?}");
        }
        assert_eq!(collection_description(" a\nb ").unwrap(), "a\nb");
        assert!(collection_description(&"d".repeat(1001)).is_err());
        assert!(collection_note("one\nline").is_err());
        assert!(appeal_reason("too short").is_err());
        assert!(appeal_reason("long enough\nreason").is_ok());
        assert!(decision_note("", true).is_err());
        assert!(decision_note("", false).is_ok());
        assert!(note_body(&"n".repeat(2001)).is_err());
        assert!(envelope_id(&"A".repeat(43)).is_ok());
        assert!(envelope_id(&"A".repeat(42)).is_err());
        assert!(envelope_id(&format!("{}=", "A".repeat(42))).is_err());
        assert!(comment_envelope(&"Q".repeat(491)).is_ok());
        assert!(comment_envelope(&"Q".repeat(490)).is_err());
        assert!(comment_envelope(&"Q".repeat(11_073)).is_err());
        assert!(revision_number(0).is_err() && revision_number(101).is_err());
    }

    #[test]
    fn e2e_objects_are_small_shallow_objects() {
        let ok = json!({"v": 2, "id": "A".repeat(43), "mode": "key"});
        assert!(e2e_object(ok.as_object().unwrap()).is_ok());
        let deepest = json!({"a": {"b": {"c": [1]}}});
        assert!(e2e_object(deepest.as_object().unwrap()).is_ok());
        let deep = json!({"a": {"b": {"c": {"d": {"e": 1}}}}});
        assert!(e2e_object(deep.as_object().unwrap()).is_err());
        let nested_key = json!({"a": {"b\u{0}": 1}});
        assert!(e2e_object(nested_key.as_object().unwrap()).is_err());
        let big = json!({"pad": "x".repeat(4100)});
        assert!(e2e_object(big.as_object().unwrap()).is_err());
        let nul = json!({"id": "a\u{0}b"});
        assert!(e2e_object(nul.as_object().unwrap()).is_err());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        #[test]
        fn accepted_free_text_always_fits_the_columns(input in "\\PC{0,300}|[ \\t\\n\\r\\u{202e}a-z]{0,40}") {
            for (accepted, max, single) in [
                (revision_message(&input).ok(), 200, true),
                (collection_note(&input).ok(), 200, true),
                (collection_description(&input).ok(), 1000, false),
                (note_body(&input).ok(), 2000, false),
            ] {
                if let Some(value) = accepted {
                    proptest::prop_assert!(value.chars().count() <= max);
                    proptest::prop_assert_eq!(value.trim(), value);
                    proptest::prop_assert!(!value.chars().any(is_disallowed_in_text));
                    proptest::prop_assert!(!single || !value.contains(['\n', '\r', '\t']));
                }
            }
        }
    }

    #[test]
    fn line_counts() {
        assert_eq!(line_count("a").unwrap(), 1);
        assert_eq!(line_count("a\n").unwrap(), 1);
        assert_eq!(line_count("a\nb").unwrap(), 2);
        assert_eq!(line_count("\n\n").unwrap(), 2);
    }
}
