use doxland_store::Rank;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, Reply};

const FAMILIES: [&str; 5] = ["secret", "link", "spam", "pii", "title"];

async fn scan(h: &Harness, id: &str) -> Value {
    let reply = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}"),
            &Actor::scanner(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()
}

async fn verdict(h: &Harness, target: &Value, overrides: &Value) -> Reply {
    let mut body = json!({
        "paste_id": target["paste_id"],
        "revision": target["revision"],
        "blob_hash": target["blob_hash"],
        "title_tag": target["title_tag"],
        "ruleset": "2026.11.3",
        "outcome": "clean",
        "findings": 0,
        "families": FAMILIES,
    });
    if let (Some(into), Some(from)) = (body.as_object_mut(), overrides.as_object()) {
        for (key, value) in from {
            into.insert(key.clone(), value.clone());
        }
    }
    h.post("/internal/v1/scanner/verdicts", &Actor::scanner(), &body)
        .await
}

async fn facts(h: &Harness, ids: &[&str]) -> Vec<Value> {
    let reply = h
        .post(
            "/internal/v1/channel/facts",
            &Actor::announcer(),
            &json!({"paste_ids": ids}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()["items"].as_array().unwrap().clone()
}

fn members(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

#[sqlx::test(migrations = false)]
async fn the_announcer_reads_the_feed_and_fresh_facts(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::ranked("alice_01", Rank::Elite);
    let public = h
        .create_ok(
            &alice,
            &json!({"title": "nginx notes", "content": "listen 80;\n"}),
        )
        .await;
    let id = public["paste"]["id"].as_str().unwrap().to_owned();
    let unlisted = h
        .create_ok(
            &alice,
            &json!({"title": "hidden title", "visibility": "unlisted"}),
        )
        .await;
    let quiet = unlisted["paste"]["id"].as_str().unwrap().to_owned();
    let feed = h
        .get(
            "/internal/v1/channel/feed?after=0&limit=10",
            &Actor::announcer(),
        )
        .await;
    assert_eq!(feed.status, StatusCode::OK, "{}", feed.text());
    let body = feed.json();
    assert_eq!(body["gap"], false);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["cause"], "rank");
    assert_eq!(items[0]["user_id"], alice.id().as_str());
    assert_eq!(items[0]["paste_id"], Value::Null);
    assert_eq!(items[1]["paste_id"], id.as_str());
    assert_eq!(items[1]["cause"], "created");
    assert_eq!(items[1]["user_id"], Value::Null);
    assert!(items[1]["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(body["tail"], items[1]["seq"]);
    for bad in [
        "/internal/v1/channel/feed",
        "/internal/v1/channel/feed?after=-1",
        "/internal/v1/channel/feed?after=01",
        "/internal/v1/channel/feed?after=0&limit=0",
        "/internal/v1/channel/feed?after=0&limit=501",
        "/internal/v1/channel/feed?after=0&extra=1",
    ] {
        assert_eq!(
            h.get(bad, &Actor::announcer()).await.status,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    let missing = "NotThere0001";
    let found = facts(&h, &[&id, &quiet, missing]).await;
    let first = &found[0];
    assert_eq!(first["exists"], true);
    assert_eq!(first["title"], "nginx notes");
    assert_eq!(first["status"], "active");
    assert_eq!(first["verdict"], "pending");
    assert_eq!(first["author"]["username"], "alice_01");
    assert_eq!(first["author"]["rank"], "elite");
    assert_eq!(first["author"]["banned"], false);
    assert_eq!(first["blocking_flags"], json!([]));
    assert_eq!(
        (&first["photos"], &first["photos_held"]),
        (&json!(0), &json!(0))
    );
    let tag = first["network_tag"].as_str().unwrap();
    assert_eq!(tag.len(), 16);
    assert!(tag.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    assert_eq!(
        members(first),
        [
            "author",
            "blocking_flags",
            "burn_after_read",
            "created_at",
            "encrypted",
            "exists",
            "expires_at",
            "has_password",
            "kind",
            "lang",
            "line_count",
            "max_views",
            "network_tag",
            "open_reports",
            "paste_id",
            "photos",
            "photos_held",
            "purpose",
            "revision",
            "severe_reports",
            "size_bytes",
            "status",
            "suppressed",
            "title",
            "verdict",
            "visibility"
        ]
    );
    assert_eq!(found[1]["title"], "");
    assert_eq!(found[1]["size_bytes"], Value::Null);
    assert_eq!(found[1]["visibility"], "unlisted");
    assert_eq!(found[2]["exists"], false);
    assert_eq!(found[2]["paste_id"], missing);
    assert!(
        found[2]
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| matches!(key.as_str(), "paste_id" | "exists") || value.is_null())
    );
    for bad in [
        json!({"paste_ids": []}),
        json!({"paste_ids": [id, id]}),
        json!({"paste_ids": ["bad"]}),
        json!({"paste_ids": (0..101).map(|n| format!("Id{n:010}")).collect::<Vec<_>>()}),
        json!({"ids": [id]}),
    ] {
        assert_eq!(
            h.post("/internal/v1/channel/facts", &Actor::announcer(), &bad)
                .await
                .status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }
    let recent = h
        .get(
            &format!(
                "/internal/v1/channel/recent?since={}&limit=10",
                doxland_core::timefmt::seconds(
                    time::OffsetDateTime::now_utc() - time::Duration::hours(1)
                )
            ),
            &Actor::announcer(),
        )
        .await;
    assert_eq!(recent.status, StatusCode::OK, "{}", recent.text());
    assert_eq!(recent.json()["items"][0]["paste_id"], id.as_str());
    assert_eq!(recent.json()["items"].as_array().unwrap().len(), 1);
    for since in [
        time::OffsetDateTime::now_utc() - time::Duration::hours(49),
        time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    ] {
        let target = format!(
            "/internal/v1/channel/recent?since={}",
            doxland_core::timefmt::seconds(since)
        );
        assert_eq!(
            h.get(&target, &Actor::announcer()).await.status,
            StatusCode::BAD_REQUEST
        );
    }
}

#[sqlx::test(migrations = false)]
async fn verdicts_gate_on_live_content_and_reach_the_facts(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::ranked("alice_01", Rank::Elite);
    let created = h
        .create_ok(
            &alice,
            &json!({"title": "release notes", "content": "v1\n"}),
        )
        .await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let target = scan(&h, &id).await;
    assert_eq!(target["title"], "release notes");
    let title_tag = target["title_tag"].as_str().unwrap();
    assert_eq!(title_tag.len(), 64);
    assert_ne!(
        title_tag,
        "03fffb8510e0e948bc68ba8efb893d63695f7dd5ec998f6710d9635afee14b53"
    );
    assert_eq!(target["content_tag"].as_str().unwrap().len(), 64);
    let twin = h
        .create_ok(
            &alice,
            &json!({"title": "release notes", "content": "v1\n"}),
        )
        .await;
    let twin_target = scan(&h, twin["paste"]["id"].as_str().unwrap()).await;
    assert_ne!(twin_target["title_tag"], target["title_tag"]);
    assert_ne!(twin_target["blob_hash"], target["blob_hash"]);
    assert_eq!(twin_target["content_tag"], target["content_tag"]);
    let stored = verdict(&h, &target, &json!({})).await;
    assert_eq!(stored.status, StatusCode::OK, "{}", stored.text());
    assert_eq!(stored.json(), json!({"stored": true}));
    assert_eq!(facts(&h, &[&id]).await[0]["verdict"], "clean");
    for overrides in [
        json!({"outcome": "flagged"}),
        json!({"findings": 2}),
        json!({"families": ["secret"]}),
        json!({"outcome": "incomplete"}),
        json!({"ruleset": "latest"}),
        json!({"revision": 101}),
        json!({"families": ["secret", "secret", "link", "spam", "pii"]}),
        json!({"title_tag": "AB".repeat(32)}),
    ] {
        assert_eq!(
            verdict(&h, &target, &overrides).await.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{overrides}"
        );
    }
    let stale = verdict(&h, &target, &json!({"title_tag": twin_target["title_tag"]})).await;
    assert_eq!(stale.code(), "stale_blob");
    let unknown = verdict(&h, &target, &json!({"paste_id": "NotThere0001"})).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let refused = h
        .post(
            "/internal/v1/scanner/verdicts",
            &Actor::announcer(),
            &json!({}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let incomplete = verdict(
        &h,
        &target,
        &json!({"ruleset": "2026.11.4", "outcome": "incomplete", "families": ["secret", "link"]}),
    )
    .await;
    assert_eq!(incomplete.status, StatusCode::OK);
    assert_eq!(facts(&h, &[&id]).await[0]["verdict"], "incomplete");
}

#[sqlx::test(migrations = false)]
async fn staff_suppress_and_restrict_and_the_panel_shows_it(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::ranked("alice_01", Rank::Rich);
    let created = h.create_ok(&alice, &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let moderator = Actor::ranked_with(Uuid::now_v7(), "mod_ayse", "moderator", Rank::None);
    let suppress = format!("/internal/v1/mod/channel/pastes/{id}/suppress");
    let unsuppress = format!("/internal/v1/mod/channel/pastes/{id}/unsuppress");
    assert_eq!(
        h.post(&suppress, &alice, &json!({"reason": "x"}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.post(&suppress, &moderator, &json!({})).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let done = h
        .post(
            &suppress,
            &moderator,
            &json!({"reason": "not for the channel"}),
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert_eq!(done.json(), json!({"suppressed": true}));
    assert_eq!(
        h.post(&suppress, &moderator, &json!({"reason": "again"}))
            .await
            .code(),
        "duplicate"
    );
    let detail = h
        .get(&format!("/internal/v1/mod/pastes/{id}"), &moderator)
        .await;
    assert_eq!(
        detail.json()["paste"]["channel"],
        json!({"suppressed": true, "verdict": "pending"})
    );
    assert_eq!(detail.json()["paste"]["owner_rank"], "rich");
    assert_eq!(facts(&h, &[&id]).await[0]["suppressed"], true);
    let lifted = h
        .post(&unsuppress, &moderator, &json!({"reason": "fine"}))
        .await;
    assert_eq!(lifted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        h.post(&unsuppress, &moderator, &json!({"reason": "fine"}))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let user = alice.id();
    let restrict = h
        .post(
            "/internal/v1/mod/channel/restrictions",
            &moderator,
            &json!({"user_id": user, "reason": "flooding", "expires_at": null}),
        )
        .await;
    assert_eq!(restrict.status, StatusCode::CREATED, "{}", restrict.text());
    let restriction = restrict.json()["restriction"].clone();
    assert_eq!(restriction["user_id"], user.as_str());
    assert_eq!(restriction["lifted_at"], Value::Null);
    assert_eq!(
        h.post(
            "/internal/v1/mod/channel/restrictions",
            &moderator,
            &json!({"user_id": user, "reason": "again", "expires_at": null}),
        )
        .await
        .code(),
        "duplicate"
    );
    for bad in [
        json!({"user_id": user, "reason": "", "expires_at": null}),
        json!({"user_id": "nope", "reason": "x", "expires_at": null}),
        json!({"user_id": user.to_uppercase(), "reason": "x", "expires_at": null}),
        json!({"user_id": user, "reason": "x", "expires_at": "2000-01-01T00:00:00Z"}),
        json!({"user_id": user, "reason": "x"}),
    ] {
        assert_eq!(
            h.post("/internal/v1/mod/channel/restrictions", &moderator, &bad)
                .await
                .status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }
    assert_eq!(facts(&h, &[&id]).await[0]["author"]["restricted"], true);
    let listed = h
        .get("/internal/v1/mod/channel/restrictions?limit=10", &moderator)
        .await;
    assert_eq!(listed.json()["items"][0]["id"], restriction["id"]);
    let of_user = h
        .get(
            &format!("/internal/v1/mod/channel/users/{user}"),
            &moderator,
        )
        .await;
    assert_eq!(of_user.json()["restriction"]["id"], restriction["id"]);
    let stats = h.get("/internal/v1/mod/stats", &moderator).await;
    assert_eq!(stats.json()["channel_restrictions"], 1);
    let rid = restriction["id"].as_str().unwrap();
    let lift = h
        .post(
            &format!("/internal/v1/mod/channel/restrictions/{rid}/lift"),
            &moderator,
            &json!({"reason": "calm"}),
        )
        .await;
    assert_eq!(lift.status, StatusCode::OK, "{}", lift.text());
    assert!(lift.json()["restriction"]["lifted_at"].is_string());
    assert_eq!(
        h.post(
            &format!("/internal/v1/mod/channel/restrictions/{rid}/lift"),
            &moderator,
            &json!({"reason": "again"}),
        )
        .await
        .code(),
        "invalid_transition"
    );
    let none = h
        .get(
            &format!("/internal/v1/mod/channel/users/{user}"),
            &moderator,
        )
        .await;
    assert_eq!(none.json(), json!({"restriction": null}));
    let unknown = Uuid::now_v7();
    assert_eq!(
        h.post(
            &format!("/internal/v1/mod/channel/restrictions/{unknown}/lift"),
            &moderator,
            &json!({"reason": "x"}),
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let feed = h
        .get("/internal/v1/channel/feed?after=0", &Actor::announcer())
        .await
        .json();
    let causes: Vec<&str> = feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["cause"].as_str().unwrap())
        .collect();
    assert_eq!(
        causes,
        [
            "rank",
            "created",
            "suppression",
            "suppression",
            "restriction",
            "restriction"
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn rank_never_changes_lists_order_or_announcement_facts(pool: PgPool) {
    let h = Harness::new(pool).await;
    let authors = [
        Actor::plain("plain_01"),
        Actor::ranked("rich_01", Rank::Rich),
        Actor::ranked("elite_01", Rank::Elite),
        Actor::anon(),
    ];
    let mut ids = Vec::new();
    for author in &authors {
        let created = h
            .create_ok(
                author,
                &json!({"title": "same words", "content": "kernel notes\n"}),
            )
            .await;
        ids.push(created["paste"]["id"].as_str().unwrap().to_owned());
    }
    let home = h.get("/internal/v1/feed/home", &Actor::anon()).await.json();
    let order: Vec<&str> = home["recent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paste| paste["id"].as_str().unwrap())
        .collect();
    let mut newest_first: Vec<&str> = ids.iter().map(String::as_str).collect();
    newest_first.reverse();
    assert_eq!(order, newest_first);
    let archive = h.get("/internal/v1/archive", &Actor::anon()).await.json();
    let archived: Vec<&str> = archive["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paste| paste["id"].as_str().unwrap())
        .collect();
    assert_eq!(archived, newest_first);
    let found = h
        .get("/internal/v1/search?q=kernel%20notes", &Actor::anon())
        .await
        .json();
    let searched: Vec<&str> = found["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paste| paste["id"].as_str().unwrap())
        .collect();
    assert_eq!(searched, newest_first);
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let all = facts(&h, &refs).await;
    let neutral: Vec<Value> = all
        .iter()
        .map(|item| {
            let mut copy = item.clone();
            for key in [
                "paste_id",
                "author",
                "network_tag",
                "created_at",
                "expires_at",
            ] {
                copy.as_object_mut().unwrap().remove(key);
            }
            copy
        })
        .collect();
    assert!(neutral.windows(2).all(|pair| pair[0] == pair[1]));
    let ranks: Vec<Value> = all
        .iter()
        .map(|item| item["author"]["rank"].clone())
        .collect();
    assert_eq!(
        ranks,
        [Value::Null, json!("rich"), json!("elite"), Value::Null]
    );
    assert_eq!(all[3]["author"], Value::Null);
}
