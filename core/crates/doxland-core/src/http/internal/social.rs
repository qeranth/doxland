use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use doxland_store::social::{RelatedUser, Week};
use doxland_store::{PasteId, UserId};
use serde::Serialize;
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::{Need, Result, created, guard, ok};
use crate::error::{ApiError, no_content};
use crate::http::{PastePath, UuidPath};
use crate::model::{PageOut, ReactionsOut, SocialPasteOut, ThreadCommentOut};
use crate::principal::{Ctx, Principal};
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::badges::{self, BadgeOut};
use crate::service::contests::{self, SummaryOut, week_path};
use crate::service::discover::{self, Extras};
use crate::service::follows::{self, Side};
use crate::service::notify::{self, Audience, NotificationOut, PrefsOut};
use crate::service::{
    Call, cards, directory, limit_actor, now, profile, ranks_for, reactions, social, traced,
};
use crate::state::AppState;
use crate::timefmt::ser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    Directory,
    Notifier,
    Cards,
}

#[derive(Debug, Clone)]
struct ServiceGuard {
    service: Service,
    permits: Option<Arc<Semaphore>>,
}

fn admitted(service: Service, ctx: &Ctx) -> bool {
    matches!(
        (service, &ctx.principal),
        (Service::Directory, Principal::Directory)
            | (Service::Notifier, Principal::Notifier)
            | (Service::Cards, Principal::Cards)
    )
}

async fn enforce(State(guard): State<ServiceGuard>, request: Request, next: Next) -> Response {
    let Some(ctx) = request
        .extensions()
        .get::<Call>()
        .map(|call| call.ctx.clone())
    else {
        return ApiError::internal().into_response();
    };
    if !admitted(guard.service, &ctx) {
        return ApiError::forbidden().into_response();
    }
    match &guard.permits {
        Some(permits) => match Arc::clone(permits).try_acquire_owned() {
            Ok(permit) => {
                let response = next.run(request).await;
                drop(permit);
                response
            }
            Err(_) => ApiError::overloaded().into_response(),
        },
        None => next.run(request).await,
    }
}

fn service(
    state: &AppState,
    service: Service,
    router: MethodRouter<AppState>,
) -> MethodRouter<AppState> {
    let permits = match service {
        Service::Directory => None,
        Service::Notifier => Some(Arc::clone(&state.notifier)),
        Service::Cards => Some(Arc::clone(&state.cards)),
    };
    router.route_layer(from_fn_with_state(
        ServiceGuard { service, permits },
        enforce,
    ))
}

pub fn comment_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new().route(
        "/internal/v1/pastes/{id}/comments",
        g(Need::AnonOrUser, get(comments_list)).merge(g(Need::User, post(comments_add))),
    )
}

pub fn routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .merge(discovery_routes(state))
        .merge(graph_routes(state))
        .merge(inbox_routes(state))
        .merge(contest_routes(state))
        .merge(service_routes(state))
}

fn discovery_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/discover/home",
            g(Need::AnonOrUser, get(discover_home)),
        )
        .route(
            "/internal/v1/discover/recent",
            g(Need::AnonOrUser, get(discover_recent)),
        )
        .route(
            "/internal/v1/discover/following",
            g(Need::User, get(discover_following)),
        )
        .route(
            "/internal/v1/discover/random",
            g(Need::AnonOrUser, get(discover_random)),
        )
        .route(
            "/internal/v1/pastes/{id}/next",
            g(Need::AnonOrUser, get(paste_next)),
        )
        .route(
            "/internal/v1/pastes/{id}/similar",
            g(Need::AnonOrUser, get(paste_similar)),
        )
        .route(
            "/internal/v1/pastes/{id}/peek",
            g(Need::AnonOrUser, get(paste_peek)),
        )
        .route("/internal/v1/best", g(Need::AnonOrUser, get(best)))
        .route(
            "/internal/v1/pastes/{id}/reactions",
            g(Need::User, post(react_paste)),
        )
        .route(
            "/internal/v1/comments/{id}/reactions",
            g(Need::User, post(react_comment)),
        )
}

fn graph_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/users/{id}/follow",
            g(Need::User, post(follow)),
        )
        .route(
            "/internal/v1/users/{id}/followers",
            g(Need::User, get(followers)),
        )
        .route(
            "/internal/v1/users/{id}/following",
            g(Need::User, get(following)),
        )
        .route("/internal/v1/users/{id}/block", g(Need::User, post(block)))
        .route("/internal/v1/me/blocks", g(Need::User, get(my_blocks)))
        .route(
            "/internal/v1/users/{id}/relation",
            g(Need::User, get(relation)),
        )
        .route(
            "/internal/v1/users/{id}/badges",
            g(Need::User, get(own_badges)),
        )
        .route(
            "/internal/v1/users/{id}/banner",
            g(Need::User, post(set_banner)),
        )
        .route(
            "/internal/v1/users/{id}/banner/delete",
            g(Need::User, post(delete_banner)),
        )
}

fn inbox_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route("/internal/v1/notifications", g(Need::User, get(inbox)))
        .route(
            "/internal/v1/notifications/count",
            g(Need::User, get(inbox_count)),
        )
        .route(
            "/internal/v1/notifications/read",
            g(Need::User, post(inbox_read)),
        )
        .route(
            "/internal/v1/notifications/prefs",
            g(Need::User, get(prefs).post(set_prefs)),
        )
}

fn contest_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/contests",
            g(Need::AnonOrUser, get(contest_list)),
        )
        .route(
            "/internal/v1/contests/current",
            g(Need::AnonOrUser, get(contest_current)),
        )
        .route(
            "/internal/v1/contests/{week}",
            g(Need::AnonOrUser, get(contest_week)),
        )
        .route(
            "/internal/v1/contests/{week}/entries",
            g(Need::User, post(contest_enter)),
        )
        .route(
            "/internal/v1/contests/{week}/entries/withdraw",
            g(Need::User, post(contest_withdraw)),
        )
        .route(
            "/internal/v1/contests/{week}/votes",
            g(Need::User, post(contest_vote)),
        )
        .route(
            "/internal/v1/mod/contests/{week}",
            g(Need::Staff, get(mod_contest)),
        )
        .route(
            "/internal/v1/mod/contests/{week}/theme",
            g(Need::Staff, post(mod_theme)),
        )
        .route(
            "/internal/v1/mod/contests/{week}/entries/{id}/disqualify",
            g(Need::Staff, post(mod_disqualify)),
        )
        .route(
            "/internal/v1/mod/contests/{week}/entries/{id}/requalify",
            g(Need::Staff, post(mod_requalify)),
        )
        .route(
            "/internal/v1/mod/contests/{week}/votes",
            g(Need::Staff, post(mod_votes)),
        )
        .route(
            "/internal/v1/mod/users/{id}/badges/{badge}/revoke",
            g(Need::Admin, post(mod_revoke_badge)),
        )
}

fn service_routes(state: &AppState) -> Router<AppState> {
    let s = |kind: Service, router: MethodRouter<AppState>| service(state, kind, router);
    Router::new()
        .route(
            "/internal/v1/users/directory",
            s(Service::Directory, post(directory_push)),
        )
        .route(
            "/internal/v1/notify/links",
            s(Service::Notifier, post(notify_link)),
        )
        .route(
            "/internal/v1/notify/telegram",
            s(Service::Notifier, get(notify_telegram)),
        )
        .route(
            "/internal/v1/notify/telegram/ack",
            s(Service::Notifier, post(notify_ack)),
        )
        .route(
            "/internal/v1/cards/pastes/{id}",
            s(Service::Cards, get(card_paste)),
        )
        .route(
            "/internal/v1/cards/users/{username}",
            s(Service::Cards, get(card_user)),
        )
}

pub(crate) async fn comment_ranks(
    st: &AppState,
    views: &[doxland_store::social::CommentView],
) -> Ranks {
    ranks_for(
        st,
        views
            .iter()
            .map(|view| view.threaded.comment.author_id)
            .collect(),
    )
    .await
}

async fn comments_list(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    let (page, next) = social::comment_page(&st, &call.ctx, &id, call.query).await?;
    let ranks = comment_ranks(&st, &page.items).await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|view| ThreadCommentOut::new(view, &ranks))
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct CommentBody<'a> {
    comment: ThreadCommentOut<'a>,
}

async fn comments_add(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let view = social::post_comment(&st, &call.ctx, &id, &call.body).await?;
    let ranks = comment_ranks(&st, std::slice::from_ref(&view)).await;
    Ok(created(&CommentBody {
        comment: ThreadCommentOut::new(&view, &ranks),
    }))
}

async fn directory_push(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let applied = directory::push(&st, &call.body).await?;
    Ok(ok(
        &serde_json::json!({"applied": applied.applied, "version": applied.version}),
    ))
}

#[derive(Serialize)]
struct HomeBody<'a> {
    recent: Vec<SocialPasteOut<'a>>,
    trending: Vec<SocialPasteOut<'a>>,
    best: Vec<SocialPasteOut<'a>>,
    contest: Option<discover::HomeContestOut>,
}

async fn discover_home(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let entry = st
        .discover
        .entry(0)
        .or_try_insert_with(fresh_home(&st))
        .await
        .map_err(|error| (*error).clone())?;
    let result = if entry.is_fresh() { "miss" } else { "hit" };
    metrics::counter!("doxland_core_discover_cache_total", "result" => result).increment(1);
    let home = entry.into_value();
    let extras = &home.extras;
    Ok(ok(&HomeBody {
        recent: extras.list(&home.home.recent, &call.ctx),
        trending: extras.list(&home.home.trending, &call.ctx),
        best: extras.list(&home.best, &call.ctx),
        contest: home.contest(),
    }))
}

async fn fresh_home(st: &AppState) -> Result<Arc<discover::Home>> {
    let at = now();
    let store = traced(st);
    let (home, best) = tokio::try_join!(
        store.discover_home(at),
        store.best_of_week(Week::containing(at), at),
    )?;
    let best: Vec<doxland_store::PasteMeta> = best
        .items
        .into_iter()
        .take(discover::HOME_BEST)
        .map(|item| item.paste)
        .collect();
    let extras = Extras::load(st, home.recent.iter().chain(&home.trending).chain(&best)).await?;
    Ok(Arc::new(discover::Home { home, best, extras }))
}

async fn paste_page(
    st: &AppState,
    ctx: &Ctx,
    page: &doxland_store::Page<doxland_store::PasteMeta>,
    next: Option<String>,
) -> Result<Response> {
    let extras = Extras::load(st, &page.items).await?;
    Ok(ok(&PageOut {
        items: extras.list(&page.items, ctx),
        next,
    }))
}

async fn discover_recent(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = discover::recent(&st, &call.ctx, call.query).await?;
    paste_page(&st, &call.ctx, &page, next).await
}

async fn discover_following(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = discover::following(&st, &call.ctx, call.query).await?;
    paste_page(&st, &call.ctx, &page, next).await
}

#[derive(Serialize)]
struct IdBody<'a> {
    id: &'a str,
}

async fn discover_random(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let id = discover::random(&st, &call.ctx).await?;
    Ok(ok(&IdBody { id: id.as_str() }))
}

async fn paste_next(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let next = discover::next(&st, &call.ctx, &id).await?;
    Ok(ok(&IdBody { id: next.as_str() }))
}

#[derive(Serialize)]
struct ItemsBody<T: Serialize> {
    items: Vec<T>,
}

async fn paste_similar(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let items = discover::similar(&st, &call.ctx, &id).await?;
    let extras = Extras::load(&st, &items).await?;
    Ok(ok(&ItemsBody {
        items: extras.list(&items, &call.ctx),
    }))
}

async fn paste_peek(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&discover::peek(&st, &call.ctx, &id).await?))
}

async fn best(State(st): State<AppState>, call: Call) -> Result<Response> {
    let best = discover::best(&st, &call.ctx, call.query).await?;
    Ok(ok(&best.out(&call.ctx)))
}

async fn react_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let state = reactions::paste(&st, &call.ctx, &id, &call.body).await?;
    Ok(ok(&ReactionsOut::new(&state)))
}

async fn react_comment(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let state = reactions::comment(&st, &call.ctx, id, &call.body).await?;
    Ok(ok(&ReactionsOut::new(&state)))
}

async fn follow(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let state = follows::follow(&st, &call.ctx, UserId(id), &call.body).await?;
    Ok(ok(
        &serde_json::json!({"following": state.following, "followers": state.followers}),
    ))
}

#[derive(Serialize)]
struct RelatedOut<'a> {
    user_id: Uuid,
    username: &'a str,
    rank: Option<&'static str>,
    #[serde(serialize_with = "ser")]
    since: OffsetDateTime,
}

#[derive(Serialize)]
struct BlockedOut<'a> {
    user_id: Uuid,
    username: &'a str,
    #[serde(serialize_with = "ser")]
    since: OffsetDateTime,
}

async fn related_page(
    st: &AppState,
    page: &doxland_store::Page<RelatedUser>,
    next: Option<String>,
) -> Result<Response> {
    let ranks: Ranks = ranks_for(st, page.items.iter().map(|u| u.user_id).collect()).await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|user| RelatedOut {
                user_id: user.user_id.0,
                username: user.username.as_str(),
                rank: ranks.of(Some(user.user_id)),
                since: user.since,
            })
            .collect(),
        next,
    }))
}

async fn followers(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    let (page, next) =
        follows::related(&st, &call.ctx, UserId(id), Side::Followers, call.query).await?;
    related_page(&st, &page, next).await
}

async fn following(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    let (page, next) =
        follows::related(&st, &call.ctx, UserId(id), Side::Following, call.query).await?;
    related_page(&st, &page, next).await
}

async fn block(State(st): State<AppState>, UuidPath(id): UuidPath, call: Call) -> Result<Response> {
    call.query.finish()?;
    let blocked = follows::block(&st, &call.ctx, UserId(id), &call.body).await?;
    Ok(ok(&serde_json::json!({ "blocked": blocked })))
}

async fn my_blocks(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = follows::blocks(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|user| BlockedOut {
                user_id: user.user_id.0,
                username: user.username.as_str(),
                since: user.since,
            })
            .collect(),
        next,
    }))
}

async fn relation(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let other = UserId(id);
    let (relation, friend) = tokio::try_join!(
        follows::relation(&st, &call.ctx, other),
        crate::friends::relation(&st, call.ctx.user_id(), other),
    )?;
    Ok(ok(&serde_json::json!({
        "following": relation.following,
        "blocked": relation.blocked,
        "friend": friend,
    })))
}

async fn own_badges(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let awards = badges::own(&st, &call.ctx, UserId(id)).await?;
    Ok(ok(&ItemsBody {
        items: awards.iter().map(BadgeOut::new).collect::<Vec<_>>(),
    }))
}

async fn set_banner(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let banner = profile::set_banner(&st, &call.ctx, UserId(id), &call.body).await?;
    Ok(ok(&serde_json::json!({ "state": banner.state.as_str() })))
}

async fn delete_banner(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    profile::delete_banner(&st, &call.ctx, UserId(id)).await?;
    Ok(no_content())
}

async fn inbox(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = notify::inbox(&st, &call.ctx, call.query).await?;
    let ranks = notify::actor_ranks(&st, &page.items).await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|n| NotificationOut::new(n, &ranks, Audience::Inbox))
            .collect(),
        next,
    }))
}

async fn inbox_count(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let unread = notify::unread(&st, &call.ctx).await?;
    Ok(ok(&serde_json::json!({ "unread": unread })))
}

async fn inbox_read(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    notify::mark_read(&st, &call.ctx, &call.body).await?;
    Ok(no_content())
}

async fn prefs(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let prefs = notify::prefs(&st, &call.ctx).await?;
    Ok(ok(&PrefsOut::new(&prefs)))
}

async fn set_prefs(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let prefs = notify::set_prefs(&st, &call.ctx, &call.body).await?;
    Ok(ok(&PrefsOut::new(&prefs)))
}

async fn notify_link(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    notify::link(&st, &call.body).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct TelegramItemOut<'a> {
    seq: i64,
    user_id: Uuid,
    notification: NotificationOut<'a>,
}

#[derive(Serialize)]
struct TelegramBody<'a> {
    items: Vec<TelegramItemOut<'a>>,
    tail: i64,
}

async fn notify_telegram(State(st): State<AppState>, call: Call) -> Result<Response> {
    let page = notify::telegram(&st, call.query).await?;
    let ranks = notify::actor_ranks(&st, page.items.iter().map(|item| &item.notification)).await;
    Ok(ok(&TelegramBody {
        items: page
            .items
            .iter()
            .map(|item| TelegramItemOut {
                seq: item.seq,
                user_id: item.user_id.0,
                notification: NotificationOut::new(&item.notification, &ranks, Audience::Telegram),
            })
            .collect(),
        tail: page.tail,
    }))
}

async fn notify_ack(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    notify::ack(&st, &call.body).await?;
    Ok(no_content())
}

async fn contest_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = contests::list(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(SummaryOut::new).collect(),
        next,
    }))
}

async fn contest_current(State(st): State<AppState>, call: Call) -> Result<Response> {
    let gallery = contests::gallery(&st, &call.ctx, None, call.query).await?;
    Ok(ok(&gallery.out(&call.ctx)))
}

async fn contest_week(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    let week = week_path(&week)?;
    let gallery = contests::gallery(&st, &call.ctx, Some(week), call.query).await?;
    Ok(ok(&gallery.out(&call.ctx)))
}

async fn contest_enter(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let outcome = contests::enter(&st, &call.ctx, week_path(&week)?, &call.body).await?;
    Ok(created(
        &serde_json::json!({ "state": outcome.state.as_str() }),
    ))
}

async fn contest_withdraw(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    contests::withdraw(&st, &call.ctx, week_path(&week)?).await?;
    Ok(no_content())
}

async fn contest_vote(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let outcome = contests::vote(&st, &call.ctx, week_path(&week)?, &call.body).await?;
    Ok(ok(&serde_json::json!({
        "vote": outcome.vote.as_ref().map(PasteId::as_str),
        "state": outcome.state.map(doxland_store::social::VoteState::as_str),
    })))
}

async fn mod_contest(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let review = contests::review(&st, week_path(&week)?).await?;
    Ok(ok(&review.out(&call.ctx)))
}

async fn mod_theme(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    contests::set_theme(&st, &call.ctx, week_path(&week)?, &call.body).await?;
    Ok(ok(&serde_json::json!({ "updated": true })))
}

async fn judge(
    st: &AppState,
    raw: (String, String),
    call: Call,
    disqualify: bool,
) -> Result<Response> {
    call.query.finish()?;
    let week = week_path(&raw.0)?;
    let paste = PasteId::parse(&raw.1).map_err(|_| ApiError::not_found())?;
    contests::judge(st, &call.ctx, week, &paste, disqualify, &call.body).await?;
    Ok(ok(&serde_json::json!({ "updated": true })))
}

async fn mod_disqualify(
    State(st): State<AppState>,
    Path(raw): Path<(String, String)>,
    call: Call,
) -> Result<Response> {
    judge(&st, raw, call, true).await
}

async fn mod_requalify(
    State(st): State<AppState>,
    Path(raw): Path<(String, String)>,
    call: Call,
) -> Result<Response> {
    judge(&st, raw, call, false).await
}

async fn mod_votes(
    State(st): State<AppState>,
    Path(week): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let changed = contests::review_votes(&st, &call.ctx, week_path(&week)?, &call.body).await?;
    Ok(ok(&serde_json::json!({ "changed": changed })))
}

async fn mod_revoke_badge(
    State(st): State<AppState>,
    Path((id, badge)): Path<(String, String)>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let user = crate::validate::lowercase_uuid(&id).ok_or_else(ApiError::not_found)?;
    badges::revoke(&st, &call.ctx, UserId(user), &badge, &call.body).await?;
    Ok(no_content())
}

async fn card_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&cards::paste(&st, &id).await?))
}

async fn card_user(
    State(st): State<AppState>,
    Path(username): Path<String>,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&cards::user(&st, &username).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::principal::{RateSlot, Surface};

    fn ctx(principal: Principal) -> Ctx {
        Ctx {
            principal,
            ip: None,
            origin: None,
            onion: false,
            surface: Surface::Internal,
            rate: RateSlot::default(),
            page: None,
        }
    }

    #[test]
    fn each_service_admits_only_its_own_actor() {
        let actors = [
            Principal::Anon,
            Principal::Scanner,
            Principal::Pay,
            Principal::Announcer,
            Principal::Directory,
            Principal::Notifier,
            Principal::Cards,
        ];
        for (service, own) in [
            (Service::Directory, Principal::Directory),
            (Service::Notifier, Principal::Notifier),
            (Service::Cards, Principal::Cards),
        ] {
            for actor in &actors {
                assert_eq!(
                    admitted(service, &ctx(actor.clone())),
                    *actor == own,
                    "{service:?} {actor:?}"
                );
            }
        }
    }
}
