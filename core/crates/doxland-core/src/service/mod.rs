pub mod account;
pub mod appeals;
pub mod badges;
pub mod bookmarks;
pub mod bulk;
pub mod cards;
pub mod channel;
pub mod collections;
pub mod contests;
pub mod counts;
pub mod create;
pub mod detect;
pub mod diff;
pub mod directory;
pub mod discover;
pub mod display;
pub mod embed;
pub mod follows;
pub mod forks;
pub mod idempotency;
pub mod jobs;
pub mod moderation;
pub mod notes;
pub mod notify;
pub mod pastes;
pub mod pow;
pub mod profile;
pub mod ranks;
pub mod reactions;
pub mod revisions;
pub mod scanner;
pub mod search;
pub mod social;
pub mod social_jobs;
pub mod stats;
pub mod trending;
use std::collections::BTreeMap;

use bytes::Bytes;
use doxland_store::{
    BanSubject, Keyset, Mode, PageRequest, PasteId, PasteMeta, PasteStatus, Store, Tier, UserId,
    Visibility, decode_cursor, encode_cursor,
};
use serde_json::Value;
use time::OffsetDateTime;

use crate::cache::Reason;
use crate::error::ApiError;
use crate::model::{PasteOut, PublicPasteOut};
use crate::principal::{Ctx, Principal, Surface};
use crate::ranks::Ranks;
use crate::ratelimit::{self, Class, Limiter, Subject};
use crate::scope;
use crate::state::AppState;

pub const PAGE_LIMIT_MAX: u32 = 100;

#[derive(Debug, Clone, Default)]
pub struct QueryParams(BTreeMap<String, String>);

impl QueryParams {
    pub fn new(pairs: BTreeMap<String, String>) -> QueryParams {
        QueryParams(pairs)
    }

    pub fn take(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    pub fn finish(self) -> Result<(), ApiError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ApiError::bad_request())
        }
    }
}

#[derive(Debug, Clone)]
pub struct Call {
    pub ctx: Ctx,
    pub query: QueryParams,
    pub body: Bytes,
}

pub fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

pub fn traced(st: &AppState) -> Store {
    let mode = if scope::read_only() {
        Mode::Read
    } else {
        Mode::Write
    };
    st.store
        .scoped(scope::traceparent().as_deref(), scope::deadline(), mode)
}

pub async fn changed(st: &AppState, id: &PasteId) {
    st.cache.invalidate(id, Reason::Local).await;
    let shown = st.discover.get(&0).await.is_some_and(|home| {
        home.home
            .recent
            .iter()
            .chain(&home.home.trending)
            .chain(&home.best)
            .any(|meta| &meta.id == id)
    });
    if shown {
        st.discover.invalidate(&0).await;
    }
}

pub fn subject(ctx: &Ctx) -> Result<Subject, ApiError> {
    match &ctx.principal {
        Principal::User(user) => Ok(Subject::User(user.id)),
        Principal::Key(key) => Ok(Subject::Key(key.key_id)),
        Principal::Anon => ctx.ip.map(Subject::Ip).ok_or_else(ApiError::internal),
        Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => Err(ApiError::forbidden()),
    }
}

pub async fn tier_of(st: &AppState, ctx: &Ctx) -> Tier {
    match ctx.user_id() {
        Some(user) => st.ranks.tier(&traced(st), user).await,
        None => Tier::Guest,
    }
}

pub async fn writer_tier(st: &AppState, ctx: &Ctx) -> Result<Tier, ApiError> {
    match ctx.user_id() {
        Some(user) => Ok(st.ranks.exact(&traced(st), user).await?.tier()),
        None => Ok(Tier::Guest),
    }
}

pub async fn limiter<'a>(
    st: &'a AppState,
    ctx: &Ctx,
    class: Class,
    subject: &Subject,
) -> Limiter<'a> {
    let tier = if class.varies(subject) {
        tier_of(st, ctx).await
    } else {
        Tier::User
    };
    Limiter {
        valkey: &st.valkey,
        local: &st.local_limits,
        actor: ctx.actor_label(),
        tier,
    }
}

pub async fn limit(
    st: &AppState,
    ctx: &Ctx,
    class: Class,
    subject: Subject,
) -> Result<(), ApiError> {
    if crate::pages::covered(ctx, class, &subject) {
        return Ok(());
    }
    let limiter = limiter(st, ctx, class, &subject).await;
    match ratelimit::check(limiter, class, &subject).await {
        Ok(state) => {
            ctx.rate.record(state);
            Ok(())
        }
        Err((error, state)) => {
            ctx.rate.record(state);
            Err(error)
        }
    }
}

pub async fn limit_actor(st: &AppState, ctx: &Ctx, class: Class) -> Result<(), ApiError> {
    limit(st, ctx, class, subject(ctx)?).await
}

pub async fn ensure_not_banned(st: &AppState, ctx: &Ctx) -> Result<(), ApiError> {
    let mut subjects = Vec::with_capacity(2);
    if let Some(user) = ctx.user_id() {
        subjects.push(BanSubject::User(user));
    }
    if let Some(origin) = &ctx.origin {
        subjects.push(BanSubject::Ip(origin.ban));
    }
    if subjects.is_empty() {
        return Ok(());
    }
    if traced(st).active_ban(&subjects, now()).await?.is_some() {
        return Err(ApiError::banned());
    }
    Ok(())
}

pub async fn ranks_for(st: &AppState, users: Vec<UserId>) -> Ranks {
    let ranks = st.ranks.display(&traced(st), &users).await;
    ranks.with_refs(st.ranks.refs(st, &users).await)
}

pub fn ranks_of<'a>(
    st: &'a AppState,
    metas: impl IntoIterator<Item = &'a PasteMeta>,
) -> impl std::future::Future<Output = Ranks> + Send + 'a {
    ranks_for(
        st,
        metas.into_iter().filter_map(|meta| meta.owner_id).collect(),
    )
}

pub async fn paste_value(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Value {
    let ranks = ranks_of(st, [meta]).await;
    paste_value_ranked(st, ctx, meta, &ranks)
}

pub fn paste_value_ranked(st: &AppState, ctx: &Ctx, meta: &PasteMeta, ranks: &Ranks) -> Value {
    match ctx.surface {
        Surface::Internal => serde_json::to_value(PasteOut::of(meta, ctx, ranks)),
        Surface::Public => {
            serde_json::to_value(PublicPasteOut::of(meta, st.base_url(ctx), ctx, ranks))
        }
    }
    .unwrap_or_default()
}

pub fn is_expired(meta: &PasteMeta, at: OffsetDateTime) -> bool {
    meta.expires_at.is_some_and(|exp| exp <= at)
}

pub fn read_access(meta: &PasteMeta, ctx: &Ctx, at: OffsetDateTime) -> Result<(), ApiError> {
    read_access_as(meta, ctx, at, false)
}

pub async fn member_access(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<(), ApiError> {
    let member = meta.visibility == Visibility::Crew
        && !ctx.is_owner(meta)
        && !ctx.is_staff()
        && crate::crews::may_read(st, ctx, meta).await?;
    read_access_as(meta, ctx, now(), member)
}

fn read_access_as(
    meta: &PasteMeta,
    ctx: &Ctx,
    at: OffsetDateTime,
    member: bool,
) -> Result<(), ApiError> {
    let owner = ctx.is_owner(meta);
    let staff = ctx.is_staff();
    let closed = match meta.visibility {
        Visibility::Private => true,
        Visibility::Crew => !member,
        Visibility::Public | Visibility::Unlisted => false,
    };
    let hide_private = closed && !owner && !staff;
    let gone = |reason: &'static str| {
        if hide_private {
            ApiError::not_found()
        } else {
            ApiError::gone(reason)
        }
    };
    if meta.status == PasteStatus::Deleted {
        return Err(gone(meta.tombstone_reason.map_or("purged", |r| r.as_str())));
    }
    if is_expired(meta, at) {
        return Err(gone("expired"));
    }
    match meta.status {
        PasteStatus::Removed if staff => Ok(()),
        PasteStatus::Removed => Err(gone("removed")),
        PasteStatus::Hidden if owner || staff => Ok(()),
        PasteStatus::Hidden => Err(ApiError::not_found()),
        PasteStatus::Active | PasteStatus::Deleted if hide_private => Err(ApiError::not_found()),
        PasteStatus::Active | PasteStatus::Deleted => Ok(()),
    }
}

pub(crate) fn parse_limit(value: &str) -> Option<u32> {
    let canonical = !value.is_empty()
        && value.len() <= 3
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0');
    canonical
        .then(|| value.parse::<u32>().ok())
        .flatten()
        .filter(|n| (1..=PAGE_LIMIT_MAX).contains(n))
}

pub fn page_request(
    st: &AppState,
    query: &mut QueryParams,
    purpose: &str,
    default_limit: u32,
) -> Result<PageRequest, ApiError> {
    let limit = match query.take("limit") {
        None => default_limit,
        Some(value) => parse_limit(&value).ok_or_else(ApiError::bad_request)?,
    };
    let after = match query.take("after") {
        None => None,
        Some(value) if value.is_empty() => None,
        Some(value) => Some(
            decode_cursor(&st.cursor_key, purpose, &value)
                .map_err(|_| ApiError::invalid_cursor())?,
        ),
    };
    Ok(PageRequest { after, limit })
}

pub fn next_cursor(
    st: &AppState,
    purpose: &str,
    next: Option<&Keyset>,
) -> Result<Option<String>, ApiError> {
    next.map(|keyset| {
        encode_cursor(&st.cursor_key, purpose, keyset).map_err(|_| ApiError::internal())
    })
    .transpose()
}

pub fn audit_limit(query: &mut QueryParams) -> Result<(Option<i64>, u32), ApiError> {
    let limit = match query.take("limit") {
        None => 50,
        Some(value) => parse_limit(&value).ok_or_else(ApiError::bad_request)?,
    };
    let before = match query.take("before") {
        None => None,
        Some(value) if value.is_empty() => None,
        Some(value) => {
            let canonical = value.len() <= 19
                && value.bytes().all(|b| b.is_ascii_digit())
                && !value.starts_with('0');
            Some(
                canonical
                    .then(|| value.parse::<i64>().ok())
                    .flatten()
                    .ok_or_else(ApiError::bad_request)?,
            )
        }
    };
    Ok((before, limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_must_be_canonical_and_in_range() {
        assert_eq!(parse_limit("1"), Some(1));
        assert_eq!(parse_limit("100"), Some(100));
        for bad in ["0", "101", "01", "", "-1", "1.0", "1000", " 5"] {
            assert_eq!(parse_limit(bad), None, "{bad}");
        }
    }
}
