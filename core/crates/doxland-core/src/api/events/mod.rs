pub mod hub;
pub mod listen;
pub mod stream;
pub mod token;
pub mod topic;

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::post;

use crate::http::budget::budget;
use crate::http::{Listener, database_gate, observe};
use crate::state::AppState;

pub const TOKENS_PATH: &str = "/internal/v1/events/tokens";
pub const REVOKE_PATH: &str = "/internal/v1/events/revoke";

pub fn internal_routes(state: &AppState, listener: Listener) -> Router {
    Router::new()
        .route(TOKENS_PATH, post(token::mint))
        .route(REVOKE_PATH, post(token::revoke))
        .layer(from_fn_with_state(state.clone(), budget))
        .layer(from_fn_with_state(state.clone(), database_gate))
        .layer(from_fn_with_state(listener, observe))
        .with_state(state.clone())
}
