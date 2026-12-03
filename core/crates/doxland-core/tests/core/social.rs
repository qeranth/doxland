use http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness};

#[sqlx::test(migrations = false)]
async fn comments_need_an_account_and_respect_the_paste(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let id = h.create_ok(&alice, &json!({})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/internal/v1/pastes/{id}/comments");
    let anon = h.post(&path, &Actor::anon(), &json!({"body": "hi"})).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
    let bob = Actor::user("bob_02", "user");
    let empty = h.post(&path, &bob, &json!({"body": "   "})).await;
    assert_eq!(empty.json()["error"]["fields"]["body"], json!(["required"]));
    let long = h
        .post(&path, &bob, &json!({"body": "x".repeat(2001)}))
        .await;
    assert_eq!(long.json()["error"]["fields"]["body"], json!(["too_long"]));
    let created = h
        .post(
            &path,
            &bob,
            &json!({"body": "  you forgot\nproxy_set_header  "}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let comment = created.json()["comment"].clone();
    assert_eq!(comment["body"], "you forgot\nproxy_set_header");
    assert_eq!(comment["author_name"], "bob_02");
    let list = h.get(&path, &Actor::anon()).await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 1);
    let comment_id = comment["id"].as_str().unwrap();
    let not_author = h
        .post(
            &format!("/internal/v1/comments/{comment_id}/delete"),
            &alice,
            &json!({}),
        )
        .await;
    assert_eq!(not_author.status, StatusCode::FORBIDDEN);
    let deleted = h
        .post(
            &format!("/internal/v1/comments/{comment_id}/delete"),
            &bob,
            &json!({}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());

    let closed = h
        .create_ok(&alice, &json!({"comments_enabled": false}))
        .await;
    let closed_id = closed["paste"]["id"].as_str().unwrap();
    let refused = h
        .post(
            &format!("/internal/v1/pastes/{closed_id}/comments"),
            &bob,
            &json!({"body": "hi"}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), "comments_disabled");
    let private = h.create_ok(&alice, &json!({"visibility": "private"})).await;
    let private_id = private["paste"]["id"].as_str().unwrap();
    let hidden = h
        .post(
            &format!("/internal/v1/pastes/{private_id}/comments"),
            &bob,
            &json!({"body": "hi"}),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn reports_are_deduplicated_per_reporter(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let id = h.create_ok(&alice, &json!({})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reporter = Actor::anon();
    let body = json!({"paste_id": id, "comment_id": null, "reason": "spam", "details": "casino links", "pow": null, "collection_id": null, "review_token": null});
    let first = h.post("/internal/v1/reports", &reporter, &body).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert_eq!(first.json()["report"]["status"], "open");
    let again = h.post("/internal/v1/reports", &reporter, &body).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.code(), "duplicate_report");
    let bad = h
        .post("/internal/v1/reports", &Actor::anon(), &json!({"paste_id": id, "comment_id": null, "reason": "doxx", "details": "", "pow": null, "collection_id": null, "review_token": null}))
        .await;
    assert_eq!(bad.json()["error"]["fields"]["reason"], json!(["invalid"]));
    let owner = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    let own = h
        .post("/internal/v1/reports", &owner, &json!({"paste_id": id, "comment_id": null, "reason": "other", "details": "", "pow": null, "collection_id": null, "review_token": null}))
        .await;
    assert_eq!(own.status, StatusCode::FORBIDDEN);
    let missing = h
        .post("/internal/v1/reports", &Actor::anon(), &json!({"paste_id": "AAAAAAAAAAAA", "comment_id": null, "reason": "spam", "details": "", "pow": null, "collection_id": null, "review_token": null}))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let wrong_comment = h
        .post(
            "/internal/v1/reports",
            &Actor::anon(),
            &json!({"paste_id": id, "comment_id": "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", "reason": "spam", "details": "", "pow": null, "collection_id": null, "review_token": null}),
        )
        .await;
    assert_eq!(wrong_comment.status, StatusCode::NOT_FOUND);
    let moderator = Actor::user("mod_ayse", "moderator");
    let queue = h
        .get("/internal/v1/mod/reports?status=open", &moderator)
        .await;
    assert_eq!(queue.status, StatusCode::OK);
    let items = queue.json()["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["anonymous"], true);
    let report_id = items[0]["id"].as_str().unwrap().to_owned();
    let detail = h
        .get(&format!("/internal/v1/mod/reports/{report_id}"), &moderator)
        .await;
    assert_eq!(detail.json()["paste"]["id"], id);
    assert!(detail.json()["paste"]["blob_hash"].is_string());
    let resolved = h
        .post(
            &format!("/internal/v1/mod/reports/{report_id}/resolve"),
            &moderator,
            &json!({"status": "dismissed", "note": ""}),
        )
        .await;
    assert_eq!(resolved.status, StatusCode::OK, "{}", resolved.text());
    assert_eq!(resolved.json()["report"]["status"], "dismissed");
    let twice = h
        .post(
            &format!("/internal/v1/mod/reports/{report_id}/resolve"),
            &moderator,
            &json!({"status": "resolved", "note": "x"}),
        )
        .await;
    assert_eq!(twice.code(), "invalid_transition");
}
