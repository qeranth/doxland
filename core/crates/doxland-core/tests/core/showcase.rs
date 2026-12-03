use doxland_store::Rank;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness};

pub async fn clean(h: &Harness, id: &str) {
    let target = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}"),
            &Actor::scanner(),
        )
        .await
        .json();
    let reply = h
        .post(
            "/internal/v1/scanner/verdicts",
            &Actor::scanner(),
            &json!({
                "paste_id": id,
                "revision": target["revision"],
                "blob_hash": target["blob_hash"],
                "title_tag": target["title_tag"],
                "ruleset": "2026.11.3",
                "outcome": "clean",
                "findings": 0,
                "families": ["secret", "link", "spam", "pii", "title"],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

async fn profile(h: &Harness, user: &str, viewer: &Actor) -> Value {
    let reply = h
        .get(&format!("/internal/v1/users/{user}/profile"), viewer)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()
}

#[sqlx::test(migrations = false)]
async fn elite_bios_are_saved_scanned_and_shown_with_their_state(pool: PgPool) {
    let h = Harness::new(pool).await;
    let plain = Actor::plain("plain_01");
    let refused = h
        .put(
            "/internal/v1/account/bio",
            &plain,
            &json!({"content": "hi"}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.json()["error"]["reason"], "rank_required");
    let alice = Actor::ranked("alice_01", Rank::Elite);
    let user = alice.id();
    for (body, code) in [
        (json!({"content": "   "}), "required"),
        (json!({"content": "x".repeat(501)}), "too_long"),
        (json!({"content": "a\u{0}b"}), "contains_nul"),
        (json!({"content": "a\r\nb"}), "invalid"),
    ] {
        let reply = h.put("/internal/v1/account/bio", &alice, &body).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.json()["error"]["fields"]["content"], json!([code]));
    }
    let saved = h
        .put(
            "/internal/v1/account/bio",
            &alice,
            &json!({"content": "  I write about kernels.\nAnd tea.  "}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.json()["bio_state"], "pending");
    let bio_id = saved.json()["paste_id"].as_str().unwrap().to_owned();
    let same = h
        .put(
            "/internal/v1/account/bio",
            &alice,
            &json!({"content": "I write about kernels.\nAnd tea."}),
        )
        .await;
    assert_eq!(same.code(), "no_change");
    let anon_view = profile(&h, &user, &Actor::anon()).await;
    assert_eq!(anon_view["rank"], "elite");
    assert_eq!(anon_view["bio"], Value::Null);
    assert!(anon_view.get("bio_state").is_none());
    let own_view = profile(&h, &user, &alice).await;
    assert_eq!(own_view["bio_state"], "pending");
    assert_eq!(own_view["bio"]["text"], "I write about kernels.\nAnd tea.");
    clean(&h, &bio_id).await;
    let shown = profile(&h, &user, &Actor::anon()).await;
    assert_eq!(shown["bio"]["text"], "I write about kernels.\nAnd tea.");
    assert_eq!(shown["bio"]["paste_id"], bio_id.as_str());
    let meta = h
        .get(&format!("/internal/v1/pastes/{bio_id}/meta"), &alice)
        .await
        .json();
    assert_eq!(meta["paste"]["purpose"], "bio");
    assert_eq!(meta["paste"]["visibility"], "unlisted");
    for flag in [
        "can_edit",
        "can_fork",
        "can_collect",
        "can_bookmark",
        "embeddable",
    ] {
        assert_eq!(meta["viewer"][flag], false, "{flag}");
    }
    let edit = h
        .post(
            &format!("/internal/v1/pastes/{bio_id}/revisions"),
            &alice,
            &json!({"base_revision": 1, "title": "x", "content": null, "syntax": null, "display": null, "visibility": null, "expiry": "keep", "message": "", "e2e": null}),
        )
        .await;
    assert_eq!(edit.code(), "not_editable");
    let fork = h
        .create(
            &alice,
            &json!({"fork_of": {"paste_id": bio_id, "revision": 1, "unlock_token": null}, "visibility": "unlisted"}),
        )
        .await;
    assert_eq!(fork.code(), "not_forkable");
    let embed = h
        .get(
            &format!("/internal/v1/pastes/{bio_id}/embed"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(embed.status, StatusCode::NOT_FOUND);
    let own = h
        .get(&format!("/internal/v1/users/{user}/pastes"), &alice)
        .await
        .json();
    assert!(
        own["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|paste| paste["id"] != bio_id.as_str())
    );
    let changed = h
        .put(
            "/internal/v1/account/bio",
            &alice,
            &json!({"content": "Now about gardens."}),
        )
        .await;
    assert_eq!(changed.json()["paste_id"], bio_id.as_str());
    assert_eq!(profile(&h, &user, &Actor::anon()).await["bio"], Value::Null);
    let deleted = h
        .post("/internal/v1/account/bio/delete", &alice, &json!({}))
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    assert_eq!(
        h.post("/internal/v1/account/bio/delete", &alice, &json!({}))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(profile(&h, &user, &alice).await["bio_state"], "none");
    assert_eq!(
        h.put(
            "/internal/v1/account/bio",
            &Actor::anon(),
            &json!({"content": "x"})
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = false)]
async fn elite_pins_list_own_listable_pastes_in_order(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::ranked("alice_01", Rank::Elite);
    let mut ids = Vec::new();
    for n in 0..6 {
        let created = h
            .create_ok(&alice, &json!({"title": format!("pin {n}")}))
            .await;
        ids.push(created["paste"]["id"].as_str().unwrap().to_owned());
    }
    let pinned = h
        .put(
            "/internal/v1/account/pins",
            &alice,
            &json!({"paste_ids": [ids[2], ids[0]]}),
        )
        .await;
    assert_eq!(pinned.status, StatusCode::OK, "{}", pinned.text());
    let order: Vec<&str> = pinned.json()["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paste| paste["id"].as_str().unwrap())
        .collect::<Vec<_>>()
        .into_iter()
        .map(|id| if id == ids[2] { "first" } else { "second" })
        .collect();
    assert_eq!(order, ["first", "second"]);
    let shown = h
        .get(
            &format!("/internal/v1/users/{}/profile", alice.id()),
            &Actor::anon(),
        )
        .await
        .json();
    assert_eq!(shown["pins"][0]["id"], ids[2].as_str());
    assert_eq!(shown["pins"][0]["owner_rank"], "elite");
    for (body, code) in [
        (json!({"paste_ids": ids}), "too_many"),
        (json!({"paste_ids": [ids[0], ids[0]]}), "duplicate"),
        (json!({"paste_ids": ["NotThere0001"]}), "not_pinnable"),
        (json!({"paste_ids": ["bad"]}), "invalid"),
    ] {
        let reply = h.put("/internal/v1/account/pins", &alice, &body).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.json()["error"]["fields"]["paste_ids"], json!([code]));
    }
    let bob = Actor::ranked("bob_02", Rank::Elite);
    let theirs = h.create_ok(&bob, &json!({})).await;
    let foreign = h
        .put(
            "/internal/v1/account/pins",
            &alice,
            &json!({"paste_ids": [theirs["paste"]["id"]]}),
        )
        .await;
    assert_eq!(
        foreign.json()["error"]["fields"]["paste_ids"],
        json!(["not_pinnable"])
    );
    let plain = Actor::ranked_with(Uuid::now_v7(), "plain_01", "user", Rank::Rich);
    let refused = h
        .put(
            "/internal/v1/account/pins",
            &plain,
            &json!({"paste_ids": []}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.json()["error"]["reason"], "rank_required");
    let cleared = h
        .put(
            "/internal/v1/account/pins",
            &alice,
            &json!({"paste_ids": []}),
        )
        .await;
    assert_eq!(cleared.json(), json!({"pins": []}));
}

#[sqlx::test(migrations = false)]
async fn names_carry_ranks_in_comments_collections_and_public_pastes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let rich = Actor::ranked("rich_01", Rank::Rich);
    let created = h.create_ok(&rich, &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created["paste"]["owner_rank"], "rich");
    let elite = Actor::ranked("elite_01", Rank::Elite);
    let comment = h
        .post(
            &format!("/internal/v1/pastes/{id}/comments"),
            &elite,
            &json!({"body": "nice"}),
        )
        .await;
    assert_eq!(comment.status, StatusCode::CREATED, "{}", comment.text());
    assert_eq!(comment.json()["comment"]["author_rank"], "elite");
    let listed = h
        .get(
            &format!("/internal/v1/pastes/{id}/comments"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(listed.json()["items"][0]["author_rank"], "elite");
    let collection = h
        .post(
            "/internal/v1/collections",
            &elite,
            &json!({"title": "picks", "description": "", "visibility": "public"}),
        )
        .await;
    assert_eq!(collection.json()["collection"]["owner_rank"], "elite");
    let public = h
        .public(
            http::Method::GET,
            &format!("/api/v1/pastes/{id}"),
            &crate::common::random_ip(),
            None,
            None,
        )
        .await;
    assert_eq!(public.json()["paste"]["author_rank"], "rich");
}
