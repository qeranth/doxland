use doxland_store::UserId;
use doxland_store::social::{Badge, BadgeAward};
use serde::Serialize;
use time::OffsetDateTime;

use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{limit_actor, traced};
use crate::state::AppState;
use crate::timefmt::ser;

#[derive(Debug, Serialize)]
pub struct BadgeOut {
    badge: &'static str,
    times: i32,
    #[serde(serialize_with = "ser")]
    earned_at: OffsetDateTime,
}

impl BadgeOut {
    pub fn new(award: &BadgeAward) -> BadgeOut {
        BadgeOut {
            badge: award.badge.as_str(),
            times: award.times,
            earned_at: award.earned_at,
        }
    }
}

pub async fn own(st: &AppState, ctx: &Ctx, user: UserId) -> Result<Vec<BadgeAward>, ApiError> {
    if ctx.user_id() != Some(user) {
        return Err(ApiError::not_found());
    }
    limit_actor(st, ctx, Class::List).await?;
    Ok(traced(st).user_badges(user, false).await?)
}

pub async fn revoke(
    st: &AppState,
    ctx: &Ctx,
    user: UserId,
    badge: &str,
    body: &[u8],
) -> Result<(), ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let badge = Badge::parse(badge).map_err(|_| ApiError::not_found())?;
    let mut obj = Obj::parse(body)?;
    let reason = obj.string("reason");
    obj.finish().check()?;
    let reason = reason.ok_or_else(|| ApiError::field("reason", "required"))?;
    traced(st)
        .revoke_badge(user, badge, &actor, &reason)
        .await?;
    Ok(())
}
