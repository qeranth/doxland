use std::sync::Arc;

use bytes::Bytes;
use doxland_intel::{Detection, View};
use doxland_store::media::PhotoInput;
use doxland_store::{
    BlobHash, Display, Expiry, HashKind, IntelChange, ModActor, PasteEdit, PasteId, PasteMeta,
    PasteStatus, REVISION_MESSAGE_MAX_CHARS, REVISIONS_MAX, RevisionMeta, RevisionRemover,
    SearchConfig, StoreError, UserId, Visibility,
};
use serde_json::{Map, Value};

use crate::cache::cacheable;
use crate::crypto::b64url_decode;
use crate::e2e;
use crate::error::{ApiError, FieldErrors};
use crate::intel::{self, Source, Summarized};
use crate::json::{Obj, Problems};
use crate::model::{PasteOut, PublicPasteOut, ViewContent};
use crate::principal::{Ctx, Principal, Surface};
use crate::ratelimit::Class;
use crate::service::create::{SyntaxChoice, parse_revision_number};
use crate::service::diff::{self as diff_service, Side};
use crate::service::display::{self, SyntaxPlan, TEXT};
use crate::service::pastes::{self, Raw, Rendering, Showing, confirmation_required};
use crate::service::{
    changed, detect, ensure_not_banned, is_expired, limit_actor, member_access, now, paste_value,
    ranks_of, traced,
};
use crate::state::AppState;
use crate::validate;

#[derive(Debug)]
pub struct Edited {
    pub meta: PasteMeta,
    pub revision: RevisionMeta,
    pub detection: Option<Detection>,
}

#[derive(Debug)]
pub struct RevisionRead {
    pub meta: PasteMeta,
    pub revision: RevisionMeta,
    pub content: Arc<str>,
    pub frame: Option<Bytes>,
}

impl RevisionRead {
    pub fn cacheable(&self) -> bool {
        self.revision.removed.is_none() && cacheable(&self.meta, now())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExpiryChoice {
    Keep,
    Set(Expiry),
}

#[derive(Debug)]
struct EditInput {
    base_revision: i32,
    title: Option<String>,
    content: Option<String>,
    syntax: Option<SyntaxChoice>,
    display: Option<Display>,
    visibility: Option<Visibility>,
    expiry: ExpiryChoice,
    message: String,
    e2e: Option<Map<String, Value>>,
    photos: Obj,
    crew_entry: Option<Vec<u8>>,
}

pub fn revision_number(raw: &str) -> Option<i32> {
    let canonical = !raw.is_empty()
        && raw.len() <= 3
        && raw.bytes().all(|b| b.is_ascii_digit())
        && !raw.starts_with('0');
    canonical
        .then(|| raw.parse::<i64>().ok())
        .flatten()
        .and_then(parse_revision_number)
}

pub fn current_revision(meta: &PasteMeta) -> RevisionMeta {
    RevisionMeta {
        paste_id: meta.id.clone(),
        rev: meta.revision,
        current: true,
        blob_hash: meta.blob_hash,
        title: meta.title.clone(),
        syntax: meta.syntax.clone(),
        syntax_detected: meta.syntax_detected,
        display: meta.display,
        visibility: meta.visibility,
        expires_at: meta.expires_at,
        size_bytes: meta.size_bytes,
        line_count: meta.line_count,
        changes: meta.revision_changes.clone(),
        message: meta.revision_message.clone(),
        e2e: meta.revision_e2e.clone(),
        created_at: meta.current_time(),
        superseded_at: None,
        removed: None,
    }
}

fn edit_extras(obj: &mut Obj, internal: bool) -> (Obj, Option<String>) {
    if internal {
        (
            obj.split_off(&["attachments", "manifest"]),
            obj.nullable_string_member("crew_entry", false).flatten(),
        )
    } else {
        (Obj::default(), None)
    }
}

fn crew_entry_bytes(problems: &mut Problems, raw: Option<String>) -> Option<Vec<u8>> {
    let bytes = b64url_decode(&raw?);
    match bytes {
        Some(bytes) if bytes.len() == doxland_store::crews::PASTE_ENTRY_LEN => Some(bytes),
        _ => {
            problems.add("crew_entry", "invalid");
            None
        }
    }
}

fn parse_edit(body: &[u8], ctx: &Ctx) -> Result<EditInput, ApiError> {
    let internal = ctx.surface == Surface::Internal;
    let mut obj = Obj::parse(body)?;
    let base_revision = obj.integer("base_revision");
    let title = obj.nullable_string_member("title", internal);
    let content = obj.nullable_string_member("content", internal);
    let syntax = obj.nullable_string_member("syntax", internal);
    let display = obj.nullable_string_member("display", internal);
    let visibility = obj.nullable_string_member("visibility", internal);
    let expiry = obj.nullable_string_member("expiry", internal);
    let message = obj.nullable_string_member("message", internal);
    let e2e_member = obj.nullable_map_member("e2e", internal);
    let (photos, crew_entry) = edit_extras(&mut obj, internal);
    let mut problems = obj.finish();
    let crew_entry = crew_entry_bytes(&mut problems, crew_entry);
    let base_revision = base_revision.and_then(|value| {
        let parsed = i32::try_from(value)
            .ok()
            .filter(|n| (1..REVISIONS_MAX).contains(n));
        if parsed.is_none() {
            problems.add("base_revision", "invalid");
        }
        parsed
    });
    let title =
        title.map(|raw| raw.and_then(|t| problems.clean(Some(t), "title", validate::title)));
    let emptied = photos.filled_array("attachments")
        && content.as_ref().is_some_and(|c| c.as_deref() == Some(""));
    if let Some(Some(Err(code))) = content
        .as_ref()
        .map(|c| c.as_deref().map(validate::content))
        && !emptied
    {
        problems.add("content", code);
    }
    let syntax = syntax.map(|raw| {
        raw.and_then(|s| problems.parse(Some(s), "syntax", "unknown_syntax", SyntaxChoice::parse))
    });
    let display = display.map(|raw| {
        raw.and_then(|d| problems.parse(Some(d), "display", "unknown_display", display::parse))
    });
    let visibility = visibility.map(|raw| {
        raw.and_then(|v| {
            problems.parse(Some(v), "visibility", "unknown_visibility", |s| {
                Visibility::parse(s).ok()
            })
        })
    });
    let expiry = expiry.map(|raw| match raw.as_deref() {
        None | Some("keep") => Some(ExpiryChoice::Keep),
        Some(other) => {
            let parsed = Expiry::parse(other).ok().map(ExpiryChoice::Set);
            if parsed.is_none() {
                problems.add("expiry", "unknown_expiry");
            }
            parsed
        }
    });
    let message = message.map(|raw| {
        problems.clean(Some(raw.unwrap_or_default()), "message", |m| {
            validate::text(m, 0, REVISION_MESSAGE_MAX_CHARS, false)
        })
    });
    problems.check()?;
    let (
        Some(base_revision),
        Some(title),
        Some(content),
        Some(syntax),
        Some(display),
        Some(visibility),
    ) = (base_revision, title, content, syntax, display, visibility)
    else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    let (Some(Some(expiry)), Some(Some(message)), Some(e2e)) = (expiry, message, e2e_member) else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    Ok(EditInput {
        base_revision,
        title,
        content,
        syntax,
        display,
        visibility,
        expiry,
        message,
        e2e,
        photos,
        crew_entry,
    })
}

type CrewRefresh = Option<(i32, Vec<u8>, i32)>;

async fn crew_refresh(
    st: &AppState,
    meta: &PasteMeta,
    owner: UserId,
    input: &mut EditInput,
) -> Result<CrewRefresh, ApiError> {
    let was_crew = meta.visibility == Visibility::Crew;
    if input
        .visibility
        .is_some_and(|visibility| (visibility == Visibility::Crew) != was_crew)
    {
        return Err(ApiError::field("visibility", "crew_options"));
    }
    let Some(entry) = input.crew_entry.take() else {
        return Ok(None);
    };
    if !was_crew {
        return Err(ApiError::field("crew_entry", "invalid"));
    }
    let epoch =
        doxland_messages::crew::paste_entry_epoch(&entry).map_err(crate::dm::wire::crypto_error)?;
    let epoch = i32::try_from(epoch).map_err(|_| ApiError::field("crew_entry", "invalid"))?;
    let expected = traced(st)
        .crews()
        .entry_for(&meta.id, Some(owner))
        .await?
        .and_then(|current| current.entry_v)
        .ok_or_else(|| ApiError::field("crew_entry", "invalid"))?;
    Ok(Some((epoch, entry, expected)))
}

async fn edit_photos(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    mut members: Obj,
) -> Result<Option<PhotoInput>, ApiError> {
    let sent = members.present("attachments");
    let draft = crate::media::parse_photos(&mut members, meta.encrypted);
    members.finish().check()?;
    if !sent && meta.photo_count > 0 {
        return Err(ApiError::field("attachments", "required"));
    }
    crate::media::admit(st, ctx, draft).await
}

fn editable(meta: &PasteMeta) -> Result<(), ApiError> {
    let live = meta.status == PasteStatus::Active && !is_expired(meta, now());
    let v1 = meta.encrypted && meta.revision_e2e.is_none();
    if !live || meta.ephemeral() || v1 || meta.purpose.is_some() {
        return Err(ApiError::conflict("not_editable"));
    }
    if meta.revision >= REVISIONS_MAX {
        return Err(ApiError::limit_reached("revisions"));
    }
    Ok(())
}

async fn source_rank(st: &AppState, meta: &PasteMeta) -> Result<Option<u8>, ApiError> {
    let Some(fork) = &meta.forked_from else {
        return Ok(None);
    };
    match traced(st).get_paste(&fork.paste_id).await {
        Ok(source) if source.status != PasteStatus::Deleted => Ok(Some(source.visibility.rank())),
        Ok(_) | Err(StoreError::NotFound | StoreError::Gone(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

struct Plan {
    content: Option<String>,
    title: Option<String>,
    syntax: Option<(String, bool)>,
    display: Option<Display>,
    intel: IntelChange,
    search_config: SearchConfig,
    detection: Option<Detection>,
    e2e: Option<Map<String, Value>>,
    message: String,
}

async fn plan_encrypted(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    input: EditInput,
) -> Result<Plan, ApiError> {
    let mut problems = Problems::default();
    if input
        .title
        .as_deref()
        .is_some_and(|title| !title.is_empty())
    {
        problems.add("title", "encrypted_title_sealed");
    }
    if !input.message.is_empty() {
        problems.add("message", "encrypted_message_sealed");
    }
    if input
        .syntax
        .as_ref()
        .is_some_and(|syntax| !syntax.plain_text())
    {
        problems.add("syntax", "encrypted_requires_text");
    }
    if input
        .display
        .is_some_and(|display| display != Display::Auto)
    {
        problems.add("display", "encrypted_requires_auto");
    }
    let info = match input.content.as_deref().map(e2e::check_envelope) {
        None => {
            problems.add("content", "required");
            None
        }
        Some(Err(code)) => {
            problems.add("content", code);
            None
        }
        Some(Ok(info)) => Some(info),
    };
    problems.check()?;
    let (Some(content), Some(info)) = (input.content, info) else {
        return Err(ApiError::internal());
    };
    let base = pastes::fetch_content(st, ctx, &meta.id).await?;
    let object = e2e::check_revision(meta, &base.content, &info, &content, input.e2e.as_ref())
        .map_err(e2e::into_api)?;
    Ok(Plan {
        content: Some(content),
        title: None,
        syntax: None,
        display: input.display,
        intel: IntelChange::Keep,
        search_config: SearchConfig::Simple,
        detection: None,
        e2e: object,
        message: String::new(),
    })
}

async fn plan_plain(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    input: EditInput,
) -> Result<Plan, ApiError> {
    if input.e2e.is_some() {
        return Err(ApiError::field("e2e", "invalid"));
    }
    let target = input.display.unwrap_or(meta.display);
    let mut problems = Problems::default();
    let plan = display::plan(target, input.syntax.as_ref(), false, &mut problems);
    problems.check()?;
    let title = input.title.as_deref().unwrap_or(&meta.title);
    let content_changed = match &input.content {
        Some(content) => {
            let ids = st.store.keys().core_ids().await?;
            Some(BlobHash(ids.blob(meta.id.as_str(), content.as_bytes()))) != meta.blob_hash
        }
        None => false,
    };
    let title_changed = input
        .title
        .as_ref()
        .is_some_and(|title| *title != meta.title);
    let analyse =
        content_changed || title_changed || (target == Display::Auto && meta.display != target);
    let content: Option<Arc<str>> = if analyse || plan == SyntaxPlan::Detect {
        Some(match &input.content {
            Some(content) => Arc::from(content.as_str()),
            None => pastes::fetch_content(st, ctx, &meta.id).await?.content,
        })
    } else {
        None
    };
    let (intel, search_config) = match content.as_deref().filter(|_| analyse) {
        Some(content) => match intel::summarize(
            st,
            Source::Edit,
            title,
            content,
            intel::cached_row(st, content).await,
        )
        .await
        {
            Summarized::Ready(analysis) => (IntelChange::Set(analysis.row), analysis.search_config),
            Summarized::Deferred => (IntelChange::Clear, SearchConfig::Simple),
        },
        None => (
            IntelChange::Keep,
            meta.lang.map_or(SearchConfig::Simple, intel::search_config),
        ),
    };
    let (syntax, detection) = match (plan, &intel) {
        (SyntaxPlan::Engine, IntelChange::Set(row)) => (Some(intel::syntax_of(Some(row))), None),
        (SyntaxPlan::Engine, IntelChange::Clear) => (Some(intel::syntax_of(None)), None),
        (SyntaxPlan::Engine | SyntaxPlan::Keep, _) => (None, None),
        (SyntaxPlan::Text, _) => (Some((TEXT.to_owned(), false)), None),
        (SyntaxPlan::Chosen(id), _) => (Some((id, false)), None),
        (SyntaxPlan::Detect, _) => {
            let content = content.ok_or_else(ApiError::internal)?;
            let found = detect::run(st, title, content).await;
            (
                Some((found.syntax.to_owned(), found.detected())),
                Some(found),
            )
        }
    };
    Ok(Plan {
        content: input.content,
        title: input.title,
        syntax,
        display: input.display,
        intel,
        search_config,
        detection,
        e2e: None,
        message: input.message,
    })
}

async fn edit_refusal(st: &AppState, ctx: &Ctx, meta: &PasteMeta, error: StoreError) -> ApiError {
    match error {
        StoreError::Conflict("revision_conflict") => {
            revision_result("conflict");
            match traced(st).get_paste(&meta.id).await {
                Ok(current) => ApiError::revision_conflict(paste_value(st, ctx, &current).await),
                Err(error) => error.into(),
            }
        }
        StoreError::Conflict("no_change") => {
            revision_result("no_change");
            ApiError::conflict("no_change")
        }
        StoreError::LimitExceeded(name) => {
            revision_result("limit");
            ApiError::limit_reached(name)
        }
        StoreError::TierLimit { rule, tier } => {
            revision_result("limit");
            let current = usize::try_from(meta.size_bytes).unwrap_or(0);
            ApiError::tier_refusal(rule, tier, tier.caps().content_bytes.max(current))
        }
        StoreError::BlockedContent => {
            revision_result("blocked");
            ApiError::blocked_content()
        }
        other => other.into(),
    }
}

fn revision_result(result: &'static str) {
    metrics::counter!("doxland_core_revisions_total", "result" => result).increment(1);
}

pub async fn edit(st: &AppState, ctx: &Ctx, id: &PasteId, body: &[u8]) -> Result<Edited, ApiError> {
    ensure_not_banned(st, ctx).await?;
    let owner = match &ctx.principal {
        Principal::User(_) | Principal::Key(_) => ctx.user_id().ok_or_else(ApiError::internal)?,
        Principal::Anon
        | Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => {
            return Err(ApiError::forbidden());
        }
    };
    limit_actor(st, ctx, Class::PasteEdit).await?;
    let mut input = parse_edit(body, ctx)?;
    let meta = pastes::readable(st, ctx, id).await?;
    if !ctx.is_owner(&meta) {
        return Err(ApiError::forbidden());
    }
    editable(&meta).inspect_err(|error| {
        if error.code() == "limit_reached" {
            revision_result("limit");
        }
    })?;
    if input.base_revision != meta.revision {
        revision_result("conflict");
        return Err(ApiError::revision_conflict(
            paste_value(st, ctx, &meta).await,
        ));
    }
    if let (Some(visibility), Some(rank)) = (input.visibility, source_rank(st, &meta).await?)
        && visibility.rank() > rank
    {
        return Err(ApiError::field("visibility", "fork_visibility_wider"));
    }
    let photos = edit_photos(st, ctx, &meta, std::mem::take(&mut input.photos)).await?;
    let crew_entry = crew_refresh(st, &meta, owner, &mut input).await?;
    let base_revision = input.base_revision;
    let visibility = input.visibility;
    let expires_at = match &input.expiry {
        ExpiryChoice::Keep => None,
        ExpiryChoice::Set(expiry) => Some(expiry.expires_at(now())),
    };
    let plan = if meta.encrypted {
        plan_encrypted(st, ctx, &meta, input).await?
    } else {
        plan_plain(st, ctx, &meta, input).await?
    };
    if let Some(content) = &plan.content
        && traced(st)
            .is_blocked(HashKind::Exact, &BlobHash::of(content.as_bytes()))
            .await?
    {
        revision_result("blocked");
        return Err(ApiError::blocked_content());
    }
    let edit = PasteEdit {
        paste_id: id.clone(),
        owner,
        base_revision,
        title: plan.title,
        content: plan.content,
        syntax: plan.syntax,
        display: plan.display,
        intel: plan.intel,
        search_config: plan.search_config,
        visibility,
        expires_at,
        message: plan.message,
        e2e: plan.e2e,
        photos,
        crew_entry,
    };
    let stored = traced(st).edit_paste(&edit).await;
    changed(st, id).await;
    let updated = match stored {
        Ok(updated) => updated,
        Err(error) => return Err(edit_refusal(st, ctx, &meta, error).await),
    };
    revision_result("created");
    if let IntelChange::Set(row) = &edit.intel {
        intel::assigned(row.kind);
    }
    Ok(Edited {
        revision: current_revision(&updated),
        meta: updated,
        detection: plan.detection,
    })
}

pub async fn history(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
) -> Result<(PasteMeta, Vec<RevisionMeta>), ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let (meta, mut revisions) = traced(st).list_revisions(id).await?;
    member_access(st, ctx, &meta).await?;
    revisions.sort_by_key(|revision| std::cmp::Reverse(revision.rev));
    Ok((meta, revisions))
}

pub async fn read(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    rev: i32,
) -> Result<RevisionRead, ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let meta = pastes::readable(st, ctx, id).await?;
    if rev > meta.revision {
        return Err(ApiError::not_found());
    }
    if meta.ephemeral() {
        return Err(confirmation_required(st, ctx, &meta).await);
    }
    if rev == meta.revision {
        let raw = pastes::fetch_content(st, ctx, id).await?;
        return Ok(RevisionRead {
            revision: current_revision(&raw.meta),
            meta: raw.meta,
            content: raw.content,
            frame: raw.frame,
        });
    }
    let read = traced(st).read_revision(id, rev).await?;
    member_access(st, ctx, &read.paste).await?;
    Ok(RevisionRead {
        meta: read.paste,
        revision: read.revision,
        content: read.content,
        frame: Some(read.frame),
    })
}

pub async fn view(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    rev: i32,
    view: Option<View>,
) -> Result<(RevisionRead, ViewContent), ApiError> {
    let read = read(st, ctx, id, rev).await?;
    let showing = Showing {
        blob: read.revision.blob_hash,
        title: &read.revision.title,
        syntax: &read.revision.syntax,
        display: read.revision.display,
        encrypted: read.meta.encrypted,
        shareable: !read.meta.ephemeral(),
    };
    let (content, _) = pastes::render_parts(
        st,
        &showing,
        Arc::clone(&read.content),
        Rendering {
            source: Source::View,
            view,
            bounds: intel::PAGE,
        },
    )
    .await;
    Ok((read, content))
}

pub fn as_raw(read: &RevisionRead, ctx: &Ctx) -> Raw {
    Raw {
        viewer: ctx.viewer(&read.meta),
        meta: read.meta.clone(),
        content: Arc::clone(&read.content),
        frame: read.frame.clone(),
        cacheable: read.cacheable(),
    }
}

async fn remove_checked(
    st: &AppState,
    id: &PasteId,
    rev: i32,
    by: RevisionRemover,
    actor: Option<&ModActor>,
    reason: &str,
) -> Result<RevisionMeta, ApiError> {
    let removed = traced(st).remove_revision(id, rev, by, actor, reason).await;
    changed(st, id).await;
    let removed = removed?;
    metrics::counter!("doxland_core_revisions_removed_total", "by" => by.as_str()).increment(1);
    Ok(removed)
}

pub async fn remove_own(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    rev: i32,
) -> Result<RevisionMeta, ApiError> {
    let owner = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::PasteEdit).await?;
    let meta = pastes::readable(st, ctx, id).await?;
    if !ctx.is_owner(&meta) {
        return Err(ApiError::forbidden());
    }
    if !matches!(meta.status, PasteStatus::Active | PasteStatus::Hidden) || rev >= meta.revision {
        return Err(ApiError::conflict("invalid_transition"));
    }
    remove_checked(st, id, rev, RevisionRemover::Owner(owner), None, "").await
}

pub async fn remove_as_staff(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    rev: i32,
    reason: &str,
) -> Result<RevisionMeta, ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let meta = traced(st).get_paste(id).await?;
    if meta.status == PasteStatus::Deleted {
        return Err(ApiError::not_found());
    }
    if rev >= meta.revision {
        return Err(ApiError::conflict("invalid_transition"));
    }
    remove_checked(st, id, rev, RevisionRemover::Staff, Some(&actor), reason).await
}

async fn side(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    rev: i32,
) -> Result<(PasteMeta, Side), ApiError> {
    let read = read(st, ctx, id, rev).await?;
    let blob = read
        .revision
        .blob_hash
        .ok_or_else(|| ApiError::gone("revision_removed"))?;
    Ok((
        read.meta,
        Side {
            blob,
            content: read.content,
        },
    ))
}

pub async fn diff(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    (from, to): (i32, i32),
) -> Result<String, ApiError> {
    if from >= to {
        return Err(ApiError::not_found());
    }
    limit_actor(st, ctx, Class::Diff).await?;
    let meta = pastes::readable(st, ctx, id).await?;
    if meta.encrypted {
        return Err(ApiError::conflict("not_diffable"));
    }
    if to > meta.revision {
        return Err(ApiError::not_found());
    }
    let (_, old) = side(st, ctx, id, from).await?;
    let (meta, new) = side(st, ctx, id, to).await?;
    let cache = diff_service::cacheable((from, to));
    let body = diff_service::body(st, old, new, cache).await?;
    let ranks = ranks_of(st, [&meta]).await;
    let paste_json = match ctx.surface {
        Surface::Internal => serde_json::to_string(&PasteOut::of(&meta, ctx, &ranks)),
        Surface::Public => {
            serde_json::to_string(&PublicPasteOut::of(&meta, st.base_url(ctx), ctx, &ranks))
        }
    }
    .map_err(|_| ApiError::internal())?;
    Ok(diff_service::response(&paste_json, from, to, &body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crew_entries_have_their_exact_sealed_length() {
        let exact = crate::crypto::b64url(&[7; doxland_store::crews::PASTE_ENTRY_LEN]);
        let mut problems = Problems::default();
        assert_eq!(
            crew_entry_bytes(&mut problems, Some(exact)).map(|bytes| bytes.len()),
            Some(doxland_store::crews::PASTE_ENTRY_LEN)
        );
        assert_eq!(crew_entry_bytes(&mut problems, None), None);
        assert!(problems.is_empty());
        for refused in [
            crate::crypto::b64url(&[7; doxland_store::crews::PASTE_ENTRY_LEN - 1]),
            crate::crypto::b64url(&[7; doxland_store::crews::PASTE_ENTRY_LEN + 1]),
            "not base64url!".to_owned(),
            String::new(),
        ] {
            let mut problems = Problems::default();
            assert_eq!(crew_entry_bytes(&mut problems, Some(refused)), None);
            assert!(!problems.is_empty());
        }
    }

    #[test]
    fn revision_numbers_are_canonical() {
        assert_eq!(revision_number("1"), Some(1));
        assert_eq!(revision_number("99"), Some(99));
        assert_eq!(revision_number("100"), Some(100));
        for bad in ["0", "01", "101", "", "-1", "1.0", "1000", " 1", "+1"] {
            assert_eq!(revision_number(bad), None, "{bad}");
        }
    }

    fn ctx(surface: Surface) -> Ctx {
        Ctx {
            principal: Principal::Anon,
            ip: None,
            origin: None,
            onion: false,
            surface,
            rate: crate::principal::RateSlot::default(),
            page: None,
        }
    }

    #[test]
    fn edit_bodies_follow_the_surface_rules() {
        let internal = br#"{"base_revision":3,"title":"nginx notes","content":null,"syntax":"auto","display":"code","visibility":null,"expiry":"keep","message":"fix the listen line","e2e":null}"#;
        let input = parse_edit(internal, &ctx(Surface::Internal)).unwrap();
        assert_eq!(input.base_revision, 3);
        assert_eq!(input.syntax, Some(SyntaxChoice::Auto));
        assert_eq!(input.display, Some(Display::Code));
        let missing_display = br#"{"base_revision":3,"title":null,"content":null,"syntax":null,"visibility":null,"expiry":"keep","message":"","e2e":null}"#;
        assert!(parse_edit(missing_display, &ctx(Surface::Internal)).is_err());
        let kept = parse_edit(
            br#"{"base_revision":3,"title":null,"content":null,"syntax":null,"display":null,"visibility":null,"expiry":"keep","message":"","e2e":null}"#,
            &ctx(Surface::Internal),
        )
        .unwrap();
        assert_eq!(kept.display, None);
        assert_eq!(input.expiry, ExpiryChoice::Keep);
        assert!(parse_edit(br#"{"base_revision":3}"#, &ctx(Surface::Internal)).is_err());
        let public = parse_edit(br#"{"base_revision":3}"#, &ctx(Surface::Public)).unwrap();
        assert_eq!(public.title, None);
        assert!(public.message.is_empty());
        for bad in [
            br#"{"base_revision":0}"#.as_slice(),
            br#"{"base_revision":100}"#,
            br#"{"base_revision":3,"expiry":"forever"}"#,
            br#"{"base_revision":3,"message":"a\nb"}"#,
            br#"{"base_revision":3,"syntax":"klingon"}"#,
            br#"{"base_revision":3,"display":"html"}"#,
            br#"{"base_revision":3,"display":1}"#,
            br#"{"base_revision":3,"visibility":"secret"}"#,
            br#"{"base_revision":3,"extra":1}"#,
        ] {
            assert!(
                parse_edit(bad, &ctx(Surface::Public)).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let long = format!(r#"{{"base_revision":3,"message":"{}"}}"#, "m".repeat(201));
        assert!(parse_edit(long.as_bytes(), &ctx(Surface::Public)).is_err());
    }
}
