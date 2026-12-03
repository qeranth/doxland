use doxland_store::{
    AnnounceFacts, BlobHash, FACTS_MAX, FEED_LIMIT_MAX, FactsPaste, FeedPage, FeedSubject, IpHash,
    NewRestriction, NewVerdict, Page, PasteId, PhotoFacts, RECENT_WINDOW, RecentPaste, Restriction,
    ScanFamily, StoreError, UserId, VERDICT_FINDINGS_MAX, VerdictOutcome,
};
use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::crypto::sha256;
use crate::error::{ApiError, FieldErrors};
use crate::json::{Obj, Problems};
use crate::principal::Ctx;
use crate::ranks;
use crate::service::moderation::{actor, future_time, reason_body, text_field};
use crate::service::{QueryParams, next_cursor, now, page_request, traced};
use crate::state::AppState;
use crate::timefmt::{self, ser, ser_opt};
use crate::validate::lowercase_uuid;

const NETWORK_TAG_CONTEXT: &[u8] = b"doxland-channel-v1|";
const NETWORK_TAG_HEX: usize = 16;
const SEQ_MAX_DIGITS: usize = 19;
const RULESET_MAX_LEN: usize = 10;

pub fn network_tag(created_at: OffsetDateTime, ip: &IpHash) -> String {
    let day = created_at.to_offset(time::UtcOffset::UTC);
    let date = format!(
        "{:04}{:02}{:02}",
        day.year(),
        u8::from(day.month()),
        day.day()
    );
    let mut input = Vec::with_capacity(NETWORK_TAG_CONTEXT.len() + 41);
    input.extend_from_slice(NETWORK_TAG_CONTEXT);
    input.extend_from_slice(date.as_bytes());
    input.push(b'|');
    input.extend_from_slice(ip.to_hex().as_bytes());
    let mut tag = hex::encode(sha256(&input));
    tag.truncate(NETWORK_TAG_HEX);
    tag
}

fn sequence(raw: &str) -> Option<i64> {
    let canonical = !raw.is_empty()
        && raw.len() <= SEQ_MAX_DIGITS
        && raw.bytes().all(|b| b.is_ascii_digit())
        && (raw == "0" || !raw.starts_with('0'));
    canonical.then(|| raw.parse::<i64>().ok()).flatten()
}

fn feed_limit(raw: Option<String>) -> Result<u32, ApiError> {
    let Some(raw) = raw else {
        return Ok(FEED_LIMIT_MAX);
    };
    sequence(&raw)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1..=FEED_LIMIT_MAX).contains(n))
        .ok_or_else(ApiError::bad_request)
}

#[derive(Debug, Serialize)]
pub struct FeedItemOut<'a> {
    seq: i64,
    paste_id: Option<&'a str>,
    user_id: Option<Uuid>,
    cause: &'static str,
    #[serde(serialize_with = "ser")]
    at: OffsetDateTime,
}

#[derive(Debug, Serialize)]
pub struct FeedOut<'a> {
    items: Vec<FeedItemOut<'a>>,
    tail: i64,
    gap: bool,
}

impl<'a> FeedOut<'a> {
    pub fn new(page: &'a FeedPage) -> FeedOut<'a> {
        FeedOut {
            items: page
                .items
                .iter()
                .map(|item| {
                    let (paste_id, user_id) = match &item.subject {
                        FeedSubject::Paste(id) => (Some(id.as_str()), None),
                        FeedSubject::User(user) => (None, Some(user.0)),
                    };
                    FeedItemOut {
                        seq: item.seq,
                        paste_id,
                        user_id,
                        cause: item.cause.as_str(),
                        at: item.at,
                    }
                })
                .collect(),
            tail: page.tail,
            gap: page.gap,
        }
    }
}

pub async fn feed(st: &AppState, mut query: QueryParams) -> Result<FeedPage, ApiError> {
    let after = query
        .take("after")
        .as_deref()
        .and_then(sequence)
        .ok_or_else(ApiError::bad_request)?;
    let limit = feed_limit(query.take("limit"))?;
    query.finish()?;
    Ok(traced(st).channel_feed(after, limit).await?)
}

fn paste_ids(raw: Option<Vec<Value>>, max: usize, problems: &mut Problems) -> Option<Vec<PasteId>> {
    let items = raw?;
    if items.len() > max {
        problems.add("paste_ids", "too_many");
        return None;
    }
    let mut ids: Vec<PasteId> = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str().and_then(|text| PasteId::parse(text).ok()) else {
            problems.add("paste_ids", "invalid");
            return None;
        };
        if ids.contains(&id) {
            problems.add("paste_ids", "duplicate");
            return None;
        }
        ids.push(id);
    }
    Some(ids)
}

pub fn parse_paste_ids(body: &[u8], min: usize, max: usize) -> Result<Vec<PasteId>, ApiError> {
    let mut obj = Obj::parse(body)?;
    let raw = obj.array("paste_ids");
    let mut problems = obj.finish();
    let ids = paste_ids(raw, max, &mut problems);
    if ids.as_ref().is_some_and(|ids| ids.len() < min) {
        problems.add("paste_ids", "required");
    }
    problems.check()?;
    ids.ok_or_else(|| ApiError::validation(FieldErrors::new()))
}

#[derive(Debug, Serialize)]
pub struct AuthorOut<'a> {
    user_id: Uuid,
    username: &'a str,
    rank: Option<&'static str>,
    banned: bool,
    restricted: bool,
}

#[derive(Debug, Serialize)]
pub struct FactsOut<'a> {
    paste_id: &'a str,
    exists: bool,
    status: Option<&'static str>,
    visibility: Option<&'static str>,
    encrypted: Option<bool>,
    has_password: Option<bool>,
    burn_after_read: Option<bool>,
    max_views: Option<i32>,
    purpose: Option<&'static str>,
    #[serde(serialize_with = "ser_opt")]
    created_at: Option<OffsetDateTime>,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    revision: Option<i32>,
    title: Option<&'a str>,
    kind: Option<&'static str>,
    lang: Option<&'static str>,
    line_count: Option<i32>,
    size_bytes: Option<i32>,
    author: Option<AuthorOut<'a>>,
    network_tag: Option<String>,
    verdict: Option<&'static str>,
    blocking_flags: Option<Vec<&'static str>>,
    open_reports: Option<i64>,
    severe_reports: Option<i64>,
    suppressed: Option<bool>,
    photos: Option<i16>,
    photos_held: Option<i16>,
}

impl<'a> FactsOut<'a> {
    pub fn new(facts: &'a AnnounceFacts) -> FactsOut<'a> {
        match &facts.paste {
            None => FactsOut::missing(facts.paste_id.as_str()),
            Some(paste) => FactsOut::found(facts.paste_id.as_str(), paste, facts.photos),
        }
    }

    fn missing(paste_id: &'a str) -> FactsOut<'a> {
        FactsOut {
            paste_id,
            exists: false,
            status: None,
            visibility: None,
            encrypted: None,
            has_password: None,
            burn_after_read: None,
            max_views: None,
            purpose: None,
            created_at: None,
            expires_at: None,
            revision: None,
            title: None,
            kind: None,
            lang: None,
            line_count: None,
            size_bytes: None,
            author: None,
            network_tag: None,
            verdict: None,
            blocking_flags: None,
            open_reports: None,
            severe_reports: None,
            suppressed: None,
            photos: None,
            photos_held: None,
        }
    }

    fn found(paste_id: &'a str, paste: &'a FactsPaste, photos: PhotoFacts) -> FactsOut<'a> {
        FactsOut {
            paste_id,
            exists: true,
            status: Some(paste.status.as_str()),
            visibility: Some(paste.visibility.as_str()),
            encrypted: Some(paste.encrypted),
            has_password: Some(false),
            burn_after_read: Some(paste.burn_after_read),
            max_views: paste.max_views,
            purpose: paste.purpose.map(doxland_store::Purpose::as_str),
            created_at: Some(paste.created_at),
            expires_at: paste.expires_at,
            revision: Some(paste.revision),
            title: Some(&paste.title),
            kind: paste.kind.map(doxland_store::Kind::as_str),
            lang: paste.lang.map(doxland_store::Lang::as_str),
            line_count: paste.line_count,
            size_bytes: paste.size_bytes,
            author: paste.author.as_ref().map(|author| AuthorOut {
                user_id: author.user_id.0,
                username: author.username.as_str(),
                rank: ranks::shown(author.rank),
                banned: author.banned,
                restricted: author.restricted,
            }),
            network_tag: paste
                .creator_ip_hash
                .as_ref()
                .map(|ip| network_tag(paste.created_at, ip)),
            verdict: Some(paste.verdict.as_str()),
            blocking_flags: Some(
                paste
                    .blocking_flags
                    .iter()
                    .map(|flag| flag.as_str())
                    .collect(),
            ),
            open_reports: Some(paste.open_reports),
            severe_reports: Some(paste.severe_reports),
            suppressed: Some(paste.suppressed),
            photos: Some(photos.public),
            photos_held: Some(photos.held),
        }
    }
}

pub async fn facts(st: &AppState, body: &[u8]) -> Result<Vec<AnnounceFacts>, ApiError> {
    let ids = parse_paste_ids(body, 1, FACTS_MAX)?;
    Ok(traced(st).channel_facts(&ids).await?)
}

pub fn recent_purpose(since: OffsetDateTime) -> String {
    format!("channel_recent:{}", timefmt::micros(since))
}

pub async fn recent(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<RecentPaste>, Option<String>), ApiError> {
    let since = query
        .take("since")
        .as_deref()
        .and_then(timefmt::parse)
        .ok_or_else(ApiError::bad_request)?;
    let at = now();
    if since < at - RECENT_WINDOW || since > at {
        return Err(ApiError::bad_request());
    }
    let purpose = recent_purpose(since);
    let page = page_request(st, &mut query, &purpose, crate::service::PAGE_LIMIT_MAX)?;
    query.finish()?;
    let found = match traced(st).channel_recent(since, &page).await {
        Err(StoreError::Invalid(_)) => return Err(ApiError::bad_request()),
        other => other?,
    };
    let next = next_cursor(st, &purpose, found.next.as_ref())?;
    Ok((found, next))
}

fn ruleset(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split('.').collect();
    let digits = |part: &str, min: usize, max: usize| {
        (min..=max).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    };
    raw.len() <= RULESET_MAX_LEN
        && parts.len() == 3
        && digits(parts[0], 4, 4)
        && digits(parts[1], 1, 2)
        && digits(parts[2], 1, 3)
}

fn families(raw: Option<Vec<Value>>, problems: &mut Problems) -> Option<Vec<ScanFamily>> {
    let items = raw?;
    let mut out: Vec<ScanFamily> = Vec::with_capacity(items.len());
    for item in items {
        match item.as_str().map(ScanFamily::parse) {
            Some(Ok(family)) if !out.contains(&family) => out.push(family),
            _ => {
                problems.add("families", "invalid");
                return None;
            }
        }
    }
    Some(out)
}

fn tag_hex(raw: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    let lower = raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (lower && hex::decode_to_slice(raw, &mut out).is_ok()).then_some(out)
}

pub fn parse_verdict(body: &[u8]) -> Result<NewVerdict, ApiError> {
    let mut obj = Obj::parse(body)?;
    let paste_id = obj.string("paste_id");
    let revision = obj.integer("revision");
    let blob_hash = obj.string("blob_hash");
    let title_tag = obj.string("title_tag");
    let ruleset_raw = obj.string("ruleset");
    let outcome = obj.string("outcome");
    let findings = obj.integer("findings");
    let family_list = obj.array("families");
    let mut problems = obj.finish();
    let paste_id = problems.parse(paste_id, "paste_id", "invalid", |s| PasteId::parse(s).ok());
    let revision = revision.and_then(|n| {
        let parsed = crate::service::create::parse_revision_number(n);
        if parsed.is_none() {
            problems.add("revision", "invalid");
        }
        parsed
    });
    let blob_hash = problems.parse(blob_hash, "blob_hash", "invalid", |s| {
        BlobHash::from_hex(s).ok()
    });
    let title_tag = problems.parse(title_tag, "title_tag", "invalid", tag_hex);
    let ruleset_text = problems.parse(ruleset_raw, "ruleset", "invalid", |s| {
        ruleset(s).then(|| s.to_owned())
    });
    let outcome = problems.parse(outcome, "outcome", "invalid", |s| {
        VerdictOutcome::parse(s).ok()
    });
    let findings = findings.and_then(|n| {
        let parsed = i16::try_from(n)
            .ok()
            .filter(|n| (0..=VERDICT_FINDINGS_MAX).contains(n));
        if parsed.is_none() {
            problems.add("findings", "invalid");
        }
        parsed
    });
    let families = families(family_list, &mut problems);
    if let (Some(outcome), Some(findings), Some(families)) = (outcome, findings, &families)
        && !outcome.consistent(findings, families)
    {
        problems.add("outcome", "inconsistent");
    }
    problems.check()?;
    match (
        paste_id,
        revision,
        blob_hash,
        title_tag,
        ruleset_text,
        outcome,
        findings,
        families,
    ) {
        (
            Some(paste_id),
            Some(revision),
            Some(blob_hash),
            Some(title_tag),
            Some(ruleset),
            Some(outcome),
            Some(findings),
            Some(families),
        ) => Ok(NewVerdict {
            paste_id,
            revision,
            blob_hash,
            title_tag,
            ruleset,
            outcome,
            findings,
            families,
        }),
        _ => Err(ApiError::validation(FieldErrors::new())),
    }
}

pub async fn record_verdict(st: &AppState, body: &[u8]) -> Result<(), ApiError> {
    let verdict = parse_verdict(body)?;
    match traced(st).record_verdict(&verdict).await {
        Ok(_) => Ok(()),
        Err(StoreError::Conflict("stale_blob")) => {
            tracing::info!(
                code = "verdict_stale",
                "a verdict named content that is no longer live"
            );
            Err(ApiError::conflict("stale_blob"))
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn suppress(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
    on: bool,
) -> Result<(), ApiError> {
    let actor = actor(ctx)?;
    let reason = reason_body(body)?;
    let store = traced(st);
    if on {
        store.suppress_channel(id, &actor, &reason).await?;
    } else {
        store.unsuppress_channel(id, &actor, &reason).await?;
    }
    Ok(())
}

pub async fn restrictions(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<Restriction>, Option<String>), ApiError> {
    actor(ctx)?;
    let page = page_request(st, &mut query, "channel_restrictions", 50)?;
    query.finish()?;
    let found = traced(st).channel_restrictions(&page).await?;
    let next = next_cursor(st, "channel_restrictions", found.next.as_ref())?;
    Ok((found, next))
}

pub async fn restriction_of(
    st: &AppState,
    ctx: &Ctx,
    user: UserId,
) -> Result<Option<Restriction>, ApiError> {
    actor(ctx)?;
    Ok(traced(st).channel_restriction_of(user).await?)
}

pub async fn restrict(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Restriction, ApiError> {
    let actor = actor(ctx)?;
    let mut obj = Obj::parse(body)?;
    let user = obj.string("user_id");
    let reason = text_field(&mut obj, "reason", 1);
    let expires_at = future_time(&mut obj, "expires_at");
    let mut problems = obj.finish();
    let user = problems.parse(user, "user_id", "invalid", lowercase_uuid);
    problems.check()?;
    let (Some(user), Some(reason), Ok(expires_at)) = (user, reason, expires_at) else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    Ok(traced(st)
        .restrict_channel(
            &NewRestriction {
                user_id: UserId(user),
                reason,
                expires_at,
            },
            &actor,
        )
        .await?)
}

pub async fn lift(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<Restriction, ApiError> {
    let actor = actor(ctx)?;
    let reason = reason_body(body)?;
    Ok(traced(st)
        .lift_channel_restriction(id, &actor, &reason)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_tags_are_day_scoped_and_never_the_ip_hash() {
        let ip = IpHash([7; 16]);
        let monday = time::macros::datetime!(2026-11-02 23:59:59 UTC);
        let tuesday = time::macros::datetime!(2026-11-03 00:00:00 UTC);
        let late_monday = time::macros::datetime!(2026-11-02 00:00:00 UTC);
        let a = network_tag(monday, &ip);
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(a, network_tag(late_monday, &ip));
        assert_ne!(a, network_tag(tuesday, &ip));
        assert_ne!(a, network_tag(monday, &IpHash([8; 16])));
        assert!(!ip.to_hex().contains(&a));
        let shifted = time::macros::datetime!(2026-11-03 01:30:00 +03:00);
        assert_eq!(network_tag(shifted, &ip), a);
    }

    #[test]
    fn sequences_are_canonical() {
        assert_eq!(sequence("0"), Some(0));
        assert_eq!(sequence("42"), Some(42));
        for bad in ["", "-1", "01", "1.0", "99999999999999999999", " 1", "+1"] {
            assert_eq!(sequence(bad), None, "{bad}");
        }
        assert_eq!(feed_limit(None).unwrap(), 500);
        assert!(feed_limit(Some("501".to_owned())).is_err());
        assert!(feed_limit(Some("0".to_owned())).is_err());
    }

    #[test]
    fn verdicts_are_parsed_strictly() {
        let body = format!(
            r#"{{"paste_id":"Ab3dE5gH9jK1","revision":1,"blob_hash":"{}","title_tag":"{}","ruleset":"2026.11.3","outcome":"clean","findings":0,"families":["secret","link","spam","pii","title"]}}"#,
            "ab".repeat(32),
            "cd".repeat(32)
        );
        let parsed = parse_verdict(body.as_bytes()).unwrap();
        assert_eq!(parsed.families.len(), 5);
        for (from, to) in [
            (r#""outcome":"clean""#, r#""outcome":"done""#),
            (r#""findings":0"#, r#""findings":1"#),
            (r#""findings":0"#, r#""findings":1001"#),
            (r#""revision":1"#, r#""revision":0"#),
            (r#""ruleset":"2026.11.3""#, r#""ruleset":"2026.11""#),
            (r#","title"]"#, r#","secret"]"#),
            (r#","title"]"#, r#","titles"]"#),
            (r#""paste_id":"Ab3dE5gH9jK1""#, r#""paste_id":"short""#),
        ] {
            let bad = body.replace(from, to);
            assert_eq!(
                parse_verdict(bad.as_bytes()).unwrap_err().code(),
                "validation_failed",
                "{to}"
            );
        }
        let upper = body.replace(&"cd".repeat(32), &"CD".repeat(32));
        assert!(parse_verdict(upper.as_bytes()).is_err());
        let extra = body.replace(r#""findings":0"#, r#""findings":0,"extra":1"#);
        assert!(parse_verdict(extra.as_bytes()).is_err());
    }

    #[test]
    fn paste_id_lists_are_bounded_and_distinct() {
        let ok = br#"{"paste_ids":["Ab3dE5gH9jK1","Bb3dE5gH9jK1"]}"#;
        assert_eq!(parse_paste_ids(ok, 1, 100).unwrap().len(), 2);
        let duplicate = br#"{"paste_ids":["Ab3dE5gH9jK1","Ab3dE5gH9jK1"]}"#;
        assert!(parse_paste_ids(duplicate, 1, 100).is_err());
        assert!(parse_paste_ids(br#"{"paste_ids":[]}"#, 1, 100).is_err());
        assert!(
            parse_paste_ids(br#"{"paste_ids":[]}"#, 0, 5)
                .unwrap()
                .is_empty()
        );
        let many: Vec<String> = (0..6).map(|n| format!("\"Ab3dE5gH9jK{n}\"")).collect();
        let body = format!(r#"{{"paste_ids":[{}]}}"#, many.join(","));
        assert!(parse_paste_ids(body.as_bytes(), 0, 5).is_err());
        assert!(parse_paste_ids(br#"{"paste_ids":[1]}"#, 0, 5).is_err());
    }
}
