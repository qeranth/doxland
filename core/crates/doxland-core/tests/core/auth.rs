use axum::body::Body;
use http::{Method, Request, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, Signing};

const LANGUAGES: &str = "/internal/v1/languages";

fn unauthorized(reply: &crate::common::Reply) {
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.text());
    assert_eq!(
        reply.json(),
        json!({"error":{"code":"unauthorized","message":"Request signature is invalid."}})
    );
}

#[sqlx::test(migrations = false)]
async fn valid_signatures_pass_and_replays_fail(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon();
    let signing = Signing::new(Method::GET, LANGUAGES, &actor, Vec::new());
    let first = h.signed(&signing).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(
        first.json()["languages"][0],
        json!({"id":"text","name":"Plain text"})
    );
    unauthorized(&h.signed(&signing).await);
}

#[sqlx::test(migrations = false)]
async fn every_signed_field_is_bound(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("alice_01", "user");
    let body = serde_json::to_vec(&json!({"scope": "paste"})).unwrap();
    let headers = [
        ("x-doxland-timestamp", "1793426600"),
        ("x-doxland-nonce", "AAAAAAAAAAAAAAAAAAAAAA"),
        ("x-doxland-actor", "anon"),
        ("x-doxland-actor-name", "bob_02"),
        ("x-doxland-client-ip", "203.0.113.99"),
        (
            "x-doxland-signature",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        ("x-doxland-key-id", "scanner-1"),
    ];
    for (name, value) in headers {
        let mut request = Signing::new(
            Method::POST,
            "/internal/v1/pow/challenge",
            &actor,
            body.clone(),
        )
        .request();
        request.headers_mut().insert(name, value.parse().unwrap());
        unauthorized(&Harness::send(&h.internal, request).await);
    }
    let mut request = Signing::new(
        Method::POST,
        "/internal/v1/pow/challenge",
        &actor,
        body.clone(),
    )
    .request();
    *request.uri_mut() = "/internal/v1/pow/challenge?x=1".parse().unwrap();
    unauthorized(&Harness::send(&h.internal, request).await);
    let request = Signing::new(
        Method::POST,
        "/internal/v1/pow/challenge",
        &actor,
        body.clone(),
    )
    .request();
    let (parts, _) = request.into_parts();
    let tampered = Request::from_parts(parts, Body::from(r#"{"scope":"report"}"#));
    unauthorized(&Harness::send(&h.internal, tampered).await);
    let mut request =
        Signing::new(Method::POST, "/internal/v1/pow/challenge", &actor, body).request();
    request.headers_mut().remove("x-doxland-nonce");
    unauthorized(&Harness::send(&h.internal, request).await);
}

#[sqlx::test(migrations = false)]
async fn skew_beyond_a_minute_fails(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon();
    for delta in [-61, 61, -3600] {
        let mut signing = Signing::new(Method::GET, LANGUAGES, &actor, Vec::new());
        signing.timestamp += delta;
        unauthorized(&h.signed(&signing).await);
    }
    let mut signing = Signing::new(Method::GET, LANGUAGES, &actor, Vec::new());
    signing.timestamp -= 50;
    assert_eq!(h.signed(&signing).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn callers_cannot_borrow_each_others_actors(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut scanner_as_anon = Actor::anon();
    scanner_as_anon.key_id = "scanner-1";
    unauthorized(&h.get(LANGUAGES, &scanner_as_anon).await);
    let mut web_as_scanner = Actor::scanner();
    web_as_scanner.key_id = "web-1";
    unauthorized(&h.get(LANGUAGES, &web_as_scanner).await);
    let mut unknown = Actor::anon();
    unknown.key_id = "web-2";
    unauthorized(&h.get(LANGUAGES, &unknown).await);
    let mut bad_ip = Actor::anon();
    bad_ip.ip = "::ffff:10.0.0.1".to_owned();
    unauthorized(&h.get(LANGUAGES, &bad_ip).await);
    let mut bad_name = Actor::user("alice_01", "user");
    bad_name.name = "Alice".to_owned();
    unauthorized(&h.get(LANGUAGES, &bad_name).await);
    let mut bad_role = Actor::user("alice_01", "user");
    bad_role.claim = bad_role.claim.replace(":user", ":root");
    unauthorized(&h.get(LANGUAGES, &bad_role).await);
    assert_eq!(
        h.get(LANGUAGES, &Actor::scanner()).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn routes_enforce_their_actor(pool: PgPool) {
    let h = Harness::new(pool).await;
    let scanner = Actor::scanner();
    let reply = h.create(&scanner, &json!({})).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");
    let anon = Actor::anon();
    assert_eq!(
        h.get("/internal/v1/scanner/pastes/Ab3dE5gH9jK1", &anon)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/internal/v1/mod/stats", &anon).await.status,
        StatusCode::FORBIDDEN
    );
    let user = Actor::user("alice_01", "user");
    assert_eq!(
        h.get("/internal/v1/mod/stats", &user).await.status,
        StatusCode::FORBIDDEN
    );
    let moderator = Actor::user("mod_ayse", "moderator");
    assert_eq!(
        h.get("/internal/v1/mod/stats", &moderator).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/internal/v1/mod/audit", &moderator).await.status,
        StatusCode::FORBIDDEN
    );
    let admin = Actor::user("root_admin", "admin");
    assert_eq!(
        h.get("/internal/v1/mod/audit", &admin).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/internal/v1/account/api-keys", &anon).await.status,
        StatusCode::FORBIDDEN
    );
    let verify = h
        .post(
            "/internal/v1/pow/verify",
            &user,
            &json!({"scope":"register","challenge":"x","nonce":"1"}),
        )
        .await;
    assert_eq!(verify.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn ambiguous_requests_are_refused(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon();
    unauthorized(
        &h.get("/internal/v1/pastes%2FAb3dE5gH9jK1/view", &actor)
            .await,
    );
    unauthorized(&h.get("/internal/v1/archive/../stats", &actor).await);
    let duplicate = h.get("/internal/v1/archive?limit=1&limit=2", &actor).await;
    assert_eq!(duplicate.status, StatusCode::BAD_REQUEST);
    let long = format!("/internal/v1/archive?after={}", "a".repeat(2100));
    assert_eq!(h.get(&long, &actor).await.status, StatusCode::BAD_REQUEST);
    let unknown_param = h.get("/internal/v1/archive?sort=asc", &actor).await;
    assert_eq!(unknown_param.status, StatusCode::BAD_REQUEST);
    let outside = Request::builder().uri("/up").body(Body::empty()).unwrap();
    let reply = Harness::send(&h.internal, outside).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    let unsigned = Request::builder()
        .uri("/internal/v1/stats")
        .body(Body::empty())
        .unwrap();
    unauthorized(&Harness::send(&h.internal, unsigned).await);
    let missing = h.get("/internal/v1/nothing-here", &actor).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let wrong_method = h.get("/internal/v1/pastes", &actor).await;
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(wrong_method.code(), "method_not_allowed");
}

#[sqlx::test(migrations = false)]
async fn bodies_are_capped_and_typed(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon();
    let big = vec![b'a'; 256 * 1024 + 1];
    let reply = h
        .signed(&Signing::new(
            Method::POST,
            "/internal/v1/reports",
            &actor,
            big,
        ))
        .await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reply.code(), "payload_too_large");
    let mut request =
        Signing::new(Method::POST, "/internal/v1/reports", &actor, b"{}".to_vec()).request();
    request
        .headers_mut()
        .insert("content-type", "text/plain".parse().unwrap());
    let reply = Harness::send(&h.internal, request).await;
    assert_eq!(reply.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let reply = h
        .signed(&Signing::new(
            Method::POST,
            "/internal/v1/reports",
            &actor,
            b"{\"a\":1,\"a\":2}".to_vec(),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_json");
    let reply = h
        .signed(&Signing::new(
            Method::GET,
            LANGUAGES,
            &actor,
            b"{}".to_vec(),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn json_responses_carry_the_spec_headers(pool: PgPool) {
    let h = Harness::new(pool).await;
    let reply = h.get(LANGUAGES, &Actor::anon()).await;
    for (name, value) in [
        ("content-type", "application/json"),
        (
            "content-security-policy",
            "default-src 'none'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert_eq!(crate::common::header(&reply, name), value, "{name}");
    }
    assert!(reply.headers.get("set-cookie").is_none());
    assert!(reply.headers.get("access-control-allow-origin").is_none());
}
