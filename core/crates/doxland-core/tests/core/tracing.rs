use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::ConnectInfo;
use http::{Method, Request, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, Signing, internal_body, paste_body};

const PARENT: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

async fn latest_traceparent(pool: &PgPool) -> Option<String> {
    sqlx::query_scalar("SELECT traceparent FROM core.outbox ORDER BY id DESC LIMIT 1")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn internal_callers_continue_their_trace_into_the_outbox(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let actor = Actor::user("alice_01", "user");
    let body = serde_json::to_vec(&internal_body(&json!({}))).unwrap();
    let mut signing = Signing::new(Method::POST, "/internal/v1/pastes", &actor, body.clone());
    signing.traceparent = Some(PARENT.to_owned());
    signing
        .headers
        .push(("tracestate", "vendor=opaque".to_owned()));
    assert_eq!(h.signed(&signing).await.status, StatusCode::CREATED);
    let stored = latest_traceparent(&pool).await.unwrap();
    let parsed = doxland_core::trace::parse_traceparent(&stored).unwrap();
    assert_eq!(parsed.trace_id.to_hex(), "0af7651916cd43dd8448eb211c80319c");
    assert_ne!(parsed.parent_id.to_hex(), "b7ad6b7169203331");
    assert!(parsed.sampled);
    let mut signing = Signing::new(Method::POST, "/internal/v1/pastes", &actor, body);
    signing.traceparent =
        Some("00-00000000000000000000000000000000-b7ad6b7169203331-01".to_owned());
    assert_eq!(h.signed(&signing).await.status, StatusCode::CREATED);
    let stored = latest_traceparent(&pool).await.unwrap();
    assert!(!stored.contains("0af7651916cd43dd8448eb211c80319c"));
    assert!(doxland_core::trace::parse_traceparent(&stored).is_some());
}

async fn public_from(
    h: &Harness,
    peer: &str,
    headers: &[(&str, String)],
    body: &serde_json::Value,
) -> crate::common::Reply {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/pastes")
        .header("content-type", "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let mut request = builder
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>(peer.parse().unwrap()));
    Harness::send(&h.public, request).await
}

#[sqlx::test(migrations = false)]
async fn public_clients_cannot_choose_trace_ids_or_deadlines(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_01", "user");
    let key = h
        .post(
            "/internal/v1/account/api-keys",
            &alice,
            &json!({"name": "cli"}),
        )
        .await
        .json()["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let auth = format!("Bearer {key}");
    let past = (now_ms() - 10_000).to_string();
    let untrusted = public_from(
        &h,
        "198.51.100.77:5000",
        &[
            ("authorization", auth.clone()),
            ("traceparent", PARENT.to_owned()),
            ("x-doxland-deadline", past.clone()),
        ],
        &paste_body(&json!({})),
    )
    .await;
    assert_eq!(
        untrusted.status,
        StatusCode::CREATED,
        "{}",
        untrusted.text()
    );
    let stored = latest_traceparent(&pool).await.unwrap();
    assert!(!stored.contains("0af7651916cd43dd8448eb211c80319c"));
    let trusted = public_from(
        &h,
        "127.0.0.1:5000",
        &[
            ("authorization", auth.clone()),
            ("traceparent", PARENT.to_owned()),
        ],
        &paste_body(&json!({})),
    )
    .await;
    assert_eq!(trusted.status, StatusCode::CREATED);
    let stored = latest_traceparent(&pool).await.unwrap();
    assert!(stored.contains("0af7651916cd43dd8448eb211c80319c"));
    let expired = public_from(
        &h,
        "127.0.0.1:5000",
        &[("authorization", auth), ("x-doxland-deadline", past)],
        &paste_body(&json!({})),
    )
    .await;
    assert_eq!(expired.status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(expired.code(), "timeout");
}

#[sqlx::test(migrations = false)]
async fn expired_deadlines_answer_504_without_work(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let actor = Actor::user("alice_01", "user");
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM core.pastes")
        .fetch_one(&pool)
        .await
        .unwrap();
    let body = serde_json::to_vec(&internal_body(&json!({}))).unwrap();
    let mut signing = Signing::new(Method::POST, "/internal/v1/pastes", &actor, body.clone());
    signing.deadline = Some((now_ms() - 1).to_string());
    let reply = h.signed(&signing).await;
    assert_eq!(reply.status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(reply.code(), "timeout");
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM core.pastes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, after);
    for deadline in [
        (now_ms() + 20_000).to_string(),
        "garbage".to_owned(),
        (now_ms() + 900_000).to_string(),
    ] {
        let mut signing = Signing::new(Method::POST, "/internal/v1/pastes", &actor, body.clone());
        signing.deadline = Some(deadline.clone());
        assert_eq!(
            h.signed(&signing).await.status,
            StatusCode::CREATED,
            "{deadline}"
        );
    }
    let mut tight = Signing::new(Method::GET, "/internal/v1/languages", &actor, Vec::new());
    tight.deadline = Some((now_ms() + 5).to_string());
    assert_eq!(h.signed(&tight).await.status, StatusCode::OK);
}
