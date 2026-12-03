use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn transitions_pins_and_audit_chain(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let moderator = Actor::user("mod_ayse", "moderator");
    let admin = Actor::user("root_admin", "admin");
    let id = id_of(&h.create_ok(&alice, &json!({})).await);
    let base = format!("/internal/v1/mod/pastes/{id}");
    let detail = h.get(&base, &moderator).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.text());
    let body = detail.json();
    assert_eq!(body["paste"]["has_creator_ip"], true);
    assert_eq!(body["preview"]["mode"], "plain");
    assert_eq!(body["preview"]["lines"], json!([[["tx", "print(1)"]]]));
    let no_reason = h
        .post(&format!("{base}/hide"), &moderator, &json!({"reason": " "}))
        .await;
    assert_eq!(
        no_reason.json()["error"]["fields"]["reason"],
        json!(["required"])
    );
    let restore_active = h
        .post(
            &format!("{base}/restore"),
            &moderator,
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(restore_active.code(), "invalid_transition");
    assert_eq!(
        h.post(&format!("{base}/pin"), &moderator, &json!({}))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let home = h.get("/internal/v1/feed/home", &Actor::anon()).await;
    assert_eq!(home.json()["pinned"][0]["id"], id);
    assert_eq!(home.json()["pinned"][0]["pinned"], true);
    assert_eq!(
        h.post(&format!("{base}/unpin"), &moderator, &json!({}))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let hidden = h
        .post(
            &format!("{base}/hide"),
            &moderator,
            &json!({"reason": "review"}),
        )
        .await;
    assert_eq!(hidden.json()["paste"]["status"], "hidden");
    let not_pinnable = h.post(&format!("{base}/pin"), &moderator, &json!({})).await;
    assert_eq!(not_pinnable.code(), "not_pinnable");
    let restored = h
        .post(
            &format!("{base}/restore"),
            &moderator,
            &json!({"reason": "fine"}),
        )
        .await;
    assert_eq!(restored.json()["paste"]["status"], "active");
    let purge_as_moderator = h
        .post(
            &format!("{base}/purge"),
            &moderator,
            &json!({"reason": "x"}),
        )
        .await;
    assert_eq!(purge_as_moderator.status, StatusCode::FORBIDDEN);
    let purged = h
        .post(
            &format!("{base}/purge"),
            &admin,
            &json!({"reason": "illegal"}),
        )
        .await;
    assert_eq!(purged.status, StatusCode::OK, "{}", purged.text());
    assert_eq!(purged.json()["paste"]["status"], "deleted");
    assert_eq!(purged.json()["paste"]["tombstone_reason"], "purged");
    let audit = h.get("/internal/v1/mod/audit?limit=100", &admin).await;
    let actions: Vec<String> = audit.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        actions,
        [
            "paste.purge",
            "paste.restore",
            "paste.hide",
            "paste.unpin",
            "paste.pin"
        ]
    );
    let entry = &audit.json()["items"][0];
    assert_eq!(entry["actor_name"], "root_admin");
    assert_eq!(entry["hash"].as_str().unwrap().len(), 64);
    assert_eq!(entry["at"].as_str().unwrap().len(), 27);
    let verify = h
        .post("/internal/v1/mod/audit/verify", &admin, &json!({}))
        .await;
    assert_eq!(
        verify.json(),
        json!({"ok": true, "checked": 5, "first_bad_seq": null})
    );
}

#[sqlx::test(migrations = false)]
async fn blocklist_and_creator_bans(pool: PgPool) {
    let h = Harness::new(pool).await;
    let admin = Actor::user("root_admin", "admin");
    let spammer_ip = crate::common::random_ip();
    let spammer = Actor::anon_at(&spammer_ip);
    let id = id_of(
        &h.create_ok(&spammer, &json!({"content": "buy now\n"}))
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
    let entries = blocked.json()["entries"].clone();
    assert_eq!(entries[0]["kind"], "exact");
    assert_eq!(entries[1]["kind"], "normalized");
    let twice = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/block"),
            &admin,
            &json!({"reason": "again"}),
        )
        .await;
    assert_eq!(twice.status, StatusCode::CREATED, "{}", twice.text());
    assert_eq!(twice.json()["entries"][0]["existing"], true);
    assert_eq!(twice.json()["entries"][1]["existing"], true);
    assert_eq!(blocked.json()["entries"][0]["existing"], false);
    let reposted = h
        .create(
            &Actor::user("bob_02", "user"),
            &json!({"content": "buy now\n"}),
        )
        .await;
    assert_eq!(reposted.status, StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS);
    assert_eq!(reposted.code(), "blocked_content");
    let list = h.get("/internal/v1/mod/blocklist", &admin).await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 2);
    let ban = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/ban-creator"),
            &admin,
            &json!({"reason": "spam", "expires_at": null}),
        )
        .await;
    assert_eq!(ban.status, StatusCode::CREATED, "{}", ban.text());
    assert_eq!(ban.json()["ban"]["kind"], "ip");
    let refused = h
        .create(&Actor::anon_at(&spammer_ip), &json!({"content": "other"}))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "banned");
    let bans = h.get("/internal/v1/mod/bans", &admin).await;
    let ban_id = bans.json()["items"][0]["id"].as_str().unwrap().to_owned();
    let lifted = h
        .post(
            &format!("/internal/v1/mod/bans/{ban_id}/lift"),
            &admin,
            &json!({"reason": "appeal"}),
        )
        .await;
    assert_eq!(lifted.status, StatusCode::OK);
    assert!(lifted.json()["ban"]["lifted_at"].is_string());
    let bad_expiry = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/ban-creator"),
            &admin,
            &json!({"reason": "x", "expires_at": "2001-01-01T00:00:00Z"}),
        )
        .await;
    assert_eq!(
        bad_expiry.json()["error"]["fields"]["expires_at"],
        json!(["invalid"])
    );
}

#[sqlx::test(migrations = false)]
async fn user_bans_revoke_keys_and_block_posting(pool: PgPool) {
    let h = Harness::new(pool).await;
    let admin = Actor::user("root_admin", "admin");
    let carol = Actor::user("carol_03", "user");
    let key = h
        .post(
            "/internal/v1/account/api-keys",
            &carol,
            &json!({"name": "laptop"}),
        )
        .await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.text());
    let secret = key.json()["key"].as_str().unwrap().to_owned();
    let banned = h
        .post(
            "/internal/v1/mod/bans",
            &admin,
            &json!({"kind": "user", "subject": carol.id(), "reason": "abuse", "expires_at": null}),
        )
        .await;
    assert_eq!(banned.status, StatusCode::CREATED, "{}", banned.text());
    let duplicate = h
        .post(
            "/internal/v1/mod/bans",
            &admin,
            &json!({"kind": "user", "subject": carol.id(), "reason": "again", "expires_at": null}),
        )
        .await;
    assert_eq!(duplicate.code(), "duplicate");
    let posting = h
        .create(
            &Actor::user_with(carol.id().parse().unwrap(), "carol_03", "user"),
            &json!({}),
        )
        .await;
    assert_eq!(posting.code(), "banned");
    let api = h
        .public(
            http::Method::GET,
            "/api/v1/me/pastes",
            "203.0.113.60",
            Some(&secret),
            None,
        )
        .await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);
    let lifted = h
        .post(
            "/internal/v1/mod/bans/lift-subject",
            &admin,
            &json!({"kind": "user", "subject": carol.id(), "reason": "ok"}),
        )
        .await;
    assert_eq!(lifted.json(), json!({"lifted": 1}));
}

#[sqlx::test(migrations = false)]
async fn burn_pastes_show_no_preview_and_read_nothing(pool: PgPool) {
    let h = Harness::new(pool).await;
    let moderator = Actor::user("mod_ayse", "moderator");
    let admin = Actor::user("root_admin", "admin");
    let sealed = id_of(
        &h.create_ok(
            &Actor::anon(),
            &json!({"burn_after_read": true, "content": "once\n"}),
        )
        .await,
    );
    let detail = h
        .get(&format!("/internal/v1/mod/pastes/{sealed}"), &moderator)
        .await;
    assert!(
        detail.json()["preview"]["lines"].is_null(),
        "{}",
        detail.text()
    );
    let audit = h.get("/internal/v1/mod/audit", &admin).await;
    assert!(
        audit.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["action"] != "paste.preview_burn")
    );
}

#[sqlx::test(migrations = false)]
async fn comment_moderation_and_flags(pool: PgPool) {
    let h = Harness::new(pool).await;
    let moderator = Actor::user("mod_ayse", "moderator");
    let alice = Actor::user("alice_01", "user");
    let id = id_of(&h.create_ok(&alice, &json!({})).await);
    let comment = h
        .post(
            &format!("/internal/v1/pastes/{id}/comments"),
            &Actor::user("bob_02", "user"),
            &json!({"body": "rude"}),
        )
        .await;
    let comment_id = comment.json()["comment"]["id"].as_str().unwrap().to_owned();
    let hidden = h
        .post(
            &format!("/internal/v1/mod/comments/{comment_id}/hide"),
            &moderator,
            &json!({"reason": "rude"}),
        )
        .await;
    assert_eq!(hidden.json()["comment"]["status"], "hidden");
    let public_list = h
        .get(
            &format!("/internal/v1/pastes/{id}/comments"),
            &Actor::anon(),
        )
        .await;
    assert!(public_list.json()["items"].as_array().unwrap().is_empty());
    let staff_list = h
        .get(&format!("/internal/v1/pastes/{id}/comments"), &moderator)
        .await;
    assert_eq!(staff_list.json()["items"].as_array().unwrap().len(), 1);
    let fetched = h
        .get(
            &format!("/internal/v1/mod/comments/{comment_id}"),
            &moderator,
        )
        .await;
    assert_eq!(fetched.json()["comment"]["body"], "rude");
    let deleted = h
        .post(
            &format!("/internal/v1/mod/comments/{comment_id}/delete"),
            &moderator,
            &json!({"reason": "gone"}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::OK);
    let flags = h
        .get("/internal/v1/mod/flags?status=open", &moderator)
        .await;
    assert_eq!(flags.status, StatusCode::OK);
    assert_eq!(flags.json()["next"], Value::Null);
    let bad_status = h
        .get("/internal/v1/mod/flags?status=weird", &moderator)
        .await;
    assert_eq!(bad_status.status, StatusCode::BAD_REQUEST);
    let stats = h.get("/internal/v1/mod/stats", &moderator).await;
    assert!(stats.json()["active_pastes"].as_i64().unwrap() >= 1);
    let pastes = h
        .get("/internal/v1/mod/pastes?status=active&limit=10", &moderator)
        .await;
    assert_eq!(pastes.json()["items"][0]["id"], id);
    assert!(pastes.json()["items"][0]["blob_hash"].is_string());
}
