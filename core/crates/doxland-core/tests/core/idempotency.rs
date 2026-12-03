use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use doxland_core::crypto::b64url_decode_exact;
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, header, internal_body, paste_body, random_ip};

async fn create(h: &Harness, ip: &str, keys: &[&str], body: &Value) -> Reply {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/pastes")
        .header("x-forwarded-for", ip)
        .header("content-type", "application/json");
    for key in keys {
        builder = builder.header("idempotency-key", *key);
    }
    let mut request = builder
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    Harness::send(&h.public, request).await
}

async fn paste_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM core.pastes")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_retried_create_replays_the_first_answer(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let ip = random_ip();
    let body = paste_body(&json!({"title": "once only"}));
    let key = "\"1f6c0c2e-6f2a-4c55-9d1e-7b0a5c9d3e21\"";
    let first = create(&h, &ip, &[key], &body).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert!(first.headers.get("idempotency-replayed").is_none());
    let token = first.json()["delete_token"].as_str().unwrap().to_owned();
    let before = paste_count(&pool).await;
    for _ in 0..5 {
        let again = create(&h, &ip, &["1f6c0c2e-6f2a-4c55-9d1e-7b0a5c9d3e21"], &body).await;
        assert_eq!(again.status, StatusCode::CREATED, "{}", again.text());
        assert_eq!(header(&again, "idempotency-replayed"), "true");
        assert_eq!(again.json()["paste"], first.json()["paste"]);
        assert_eq!(again.json()["delete_token"], token);
    }
    assert_eq!(paste_count(&pool).await, before);
    let stored: (String, Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT response::text, token_box_sealed, response_sealed FROM core.idempotency_keys",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored.0, "{}");
    assert_eq!(&stored.2[..4], b"DXS1");
    let raw = b64url_decode_exact::<32>(token.strip_prefix("dlt_").unwrap()).unwrap();
    assert_eq!(&stored.1[..4], b"DXS1");
    assert_eq!(stored.1.len(), 111);
    assert!(!stored.1.windows(raw.len()).any(|window| window == raw));
    let deleted = h
        .public(
            Method::DELETE,
            &format!(
                "/api/v1/pastes/{}",
                first.json()["paste"]["id"].as_str().unwrap()
            ),
            &ip,
            None,
            None,
        )
        .await;
    assert_eq!(deleted.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn keys_are_validated_scoped_and_bound_to_the_request(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let ip = random_ip();
    let key = "client-key-0000000001";
    let body = paste_body(&json!({}));
    assert_eq!(
        create(&h, &ip, &[key], &body).await.status,
        StatusCode::CREATED
    );
    let changed = create(&h, &ip, &[key], &paste_body(&json!({"title": "changed"}))).await;
    assert_eq!(changed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(changed.code(), "idempotency_key_mismatch");
    let other_ip = create(&h, &random_ip(), &[key], &body).await;
    assert_eq!(other_ip.status, StatusCode::CREATED);
    assert!(other_ip.headers.get("idempotency-replayed").is_none());
    for bad in [
        "short",
        "has space in key value",
        &"k".repeat(65),
        "\"unbalanced-key-value",
    ] {
        let reply = create(&h, &ip, &[bad], &body).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(reply.code(), "invalid_idempotency_key");
    }
    let twice = create(&h, &ip, &[key, key], &body).await;
    assert_eq!(twice.code(), "invalid_idempotency_key");
    let member = create(&h, &ip, &[], &paste_body(&json!({"idempotency_key": key}))).await;
    assert_eq!(member.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        member.json()["error"]["fields"]["idempotency_key"],
        json!(["invalid"])
    );
    let fresh_pow = create(
        &h,
        &ip,
        &[key],
        &paste_body(
            &json!({"pow": {"challenge": "v1.paste.16.1.AAAAAAAAAAAAAAAAAAAAAA.x", "nonce": "1"}}),
        ),
    )
    .await;
    assert_eq!(
        fresh_pow.status,
        StatusCode::CREATED,
        "{}",
        fresh_pow.text()
    );
    assert_eq!(header(&fresh_pow, "idempotency-replayed"), "true");
}

#[sqlx::test(migrations = false)]
async fn replays_spend_reads_instead_of_the_create_class(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ip = random_ip();
    let body = paste_body(&json!({}));
    let key = "nopow-key-000000000001";
    assert_eq!(
        create(&h, &ip, &[key], &body).await.status,
        StatusCode::CREATED
    );
    for _ in 0..6 {
        let reply = create(&h, &ip, &[key], &body).await;
        assert_eq!(reply.status, StatusCode::CREATED);
        assert!(header(&reply, "ratelimit").starts_with("\"paste_read\""));
    }
    assert_eq!(
        create(&h, &ip, &[], &body).await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        create(&h, &ip, &[], &body).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[sqlx::test(migrations = false)]
async fn concurrent_retries_create_exactly_one_paste(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let ip = random_ip();
    let body = paste_body(&json!({"title": "raced"}));
    let key = "race-key-0000000000001";
    let before = paste_count(&pool).await;
    let replies = futures_join(&h, &ip, key, &body).await;
    let mut ids = Vec::new();
    for reply in &replies {
        match reply.status {
            StatusCode::CREATED => ids.push(reply.json()["paste"]["id"].clone()),
            StatusCode::CONFLICT => {
                assert_eq!(reply.code(), "idempotency_in_progress");
                assert_eq!(header(reply, "retry-after"), "1");
            }
            other => panic!("unexpected {other}: {}", reply.text()),
        }
    }
    assert!(!ids.is_empty());
    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));
    assert_eq!(paste_count(&pool).await, before + 1);
}

async fn futures_join(h: &Harness, ip: &str, key: &str, body: &Value) -> Vec<Reply> {
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let router = h.public.clone();
        let ip = ip.to_owned();
        let key = key.to_owned();
        let payload = serde_json::to_vec(body).unwrap();
        tasks.spawn(async move {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/pastes")
                .header("x-forwarded-for", ip)
                .header("content-type", "application/json")
                .header("idempotency-key", key)
                .body(Body::from(payload))
                .unwrap();
            request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
                "127.0.0.1:40000".parse().unwrap(),
            ));
            Harness::send(&router, request).await
        });
    }
    let mut replies = Vec::new();
    while let Some(reply) = tasks.join_next().await {
        replies.push(reply.unwrap());
    }
    replies
}

#[sqlx::test(migrations = false)]
async fn keyed_creates_never_need_a_second_pool_connection(pool: PgPool) {
    let h = Harness::with_connections(pool.clone(), 2).await;
    let before = paste_count(&pool).await;
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..6 {
        let router = h.public.clone();
        let payload =
            serde_json::to_vec(&paste_body(&json!({"title": format!("pool {index}")}))).unwrap();
        tasks.spawn(async move {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/pastes")
                .header("x-forwarded-for", random_ip())
                .header("content-type", "application/json")
                .header("idempotency-key", format!("pool-key-{index:016}"))
                .body(Body::from(payload))
                .unwrap();
            request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
                "127.0.0.1:40000".parse().unwrap(),
            ));
            Harness::send(&router, request).await
        });
    }
    while let Some(reply) = tasks.join_next().await {
        let reply = reply.unwrap();
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    }
    assert_eq!(paste_count(&pool).await, before + 6);
    let blocked = paste_body(&json!({"content": "blocked within the transaction\n"}));
    let digest = doxland_store::BlobHash::of(b"blocked within the transaction\n");
    sqlx::query(
        "INSERT INTO core.blocked_hashes (kind, hash, reason, created_by) \
         VALUES ('exact', $1, 'test', uuidv7())",
    )
    .bind(digest.0)
    .execute(&pool)
    .await
    .unwrap();
    let refused = create(&h, &random_ip(), &["pool-key-blocked-0001"], &blocked).await;
    assert_eq!(
        refused.status,
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
        "{}",
        refused.text()
    );
    assert_eq!(refused.code(), "blocked_content");
    assert_eq!(paste_count(&pool).await, before + 6);
}

#[sqlx::test(migrations = false)]
async fn web_form_tokens_replay_through_the_internal_member(pool: PgPool) {
    let h = Harness::new(pool).await;
    let anon = Actor::anon();
    let body = internal_body(
        &json!({"idempotency_key": "form-0123456789abcdefghijklmnopqrstuvwxyzABCDEFG"}),
    );
    let first = h.post("/internal/v1/pastes", &anon, &body).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    let token = first.json()["delete_token"].clone();
    assert!(token.is_string());
    let again = h
        .post("/internal/v1/pastes", &Actor::anon_at(&anon.ip), &body)
        .await;
    assert_eq!(again.status, StatusCode::CREATED);
    assert_eq!(header(&again, "idempotency-replayed"), "true");
    assert_eq!(again.json()["delete_token"], token);
    assert_eq!(again.json()["paste"]["status"], "active");
    let user = Actor::user("alice_01", "user");
    let owned = internal_body(&json!({"idempotency_key": "form-owned-0123456789"}));
    let first = h.post("/internal/v1/pastes", &user, &owned).await;
    let again = h.post("/internal/v1/pastes", &user, &owned).await;
    assert_eq!(header(&again, "idempotency-replayed"), "true");
    assert!(again.json()["delete_token"].is_null());
    assert_eq!(again.json()["paste"]["id"], first.json()["paste"]["id"]);
    let public_reply = create(
        &h,
        &anon.ip,
        &["form-0123456789abcdefghijklmnopqrstuvwxyzABCDEFG"],
        &paste_body(&json!({})),
    )
    .await;
    assert_eq!(public_reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(public_reply.code(), "idempotency_key_mismatch");
    let bad = h
        .post(
            "/internal/v1/pastes",
            &anon,
            &internal_body(&json!({"idempotency_key": "x y"})),
        )
        .await;
    assert_eq!(bad.code(), "invalid_idempotency_key");
}
