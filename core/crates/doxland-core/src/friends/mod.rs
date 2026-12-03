pub mod jobs;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use doxland_messages::identity::DXID_LEN;
use doxland_store::friends::{
    Action, Error, FriendItem, ListVisibility, Refusal, Relation, RequestItem, Requests, Settings,
    State as FriendState,
};
use doxland_store::{Keyset, Page, PageRequest, UserId};
use http::StatusCode;
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::crypto::b64url;
use crate::dm::wire::{object, user_named};
use crate::error::{ApiError, json_response};
use crate::http::internal::{Need, guard};
use crate::ratelimit::Class;
use crate::service::{Call, ensure_not_banned, limit_actor, next_cursor, page_request, traced};
use crate::state::AppState;
use crate::styles::{UserRefOut, refs};
use crate::timefmt::ser_day;

pub const PAGE_DEFAULT: u32 = 50;
const CURSOR: &str = "friends";

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route("/internal/v1/friends", g(Need::User, get(own_list)))
        .route(
            "/internal/v1/friends/requests",
            g(Need::User, get(incoming)),
        )
        .route("/internal/v1/friends/sent", g(Need::User, get(outgoing)))
        .route(
            "/internal/v1/friends/settings",
            g(Need::User, get(settings).put(put_settings)),
        )
        .route(
            "/internal/v1/friends/{username}/identity",
            g(Need::User, get(identity)),
        )
        .route(
            "/internal/v1/friends/{username}/{action}",
            g(Need::User, post(act)),
        )
        .route(
            "/internal/v1/users/{id}/friends",
            g(Need::AnonOrUser, get(public_list)),
        )
}

pub fn api_error(error: &Error) -> ApiError {
    match error.refusal() {
        Refusal::CannotRequest => ApiError::coded(
            StatusCode::FORBIDDEN,
            "friend_cannot_request",
            "This account can't get a friend request from you.",
        ),
        Refusal::NotFound => ApiError::not_found(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RelationOut {
    pub state: &'static str,
    pub can_request: bool,
    pub count: Option<i64>,
}

impl From<Relation> for RelationOut {
    fn from(relation: Relation) -> RelationOut {
        RelationOut {
            state: relation.state.as_str(),
            can_request: relation.can_request,
            count: relation.count,
        }
    }
}

pub async fn relation(
    st: &AppState,
    viewer: Option<UserId>,
    owner: UserId,
) -> Result<RelationOut, ApiError> {
    Ok(traced(st).friends().relation(viewer, owner).await?.into())
}

fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

#[derive(Serialize)]
struct FriendOut {
    user: UserRefOut,
    #[serde(serialize_with = "ser_day")]
    since_day: Date,
}

#[derive(Serialize)]
struct RequestOut {
    user: UserRefOut,
    #[serde(serialize_with = "ser_day")]
    created_day: Date,
}

#[derive(Serialize)]
struct ListOut<T> {
    items: Vec<T>,
    next: Option<String>,
}

fn take_page(st: &AppState, call: &mut Call, purpose: &str) -> Result<PageRequest, ApiError> {
    let page = page_request(st, &mut call.query, purpose, PAGE_DEFAULT)?;
    call.query.clone().finish()?;
    if page.limit > doxland_store::friends::PAGE_MAX {
        return Err(ApiError::bad_request());
    }
    Ok(page)
}

fn next_of(
    st: &AppState,
    purpose: &str,
    next: Option<&Keyset>,
) -> Result<Option<String>, ApiError> {
    next_cursor(st, purpose, next)
}

async fn friends_out(
    st: &AppState,
    page: Page<FriendItem>,
    purpose: &str,
) -> Result<ListOut<FriendOut>, ApiError> {
    let people: Vec<UserId> = page.items.iter().map(|item| item.user).collect();
    let named = refs(st, &people).await;
    let items = page
        .items
        .iter()
        .filter_map(|item| {
            Some(FriendOut {
                user: named.get(item.user)?.clone(),
                since_day: item.since_day,
            })
        })
        .collect();
    Ok(ListOut {
        items,
        next: next_of(st, purpose, page.next.as_ref())?,
    })
}

async fn own_list(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let me = user(&call)?;
    let crew_picker = match call.query.take("for").as_deref() {
        None => false,
        Some("crew") => true,
        Some(_) => return Err(ApiError::bad_request()),
    };
    let purpose = format!("{CURSOR}:list:{}:{crew_picker}", me.0);
    let page = take_page(&st, &mut call, &purpose)?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let store = traced(&st);
    let mut found = store.friends().list(Some(me), me, &page).await?;
    if crew_picker {
        let people: Vec<UserId> = found.items.iter().map(|item| item.user).collect();
        let closed = store.crews().invites_closed(&people).await?;
        found.items.retain(|item| !closed.contains(&item.user));
    }
    let out = friends_out(&st, found, &purpose).await?;
    Ok(json_response(StatusCode::OK, &out))
}

async fn public_list(
    State(st): State<AppState>,
    Path(name): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let owner = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let viewer = call.ctx.user_id();
    let purpose = format!("{CURSOR}:public:{}", owner.0);
    let page = take_page(&st, &mut call, &purpose)?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let found = traced(&st).friends().list(viewer, owner, &page).await?;
    let out = friends_out(&st, found, &purpose).await?;
    Ok(json_response(StatusCode::OK, &out))
}

async fn requests_out(
    st: &AppState,
    page: Page<RequestItem>,
    purpose: &str,
) -> Result<ListOut<RequestOut>, ApiError> {
    let people: Vec<UserId> = page.items.iter().map(|item| item.user).collect();
    let named = refs(st, &people).await;
    let items = page
        .items
        .iter()
        .filter_map(|item| {
            Some(RequestOut {
                user: named.get(item.user)?.clone(),
                created_day: item.created_day,
            })
        })
        .collect();
    Ok(ListOut {
        items,
        next: next_of(st, purpose, page.next.as_ref())?,
    })
}

async fn request_list(st: &AppState, mut call: Call, incoming: bool) -> Result<Response, ApiError> {
    let me = user(&call)?;
    let purpose = format!("{CURSOR}:requests:{incoming}:{}", me.0);
    let page = take_page(st, &mut call, &purpose)?;
    limit_actor(st, &call.ctx, Class::List).await?;
    let found = traced(st).friends().requests(me, incoming, &page).await?;
    let out = requests_out(st, found, &purpose).await?;
    Ok(json_response(StatusCode::OK, &out))
}

async fn incoming(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    request_list(&st, call, true).await
}

async fn outgoing(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    request_list(&st, call, false).await
}

#[derive(Serialize)]
struct StateOut {
    state: &'static str,
}

async fn act(
    State(st): State<AppState>,
    Path((name, action)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let action = Action::parse(&action).map_err(|_| ApiError::not_found())?;
    let obj = object(&call.body)?;
    crate::dm::wire::done(&obj)?;
    limit_actor(&st, &call.ctx, Class::FriendWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let Some(other) = user_named(&st, &name).await? else {
        return Err(match action {
            Action::Request => api_error(&Error::Refused(Refusal::CannotRequest)),
            _ => ApiError::not_found(),
        });
    };
    let state: FriendState = traced(&st).friends().act(me, other, action).await?;
    Ok(json_response(
        StatusCode::OK,
        &StateOut {
            state: state.as_str(),
        },
    ))
}

#[derive(Serialize)]
struct SettingsOut {
    requests: &'static str,
    list: &'static str,
    group_adds: bool,
}

impl From<Settings> for SettingsOut {
    fn from(settings: Settings) -> SettingsOut {
        SettingsOut {
            requests: settings.requests.as_str(),
            list: settings.list.as_str(),
            group_adds: settings.group_adds,
        }
    }
}

async fn settings(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let me = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let found = traced(&st).friends().settings(me).await?;
    Ok(json_response(StatusCode::OK, &SettingsOut::from(found)))
}

fn parse_settings(body: &[u8]) -> Result<Settings, ApiError> {
    let mut obj = crate::json::Obj::parse(body)?;
    let requests = obj.string("requests");
    let list = obj.string("list");
    let group_adds = obj.boolean("group_adds");
    let mut problems = obj.finish();
    let requests = problems.parse(requests, "requests", "invalid", |value| {
        Requests::parse(value).ok()
    });
    let list = problems.parse(list, "list", "invalid", |value| {
        ListVisibility::parse(value).ok()
    });
    problems.check()?;
    match (requests, list, group_adds) {
        (Some(requests), Some(list), Some(group_adds)) => Ok(Settings {
            requests,
            list,
            group_adds,
        }),
        _ => Err(ApiError::bad_request()),
    }
}

async fn put_settings(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let wanted = parse_settings(&call.body)?;
    limit_actor(&st, &call.ctx, Class::ProfileWrite).await?;
    let saved = traced(&st).friends().put_settings(me, wanted).await?;
    Ok(json_response(StatusCode::OK, &SettingsOut::from(saved)))
}

#[derive(Serialize)]
struct IdentityOut {
    user_id: Uuid,
    aik_version: u32,
    dxid: String,
}

async fn identity(
    State(st): State<AppState>,
    Path(name): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let other = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let store = traced(&st);
    if !store.friends().are_friends(me, other).await? {
        return Err(ApiError::not_found());
    }
    let row = store
        .dm()
        .identity(other)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let dxid = row.identity.get(..DXID_LEN).ok_or_else(|| {
        tracing::error!(
            code = "dm_identity_corrupt",
            "a stored identity is too short"
        );
        ApiError::internal()
    })?;
    Ok(json_response(
        StatusCode::OK,
        &IdentityOut {
            user_id: other.0,
            aik_version: row.aik_version,
            dxid: b64url(dxid),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_bodies_are_strict() {
        let parsed =
            parse_settings(br#"{"requests":"following","list":"friends","group_adds":false}"#).ok();
        assert_eq!(
            parsed,
            Some(Settings {
                requests: Requests::Following,
                list: ListVisibility::Friends,
                group_adds: false,
            })
        );
        for bad in [
            &br#"{"requests":"friends","list":"me","group_adds":true}"#[..],
            br#"{"requests":"everyone","list":"me"}"#,
            br#"{"requests":"everyone","list":"me","group_adds":"yes"}"#,
            br#"{"requests":"everyone","list":"me","group_adds":true,"x":1}"#,
            br#"{"requests":"everyone","list":"nobody","group_adds":true}"#,
            b"[]",
        ] {
            assert!(
                parse_settings(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn refusals_have_one_answer_each() {
        let cannot = api_error(&Error::Refused(Refusal::CannotRequest));
        assert_eq!(cannot.code(), "friend_cannot_request");
        assert_eq!(cannot.status(), StatusCode::FORBIDDEN);
        assert!(crate::error::catalogued(cannot.code(), cannot.status()));
        assert_eq!(
            api_error(&Error::Refused(Refusal::NotFound)).status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn relations_serialise_their_state() {
        let out = RelationOut::from(Relation {
            state: FriendState::Received,
            can_request: false,
            list_visible: true,
            count: Some(3),
        });
        let json = serde_json::to_value(out).unwrap_or_default();
        assert_eq!(json["state"], "received");
        assert_eq!(json["count"], 3);
        assert_eq!(json["can_request"], false);
    }
}
