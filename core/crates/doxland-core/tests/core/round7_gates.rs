use doxland_e2e::{EnvelopeRandom, MasterKey, PasteInput, PasteKey, Protection, armor};
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::common::{Actor, Harness, paste_body, random_ip};

fn sealed_content(seed: u8) -> String {
    let master = MasterKey::new(Zeroizing::new([seed; 32]));
    let key = PasteKey::create(&Protection::Key(&master), [seed ^ 0x55; 32]).unwrap();
    let sealed = key
        .seal(
            &PasteInput {
                content: "members only",
                title: "",
                syntax: "text",
                expires_at: 0,
                burn_after_read: false,
            },
            None,
            &EnvelopeRandom {
                envelope_salt: [seed; 32],
                nonce_prefix: [seed; 7],
            },
        )
        .unwrap();
    armor(&sealed)
}

fn sealed_body(seed: u8, visibility: &str) -> Value {
    json!({
        "title": "",
        "content": sealed_content(seed),
        "syntax": "text",
        "encrypted": true,
        "visibility": visibility,
        "max_views": null,
        "fork_of": null,
        "e2e": null
    })
}

fn fields(reply: &crate::common::Reply) -> Value {
    reply.json()["error"]["fields"].clone()
}

#[sqlx::test(migrations = false)]
async fn crew_visibility_needs_a_members_crew(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_r7", "user");
    let bare = h.create(&alice, &sealed_body(1, "crew")).await;
    assert_eq!(
        bare.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bare.text()
    );
    assert_eq!(fields(&bare)["visibility"], json!(["crew_options"]));
    let crew = json!({"id": Uuid::now_v7().hyphenated().to_string(), "mode": "members"});
    let mut plain = paste_body(&json!({"visibility": "public"}));
    plain["crew"] = crew.clone();
    let mixed = h.create(&alice, &plain).await;
    assert_eq!(fields(&mixed)["visibility"], json!(["crew_options"]));
    assert_eq!(fields(&mixed)["content"], json!(["crew_mode"]));
    assert_eq!(fields(&mixed)["crew_entry"], json!(["required"]));
    let mut entry_only = sealed_body(2, "unlisted");
    entry_only["crew_entry"] = json!("A".repeat(782));
    assert_eq!(
        fields(&h.create(&alice, &entry_only).await)["crew_entry"],
        json!(["invalid"])
    );
    let mut malformed = sealed_body(3, "crew");
    malformed["crew"] = json!({"id": "not-a-uuid", "mode": "members"});
    assert_eq!(
        fields(&h.create(&alice, &malformed).await)["crew"],
        json!(["invalid"])
    );
    let mut public_crew = sealed_body(4, "unlisted");
    public_crew["crew"] = json!({"id": Uuid::now_v7().hyphenated().to_string(), "mode": "public"});
    assert_eq!(
        fields(&h.create(&alice, &public_crew).await)["visibility"],
        json!(["crew_options"])
    );
}

#[sqlx::test(migrations = false)]
async fn crew_pastes_open_only_to_their_owner_members_and_staff(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_r7", "user");
    let created = h.create_ok(&alice, &sealed_body(5, "unlisted")).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE core.pastes SET visibility = 'crew' WHERE id = $1")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    for path in [
        format!("/internal/v1/pastes/{id}/view"),
        format!("/internal/v1/pastes/{id}/meta"),
        format!("/internal/v1/pastes/{id}/content"),
        format!("/internal/v1/pastes/{id}/revisions"),
    ] {
        for stranger in [Actor::anon(), Actor::user("bob_r7", "user")] {
            let reply = h.get(&path, &stranger).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        }
        let own = h.get(&path, &alice).await;
        assert_eq!(own.status, StatusCode::OK, "{path} {}", own.text());
    }
    let staff = h
        .get(
            &format!("/internal/v1/pastes/{id}/meta"),
            &Actor::user("mod_r7", "moderator"),
        )
        .await;
    assert_eq!(staff.status, StatusCode::OK, "{}", staff.text());
    assert!(staff.json()["viewer"].get("e2e_root").is_none());
    let owned = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &alice)
        .await
        .json();
    assert!(owned["viewer"]["e2e_root"].is_string(), "{owned}");
    assert_eq!(owned["viewer"]["vault_entry"], Value::Null);
    assert_eq!(owned["viewer"]["vault_version"], json!(0));
    let listed = h
        .get(&format!("/internal/v1/users/{}/pastes", alice.id()), &alice)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    let mine = listed.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id.as_str())
        .cloned()
        .unwrap();
    assert!(mine["e2e_root"].is_string(), "{mine}");
    assert_eq!(mine["vault_entry"], Value::Null);
    assert_eq!(mine["vault_version"], json!(0));
    let stranger_list = h
        .get(
            &format!("/internal/v1/users/{}/pastes", alice.id()),
            &Actor::user("bob_r7_list", "user"),
        )
        .await;
    if stranger_list.status == StatusCode::OK {
        for item in stranger_list.json()["items"].as_array().unwrap() {
            assert!(item.get("e2e_root").is_none(), "{item}");
        }
    }
    assert_eq!(owned["viewer"]["is_owner"], true);
    let edit = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &alice,
            &json!({
                "base_revision": 1,
                "title": null,
                "content": null,
                "syntax": null,
                "display": null,
                "visibility": "unlisted",
                "expiry": "keep",
                "message": "",
                "e2e": null
            }),
        )
        .await;
    assert_eq!(fields(&edit)["visibility"], json!(["crew_options"]));
}

#[sqlx::test(migrations = false)]
async fn anonymous_api_pastes_refuse_photo_and_crew_members(pool: PgPool) {
    let h = Harness::new(pool).await;
    for (name, value) in [
        ("attachments", json!([])),
        ("manifest", json!("x")),
        ("crew", json!(null)),
        ("crew_entry", json!(null)),
    ] {
        let mut body = paste_body(&json!({}));
        body[name] = value;
        let reply = h
            .public(
                Method::POST,
                "/api/v1/pastes",
                &random_ip(),
                None,
                Some(&body),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name} {}",
            reply.text()
        );
        assert_eq!(fields(&reply)[name], json!(["invalid"]), "{name}");
    }
}

#[sqlx::test(migrations = false)]
async fn empty_text_needs_photos_and_photos_need_uploads(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let alice = Actor::user("alice_r7", "user");
    sqlx::query(
        "INSERT INTO core.user_directory (user_id, username, state, joined_at, version) \
         VALUES ($1::uuid, 'alice_r7', 'active', now(), 1)",
    )
    .bind(alice.id())
    .execute(&pool)
    .await
    .unwrap();
    let empty = h.create(&alice, &json!({"content": ""})).await;
    assert_eq!(fields(&empty)["content"], json!(["required"]));
    let pictured = h
        .create(
            &alice,
            &json!({
                "content": "",
                "attachments": [{
                    "position": 0,
                    "upload": Uuid::now_v7().hyphenated().to_string(),
                    "alt": ""
                }]
            }),
        )
        .await;
    assert_ne!(pictured.status, StatusCode::CREATED, "{}", pictured.text());
    assert!(
        fields(&pictured).get("content").is_none(),
        "{}",
        pictured.text()
    );
    let meta = h.create_ok(&alice, &json!({"title": "no photos"})).await;
    assert_eq!(meta["paste"]["photo_count"], 0);
    assert_eq!(meta["paste"]["owner_ref"]["username"], "alice_r7");
    assert_eq!(meta["paste"]["owner_ref"]["role"], "user");
    let id = meta["paste"]["id"].as_str().unwrap();
    let viewed = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &alice)
        .await;
    assert_eq!(viewed.json()["photos"], Value::Null);
    assert_eq!(viewed.json()["paste"]["photo_count"], 0);
}

#[sqlx::test(migrations = false)]
async fn api_keys_stage_photo_uploads_and_read_the_photos_member(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("alice_api_photos", "user");
    let made = h
        .post(
            "/internal/v1/account/api-keys",
            &owner,
            &json!({"name": "cli"}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let key = made.json()["key"].as_str().unwrap().to_owned();
    let body = json!({"purpose": "paste_photo", "mode": "e2e", "declared_bytes": 5000,
        "att_id": "00112233445566778899aabbccddeeff", "variant": 3});
    let anonymous = h
        .public(
            Method::POST,
            "/api/v1/uploads",
            &random_ip(),
            None,
            Some(&body),
        )
        .await;
    assert!(anonymous.status.is_client_error(), "{}", anonymous.text());
    assert_ne!(anonymous.status, StatusCode::CREATED);
    let staged = h
        .public(
            Method::POST,
            "/api/v1/uploads",
            &random_ip(),
            Some(&key),
            Some(&body),
        )
        .await;
    assert_eq!(staged.status, StatusCode::CREATED, "{}", staged.text());
    assert!(
        staged.json()["token"]
            .as_str()
            .is_some_and(|token| token.len() == 43)
    );
    let created = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            &random_ip(),
            Some(&key),
            Some(&paste_body(&json!({}))),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let id = created.json()["paste"]["id"].as_str().unwrap().to_owned();
    let read = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            &random_ip(),
            None,
            None,
        )
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    assert_eq!(read.json()["photos"], Value::Null);
}
