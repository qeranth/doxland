mod chat;
pub mod jobs;
mod manage;
mod staff;
pub(crate) mod verify;

use std::sync::LazyLock;
use std::time::Duration;

use axum::Router;
use axum::routing::{get, post};
use doxland_store::UserId;
use doxland_store::groups::{Error, GroupRow, MemberState, Membership, Refusal, Role, Summary};
use http::StatusCode;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::crypto::{b64url, b64url_decode_exact};
use crate::error::ApiError;
use crate::http::internal::{Need, guard};
use crate::service::{Call, traced};
use crate::state::AppState;
use crate::timefmt::ser;

pub const GID_LEN: usize = 22;
const UNREAD_TTL: Duration = Duration::from_secs(30);
const UNREAD_ENTRIES: u64 = 65_536;

static UNREAD: LazyLock<moka::future::Cache<Uuid, i64>> = LazyLock::new(|| {
    moka::future::Cache::builder()
        .max_capacity(UNREAD_ENTRIES)
        .time_to_live(UNREAD_TTL)
        .build()
});

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/groups",
            g(Need::User, get(manage::list).post(manage::create)),
        )
        .route(
            "/internal/v1/groups/reserve",
            g(Need::User, post(manage::reserve)),
        )
        .route(
            "/internal/v1/groups/invites",
            g(Need::User, get(manage::invites)),
        )
        .route(
            "/internal/v1/groups/unread",
            g(Need::User, get(manage::unread)),
        )
        .route(
            "/internal/v1/groups/copies/{device}",
            g(Need::User, get(chat::copies)),
        )
        .route(
            "/internal/v1/groups/copies/{device}/ack",
            g(Need::User, post(chat::ack)),
        )
        .route(
            "/internal/v1/groups/invites/{gid}/{answer}",
            g(Need::User, post(manage::answer)),
        )
        .route(
            "/internal/v1/groups/{gid}",
            g(Need::User, get(manage::show)),
        )
        .route(
            "/internal/v1/groups/{gid}/members",
            g(Need::User, get(manage::members)),
        )
        .route(
            "/internal/v1/groups/{gid}/identities",
            g(Need::User, get(manage::identities)),
        )
        .route(
            "/internal/v1/groups/{gid}/log",
            g(Need::User, get(manage::log).post(manage::append)),
        )
        .route(
            "/internal/v1/groups/{gid}/epochs",
            g(Need::User, get(manage::epochs).post(chat::rotate)),
        )
        .route(
            "/internal/v1/groups/{gid}/state",
            g(Need::User, get(manage::state).put(manage::put_state)),
        )
        .route(
            "/internal/v1/groups/{gid}/messages",
            g(Need::User, post(chat::send)),
        )
        .route(
            "/internal/v1/groups/{gid}/messages/{device}",
            g(Need::User, get(chat::messages)),
        )
        .route(
            "/internal/v1/groups/{gid}/cursor",
            g(Need::User, axum::routing::put(chat::cursor)),
        )
        .route(
            "/internal/v1/groups/{gid}/lacking",
            g(Need::User, get(chat::lacking)),
        )
        .route(
            "/internal/v1/groups/{gid}/report",
            g(Need::User, post(staff::report)),
        )
        .route(
            "/internal/v1/groups/{gid}/invites/{username}/cancel",
            g(Need::User, post(manage::cancel)),
        )
        .route(
            "/internal/v1/groups/{gid}/{action}",
            g(Need::User, post(manage::act)),
        )
        .route("/internal/v1/mod/groups", g(Need::Staff, get(staff::list)))
        .route(
            "/internal/v1/mod/groups/{gid}",
            g(Need::Staff, get(staff::show)),
        )
        .route(
            "/internal/v1/mod/groups/{gid}/close",
            g(Need::Admin, post(staff::close)),
        )
        .route(
            "/internal/v1/mod/group-suspensions/{user}/{action}",
            g(Need::Admin, post(staff::suspend)),
        )
        .route(
            "/internal/v1/mod/reports/{id}/group",
            g(Need::Staff, get(staff::evidence)),
        )
}

pub fn api_error(error: &Error) -> ApiError {
    match error {
        Error::DevicesChanged { rosters } => ApiError::coded(
            StatusCode::CONFLICT,
            "group_devices_changed",
            "The devices of this group changed.",
        )
        .with_fields_meta(json!({
            "rosters": rosters
                .iter()
                .map(|(user, version)| json!({"user": user, "roster_version": version}))
                .collect::<Vec<_>>()
        })),
        Error::Refused(refusal) => refusal_error(*refusal),
    }
}

pub fn refusal_error(refusal: Refusal) -> ApiError {
    let (status, message) = match refusal {
        Refusal::CannotAdd => (
            StatusCode::FORBIDDEN,
            "This account cannot be added or invited.",
        ),
        Refusal::RotationDue => (
            StatusCode::CONFLICT,
            "The group's keys must be renewed first.",
        ),
        Refusal::EpochConflict => (StatusCode::CONFLICT, "The group's keys changed meanwhile."),
        Refusal::StateReused => (StatusCode::CONFLICT, "This message key was already used."),
        Refusal::LogConflict => (
            StatusCode::CONFLICT,
            "The group's membership changed meanwhile.",
        ),
        Refusal::StateConflict => (
            StatusCode::CONFLICT,
            "The group's details changed meanwhile.",
        ),
        Refusal::Full => (StatusCode::CONFLICT, "This group is full."),
        Refusal::Limit => (
            StatusCode::TOO_MANY_REQUESTS,
            "You reached a limit for groups. Please try again later.",
        ),
        Refusal::Suspended => (
            StatusCode::FORBIDDEN,
            "You can't start or join groups right now.",
        ),
        Refusal::NotFound => return ApiError::not_found(),
        Refusal::Forbidden => return ApiError::forbidden(),
        Refusal::DuplicateReport => return ApiError::conflict("duplicate_report"),
        Refusal::DeviceRemoved => (
            StatusCode::GONE,
            "This device was removed from your messages.",
        ),
    };
    ApiError::coded(status, refusal.code(), message)
}

pub fn gid(text: &str) -> Option<Uuid> {
    if text.len() != GID_LEN {
        return None;
    }
    let bytes = b64url_decode_exact::<16>(text)?;
    let id = Uuid::from_bytes(bytes);
    (!id.is_nil() && b64url(&bytes) == text).then_some(id)
}

pub fn gid_text(group: Uuid) -> String {
    b64url(group.as_bytes())
}

pub(crate) fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

pub(crate) fn path_gid(text: &str) -> Result<Uuid, ApiError> {
    gid(text).ok_or_else(ApiError::not_found)
}

pub(crate) async fn access(
    st: &AppState,
    group: Uuid,
    me: UserId,
    invitee_ok: bool,
) -> Result<(GroupRow, Membership), ApiError> {
    let found = traced(st).groups().membership(group, me).await?;
    match found {
        Some((row, member))
            if member.state == MemberState::Member
                || (invitee_ok && member.state == MemberState::Invited) =>
        {
            Ok((row, member))
        }
        _ => Err(ApiError::not_found()),
    }
}

pub(crate) async fn forget_unread(users: &[UserId]) {
    for user in users {
        UNREAD.invalidate(&user.0).await;
    }
}

pub(crate) async fn unread_count(st: &AppState, me: UserId) -> Result<i64, ApiError> {
    if let Some(found) = UNREAD.get(&me.0).await {
        return Ok(found);
    }
    let found = traced(st).groups().unread(me).await?.groups;
    UNREAD.insert(me.0, found).await;
    Ok(found)
}

#[derive(Serialize)]
pub(crate) struct SummaryOut {
    gid: String,
    family: &'static str,
    crew_tag: Option<String>,
    role: &'static str,
    state: &'static str,
    members: i16,
    epoch: i32,
    state_version: i32,
    unread: bool,
    muted: bool,
    rotation_due: bool,
    #[serde(serialize_with = "ser")]
    activity_minute: time::OffsetDateTime,
}

impl SummaryOut {
    pub(crate) fn new(summary: &Summary) -> SummaryOut {
        SummaryOut {
            gid: gid_text(summary.group.group_id),
            family: summary.group.family.as_str(),
            crew_tag: summary.crew_tag.clone(),
            role: summary.role.as_str(),
            state: summary.state.as_str(),
            members: summary.group.members,
            epoch: summary.group.epoch,
            state_version: summary.group.state_version,
            unread: summary.unread,
            muted: summary.muted,
            rotation_due: summary.group.rotation_due,
            activity_minute: summary.group.activity_min,
        }
    }
}

pub(crate) const fn can_manage(role: Role) -> bool {
    matches!(role, Role::Owner | Role::Admin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_ids_are_canonical_base64url() {
        let id = Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        let text = gid_text(id);
        assert_eq!(text.len(), GID_LEN);
        assert_eq!(gid(&text), Some(id));
        assert_eq!(gid(&gid_text(Uuid::nil())), None);
        assert_eq!(gid(&text[..21]), None);
        assert_eq!(gid(&format!("{text}A")), None);
        assert_eq!(gid("AAAAAAAAAAAAAAAAAAAAA+"), None);
        assert_eq!(gid(&id.hyphenated().to_string()), None);
    }

    #[test]
    fn every_refusal_answers_its_catalogued_code() {
        for refusal in Refusal::ALL {
            let error = refusal_error(refusal);
            match refusal {
                Refusal::NotFound => assert_eq!(error.status(), StatusCode::NOT_FOUND),
                Refusal::Forbidden => assert_eq!(error.status(), StatusCode::FORBIDDEN),
                _ => {
                    assert_eq!(error.code(), refusal.code());
                    assert!(
                        crate::error::catalogued(error.code(), error.status()),
                        "{}",
                        error.code()
                    );
                }
            }
        }
        let changed = api_error(&Error::DevicesChanged {
            rosters: vec![(Uuid::from_u128(1), Some(3))],
        });
        assert_eq!(changed.code(), "group_devices_changed");
        assert!(crate::error::catalogued(changed.code(), changed.status()));
    }
}
