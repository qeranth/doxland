use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, Signing, header, random_ip};

pub fn session_router(h: &Harness) -> Router {
    doxland_core::run::internal_router(&h.state)
}

pub async fn session(
    router: &Router,
    method: Method,
    target: &str,
    actor: &Actor,
    body: Option<&Value>,
    extra: &[(&'static str, &str)],
) -> Reply {
    let payload = body
        .map(|value| serde_json::to_vec(value).unwrap())
        .unwrap_or_default();
    let mut signing = Signing::new(method, target, actor, payload);
    signing.headers = extra
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect();
    let reply = Harness::send(router, signing.request()).await;
    crate::api_record::record(&signing.method, signing.target, &reply);
    reply
}

pub async fn public(
    h: &Harness,
    method: Method,
    target: &str,
    key: Option<&str>,
    body: Option<&Value>,
    extra: &[(&'static str, &str)],
) -> Reply {
    let mut builder = Request::builder()
        .method(method.clone())
        .uri(target)
        .header("x-forwarded-for", random_ip());
    if let Some(key) = key {
        builder = builder.header("authorization", format!("Bearer {key}"));
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let payload = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(value).unwrap()
        }
        None => Vec::new(),
    };
    let mut request = builder.body(Body::from(payload)).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    let reply = Harness::send(&h.public, request).await;
    crate::api_record::record(&method, target, &reply);
    reply
}

pub async fn api_key(h: &Harness, actor: &Actor) -> String {
    let reply = h
        .post(
            "/internal/v1/account/api-keys",
            actor,
            &json!({"name": "api tests"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()["key"].as_str().unwrap().to_owned()
}

pub async fn directory(h: &Harness, actor: &Actor) {
    let reply = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({
                "user_id": actor.id(),
                "username": actor.name,
                "state": "active",
                "joined_at": "2026-01-01T00:00:00Z",
                "version": 1,
                "role": actor.claim.rsplit(':').next().unwrap(),
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

fn assert_v1_headers(reply: &Reply) {
    let id = header(reply, "x-request-id");
    assert!((8..=64).contains(&id.len()), "{id}");
    assert!(
        !header(reply, "ratelimit-policy").is_empty(),
        "{:?}",
        reply.headers
    );
    assert!(!header(reply, "ratelimit").is_empty());
    if reply.status.is_client_error() || reply.status.is_server_error() {
        assert_eq!(reply.json()["error"]["request_id"], id.as_str());
    }
}

#[sqlx::test(migrations = false)]
async fn every_answer_carries_the_request_id_and_rate_headers(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ok = public(&h, Method::GET, "/api/v1/health", None, None, &[]).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    assert_v1_headers(&ok);
    assert_eq!(
        header(&ok, "vary"),
        "accept-encoding, authorization, cookie"
    );
    let missing = public(
        &h,
        Method::GET,
        "/api/v1/pastes/AAAAAAAAAAAA",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_v1_headers(&missing);
    let unknown = public(&h, Method::GET, "/api/v1/nothing-here", None, None, &[]).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(
        unknown.json()["error"]["request_id"],
        header(&unknown, "x-request-id").as_str()
    );
    let bad_param = public(
        &h,
        Method::GET,
        "/api/v1/pastes/short/comments",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(bad_param.status, StatusCode::NOT_FOUND);
    let body_on_get = public(
        &h,
        Method::GET,
        "/api/v1/health",
        None,
        Some(&json!({"x": 1})),
        &[],
    )
    .await;
    assert_eq!(body_on_get.status, StatusCode::BAD_REQUEST);
    let extra_query = public(&h, Method::GET, "/api/v1/health?x=1", None, None, &[]).await;
    assert_eq!(extra_query.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn principals_are_refused_with_their_own_codes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("keyholder", "user");
    directory(&h, &owner).await;
    let key = api_key(&h, &owner).await;
    let anonymous = public(&h, Method::GET, "/api/v1/me/notifications", None, None, &[]).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.code(), "unauthorized");
    let keyed = public(
        &h,
        Method::GET,
        "/api/v1/me/notifications",
        Some(&key),
        None,
        &[],
    )
    .await;
    assert_eq!(keyed.status, StatusCode::FORBIDDEN);
    assert_eq!(keyed.code(), "session_required");
    assert_v1_headers(&keyed);
    let me = public(&h, Method::GET, "/api/v1/me", Some(&key), None, &[]).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text());
    let router = session_router(&h);
    let user = session(
        &router,
        Method::GET,
        "/internal/v1/api/me/notifications",
        &owner,
        None,
        &[],
    )
    .await;
    assert_eq!(user.status, StatusCode::OK, "{}", user.text());
    assert_v1_headers(&user);
    let staff = session(
        &router,
        Method::GET,
        "/internal/v1/api/staff/crews",
        &owner,
        None,
        &[],
    )
    .await;
    assert_eq!(staff.status, StatusCode::FORBIDDEN);
    let moderator = Actor::user("modder", "moderator");
    let allowed = session(
        &router,
        Method::GET,
        "/internal/v1/api/staff/crews",
        &moderator,
        None,
        &[],
    )
    .await;
    assert_eq!(allowed.status, StatusCode::OK, "{}", allowed.text());
    let conflict = session(
        &router,
        Method::GET,
        "/internal/v1/api/me/notifications",
        &owner,
        None,
        &[("authorization", "Bearer doxland_x")],
    )
    .await;
    assert_eq!(conflict.status, StatusCode::BAD_REQUEST);
    assert_eq!(conflict.code(), "credentials_conflict");
}

#[sqlx::test(migrations = false)]
async fn session_calls_need_a_valid_signature_and_a_fresh_nonce(pool: PgPool) {
    let h = Harness::new(pool).await;
    let router = session_router(&h);
    let actor = Actor::user("signer_01", "user");
    let signing = Signing::new(
        Method::GET,
        "/internal/v1/api/me/notifications",
        &actor,
        Vec::new(),
    );
    let first = Harness::send(&router, signing.request()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    let replayed = Harness::send(&router, signing.request()).await;
    assert_eq!(replayed.status, StatusCode::UNAUTHORIZED);
    let mut request = Signing::new(
        Method::GET,
        "/internal/v1/api/me/notifications",
        &actor,
        Vec::new(),
    )
    .request();
    *request.uri_mut() = "/internal/v1/api/me/blocks".parse().unwrap();
    let moved = Harness::send(&router, request).await;
    assert_eq!(moved.status, StatusCode::UNAUTHORIZED);
    let scanner = Actor::scanner();
    let service = Signing::new(Method::GET, "/internal/v1/api/health", &scanner, Vec::new());
    assert_eq!(
        Harness::send(&router, service.request()).await.status,
        StatusCode::UNAUTHORIZED
    );
}

async fn public_paste(h: &Harness, owner: &Actor) -> String {
    let created = h
        .create_ok(owner, &json!({"title": "api", "content": "hello api\n"}))
        .await;
    created["paste"]["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn comment_lists_page_with_bound_cursors_and_tags(pool: PgPool) {
    let h = Harness::new(pool).await;
    let router = session_router(&h);
    let owner = Actor::user("paste_owner", "user");
    let reader = Actor::user("comment_r", "user");
    directory(&h, &owner).await;
    directory(&h, &reader).await;
    let id = public_paste(&h, &owner).await;
    for n in 0..3 {
        let added = session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/pastes/{id}/comments"),
            &reader,
            Some(&json!({"body": format!("comment {n}"), "parent_id": null})),
            &[],
        )
        .await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    }
    let first = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{id}/comments?limit=2"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    let body = first.json();
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    let next = body["next"].as_str().unwrap().to_owned();
    let link = header(&first, "link");
    assert!(
        link.contains(&format!(
            "/api/v1/pastes/{id}/comments?after={next}&limit=2"
        )),
        "{link}"
    );
    let tag = header(&first, "etag");
    assert!(tag.starts_with("W/\""), "{tag}");
    assert_eq!(header(&first, "cache-control"), "no-cache");
    let unchanged = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{id}/comments?limit=2"),
        None,
        None,
        &[("if-none-match", tag.as_str())],
    )
    .await;
    assert_eq!(unchanged.status, StatusCode::NOT_MODIFIED);
    assert!(unchanged.bytes.is_empty());
    let second = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{id}/comments?limit=2&after={next}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text());
    assert_eq!(second.json()["items"].as_array().unwrap().len(), 1);
    assert!(second.json()["next"].is_null());
    assert!(second.headers.get("etag").is_none());
    let mut tampered = next.clone();
    tampered.replace_range(4..5, if &next[4..5] == "A" { "B" } else { "A" });
    let refused = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{id}/comments?after={tampered}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.code(), "invalid_cursor");
    let other_viewer = session(
        &router,
        Method::GET,
        &format!("/internal/v1/api/pastes/{id}/comments?after={next}"),
        &reader,
        None,
        &[],
    )
    .await;
    assert_eq!(other_viewer.code(), "invalid_cursor");
    let other_operation = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes?after={next}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(other_operation.code(), "invalid_cursor");
    let elsewhere = public_paste(&h, &owner).await;
    let other_resource = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{elsewhere}/comments?after={next}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(other_resource.status, StatusCode::BAD_REQUEST);
    assert_eq!(other_resource.code(), "invalid_cursor");
}

#[sqlx::test(migrations = false)]
async fn creates_replay_by_idempotency_key_and_refuse_a_changed_body(pool: PgPool) {
    let h = Harness::new(pool).await;
    let router = session_router(&h);
    let owner = Actor::user("idem_owner", "user");
    directory(&h, &owner).await;
    let id = public_paste(&h, &owner).await;
    let target = format!("/internal/v1/api/pastes/{id}/comments");
    let key = [("idempotency-key", "client-key-0000001")];
    let body = json!({"body": "only once", "parent_id": null});
    let first = session(&router, Method::POST, &target, &owner, Some(&body), &key).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert!(first.headers.get("idempotency-replayed").is_none());
    let again = session(&router, Method::POST, &target, &owner, Some(&body), &key).await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.text());
    assert_eq!(header(&again, "idempotency-replayed"), "true");
    assert_eq!(again.json(), first.json());
    let changed = session(
        &router,
        Method::POST,
        &target,
        &owner,
        Some(&json!({"body": "something else", "parent_id": null})),
        &key,
    )
    .await;
    assert_eq!(changed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(changed.code(), "idempotency_key_mismatch");
    let list = public(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{id}/comments"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 1);
    let invalid = session(
        &router,
        Method::POST,
        &target,
        &owner,
        Some(&body),
        &[("idempotency-key", "short")],
    )
    .await;
    assert_eq!(invalid.code(), "invalid_idempotency_key");
}

#[sqlx::test(migrations = false)]
async fn usernames_resolve_for_follow_and_block(pool: PgPool) {
    let h = Harness::new(pool).await;
    let router = session_router(&h);
    let alice = Actor::user("alice_api", "user");
    let bob = Actor::user("bob_api", "user");
    directory(&h, &alice).await;
    directory(&h, &bob).await;
    let follow = session(
        &router,
        Method::PUT,
        "/internal/v1/api/users/bob_api/follow",
        &alice,
        None,
        &[],
    )
    .await;
    assert_eq!(follow.status, StatusCode::OK, "{}", follow.text());
    assert_eq!(follow.json()["following"], true);
    let followers = session(
        &router,
        Method::GET,
        "/internal/v1/api/users/bob_api/followers",
        &bob,
        None,
        &[],
    )
    .await;
    assert_eq!(followers.status, StatusCode::OK, "{}", followers.text());
    let unfollow = session(
        &router,
        Method::DELETE,
        "/internal/v1/api/users/bob_api/follow",
        &alice,
        None,
        &[],
    )
    .await;
    assert_eq!(unfollow.status, StatusCode::OK, "{}", unfollow.text());
    assert_eq!(unfollow.json()["following"], false);
    let nobody = session(
        &router,
        Method::PUT,
        "/internal/v1/api/users/nobody_here/follow",
        &alice,
        None,
        &[],
    )
    .await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND);
    let body_refused = session(
        &router,
        Method::PUT,
        "/internal/v1/api/users/bob_api/follow",
        &alice,
        Some(&json!({"on": false})),
        &[],
    )
    .await;
    assert_eq!(body_refused.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn collection_updates_need_the_current_tag(pool: PgPool) {
    let h = Harness::new(pool).await;
    let router = session_router(&h);
    let owner = Actor::user("collector", "user");
    directory(&h, &owner).await;
    let created = session(
        &router,
        Method::POST,
        "/internal/v1/api/collections",
        &owner,
        Some(&json!({"title": "reading", "description": "", "visibility": "public"})),
        &[],
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let id = created.json()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = session(
        &router,
        Method::GET,
        &format!("/internal/v1/api/collections/{id}"),
        &owner,
        None,
        &[],
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    let tag = header(&read, "etag");
    assert_eq!(header(&read, "cache-control"), "private, no-cache");
    let update = json!({"title": "reading list"});
    let target = format!("/internal/v1/api/collections/{id}");
    let missing = session(&router, Method::PATCH, &target, &owner, Some(&update), &[]).await;
    assert_eq!(
        missing.status,
        StatusCode::PRECONDITION_REQUIRED,
        "{}",
        missing.text()
    );
    let stale = session(
        &router,
        Method::PATCH,
        &target,
        &owner,
        Some(&update),
        &[("if-match", "\"AAAAAAAAAAAAAAAAAAAAAA\"")],
    )
    .await;
    assert_eq!(
        stale.status,
        StatusCode::PRECONDITION_FAILED,
        "{}",
        stale.text()
    );
    let fresh = session(
        &router,
        Method::PATCH,
        &target,
        &owner,
        Some(&update),
        &[("if-match", tag.as_str())],
    )
    .await;
    assert_eq!(fresh.status, StatusCode::OK, "{}", fresh.text());
    let again = session(
        &router,
        Method::PATCH,
        &target,
        &owner,
        Some(&update),
        &[("if-match", tag.as_str())],
    )
    .await;
    assert_eq!(again.status, StatusCode::PRECONDITION_FAILED);
}

#[sqlx::test(migrations = false)]
async fn message_routes_follow_the_switch(pool: PgPool) {
    let h = Harness::messages_off(pool).await;
    let router = session_router(&h);
    let actor = Actor::user("quiet_one", "user");
    let refused = session(
        &router,
        Method::GET,
        "/internal/v1/api/dm/unread",
        &actor,
        None,
        &[],
    )
    .await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.code(), "messages_off");
}

#[sqlx::test(migrations = false)]
async fn a_spent_key_creation_budget_never_blocks_revocation(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("key_revoker", "user");
    directory(&h, &owner).await;
    let router = session_router(&h);
    let mut made = Vec::new();
    let mut refused = None;
    for n in 0..12 {
        let reply = session(
            &router,
            Method::POST,
            "/internal/v1/api/me/api-keys",
            &owner,
            Some(&json!({"name": format!("key {n}")})),
            &[],
        )
        .await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(reply);
            break;
        }
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
        made.push(reply.json()["api_key"]["id"].as_str().unwrap().to_owned());
    }
    assert!(refused.is_some(), "the creation budget was never spent");
    assert!(!made.is_empty());
    for id in made {
        let revoked = session(
            &router,
            Method::DELETE,
            &format!("/internal/v1/api/me/api-keys/{id}"),
            &owner,
            None,
            &[],
        )
        .await;
        assert_eq!(revoked.status, StatusCode::NO_CONTENT, "{}", revoked.text());
    }
}
