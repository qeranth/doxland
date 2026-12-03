use doxland_store::PublicStatsV2;

use crate::error::ApiError;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{QueryParams, limit_actor, traced};
use crate::state::AppState;

pub async fn public(
    st: &AppState,
    ctx: &Ctx,
    query: QueryParams,
) -> Result<PublicStatsV2, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    query.finish()?;
    Ok(traced(st).public_stats_v2().await?)
}
