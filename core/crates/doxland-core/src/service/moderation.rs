use doxland_store::{
    Appeal, AuditEntry, AuditVerification, Ban, BanSubject, BlobHash, BlockedHash, Collection,
    CollectionId, Comment, CommentModAction, FlagStatus, HashKind, IpHash, ModActor, ModNote,
    ModStats, NewBan, NewBlockedHash, NoteTarget, Page, PageRequest, PasteId, PasteMeta,
    PasteModAction, PasteStatus, REASON_MAX_CHARS, Report, ReportStatus, ReportTarget,
    RevisionMeta, ScanFlag, SeqPage, SeqPageRequest, StoreError, UserId,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::ApiError;
use crate::json::Obj;
use crate::preview::{self, Plain};
use crate::principal::Ctx;
use crate::service::{
    QueryParams, audit_limit, changed, is_expired, next_cursor, now, page_request, traced,
};
use crate::state::AppState;
use crate::timefmt;
use crate::validate;

const BAN_MAX_DAYS: i64 = 3650;

#[derive(Debug)]
pub enum Preview {
    Plain(Plain),
    Encrypted,
}

#[derive(Debug)]
pub struct StaffPaste {
    pub meta: PasteMeta,
    pub has_creator_ip: bool,
}

#[derive(Debug)]
pub struct FlagWithRevisions {
    pub flag: ScanFlag,
    pub revisions: Vec<i32>,
}

#[derive(Debug)]
pub struct PasteDetail {
    pub paste: StaffPaste,
    pub preview: Option<Preview>,
    pub reports: Vec<Report>,
    pub flags: Vec<FlagWithRevisions>,
    pub revisions: Vec<RevisionMeta>,
    pub notes: Vec<ModNote>,
    pub appeal: Option<Appeal>,
}

#[derive(Debug)]
pub struct ReportDetail {
    pub report: Report,
    pub paste: Option<StaffPaste>,
    pub collection: Option<Collection>,
    pub review_token: Option<Zeroizing<String>>,
}

pub fn actor(ctx: &Ctx) -> Result<ModActor, ApiError> {
    ctx.mod_actor().ok_or_else(ApiError::forbidden)
}

pub fn admin(ctx: &Ctx) -> Result<ModActor, ApiError> {
    if ctx.is_admin() {
        actor(ctx)
    } else {
        Err(ApiError::forbidden())
    }
}

pub(crate) fn text_field(obj: &mut Obj, key: &'static str, min: usize) -> Option<String> {
    let raw = obj.string(key)?;
    match validate::text(&raw, min, REASON_MAX_CHARS, true) {
        Ok(clean) => Some(clean),
        Err(code) => {
            obj.fail(key, code);
            None
        }
    }
}

pub fn reason_body(body: &[u8]) -> Result<String, ApiError> {
    let mut obj = Obj::parse(body)?;
    let reason = text_field(&mut obj, "reason", 1);
    obj.finish().check()?;
    reason.ok_or_else(|| ApiError::field("reason", "required"))
}

pub(crate) fn future_time(obj: &mut Obj, key: &'static str) -> Result<Option<OffsetDateTime>, ()> {
    let raw = obj.nullable_string(key).ok_or(())?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let at = now();
    match timefmt::parse(&raw) {
        Some(when) if when > at && when <= at + Duration::days(BAN_MAX_DAYS) => Ok(Some(when)),
        _ => {
            obj.fail(key, "invalid");
            Err(())
        }
    }
}

async fn staff_paste(st: &AppState, meta: PasteMeta) -> Result<StaffPaste, ApiError> {
    let secrets = traced(st).get_paste_secrets(&meta.id).await?;
    Ok(StaffPaste {
        meta,
        has_creator_ip: secrets.creator_ip_hash.is_some(),
    })
}

fn status_filter<T>(
    query: &mut QueryParams,
    parse: fn(&str) -> Option<T>,
) -> Result<(Option<T>, String), ApiError> {
    match query.take("status") {
        None => Ok((None, "any".to_owned())),
        Some(raw) => {
            let parsed = parse(&raw).ok_or_else(ApiError::bad_request)?;
            Ok((Some(parsed), raw))
        }
    }
}

pub async fn stats(st: &AppState) -> Result<ModStats, ApiError> {
    Ok(traced(st).mod_stats().await?)
}

pub async fn pastes(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Vec<StaffPaste>, Option<String>), ApiError> {
    let (status, label) = status_filter(&mut query, |s| PasteStatus::parse(s).ok())?;
    let purpose = format!("mod_pastes:{label}");
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).mod_pastes_with_ips(status, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    let items = result
        .items
        .into_iter()
        .map(|(meta, has_creator_ip)| StaffPaste {
            meta,
            has_creator_ip,
        })
        .collect();
    Ok((items, next))
}

async fn preview(st: &AppState, meta: &PasteMeta) -> Result<Option<Preview>, ApiError> {
    if meta.status == PasteStatus::Deleted {
        return Ok(None);
    }
    if meta.encrypted {
        return Ok(Some(Preview::Encrypted));
    }
    match traced(st).read_paste_content(&meta.id).await {
        Ok(content) => Ok(Some(Preview::Plain(Plain::new(
            content.content,
            preview::LINES,
        )))),
        Err(StoreError::Gone(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub async fn flag_revisions(
    st: &AppState,
    flags: Vec<ScanFlag>,
) -> Result<Vec<FlagWithRevisions>, ApiError> {
    let mut out = Vec::with_capacity(flags.len());
    for flag in flags {
        let mut revisions = traced(st)
            .revision_of_blob(&flag.paste_id, &flag.blob_hash)
            .await?;
        revisions.sort_unstable();
        out.push(FlagWithRevisions { flag, revisions });
    }
    Ok(out)
}

pub async fn paste(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PasteDetail, ApiError> {
    actor(ctx)?;
    let store = traced(st);
    let meta = store.get_paste(id).await?;
    let preview = preview(st, &meta).await?;
    let notes_page = PageRequest {
        after: None,
        limit: 50,
    };
    let note_target = NoteTarget::Paste(id.clone());
    let (reports, flags, revisions, notes, appeal) = tokio::join!(
        store.reports_for_paste(id),
        store.flags_for_paste(id),
        store.list_revisions(id),
        store.list_notes(&note_target, &notes_page),
        store.paste_appeal(id),
    );
    let mut revisions = match revisions {
        Ok((_, revisions)) => revisions,
        Err(StoreError::Gone(_)) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    revisions.sort_by_key(|revision| std::cmp::Reverse(revision.rev));
    Ok(PasteDetail {
        paste: staff_paste(st, meta).await?,
        preview,
        reports: reports?,
        flags: flag_revisions(st, flags?).await?,
        revisions,
        notes: notes?.items,
        appeal: appeal?,
    })
}

pub async fn moderate(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    action: PasteModAction,
    body: &[u8],
) -> Result<StaffPaste, ApiError> {
    let actor = if action == PasteModAction::Purge {
        admin(ctx)?
    } else {
        actor(ctx)?
    };
    let reason = reason_body(body)?;
    if action == PasteModAction::Restore {
        let current = traced(st).get_paste(id).await?;
        if is_expired(&current, now()) {
            return Err(ApiError::conflict("invalid_transition"));
        }
    }
    let moderated = traced(st).moderate_paste(id, action, &actor, &reason).await;
    changed(st, id).await;
    let meta = moderated?;
    metrics::counter!("doxland_core_moderation_actions_total", "action" => action.as_str())
        .increment(1);
    if action == PasteModAction::Purge {
        metrics::counter!("doxland_core_pastes_deleted_total", "reason" => "purged").increment(1);
    }
    staff_paste(st, meta).await
}

pub async fn pin(st: &AppState, ctx: &Ctx, id: &PasteId, pinned: bool) -> Result<(), ApiError> {
    let actor = actor(ctx)?;
    let store = traced(st);
    let outcome = if pinned {
        store.pin_paste(id, &actor).await
    } else {
        store.unpin_paste(id, &actor).await
    };
    changed(st, id).await;
    outcome?;
    Ok(())
}

pub async fn block(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
) -> Result<[(BlockedHash, bool); 2], ApiError> {
    let actor = admin(ctx)?;
    let reason = reason_body(body)?;
    let entries = traced(st).block_paste_content(id, &actor, &reason).await?;
    changed(st, id).await;
    Ok(entries)
}

pub async fn ban_creator(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
) -> Result<Ban, ApiError> {
    let actor = admin(ctx)?;
    let mut obj = Obj::parse(body)?;
    let reason = text_field(&mut obj, "reason", 1);
    let expires_at = future_time(&mut obj, "expires_at");
    obj.finish().check()?;
    let (Some(reason), Ok(expires_at)) = (reason, expires_at) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    traced(st).get_paste(id).await?;
    let address = traced(st)
        .creator_address(id)
        .await?
        .ok_or_else(|| ApiError::conflict("no_creator_ip"))?;
    let tag = st.store.keys().core_ids().await?.ban(address.as_str());
    Ok(traced(st)
        .add_ban(
            &NewBan {
                subject: BanSubject::Ip(IpHash(tag)),
                reason,
                expires_at,
            },
            &actor,
        )
        .await?)
}

pub async fn comment(st: &AppState, id: Uuid) -> Result<Comment, ApiError> {
    Ok(traced(st).get_comment(id).await?)
}

pub async fn moderate_comment(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    action: CommentModAction,
    body: &[u8],
) -> Result<Comment, ApiError> {
    let actor = actor(ctx)?;
    let reason = reason_body(body)?;
    let comment = traced(st)
        .moderate_comment(id, action, &actor, &reason)
        .await?;
    changed(st, &comment.paste_id).await;
    Ok(comment)
}

pub async fn reports(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<Report>, Option<String>), ApiError> {
    let (status, label) = status_filter(&mut query, |s| ReportStatus::parse(s).ok())?;
    let target = match query.take("target") {
        None => None,
        Some(raw) => Some(
            ReportTarget::KINDS
                .into_iter()
                .find(|kind| *kind == raw)
                .ok_or_else(ApiError::bad_request)?,
        ),
    };
    let purpose = format!("reports:{label}:{}", target.unwrap_or("any"));
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).list_reports(status, target, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

async fn paste_of(st: &AppState, id: &PasteId) -> Result<Option<StaffPaste>, ApiError> {
    match traced(st).get_paste(id).await {
        Ok(meta) => Ok(Some(staff_paste(st, meta).await?)),
        Err(StoreError::NotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

async fn collection_of(st: &AppState, id: &CollectionId) -> Result<Option<Collection>, ApiError> {
    match traced(st).get_collection(id).await {
        Ok(collection) => Ok(Some(collection)),
        Err(StoreError::NotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub async fn report(st: &AppState, ctx: &Ctx, id: Uuid) -> Result<ReportDetail, ApiError> {
    let actor = actor(ctx)?;
    let report = traced(st).get_report(id).await?;
    let paste = match &report.paste_id {
        Some(paste_id) => paste_of(st, paste_id).await?,
        None => None,
    };
    let collection = match &report.collection_id {
        Some(collection_id) => collection_of(st, collection_id).await?,
        None => None,
    };
    let review_token = if report.has_review_token {
        match traced(st).reveal_review_token(id, &actor).await? {
            Some(token) => {
                let opened = doxland_e2e::ReviewToken::parse(&crate::crypto::b64url(&token))
                    .ok()
                    .map(|token| token.encode());
                if opened.is_none() {
                    tracing::error!(
                        kind = "review_token_unreadable",
                        "a sealed review token did not open"
                    );
                }
                opened
            }
            None => None,
        }
    } else {
        None
    };
    Ok(ReportDetail {
        report,
        paste,
        collection,
        review_token,
    })
}

fn resolution<T>(body: &[u8], parse: fn(&str) -> Option<T>) -> Result<(T, String), ApiError> {
    let mut obj = Obj::parse(body)?;
    let status = obj.string("status");
    let note = text_field(&mut obj, "note", 0);
    let status = status.and_then(|raw| {
        let parsed = parse(&raw);
        if parsed.is_none() {
            obj.fail("status", "invalid");
        }
        parsed
    });
    obj.finish().check()?;
    match (status, note) {
        (Some(status), Some(note)) => Ok((status, note)),
        _ => Err(ApiError::validation(crate::error::FieldErrors::new())),
    }
}

pub async fn resolve_report(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<Report, ApiError> {
    let actor = actor(ctx)?;
    let (status, note) = resolution(body, |s| match s {
        "resolved" => Some(ReportStatus::Resolved),
        "dismissed" => Some(ReportStatus::Dismissed),
        _ => None,
    })?;
    Ok(traced(st).resolve_report(id, status, &note, &actor).await?)
}

pub async fn flags(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<ScanFlag>, Option<String>), ApiError> {
    let (status, label) = status_filter(&mut query, |s| FlagStatus::parse(s).ok())?;
    let purpose = format!("flags:{label}");
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).list_scan_flags(status, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn flag(
    st: &AppState,
    id: Uuid,
) -> Result<(FlagWithRevisions, Option<StaffPaste>), ApiError> {
    let flag = traced(st).get_scan_flag(id).await?;
    let paste = paste_of(st, &flag.paste_id).await?;
    let mut flags = flag_revisions(st, vec![flag]).await?;
    let flag = flags.pop().ok_or_else(ApiError::internal)?;
    Ok((flag, paste))
}

pub async fn resolve_flag(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<ScanFlag, ApiError> {
    let actor = actor(ctx)?;
    let (status, note) = resolution(body, |s| match s {
        "confirmed" => Some(FlagStatus::Confirmed),
        "dismissed" => Some(FlagStatus::Dismissed),
        _ => None,
    })?;
    Ok(traced(st)
        .resolve_scan_flag(id, status, &note, &actor)
        .await?)
}

pub async fn blocklist(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<BlockedHash>, Option<String>), ApiError> {
    admin(ctx)?;
    let page = page_request(st, &mut query, "blocklist", 50)?;
    query.finish()?;
    let result = traced(st).list_blocked_hashes(&page).await?;
    let next = next_cursor(st, "blocklist", result.next.as_ref())?;
    Ok((result, next))
}

pub async fn add_blocklist(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<BlockedHash, ApiError> {
    let actor = admin(ctx)?;
    let mut obj = Obj::parse(body)?;
    let kind = obj.string("kind");
    let hash = obj.string("hash");
    let reason = text_field(&mut obj, "reason", 1);
    let kind = kind.and_then(|raw| {
        let parsed = HashKind::parse(&raw).ok();
        if parsed.is_none() {
            obj.fail("kind", "invalid");
        }
        parsed
    });
    let hash = hash.and_then(|raw| {
        let parsed = BlobHash::from_hex(&raw).ok();
        if parsed.is_none() {
            obj.fail("hash", "invalid");
        }
        parsed
    });
    obj.finish().check()?;
    let (Some(kind), Some(hash), Some(reason)) = (kind, hash, reason) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    Ok(traced(st)
        .add_blocked_hash(
            &NewBlockedHash {
                kind,
                hash,
                reason,
                source_paste: None,
            },
            &actor,
        )
        .await?)
}

pub async fn remove_blocklist(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<(), ApiError> {
    let actor = admin(ctx)?;
    let reason = reason_body(body)?;
    traced(st).remove_blocked_hash(id, &actor, &reason).await?;
    Ok(())
}

pub async fn bans(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<Ban>, Option<String>), ApiError> {
    admin(ctx)?;
    let page = page_request(st, &mut query, "bans", 50)?;
    query.finish()?;
    let result = traced(st).list_bans(true, &page).await?;
    let next = next_cursor(st, "bans", result.next.as_ref())?;
    Ok((result, next))
}

fn ban_subject(obj: &mut Obj) -> Option<BanSubject> {
    let kind = obj.string("kind");
    let subject = obj.string("subject");
    let (kind, subject) = (kind?, subject?);
    let parsed = match kind.as_str() {
        "user" => validate::lowercase_uuid(&subject).map(|id| BanSubject::User(UserId(id))),
        "ip" => IpHash::from_hex(&subject).ok().map(BanSubject::Ip),
        _ => {
            obj.fail("kind", "invalid");
            return None;
        }
    };
    if parsed.is_none() {
        obj.fail("subject", "invalid");
    }
    parsed
}

pub async fn add_ban(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Ban, ApiError> {
    let actor = admin(ctx)?;
    let mut obj = Obj::parse(body)?;
    let subject = ban_subject(&mut obj);
    let reason = text_field(&mut obj, "reason", 1);
    let expires_at = future_time(&mut obj, "expires_at");
    obj.finish().check()?;
    let (Some(subject), Some(reason), Ok(expires_at)) = (subject, reason, expires_at) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    Ok(traced(st)
        .add_ban(
            &NewBan {
                subject,
                reason,
                expires_at,
            },
            &actor,
        )
        .await?)
}

pub async fn lift_ban(st: &AppState, ctx: &Ctx, id: Uuid, body: &[u8]) -> Result<Ban, ApiError> {
    let actor = admin(ctx)?;
    let reason = reason_body(body)?;
    Ok(traced(st).lift_ban(id, &actor, &reason).await?)
}

pub async fn lift_subject(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<u64, ApiError> {
    let actor = admin(ctx)?;
    let mut obj = Obj::parse(body)?;
    let subject = ban_subject(&mut obj);
    let reason = text_field(&mut obj, "reason", 1);
    obj.finish().check()?;
    let (Some(subject), Some(reason)) = (subject, reason) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    Ok(traced(st)
        .lift_bans_for_subject(&subject, &actor, &reason)
        .await?)
}

pub async fn audit(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<SeqPage<AuditEntry>, ApiError> {
    admin(ctx)?;
    let (before, limit) = audit_limit(&mut query)?;
    query.finish()?;
    Ok(traced(st)
        .list_audit(SeqPageRequest { before, limit })
        .await?)
}

pub async fn verify_audit(st: &AppState, ctx: &Ctx) -> Result<AuditVerification, ApiError> {
    admin(ctx)?;
    Ok(traced(st).verify_audit_chain().await?)
}
