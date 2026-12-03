use doxland_store::social::{ReactionCode, ReactionState, ReactionTarget};
use doxland_store::{PasteId, Rank};
use uuid::Uuid;

use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::pastes::readable;
use crate::service::{ensure_not_banned, limit_actor, traced};
use crate::state::AppState;

#[derive(Debug)]
pub struct ReactionInput {
    pub code: ReactionCode,
    pub on: bool,
}

pub fn parse(body: &[u8]) -> Result<ReactionInput, ApiError> {
    let mut obj = Obj::parse(body)?;
    let code = obj.string("reaction");
    let on = obj.boolean("on");
    let mut problems = obj.finish();
    let code = problems.parse(code, "reaction", "invalid", |raw| {
        ReactionCode::parse(raw).ok()
    });
    if on.is_none() && !problems.has("on") {
        problems.add("on", "required");
    }
    problems.check()?;
    match (code, on) {
        (Some(code), Some(on)) => Ok(ReactionInput { code, on }),
        _ => Err(ApiError::field("reaction", "required")),
    }
}

async fn react(
    st: &AppState,
    ctx: &Ctx,
    target: ReactionTarget,
    body: &[u8],
) -> Result<ReactionState, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::React).await?;
    let input = parse(body)?;
    let rank: Rank = st.ranks.exact(&traced(st), user).await?;
    let keys = traced(st).social_keys().await?;
    Ok(traced(st)
        .react(&keys, user, rank, &target, input.code, input.on)
        .await?)
}

pub async fn paste(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
) -> Result<ReactionState, ApiError> {
    readable(st, ctx, id).await?;
    react(st, ctx, ReactionTarget::Paste(id.clone()), body).await
}

pub async fn comment(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<ReactionState, ApiError> {
    let comment = traced(st).get_comment(id).await?;
    readable(st, ctx, &comment.paste_id).await?;
    react(st, ctx, ReactionTarget::Comment(id), body).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_need_a_known_reaction_and_a_switch() {
        let ok = parse(br#"{"reaction":"plus","on":true}"#).unwrap();
        assert_eq!(ok.code, ReactionCode::Plus);
        assert!(ok.on);
        for bad in [
            &br#"{"reaction":"plus"}"#[..],
            br#"{"reaction":"clap","on":true}"#,
            br#"{"reaction":"plus","on":"yes"}"#,
            br#"{"reaction":"plus","on":true,"extra":1}"#,
            br"[]",
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }
}
