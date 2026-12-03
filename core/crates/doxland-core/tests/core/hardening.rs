use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::response::Response;
use doxland_core::http::budget::{ResponseBudget, SUBJECT_UNITS, TOTAL_UNITS};
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::common::{Actor, Harness, Signing, header, paste_body};

const IP: &str = "198.51.100.77";
const OTHER_IP: &str = "203.0.113.9";

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

async fn api_key(h: &Harness, actor: &Actor) -> String {
    let reply = h
        .post(
            "/internal/v1/account/api-keys",
            actor,
            &json!({"name": "cli"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()["key"].as_str().unwrap().to_owned()
}

fn public_request(method: Method, target: &str, client_ip: &str, body: Vec<u8>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(target)
        .header("x-forwarded-for", client_ip);
    if !body.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let mut request = builder.body(Body::from(body)).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    request
}

async fn unread(h: &Harness, target: &str, client_ip: &str) -> Response {
    h.public
        .clone()
        .oneshot(public_request(Method::GET, target, client_ip, Vec::new()))
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn raw_of_a_private_paste_is_never_shared_cacheable(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let key = api_key(&h, &alice).await;
    let refused = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            IP,
            Some(&key),
            Some(&paste_body(&json!({"password": "correct horse"}))),
        )
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        refused.json()["error"]["fields"]["password"],
        json!(["e2e_required"])
    );
    let id = id_of(&h.create_ok(&alice, &json!({"visibility": "private"})).await);
    let owner = h
        .public(Method::GET, &format!("/raw/{id}"), IP, Some(&key), None)
        .await;
    assert_eq!(owner.status, StatusCode::OK);
    assert_eq!(header(&owner, "cache-control"), "no-store, private");
    let stranger = h
        .public(Method::GET, &format!("/raw/{id}"), OTHER_IP, None, None)
        .await;
    assert_eq!(stranger.code(), "not_found");
    let open = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            IP,
            Some(&key),
            Some(&paste_body(&json!({}))),
        )
        .await;
    let open = id_of(&open.json());
    let reply = h
        .public(Method::GET, &format!("/raw/{open}"), IP, Some(&key), None)
        .await;
    assert_eq!(header(&reply, "cache-control"), "public, max-age=60");
}

#[sqlx::test(migrations = false)]
async fn oversized_json_structures_are_refused(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut body = b"{\"title\":[".to_vec();
    for _ in 0..2_000_000 {
        body.extend_from_slice(b"0,");
    }
    body.extend_from_slice(b"0]}");
    let reply = Harness::send(
        &h.public,
        public_request(Method::POST, "/api/v1/pastes", IP, body),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_json");
    let moderator = Actor::user("mod_ayse", "moderator");
    let deep = format!("{{\"reason\":{}{}}}", "[".repeat(64), "]".repeat(64));
    let reply = h
        .signed(&Signing::new(
            Method::POST,
            "/internal/v1/mod/pastes/AAAAAAAAAAAA/hide",
            &moderator,
            deep.into_bytes(),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_json");
    let long_key = format!("{{\"{}\":1}}", "k".repeat(65));
    let reply = h
        .signed(&Signing::new(
            Method::POST,
            "/internal/v1/reports",
            &Actor::anon(),
            long_key.into_bytes(),
        ))
        .await;
    assert_eq!(reply.code(), "invalid_json");
}

#[sqlx::test(migrations = false)]
async fn unknown_member_names_are_not_reflected(pool: PgPool) {
    let h = Harness::new(pool).await;
    let reply = h
        .create(
            &Actor::anon(),
            &json!({"<img src=x onerror=alert(1)>": true, "extra": 1}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let fields = &reply.json()["error"]["fields"];
    assert_eq!(fields["unknown"], json!(["invalid"]));
    assert_eq!(fields["extra"], json!(["invalid"]));
    assert!(!reply.text().contains("<img"), "{}", reply.text());
}

#[sqlx::test(migrations = false)]
async fn many_line_pastes_are_shown_within_the_page_bounds(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let content = "x\n".repeat(30_000);
    let id = id_of(
        &h.create_ok(&alice, &json!({"content": content, "syntax": "python"}))
            .await,
    );
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.text());
    let body = view.json();
    let document = crate::common::document_of(&body["content"]);
    assert_eq!(document["truncated"], true);
    assert_eq!(document["shown"]["lines"], 10_000);
    assert_eq!(document["stats"]["lines"], 30_000);
    let lines = crate::common::shown_lines(&body["content"]);
    assert_eq!(lines.len(), 10_000);
    assert!(lines.iter().all(|line| line == "x"));
}

#[sqlx::test(migrations = false)]
async fn large_responses_held_by_one_client_are_bounded(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let size = 2 * 1024 * 1024;
    let id = id_of(
        &h.create_ok(
            &alice,
            &json!({"content": "y".repeat(size), "syntax": "text"}),
        )
        .await,
    );
    let target = format!("/raw/{id}");
    let per_client = SUBJECT_UNITS / ResponseBudget::units_for(u64::try_from(size).unwrap());
    let mut held = Vec::new();
    for _ in 0..per_client {
        let response = unread(&h, &target, IP).await;
        assert_eq!(response.status(), StatusCode::OK);
        held.push(response);
    }
    let refused = Harness::send(
        &h.public,
        public_request(Method::GET, &target, IP, Vec::new()),
    )
    .await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.code(), "overloaded");
    let other = Harness::send(
        &h.public,
        public_request(Method::GET, &target, OTHER_IP, Vec::new()),
    )
    .await;
    assert_eq!(other.status, StatusCode::OK);
    assert_eq!(other.bytes.len(), size);
    drop(held);
    assert_eq!(
        h.state.response_budget.available_units(),
        usize::try_from(TOTAL_UNITS).unwrap()
    );
    let again = Harness::send(
        &h.public,
        public_request(Method::GET, &target, IP, Vec::new()),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn titles_are_cleaned_before_normalisation(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"title": "e\u{200E}\u{0301} \u{061C}x\u{0007}"}),
        )
        .await;
    assert_eq!(created["paste"]["title"], "\u{00e9} x");
}
