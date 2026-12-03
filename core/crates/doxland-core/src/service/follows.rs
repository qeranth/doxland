use doxland_store::social::{FollowState, RelatedUser, Relation};
use doxland_store::{Page, UserId};

use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{
    QueryParams, ensure_not_banned, limit_actor, next_cursor, page_request, traced,
};
use crate::state::AppState;

pub const RELATED_PAGE: u32 = 50;

pub fn switch(body: &[u8]) -> Result<bool, ApiError> {
    let mut obj = Obj::parse(body)?;
    let on = obj.boolean("on");
    let mut problems = obj.finish();
    if on.is_none() && !problems.has("on") {
        problems.add("on", "required");
    }
    problems.check()?;
    on.ok_or_else(|| ApiError::field("on", "required"))
}

pub async fn follow(
    st: &AppState,
    ctx: &Ctx,
    target: UserId,
    body: &[u8],
) -> Result<FollowState, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let on = switch(body)?;
    if on {
        ensure_not_banned(st, ctx).await?;
    }
    limit_actor(st, ctx, Class::Follow).await?;
    let keys = traced(st).social_keys().await?;
    let state = traced(st).follow(&keys, user, target, on).await?;
    metrics::counter!("doxland_core_follows_total", "on" => if on { "true" } else { "false" })
        .increment(1);
    Ok(state)
}

pub async fn block(
    st: &AppState,
    ctx: &Ctx,
    target: UserId,
    body: &[u8],
) -> Result<bool, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let on = switch(body)?;
    limit_actor(st, ctx, Class::Block).await?;
    let keys = traced(st).social_keys().await?;
    let sealer = traced(st).block_sealer(user).await?;
    Ok(traced(st)
        .block_user(&keys, &sealer, user, target, on)
        .await?)
}

#[derive(Debug)]
pub enum Side {
    Followers,
    Following,
}

pub async fn related(
    st: &AppState,
    ctx: &Ctx,
    target: UserId,
    side: Side,
    mut query: QueryParams,
) -> Result<(Page<RelatedUser>, Option<String>), ApiError> {
    if ctx.user_id() != Some(target) {
        return Err(ApiError::not_found());
    }
    limit_actor(st, ctx, Class::List).await?;
    let purpose = match side {
        Side::Followers => format!("followers:{}", target.0),
        Side::Following => format!("following:{}", target.0),
    };
    let page = page_request(st, &mut query, &purpose, RELATED_PAGE)?;
    query.finish()?;
    let store = traced(st);
    let result = match side {
        Side::Followers => store.followers(target, &page).await?,
        Side::Following => store.following(target, &page).await?,
    };
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn blocks(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<RelatedUser>, Option<String>), ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::List).await?;
    let purpose = format!("blocks:{}", user.0);
    let page = page_request(st, &mut query, &purpose, RELATED_PAGE)?;
    query.finish()?;
    let sealer = traced(st).block_sealer(user).await?;
    let result = traced(st).blocks_of(&sealer, user, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn relation(st: &AppState, ctx: &Ctx, other: UserId) -> Result<Relation, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::List).await?;
    let keys = traced(st).social_keys().await?;
    Ok(traced(st).relation(&keys, user, other).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_are_strict_booleans() {
        assert!(switch(br#"{"on":true}"#).unwrap());
        assert!(!switch(br#"{"on":false}"#).unwrap());
        for bad in [&b"{}"[..], br#"{"on":1}"#, br#"{"on":true,"x":1}"#, b"null"] {
            assert!(switch(bad).is_err());
        }
    }
}
