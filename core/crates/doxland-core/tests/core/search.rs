use doxland_core::service::search::purpose;
use doxland_core::signature::percent_encode;
use doxland_store::{Keyset, encode_cursor};
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness};

fn segments(item: &Value) -> Vec<(String, String)> {
    item["snippet"]
        .as_array()
        .map(|segments| {
            segments
                .iter()
                .map(|pair| {
                    (
                        pair[0].as_str().unwrap().to_owned(),
                        pair[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[sqlx::test(migrations = false)]
async fn full_text_results_carry_marked_snippets_and_stable_cursors(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let filler = "lorem ipsum dolor sit amet ".repeat(20);
    for i in 0..5 {
        h.create_ok(
            &alice,
            &json!({
                "title": format!("deploy notes {i}"),
                "content": format!("{filler}the kubernetes rollout step {i} failed\u{202e}twice\n{filler}"),
                "syntax": "text"
            }),
        )
        .await;
    }
    h.create_ok(
        &alice,
        &json!({"title": "secret kubernetes", "visibility": "unlisted"}),
    )
    .await;
    let reader = Actor::anon();
    let page = h
        .get(
            "/internal/v1/search?q=kubernetes%20rollout&limit=2",
            &reader,
        )
        .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    let body = page.json();
    assert_eq!(body["mode"], "fts");
    assert_eq!(body["query"], "kubernetes rollout");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["match"], "fts");
        let segments = segments(item);
        assert!(segments.len() <= 16);
        assert!(
            segments
                .iter()
                .all(|(class, _)| class == "t" || class == "m")
        );
        let marks: Vec<&str> = segments
            .iter()
            .filter(|(class, _)| class == "m")
            .map(|(_, text)| text.as_str())
            .collect();
        assert!(!marks.is_empty() && marks.len() <= 3, "{marks:?}");
        assert!(
            marks
                .iter()
                .all(|m| m.eq_ignore_ascii_case("kubernetes") || m.eq_ignore_ascii_case("rollout"))
        );
        let text: String = segments.iter().map(|(_, t)| t.as_str()).collect();
        assert!(!text.contains('\u{202e}'));
        assert!(text.chars().count() <= 162);
        assert!(text.starts_with('…'));
    }
    let mut seen: Vec<Value> = items.iter().map(|item| item["id"].clone()).collect();
    let mut next = body["next"].as_str().map(ToOwned::to_owned);
    while let Some(cursor) = next {
        let page = h
            .get(
                &format!("/internal/v1/search?q=kubernetes%20rollout&limit=2&after={cursor}"),
                &reader,
            )
            .await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.text());
        for item in page.json()["items"].as_array().unwrap() {
            assert!(!seen.contains(&item["id"]));
            seen.push(item["id"].clone());
        }
        next = page.json()["next"].as_str().map(ToOwned::to_owned);
    }
    assert_eq!(seen.len(), 5);
}

#[sqlx::test(migrations = false)]
async fn search_inputs_and_cursors_are_strict(pool: PgPool) {
    let h = Harness::new(pool).await;
    let reader = Actor::anon();
    for bad in [
        "limit=0",
        "limit=51",
        "limit=05",
        "after=AAAAAAAAAAAAAAAAAAAA",
    ] {
        let reply = h
            .get(
                &format!("/internal/v1/search?q=hello%20world&{bad}"),
                &reader,
            )
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let v1 = encode_cursor(
        &h.state.cursor_key,
        &purpose("hello world", None),
        &Keyset {
            at: time::OffsetDateTime::now_utc(),
            id: "Ab3dE5gH9jK1".to_owned(),
        },
    )
    .unwrap();
    let reply = h
        .get(
            &format!("/internal/v1/search?q=hello%20world&after={v1}"),
            &reader,
        )
        .await;
    assert_eq!(reply.code(), "invalid_cursor");
    let reply = h
        .get("/internal/v1/search?q=hello%20world&limit=50", &reader)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["items"], json!([]));
    assert_eq!(reply.json()["next"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn scripts_without_spaces_and_misses_fall_back_to_titles(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    h.create_ok(
        &alice,
        &json!({"title": "東京の天気予報", "content": "晴れのち曇り\n", "syntax": "text"}),
    )
    .await;
    h.create_ok(
        &alice,
        &json!({"title": "configuration backup", "syntax": "text"}),
    )
    .await;
    let reader = Actor::anon();
    let query = percent_encode("天気");
    let reply = h
        .get(&format!("/internal/v1/search?q={query}"), &reader)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["mode"], "fuzzy");
    let items = reply.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["match"], "fuzzy");
    assert_eq!(items[0]["title"], "東京の天気予報");
    let reply = h
        .get("/internal/v1/search?q=configuraton%20backp", &reader)
        .await;
    assert_eq!(reply.json()["mode"], "fuzzy");
    assert_eq!(reply.json()["items"][0]["title"], "configuration backup");
}
