use std::sync::Arc;

use bytes::Bytes;
use doxland_intel::View;
use doxland_store::{
    BlobHash, Display, Kind, Page, PasteId, PasteMeta, PasteStatus, PublicStats, StoreError,
    TombstoneReason, UserId,
};
use time::OffsetDateTime;

use crate::cache::{BlobEntry, cacheable};
use crate::error::ApiError;
use crate::intel::{self, Bounds, Shown, Source};
use crate::model::{GrantOut, ViewContent};
use crate::principal::{Ctx, Principal, Viewer};
use crate::ratelimit::{Class, Subject};
use crate::service::{
    QueryParams, changed, is_expired, limit, limit_actor, member_access, next_cursor, now,
    page_request, paste_value, read_access, traced, trending,
};
use crate::state::AppState;
use crate::tokens::{self, GrantCheck};

const VIEW_DEDUP_SECS: u64 = 3600;
const HOME_RECENT: u32 = 20;
pub const OWNER_UNIT: i32 = 0;

#[derive(Debug)]
pub struct Viewed {
    pub meta: PasteMeta,
    pub viewer: Viewer,
    pub content: ViewContent,
}

#[derive(Debug)]
pub struct Raw {
    pub meta: PasteMeta,
    pub viewer: Viewer,
    pub content: Arc<str>,
    pub frame: Option<Bytes>,
    pub cacheable: bool,
}

#[derive(Debug)]
pub struct Consumed {
    pub raw: Raw,
    pub grant: GrantOut,
}

pub fn bypasses_cache(ctx: &Ctx) -> bool {
    ctx.is_staff() || matches!(ctx.principal, Principal::Scanner)
}

pub async fn cached_meta(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PasteMeta, ApiError> {
    if bypasses_cache(ctx) {
        return Ok(traced(st).get_paste(id).await?);
    }
    Box::pin(st.cache.meta(id, || async {
        traced(st).get_paste(id).await.map_err(ApiError::from)
    }))
    .await
}

pub async fn readable(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PasteMeta, ApiError> {
    let meta = traced(st).get_paste(id).await?;
    member_access(st, ctx, &meta).await?;
    Ok(meta)
}

pub async fn readable_cached(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
) -> Result<PasteMeta, ApiError> {
    let meta = cached_meta(st, ctx, id).await?;
    member_access(st, ctx, &meta).await?;
    Ok(meta)
}

pub fn privileged(ctx: &Ctx, meta: &PasteMeta) -> bool {
    ctx.is_owner(meta) || ctx.is_staff()
}

#[derive(Debug)]
pub enum Blocked {
    Error(ApiError),
    Confirmation,
}

impl From<ApiError> for Blocked {
    fn from(error: ApiError) -> Blocked {
        Blocked::Error(error)
    }
}

pub async fn refusal(st: &AppState, ctx: &Ctx, meta: &PasteMeta, blocked: Blocked) -> ApiError {
    match blocked {
        Blocked::Error(error) => error,
        Blocked::Confirmation => confirmation_required(st, ctx, meta).await,
    }
}

pub async fn confirmation_required(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> ApiError {
    if meta.consumed_at.is_some() && !ctx.is_owner(meta) {
        return ApiError::gone(if meta.burn_after_read {
            "burned"
        } else {
            "view_limit"
        });
    }
    let paste = paste_value(st, ctx, meta).await;
    if meta.burn_after_read {
        ApiError::burn_confirmation_required(paste)
    } else {
        ApiError::view_confirmation_required(paste)
    }
}

pub fn grace_open(meta: &PasteMeta, at: OffsetDateTime) -> bool {
    meta.status == PasteStatus::Active
        && meta
            .consumed_at
            .is_none_or(|consumed| consumed > at - doxland_store::GRACE_WINDOW)
}

pub fn unit_matches(meta: &PasteMeta, ctx: &Ctx, unit: i32) -> bool {
    if unit == OWNER_UNIT {
        return ctx.is_owner(meta);
    }
    if meta.burn_after_read {
        unit == 1 && meta.consumed_at.is_some()
    } else {
        meta.max_views.is_some() && (1..=meta.views_consumed).contains(&unit)
    }
}

pub fn check_grant(st: &AppState, ctx: &Ctx, meta: &PasteMeta, grant: Option<&str>) -> bool {
    let Some(token) = grant else {
        return false;
    };
    let at = now();
    let check = tokens::verify_grant(
        &st.secrets.access_token_key,
        &meta.id,
        token,
        at.unix_timestamp(),
    );
    let valid = match check {
        GrantCheck::Valid(unit) => grace_open(meta, at) && unit_matches(meta, ctx, unit),
        GrantCheck::Expired | GrantCheck::Invalid => false,
    };
    let result = match check {
        GrantCheck::Valid(_) if !valid => "invalid",
        other => other.label(),
    };
    metrics::counter!("doxland_core_view_grants_total", "result" => result).increment(1);
    if !valid {
        tracing::info!(code = "view_grant_invalid", result, "view grant refused");
    }
    valid
}

fn gate(meta: &PasteMeta) -> Result<(), Blocked> {
    if meta.ephemeral() {
        return Err(Blocked::Confirmation);
    }
    Ok(())
}

pub async fn cached_content(
    st: &AppState,
    paste: &PasteId,
    hash: &BlobHash,
) -> Result<Arc<BlobEntry>, ApiError> {
    Box::pin(st.cache.blob(hash, async {
        traced(st)
            .read_blob(paste, hash)
            .await
            .map(|blob| BlobEntry::new(blob.content, blob.frame))
            .map_err(ApiError::from)
    }))
    .await
}

async fn stored_content(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    check: impl Fn(&PasteMeta) -> Result<(), Blocked>,
) -> Result<Raw, ApiError> {
    let blob = traced(st).read_paste_blob(id).await?;
    member_access(st, ctx, &blob.meta).await?;
    if let Err(blocked) = check(&blob.meta) {
        return Err(refusal(st, ctx, &blob.meta, blocked).await);
    }
    Ok(Raw {
        viewer: ctx.viewer(&blob.meta),
        cacheable: cacheable(&blob.meta, now()),
        meta: blob.meta,
        content: Arc::from(blob.content),
        frame: Some(Bytes::from(blob.frame)),
    })
}

async fn load_content(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<Raw, ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    fetch_content(st, ctx, id).await
}

pub async fn fetch_content(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<Raw, ApiError> {
    let meta = readable_cached(st, ctx, id).await?;
    if let Err(blocked) = gate(&meta) {
        return Err(refusal(st, ctx, &meta, blocked).await);
    }
    if !bypasses_cache(ctx)
        && st.cache.enabled()
        && cacheable(&meta, now())
        && let Some(hash) = meta.blob_hash
    {
        match cached_content(st, &meta.id, &hash).await {
            Ok(entry) => {
                return Ok(Raw {
                    viewer: ctx.viewer(&meta),
                    meta,
                    content: Arc::clone(&entry.content),
                    frame: Some(entry.frame.clone()),
                    cacheable: true,
                });
            }
            Err(error) if error.code() == "not_found" => {}
            Err(error) => return Err(error),
        }
    }
    stored_content(st, ctx, id, gate).await
}

async fn granted_content(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    grant: &str,
) -> Result<Raw, ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let meta = readable(st, ctx, id).await?;
    if !meta.ephemeral() {
        return fetch_content(st, ctx, id).await;
    }
    if !check_grant(st, ctx, &meta, Some(grant)) {
        return Err(confirmation_required(st, ctx, &meta).await);
    }
    stored_content(st, ctx, id, |meta| {
        if grace_open(meta, now()) {
            Ok(())
        } else {
            Err(Blocked::Error(ApiError::gone(if meta.burn_after_read {
                TombstoneReason::Burned.as_str()
            } else {
                TombstoneReason::ViewLimit.as_str()
            })))
        }
    })
    .await
}

#[derive(Debug, Clone, Copy)]
pub struct Showing<'a> {
    pub blob: Option<BlobHash>,
    pub title: &'a str,
    pub syntax: &'a str,
    pub display: Display,
    pub encrypted: bool,
    pub shareable: bool,
}

impl<'a> Showing<'a> {
    pub fn of(meta: &'a PasteMeta) -> Showing<'a> {
        Showing {
            blob: meta.blob_hash,
            title: &meta.title,
            syntax: &meta.syntax,
            display: meta.display,
            encrypted: meta.encrypted,
            shareable: !meta.ephemeral(),
        }
    }
}

pub fn default_view(display: Display) -> View {
    match display {
        Display::Auto => View::Auto,
        Display::Text => View::Text,
        Display::Code => View::Code,
    }
}

pub fn view_param(raw: Option<&str>) -> Result<Option<View>, ApiError> {
    match raw {
        None | Some("") => Ok(None),
        Some(value) => View::parse(value)
            .map(Some)
            .ok_or_else(ApiError::bad_request),
    }
}

pub fn kind_param(raw: Option<&str>) -> Result<Option<Kind>, ApiError> {
    match raw {
        None | Some("") => Ok(None),
        Some(value) => Kind::parse(value)
            .map(Some)
            .map_err(|_| ApiError::bad_request()),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Rendering {
    pub source: Source,
    pub view: Option<View>,
    pub bounds: Bounds,
}

pub async fn render_parts(
    st: &AppState,
    showing: &Showing<'_>,
    content: Arc<str>,
    rendering: Rendering,
) -> (ViewContent, bool) {
    if showing.encrypted {
        return (ViewContent::encrypted(content.to_string()), false);
    }
    let rendered = intel::document(
        st,
        Shown {
            source: rendering.source,
            blob: showing.blob,
            content: &content,
            title: showing.title,
            view: rendering
                .view
                .unwrap_or_else(|| default_view(showing.display)),
            syntax: (showing.display == Display::Code).then_some(showing.syntax),
            bounds: rendering.bounds,
            cacheable: showing.shareable,
        },
    )
    .await;
    let truncated = rendered.truncated;
    (ViewContent::document(rendered), truncated)
}

pub async fn render(
    st: &AppState,
    meta: &PasteMeta,
    content: Arc<str>,
    view: Option<View>,
) -> ViewContent {
    render_parts(
        st,
        &Showing::of(meta),
        content,
        Rendering {
            source: Source::View,
            view,
            bounds: intel::PAGE,
        },
    )
    .await
    .0
}

pub async fn viewer_for(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<Viewer, ApiError> {
    let mut viewer = ctx.viewer(meta);
    if let (true, Some(user)) = (ctx.is_user(), ctx.user_id())
        && meta.status != PasteStatus::Deleted
    {
        viewer.bookmarked = traced(st).is_bookmarked(user, &meta.id).await?;
    }
    Ok(viewer)
}

pub async fn view(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    grant: Option<&str>,
    view: Option<View>,
) -> Result<Viewed, ApiError> {
    let raw = match grant {
        Some(grant) => granted_content(st, ctx, id, grant).await?,
        None => load_content(st, ctx, id).await?,
    };
    let rendered = render(st, &raw.meta, Arc::clone(&raw.content), view).await;
    let viewer = viewer_for(st, ctx, &raw.meta).await?;
    if !raw.meta.ephemeral() {
        count_view(st, ctx, &raw.meta).await;
        trending::track(st, ctx, &raw.meta).await;
    }
    Ok(Viewed {
        viewer,
        meta: raw.meta,
        content: rendered,
    })
}

pub async fn content(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<Raw, ApiError> {
    load_content(st, ctx, id).await
}

pub async fn meta(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<(PasteMeta, Viewer), ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let meta = readable_cached(st, ctx, id).await?;
    let viewer = viewer_for(st, ctx, &meta).await?;
    Ok((meta, viewer))
}

pub fn grant_out(st: &AppState, meta: &PasteMeta, unit: i32) -> GrantOut {
    let expires_at = now() + time::Duration::seconds(tokens::GRANT_TTL_SECS);
    GrantOut {
        token: tokens::view_grant(
            &st.secrets.access_token_key,
            &meta.id,
            unit,
            expires_at.unix_timestamp(),
        ),
        expires_at,
        views_left: meta.views_left(),
    }
}

fn presented_grant(token: &str) -> Option<GrantOut> {
    let exp = token
        .strip_prefix("vg1.")
        .and_then(|rest| rest.split('.').next())
        .and_then(|exp| exp.parse::<i64>().ok())
        .and_then(|exp| OffsetDateTime::from_unix_timestamp(exp).ok())?;
    Some(GrantOut {
        token: token.to_owned(),
        expires_at: exp,
        views_left: None,
    })
}

fn kind_label(meta: &PasteMeta) -> &'static str {
    if meta.burn_after_read {
        "burn"
    } else {
        "limit"
    }
}

async fn repeat(st: &AppState, ctx: &Ctx, id: &PasteId, token: &str) -> Result<Consumed, ApiError> {
    let raw = stored_content(st, ctx, id, |meta| {
        if grace_open(meta, now()) {
            Ok(())
        } else {
            Err(Blocked::Error(ApiError::gone(if meta.burn_after_read {
                TombstoneReason::Burned.as_str()
            } else {
                TombstoneReason::ViewLimit.as_str()
            })))
        }
    })
    .await?;
    let mut grant = presented_grant(token).ok_or_else(ApiError::internal)?;
    grant.views_left = raw.meta.views_left();
    Ok(Consumed { raw, grant })
}

pub async fn consume(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    grant: Option<&str>,
) -> Result<Consumed, ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let meta = readable(st, ctx, id).await?;
    if !meta.ephemeral() {
        return Err(ApiError::conflict("not_burn_after_read"));
    }
    if let Some(token) = grant
        && check_grant(st, ctx, &meta, Some(token))
    {
        return repeat(st, ctx, id, token).await;
    }
    if ctx.is_owner(&meta) {
        let raw = stored_content(st, ctx, id, |_| Ok(())).await?;
        let grant = grant_out(st, &raw.meta, OWNER_UNIT);
        return Ok(Consumed { raw, grant });
    }
    let ip = ctx.ip.ok_or_else(ApiError::internal)?;
    limit(
        st,
        ctx,
        Class::PasteConsume,
        Subject::PasteIp(id.clone(), ip),
    )
    .await?;
    let kind = kind_label(&meta);
    let consumed = traced(st).consume(id).await;
    let consumed = match consumed {
        Ok(consumed) => consumed,
        Err(error) => {
            if matches!(error, StoreError::Gone(_)) {
                metrics::counter!("doxland_core_consumed_total", "kind" => kind, "result" => "gone")
                    .increment(1);
            }
            return Err(error.into());
        }
    };
    changed(st, id).await;
    metrics::counter!(
        "doxland_core_consumed_total",
        "kind" => kind,
        "result" => if consumed.last { "final" } else { "unit" }
    )
    .increment(1);
    let meta = consumed.content.meta;
    count_view(st, ctx, &meta).await;
    let grant = grant_out(st, &meta, consumed.unit);
    Ok(Consumed {
        raw: Raw {
            viewer: ctx.viewer(&meta),
            meta,
            content: Arc::from(consumed.content.content),
            frame: None,
            cacheable: false,
        },
        grant,
    })
}

fn deletable(meta: &PasteMeta) -> Result<(), ApiError> {
    if meta.status == PasteStatus::Deleted {
        return Err(ApiError::gone(
            meta.tombstone_reason.map_or("purged", |r| r.as_str()),
        ));
    }
    if is_expired(meta, now()) {
        return Err(ApiError::gone("expired"));
    }
    if meta.status == PasteStatus::Removed {
        return Err(ApiError::gone("removed"));
    }
    Ok(())
}

async fn token_deletes(
    st: &AppState,
    id: &PasteId,
    meta: &PasteMeta,
    token: &str,
) -> Result<bool, ApiError> {
    if meta.owner_id.is_some() || !tokens::delete_token_well_formed(token) {
        return Ok(false);
    }
    let secrets = traced(st).get_paste_secrets(id).await?;
    Ok(secrets.delete_token_hash.is_some_and(|stored| {
        tokens::token_matches(&st.secrets.delete_token_pepper, token, &stored)
    }))
}

pub async fn delete(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    token: Option<&str>,
) -> Result<(), ApiError> {
    limit_actor(st, ctx, Class::PasteDelete).await?;
    let meta = traced(st).get_paste(id).await?;
    let visible = read_access(&meta, ctx, now());
    let reason = if ctx.is_owner(&meta) {
        visible?;
        deletable(&meta)?;
        TombstoneReason::Owner
    } else if meta.owner_id.is_none()
        && let Some(token) = token
    {
        if !token_deletes(st, id, &meta, token).await? {
            visible?;
            metrics::counter!("doxland_core_delete_token_failures_total").increment(1);
            return Err(ApiError::delete_token_invalid());
        }
        deletable(&meta)?;
        TombstoneReason::Token
    } else {
        visible?;
        return Err(ApiError::forbidden());
    };
    let deleted = traced(st).delete_paste(id, reason).await;
    changed(st, id).await;
    deleted?;
    metrics::counter!("doxland_core_pastes_deleted_total", "reason" => reason.as_str())
        .increment(1);
    Ok(())
}

fn viewer_key(ctx: &Ctx) -> Option<String> {
    match (&ctx.principal, ctx.ip) {
        (Principal::User(user), _) => Some(user.id.0.to_string()),
        (Principal::Key(key), _) => Some(key.owner.id.0.to_string()),
        (Principal::Anon, Some(ip)) => Some(ip.to_hex()),
        _ => None,
    }
}

pub async fn count_view(st: &AppState, ctx: &Ctx, meta: &PasteMeta) {
    if privileged(ctx, meta) {
        return;
    }
    let Some(viewer) = viewer_key(ctx) else {
        return;
    };
    if !st.valkey.is_up() {
        metrics::counter!("doxland_core_views_dropped_total").increment(1);
        return;
    }
    let seen = st.valkey.key(&format!("viewseen:{}:{viewer}", meta.id));
    let pending = st.valkey.key("views:pending");
    if st
        .valkey
        .count_view(&seen, &pending, meta.id.as_str(), VIEW_DEDUP_SECS)
        .await
        .is_err()
    {
        metrics::counter!("doxland_core_views_dropped_total").increment(1);
        tracing::warn!(kind = "view_count", "view not counted");
    }
}

pub async fn home(st: &AppState, ctx: &Ctx) -> Result<(Vec<PasteMeta>, Vec<PasteMeta>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let store = traced(st);
    let (pinned, recent) = tokio::join!(store.pinned(), store.recent_public(HOME_RECENT));
    Ok((pinned?, recent?))
}

pub fn archive_purpose(kind: Option<Kind>) -> String {
    match kind {
        None => "archive".to_owned(),
        Some(kind) => format!("archive:kind:{kind}"),
    }
}

pub async fn archive(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<PasteMeta>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let kind = kind_param(query.take("kind").as_deref())?;
    let purpose = archive_purpose(kind);
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).archive(kind, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn user_pastes(
    st: &AppState,
    ctx: &Ctx,
    owner: UserId,
    mut query: QueryParams,
    default_limit: u32,
) -> Result<(Page<PasteMeta>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let include_all = ctx.user_id() == Some(owner) || ctx.is_staff();
    let purpose = format!(
        "user:{}:{}",
        owner.0,
        if include_all { "all" } else { "public" }
    );
    let page = page_request(st, &mut query, &purpose, default_limit)?;
    query.finish()?;
    let result = traced(st).user_pastes(owner, include_all, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn stats(st: &AppState) -> Result<PublicStats, ApiError> {
    Ok(traced(st).public_stats().await?)
}

#[cfg(test)]
mod tests {
    use doxland_store::{IpHash, Role, Username};
    use uuid::Uuid;

    use super::*;
    use crate::principal::{RateSlot, Surface, UserPrincipal};

    fn ctx(principal: Principal) -> Ctx {
        Ctx {
            principal,
            ip: Some(IpHash([3; 16])),
            origin: None,
            onion: false,
            surface: Surface::Internal,
            rate: RateSlot::default(),
            page: None,
        }
    }

    fn user(role: Role) -> Principal {
        Principal::User(UserPrincipal {
            id: UserId(Uuid::nil()),
            name: Username::parse("someone").unwrap(),
            role,
        })
    }

    #[test]
    fn a_verified_grant_is_presented_back_with_its_own_expiry() {
        let key = crate::secret::Secret32::from_hex(&"5a".repeat(32)).unwrap();
        let id = PasteId::parse("Ab3dE5gH9jK1").unwrap();
        let token = crate::tokens::view_grant(&key, &id, 2, 1_800_000_000);
        let grant = presented_grant(&token).unwrap();
        assert_eq!(grant.expires_at.unix_timestamp(), 1_800_000_000);
        assert_eq!(grant.token, token);
        assert_eq!(grant.views_left, None);
        for malformed in [
            "",
            "vg1.",
            "vg2.1800000000.2.x",
            "vg1.x.2.y",
            "vg1.99999999999999999999.2.y",
        ] {
            assert!(presented_grant(malformed).is_none(), "{malformed}");
        }
    }

    #[test]
    fn staff_and_the_scanner_never_read_through_the_cache() {
        assert!(!bypasses_cache(&ctx(Principal::Anon)));
        assert!(!bypasses_cache(&ctx(user(Role::User))));
        assert!(bypasses_cache(&ctx(user(Role::Moderator))));
        assert!(bypasses_cache(&ctx(user(Role::Admin))));
        assert!(bypasses_cache(&ctx(Principal::Scanner)));
    }

    #[test]
    fn views_and_kinds_come_from_closed_lists() {
        assert_eq!(view_param(None).unwrap(), None);
        assert_eq!(view_param(Some("")).unwrap(), None);
        assert_eq!(view_param(Some("code")).unwrap(), Some(View::Code));
        for bad in ["Code", "html", "auto ", "raw", "text\0"] {
            assert!(view_param(Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(kind_param(Some("art")).unwrap(), Some(Kind::Art));
        for bad in ["person", "TEXT", "dox", "code,text"] {
            assert!(kind_param(Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(archive_purpose(None), "archive");
        assert_eq!(archive_purpose(Some(Kind::Log)), "archive:kind:log");
        assert_eq!(default_view(Display::Auto), View::Auto);
        assert_eq!(default_view(Display::Text), View::Text);
        assert_eq!(default_view(Display::Code), View::Code);
    }

    #[test]
    fn view_counting_identifies_each_viewer_once() {
        assert_eq!(viewer_key(&ctx(Principal::Anon)).unwrap(), "03".repeat(16));
        assert_eq!(
            viewer_key(&ctx(user(Role::User))).unwrap(),
            Uuid::nil().to_string()
        );
        assert_eq!(viewer_key(&ctx(Principal::Scanner)), None);
        let mut anon_without_ip = ctx(Principal::Anon);
        anon_without_ip.ip = None;
        assert_eq!(viewer_key(&anon_without_ip), None);
    }
}
