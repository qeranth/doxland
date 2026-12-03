use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

async fn collection(h: &Harness, owner: &Actor, visibility: &str) -> String {
    let reply = h
        .post(
            "/internal/v1/collections",
            owner,
            &json!({"title": "reading list", "description": "notes\nmore", "visibility": visibility}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn add(h: &Harness, owner: &Actor, collection: &str, paste: &str) -> Reply {
    h.post(
        &format!("/internal/v1/collections/{collection}/items"),
        owner,
        &json!({"paste_id": paste, "note": "worth a look"}),
    )
    .await
}

fn shown_ids(reply: &Reply) -> Vec<String> {
    reply.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| !item["paste"].is_null())
        .map(|item| item["paste_id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn collections_never_publish_what_their_items_hide(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_c", "user");
    let bob = Actor::user("bob_c", "user");
    let public = id_of(&h.create_ok(&alice, &json!({})).await);
    let unlisted = id_of(
        &h.create_ok(&alice, &json!({"visibility": "unlisted"}))
            .await,
    );
    let private = id_of(&h.create_ok(&alice, &json!({"visibility": "private"})).await);
    let others = id_of(&h.create_ok(&bob, &json!({"visibility": "unlisted"})).await);
    let limited = id_of(&h.create_ok(&alice, &json!({"max_views": 2})).await);
    let open = collection(&h, &alice, "public").await;
    let hidden_link = collection(&h, &alice, "unlisted").await;
    let mine = collection(&h, &alice, "private").await;
    for target in [&open, &hidden_link, &mine] {
        for paste in [&public, &unlisted, &private] {
            let reply = add(&h, &alice, target, paste).await;
            assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
        }
    }
    assert_eq!(add(&h, &alice, &open, &public).await.code(), "duplicate");
    assert_eq!(
        add(&h, &alice, &open, &limited).await.code(),
        "not_collectable"
    );
    assert_eq!(
        add(&h, &alice, &open, &others).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        add(&h, &bob, &open, &public).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        add(&h, &bob, &mine, &public).await.status,
        StatusCode::NOT_FOUND
    );
    let visitor = Actor::anon();
    let shown = h
        .get(&format!("/internal/v1/collections/{open}"), &visitor)
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    assert_eq!(shown_ids(&shown), std::slice::from_ref(&public));
    assert_eq!(shown.json()["collection"]["items"], 1);
    assert_eq!(shown.json()["viewer"]["can_report"], true);
    let link = h
        .get(&format!("/internal/v1/collections/{hidden_link}"), &visitor)
        .await;
    assert_eq!(shown_ids(&link), [public.clone(), unlisted.clone()]);
    let private_view = h
        .get(&format!("/internal/v1/collections/{mine}"), &visitor)
        .await;
    assert_eq!(private_view.status, StatusCode::NOT_FOUND);
    let owned = h
        .get(&format!("/internal/v1/collections/{mine}"), &alice)
        .await;
    assert_eq!(shown_ids(&owned).len(), 3);
    let api = h
        .public(
            Method::GET,
            &format!("/api/v1/collections/{open}"),
            "203.0.113.70",
            None,
            None,
        )
        .await;
    assert_eq!(api.status, StatusCode::OK);
    assert_eq!(api.json()["items"].as_array().unwrap().len(), 1);
    assert!(api.json()["items"][0]["paste"]["url"].is_string());
    let bad_page = h
        .get(
            &format!("/internal/v1/collections/{open}?page=11"),
            &visitor,
        )
        .await;
    assert_eq!(bad_page.status, StatusCode::BAD_REQUEST);
    let mut listed = h.get("/internal/v1/account/collections", &alice).await;
    assert_eq!(listed.json()["items"].as_array().unwrap().len(), 3);
    listed = h
        .get(
            &format!("/internal/v1/account/collections?paste_id={public}"),
            &alice,
        )
        .await;
    assert!(
        listed.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["contains"] == true)
    );
    let theirs = h
        .get(
            &format!("/internal/v1/users/{}/collections", alice.id()),
            &visitor,
        )
        .await;
    assert_eq!(theirs.json()["items"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = false)]
async fn items_move_and_unavailable_pastes_lose_their_title(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_m", "user");
    let bob = Actor::user("bob_m", "user");
    let target = collection(&h, &alice, "public").await;
    let mut pastes = Vec::new();
    for n in 0..4 {
        let id = id_of(
            &h.create_ok(&bob, &json!({"title": format!("bob {n}")}))
                .await,
        );
        assert_eq!(
            add(&h, &alice, &target, &id).await.status,
            StatusCode::CREATED
        );
        pastes.push(id);
    }
    let moved = h
        .post(
            &format!("/internal/v1/collections/{target}/items/{}/move", pastes[3]),
            &alice,
            &json!({"position": 1}),
        )
        .await;
    assert_eq!(moved.status, StatusCode::NO_CONTENT, "{}", moved.text());
    let beyond = h
        .post(
            &format!("/internal/v1/collections/{target}/items/{}/move", pastes[0]),
            &alice,
            &json!({"position": 9}),
        )
        .await;
    assert_eq!(beyond.status, StatusCode::UNPROCESSABLE_ENTITY);
    let order = h
        .get(&format!("/internal/v1/collections/{target}"), &alice)
        .await;
    let ids = shown_ids(&order);
    assert_eq!(ids[0], pastes[3]);
    let positions: Vec<i64> = order.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["position"].as_i64().unwrap())
        .collect();
    let mut unique = positions.clone();
    unique.dedup();
    assert_eq!(unique.len(), 4, "{positions:?}");
    let token_delete = h
        .post(
            &format!("/internal/v1/pastes/{}/delete", pastes[1]),
            &bob,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(token_delete.status, StatusCode::NO_CONTENT);
    let hidden = h
        .post(
            &format!("/internal/v1/mod/pastes/{}/hide", pastes[2]),
            &Actor::user("mod_m", "moderator"),
            &json!({"reason": "check"}),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::OK);
    let owner_view = h
        .get(&format!("/internal/v1/collections/{target}"), &alice)
        .await;
    let items = owner_view.json()["items"].as_array().unwrap().clone();
    let unavailable: Vec<&Value> = items
        .iter()
        .filter(|item| item["paste"].is_null())
        .collect();
    assert_eq!(unavailable.len(), 1, "{items:?}");
    assert!(unavailable.iter().all(|item| item.get("title").is_none()));
    let visitor = h
        .get(
            &format!("/internal/v1/collections/{target}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(shown_ids(&visitor).len(), 2);
    let removed = h
        .post(
            &format!(
                "/internal/v1/collections/{target}/items/{}/remove",
                pastes[0]
            ),
            &alice,
            &json!({}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let deleted = h
        .post(
            &format!("/internal/v1/collections/{target}/delete"),
            &alice,
            &json!({}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let gone = h
        .get(&format!("/internal/v1/collections/{target}"), &alice)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    let api_key = h
        .get(
            &format!("/internal/v1/pastes/{}/meta", pastes[3]),
            &Actor::anon(),
        )
        .await;
    assert_eq!(api_key.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn collection_fields_and_writers_are_checked(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_v", "user");
    for body in [
        json!({"title": "", "description": "", "visibility": "public"}),
        json!({"title": "x", "description": "a\u{202e}b", "visibility": "public"}),
        json!({"title": "x", "description": "", "visibility": "secret"}),
        json!({"title": "x", "visibility": "public"}),
    ] {
        let reply = h.post("/internal/v1/collections", &alice, &body).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let anon = h
        .post(
            "/internal/v1/collections",
            &Actor::anon(),
            &json!({"title": "x", "description": "", "visibility": "public"}),
        )
        .await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
    let target = collection(&h, &alice, "public").await;
    let renamed = h
        .post(
            &format!("/internal/v1/collections/{target}/update"),
            &alice,
            &json!({"title": "renamed", "description": "", "visibility": "unlisted"}),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK);
    assert_eq!(renamed.json()["collection"]["visibility"], "unlisted");
    let foreign = h
        .post(
            &format!("/internal/v1/collections/{target}/update"),
            &Actor::user("mallory", "user"),
            &json!({"title": "mine", "description": "", "visibility": "public"}),
        )
        .await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn banned_owners_cannot_publish_through_their_collections(pool: PgPool) {
    let h = Harness::new(pool).await;
    let dana = Actor::user("dana_ban", "user");
    let paste = id_of(&h.create_ok(&dana, &json!({})).await);
    let target = collection(&h, &dana, "public").await;
    let banned = h
        .post(
            "/internal/v1/mod/bans",
            &Actor::user("root_ban", "admin"),
            &json!({"kind": "user", "subject": dana.id(), "reason": "abuse", "expires_at": null}),
        )
        .await;
    assert_eq!(banned.status, StatusCode::CREATED, "{}", banned.text());
    let renamed = h
        .post(
            &format!("/internal/v1/collections/{target}/update"),
            &dana,
            &json!({"title": "new title", "description": "new text", "visibility": "public"}),
        )
        .await;
    assert_eq!(renamed.code(), "banned");
    assert_eq!(add(&h, &dana, &target, &paste).await.code(), "banned");
    let shown = h
        .get(
            &format!("/internal/v1/collections/{target}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(shown.json()["collection"]["title"], "reading list");
    assert_eq!(shown.json()["collection"]["items"], 0);
}

#[sqlx::test(migrations = false)]
async fn bookmarks_are_idempotent_and_private(pool: PgPool) {
    let h = Harness::new(pool).await;
    let reader = Actor::user("reader_b", "user");
    let author = Actor::user("author_b", "user");
    let id = id_of(&h.create_ok(&author, &json!({"title": "keep me"})).await);
    for _ in 0..2 {
        let reply = h
            .post(
                &format!("/internal/v1/pastes/{id}/bookmark"),
                &reader,
                &json!({}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text());
    }
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &reader)
        .await;
    assert_eq!(view.json()["viewer"]["bookmarked"], true);
    assert_eq!(view.json()["viewer"]["can_bookmark"], true);
    let other = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &author)
        .await;
    assert_eq!(other.json()["viewer"]["bookmarked"], false);
    let private = id_of(
        &h.create_ok(&author, &json!({"visibility": "private"}))
            .await,
    );
    let hidden = h
        .post(
            &format!("/internal/v1/pastes/{private}/bookmark"),
            &reader,
            &json!({}),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let list = h.get("/internal/v1/account/bookmarks", &reader).await;
    assert_eq!(list.json()["items"][0]["paste"]["title"], "keep me");
    h.post(
        &format!("/internal/v1/mod/pastes/{id}/hide"),
        &Actor::user("mod_b", "moderator"),
        &json!({"reason": "check"}),
    )
    .await;
    let after = h.get("/internal/v1/account/bookmarks", &reader).await;
    assert_eq!(after.json()["items"][0]["paste_id"], json!(id));
    assert!(after.json()["items"][0]["paste"].is_null());
    for _ in 0..2 {
        let reply = h
            .post(
                &format!("/internal/v1/pastes/{id}/unbookmark"),
                &reader,
                &json!({}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }
    let empty = h.get("/internal/v1/account/bookmarks", &reader).await;
    assert!(empty.json()["items"].as_array().unwrap().is_empty());
    let anon = h
        .post(
            &format!("/internal/v1/pastes/{id}/bookmark"),
            &Actor::anon(),
            &json!({}),
        )
        .await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn embeds_serve_only_embeddable_pastes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::user("embedder", "user");
    let lines: String = (0..1200)
        .map(|i| format!("line {i}\n"))
        .collect::<Vec<_>>()
        .concat();
    let id = id_of(
        &h.create_ok(&author, &json!({"content": lines, "syntax": "text"}))
            .await,
    );
    let reply = h
        .get(&format!("/internal/v1/pastes/{id}/embed"), &Actor::anon())
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["truncated"], true);
    let document = crate::common::document_of(&reply.json()["content"]).clone();
    assert_eq!(document["view"], "text");
    assert_eq!(document["truncated"], true);
    assert_eq!(document["shown"]["lines"], 1000);
    assert_eq!(document["stats"]["lines"], 1200);
    assert_eq!(
        crate::common::shown_lines(&reply.json()["content"]).len(),
        1000
    );
    let signed_in = h
        .get(&format!("/internal/v1/pastes/{id}/embed"), &author)
        .await;
    assert_eq!(signed_in.status, StatusCode::FORBIDDEN);
    let locked = id_of(
        &h.create_ok(&author, &json!({"burn_after_read": true}))
            .await,
    );
    let private = id_of(
        &h.create_ok(&author, &json!({"visibility": "private"}))
            .await,
    );
    let (_, envelope) = crate::common::sealed_envelope(11, "x", None);
    let encrypted = id_of(
        &h.create_ok(
            &author,
            &json!({"encrypted": true, "content": envelope, "title": "", "syntax": "text"}),
        )
        .await,
    );
    for target in [&locked, &encrypted] {
        let reply = h
            .get(
                &format!("/internal/v1/pastes/{target}/embed"),
                &Actor::anon(),
            )
            .await;
        assert_eq!(reply.code(), "not_embeddable", "{target}");
    }
    let hidden = h
        .get(
            &format!("/internal/v1/pastes/{private}/embed"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert_eq!(meta.json()["viewer"]["embeddable"], true);
    assert_eq!(meta.json()["paste"]["views"], 0);
}

#[sqlx::test(migrations = false)]
async fn auto_syntax_is_detected_on_create(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "auto", "title": "build", "content": "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"hi\")\n}\n"}),
        )
        .await;
    assert_eq!(created["paste"]["syntax"], "go");
    assert_eq!(created["paste"]["syntax_detected"], true);
    assert_eq!(created["detection"]["syntax"], "go");
    assert_eq!(created["detection"]["source"], "model");
    let chosen = h
        .create_ok(&Actor::anon(), &json!({"syntax": "rust"}))
        .await;
    assert!(chosen["detection"].is_null());
    assert_eq!(chosen["paste"]["syntax_detected"], false);
    let prose = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "auto", "content": "hello\n"}),
        )
        .await;
    assert_eq!(prose["paste"]["syntax"], "text");
    assert_eq!(prose["paste"]["syntax_detected"], false);
    assert_eq!(prose["detection"]["source"], "fallback");
    let public = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            "203.0.113.71",
            None,
            Some(&crate::common::paste_body(
                &json!({"syntax": "auto", "content": "{\"a\": [1, 2]}\n"}),
            )),
        )
        .await;
    assert_eq!(public.status, StatusCode::CREATED, "{}", public.text());
    assert_eq!(public.json()["paste"]["display"], "auto");
    assert_eq!(public.json()["paste"]["kind"], "data");
    assert_eq!(public.json()["paste"]["syntax"], "json");
    assert_eq!(public.json()["paste"]["syntax_detected"], true);
    assert!(public.json()["detection"].is_null());
    let coded = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            "203.0.113.71",
            None,
            Some(&crate::common::paste_body(&json!({
                "syntax": "auto",
                "display": "code",
                "content": "{\"a\": [1, 2]}\n"
            }))),
        )
        .await;
    assert_eq!(coded.status, StatusCode::CREATED, "{}", coded.text());
    assert_eq!(coded.json()["paste"]["syntax"], "json");
    assert_eq!(coded.json()["detection"]["source"], "structure");
}

#[sqlx::test(migrations = false)]
async fn trending_counts_unique_outside_viewers(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::user("trendy", "user");
    let id = id_of(&h.create_ok(&author, &json!({"title": "hot take"})).await);
    for _ in 0..3 {
        h.get(&format!("/internal/v1/pastes/{id}/view"), &author)
            .await;
        h.get(
            &format!("/internal/v1/pastes/{id}/view"),
            &Actor::user("mod_t", "moderator"),
        )
        .await;
    }
    let repeat = Actor::anon();
    for _ in 0..3 {
        h.get(&format!("/internal/v1/pastes/{id}/view"), &repeat)
            .await;
    }
    for _ in 0..6 {
        h.get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
            .await;
    }
    let day = doxland_core::service::trending::day_key(time::OffsetDateTime::now_utc().date());
    let mut conn = h.state.valkey.blocking_connection().await.unwrap();
    let members: i64 = redis::cmd("SCARD")
        .arg(h.state.valkey.key(&format!("trend:u:{day}:{id}")))
        .query_async(&mut conn)
        .await
        .unwrap();
    assert_eq!(members, 7);
    let pending: Option<i64> = redis::cmd("HGET")
        .arg(h.state.valkey.key("trend:pending"))
        .arg(format!("{day}|{id}"))
        .query_async(&mut conn)
        .await
        .unwrap();
    assert_eq!(pending, Some(7));
    doxland_core::jobs::flush_views(&h.state).await.unwrap();
    crate::showcase::clean(&h, &id).await;
    h.state
        .store
        .discovery_sync(std::time::Duration::from_secs(30))
        .await
        .unwrap();
    h.state.store.compute_trending().await.unwrap();
    let trending = h
        .get("/internal/v1/trending?limit=10", &Actor::anon())
        .await;
    assert_eq!(trending.status, StatusCode::OK, "{}", trending.text());
    assert_eq!(trending.json()["items"][0]["paste"]["id"], json!(id));
    assert_eq!(trending.json()["items"][0]["uniques"], 7);
    let api = h
        .public(Method::GET, "/api/v1/trending", "203.0.113.72", None, None)
        .await;
    assert_eq!(api.json()["items"][0]["paste"]["id"], json!(id));
    let bad = h
        .get("/internal/v1/trending?limit=101", &Actor::anon())
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn one_viewer_counts_toward_trending_on_a_bounded_number_of_pastes(pool: PgPool) {
    use doxland_core::valkey::{Tracked, TrendCaps, TrendKeys};
    let h = Harness::new(pool).await;
    let caps = TrendCaps {
        per_paste: 500,
        per_day: 10_000,
        per_subject: 3,
        ttl_secs: 600,
    };
    let keys = |paste: usize, subject: &str| TrendKeys {
        set: h.state.valkey.key(&format!("trend:u:test:{paste}")),
        day_counter: h.state.valkey.key("trend:n:test"),
        pending: h.state.valkey.key("trend:pending:test"),
        field: format!("test|{paste}"),
        subject: h.state.valkey.key(&format!("trend:s:test:{subject}")),
    };
    for paste in 0..3 {
        assert_eq!(
            h.state
                .valkey
                .track_unique(&keys(paste, "a"), 11, caps)
                .await
                .unwrap(),
            Tracked::Added
        );
    }
    assert_eq!(
        h.state
            .valkey
            .track_unique(&keys(1, "a"), 11, caps)
            .await
            .unwrap(),
        Tracked::Duplicate
    );
    for paste in 3..6 {
        assert_eq!(
            h.state
                .valkey
                .track_unique(&keys(paste, "a"), 11, caps)
                .await
                .unwrap(),
            Tracked::SubjectCapped
        );
    }
    assert_eq!(
        h.state
            .valkey
            .track_unique(&keys(4, "b"), 22, caps)
            .await
            .unwrap(),
        Tracked::Added
    );
    let mut conn = h.state.valkey.blocking_connection().await.unwrap();
    let tracked: i64 = redis::cmd("GET")
        .arg(h.state.valkey.key("trend:n:test"))
        .query_async(&mut conn)
        .await
        .unwrap();
    assert_eq!(tracked, 4);
    assert_eq!(doxland_core::service::trending::SUBJECT_PER_DAY, 500);
}

#[sqlx::test(migrations = false)]
async fn statistics_are_public_and_aggregate_only(pool: PgPool) {
    let h = Harness::new(pool).await;
    h.create_ok(&Actor::anon(), &json!({"syntax": "rust"}))
        .await;
    h.create_ok(
        &Actor::anon(),
        &json!({"syntax": "rust", "visibility": "unlisted"}),
    )
    .await;
    h.state.store.rollup_stats().await.unwrap();
    let stats = h.get("/internal/v1/stats/public", &Actor::anon()).await;
    assert_eq!(stats.status, StatusCode::OK, "{}", stats.text());
    let body = stats.json();
    assert_eq!(body["days"].as_array().unwrap().len(), 30);
    assert_eq!(body["totals"]["active_pastes"], 2);
    assert_eq!(body["totals"]["public_pastes"], 1);
    assert_eq!(
        body["syntaxes"][0],
        json!({"id": "rust", "name": "Rust", "pastes": 1})
    );
    let api = h
        .public(Method::GET, "/api/v1/stats", "203.0.113.73", None, None)
        .await;
    assert_eq!(api.json()["totals"], body["totals"]);
}

#[sqlx::test(migrations = false)]
async fn accounts_erase_their_content_in_batches(pool: PgPool) {
    let h = Harness::new(pool).await;
    let user = Actor::user("leaver", "user");
    for _ in 0..3 {
        h.create_ok(&user, &json!({})).await;
    }
    collection(&h, &user, "public").await;
    let first = h
        .post("/internal/v1/account/erase", &user, &json!({"batch": 2}))
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.json()["pastes_deleted"], 2);
    assert_eq!(first.json()["done"], false);
    let second = h
        .post("/internal/v1/account/erase", &user, &json!({"batch": 2000}))
        .await;
    assert_eq!(second.json()["done"], true);
    assert_eq!(second.json()["collections_deleted"], 1);
    for bad in [json!(0), json!(2001), json!("1")] {
        let reply = h
            .post("/internal/v1/account/erase", &user, &json!({"batch": bad}))
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let staff = h
        .post(
            "/internal/v1/account/erase",
            &Actor::user("mod_e", "moderator"),
            &json!({"batch": 1}),
        )
        .await;
    assert_eq!(staff.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn trending_drops_counts_quietly_while_valkey_is_down(pool: PgPool) {
    let (h, faults) = Harness::with_faults(pool).await;
    let id = id_of(&h.create_ok(&Actor::user("quiet", "user"), &json!({})).await);
    faults.valkey.cut().await;
    let reply = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    faults.valkey.restore();
}

#[sqlx::test(migrations = false)]
async fn the_account_summary_counts_only_the_owners_things(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("sum_owner", "user");
    let other = Actor::user("sum_other", "user");
    h.create_ok(&owner, &json!({"title": "one"})).await;
    h.create_ok(&owner, &json!({"visibility": "private"})).await;
    let gone = id_of(&h.create_ok(&owner, &json!({"title": "gone"})).await);
    let theirs = id_of(&h.create_ok(&other, &json!({"title": "theirs"})).await);
    let deleted = h
        .post(
            &format!("/internal/v1/pastes/{gone}/delete"),
            &owner,
            &json!({"delete_token": null}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    let saved = h
        .post(
            &format!("/internal/v1/pastes/{theirs}/bookmark"),
            &owner,
            &json!({}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::NO_CONTENT, "{}", saved.text());
    collection(&h, &owner, "private").await;
    collection(&h, &other, "public").await;
    let summary = h.get("/internal/v1/account/summary", &owner).await;
    assert_eq!(summary.status, StatusCode::OK, "{}", summary.text());
    assert_eq!(
        summary.json(),
        json!({"pastes": 2, "saved": 1, "collections": 1})
    );
    let theirs_summary = h.get("/internal/v1/account/summary", &other).await.json();
    assert_eq!(
        theirs_summary,
        json!({"pastes": 1, "saved": 0, "collections": 1})
    );
    assert_eq!(
        h.get("/internal/v1/account/summary", &Actor::anon())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = false)]
async fn the_owner_alone_reads_keyring_entries_back_from_collection_items(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_keys", "user");
    let protected = id_of(&h.create_ok(&alice, &json!({"visibility": "private"})).await);
    let open = id_of(&h.create_ok(&alice, &json!({})).await);
    let shelf = collection(&h, &alice, "public").await;
    for paste in [&protected, &open] {
        let added = add(&h, &alice, &shelf, paste).await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    }
    let path = format!("/internal/v1/collections/{shelf}");
    let item_of = |reply: &Reply, paste: &str| {
        reply.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["paste_id"] == paste)
            .map(|item| item["paste"].clone())
    };
    let own = h.get(&path, &alice).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.text());
    let sealed = item_of(&own, &protected).unwrap();
    assert!(sealed["e2e_root"].is_string(), "{sealed}");
    assert_eq!(sealed["vault_entry"], Value::Null);
    assert_eq!(sealed["vault_version"], json!(0));
    let plain = item_of(&own, &open).unwrap();
    assert!(plain.get("e2e_root").is_none(), "{plain}");
    assert!(plain.get("vault_entry").is_none(), "{plain}");
    for viewer in [
        Actor::user("bob_keys", "user"),
        Actor::user("mod_keys", "moderator"),
        Actor::anon(),
    ] {
        let seen = h.get(&path, &viewer).await;
        assert_eq!(seen.status, StatusCode::OK, "{}", seen.text());
        for item in seen.json()["items"].as_array().unwrap() {
            assert!(item["paste"].get("e2e_root").is_none(), "{item}");
            assert!(item["paste"].get("vault_entry").is_none(), "{item}");
        }
    }
}
