use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn anonymous_create_returns_a_delete_token_once(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &json!({})).await;
    let paste = &created["paste"];
    assert_eq!(paste["title"], "hello world");
    assert_eq!(paste["owner_id"], Value::Null);
    assert_eq!(paste["owner_rank"], Value::Null);
    assert_eq!(paste["purpose"], Value::Null);
    assert_eq!(paste["syntax"], "python");
    assert_eq!(paste["status"], "active");
    assert_eq!(paste["size_bytes"], 9);
    assert_eq!(paste["line_count"], 1);
    assert_eq!(paste["has_password"], false);
    assert!(paste["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(paste.get("blob_hash").is_none());
    let token = created["delete_token"].as_str().unwrap();
    assert!(token.starts_with("dlt_") && token.len() == 47);
    let id = id_of(&created);
    assert!(id.len() == 12 && id.bytes().all(|b| b.is_ascii_alphanumeric()));
    assert!(
        created["paste"]["created_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
}

#[sqlx::test(migrations = false)]
async fn signed_in_create_has_an_owner_and_no_token(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let created = h
        .create_ok(
            &alice,
            &json!({"visibility": "private", "expiry": "1d", "burn_after_read": true}),
        )
        .await;
    assert_eq!(created["delete_token"], Value::Null);
    assert_eq!(created["paste"]["owner_name"], "alice_01");
    assert_eq!(created["paste"]["owner_id"], alice.id());
    assert_eq!(created["paste"]["comments_enabled"], false);
    assert!(created["paste"]["expires_at"].is_string());
}

#[sqlx::test(migrations = false)]
async fn validation_reports_every_field(pool: PgPool) {
    let h = Harness::new(pool).await;
    let reply = h
        .create(
            &Actor::anon(),
            &json!({
                "title": "t".repeat(121),
                "content": "",
                "syntax": "cobol",
                "expiry": "2d",
                "visibility": "private",
                "password": "123",
                "extra": 1
            }),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    let fields = &reply.json()["error"]["fields"];
    assert_eq!(fields["title"], json!(["too_long"]));
    assert_eq!(fields["content"], json!(["required"]));
    assert_eq!(fields["syntax"], json!(["unknown_syntax"]));
    assert_eq!(fields["expiry"], json!(["unknown_expiry"]));
    assert_eq!(fields["visibility"], json!(["private_requires_account"]));
    assert_eq!(fields["password"], json!(["e2e_required"]));
    assert_eq!(fields["extra"], json!(["invalid"]));
    let mut missing = crate::common::internal_body(&json!({}));
    missing.as_object_mut().unwrap().remove("pow");
    let reply = h
        .post("/internal/v1/pastes", &Actor::anon(), &missing)
        .await;
    assert_eq!(reply.json()["error"]["fields"]["pow"], json!(["required"]));
    let reply = h
        .create(
            &Actor::anon(),
            &json!({"content": "a\u{0}b", "burn_after_read": "yes"}),
        )
        .await;
    let fields = &reply.json()["error"]["fields"];
    assert_eq!(fields["content"], json!(["contains_nul"]));
    assert_eq!(fields["burn_after_read"], json!(["invalid"]));
}

#[sqlx::test(migrations = false)]
async fn encrypted_pastes_need_a_canonical_envelope(pool: PgPool) {
    let h = Harness::new(pool).await;
    let v1 = r#"{"v":1,"kdf":"none","salt":"wMHCw8TFxsfIycrLzM3Ozw","iv":"4OHi4-Tl5ufo6err","ct":"AAAAAAAAAAAAAAAAAAAAAA"}"#;
    let reply = h
        .create(
            &Actor::anon(),
            &json!({"encrypted": true, "content": "plain", "syntax": "rust"}),
        )
        .await;
    let fields = &reply.json()["error"]["fields"];
    assert_eq!(fields["content"], json!(["invalid_envelope"]));
    assert_eq!(fields["syntax"], json!(["encrypted_requires_text"]));
    assert_eq!(fields["title"], json!(["encrypted_title_sealed"]));
    let old = h
        .create(
            &Actor::anon(),
            &json!({"encrypted": true, "content": v1, "syntax": "text", "title": ""}),
        )
        .await;
    assert_eq!(
        old.json()["error"]["fields"]["content"],
        json!(["envelope_version"])
    );
    let (_, envelope) = crate::common::sealed_envelope(3, "secret", None);
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"encrypted": true, "content": envelope, "syntax": "auto", "title": ""}),
        )
        .await;
    assert_eq!(created["paste"]["syntax"], "text");
    assert_eq!(created["paste"]["syntax_detected"], false);
    assert!(created["detection"].is_null());
    assert_eq!(created["paste"]["e2e"]["v"], 2);
    let id = id_of(&created);
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(view.status, StatusCode::OK);
    assert_eq!(
        view.json()["content"],
        json!({"mode": "encrypted", "envelope": envelope})
    );
}

#[sqlx::test(migrations = false)]
async fn view_highlights_into_segments_and_titles_are_cleaned(pool: PgPool) {
    let h = Harness::new(pool).await;
    let title = "  <script>alert(1)</script>\u{202E}\u{0007} ";
    let source = "fn main() {\n    let x = \"<img onerror=alert(1)>\";\n}\n";
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"title": title, "content": source, "syntax": "rust"}),
        )
        .await;
    assert_eq!(created["paste"]["title"], "<script>alert(1)</script>");
    let id = id_of(&created);
    let reply = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["paste"]["display"], "code");
    assert_eq!(body["content"]["view"], "code");
    let document = crate::common::document_of(&body["content"]);
    assert_eq!(document["truncated"], false);
    let block = &document["blocks"][0];
    assert_eq!(
        (block["type"].as_str(), block["lang"].as_str()),
        (Some("code"), Some("rust"))
    );
    assert_eq!(block["highlighted"], true);
    assert_eq!(block["lines"][0][0], json!(["kw", "fn"]));
    let rebuilt = crate::common::shown_lines(&body["content"]);
    assert_eq!(rebuilt.join("\n") + "\n", source);
    assert_eq!(
        body["viewer"],
        json!({
            "is_owner": false,
            "is_staff": false,
            "can_delete": true,
            "can_comment": false,
            "can_report": true,
            "can_edit": false,
            "can_fork": true,
            "can_appeal": false,
            "can_bookmark": false,
            "bookmarked": false,
            "can_collect": false,
            "embeddable": true
        })
    );
    let again = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(again.json()["content"], body["content"]);
    let plain = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "text", "content": "a\r\nb"}),
        )
        .await;
    let reply = h
        .get(
            &format!("/internal/v1/pastes/{}/view", id_of(&plain)),
            &Actor::anon(),
        )
        .await;
    let shown = reply.json()["content"].clone();
    assert_eq!(shown["view"], "text");
    assert_eq!(crate::common::shown_lines(&shown), ["a", "b"]);
    let document = crate::common::document_of(&shown);
    assert_eq!(document["blocks"][0]["type"], "paragraph");
    assert_eq!(document["observations"]["line_endings"], "crlf");
    assert_eq!(document["truncated"], false);
    let content = h
        .get(
            &format!("/internal/v1/pastes/{}/content", id_of(&plain)),
            &Actor::anon(),
        )
        .await;
    assert_eq!(content.json()["content"], "a\r\nb");
}

#[sqlx::test(migrations = false)]
async fn private_and_hidden_pastes_do_not_leak(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let private = id_of(&h.create_ok(&alice, &json!({"visibility": "private"})).await);
    let stranger = Actor::user("bob_02", "user");
    for path in ["view", "meta", "content"] {
        let reply = h
            .get(&format!("/internal/v1/pastes/{private}/{path}"), &stranger)
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        let reply = h
            .get(
                &format!("/internal/v1/pastes/{private}/{path}"),
                &Actor::anon(),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
    }
    let mut same_alice = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    same_alice.ip = crate::common::random_ip();
    let own = h
        .get(&format!("/internal/v1/pastes/{private}/view"), &same_alice)
        .await;
    assert_eq!(own.status, StatusCode::OK);
    assert_eq!(own.json()["viewer"]["is_owner"], true);
    let moderator = Actor::user("mod_ayse", "moderator");
    assert_eq!(
        h.get(&format!("/internal/v1/pastes/{private}/view"), &moderator)
            .await
            .status,
        StatusCode::OK
    );
    let unknown = h
        .get("/internal/v1/pastes/AAAAAAAAAAAA/view", &Actor::anon())
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let malformed = h
        .get("/internal/v1/pastes/short/view", &Actor::anon())
        .await;
    assert_eq!(malformed.status, StatusCode::NOT_FOUND);

    let public = id_of(&h.create_ok(&alice, &json!({})).await);
    let hide = h
        .post(
            &format!("/internal/v1/mod/pastes/{public}/hide"),
            &moderator,
            &json!({"reason": "review"}),
        )
        .await;
    assert_eq!(hide.status, StatusCode::OK, "{}", hide.text());
    assert_eq!(
        h.get(&format!("/internal/v1/pastes/{public}/view"), &stranger)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let owner_view = h
        .get(&format!("/internal/v1/pastes/{public}/view"), &same_alice)
        .await;
    assert_eq!(owner_view.status, StatusCode::OK);
    assert_eq!(owner_view.json()["paste"]["status"], "hidden");
    let remove = h
        .post(
            &format!("/internal/v1/mod/pastes/{public}/remove"),
            &moderator,
            &json!({"reason": "abuse"}),
        )
        .await;
    assert_eq!(remove.status, StatusCode::OK);
    let gone = h
        .get(&format!("/internal/v1/pastes/{public}/view"), &stranger)
        .await;
    assert_eq!(gone.status, StatusCode::GONE);
    assert_eq!(gone.json()["error"]["reason"], "removed");
    assert_eq!(
        h.get(&format!("/internal/v1/pastes/{public}/view"), &moderator)
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn delete_by_token_or_owner(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &json!({})).await;
    let id = id_of(&created);
    let token = created["delete_token"].as_str().unwrap().to_owned();
    let stranger = Actor::anon();
    let wrong = h
        .post(
            &format!("/internal/v1/pastes/{id}/delete"),
            &stranger,
            &json!({"delete_token": format!("dlt_{}", "A".repeat(43))}),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    assert_eq!(wrong.code(), "delete_token_invalid");
    let missing = h
        .post(
            &format!("/internal/v1/pastes/{id}/delete"),
            &stranger,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(missing.code(), "forbidden");
    let ok = h
        .post(
            &format!("/internal/v1/pastes/{id}/delete"),
            &stranger,
            &json!({"delete_token": token}),
        )
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.text());
    let gone = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &stranger)
        .await;
    assert_eq!(gone.status, StatusCode::GONE);
    assert_eq!(gone.json()["error"]["reason"], "token");

    let alice = Actor::user("alice_01", "user");
    let own = id_of(&h.create_ok(&alice, &json!({})).await);
    let bob = Actor::user("bob_02", "user");
    let refused = h
        .post(
            &format!("/internal/v1/pastes/{own}/delete"),
            &bob,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(refused.code(), "forbidden");
    let deleted = h
        .post(
            &format!("/internal/v1/pastes/{own}/delete"),
            &alice,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = h
        .post(
            &format!("/internal/v1/pastes/{own}/delete"),
            &alice,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(again.status, StatusCode::GONE);
}

#[sqlx::test(migrations = false)]
async fn feeds_search_and_cursors(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    for n in 0..5 {
        h.create_ok(&alice, &json!({"title": format!("needle number {n}")}))
            .await;
    }
    h.create_ok(
        &alice,
        &json!({"title": "needle unlisted", "visibility": "unlisted"}),
    )
    .await;
    let reader = Actor::anon();
    let home = h.get("/internal/v1/feed/home", &reader).await;
    assert_eq!(home.json()["recent"].as_array().unwrap().len(), 5);
    let first = h.get("/internal/v1/archive?limit=2", &reader).await;
    assert_eq!(first.status, StatusCode::OK);
    let next = first.json()["next"].as_str().unwrap().to_owned();
    let second = h
        .get(
            &format!("/internal/v1/archive?limit=2&after={next}"),
            &reader,
        )
        .await;
    assert_eq!(second.json()["items"].as_array().unwrap().len(), 2);
    assert_ne!(
        second.json()["items"][0]["id"],
        first.json()["items"][0]["id"]
    );
    let wrong_purpose = h
        .get(
            &format!("/internal/v1/search?q=needle&after={next}"),
            &reader,
        )
        .await;
    assert_eq!(wrong_purpose.code(), "invalid_cursor");
    let bad_limit = h.get("/internal/v1/archive?limit=500", &reader).await;
    assert_eq!(bad_limit.status, StatusCode::BAD_REQUEST);
    let search = h
        .get("/internal/v1/search?q=%20%20needle%20%20number%20", &reader)
        .await;
    assert_eq!(search.status, StatusCode::OK, "{}", search.text());
    assert_eq!(search.json()["query"], "needle number");
    assert_eq!(search.json()["items"].as_array().unwrap().len(), 5);
    let short = h.get("/internal/v1/search?q=x", &reader).await;
    assert_eq!(short.json()["error"]["fields"]["q"], json!(["too_short"]));
    let mine = h
        .get(
            &format!("/internal/v1/users/{}/pastes", alice.id()),
            &reader,
        )
        .await;
    assert_eq!(mine.json()["items"].as_array().unwrap().len(), 5);
    let owner = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    let all = h
        .get(&format!("/internal/v1/users/{}/pastes", alice.id()), &owner)
        .await;
    assert_eq!(all.json()["items"].as_array().unwrap().len(), 6);
    let upper = h
        .get(
            &format!("/internal/v1/users/{}/pastes", alice.id().to_uppercase()),
            &reader,
        )
        .await;
    assert_eq!(upper.status, StatusCode::NOT_FOUND);
    let stats = h.get("/internal/v1/stats", &reader).await;
    assert!(stats.json()["active_pastes"].as_i64().unwrap() >= 5);
    assert!(stats.json()["pastes_last_24h"].as_i64().unwrap() >= 5);
}
