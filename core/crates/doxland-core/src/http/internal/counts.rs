use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get};

use super::{Need, Result, guard, ok};
use crate::error::ApiError;
use crate::ratelimit::Class;
use crate::service::{Call, counts, limit_actor};
use crate::state::AppState;

pub(super) fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new().route("/internal/v1/me/counts", g(Need::User, get(mine)))
}

async fn mine(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let me = call.ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(&st, &call.ctx, Class::NotifyRead).await?;
    Ok(ok(&counts::of(&st, me).await?))
}
