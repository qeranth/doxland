use http::StatusCode;
use sqlx::PgPool;

use crate::common::{Actor, Harness, header};

#[sqlx::test(migrations = false)]
async fn messages_off_closes_every_message_route_and_nothing_else(pool: PgPool) {
    let h = Harness::messages_off(pool).await;
    let actor = Actor::user("switch_01", "user");
    for target in [
        "/internal/v1/dm/unread",
        "/internal/v1/dm/settings",
        "/internal/v1/dm/conversations",
        "/internal/v1/groups",
        "/internal/v1/groups/unread",
        "/internal/v1/crews/abc/chat",
    ] {
        let reply = h.get(target, &actor).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{target}");
        assert_eq!(reply.code(), "messages_off", "{target}");
        assert_eq!(header(&reply, "retry-after"), "3600", "{target}");
    }
    let unsigned = Actor::anon();
    let mut refused = crate::common::Signing::new(
        http::Method::GET,
        "/internal/v1/dm/unread",
        &unsigned,
        Vec::new(),
    );
    refused
        .headers
        .push(("x-doxland-signature", "0".repeat(64)));
    assert_eq!(
        Harness::send(&h.internal, refused.request()).await.status,
        StatusCode::UNAUTHORIZED
    );
    for target in [
        "/internal/v1/archive",
        "/internal/v1/notifications/count",
        "/internal/v1/crews/abc/members",
        "/internal/v1/dmx",
        "/internal/v1/groupsx",
    ] {
        let reply = h.get(target, &actor).await;
        assert_ne!(reply.code(), "messages_off", "{target}");
    }
}

#[sqlx::test(migrations = false)]
async fn messages_on_serves_the_message_routes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("switch_02", "user");
    let reply = h.get("/internal/v1/dm/unread", &actor).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}
