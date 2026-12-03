pub mod jobs;
mod keys;
pub mod live;
mod messages;
pub(crate) mod wire;

use axum::Router;
use axum::routing::{get, post, put};

use crate::http::internal::{Need, guard};
use crate::state::AppState;

pub use wire::api_error;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/dm/identity",
            g(
                Need::User,
                get(keys::identity)
                    .post(keys::create_identity)
                    .delete(keys::remove_identity),
            ),
        )
        .route(
            "/internal/v1/dm/identity/reset",
            g(Need::User, post(keys::reset_identity)),
        )
        .route(
            "/internal/v1/dm/roster",
            g(Need::User, put(keys::put_roster)),
        )
        .route(
            "/internal/v1/dm/devices",
            g(Need::User, post(keys::add_device)),
        )
        .route(
            "/internal/v1/dm/devices/{id}",
            g(Need::User, axum::routing::delete(keys::remove_device)),
        )
        .route(
            "/internal/v1/dm/devices/{id}/keys",
            g(Need::User, post(keys::upload_keys)),
        )
        .route(
            "/internal/v1/dm/devices/{id}/fallback",
            g(Need::User, post(keys::rotate_fallback)),
        )
        .route(
            "/internal/v1/dm/users/{username}/identity",
            g(Need::User, get(keys::peer_identity)),
        )
        .route(
            "/internal/v1/dm/users/{username}/devices/{id}/bundle",
            g(Need::User, get(keys::bundle)),
        )
        .route(
            "/internal/v1/dm/bundles",
            g(Need::User, post(keys::bundles)),
        )
        .route(
            "/internal/v1/dm/with/{username}",
            g(Need::User, get(messages::with)),
        )
        .route(
            "/internal/v1/dm/with/{username}/wait",
            g(Need::User, post(messages::wait)),
        )
        .route(
            "/internal/v1/dm/conversations",
            g(Need::User, get(messages::conversations)),
        )
        .route(
            "/internal/v1/dm/requests",
            g(Need::User, get(messages::requests)),
        )
        .route(
            "/internal/v1/dm/conversations/{conv}/{action}",
            g(Need::User, post(messages::act)),
        )
        .route("/internal/v1/dm/send", g(Need::User, post(messages::send)))
        .route(
            "/internal/v1/dm/pending/{device}",
            g(Need::User, get(messages::pending)),
        )
        .route(
            "/internal/v1/dm/pending/{device}/ack",
            g(Need::User, post(messages::ack)),
        )
        .route(
            "/internal/v1/dm/unread",
            g(Need::User, get(messages::unread)),
        )
        .route(
            "/internal/v1/dm/settings",
            g(
                Need::User,
                get(messages::settings).put(messages::put_settings),
            ),
        )
        .route(
            "/internal/v1/dm/reports",
            g(Need::User, post(messages::report)),
        )
        .route(
            "/internal/v1/dm/live-token",
            g(Need::User, post(live::mint)),
        )
        .route(
            "/internal/v1/mod/reports/{id}/messages",
            g(Need::Staff, get(messages::evidence)),
        )
}

pub fn public_routes(state: &AppState) -> axum::Router {
    live::routes(state)
}
