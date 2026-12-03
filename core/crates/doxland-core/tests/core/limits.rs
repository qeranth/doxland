use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, HttpBody};
use bytes::Bytes;
use doxland_core::http::internal;
use http::{Method, StatusCode};
use hyper::body::Frame;
use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::common::{Actor, Harness, Signing, internal_body};

struct Stalled;

impl HttpBody for Stalled {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Pending
    }
}

#[sqlx::test(migrations = false)]
async fn slow_bodies_time_out(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut listener = crate::common::internal_listener();
    listener.timeout = Duration::from_millis(200);
    let router = internal::router(&h.state, listener);
    let actor = Actor::anon();
    let request =
        Signing::new(Method::POST, "/internal/v1/reports", &actor, b"{}".to_vec()).request();
    let (parts, _) = request.into_parts();
    let stalled = http::Request::from_parts(parts, Body::new(Stalled));
    let reply = Harness::send(&router, stalled).await;
    assert_eq!(reply.status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(reply.code(), "timeout");
}

#[sqlx::test(migrations = false)]
async fn saturated_listeners_shed_load(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut listener = crate::common::internal_listener();
    listener.permits = Arc::new(Semaphore::new(0));
    let router = internal::router(&h.state, listener);
    let actor = Actor::anon();
    let request = Signing::new(Method::GET, "/internal/v1/languages", &actor, Vec::new()).request();
    let reply = Harness::send(&router, request).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.code(), "overloaded");
    assert_eq!(crate::common::header(&reply, "retry-after"), "2");
}

#[sqlx::test(migrations = false)]
async fn concurrent_uploads_are_bounded(pool: PgPool) {
    let h = Harness::new(pool).await;
    let held = Arc::clone(&h.state.internal_uploads)
        .acquire_many_owned(u32::try_from(doxland_core::state::UPLOAD_CONCURRENCY).unwrap())
        .await
        .unwrap();
    let refused = h.create(&Actor::anon(), &serde_json::json!({})).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.code(), "overloaded");
    let other = h.get("/internal/v1/languages", &Actor::anon()).await;
    assert_eq!(other.status, StatusCode::OK);
    drop(held);
    let accepted = h
        .post(
            "/internal/v1/pastes",
            &Actor::anon(),
            &internal_body(&serde_json::json!({})),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::CREATED);
}
