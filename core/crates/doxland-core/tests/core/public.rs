use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, BASE_URL, Harness, header, paste_body};

const IP: &str = "198.51.100.40";

async fn api_key(h: &Harness, actor: &Actor) -> String {
    let reply = h
        .post(
            "/internal/v1/account/api-keys",
            actor,
            &json!({"name": "cli"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    let body = reply.json();
    assert_eq!(
        body["api_key"]["prefix"],
        body["key"].as_str().unwrap()[..12]
    );
    body["key"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn anonymous_create_read_and_delete(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            IP,
            None,
            Some(&paste_body(&json!({"syntax": "text"}))),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert_eq!(
        header(&created, "ratelimit-policy"),
        "\"paste_create_nopow\";q=4;w=3600"
    );
    assert_eq!(
        header(&created, "ratelimit"),
        "\"paste_create_nopow\";r=1;t=900"
    );
    let body = created.json();
    let paste = &body["paste"];
    let id = paste["id"].as_str().unwrap().to_owned();
    for hidden in [
        "owner_id",
        "status",
        "tombstone_reason",
        "pinned",
        "status_changed_at",
        "blob_hash",
    ] {
        assert!(paste.get(hidden).is_none(), "{hidden}");
    }
    assert_eq!(paste["author"], Value::Null);
    assert_eq!(paste["url"], format!("{BASE_URL}/p/{id}"));
    assert_eq!(paste["raw_url"], format!("{BASE_URL}/raw/{id}"));
    let read = h
        .public(Method::GET, &format!("/api/v1/pastes/{id}"), IP, None, None)
        .await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json()["content"], "print(1)\n");
    assert_eq!(
        header(&read, "ratelimit-policy"),
        "\"paste_read\";q=600;w=60"
    );
    let token = body["delete_token"].as_str().unwrap().to_owned();
    let mut request = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/v1/pastes/{id}"))
        .header("x-forwarded-for", IP)
        .header("x-delete-token", format!("dlt_{}", "B".repeat(43)))
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>("127.0.0.1:1".parse().unwrap()));
    assert_eq!(
        Harness::send(&h.public, request).await.code(),
        "delete_token_invalid"
    );
    let mut request = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/v1/pastes/{id}"))
        .header("x-forwarded-for", IP)
        .header("x-delete-token", token)
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>("127.0.0.1:1".parse().unwrap()));
    assert_eq!(
        Harness::send(&h.public, request).await.status,
        StatusCode::NO_CONTENT
    );
    let gone = h
        .public(Method::GET, &format!("/raw/{id}"), IP, None, None)
        .await;
    assert_eq!(gone.status, StatusCode::GONE);
}

#[sqlx::test(migrations = false)]
async fn raw_responses_carry_exactly_the_spec_headers(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let content = "<html><script>alert(1)</script>\r\n\u{00e9}\n";
    let public = h.create_ok(&alice, &json!({"content": content})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = h
        .public(Method::GET, &format!("/raw/{public}"), IP, None, None)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.bytes, content.as_bytes());
    let expected = [
        ("content-type", "text/plain; charset=utf-8".to_owned()),
        (
            "content-security-policy",
            "sandbox; default-src 'none'; frame-ancestors 'none'".to_owned(),
        ),
        ("x-content-type-options", "nosniff".to_owned()),
        (
            "content-disposition",
            format!("inline; filename=\"{public}.txt\""),
        ),
        ("cache-control", "public, max-age=60".to_owned()),
        ("referrer-policy", "no-referrer".to_owned()),
        ("cross-origin-resource-policy", "same-origin".to_owned()),
        ("vary", "accept-encoding".to_owned()),
        ("accept-ranges", "bytes".to_owned()),
    ];
    for (name, value) in &expected {
        assert_eq!(&header(&reply, name), value, "{name}");
    }
    let mut names: Vec<&str> = reply.headers.keys().map(http::HeaderName::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "accept-ranges",
            "cache-control",
            "content-disposition",
            "content-length",
            "content-security-policy",
            "content-type",
            "cross-origin-resource-policy",
            "etag",
            "last-modified",
            "ratelimit",
            "ratelimit-policy",
            "referrer-policy",
            "vary",
            "x-content-type-options",
            "x-request-id"
        ]
    );
    let unlisted = h
        .create_ok(&alice, &json!({"visibility": "unlisted"}))
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = h
        .public(Method::GET, &format!("/raw/{unlisted}"), IP, None, None)
        .await;
    assert_eq!(header(&reply, "cache-control"), "private, max-age=60");
    assert!(!header(&reply, "etag").is_empty());
    let mut request = Request::builder()
        .uri(format!("/raw/{public}"))
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>("127.0.0.1:2".parse().unwrap()));
    let reply = Harness::send(&h.public, request).await;
    assert!(reply.headers.get("content-encoding").is_none());
    assert_eq!(header(&reply, "vary"), "accept-encoding");
    let private = h.create_ok(&alice, &json!({"visibility": "private"})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = h
        .public(Method::GET, &format!("/raw/{private}"), IP, None, None)
        .await;
    assert_eq!(reply.code(), "not_found");
    assert_eq!(header(&reply, "content-type"), "application/json");
}

#[sqlx::test(migrations = false)]
async fn api_keys_act_as_their_owner(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "moderator");
    let key = api_key(&h, &alice).await;
    let private = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            IP,
            Some(&key),
            Some(&paste_body(&json!({"visibility": "private"}))),
        )
        .await;
    assert_eq!(private.status, StatusCode::CREATED, "{}", private.text());
    assert_eq!(private.json()["delete_token"], Value::Null);
    assert_eq!(private.json()["paste"]["author"], "alice_01");
    assert_eq!(
        header(&private, "ratelimit-policy"),
        "\"paste_create\";q=600;w=3600"
    );
    let id = private.json()["paste"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        h.public(Method::GET, &format!("/raw/{id}"), IP, None, None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.public(Method::GET, &format!("/raw/{id}"), IP, Some(&key), None)
            .await
            .status,
        StatusCode::OK
    );
    let mine = h
        .public(Method::GET, "/api/v1/me/pastes", IP, Some(&key), None)
        .await;
    assert_eq!(mine.json()["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        h.public(Method::GET, "/api/v1/me/pastes", IP, None, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let moderator = Actor::user("mod_ayse", "moderator");
    let hide = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/hide"),
            &moderator,
            &json!({"reason": "check"}),
        )
        .await;
    assert_eq!(hide.status, StatusCode::OK);
    assert_eq!(
        h.public(Method::GET, &format!("/raw/{id}"), IP, Some(&key), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    for bad in [
        "doxland_short",
        "Bearer",
        &format!("{key}x"),
        &format!("doxland_{}", "z".repeat(32)),
    ] {
        let reply = h
            .public(Method::GET, "/api/v1/health", IP, Some(bad), None)
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{bad}");
        assert_eq!(reply.code(), "unauthorized");
    }
    let keys = h
        .get(
            "/internal/v1/account/api-keys",
            &Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user"),
        )
        .await;
    let key_id = keys.json()["items"][0]["id"].as_str().unwrap().to_owned();
    let owner = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    let revoked = h
        .post(
            &format!("/internal/v1/account/api-keys/{key_id}/revoke"),
            &owner,
            &json!({}),
        )
        .await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.public(Method::GET, "/api/v1/me/pastes", IP, Some(&key), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = false)]
async fn forwarded_for_is_only_trusted_from_the_edge(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            "203.0.113.200",
            None,
            Some(&paste_body(&json!({}))),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/pastes")
        .header("x-forwarded-for", "203.0.113.200")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&paste_body(&json!({}))).unwrap(),
        ))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "192.0.2.10:5555".parse().unwrap(),
    ));
    let reply = Harness::send(&h.public, request).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(
        header(&reply, "ratelimit"),
        "\"paste_create_nopow\";r=1;t=900"
    );
    let mut request = Request::builder()
        .uri("/api/v1/health")
        .header("x-forwarded-for", "203.0.113.1, 203.0.113.2")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>("127.0.0.1:5555".parse().unwrap()));
    assert_eq!(
        Harness::send(&h.public, request).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[sqlx::test(migrations = false)]
async fn meta_endpoints_and_errors(pool: PgPool) {
    let h = Harness::new(pool).await;
    let health = h
        .public(Method::GET, "/api/v1/health", IP, None, None)
        .await;
    assert_eq!(health.json(), json!({"status": "ok"}));
    let languages = h
        .public(Method::GET, "/api/v1/languages", IP, None, None)
        .await;
    assert_eq!(languages.json()["languages"].as_array().unwrap().len(), 39);
    let openapi = h
        .public(Method::GET, "/api/v1/openapi.yaml", IP, None, None)
        .await;
    assert_eq!(header(&openapi, "content-type"), "application/yaml");
    assert_eq!(openapi.text(), doxland_core::http::public::OPENAPI_DOCUMENT);
    let missing = h.public(Method::GET, "/api/v1/nope", IP, None, None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.code(), "not_found");
    let method = h
        .public(Method::PUT, "/api/v1/pastes", IP, None, None)
        .await;
    assert_eq!(method.status, StatusCode::METHOD_NOT_ALLOWED);
    let mut request = Request::builder()
        .uri("/api/v1/languages")
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo::<SocketAddr>("127.0.0.1:3".parse().unwrap()));
    let compressed = Harness::send(&h.public, request).await;
    assert_eq!(header(&compressed, "content-encoding"), "gzip");
    let too_big = h
        .public(
            Method::POST,
            "/api/v1/pastes/AAAAAAAAAAAA/consume",
            IP,
            None,
            Some(&json!({"grant": "x".repeat(70_000)})),
        )
        .await;
    assert_eq!(too_big.status, StatusCode::PAYLOAD_TOO_LARGE);
    let invalid = h
        .public(Method::GET, "/api/v1/pastes?limit=0", IP, None, None)
        .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    let query_on_get = h
        .public(Method::GET, "/api/v1/health?x=1", IP, None, None)
        .await;
    assert_eq!(query_on_get.status, StatusCode::BAD_REQUEST);
}
