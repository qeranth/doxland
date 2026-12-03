use doxland_core::intel::{self, Slots, document_key};
use doxland_store::BlobHash;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, document_of, shown_lines};

const ENGLISH: &str = "The gardens were full of children running between the old trees.\n\
Everyone agreed that the summer had been warmer than usual, and the neighbours \
planned a long dinner outside on Saturday evening.\n";
const JSON_DATA: &str = "{\"name\": \"garden\", \"beds\": [1, 2, 3], \"open\": true}\n";

async fn stored_blob(h: &Harness, created: &Value) -> BlobHash {
    let hash: [u8; 32] = sqlx::query_scalar("SELECT blob_hash FROM core.pastes WHERE id = $1")
        .bind(id_of(created))
        .fetch_one(&h.pool)
        .await
        .unwrap();
    BlobHash(hash)
}

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

fn auto(content: &str) -> Value {
    json!({"syntax": "auto", "display": "auto", "content": content, "title": "notes"})
}

async fn view(h: &Harness, id: &str, query: &str) -> Value {
    let reply = h
        .get(
            &format!("/internal/v1/pastes/{id}/view{query}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()
}

async fn meta(h: &Harness, id: &str) -> Value {
    let reply = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()["paste"].clone()
}

async fn cached_document(h: &Harness, key: &str) -> Option<Vec<u8>> {
    h.state
        .valkey
        .get_bytes("test", &h.state.valkey.key(key))
        .await
        .unwrap()
}

async fn edit(h: &Harness, id: &str, actor: &Actor, base: i64, overrides: &Value) -> Value {
    let mut body = json!({
        "base_revision": base,
        "title": null,
        "content": null,
        "syntax": null,
        "display": null,
        "visibility": null,
        "expiry": "keep",
        "message": "",
        "e2e": null
    });
    for (key, value) in overrides.as_object().unwrap() {
        body[key] = value.clone();
    }
    let reply = h
        .post(&format!("/internal/v1/pastes/{id}/revisions"), actor, &body)
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()
}

#[sqlx::test(migrations = false)]
async fn plain_pastes_are_analysed_on_create_and_reuse_the_blob_analysis(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let created = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    let paste = &created["paste"];
    assert_eq!(paste["display"], "auto");
    assert_eq!(paste["kind"], "text");
    assert_eq!(paste["lang"], "en");
    assert_eq!(paste["dir"], "ltr");
    assert_eq!(paste["syntax"], "text");
    assert_eq!(paste["syntax_detected"], false);
    assert!(created["detection"].is_null());
    let hash = stored_blob(&h, &created).await;
    let rows = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM core.blob_intel WHERE blob_hash = $1")
            .bind(hash.0)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(rows().await, 1);
    let twin = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    assert_eq!(twin["paste"]["kind"], "text");
    assert_eq!(rows().await, 1);
    let config: String = sqlx::query_scalar("SELECT search_config FROM core.pastes WHERE id = $1")
        .bind(id_of(&created))
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(config, "english");
    let data = h.create_ok(&Actor::anon(), &auto(JSON_DATA)).await;
    assert_eq!(data["paste"]["kind"], "data");
    assert_eq!(data["paste"]["syntax"], "json");
    assert_eq!(data["paste"]["syntax_detected"], true);
    let shown = view(&h, &id_of(&data), "").await;
    assert_eq!(shown["content"]["view"], "auto");
    assert_eq!(document_of(&shown["content"])["kind"], "data");
}

#[sqlx::test(migrations = false)]
async fn display_and_syntax_combinations_answer_their_field_codes(pool: PgPool) {
    let h = Harness::new(pool).await;
    for (overrides, field, code) in [
        (
            json!({"display": "text", "syntax": "python"}),
            "syntax",
            "conflicts_display",
        ),
        (
            json!({"display": "auto", "syntax": "rust"}),
            "syntax",
            "conflicts_display",
        ),
        (
            json!({"display": "html", "syntax": "text"}),
            "display",
            "unknown_display",
        ),
        (
            json!({"display": null, "syntax": "text"}),
            "display",
            "required",
        ),
        (
            json!({"display": "code", "syntax": "text", "encrypted": true, "title": ""}),
            "display",
            "encrypted_requires_auto",
        ),
    ] {
        let reply = h.create(&Actor::anon(), &overrides).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{overrides}"
        );
        assert_eq!(
            reply.json()["error"]["fields"][field],
            json!([code]),
            "{overrides} {}",
            reply.text()
        );
    }
    let text = h
        .create_ok(
            &Actor::anon(),
            &json!({"display": "text", "syntax": "auto", "content": "fn main() {}\n"}),
        )
        .await;
    assert_eq!(
        (&text["paste"]["display"], &text["paste"]["syntax"]),
        (&json!("text"), &json!("text"))
    );
    let plain_code = h
        .create_ok(
            &Actor::anon(),
            &json!({"display": "code", "syntax": "text"}),
        )
        .await;
    assert_eq!(plain_code["paste"]["display"], "code");
    let shown = view(&h, &id_of(&plain_code), "").await;
    let block = &document_of(&shown["content"])["blocks"][0];
    assert_eq!(
        (&block["type"], &block["lang"]),
        (&json!("code"), &json!("text"))
    );
    for (syntax, display, ip) in [
        ("rust", "code", "203.0.113.80"),
        ("text", "auto", "203.0.113.86"),
        ("auto", "auto", "203.0.113.87"),
    ] {
        let reply = h
            .public(
                Method::POST,
                "/api/v1/pastes",
                ip,
                None,
                Some(&crate::common::paste_body(&json!({"syntax": syntax}))),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
        assert_eq!(reply.json()["paste"]["display"], display, "{syntax}");
    }
}

#[sqlx::test(migrations = false)]
async fn edits_rerun_the_engine_and_display_is_a_change_of_its_own(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("gardener", "user");
    let created = h.create_ok(&owner, &auto(ENGLISH)).await;
    let id = id_of(&created);
    let to_data = edit(&h, &id, &owner, 1, &json!({"content": JSON_DATA})).await;
    assert_eq!(to_data["paste"]["kind"], "data");
    assert_eq!(to_data["paste"]["syntax"], "json");
    assert_eq!(
        to_data["paste"]["revision_changes"],
        json!(["content", "syntax"])
    );
    let to_code = edit(
        &h,
        &id,
        &owner,
        2,
        &json!({"display": "code", "syntax": "rust"}),
    )
    .await;
    assert_eq!(
        to_code["paste"]["revision_changes"],
        json!(["syntax", "display"])
    );
    assert_eq!(to_code["paste"]["kind"], "data");
    let back = edit(&h, &id, &owner, 3, &json!({"display": "auto"})).await;
    assert_eq!(back["paste"]["display"], "auto");
    assert_eq!(back["paste"]["syntax"], "json");
    assert_eq!(
        back["paste"]["revision_changes"],
        json!(["syntax", "display"])
    );
    for overrides in [
        json!({"base_revision": 4, "display": "text", "syntax": "python"}),
        json!({"base_revision": 4, "syntax": "python"}),
    ] {
        let mut body = json!({
            "title": null, "content": null, "syntax": null, "display": null, "visibility": null,
            "expiry": "keep", "message": "", "e2e": null
        });
        for (key, value) in overrides.as_object().unwrap() {
            body[key] = value.clone();
        }
        let reply = h
            .post(
                &format!("/internal/v1/pastes/{id}/revisions"),
                &owner,
                &body,
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{overrides}"
        );
        assert_eq!(
            reply.json()["error"]["fields"]["syntax"],
            json!(["conflicts_display"])
        );
    }
    let history = h
        .get(&format!("/internal/v1/pastes/{id}/revisions"), &owner)
        .await
        .json();
    let displays: Vec<&str> = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["display"].as_str().unwrap())
        .collect();
    assert_eq!(displays, ["auto", "code", "auto", "auto"]);
    let old = h
        .get(
            &format!("/internal/v1/pastes/{id}/revisions/3/view"),
            &owner,
        )
        .await;
    assert_eq!(old.status, StatusCode::OK, "{}", old.text());
    assert_eq!(old.json()["content"]["view"], "code");
    assert_eq!(old.json()["revision"]["display"], "code");
}

#[sqlx::test(migrations = false)]
async fn encrypted_pastes_are_never_analysed_on_the_server(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let (_, envelope) = crate::common::sealed_envelope(3, "a secret note", None);
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"encrypted": true, "content": envelope, "syntax": "auto", "title": ""}),
        )
        .await;
    let id = id_of(&created);
    let paste = &created["paste"];
    assert_eq!(paste["display"], "auto");
    assert!(paste["kind"].is_null() && paste["lang"].is_null() && paste["dir"].is_null());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM core.blob_intel")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let report = intel::backfill(&h.state).await.unwrap();
    assert_eq!(report.handled, 0);
    let shown = view(&h, &id, "?as=code").await;
    assert_eq!(shown["content"]["mode"], "encrypted");
    let public = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            "203.0.113.81",
            None,
            None,
        )
        .await;
    assert_eq!(public.status, StatusCode::OK, "{}", public.text());
    assert!(public.json()["stats"].is_null());
    assert!(public.json()["paste"]["kind"].is_null());
}

#[sqlx::test(migrations = false)]
async fn large_pastes_are_analysed_by_the_backfill(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let big = "plain words in a long note about the garden\n".repeat(7_000);
    assert!(big.len() > intel::SYNC_BYTES);
    let created = h.create_ok(&Actor::anon(), &auto(&big)).await;
    let id = id_of(&created);
    assert!(created["paste"]["kind"].is_null());
    assert_eq!(created["paste"]["syntax"], "text");
    let broken = h
        .create_ok(&Actor::anon(), &auto(&format!("{big}broken\n")))
        .await;
    let corrupted = sqlx::query(
        "UPDATE core.blobs SET data = decode(repeat('00', stored_bytes), 'hex') \
         WHERE storage = 'inline' AND hash = (SELECT blob_hash FROM core.pastes WHERE id = $1)",
    )
    .bind(id_of(&broken))
    .execute(&pool)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(corrupted, 1);
    let report = intel::backfill(&h.state).await.unwrap();
    assert_eq!((report.handled, report.corrupt), (2, 1));
    assert_eq!(report.applied + report.cached, 1);
    assert_eq!(report.backlog, 1);
    let analysed = meta(&h, &id).await;
    assert_eq!(analysed["kind"], "text");
    assert!(analysed["lang"].is_string() && analysed["dir"] == "ltr");
    let again = intel::backfill(&h.state).await.unwrap();
    assert_eq!((again.handled, again.corrupt, again.backlog), (1, 1, 1));
    let public = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            "203.0.113.82",
            None,
            None,
        )
        .await
        .json();
    assert_eq!(public["stats"]["lines"], 7_000);
    assert_eq!(public["paste"]["kind"], "text");
}

#[sqlx::test(migrations = false)]
async fn without_analysis_slots_pastes_are_deferred_and_shown_plain(pool: PgPool) {
    let h = Harness::with_slots(pool, Slots::new(0, 0)).await;
    let created = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    assert!(created["paste"]["kind"].is_null());
    let id = id_of(&created);
    let shown = view(&h, &id, "").await;
    let document = document_of(&shown["content"]);
    assert_eq!(document["degraded"], "plain");
    assert_eq!(shown_lines(&shown["content"]).len(), 2);
    let hash = stored_blob(&h, &created).await;
    let key = document_key(&hash, doxland_intel::View::Auto, None, None);
    assert!(cached_document(&h, &key).await.is_none());
}

#[sqlx::test(migrations = false)]
async fn documents_are_cached_by_blob_view_syntax_hint_and_engine(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    let id = id_of(&created);
    let hash = stored_blob(&h, &created).await;
    let first = view(&h, &id, "").await;
    let key = document_key(&hash, doxland_intel::View::Auto, None, None);
    assert!(cached_document(&h, &key).await.is_some());
    let code = view(&h, &id, "?as=code").await;
    assert_eq!(code["content"]["view"], "code");
    let code_key = document_key(&hash, doxland_intel::View::Code, None, None);
    assert!(cached_document(&h, &code_key).await.is_some());
    h.state
        .valkey
        .set_bytes_ex("test", &h.state.valkey.key(&key), b"not a document", 60)
        .await
        .unwrap();
    let again = view(&h, &id, "").await;
    assert_eq!(again["content"], first["content"]);
    let forged = zstd::bulk::compress(
        br#"{"v":1,"engine":1,"view":"auto","kind":"text","html":"<script>"}"#,
        3,
    )
    .unwrap();
    h.state
        .valkey
        .set_bytes_ex("test", &h.state.valkey.key(&key), &forged, 60)
        .await
        .unwrap();
    let refused = view(&h, &id, "").await;
    assert_eq!(refused["content"], first["content"]);
    assert_ne!(
        cached_document(&h, &key).await.unwrap(),
        forged,
        "a refused entry is replaced"
    );
    let burn = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "auto", "display": "auto", "content": "burn words\n", "burn_after_read": true, "comments_enabled": false}),
        )
        .await;
    let owner = Actor::user("keeper", "user");
    let kept = h
        .create_ok(
            &owner,
            &json!({"syntax": "auto", "display": "auto", "content": "kept words\n", "max_views": 3, "comments_enabled": false}),
        )
        .await;
    let consumed = h
        .post(
            &format!("/internal/v1/pastes/{}/consume", id_of(&burn)),
            &Actor::anon(),
            &json!({"unlock_token": null, "grant": null, "as": "text"}),
        )
        .await;
    assert_eq!(consumed.status, StatusCode::OK, "{}", consumed.text());
    assert_eq!(consumed.json()["content"]["mode"], "encrypted");
    let read = h
        .post(
            &format!("/internal/v1/pastes/{}/consume", id_of(&kept)),
            &owner,
            &json!({"unlock_token": null, "grant": null, "as": null}),
        )
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    for (content, created) in [("burn", &burn), ("kept", &kept)] {
        let hash = stored_blob(&h, created).await;
        for view in [doxland_intel::View::Auto, doxland_intel::View::Text] {
            let key = document_key(&hash, view, None, None);
            assert!(cached_document(&h, &key).await.is_none(), "{content}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_paste_is_still_delivered_when_its_statistics_cannot_be_read(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "auto", "display": "auto", "content": ENGLISH}),
        )
        .await;
    let id = id_of(&created);
    let corrupted = sqlx::query(
        "UPDATE core.blob_intel SET stats = '{\"bytes\": \"many\"}'::jsonb WHERE blob_hash = $1",
    )
    .bind(stored_blob(&h, &created).await.0)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(corrupted.rows_affected(), 1);
    let read = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            "203.0.113.52",
            None,
            None,
        )
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text());
    let body = read.json();
    assert_eq!(body["content"], ENGLISH);
    assert!(body["stats"].is_null());
}

#[sqlx::test(migrations = false)]
async fn ephemeral_pastes_never_reveal_their_kind(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("alice_01", "user");
    for extra in [
        json!({"burn_after_read": true, "comments_enabled": false}),
        json!({"max_views": 3, "comments_enabled": false}),
    ] {
        let mut body = auto(ENGLISH);
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let created = h.create_ok(&owner, &body).await;
        assert!(created["paste"]["kind"].is_null(), "{extra}");
        assert_eq!(created["paste"]["encrypted"], true, "{extra}");
    }
}

#[sqlx::test(migrations = false)]
async fn view_selection_is_validated(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("viewer", "user");
    let created = h.create_ok(&owner, &auto(ENGLISH)).await;
    let id = id_of(&created);
    for bad in ["html", "CODE", "auto%20", "plain"] {
        let reply = h
            .get(&format!("/internal/v1/pastes/{id}/view?as={bad}"), &owner)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
        let revision = h
            .get(
                &format!("/internal/v1/pastes/{id}/revisions/1/view?as={bad}"),
                &owner,
            )
            .await;
        assert_eq!(revision.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let code = view(&h, &id, "?as=code").await;
    let document = document_of(&code["content"]);
    assert_eq!(document["blocks"].as_array().unwrap().len(), 1);
    assert_eq!(document["blocks"][0]["source"], "whole");
    let revision = h
        .get(
            &format!("/internal/v1/pastes/{id}/revisions/1/view?as=text"),
            &owner,
        )
        .await;
    assert_eq!(revision.json()["content"]["view"], "text");
    let burn = h
        .create_ok(
            &Actor::anon(),
            &json!({"syntax": "auto", "display": "auto", "content": "once\n", "burn_after_read": true, "comments_enabled": false}),
        )
        .await;
    for body in [
        json!({"unlock_token": null, "grant": null, "as": "html"}),
        json!({"unlock_token": null, "grant": null}),
        json!({"unlock_token": null, "grant": null, "as": 1}),
    ] {
        let reply = h
            .post(
                &format!("/internal/v1/pastes/{}/consume", id_of(&burn)),
                &Actor::anon(),
                &body,
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

#[sqlx::test(migrations = false)]
async fn the_archive_filters_by_kind_with_cursors_bound_to_the_kind(pool: PgPool) {
    let h = Harness::new(pool).await;
    for n in 0..3 {
        h.create_ok(&Actor::anon(), &auto(&format!("{ENGLISH}note {n}\n")))
            .await;
    }
    h.create_ok(&Actor::anon(), &auto(JSON_DATA)).await;
    let first = h
        .get("/internal/v1/archive?kind=text&limit=2", &Actor::anon())
        .await
        .json();
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert!(
        first["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["kind"] == "text")
    );
    let next = first["next"].as_str().unwrap();
    let second = h
        .get(
            &format!("/internal/v1/archive?kind=text&limit=2&after={next}"),
            &Actor::anon(),
        )
        .await
        .json();
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    for query in [format!("kind=data&after={next}"), format!("after={next}")] {
        let reply = h
            .get(&format!("/internal/v1/archive?{query}"), &Actor::anon())
            .await;
        assert_eq!(reply.code(), "invalid_cursor", "{query}");
    }
    let unfiltered = h
        .get("/internal/v1/archive?limit=1", &Actor::anon())
        .await
        .json();
    let plain_next = unfiltered["next"].as_str().unwrap();
    let crossed = h
        .get(
            &format!("/internal/v1/archive?kind=text&after={plain_next}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(crossed.code(), "invalid_cursor");
    for bad in ["person", "TEXT", "code,text"] {
        let reply = h
            .get(&format!("/internal/v1/archive?kind={bad}"), &Actor::anon())
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let public = h
        .public(
            Method::GET,
            "/api/v1/pastes?kind=data",
            "203.0.113.83",
            None,
            None,
        )
        .await
        .json();
    let items = public["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "data");
}

#[sqlx::test(migrations = false)]
async fn search_matches_each_paste_in_its_language_and_filters_by_kind(pool: PgPool) {
    let h = Harness::new(pool).await;
    let english = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    h.create_ok(&Actor::anon(), &auto(JSON_DATA)).await;
    let mut cjk = auto("東京の天気はとても良いです。今日は散歩に行きました。\n");
    cjk["title"] = json!("東京の天気メモ");
    let cjk = h.create_ok(&Actor::anon(), &cjk).await;
    let stemmed = h
        .get("/internal/v1/search?q=runs%20garden", &Actor::anon())
        .await
        .json();
    assert_eq!(stemmed["mode"], "fts");
    assert_eq!(stemmed["items"][0]["id"], english["paste"]["id"]);
    let filtered = h
        .get("/internal/v1/search?q=garden&kind=data", &Actor::anon())
        .await
        .json();
    let ids: Vec<&Value> = filtered["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["id"])
        .collect();
    assert!(!ids.contains(&&english["paste"]["id"]));
    let bigram = h
        .get("/internal/v1/search?q=%E6%9D%B1%E4%BA%AC", &Actor::anon())
        .await
        .json();
    assert_eq!(bigram["mode"], "fuzzy");
    assert_eq!(bigram["items"][0]["id"], cjk["paste"]["id"]);
    for n in 0..3 {
        h.create_ok(&Actor::anon(), &auto(&format!("{ENGLISH}walnut {n}\n")))
            .await;
    }
    let page = h
        .get(
            "/internal/v1/search?q=walnut&kind=text&limit=1",
            &Actor::anon(),
        )
        .await
        .json();
    let next = page["next"].as_str().unwrap();
    let crossed = h
        .get(
            &format!("/internal/v1/search?q=walnut&kind=code&after={next}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(crossed.code(), "invalid_cursor");
    let unfiltered = h
        .get(
            &format!("/internal/v1/search?q=walnut&after={next}"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(unfiltered.code(), "invalid_cursor");
    let bad = h
        .get("/internal/v1/search?q=walnut&kind=leak", &Actor::anon())
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn statistics_count_recent_public_pastes_by_kind(pool: PgPool) {
    let h = Harness::new(pool).await;
    h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    h.create_ok(&Actor::anon(), &auto(JSON_DATA)).await;
    h.create_ok(&Actor::anon(), &auto(&"pending words\n".repeat(20_000)))
        .await;
    let stats = h
        .get("/internal/v1/stats/public", &Actor::anon())
        .await
        .json();
    let kinds: Vec<(&str, i64)> = stats["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["kind"].as_str().unwrap(),
                entry["pastes"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("text", 1),
            ("code", 0),
            ("mixed", 0),
            ("data", 1),
            ("log", 0),
            ("diff", 0),
            ("markdown", 0),
            ("art", 0)
        ]
    );
    assert_eq!(stats["kinds_pending"], 1);
    let public = h
        .public(Method::GET, "/api/v1/stats", "203.0.113.84", None, None)
        .await
        .json();
    assert_eq!(public["kinds"], stats["kinds"]);
    assert_eq!(public["kinds_pending"], 1);
}

#[sqlx::test(migrations = false)]
async fn the_scanner_receives_the_kind_of_the_served_revision(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("scanned", "user");
    let created = h.create_ok(&owner, &auto(JSON_DATA)).await;
    let id = id_of(&created);
    edit(&h, &id, &owner, 1, &json!({"content": ENGLISH})).await;
    let current = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}"),
            &Actor::scanner(),
        )
        .await
        .json();
    assert_eq!(current["kind"], "text");
    let older = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}?revision=1"),
            &Actor::scanner(),
        )
        .await
        .json();
    assert_eq!(older["kind"], "data");
}

#[sqlx::test(migrations = false)]
async fn public_reads_carry_display_kind_language_direction_and_stats(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &auto(ENGLISH)).await;
    let id = id_of(&created);
    let reply = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            "203.0.113.85",
            None,
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    for (field, value) in [
        ("display", "auto"),
        ("kind", "text"),
        ("lang", "en"),
        ("dir", "ltr"),
    ] {
        assert_eq!(body["paste"][field], value, "{field}");
    }
    let stats = &body["stats"];
    assert_eq!(stats["lines"], 2);
    assert_eq!(stats["bytes"], ENGLISH.len());
    assert!(stats["words"].as_u64().unwrap() > 20);
    assert!(stats["reading_seconds"].as_u64().unwrap() > 0);
    let listed = h
        .public(Method::GET, "/api/v1/pastes", "203.0.113.85", None, None)
        .await
        .json();
    assert_eq!(listed["items"][0]["kind"], "text");
    assert!(listed["items"][0].get("stats").is_none());
}

#[sqlx::test(migrations = false)]
async fn views_after_an_edit_never_serve_the_old_kind_or_document(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("racer_two", "user");
    let created = h.create_ok(&owner, &auto(ENGLISH)).await;
    let id = id_of(&created);
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let router = h.internal.clone();
            let target = format!("/internal/v1/pastes/{id}/view");
            tokio::spawn(async move {
                let reader = Actor::anon();
                for _ in 0..40 {
                    let signing =
                        crate::common::Signing::new(Method::GET, &target, &reader, Vec::new());
                    let reply = Harness::send(&router, signing.request()).await;
                    assert_eq!(reply.status, StatusCode::OK);
                }
            })
        })
        .collect();
    let rounds = [
        (JSON_DATA, "data"),
        (ENGLISH, "text"),
        (JSON_DATA, "data"),
        (ENGLISH, "text"),
    ];
    for (round, (content, kind)) in rounds.iter().enumerate() {
        let base = i64::try_from(round).unwrap() + 1;
        let edited = edit(&h, &id, &owner, base, &json!({"content": content})).await;
        assert_eq!(edited["paste"]["kind"], *kind);
        let shown = view(&h, &id, "").await;
        assert_eq!(shown["paste"]["kind"], *kind);
        assert_eq!(shown["paste"]["revision"], base + 1);
        assert_eq!(document_of(&shown["content"])["kind"], *kind);
        assert_eq!(
            shown_lines(&shown["content"]).concat(),
            content.replace('\n', "")
        );
    }
    for reader in readers {
        reader.await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn the_backfill_and_an_edit_at_once_leave_the_edited_analysis(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("racer_three", "user");
    for round in 0..4 {
        let big = format!("{round} long pending words in a note\n").repeat(9_000);
        let created = h.create_ok(&owner, &auto(&big)).await;
        let id = id_of(&created);
        let state = h.state.clone();
        let run = tokio::spawn(async move { intel::backfill(&state).await.unwrap() });
        let edited = edit(&h, &id, &owner, 1, &json!({"content": JSON_DATA})).await;
        run.await.unwrap();
        assert_eq!(edited["paste"]["kind"], "data");
        let after = meta(&h, &id).await;
        assert_eq!(after["kind"], "data", "{round}");
        assert_eq!(after["syntax"], "json");
    }
}
