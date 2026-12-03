use std::collections::BTreeSet;

use doxland_store::Rank;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness};

async fn listed(h: &Harness, name: &str) -> Actor {
    let id = Uuid::now_v7();
    let pushed = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({
                "user_id": id.hyphenated().to_string(),
                "username": name,
                "state": "active",
                "joined_at": "2026-09-01T00:00:00Z",
                "version": 1,
            }),
        )
        .await;
    assert_eq!(pushed.status, StatusCode::OK, "{}", pushed.text());
    Actor::ranked_with(id, name, "user", Rank::None)
}

fn members_of(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[sqlx::test(migrations = false)]
async fn friend_routes_follow_the_state_machine_and_answer_exact_lists(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = listed(&h, "ana_froutes").await;
    let bo = listed(&h, "bo_froutes").await;
    let cy = listed(&h, "cy_froutes").await;
    let sent = h
        .post("/internal/v1/friends/bo_froutes/request", &ana, &json!({}))
        .await;
    assert_eq!(sent.json(), json!({"state": "sent"}), "{}", sent.text());
    let incoming = h.get("/internal/v1/friends/requests?limit=30", &bo).await;
    assert_eq!(incoming.status, StatusCode::OK, "{}", incoming.text());
    assert_eq!(members_of(&incoming.json()), names(&["items", "next"]));
    assert_eq!(
        members_of(&incoming.json()["items"][0]),
        names(&["user", "created_day"])
    );
    assert_eq!(
        incoming.json()["items"][0]["user"]["username"],
        "ana_froutes"
    );
    let outgoing = h.get("/internal/v1/friends/sent", &ana).await;
    assert_eq!(outgoing.json()["items"].as_array().map(Vec::len), Some(1));
    let accepted = h
        .post("/internal/v1/friends/ana_froutes/accept", &bo, &json!({}))
        .await;
    assert_eq!(
        accepted.json(),
        json!({"state": "friends"}),
        "{}",
        accepted.text()
    );
    let mine = h.get("/internal/v1/friends", &ana).await;
    assert_eq!(members_of(&mine.json()), names(&["items", "next"]));
    assert_eq!(
        members_of(&mine.json()["items"][0]),
        names(&["user", "since_day"])
    );
    let identity = h
        .get("/internal/v1/friends/bo_froutes/identity", &ana)
        .await;
    assert_eq!(identity.status, StatusCode::NOT_FOUND, "no identity yet");
    let stranger = h
        .get("/internal/v1/friends/ana_froutes/identity", &cy)
        .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    let hidden = h.get("/internal/v1/users/ana_froutes/friends", &cy).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{}", hidden.text());
    let opened = h
        .put(
            "/internal/v1/friends/settings",
            &ana,
            &json!({"requests": "everyone", "list": "everyone", "group_adds": false}),
        )
        .await;
    assert_eq!(
        opened.json(),
        json!({"requests": "everyone", "list": "everyone", "group_adds": false}),
        "{}",
        opened.text()
    );
    let visible = h
        .get("/internal/v1/users/ana_froutes/friends", &Actor::anon())
        .await;
    assert_eq!(visible.status, StatusCode::OK, "{}", visible.text());
    assert_eq!(visible.json()["items"][0]["user"]["username"], "bo_froutes");
    let unknown = h
        .post(
            "/internal/v1/friends/nobody_froutes/request",
            &cy,
            &json!({}),
        )
        .await;
    let closed = h
        .put(
            "/internal/v1/friends/settings",
            &bo,
            &json!({"requests": "nobody", "list": "me", "group_adds": true}),
        )
        .await;
    assert_eq!(closed.status, StatusCode::OK, "{}", closed.text());
    let refused = h
        .post("/internal/v1/friends/bo_froutes/request", &cy, &json!({}))
        .await;
    assert_eq!(
        unknown.code(),
        "friend_cannot_request",
        "{}",
        unknown.text()
    );
    assert_eq!(
        refused.code(),
        "friend_cannot_request",
        "{}",
        refused.text()
    );
    assert_eq!(unknown.status, refused.status);
    assert_eq!(
        unknown.json()["error"]["message"],
        refused.json()["error"]["message"],
        "one answer for every refusal"
    );
    let removed = h
        .post("/internal/v1/friends/bo_froutes/remove", &ana, &json!({}))
        .await;
    assert_eq!(
        removed.json(),
        json!({"state": "none"}),
        "{}",
        removed.text()
    );
    let strict = h
        .post(
            "/internal/v1/friends/bo_froutes/request",
            &ana,
            &json!({"note": "hi"}),
        )
        .await;
    assert_eq!(strict.code(), "validation_failed", "{}", strict.text());
    let action = h
        .post("/internal/v1/friends/bo_froutes/poke", &ana, &json!({}))
        .await;
    assert_eq!(action.status, StatusCode::NOT_FOUND);
    let anon = h.get("/internal/v1/friends", &Actor::anon()).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn the_crew_picker_leaves_out_friends_who_closed_crew_invitations(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = listed(&h, "ana_fpick").await;
    let bo = listed(&h, "bo_fpick").await;
    let cy = listed(&h, "cy_fpick").await;
    for (friend, name) in [(&bo, "bo_fpick"), (&cy, "cy_fpick")] {
        let sent = h
            .post(
                &format!("/internal/v1/friends/{name}/request"),
                &ana,
                &json!({}),
            )
            .await;
        assert_eq!(sent.json(), json!({"state": "sent"}), "{}", sent.text());
        let accepted = h
            .post("/internal/v1/friends/ana_fpick/accept", friend, &json!({}))
            .await;
        assert_eq!(
            accepted.json(),
            json!({"state": "friends"}),
            "{}",
            accepted.text()
        );
    }
    let closed = h
        .put("/internal/v1/account/crew", &cy, &json!({"invites": false}))
        .await;
    assert_eq!(
        closed.json(),
        json!({"invites_enabled": false}),
        "{}",
        closed.text()
    );
    let usernames = |value: &Value| -> BTreeSet<String> {
        value["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["user"]["username"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let all = h.get("/internal/v1/friends", &ana).await;
    assert_eq!(
        usernames(&all.json()),
        names(&["bo_fpick", "cy_fpick"]),
        "{}",
        all.text()
    );
    let picker = h.get("/internal/v1/friends?for=crew", &ana).await;
    assert_eq!(picker.status, StatusCode::OK, "{}", picker.text());
    assert_eq!(members_of(&picker.json()), names(&["items", "next"]));
    assert_eq!(
        usernames(&picker.json()),
        names(&["bo_fpick"]),
        "{}",
        picker.text()
    );
    let unknown = h.get("/internal/v1/friends?for=group", &ana).await;
    assert_eq!(
        unknown.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unknown.text()
    );
}

#[sqlx::test(migrations = false)]
async fn one_call_answers_every_inbox_count(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = listed(&h, "ana_counts").await;
    let bo = listed(&h, "bo_counts").await;
    let cy = listed(&h, "cy_counts").await;
    let empty = h.get("/internal/v1/me/counts", &bo).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.text());
    assert_eq!(
        empty.json(),
        json!({
            "notifications": 0,
            "messages": 0,
            "groups": 0,
            "friend_requests": 0,
            "crew_requests": 0,
        })
    );
    for sender in [&ana, &cy] {
        let sent = h
            .post("/internal/v1/friends/bo_counts/request", sender, &json!({}))
            .await;
        assert_eq!(sent.json(), json!({"state": "sent"}), "{}", sent.text());
    }
    let counted = h.get("/internal/v1/me/counts", &bo).await;
    assert_eq!(counted.json()["friend_requests"], 2, "{}", counted.text());
    let unread = h.get("/internal/v1/notifications/count", &bo).await;
    assert_eq!(
        counted.json()["notifications"],
        unread.json()["unread"],
        "{}",
        unread.text()
    );
    let sender_side = h.get("/internal/v1/me/counts", &ana).await;
    assert_eq!(sender_side.json()["friend_requests"], 0);
    assert_eq!(
        h.get("/internal/v1/me/counts", &Actor::anon()).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.get("/internal/v1/me/counts?extra=1", &bo).await.status,
        StatusCode::BAD_REQUEST
    );
    let off = Harness::messages_off(h.pool.clone()).await;
    let quiet = off.get("/internal/v1/me/counts", &bo).await;
    assert_eq!(quiet.status, StatusCode::OK, "{}", quiet.text());
    assert_eq!(quiet.json()["messages"], Value::Null);
    assert_eq!(quiet.json()["groups"], Value::Null);
    assert_eq!(quiet.json()["friend_requests"], 2);
}
