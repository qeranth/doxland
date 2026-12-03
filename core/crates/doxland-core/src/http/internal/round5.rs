use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post, put};
use doxland_store::UserId;
use serde::Serialize;

use super::{Need, Result, created, guard, ok};
use crate::error::no_content;
use crate::http::{PastePath, UuidPath};
use crate::model::{PageOut, PasteOut, RestrictionOut};
use crate::service::channel::{self, FactsOut, FeedOut};
use crate::service::{Call, profile, ranks, ranks_of};
use crate::state::AppState;
use crate::timefmt::ser;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/accounts/{id}/rank",
            g(Need::Pay, put(rank_push)),
        )
        .route(
            "/internal/v1/ranks/lookup",
            g(Need::AnonOrUser, post(rank_lookup)),
        )
        .route(
            "/internal/v1/ranks/limits",
            g(Need::AnonOrUser, get(rank_limits)),
        )
        .route(
            "/internal/v1/account/limits",
            g(Need::User, get(account_limits)),
        )
        .route(
            "/internal/v1/users/{id}/profile",
            g(Need::AnonOrUser, get(user_profile)),
        )
        .route("/internal/v1/account/bio", g(Need::User, put(bio_set)))
        .route(
            "/internal/v1/account/bio/delete",
            g(Need::User, post(bio_delete)),
        )
        .route("/internal/v1/account/pins", g(Need::User, put(pins_set)))
        .route(
            "/internal/v1/channel/feed",
            g(Need::Announcer, get(channel_feed)),
        )
        .route(
            "/internal/v1/channel/facts",
            g(Need::Announcer, post(channel_facts)),
        )
        .route(
            "/internal/v1/channel/recent",
            g(Need::Announcer, get(channel_recent)),
        )
        .route(
            "/internal/v1/scanner/verdicts",
            g(Need::Scanner, post(scanner_verdict)),
        )
        .route(
            "/internal/v1/mod/channel/pastes/{id}/suppress",
            g(Need::Staff, post(suppress)),
        )
        .route(
            "/internal/v1/mod/channel/pastes/{id}/unsuppress",
            g(Need::Staff, post(unsuppress)),
        )
        .route(
            "/internal/v1/mod/channel/restrictions",
            g(Need::Staff, get(restrictions).post(restrict)),
        )
        .route(
            "/internal/v1/mod/channel/restrictions/{id}/lift",
            g(Need::Staff, post(lift)),
        )
        .route(
            "/internal/v1/mod/channel/users/{id}",
            g(Need::Staff, get(user_restriction)),
        )
}

#[derive(Serialize)]
struct AppliedBody {
    applied: bool,
    version: i64,
}

async fn rank_push(
    State(st): State<AppState>,
    UuidPath(user): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let applied = ranks::push(&st, UserId(user), &call.body).await?;
    Ok(ok(&AppliedBody {
        applied: applied.applied,
        version: applied.version,
    }))
}

async fn rank_lookup(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&ranks::lookup(&st, &call.ctx, &call.body).await?))
}

async fn rank_limits(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&ranks::tiers(&st, &call.ctx).await?))
}

async fn account_limits(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&ranks::account_limits(&st, &call.ctx).await?))
}

async fn user_profile(
    State(st): State<AppState>,
    UuidPath(user): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let found = profile::profile(&st, &call.ctx, UserId(user)).await?;
    Ok(ok(&profile::ProfileOut::new(&found, &call.ctx)))
}

#[derive(Serialize)]
struct BioBody<'a> {
    paste_id: &'a str,
    bio_state: &'static str,
}

async fn bio_set(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let stored = profile::set_bio(&st, &call.ctx, &call.body).await?;
    Ok(ok(&BioBody {
        paste_id: stored.paste.id.as_str(),
        bio_state: stored.state.as_str(),
    }))
}

async fn bio_delete(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    profile::delete_bio(&st, &call.ctx).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct PinsBody<'a> {
    pins: Vec<PasteOut<'a>>,
}

async fn pins_set(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let pins = profile::set_pins(&st, &call.ctx, &call.body).await?;
    let ranks = ranks_of(&st, &pins).await;
    Ok(ok(&PinsBody {
        pins: pins
            .iter()
            .map(|meta| PasteOut::of(meta, &call.ctx, &ranks))
            .collect(),
    }))
}

async fn channel_feed(State(st): State<AppState>, call: Call) -> Result<Response> {
    let page = channel::feed(&st, call.query).await?;
    Ok(ok(&FeedOut::new(&page)))
}

#[derive(Serialize)]
struct FactsBody<'a> {
    items: Vec<FactsOut<'a>>,
}

async fn channel_facts(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let facts = channel::facts(&st, &call.body).await?;
    Ok(ok(&FactsBody {
        items: facts.iter().map(FactsOut::new).collect(),
    }))
}

#[derive(Serialize)]
struct RecentOut<'a> {
    paste_id: &'a str,
    #[serde(serialize_with = "ser")]
    created_at: time::OffsetDateTime,
}

async fn channel_recent(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = channel::recent(&st, call.query).await?;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|item| RecentOut {
                paste_id: item.paste_id.as_str(),
                created_at: item.created_at,
            })
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct StoredBody {
    stored: bool,
}

async fn scanner_verdict(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    channel::record_verdict(&st, &call.body).await?;
    Ok(ok(&StoredBody { stored: true }))
}

#[derive(Serialize)]
struct SuppressedBody {
    suppressed: bool,
}

async fn suppress(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    channel::suppress(&st, &call.ctx, &id, &call.body, true).await?;
    Ok(ok(&SuppressedBody { suppressed: true }))
}

async fn unsuppress(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    channel::suppress(&st, &call.ctx, &id, &call.body, false).await?;
    Ok(no_content())
}

async fn restrictions(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = channel::restrictions(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(RestrictionOut::new).collect(),
        next,
    }))
}

#[derive(Serialize)]
struct RestrictionBody<'a> {
    restriction: Option<RestrictionOut<'a>>,
}

async fn restrict(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let restriction = channel::restrict(&st, &call.ctx, &call.body).await?;
    Ok(created(&RestrictionBody {
        restriction: Some(RestrictionOut::new(&restriction)),
    }))
}

async fn lift(State(st): State<AppState>, UuidPath(id): UuidPath, call: Call) -> Result<Response> {
    call.query.finish()?;
    let restriction = channel::lift(&st, &call.ctx, id, &call.body).await?;
    Ok(ok(&RestrictionBody {
        restriction: Some(RestrictionOut::new(&restriction)),
    }))
}

async fn user_restriction(
    State(st): State<AppState>,
    UuidPath(user): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let found = channel::restriction_of(&st, &call.ctx, UserId(user)).await?;
    Ok(ok(&RestrictionBody {
        restriction: found.as_ref().map(RestrictionOut::new),
    }))
}
