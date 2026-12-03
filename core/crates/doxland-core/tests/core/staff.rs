use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Signing};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

async fn hide(h: &Harness, id: &str, moderator: &Actor) {
    let reply = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/hide"),
            moderator,
            &json!({"reason": "under review"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

#[sqlx::test(migrations = false)]
async fn one_appeal_per_decision_and_grants_restore(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("appellant", "user");
    let moderator = Actor::user("mod_ap", "moderator");
    let tester = Actor::user("tester_ap", "user");
    let probe = id_of(&h.create_ok(&tester, &json!({})).await);
    let early = h
        .post(
            &format!("/internal/v1/pastes/{probe}/appeal"),
            &tester,
            &json!({"reason": "nothing wrong here"}),
        )
        .await;
    assert_eq!(early.code(), "not_appealable");
    hide(&h, &probe, &moderator).await;
    let short = h
        .post(
            &format!("/internal/v1/pastes/{probe}/appeal"),
            &tester,
            &json!({"reason": "short"}),
        )
        .await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    let spent = h
        .post(
            &format!("/internal/v1/pastes/{probe}/appeal"),
            &tester,
            &json!({"reason": "please look again"}),
        )
        .await;
    assert_eq!(spent.status, StatusCode::TOO_MANY_REQUESTS);
    let id = id_of(&h.create_ok(&owner, &json!({})).await);
    hide(&h, &id, &moderator).await;
    let stranger = h
        .post(
            &format!("/internal/v1/pastes/{id}/appeal"),
            &Actor::user("stranger", "user"),
            &json!({"reason": "not mine but still"}),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    let mut tasks = Vec::new();
    for _ in 0..6 {
        let internal = h.internal.clone();
        let owner = owner.clone();
        let target = format!("/internal/v1/pastes/{id}/appeal");
        tasks.push(tokio::spawn(async move {
            let body = serde_json::to_vec(&json!({"reason": "please look again"})).unwrap();
            let request = Signing::new(Method::POST, &target, &owner, body).request();
            Harness::send(&internal, request).await
        }));
    }
    let mut created = 0;
    for task in tasks {
        let reply = task.await.unwrap();
        match reply.status {
            StatusCode::CREATED => created += 1,
            StatusCode::CONFLICT => assert_eq!(reply.code(), "appeal_exists"),
            StatusCode::TOO_MANY_REQUESTS => {}
            other => panic!("unexpected {other} {}", reply.text()),
        }
    }
    assert_eq!(created, 1);
    let state = h
        .get(&format!("/internal/v1/pastes/{id}/appeal"), &owner)
        .await;
    assert_eq!(state.json()["appealable"], false);
    assert_eq!(state.json()["against"], "hidden");
    assert!(state.json()["appeal"].get("decided_by_name").is_none());
    let queue = h
        .get("/internal/v1/mod/appeals?status=open", &moderator)
        .await;
    let appeal_id = queue.json()["items"][0]["id"].as_str().unwrap().to_owned();
    assert!(queue.json()["items"][0].get("owner_id").is_some());
    let denied_without_note = h
        .post(
            &format!("/internal/v1/mod/appeals/{appeal_id}/decide"),
            &moderator,
            &json!({"decision": "deny", "note": ""}),
        )
        .await;
    assert_eq!(denied_without_note.status, StatusCode::UNPROCESSABLE_ENTITY);
    let detail = h
        .get(&format!("/internal/v1/mod/appeals/{appeal_id}"), &moderator)
        .await;
    assert_eq!(detail.json()["paste"]["id"], json!(id));
    let granted = h
        .post(
            &format!("/internal/v1/mod/appeals/{appeal_id}/decide"),
            &moderator,
            &json!({"decision": "grant", "note": "fair point"}),
        )
        .await;
    assert_eq!(granted.status, StatusCode::OK, "{}", granted.text());
    assert_eq!(granted.json()["appeal"]["status"], "granted");
    assert_eq!(granted.json()["paste"]["status"], "active");
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(view.status, StatusCode::OK);
    let mine = h.get("/internal/v1/account/appeals", &owner).await;
    assert_eq!(mine.json()["items"][0]["status"], "granted");
    assert!(mine.json()["items"][0].get("decided_by_name").is_none());
    let audit = h
        .get("/internal/v1/mod/audit", &Actor::user("root_ap", "admin"))
        .await;
    assert_eq!(audit.json()["items"][0]["action"], "appeal.grant");
    let regular = h.get("/internal/v1/mod/appeals", &owner).await;
    assert_eq!(regular.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn notes_are_staff_only_and_soft_deleted(pool: PgPool) {
    let h = Harness::new(pool).await;
    let moderator = Actor::user("mod_no", "moderator");
    let id = id_of(&h.create_ok(&Actor::anon(), &json!({})).await);
    let note = h
        .post(
            "/internal/v1/mod/notes",
            &moderator,
            &json!({"target_type": "paste", "target_id": id, "body": "repeat offender\nwatch"}),
        )
        .await;
    assert_eq!(note.status, StatusCode::CREATED, "{}", note.text());
    let note_id = note.json()["note"]["id"].as_str().unwrap().to_owned();
    let unknown = h
        .post(
            "/internal/v1/mod/notes",
            &moderator,
            &json!({"target_type": "paste", "target_id": "AAAAAAAAAAAA", "body": "x"}),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let user_note = h
        .post(
            "/internal/v1/mod/notes",
            &moderator,
            &json!({"target_type": "user", "target_id": Actor::user("x_user", "user").id(), "body": "x"}),
        )
        .await;
    assert_eq!(user_note.status, StatusCode::CREATED);
    for actor in [Actor::anon(), Actor::user("curious", "user")] {
        let reply = h
            .get(
                &format!("/internal/v1/mod/notes?target_type=paste&target_id={id}"),
                &actor,
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    let listed = h
        .get(
            &format!("/internal/v1/mod/notes?target_type=paste&target_id={id}"),
            &moderator,
        )
        .await;
    assert_eq!(listed.json()["items"][0]["body"], "repeat offender\nwatch");
    let detail = h
        .get(&format!("/internal/v1/mod/pastes/{id}"), &moderator)
        .await;
    assert_eq!(detail.json()["notes"].as_array().unwrap().len(), 1);
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert!(!view.text().contains("repeat offender"));
    let deleted = h
        .post(
            &format!("/internal/v1/mod/notes/{note_id}/delete"),
            &moderator,
            &json!({"reason": "outdated"}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let after = h
        .get(
            &format!("/internal/v1/mod/notes?target_type=paste&target_id={id}"),
            &moderator,
        )
        .await;
    assert!(after.json()["items"].as_array().unwrap().is_empty());
    let bad = h
        .get(
            "/internal/v1/mod/notes?target_type=comment&target_id=x",
            &moderator,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn bulk_previews_write_nothing_and_applies_audit_each_target(pool: PgPool) {
    let h = Harness::new(pool).await;
    let moderator = Actor::user("mod_bu", "moderator");
    let admin = Actor::user("root_bu", "admin");
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(id_of(&h.create_ok(&Actor::anon(), &json!({})).await));
    }
    hide(&h, &ids[2], &moderator).await;
    let mut targets = ids.clone();
    targets.push("AAAAAAAAAAAA".to_owned());
    let body = |dry_run: bool| json!({"action": "paste.hide", "targets": targets, "reason": "spam wave", "note": null, "dry_run": dry_run});
    let preview = h
        .post("/internal/v1/mod/bulk", &moderator, &body(true))
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    let results = preview.json()["results"].as_array().unwrap().clone();
    let outcomes: Vec<(&str, Value)> = results
        .iter()
        .map(|r| (r["outcome"].as_str().unwrap(), r["code"].clone()))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("would_apply", Value::Null),
            ("would_apply", Value::Null),
            ("skipped", json!("invalid_transition")),
            ("skipped", json!("not_found")),
        ]
    );
    let still = h
        .get(
            &format!("/internal/v1/pastes/{}/view", ids[0]),
            &Actor::anon(),
        )
        .await;
    assert_eq!(still.status, StatusCode::OK);
    let applied = h
        .post("/internal/v1/mod/bulk", &moderator, &body(false))
        .await;
    assert_eq!(applied.json()["applied"], 2);
    assert_eq!(applied.json()["skipped"], 2);
    let bulk_id = applied.json()["bulk_id"].as_str().unwrap().to_owned();
    let audit = h.get("/internal/v1/mod/audit", &admin).await;
    let rows = audit.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["details"]["bulk_id"] == json!(bulk_id))
        .count();
    assert_eq!(rows, 2);
    let purge = h
        .post(
            "/internal/v1/mod/bulk",
            &moderator,
            &json!({"action": "paste.purge", "targets": [ids[0]], "reason": "x", "note": null, "dry_run": true}),
        )
        .await;
    assert_eq!(purge.status, StatusCode::FORBIDDEN);
    let too_many: Vec<String> = (0..101).map(|n| format!("Ab3dE5gH9{n:03}")).collect();
    let capped = h
        .post(
            "/internal/v1/mod/bulk",
            &moderator,
            &json!({"action": "paste.hide", "targets": too_many, "reason": "x", "note": null, "dry_run": true}),
        )
        .await;
    assert_eq!(capped.status, StatusCode::UNPROCESSABLE_ENTITY);
    let admin_purge = h
        .post(
            "/internal/v1/mod/bulk",
            &admin,
            &json!({"action": "paste.purge", "targets": [ids[1]], "reason": "illegal", "note": null, "dry_run": false}),
        )
        .await;
    assert_eq!(admin_purge.json()["applied"], 1);
}

#[sqlx::test(migrations = false)]
async fn collections_are_reported_and_moderated(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("curator", "user");
    let moderator = Actor::user("mod_co", "moderator");
    let reply = h
        .post(
            "/internal/v1/collections",
            &owner,
            &json!({"title": "list", "description": "", "visibility": "public"}),
        )
        .await;
    let id = reply.json()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reporter = Actor::user("watcher", "user");
    let body = json!({"paste_id": null, "comment_id": null, "collection_id": id, "reason": "harassment", "details": "targets someone", "pow": null, "review_token": null});
    let first = h.post("/internal/v1/reports", &reporter, &body).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    let again = h.post("/internal/v1/reports", &reporter, &body).await;
    assert_eq!(again.code(), "duplicate_report");
    let own = h.post("/internal/v1/reports", &owner, &body).await;
    assert_eq!(own.status, StatusCode::FORBIDDEN);
    let report_id = first.json()["report"]["id"].as_str().unwrap().to_owned();
    let detail = h
        .get(&format!("/internal/v1/mod/reports/{report_id}"), &moderator)
        .await;
    assert_eq!(detail.json()["report"]["collection_id"], json!(id));
    assert!(detail.json()["report"]["paste_id"].is_null());
    assert_eq!(detail.json()["collection"]["id"], json!(id));
    let hidden = h
        .post(
            &format!("/internal/v1/mod/collections/{id}/hide"),
            &moderator,
            &json!({"reason": "doxxing list"}),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::OK, "{}", hidden.text());
    assert_eq!(hidden.json()["collection"]["status"], "hidden");
    let again = h
        .post(
            &format!("/internal/v1/mod/collections/{id}/hide"),
            &moderator,
            &json!({"reason": "again"}),
        )
        .await;
    assert_eq!(again.code(), "invalid_transition");
    let visitor = h
        .get(&format!("/internal/v1/collections/{id}"), &Actor::anon())
        .await;
    assert_eq!(visitor.status, StatusCode::NOT_FOUND);
    let owned = h
        .get(&format!("/internal/v1/collections/{id}"), &owner)
        .await;
    assert_eq!(owned.json()["collection"]["status"], "hidden");
    let listed = h
        .get("/internal/v1/mod/collections?status=hidden", &moderator)
        .await;
    assert_eq!(listed.json()["items"][0]["id"], json!(id));
    let stats = h.get("/internal/v1/mod/stats", &moderator).await;
    assert_eq!(stats.json()["hidden_collections"], 1);
    assert!(stats.json()["open_appeals"].is_number());
    let staff_detail = h
        .get(&format!("/internal/v1/mod/collections/{id}"), &moderator)
        .await;
    assert_eq!(staff_detail.json()["reports"].as_array().unwrap().len(), 1);
    let removed = h
        .post(
            &format!("/internal/v1/mod/collections/{id}/remove"),
            &moderator,
            &json!({"reason": "removed"}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK);
    assert!(removed.json()["collection"].is_null());
    let gone = h
        .get(&format!("/internal/v1/collections/{id}"), &owner)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn a_short_deadline_caps_the_pool_wait(pool: PgPool) {
    let h = Harness::with_connections(pool, 1).await;
    let id = id_of(&h.create_ok(&Actor::anon(), &json!({})).await);
    let mut held = h
        .state
        .store
        .begin_idempotent("u:01920000-0000-7000-8000-000000000000", &[7; 32])
        .await
        .unwrap();
    let deadline = doxland_core::scope::unix_millis(std::time::SystemTime::now()) + 300;
    let mut request = Signing::new(
        Method::GET,
        &format!("/internal/v1/pastes/{id}/meta"),
        &Actor::user("waiter", "moderator"),
        Vec::new(),
    )
    .request();
    request.headers_mut().insert(
        doxland_core::scope::DEADLINE_HEADER,
        deadline.to_string().parse().unwrap(),
    );
    let started = std::time::Instant::now();
    let reply = Harness::send(&h.internal, request).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(
        reply.status,
        StatusCode::GATEWAY_TIMEOUT,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "timeout");
    assert!(held.existing().await.unwrap().is_none());
    drop(held);
    assert!(h.state.db.is_up());
}
