use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply};

const VECTORS: &str = include_str!("../../../../../docs/vectors/e2e-v2.json");

fn display_envelope() -> (String, Vec<u8>) {
    let all: Value = serde_json::from_str(VECTORS).unwrap();
    let photo = &all["photos"]["positive"][0]["photos"][0];
    let header = hex::decode(photo["variants"][1]["header_hex"].as_str().unwrap()).unwrap();
    let bytes = all["photos"]["positive"][0]["envelopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            URL_SAFE_NO_PAD
                .decode(item["armored"].as_str().unwrap())
                .unwrap()
        })
        .find(|bytes| bytes.starts_with(&header))
        .unwrap();
    (photo["att_id_hex"].as_str().unwrap().to_owned(), bytes)
}

async fn send(
    router: &Router,
    method: Method,
    target: &str,
    headers: &[(&str, String)],
    body: Vec<u8>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(target);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let mut request = builder.body(Body::from(body)).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    Harness::send(router, request).await
}

fn hardened(reply: &Reply) {
    assert_eq!(reply.headers["x-content-type-options"], "nosniff");
    assert_eq!(
        reply.headers["content-security-policy"],
        "default-src 'none'; sandbox"
    );
    assert_eq!(reply.headers["cross-origin-resource-policy"], "same-origin");
    assert_eq!(reply.headers["referrer-policy"], "no-referrer");
    assert!(reply.headers.get("set-cookie").is_none());
}

#[sqlx::test(migrations = false)]
async fn media_protected_upload_runs_through_the_upload_routes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let media = doxland_core::media::public_routes(&h.state);
    let alice = Actor::plain("alice_media");
    let (att_id, envelope) = display_envelope();
    let total = envelope.len();
    let started = h
        .post(
            "/internal/v1/uploads",
            &alice,
            &json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": total, "att_id": att_id, "variant": 3}),
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.text());
    let body = started.json();
    let id = body["id"].as_str().unwrap().to_owned();
    let token = body["token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 43);
    assert_eq!(body["chunk"], 1_048_576);
    let target = format!("/up/{id}");
    let bearer = format!("Bearer {token}");
    let range = format!("bytes 0-{}/{total}", total - 1);
    let anonymous = send(
        &media,
        Method::PUT,
        &target,
        &[("content-range", range.clone())],
        envelope.clone(),
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::NOT_FOUND);
    hardened(&anonymous);
    let wrong = format!("Bearer {}", "A".repeat(43));
    let stranger = send(
        &media,
        Method::GET,
        &target,
        &[("authorization", wrong)],
        Vec::new(),
    )
    .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    let short = send(
        &media,
        Method::PUT,
        &target,
        &[
            ("authorization", bearer.clone()),
            ("content-range", format!("bytes 0-9/{total}")),
        ],
        envelope.clone(),
    )
    .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    let malformed = send(
        &media,
        Method::PUT,
        &target,
        &[
            ("authorization", bearer.clone()),
            ("content-range", "bytes 00-1/2".to_owned()),
        ],
        vec![0, 0],
    )
    .await;
    assert_eq!(malformed.status, StatusCode::BAD_REQUEST);
    let done = send(
        &media,
        Method::PUT,
        &target,
        &[("authorization", bearer.clone()), ("content-range", range)],
        envelope,
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    hardened(&done);
    assert_eq!(done.json()["state"], "complete");
    assert_eq!(done.json()["received"], json!([[0, total]]));
    let status = send(
        &media,
        Method::GET,
        &target,
        &[("authorization", bearer)],
        Vec::new(),
    )
    .await;
    assert_eq!(status.json(), done.json());
    let discarded = h
        .post(
            &format!("/internal/v1/uploads/{id}/discard"),
            &Actor::plain("bob_media"),
            &json!({}),
        )
        .await;
    assert_eq!(discarded.status, StatusCode::NOT_FOUND);
    let discarded = h
        .post(
            &format!("/internal/v1/uploads/{id}/discard"),
            &alice,
            &json!({}),
        )
        .await;
    assert_eq!(discarded.status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn media_uploads_refuse_bad_bodies_and_switched_off_public_photos(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::plain("carol_media");
    let public = h
        .post(
            "/internal/v1/uploads",
            &alice,
            &json!({"purpose": "paste_photo", "mode": "public", "declared_bytes": 1000, "orientation": 1}),
        )
        .await;
    assert_eq!(public.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(public.code(), "photo_unavailable");
    for body in [
        json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 1000, "att_id": "00", "variant": 3}),
        json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 1000, "att_id": "00112233445566778899aabbccddeeff", "variant": 9}),
        json!({"purpose": "avatar", "mode": "e2e", "declared_bytes": 1000}),
        json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 1000, "att_id": "00112233445566778899aabbccddeeff", "variant": 3, "extra": true}),
        json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 99_000_000, "att_id": "00112233445566778899aabbccddeeff", "variant": 3}),
    ] {
        let reply = h.post("/internal/v1/uploads", &alice, &body).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.text()
        );
    }
    let guest = h
        .post(
            "/internal/v1/uploads",
            &Actor::anon(),
            &json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 1000}),
        )
        .await;
    assert!(guest.status.is_client_error());
}

#[sqlx::test(migrations = false)]
async fn media_banned_accounts_stage_nothing_and_starts_are_rate_limited(pool: PgPool) {
    let h = Harness::new(pool).await;
    let body = json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 5000,
        "att_id": "00112233445566778899aabbccddeeff", "variant": 3});
    let erin = Actor::plain("erin_media");
    let banned = h
        .post(
            "/internal/v1/mod/bans",
            &Actor::user("root_media", "admin"),
            &json!({"kind": "user", "subject": erin.id(), "reason": "abuse", "expires_at": null}),
        )
        .await;
    assert_eq!(banned.status, StatusCode::CREATED, "{}", banned.text());
    let refused = h.post("/internal/v1/uploads", &erin, &body).await;
    assert_eq!(refused.code(), "banned");
    let staged: i64 = sqlx::query_scalar("SELECT count(*) FROM staged_uploads")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(staged, 0);
    let frank = Actor::plain("frank_media");
    let mut codes = Vec::new();
    for _ in 0..40 {
        let reply = h.post("/internal/v1/uploads", &frank, &body).await;
        if reply.status != StatusCode::CREATED {
            codes.push(reply.code());
        }
    }
    assert!(codes.iter().any(|code| code == "photo_limit"), "{codes:?}");
    assert_eq!(codes.last().map(String::as_str), Some("rate_limited"));
}

#[sqlx::test(migrations = false)]
async fn media_serving_routes_answer_unknown_objects_alike(pool: PgPool) {
    let h = Harness::new(pool).await;
    let media = doxland_core::media::public_routes(&h.state);
    for target in [
        "/i/AAAAAAAAAAAAAAAAAAAAAA/display".to_owned(),
        "/i/AAAAAAAAAAAAAAAAAAAAAA/huge".to_owned(),
        "/i/short/display".to_owned(),
        format!("/e/{}", "A".repeat(72)),
        "/e/garbage".to_owned(),
        "/up/00000000-0000-0000-0000-000000000000".to_owned(),
    ] {
        let reply = send(&media, Method::GET, &target, &[], Vec::new()).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{target}");
        hardened(&reply);
    }
    let scanner = h
        .get(
            "/internal/v1/scanner/photos/AAAAAAAAAAAA/0",
            &Actor::scanner(),
        )
        .await;
    assert_eq!(scanner.status, StatusCode::NOT_FOUND);
    let verdict = h
        .post(
            "/internal/v1/scanner/photos/AAAAAAAAAAAA/0/verdict",
            &Actor::scanner(),
            &json!({"result": "clear", "reference": null}),
        )
        .await;
    assert_eq!(verdict.status, StatusCode::NOT_FOUND, "{}", verdict.text());
    for bad in [
        json!({"result": "clear", "reference": "ref-1"}),
        json!({"result": "match", "reference": "bad reference"}),
        json!({"result": "maybe", "reference": null}),
    ] {
        let refused = h
            .post(
                "/internal/v1/scanner/photos/AAAAAAAAAAAA/0/verdict",
                &Actor::scanner(),
                &bad,
            )
            .await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let user = h
        .get(
            "/internal/v1/scanner/photos/AAAAAAAAAAAA/0",
            &Actor::plain("dave_media"),
        )
        .await;
    assert!(user.status.is_client_error() && user.status != StatusCode::NOT_FOUND);
    let queue = h
        .get(
            "/internal/v1/mod/photos",
            &Actor::user("mod_media", "moderator"),
        )
        .await;
    assert_eq!(queue.status, StatusCode::OK, "{}", queue.text());
    assert_eq!(queue.json(), json!({"items": [], "next": null}));
}
