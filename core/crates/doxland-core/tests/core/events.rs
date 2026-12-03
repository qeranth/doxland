use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::response::Response;
use doxland_core::crypto::b64url;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::api_v1::{directory, session, session_router};
use crate::common::{Actor, Harness, Signing, random_ip};

const WAIT: Duration = Duration::from_secs(5);

struct Stream {
    body: Body,
    pending: String,
}

impl Stream {
    async fn next(&mut self) -> Option<(Option<String>, String, Value)> {
        loop {
            if let Some(end) = self.pending.find("\n\n") {
                let block: String = self.pending.drain(..end + 2).collect();
                if block.starts_with(':') {
                    continue;
                }
                let mut id = None;
                let mut name = String::new();
                let mut data = Value::Null;
                for line in block.lines() {
                    if let Some(rest) = line.strip_prefix("id: ") {
                        id = Some(rest.to_owned());
                    } else if let Some(rest) = line.strip_prefix("event: ") {
                        rest.clone_into(&mut name);
                    } else if let Some(rest) = line.strip_prefix("data: ") {
                        data = serde_json::from_str(rest).unwrap();
                    }
                }
                return Some((id, name, data));
            }
            let frame = tokio::time::timeout(WAIT, self.body.frame())
                .await
                .ok()??
                .ok()?;
            if let Ok(data) = frame.into_data() {
                self.pending.push_str(std::str::from_utf8(&data).unwrap());
            }
        }
    }

    async fn until(&mut self, wanted: &str) -> (Option<String>, Value) {
        loop {
            let (id, name, data) = self.next().await.unwrap_or_else(|| panic!("no {wanted}"));
            if name == wanted {
                return (id, data);
            }
        }
    }
}

async fn mint(
    h: &Harness,
    actor: &Actor,
    topics: &[String],
    tag: Option<&str>,
) -> crate::common::Reply {
    let router = session_router(h);
    let body = json!({"topics": topics, "session_tag": tag});
    let signing = Signing::new(
        Method::POST,
        "/internal/v1/events/tokens",
        actor,
        serde_json::to_vec(&body).unwrap(),
    );
    Harness::send(&router, signing.request()).await
}

async fn open(h: &Harness, token: &str, last: Option<&str>) -> Response {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/events")
        .header("x-forwarded-for", random_ip())
        .header("authorization", format!("Bearer {token}"));
    if let Some(last) = last {
        builder = builder.header("last-event-id", last);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    h.public.clone().oneshot(request).await.unwrap()
}

fn listen(h: &Harness) -> tokio::sync::watch::Sender<bool> {
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    doxland_core::api::events::listen::spawn(h.state.clone(), h.pool.clone(), shutdown);
    stop
}

#[sqlx::test(migrations = false)]
async fn tokens_cover_only_topics_the_caller_may_read(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("topic_owner", "user");
    let other = Actor::user("topic_other", "user");
    directory(&h, &owner).await;
    directory(&h, &other).await;
    let private = h
        .create_ok(
            &owner,
            &json!({"visibility": "private", "content": "mine\n"}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let minted = mint(
        &h,
        &owner,
        &["me".to_owned(), format!("paste:{private}")],
        None,
    )
    .await;
    assert_eq!(minted.status, StatusCode::CREATED, "{}", minted.text());
    let body = minted.json();
    assert!(body["token"].as_str().unwrap().starts_with("dxe_"));
    assert_eq!(body["token"].as_str().unwrap().len(), 47);
    assert_eq!(
        minted.headers["cache-control"],
        "no-store, no-transform, private"
    );
    let refused = mint(&h, &other, &[format!("paste:{private}")], None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "topic_forbidden");
    let anonymous = mint(&h, &Actor::anon(), &["me".to_owned()], None).await;
    assert_eq!(anonymous.code(), "topic_forbidden");
    let staff = mint(&h, &owner, &["staff".to_owned()], None).await;
    assert_eq!(staff.code(), "topic_forbidden");
    let device = mint(
        &h,
        &owner,
        &["device:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b".to_owned()],
        None,
    )
    .await;
    assert_eq!(device.code(), "topic_forbidden");
    let bad = mint(&h, &owner, &["group:x".to_owned()], None).await;
    assert_eq!(bad.code(), "validation_failed");
    let live = mint(&h, &Actor::anon(), &["live".to_owned()], None).await;
    assert_eq!(live.status, StatusCode::CREATED, "{}", live.text());
}

#[sqlx::test(migrations = false)]
async fn streams_deliver_committed_changes_and_resume(pool: PgPool) {
    let h = Harness::new(pool).await;
    let _listener = listen(&h);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let owner = Actor::user("stream_owner", "user");
    let reader = Actor::user("stream_read", "user");
    directory(&h, &owner).await;
    directory(&h, &reader).await;
    let id = h
        .create_ok(&owner, &json!({"title": "live", "content": "watch me\n"}))
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let minted = mint(&h, &owner, &["me".to_owned(), format!("paste:{id}")], None).await;
    let token = minted.json()["token"].as_str().unwrap().to_owned();
    let response = open(&h, &token, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    crate::api_record::record(
        &Method::GET,
        "/api/v1/events",
        &crate::common::Reply {
            status: response.status(),
            headers: response.headers().clone(),
            bytes: Vec::new(),
        },
    );
    assert_eq!(
        response.headers()["content-type"],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(
        response.headers()["cache-control"],
        "no-store, no-transform"
    );
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    assert!(response.headers().get("x-request-id").is_some());
    let mut stream = Stream {
        body: response.into_body(),
        pending: String::new(),
    };
    let (_, ready) = stream.until("ready").await;
    assert_eq!(ready["resumed"], false);
    let router = session_router(&h);
    let added = session(
        &router,
        Method::POST,
        &format!("/internal/v1/api/pastes/{id}/comments"),
        &reader,
        Some(&json!({"body": "first", "parent_id": null})),
        &[],
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    let comment = added.json()["comment"]["id"].as_str().unwrap().to_owned();
    let (event_id, data) = stream.until("paste.comment").await;
    assert_eq!(data, json!({"paste_id": id, "comment_id": comment}));
    let event_id = event_id.unwrap();
    let (_, note) = stream.until("notification").await;
    assert!(note["kind"].is_string());
    let (_, counts) = stream.until("inbox.count").await;
    assert!(counts["notifications"].as_i64().unwrap() >= 1);
    let second = session(
        &router,
        Method::POST,
        &format!("/internal/v1/api/pastes/{id}/comments"),
        &reader,
        Some(&json!({"body": "second", "parent_id": null})),
        &[],
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);
    stream.until("paste.comment").await;
    let resumed = open(&h, &token, Some(&event_id)).await;
    let mut again = Stream {
        body: resumed.into_body(),
        pending: String::new(),
    };
    let (_, ready) = again.until("ready").await;
    assert_eq!(ready["resumed"], true);
    let (_, replayed) = again.until("paste.comment").await;
    assert_ne!(replayed["comment_id"], comment);
    let third = open(&h, &token, Some("not-an-id")).await;
    assert_eq!(third.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrations = false)]
async fn unknown_resume_points_reset_and_revocation_closes_the_stream(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("revoked_one", "user");
    directory(&h, &owner).await;
    let tag = b64url(&[9u8; 32]);
    let minted = mint(
        &h,
        &owner,
        &["me".to_owned(), "live".to_owned()],
        Some(&tag),
    )
    .await;
    assert_eq!(minted.status, StatusCode::CREATED, "{}", minted.text());
    let token = minted.json()["token"].as_str().unwrap().to_owned();
    let response = open(&h, &token, Some("AAAAAAAAAAAAAAAA")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = Stream {
        body: response.into_body(),
        pending: String::new(),
    };
    let (_, ready) = stream.until("ready").await;
    assert_eq!(ready["resumed"], false);
    let (_, reset) = stream.until("reset").await;
    assert_eq!(reset["topics"], json!(["me", "live"]));
    let router = session_router(&h);
    let revoke_body = serde_json::to_vec(&json!({"session_tag": tag})).unwrap();
    for refused in [
        owner.clone(),
        Actor::anon(),
        Actor::service("web-1", "service:directory"),
        Actor::service("scanner-1", "service:sessions"),
    ] {
        let attempt = Signing::new(
            Method::POST,
            "/internal/v1/events/revoke",
            &refused,
            revoke_body.clone(),
        );
        let answer = Harness::send(&router, attempt.request()).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{}", answer.text());
    }
    let sessions = Actor::service("web-1", "service:sessions");
    let revoke = Signing::new(
        Method::POST,
        "/internal/v1/events/revoke",
        &sessions,
        revoke_body,
    );
    let revoked = Harness::send(&router, revoke.request()).await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT, "{}", revoked.text());
    let replayed = Harness::send(&router, revoke.request()).await;
    assert_eq!(replayed.status, StatusCode::UNAUTHORIZED);
    let (_, closed) = stream.until("topic_closed").await;
    assert_eq!(closed["reason"], "session");
    let reopened = open(&h, &token, None).await;
    assert_eq!(reopened.status(), StatusCode::UNAUTHORIZED);
    let headers = reopened.headers().clone();
    let bytes = reopened
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    crate::api_record::record(
        &Method::GET,
        "/api/v1/events",
        &crate::common::Reply {
            status: StatusCode::UNAUTHORIZED,
            headers,
            bytes,
        },
    );
    let forged = open(&h, &format!("dxe_{}", b64url(&[1u8; 32])), None).await;
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);
    let key_shaped = open(&h, "doxland_abc", None).await;
    assert_eq!(key_shaped.status(), StatusCode::UNAUTHORIZED);
}
