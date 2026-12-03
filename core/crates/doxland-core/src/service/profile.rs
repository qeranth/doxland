use doxland_store::social::{
    BadgeAward, Banner, BannerProblem, NewBanner, UserStats, check_banner,
};
use doxland_store::{
    BioResult, NewBio, Owner, PINS_MAX, PasteId, PasteMeta, Profile, StoreError, UserId,
};
use serde::Serialize;
use time::OffsetDateTime;
use unicode_normalization::UnicodeNormalization;

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::model::PasteOut;
use crate::principal::{Ctx, Principal};
use crate::ranks::{self, Ranks};
use crate::ratelimit::Class;
use crate::service::badges::BadgeOut;
use crate::service::channel::parse_paste_ids;
use crate::service::{changed, ensure_not_banned, limit_actor, ranks_of, traced};
use crate::state::AppState;
use crate::timefmt::ser;
use crate::validate;

const BIO_MAX_CHARS: usize = 500;

#[derive(Debug, Serialize)]
pub struct BioOut<'a> {
    text: &'a str,
    paste_id: &'a str,
    #[serde(serialize_with = "ser")]
    updated_at: OffsetDateTime,
}

#[derive(Debug, Serialize)]
pub struct StatsOut<'a> {
    pastes: i32,
    views: i64,
    reactions: i32,
    followers: i32,
    per_month: &'a [i32],
    top: Vec<PasteOut<'a>>,
}

#[derive(Debug, Serialize)]
pub struct BannerOut<'a> {
    text: Option<&'a str>,
    state: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ProfileOut<'a> {
    user_id: uuid::Uuid,
    rank: Option<&'static str>,
    bio: Option<BioOut<'a>>,
    pins: Vec<PasteOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bio_state: Option<&'static str>,
    stats: StatsOut<'a>,
    badges: Vec<BadgeOut>,
    banner: Option<BannerOut<'a>>,
}

#[derive(Debug)]
pub struct FullProfile {
    pub profile: Profile,
    pub stats: UserStats,
    pub badges: Vec<BadgeAward>,
    pub banner: Option<Banner>,
    pub ranks: Ranks,
}

impl<'a> ProfileOut<'a> {
    pub fn new(full: &'a FullProfile, ctx: &Ctx) -> ProfileOut<'a> {
        let profile = &full.profile;
        let ranks = Ranks::from_pairs([(profile.user_id, profile.rank)]);
        let insider = ctx.is_staff() || ctx.user_id() == Some(profile.user_id);
        ProfileOut {
            stats: StatsOut {
                pastes: full.stats.pastes,
                views: full.stats.views,
                reactions: full.stats.reactions,
                followers: full.stats.followers,
                per_month: &full.stats.per_month,
                top: full
                    .stats
                    .top
                    .iter()
                    .map(|meta| PasteOut::of(meta, ctx, &full.ranks))
                    .collect(),
            },
            badges: full.badges.iter().map(BadgeOut::new).collect(),
            banner: full.banner.as_ref().map(|banner| BannerOut {
                text: banner.text.as_deref(),
                state: banner.state.as_str(),
            }),
            user_id: profile.user_id.0,
            rank: ranks::shown(profile.rank),
            bio: profile.bio.as_ref().map(|bio| BioOut {
                text: &bio.text,
                paste_id: bio.paste_id.as_str(),
                updated_at: bio.updated_at,
            }),
            pins: profile
                .pins
                .iter()
                .map(|meta| PasteOut::of(meta, ctx, &ranks))
                .collect(),
            bio_state: insider.then_some(profile.bio_state.as_str()),
        }
    }
}

pub async fn profile(st: &AppState, ctx: &Ctx, user: UserId) -> Result<FullProfile, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let store = traced(st);
    let profile = store.profile(user, ctx.user_id(), ctx.is_staff()).await?;
    let stats = store.user_stats(user).await?;
    let badges = store.user_badges(user, true).await?;
    let banner = store.banner(user, ctx.user_id(), ctx.is_staff()).await?;
    let ranks = ranks_of(st, &stats.top).await;
    Ok(FullProfile {
        profile,
        stats,
        badges,
        banner,
        ranks,
    })
}

pub fn banner_text(raw: &str) -> Result<String, &'static str> {
    let text = raw.trim_end_matches('\n');
    check_banner(text).map_err(BannerProblem::code)?;
    Ok(text.to_owned())
}

fn parse_banner(body: &[u8]) -> Result<String, ApiError> {
    let mut obj = Obj::parse(body)?;
    let content = obj.string("content");
    let mut problems = obj.finish();
    let content = problems.clean(content, "content", banner_text);
    problems.check()?;
    content.ok_or_else(|| ApiError::validation(FieldErrors::new()))
}

async fn store_banner(
    st: &AppState,
    ctx: &Ctx,
    user: UserId,
    body: &[u8],
) -> Result<Banner, ApiError> {
    let owner = writer(ctx)?;
    if owner.id != user {
        return Err(ApiError::not_found());
    }
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ProfileWrite).await?;
    let content = parse_banner(body)?;
    let stored = traced(st)
        .set_banner(&NewBanner {
            owner,
            content,
            creator_ip_hash: ctx.ip,
        })
        .await?;
    changed(st, &stored.id).await;
    traced(st)
        .banner(user, Some(user), false)
        .await?
        .ok_or_else(ApiError::internal)
}

pub async fn set_banner(
    st: &AppState,
    ctx: &Ctx,
    user: UserId,
    body: &[u8],
) -> Result<Banner, ApiError> {
    let result = store_banner(st, ctx, user, body).await;
    written("banner", &result);
    result
}

async fn drop_banner(st: &AppState, ctx: &Ctx, user: UserId) -> Result<PasteId, ApiError> {
    let owner = writer(ctx)?;
    if owner.id != user {
        return Err(ApiError::not_found());
    }
    limit_actor(st, ctx, Class::ProfileWrite).await?;
    let id = traced(st).delete_banner(owner.id).await?;
    changed(st, &id).await;
    Ok(id)
}

pub async fn delete_banner(st: &AppState, ctx: &Ctx, user: UserId) -> Result<(), ApiError> {
    let result = drop_banner(st, ctx, user).await;
    written("banner", &result);
    result.map(|_| ())
}

fn writer(ctx: &Ctx) -> Result<Owner, ApiError> {
    match &ctx.principal {
        Principal::User(user) => Ok(Owner {
            id: user.id,
            name: user.name.clone(),
        }),
        Principal::Anon
        | Principal::Key(_)
        | Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => Err(ApiError::forbidden()),
    }
}

fn written(kind: &'static str, result: &Result<impl Sized, ApiError>) {
    let label = match result {
        Ok(_) => "ok",
        Err(error) if error.status().is_client_error() => "refused",
        Err(_) => "failed",
    };
    metrics::counter!("doxland_core_profile_writes_total", "kind" => kind, "result" => label)
        .increment(1);
}

pub fn bio_text(raw: &str) -> Result<String, &'static str> {
    let composed: String = raw.nfc().collect();
    let text = validate::text(&composed, 1, BIO_MAX_CHARS, true)?;
    if text.contains('\r') {
        return Err("invalid");
    }
    Ok(text)
}

fn parse_bio(body: &[u8]) -> Result<String, ApiError> {
    let mut obj = Obj::parse(body)?;
    let content = obj.string("content");
    let mut problems = obj.finish();
    let content = problems.clean(content, "content", bio_text);
    problems.check()?;
    content.ok_or_else(|| ApiError::validation(FieldErrors::new()))
}

async fn store_bio(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<BioResult, ApiError> {
    let owner = writer(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ProfileWrite).await?;
    let content = parse_bio(body)?;
    let stored = traced(st)
        .set_bio(&NewBio {
            owner,
            content,
            creator_ip_hash: ctx.ip,
        })
        .await?;
    changed(st, &stored.paste.id).await;
    Ok(stored)
}

pub async fn set_bio(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<BioResult, ApiError> {
    let result = store_bio(st, ctx, body).await;
    written("bio", &result);
    result
}

async fn drop_bio(st: &AppState, ctx: &Ctx) -> Result<PasteId, ApiError> {
    let owner = writer(ctx)?;
    limit_actor(st, ctx, Class::ProfileWrite).await?;
    let id = traced(st).delete_bio(owner.id).await?;
    changed(st, &id).await;
    Ok(id)
}

pub async fn delete_bio(st: &AppState, ctx: &Ctx) -> Result<(), ApiError> {
    let result = drop_bio(st, ctx).await;
    written("bio", &result);
    result.map(|_| ())
}

async fn store_pins(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Vec<PasteMeta>, ApiError> {
    let owner = writer(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ProfileWrite).await?;
    let ids = parse_paste_ids(body, 0, PINS_MAX)?;
    match traced(st).set_pins(owner.id, &ids).await {
        Ok(pins) => Ok(pins),
        Err(StoreError::Conflict("not_pinnable")) => {
            Err(ApiError::field("paste_ids", "not_pinnable"))
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn set_pins(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Vec<PasteMeta>, ApiError> {
    let result = store_pins(st, ctx, body).await;
    written("pins", &result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bios_are_trimmed_composed_text() {
        assert_eq!(bio_text("  hello\nworld  ").unwrap(), "hello\nworld");
        assert_eq!(bio_text("e\u{301}").unwrap(), "\u{e9}");
        assert_eq!(bio_text(&"a".repeat(500)).unwrap().len(), 500);
        assert_eq!(bio_text(&"a".repeat(501)).unwrap_err(), "too_long");
        assert_eq!(bio_text("   ").unwrap_err(), "required");
        assert_eq!(bio_text("a\u{0}b").unwrap_err(), "contains_nul");
        assert_eq!(bio_text("a\r\nb").unwrap_err(), "invalid");
        assert_eq!(bio_text("a\u{202E}b").unwrap_err(), "invalid");
        assert_eq!(bio_text("a\u{7}b").unwrap_err(), "invalid");
        assert_eq!(bio_text(&"\u{1F600}".repeat(500)).unwrap().len(), 2000);
    }

    #[test]
    fn banners_drop_trailing_newlines_and_keep_the_shape_rules() {
        assert_eq!(banner_text(" _\n|_|\n\n").unwrap(), " _\n|_|");
        assert_eq!(banner_text(&"x".repeat(81)).unwrap_err(), "too_wide");
        assert_eq!(
            banner_text(&vec!["x"; 13].join("\n")).unwrap_err(),
            "too_many_lines"
        );
        assert_eq!(banner_text("é").unwrap_err(), "invalid");
        assert!(parse_banner(br#"{"content":"x","y":1}"#).is_err());
    }

    #[test]
    fn bio_bodies_are_strict() {
        assert!(parse_bio(br#"{"content":"hi"}"#).is_ok());
        assert!(parse_bio(br#"{"content":"hi","x":1}"#).is_err());
        assert!(parse_bio(br#"{"content":null}"#).is_err());
        assert!(parse_bio(b"{}").is_err());
    }
}
