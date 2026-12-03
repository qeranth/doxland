pub mod jobs;
mod keys;
mod members;
pub mod names;
mod staff;
pub(crate) mod verify;

use axum::Router;
use axum::routing::{get, post};
use doxland_store::crews::{
    Crew, CrewBinding, CrewRole, CrewState, Error, PasteMode, Refusal, Viewer,
};
use doxland_store::{PasteMeta, UserId};
use http::StatusCode;
use serde::Serialize;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::internal::{Need, guard};
use crate::principal::Ctx;
use crate::service::traced;
use crate::state::AppState;
use crate::timefmt::ser;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route("/internal/v1/crews", g(Need::User, post(members::create)))
        .route(
            "/internal/v1/crews/{tag}",
            g(Need::AnonOrUser, get(members::show)).merge(g(
                Need::User,
                axum::routing::patch(members::update).delete(members::delete),
            )),
        )
        .route(
            "/internal/v1/crews/{tag}/members",
            g(Need::AnonOrUser, get(members::members)),
        )
        .route(
            "/internal/v1/crews/{tag}/pastes",
            g(Need::AnonOrUser, get(members::pastes)),
        )
        .route(
            "/internal/v1/crews/{tag}/invites",
            g(Need::User, post(members::invite)),
        )
        .route(
            "/internal/v1/crews/{tag}/invites/{username}/cancel",
            g(Need::User, post(members::cancel_invite)),
        )
        .route(
            "/internal/v1/crews/{tag}/invites/{answer}",
            g(Need::User, post(members::answer_invite)),
        )
        .route(
            "/internal/v1/crews/{tag}/requests",
            g(Need::User, post(members::ask)),
        )
        .route(
            "/internal/v1/crews/{tag}/requests/{username}/{answer}",
            g(Need::User, post(members::answer_request)),
        )
        .route(
            "/internal/v1/crews/{tag}/leave",
            g(Need::User, post(members::leave)),
        )
        .route(
            "/internal/v1/crews/{tag}/members/{username}/{action}",
            g(Need::User, post(members::member_action)),
        )
        .route(
            "/internal/v1/crews/{tag}/transfer",
            g(Need::User, post(members::transfer)),
        )
        .route(
            "/internal/v1/crews/{tag}/report",
            g(Need::User, post(members::report)),
        )
        .route(
            "/internal/v1/crews/{tag}/log",
            g(Need::User, get(keys::log).post(keys::append)),
        )
        .route(
            "/internal/v1/crews/{tag}/epochs",
            g(Need::User, get(keys::epochs).post(keys::rotate)),
        )
        .route(
            "/internal/v1/crews/{tag}/grants",
            g(Need::User, post(keys::grant)),
        )
        .route(
            "/internal/v1/crews/{tag}/grants/mine",
            g(Need::User, get(keys::grants_mine)),
        )
        .route(
            "/internal/v1/crews/{tag}/keys/mine",
            g(Need::User, get(keys::keys_mine).put(keys::put_key)),
        )
        .route(
            "/internal/v1/crews/{tag}/identities",
            g(Need::User, get(keys::identities)),
        )
        .route(
            "/internal/v1/crews/{tag}/chat",
            g(Need::User, get(keys::chat)),
        )
        .route(
            "/internal/v1/account/crew",
            g(Need::User, get(members::account).put(members::put_account)),
        )
        .merge(staff_routes(state))
}

fn staff_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route("/internal/v1/mod/crews", g(Need::Staff, get(staff::list)))
        .route(
            "/internal/v1/mod/crews/search/{prefix}",
            g(Need::Staff, get(staff::search)),
        )
        .route(
            "/internal/v1/mod/crews/{tag}",
            g(Need::Staff, get(staff::show)),
        )
        .route(
            "/internal/v1/mod/crews/{tag}/{action}",
            g(Need::Staff, post(staff::act)),
        )
        .route(
            "/internal/v1/scanner/crews/{crew}",
            g(Need::Scanner, get(staff::scan_target)),
        )
        .route(
            "/internal/v1/scanner/crews/{crew}/verdict",
            g(Need::Scanner, post(staff::scan_verdict)),
        )
}

pub fn api_error(error: &Error) -> ApiError {
    let Error::Refused(refusal) = error;
    refusal_error(*refusal)
}

pub fn refusal_error(refusal: Refusal) -> ApiError {
    let (status, message) = match refusal {
        Refusal::Reserved => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "This name or tag is reserved.",
        ),
        Refusal::TagTaken => (StatusCode::CONFLICT, "This tag is taken."),
        Refusal::TagHeld => (StatusCode::CONFLICT, "This tag can't be used yet."),
        Refusal::NameInvalid => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "This crew name can't be used.",
        ),
        Refusal::AlreadyMember => (StatusCode::CONFLICT, "This account is already in a crew."),
        Refusal::NotMember => (StatusCode::FORBIDDEN, "Only members can do this."),
        Refusal::Forbidden => (
            StatusCode::FORBIDDEN,
            "Your role in this crew does not allow this.",
        ),
        Refusal::Full => (StatusCode::CONFLICT, "This crew is full."),
        Refusal::CannotInvite => (StatusCode::FORBIDDEN, "This account can't be invited."),
        Refusal::RequestHeld => (StatusCode::CONFLICT, "You can't ask to join this crew now."),
        Refusal::OwnerMustTransfer => {
            (StatusCode::CONFLICT, "Give the crew to someone else first.")
        }
        Refusal::CreateLimit => (
            StatusCode::TOO_MANY_REQUESTS,
            "You can start one crew every 30 days.",
        ),
        Refusal::TooNew => (
            StatusCode::FORBIDDEN,
            "Your account is too new to start a crew.",
        ),
        Refusal::RotationDue => (StatusCode::CONFLICT, "The crew key must be renewed first."),
        Refusal::EpochConflict => (StatusCode::CONFLICT, "The crew key changed meanwhile."),
        Refusal::LogConflict => (StatusCode::CONFLICT, "The crew records changed meanwhile."),
        Refusal::NotFound => return ApiError::not_found(),
        Refusal::Gone => return ApiError::gone("crew"),
        Refusal::Limit => (
            StatusCode::TOO_MANY_REQUESTS,
            "That is the limit for today.",
        ),
        Refusal::TagLocked => (
            StatusCode::CONFLICT,
            "The tag can change once every 30 days.",
        ),
        Refusal::Duplicate => return ApiError::conflict("duplicate_report"),
    };
    ApiError::coded(status, refusal.code(), message)
}

#[derive(Debug, Serialize)]
pub struct CrewOut<'a> {
    crew_id: Uuid,
    tag: &'a str,
    name: Option<&'a str>,
    description: Option<&'a str>,
    members: i16,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    join_policy: &'static str,
    state: &'static str,
    text_state: &'static str,
}

impl<'a> CrewOut<'a> {
    pub fn new(crew: &'a Crew, show_text: bool) -> CrewOut<'a> {
        CrewOut {
            crew_id: crew.crew_id,
            tag: &crew.tag,
            name: show_text.then_some(crew.name.as_str()),
            description: show_text.then_some(crew.description.as_str()),
            members: crew.members,
            created_at: crew.created_at,
            join_policy: crew.join_policy.as_str(),
            state: crew.state.as_str(),
            text_state: crew.text_state.as_str(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ViewerOut {
    role: Option<CrewRole>,
    invited: bool,
    requested: bool,
    can_ask: bool,
    key_epoch: Option<i32>,
    rotation_due: Option<bool>,
    has_key: bool,
    has_grant: bool,
}

impl ViewerOut {
    pub fn new(crew: &Crew, viewer: &Viewer) -> ViewerOut {
        let member = viewer.role.is_some();
        ViewerOut {
            role: viewer.role,
            invited: viewer.invited,
            requested: viewer.requested,
            can_ask: viewer.can_ask,
            key_epoch: member.then_some(crew.key_epoch),
            rotation_due: member.then_some(crew.rotation_due),
            has_key: viewer.has_key,
            has_grant: viewer.has_grant,
        }
    }
}

pub(crate) async fn crew_by_tag(
    st: &AppState,
    ctx: &Ctx,
    tag: &str,
) -> Result<(Crew, Option<Viewer>), ApiError> {
    let crew = traced(st)
        .crews()
        .by_tag(&tag.to_ascii_lowercase())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let viewer = match ctx.user_id() {
        Some(user) => Some(traced(st).crews().viewer(&crew, user).await?),
        None => None,
    };
    let member = viewer.is_some_and(|v| v.role.is_some());
    if crew.state == CrewState::Hidden && !member && !ctx.is_staff() {
        return Err(ApiError::gone("crew"));
    }
    Ok((crew, viewer))
}

pub(crate) async fn forget_refs(st: &AppState, crew: Uuid, also: &[UserId]) {
    let mut users = also.to_vec();
    match traced(st).crews().member_ids(crew).await {
        Ok(found) => users.extend(found),
        Err(error) => tracing::warn!(
            code = "crew_refs_stale",
            kind = error.kind(),
            "crew members could not be listed; their name tags refresh on expiry"
        ),
    }
    st.ranks.forget_refs(&users).await;
    metrics::counter!("doxland_core_crew_ref_forgets_total")
        .increment(u64::try_from(users.len()).unwrap_or(u64::MAX));
}

pub async fn may_read(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<bool, ApiError> {
    if meta.visibility != doxland_store::Visibility::Crew {
        return Ok(true);
    }
    let Some(user) = ctx.user_id() else {
        return Ok(false);
    };
    if meta.owner_id == Some(user) {
        return Ok(true);
    }
    Ok(traced(st)
        .crews()
        .entry_for(&meta.id, Some(user))
        .await?
        .is_some_and(|entry| entry.member))
}

pub async fn binding(
    st: &AppState,
    ctx: &Ctx,
    crew: Uuid,
    mode: PasteMode,
    entry: Option<&[u8]>,
) -> Result<CrewBinding, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let found = traced(st)
        .crews()
        .by_id(crew)
        .await?
        .ok_or_else(|| ApiError::field("crew", "invalid"))?;
    let viewer = traced(st).crews().viewer(&found, user).await?;
    if viewer.role.is_none() || found.state != CrewState::Active {
        return Err(refusal_error(Refusal::NotMember));
    }
    match (mode, entry) {
        (PasteMode::Public, None) => Ok(CrewBinding {
            crew,
            mode,
            entry: None,
        }),
        (PasteMode::Members, Some(entry)) => {
            if found.rotation_due {
                return Err(refusal_error(Refusal::RotationDue));
            }
            let epoch = doxland_messages::crew::paste_entry_epoch(entry)
                .map_err(crate::dm::wire::crypto_error)?;
            if i64::from(epoch) != i64::from(found.key_epoch) {
                return Err(refusal_error(Refusal::EpochConflict));
            }
            Ok(CrewBinding {
                crew,
                mode,
                entry: Some((found.key_epoch, entry.to_vec())),
            })
        }
        _ => Err(ApiError::field("crew", "invalid")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_crew_refusal_answers_a_catalogued_code() {
        for refusal in [
            Refusal::Reserved,
            Refusal::TagTaken,
            Refusal::TagHeld,
            Refusal::NameInvalid,
            Refusal::AlreadyMember,
            Refusal::NotMember,
            Refusal::Forbidden,
            Refusal::Full,
            Refusal::CannotInvite,
            Refusal::RequestHeld,
            Refusal::OwnerMustTransfer,
            Refusal::CreateLimit,
            Refusal::TooNew,
            Refusal::RotationDue,
            Refusal::EpochConflict,
            Refusal::LogConflict,
            Refusal::NotFound,
            Refusal::Gone,
            Refusal::Limit,
            Refusal::TagLocked,
            Refusal::Duplicate,
        ] {
            let error = refusal_error(refusal);
            assert!(
                crate::error::catalogued(error.code(), error.status()),
                "{refusal:?} answers {} {}",
                error.status(),
                error.code()
            );
        }
    }
}
