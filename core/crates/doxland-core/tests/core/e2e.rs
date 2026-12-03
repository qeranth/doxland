use doxland_e2e::{
    EnvelopeRandom, MasterKey, PasteInput, PasteKey, Protection, armor, envelope_id,
};
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use zeroize::Zeroizing;

use crate::common::{Actor, BASE_URL, Harness, ONION_BASE_URL};

fn key(seed: u8) -> PasteKey {
    let master = MasterKey::new(Zeroizing::new([seed; 32]));
    PasteKey::create(&Protection::Key(&master), [seed ^ 0x77; 32]).unwrap()
}

fn seal(key: &PasteKey, content: &str, previous: Option<&[u8]>, seed: u8) -> Vec<u8> {
    let mut envelope_salt = [seed; 32];
    envelope_salt[0] = 0xee;
    let mut nonce_prefix = [seed; 7];
    nonce_prefix[0] = 0xdd;
    key.seal(
        &PasteInput {
            content,
            title: "sealed title",
            syntax: "rust",
            expires_at: 0,
            burn_after_read: false,
        },
        previous,
        &EnvelopeRandom {
            envelope_salt,
            nonce_prefix,
        },
    )
    .unwrap()
}

fn sealed_body(content: &str) -> Value {
    json!({
        "title": "",
        "content": content,
        "syntax": "text",
        "encrypted": true,
        "max_views": null,
        "fork_of": null,
        "e2e": null
    })
}

fn id_text(bytes: &[u8]) -> String {
    armor(&envelope_id(bytes))
}

fn edit_body(base: i64, content: &str) -> Value {
    json!({
        "base_revision": base,
        "title": null,
        "content": content,
        "syntax": null,
        "display": null,
        "visibility": null,
        "expiry": "keep",
        "message": "",
        "e2e": null
    })
}

#[sqlx::test(migrations = false)]
async fn sealed_creates_store_the_public_header_object(pool: PgPool) {
    let h = Harness::new(pool).await;
    let paste = key(1);
    let first = seal(&paste, "hello", None, 1);
    let created = h
        .create_ok(&Actor::anon(), &sealed_body(&armor(&first)))
        .await;
    assert_eq!(
        created["paste"]["e2e"],
        json!({"v": 2, "id": id_text(&first), "mode": "key"})
    );
    assert_eq!(created["paste"]["encrypted"], true);
    assert_eq!(created["paste"]["syntax"], "text");
    assert_eq!(created["paste"]["title"], "");
    let v1 = r#"{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}"#;
    let refused = h.create(&Actor::anon(), &sealed_body(v1)).await;
    assert_eq!(
        refused.json()["error"]["fields"]["content"],
        json!(["envelope_version"])
    );
    let garbage = h
        .create(&Actor::anon(), &sealed_body("not an envelope"))
        .await;
    assert_eq!(
        garbage.json()["error"]["fields"]["content"],
        json!(["invalid_envelope"])
    );
    let child = seal(&paste, "child", Some(&first), 2);
    let chained = h.create(&Actor::anon(), &sealed_body(&armor(&child))).await;
    assert_eq!(
        chained.json()["error"]["fields"]["content"],
        json!(["envelope_chain"])
    );
    let mut titled = sealed_body(&armor(&first));
    titled["title"] = json!("leaks the title");
    let titled = h.create(&Actor::anon(), &titled).await;
    assert_eq!(
        titled.json()["error"]["fields"]["title"],
        json!(["encrypted_title_sealed"])
    );
    let mut object = sealed_body(&armor(&first));
    object["e2e"] = json!({"v": 2});
    let object = h.create(&Actor::anon(), &object).await;
    assert_eq!(object.json()["error"]["fields"]["e2e"], json!(["invalid"]));
}

#[sqlx::test(migrations = false)]
async fn sealed_edits_must_extend_the_stored_chain(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_e2e", "user");
    let paste = key(2);
    let first = seal(&paste, "v1", None, 1);
    let created = h.create_ok(&alice, &sealed_body(&armor(&first))).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let path = format!("/internal/v1/pastes/{id}/revisions");
    let second = seal(&paste, "v2", Some(&first), 2);
    let foreign = seal(&key(3), "x", None, 3);
    let stale_root = seal(&paste, "again", None, 4);
    for (raw, code) in [
        (armor(&foreign), "envelope_chain"),
        (armor(&stale_root), "envelope_chain"),
        ("garbage".to_owned(), "invalid_envelope"),
    ] {
        let refused = h.post(&path, &alice, &edit_body(1, &raw)).await;
        assert_eq!(
            refused.json()["error"]["fields"]["content"],
            json!([code]),
            "{}",
            refused.text()
        );
    }
    let mut message = edit_body(1, &armor(&second));
    message["message"] = json!("what changed");
    let message = h.post(&path, &alice, &message).await;
    assert_eq!(
        message.json()["error"]["fields"]["message"],
        json!(["encrypted_message_sealed"])
    );
    let edited = h.post(&path, &alice, &edit_body(1, &armor(&second))).await;
    assert_eq!(edited.status, StatusCode::CREATED, "{}", edited.text());
    assert_eq!(edited.json()["paste"]["e2e"]["id"], id_text(&second));
    let replay = h.post(&path, &alice, &edit_body(2, &armor(&second))).await;
    assert_eq!(
        replay.json()["error"]["fields"]["content"],
        json!(["envelope_chain"])
    );
    let third = seal(&paste, "v3", Some(&second), 5);
    let stale_base = h.post(&path, &alice, &edit_body(1, &armor(&third))).await;
    assert_eq!(stale_base.code(), "revision_conflict");
    let ids = paste
        .verify_history(&[Some(&first), Some(&second)])
        .unwrap();
    assert_eq!(ids[1], Some(envelope_id(&second)));
}

#[sqlx::test(migrations = false)]
async fn envelopes_are_found_by_id_and_removed_ones_are_gone(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_pin", "user");
    let paste = key(4);
    let first = seal(&paste, "first", None, 1);
    let created = h.create_ok(&alice, &sealed_body(&armor(&first))).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let second = seal(&paste, "second", Some(&first), 2);
    let edited = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &alice,
            &edit_body(1, &armor(&second)),
        )
        .await;
    assert_eq!(edited.status, StatusCode::CREATED, "{}", edited.text());
    for (bytes, revision) in [(&first, 1), (&second, 2)] {
        let found = h
            .get(
                &format!("/internal/v1/pastes/{id}/e2e/{}", id_text(bytes)),
                &Actor::anon(),
            )
            .await;
        assert_eq!(found.status, StatusCode::OK, "{}", found.text());
        assert_eq!(found.json()["revision"], revision);
        assert_eq!(found.json()["content"], armor(bytes));
        let public = h
            .public(
                Method::GET,
                &format!("/api/v1/pastes/{id}/e2e/{}", id_text(bytes)),
                "198.51.100.7",
                None,
                None,
            )
            .await;
        assert_eq!(public.status, StatusCode::OK, "{}", public.text());
        assert_eq!(public.json()["content"], armor(bytes));
        assert_eq!(public.json()["paste"]["url"], format!("{BASE_URL}/p/{id}"));
        let onion = h
            .public(
                Method::GET,
                &format!("/api/v1/pastes/{id}/e2e/{}", id_text(bytes)),
                "fc00:dead:beef:4dad::7",
                None,
                None,
            )
            .await;
        assert_eq!(onion.status, StatusCode::OK, "{}", onion.text());
        assert_eq!(
            onion.json()["paste"]["url"],
            format!("{ONION_BASE_URL}/p/{id}")
        );
    }
    let unknown = armor(&[9u8; 32]);
    let missing = h
        .get(
            &format!("/internal/v1/pastes/{id}/e2e/{unknown}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let mut non_canonical = id_text(&first);
    non_canonical.pop();
    non_canonical.push('!');
    let malformed = h
        .get(
            &format!("/internal/v1/pastes/{id}/e2e/{non_canonical}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(malformed.status, StatusCode::NOT_FOUND);
    let removed = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions/1/remove"),
            &alice,
            &json!({}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.text());
    let gone = h
        .get(
            &format!("/internal/v1/pastes/{id}/e2e/{}", id_text(&first)),
            &Actor::anon(),
        )
        .await;
    assert_eq!(gone.status, StatusCode::GONE, "{}", gone.text());
    assert_eq!(gone.json()["error"]["reason"], "revision_removed");
    let plain = h.create_ok(&Actor::anon(), &json!({})).await;
    let plain_id = plain["paste"]["id"].as_str().unwrap();
    let not_sealed = h
        .get(
            &format!("/internal/v1/pastes/{plain_id}/e2e/{}", id_text(&first)),
            &Actor::anon(),
        )
        .await;
    assert_eq!(not_sealed.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn sealed_pastes_take_only_bound_sealed_comments(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_cmt", "user");
    let bob = Actor::user("bob_cmt", "user");
    let paste = key(5);
    let first = seal(&paste, "first", None, 1);
    let created = h.create_ok(&alice, &sealed_body(&armor(&first))).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let path = format!("/internal/v1/pastes/{id}/comments");
    let plain = h.post(&path, &bob, &json!({"body": "nice paste"})).await;
    assert_eq!(
        plain.json()["error"]["fields"]["body"],
        json!(["encrypted_comment_required"])
    );
    let comment = paste.seal_comment(&first, "sealed reply", [3; 12]).unwrap();
    let accepted = h.post(&path, &bob, &json!({"body": armor(&comment)})).await;
    assert_eq!(accepted.status, StatusCode::CREATED, "{}", accepted.text());
    assert_eq!(accepted.json()["comment"]["body"], "");
    assert_eq!(accepted.json()["comment"]["envelope"], armor(&comment));
    let second = seal(&paste, "second", Some(&first), 2);
    let edited = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &alice,
            &edit_body(1, &armor(&second)),
        )
        .await;
    assert_eq!(edited.status, StatusCode::CREATED, "{}", edited.text());
    let stale = paste.seal_comment(&first, "late", [4; 12]).unwrap();
    let rebind = h.post(&path, &bob, &json!({"body": armor(&stale)})).await;
    assert_eq!(
        rebind.json()["error"]["fields"]["body"],
        json!(["envelope_revision"])
    );
}

#[sqlx::test(migrations = false)]
async fn review_tokens_are_sealed_bound_and_shown_only_to_staff(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_rev", "user");
    let moderator = Actor::user("mod_rev", "moderator");
    let paste = key(6);
    let first = seal(&paste, "reported content", None, 1);
    let created = h.create_ok(&alice, &sealed_body(&armor(&first))).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let token = paste.review_token(&first).unwrap().encode().to_string();
    let other = key(7);
    let foreign = seal(&other, "other", None, 2);
    let foreign_token = other.review_token(&foreign).unwrap().encode().to_string();
    let report = |review: Value| json!({"paste_id": id, "comment_id": null, "collection_id": null, "reason": "other", "details": "", "pow": null, "review_token": review});
    let refused = h
        .post(
            "/internal/v1/reports",
            &Actor::anon(),
            &report(json!(foreign_token)),
        )
        .await;
    assert_eq!(
        refused.json()["error"]["fields"]["review_token"],
        json!(["invalid"])
    );
    let reporter = Actor::anon();
    let filed = h
        .post("/internal/v1/reports", &reporter, &report(json!(token)))
        .await;
    assert_eq!(filed.status, StatusCode::CREATED, "{}", filed.text());
    assert!(!filed.text().contains(&token));
    let report_id = filed.json()["report"]["id"].as_str().unwrap().to_owned();
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT review_token_sealed FROM core.reports WHERE id = $1::uuid")
            .bind(&report_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!([120, 184].contains(&stored.len()), "{}", stored.len());
    assert_eq!(&stored[..4], b"DXS1");
    assert!(
        !stored
            .windows(16)
            .any(|w| token.as_bytes().windows(16).any(|t| t == w))
    );
    let shown = h
        .get(&format!("/internal/v1/mod/reports/{report_id}"), &moderator)
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    assert!(shown.text().contains(&token));
    let again = h
        .get(&format!("/internal/v1/mod/reports/{report_id}"), &moderator)
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text());
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.mod_audit WHERE action = 'report.review_token' AND target_id = $1",
    )
    .bind(&report_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 2);
    let denied = h
        .get(&format!("/internal/v1/mod/reports/{report_id}"), &alice)
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn the_lookup_applies_every_gate_of_the_content_route(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_gate", "user");
    let stranger = Actor::anon();
    let paste = key(8);
    let envelope = seal(&paste, "gated", None, 1);
    let lookup = |id: &str| format!("/internal/v1/pastes/{id}/e2e/{}", id_text(&envelope));
    let mut locked = sealed_body(&armor(&envelope));
    locked["password"] = json!("hunter22-pass");
    let refused = h.create(&alice, &locked).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.text()
    );
    assert_eq!(
        refused.json()["error"]["fields"]["password"],
        json!(["e2e_required"])
    );
    let open = h.create_ok(&alice, &sealed_body(&armor(&envelope))).await;
    let open_id = open["paste"]["id"].as_str().unwrap().to_owned();
    let opened = h.get(&lookup(&open_id), &stranger).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.text());
    assert_eq!(opened.json()["content"], armor(&envelope));
    let mut burn = sealed_body(&armor(&envelope));
    burn["burn_after_read"] = json!(true);
    burn["comments_enabled"] = json!(false);
    let burn = h.create_ok(&alice, &burn).await;
    let burn_id = burn["paste"]["id"].as_str().unwrap().to_owned();
    let confirm = h.get(&lookup(&burn_id), &stranger).await;
    assert_eq!(confirm.status, StatusCode::CONFLICT, "{}", confirm.text());
    assert_eq!(confirm.code(), "burn_confirmation_required");
    assert!(!confirm.text().contains(&armor(&envelope)));
    let mut private = sealed_body(&armor(&envelope));
    private["visibility"] = json!("private");
    let private = h.create_ok(&alice, &private).await;
    let private_id = private["paste"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        h.get(&lookup(&private_id), &stranger).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get(&lookup(&private_id), &alice).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn sealed_pastes_are_never_rendered_indexed_embedded_or_scanned(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_quiet", "user");
    let moderator = Actor::user("mod_quiet", "moderator");
    let paste = key(9);
    let envelope = seal(&paste, "fn main() {}\n", None, 1);
    let armored = armor(&envelope);
    let created = h.create_ok(&alice, &sealed_body(&armored)).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.text());
    assert_eq!(
        view.json()["content"],
        json!({"mode": "encrypted", "envelope": armored})
    );
    let preview = h
        .get(&format!("/internal/v1/mod/pastes/{id}"), &moderator)
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text());
    assert!(!preview.text().contains("fn main"));
    assert_ne!(preview.json()["preview"]["mode"], "plain");
    let scanner = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}"),
            &Actor::scanner(),
        )
        .await;
    assert_eq!(scanner.code(), "not_scannable", "{}", scanner.text());
    let embed = h
        .get(&format!("/internal/v1/pastes/{id}/embed"), &Actor::anon())
        .await;
    assert!(
        embed.status == StatusCode::NOT_FOUND || embed.code() == "not_embeddable",
        "{}",
        embed.text()
    );
    let (indexed, syntax): (bool, String) =
        sqlx::query_as("SELECT search_tsv IS NOT NULL, syntax FROM core.pastes WHERE id = $1")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!indexed);
    assert_eq!(syntax, "text");
    let events: Vec<Value> =
        sqlx::query_scalar("SELECT payload FROM core.outbox WHERE payload->>'paste_id' = $1")
            .bind(&id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!events.is_empty());
    for event in events {
        assert_eq!(event["encrypted"], true, "{event}");
        assert!(!event.to_string().contains(&armored[..64]));
    }
    let mut detected = sealed_body(&armored);
    detected["syntax"] = json!("auto");
    let detected = h.create_ok(&alice, &detected).await;
    assert_eq!(detected["paste"]["syntax"], "text");
    assert_eq!(detected["paste"]["syntax_detected"], false);
    let mut highlighted = sealed_body(&armored);
    highlighted["syntax"] = json!("rust");
    let highlighted = h.create(&alice, &highlighted).await;
    assert_eq!(
        highlighted.json()["error"]["fields"]["syntax"],
        json!(["encrypted_requires_text"])
    );
}

#[sqlx::test(migrations = false)]
async fn protected_pastes_without_sealed_comments_refuse_plaintext_comments(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_lgc", "user");
    let bob = Actor::user("bob_lgc", "user");
    let paste = key(9);
    let first = seal(&paste, "v1 stand-in", None, 9);
    let created = h.create_ok(&alice, &sealed_body(&armor(&first))).await;
    let v1 = created["paste"]["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE core.pastes SET e2e_sealed = NULL, revision_e2e = NULL WHERE id = $1")
        .bind(&v1)
        .execute(&pool)
        .await
        .unwrap();
    let plain = h
        .post(
            &format!("/internal/v1/pastes/{v1}/comments"),
            &bob,
            &json!({"body": "a plaintext reply"}),
        )
        .await;
    assert_eq!(
        plain.json()["error"]["fields"]["body"],
        json!(["encrypted_comment_required"]),
        "{}",
        plain.text()
    );
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.comments WHERE paste_id = ANY($1)")
            .bind(vec![v1])
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 0);
}
