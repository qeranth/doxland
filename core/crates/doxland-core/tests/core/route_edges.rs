use axum::body::Body;
use doxland_core::http::{Listener, Trust, ops};
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, header};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

fn cards() -> Actor {
    Actor::service("cards-1", "service:cards")
}

#[sqlx::test(migrations = false)]
async fn blocklist_entries_are_removed_once_by_an_admin_with_a_reason(pool: PgPool) {
    let h = Harness::new(pool).await;
    let admin = Actor::user("root_edges", "admin");
    let moderator = Actor::user("mod_edges", "moderator");
    let id = id_of(
        &h.create_ok(
            &Actor::user("spam_edges", "user"),
            &json!({"content": "cheap watches\n"}),
        )
        .await,
    );
    let blocked = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/block"),
            &admin,
            &json!({"reason": "spam wave"}),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::CREATED, "{}", blocked.text());
    let entries: Vec<String> = h.get("/internal/v1/mod/blocklist", &admin).await.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(entries.len(), 2);
    let first = format!("/internal/v1/mod/blocklist/{}/delete", entries[0]);
    let refused = h
        .post(&first, &moderator, &json!({"reason": "mistake"}))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let blank = h.post(&first, &admin, &json!({"reason": " "})).await;
    assert_eq!(
        blank.json()["error"]["fields"]["reason"],
        json!(["required"])
    );
    for entry in &entries {
        let removed = h
            .post(
                &format!("/internal/v1/mod/blocklist/{entry}/delete"),
                &admin,
                &json!({"reason": "mistake"}),
            )
            .await;
        assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text());
    }
    let twice = h.post(&first, &admin, &json!({"reason": "again"})).await;
    assert_eq!(twice.status, StatusCode::NOT_FOUND);
    let malformed = h
        .post(
            "/internal/v1/mod/blocklist/not-a-uuid/delete",
            &admin,
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(malformed.status, StatusCode::NOT_FOUND);
    assert!(
        h.get("/internal/v1/mod/blocklist", &admin).await.json()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let reposted = h
        .create(
            &Actor::user("bob_edges", "user"),
            &json!({"content": "cheap watches\n"}),
        )
        .await;
    assert_eq!(reposted.status, StatusCode::CREATED, "{}", reposted.text());
}

#[sqlx::test(migrations = false)]
async fn a_hidden_comment_is_restored_once_and_shown_again(pool: PgPool) {
    let h = Harness::new(pool).await;
    let moderator = Actor::user("mod_restore", "moderator");
    let id = id_of(
        &h.create_ok(&Actor::user("alice_restore", "user"), &json!({}))
            .await,
    );
    let comment = h
        .post(
            &format!("/internal/v1/pastes/{id}/comments"),
            &Actor::user("bob_restore", "user"),
            &json!({"body": "fine after all"}),
        )
        .await;
    assert_eq!(comment.status, StatusCode::CREATED, "{}", comment.text());
    let comment_id = comment.json()["comment"]["id"].as_str().unwrap().to_owned();
    let base = format!("/internal/v1/mod/comments/{comment_id}");
    let restore_active = h
        .post(
            &format!("{base}/restore"),
            &moderator,
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(restore_active.code(), "invalid_transition");
    let hidden = h
        .post(
            &format!("{base}/hide"),
            &moderator,
            &json!({"reason": "review"}),
        )
        .await;
    assert_eq!(hidden.json()["comment"]["status"], "hidden");
    let by_user = h
        .post(
            &format!("{base}/restore"),
            &Actor::user("carol_restore", "user"),
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(by_user.status, StatusCode::FORBIDDEN);
    let restored = h
        .post(
            &format!("{base}/restore"),
            &moderator,
            &json!({"reason": "reviewed"}),
        )
        .await;
    assert_eq!(restored.status, StatusCode::OK, "{}", restored.text());
    assert_eq!(restored.json()["comment"]["status"], "visible");
    let listed = h
        .get(
            &format!("/internal/v1/pastes/{id}/comments"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(listed.json()["items"].as_array().unwrap().len(), 1);
    let unknown = h
        .post(
            &format!("/internal/v1/mod/comments/{}/restore", Uuid::now_v7()),
            &moderator,
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn a_hidden_collection_is_restored_once_and_visible_again(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("owner_restore", "user");
    let moderator = Actor::user("mod_collection", "moderator");
    let made = h
        .post(
            "/internal/v1/collections",
            &owner,
            &json!({"title": "list", "description": "", "visibility": "public"}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let id = made.json()["collection"]["id"].as_str().unwrap().to_owned();
    let restore = format!("/internal/v1/mod/collections/{id}/restore");
    let active = h.post(&restore, &moderator, &json!({"reason": "x"})).await;
    assert_eq!(active.code(), "invalid_transition");
    let hidden = h
        .post(
            &format!("/internal/v1/mod/collections/{id}/hide"),
            &moderator,
            &json!({"reason": "review"}),
        )
        .await;
    assert_eq!(hidden.json()["collection"]["status"], "hidden");
    assert_eq!(
        h.get(&format!("/internal/v1/collections/{id}"), &Actor::anon())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let by_owner = h.post(&restore, &owner, &json!({"reason": "mine"})).await;
    assert_eq!(by_owner.status, StatusCode::FORBIDDEN);
    let blank = h.post(&restore, &moderator, &json!({"reason": ""})).await;
    assert_eq!(
        blank.json()["error"]["fields"]["reason"],
        json!(["required"])
    );
    let restored = h
        .post(&restore, &moderator, &json!({"reason": "reviewed"}))
        .await;
    assert_eq!(restored.status, StatusCode::OK, "{}", restored.text());
    assert_eq!(restored.json()["collection"]["status"], "active");
    let seen = h
        .get(&format!("/internal/v1/collections/{id}"), &Actor::anon())
        .await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.text());
    let again = h.post(&restore, &moderator, &json!({"reason": "x"})).await;
    assert_eq!(again.code(), "invalid_transition");
}

#[sqlx::test(migrations = false)]
async fn peek_and_similar_answer_only_for_discoverable_pastes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::user("author_peek", "user");
    let reader = Actor::user("reader_peek", "user");
    let fresh = id_of(&h.create_ok(&author, &json!({"syntax": "text"})).await);
    let hidden = id_of(
        &h.create_ok(&author, &json!({"visibility": "unlisted"}))
            .await,
    );
    for id in [&fresh, &hidden] {
        let peek = h
            .get(&format!("/internal/v1/pastes/{id}/peek"), &reader)
            .await;
        assert_eq!(peek.status, StatusCode::NOT_FOUND, "{id}");
        let similar = h
            .get(&format!("/internal/v1/pastes/{id}/similar"), &reader)
            .await;
        assert_eq!(similar.status, StatusCode::OK, "{}", similar.text());
        assert_eq!(similar.json(), json!({"items": []}));
    }
    let unknown = "Zz9Zz9Zz9Zz9";
    for route in ["peek", "similar"] {
        let missing = h
            .get(&format!("/internal/v1/pastes/{unknown}/{route}"), &reader)
            .await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{route}");
        let extra = h
            .get(
                &format!("/internal/v1/pastes/{fresh}/{route}?limit=5"),
                &reader,
            )
            .await;
        assert_eq!(extra.status, StatusCode::BAD_REQUEST, "{route}");
        let malformed = h
            .get(&format!("/internal/v1/pastes/short/{route}"), &reader)
            .await;
        assert_eq!(malformed.status, StatusCode::NOT_FOUND, "{route}");
    }
}

#[sqlx::test(migrations = false)]
async fn cards_answer_only_the_card_service_and_never_undiscoverable_pastes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let id = Uuid::now_v7();
    let listed = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({
                "user_id": id.hyphenated().to_string(),
                "username": "card_owner",
                "state": "active",
                "joined_at": "2026-09-01T00:00:00Z",
                "version": 1,
            }),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    let owner = Actor::user_with(id, "card_owner", "user");
    let paste = id_of(&h.create_ok(&owner, &json!({"syntax": "text"})).await);
    let unlisted = h.get("/internal/v1/cards/users/card_owner", &cards()).await;
    assert_eq!(
        unlisted.status,
        StatusCode::NOT_FOUND,
        "{}",
        unlisted.text()
    );
    sqlx::query(
        "INSERT INTO core.discovery (paste_id, owner_id, created_at, kind) VALUES ($1, $2, now(), 'text')",
    )
    .bind(&paste)
    .bind(id)
    .execute(&h.pool)
    .await
    .unwrap();
    let user = h.get("/internal/v1/cards/users/card_owner", &cards()).await;
    assert_eq!(user.status, StatusCode::OK, "{}", user.text());
    assert_eq!(user.json()["username"], "card_owner");
    assert!(user.json()["joined"].is_string());
    assert!(user.json()["banner"].is_null());
    for name in ["nobody_here", "x", "UPPER_case", &"a".repeat(25)] {
        let missing = h
            .get(&format!("/internal/v1/cards/users/{name}"), &cards())
            .await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{name}");
    }
    let undiscoverable = h
        .get(&format!("/internal/v1/cards/pastes/{paste}"), &cards())
        .await;
    assert_eq!(undiscoverable.status, StatusCode::NOT_FOUND);
    for actor in [Actor::anon(), owner.clone(), Actor::scanner()] {
        let refused = h.get("/internal/v1/cards/users/card_owner", &actor).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", actor.claim);
    }
    let extra = h
        .get("/internal/v1/cards/users/card_owner?x=1", &cards())
        .await;
    assert_eq!(extra.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn the_ops_listener_answers_health_and_metrics_and_nothing_else(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ops = ops::router(
        &h.state,
        Listener::new("metrics", ops::CONCURRENCY, Trust::Loopback),
    );
    let get = |path: &str| Request::get(path).body(Body::empty()).unwrap();
    let health = Harness::send(&ops, get("/healthz")).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json(), json!({"status": "ok"}));
    let metrics = Harness::send(&ops, get("/metrics")).await;
    assert_eq!(metrics.status, StatusCode::OK);
    assert_eq!(header(&metrics, "cache-control"), "no-store");
    assert_eq!(header(&metrics, "x-content-type-options"), "nosniff");
    assert!(header(&metrics, "content-type").starts_with("text/plain; version=0.0.4"));
    let unknown = Harness::send(&ops, get("/internal/v1/pastes")).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let posted = Harness::send(
        &ops,
        Request::builder()
            .method(Method::POST)
            .uri("/healthz")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(posted.status, StatusCode::METHOD_NOT_ALLOWED);
}
