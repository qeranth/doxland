use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, Signing};

fn notifier() -> Actor {
    Actor::service("tgbot-1", "service:notifier")
}

fn directory() -> Actor {
    Actor::service("web-1", "service:directory")
}

async fn call(h: &Harness, method: Method, target: &str, actor: &Actor) -> crate::common::Reply {
    let body = if method == Method::POST {
        b"{}".to_vec()
    } else {
        Vec::new()
    };
    h.signed(&Signing::new(method, target, actor, body)).await
}

#[sqlx::test(migrations = false)]
async fn every_social_route_refuses_the_wrong_actor(pool: PgPool) {
    let h = Harness::new(pool).await;
    let user = Actor::plain("ayla_dev");
    let moderator = Actor::user("mod_one", "moderator");
    let id = Uuid::now_v7();
    let week = "2026-w45";
    let paste = "Ab3dE5gH9jK1";
    let service_only: Vec<(Method, String, Actor)> = vec![
        (
            Method::POST,
            "/internal/v1/users/directory".to_owned(),
            directory(),
        ),
        (
            Method::POST,
            "/internal/v1/notify/links".to_owned(),
            notifier(),
        ),
        (
            Method::GET,
            "/internal/v1/notify/telegram".to_owned(),
            notifier(),
        ),
        (
            Method::POST,
            "/internal/v1/notify/telegram/ack".to_owned(),
            notifier(),
        ),
    ];
    for (method, target, own) in &service_only {
        for actor in [
            Actor::anon(),
            user.clone(),
            moderator.clone(),
            Actor::announcer(),
            Actor::scanner(),
            Actor::pay(),
            directory(),
            notifier(),
        ] {
            if actor.claim == own.claim {
                continue;
            }
            let reply = call(&h, method.clone(), target, &actor).await;
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{target} as {}",
                actor.claim
            );
        }
    }
    let user_routes = [
        (Method::GET, "/internal/v1/discover/following".to_owned()),
        (
            Method::POST,
            format!("/internal/v1/pastes/{paste}/reactions"),
        ),
        (
            Method::POST,
            format!("/internal/v1/comments/{id}/reactions"),
        ),
        (Method::POST, format!("/internal/v1/users/{id}/follow")),
        (Method::GET, format!("/internal/v1/users/{id}/followers")),
        (Method::GET, format!("/internal/v1/users/{id}/following")),
        (Method::POST, format!("/internal/v1/users/{id}/block")),
        (Method::GET, "/internal/v1/me/blocks".to_owned()),
        (Method::GET, format!("/internal/v1/users/{id}/relation")),
        (Method::GET, format!("/internal/v1/users/{id}/badges")),
        (Method::POST, format!("/internal/v1/users/{id}/banner")),
        (
            Method::POST,
            format!("/internal/v1/users/{id}/banner/delete"),
        ),
        (Method::GET, "/internal/v1/notifications".to_owned()),
        (Method::GET, "/internal/v1/notifications/count".to_owned()),
        (Method::POST, "/internal/v1/notifications/read".to_owned()),
        (Method::GET, "/internal/v1/notifications/prefs".to_owned()),
        (Method::POST, "/internal/v1/notifications/prefs".to_owned()),
        (
            Method::POST,
            format!("/internal/v1/contests/{week}/entries"),
        ),
        (
            Method::POST,
            format!("/internal/v1/contests/{week}/entries/withdraw"),
        ),
        (Method::POST, format!("/internal/v1/contests/{week}/votes")),
    ];
    for (method, target) in &user_routes {
        for actor in [
            Actor::anon(),
            Actor::announcer(),
            Actor::scanner(),
            notifier(),
            directory(),
        ] {
            let reply = call(&h, method.clone(), target, &actor).await;
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{target} as {}",
                actor.claim
            );
        }
    }
    let staff_routes = [
        (Method::GET, format!("/internal/v1/mod/contests/{week}")),
        (
            Method::POST,
            format!("/internal/v1/mod/contests/{week}/theme"),
        ),
        (
            Method::POST,
            format!("/internal/v1/mod/contests/{week}/entries/{paste}/disqualify"),
        ),
        (
            Method::POST,
            format!("/internal/v1/mod/contests/{week}/entries/{paste}/requalify"),
        ),
        (
            Method::POST,
            format!("/internal/v1/mod/contests/{week}/votes"),
        ),
    ];
    for (method, target) in &staff_routes {
        for actor in [user.clone(), Actor::anon(), notifier(), directory()] {
            let reply = call(&h, method.clone(), target, &actor).await;
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{target} as {}",
                actor.claim
            );
        }
    }
    let revoke = format!("/internal/v1/mod/users/{id}/badges/helpful/revoke");
    for actor in [moderator.clone(), user.clone(), notifier()] {
        let reply = call(&h, Method::POST, &revoke, &actor).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", actor.claim);
    }
    for target in [
        "/internal/v1/discover/home",
        "/internal/v1/discover/recent",
        "/internal/v1/discover/random",
        "/internal/v1/best",
        "/internal/v1/contests",
    ] {
        for actor in [notifier(), directory(), Actor::announcer()] {
            let reply = h.get(target, &actor).await;
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{target} as {}",
                actor.claim
            );
        }
    }
    for target in [
        "/internal/v1/stats",
        "/internal/v1/archive",
        "/internal/v1/channel/feed",
    ] {
        for actor in [notifier(), directory()] {
            let reply = h.get(target, &actor).await;
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{target} as {}",
                actor.claim
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn the_directory_push_compares_versions(pool: PgPool) {
    let h = Harness::new(pool).await;
    let user = Uuid::now_v7();
    let body = |version: i64, name: &str| {
        json!({
            "user_id": user.hyphenated().to_string(),
            "username": name,
            "state": "active",
            "joined_at": "2026-10-01T00:00:00Z",
            "version": version,
        })
    };
    let first = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
            &body(1, "ayla_dev"),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.json(), json!({"applied": true, "version": 1}));
    let stale = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
            &body(1, "ayla_new"),
        )
        .await;
    assert_eq!(stale.json(), json!({"applied": false, "version": 1}));
    let invalid = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
            &body(0, "ayla_dev"),
        )
        .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        invalid.json()["error"]["fields"]["version"],
        json!(["invalid"])
    );
    let extra = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
            &json!({"user_id": user.hyphenated().to_string(), "username": "ayla_dev", "state": "active",
                    "joined_at": "2026-10-01T00:00:00Z", "version": 2, "admin": true}),
        )
        .await;
    assert_eq!(extra.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = false)]
async fn the_notifier_reads_links_and_acknowledges(pool: PgPool) {
    let h = Harness::new(pool).await;
    let empty = h.get("/internal/v1/notify/telegram", &notifier()).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.text());
    assert_eq!(empty.json(), json!({"items": [], "tail": 0}));
    for bad in [
        "?limit=0",
        "?limit=201",
        "?after=-1",
        "?after=01",
        "?extra=1",
    ] {
        let reply = h
            .get(&format!("/internal/v1/notify/telegram{bad}"), &notifier())
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let unknown = h
        .post(
            "/internal/v1/notify/links",
            &notifier(),
            &json!({"user_id": Uuid::now_v7().hyphenated().to_string(), "linked": true}),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let user = Uuid::now_v7();
    h.post(
        "/internal/v1/users/directory",
        &directory(),
        &json!({"user_id": user.hyphenated().to_string(), "username": "deniz_ops", "state": "active",
                "joined_at": "2026-10-01T00:00:00Z", "version": 1}),
    )
    .await;
    let linked = h
        .post(
            "/internal/v1/notify/links",
            &notifier(),
            &json!({"user_id": user.hyphenated().to_string(), "linked": true}),
        )
        .await;
    assert_eq!(linked.status, StatusCode::NO_CONTENT, "{}", linked.text());
    let ack = h
        .post(
            "/internal/v1/notify/telegram/ack",
            &notifier(),
            &json!({"through": 0}),
        )
        .await;
    assert_eq!(ack.status, StatusCode::NO_CONTENT);
    let bad = h
        .post(
            "/internal/v1/notify/telegram/ack",
            &notifier(),
            &json!({"through": -1}),
        )
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = false)]
async fn discovery_routes_answer_without_an_account(pool: PgPool) {
    let h = Harness::new(pool).await;
    let home = h.get("/internal/v1/discover/home", &Actor::anon()).await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.text());
    let body = home.json();
    for key in ["recent", "trending", "best"] {
        assert!(body[key].is_array(), "{key}");
    }
    let random = h.get("/internal/v1/discover/random", &Actor::anon()).await;
    assert_eq!(random.status, StatusCode::NOT_FOUND);
    let next = h
        .get("/internal/v1/pastes/Ab3dE5gH9jK1/next", &Actor::anon())
        .await;
    assert_eq!(next.status, StatusCode::NOT_FOUND);
    let recent = h
        .get("/internal/v1/discover/recent?limit=51", &Actor::anon())
        .await;
    assert_eq!(recent.status, StatusCode::BAD_REQUEST);
    let best = h
        .get("/internal/v1/best?week=2026-45", &Actor::anon())
        .await;
    assert_eq!(best.status, StatusCode::BAD_REQUEST);
    let future = h
        .get("/internal/v1/best?week=2099-w01", &Actor::anon())
        .await;
    assert_eq!(future.status, StatusCode::NOT_FOUND);
    let contests = h.get("/internal/v1/contests", &Actor::anon()).await;
    assert_eq!(contests.status, StatusCode::OK, "{}", contests.text());
    let missing = h
        .get("/internal/v1/contests/2026-w99", &Actor::anon())
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    doxland_core::service::social_jobs::contest_tick(&h.state)
        .await
        .unwrap();
    let current = h.get("/internal/v1/contests/current", &Actor::anon()).await;
    assert_eq!(current.status, StatusCode::OK, "{}", current.text());
    let mine = &current.json()["mine"];
    assert!(mine.is_object(), "{}", current.text());
    assert_eq!(mine["can_enter"], false);
    assert_eq!(mine["can_vote"], false);
    assert!(mine["entry"].is_null() && mine["vote"].is_null() && mine["reason"].is_null());
}

#[sqlx::test(migrations = false)]
async fn the_view_answer_carries_reactions_only_for_public_pastes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::plain("view_author");
    let reader = Actor::plain("view_reader");
    let public = h.create_ok(&author, &json!({"syntax": "text"})).await;
    let id = public["paste"]["id"].as_str().unwrap().to_owned();
    let listed = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
            &json!({"user_id": reader.id(), "username": "view_reader", "state": "active",
                    "joined_at": "2026-10-01T00:00:00Z", "version": 1}),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    let reacted = h
        .post(
            &format!("/internal/v1/pastes/{id}/reactions"),
            &reader,
            &json!({"reaction": "plus", "on": true}),
        )
        .await;
    assert_eq!(reacted.status, StatusCode::OK, "{}", reacted.text());
    let seen = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &reader)
        .await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.text());
    let body = seen.json();
    assert_eq!(body["reactions"]["counts"]["plus"], 1);
    assert_eq!(body["reactions"]["mine"], json!(["plus"]));
    assert_eq!(body["paste"]["reactions"]["plus"], 1);
    assert!(body["paste"]["discoverable"].is_boolean());
    assert_eq!(body["next"], false);
    let guest = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await
        .json();
    assert_eq!(guest["reactions"]["mine"], json!([]));
    let sealed = h
        .create_ok(
            &author,
            &json!({"visibility": "unlisted", "syntax": "text"}),
        )
        .await;
    let sealed_id = sealed["paste"]["id"].as_str().unwrap().to_owned();
    let hidden = h
        .get(&format!("/internal/v1/pastes/{sealed_id}/view"), &author)
        .await;
    assert_eq!(hidden.status, StatusCode::OK, "{}", hidden.text());
    let hidden = hidden.json();
    assert!(hidden["reactions"].is_null());
    assert_eq!(hidden["next"], false);
    assert_eq!(hidden["paste"]["discoverable"], false);
    assert_eq!(hidden["paste"]["reactions"], json!({}));
}

#[sqlx::test(migrations = false)]
async fn comments_take_a_null_parent_as_top_level(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::plain("thread_author");
    let reader = Actor::plain("thread_reader");
    let paste = h.create_ok(&author, &json!({"syntax": "text"})).await;
    let id = paste["paste"]["id"].as_str().unwrap().to_owned();
    let path = format!("/internal/v1/pastes/{id}/comments");
    let top = h
        .post(
            &path,
            &reader,
            &json!({"body": "top level", "parent_id": null}),
        )
        .await;
    assert_eq!(top.status, StatusCode::CREATED, "{}", top.text());
    let top = top.json();
    assert!(top["comment"]["parent_id"].is_null());
    assert_eq!(top["comment"]["depth"], 0);
    let parent = top["comment"]["id"].as_str().unwrap().to_owned();
    let reply = h
        .post(
            &path,
            &author,
            &json!({"body": "a reply", "parent_id": parent}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    assert_eq!(reply.json()["comment"]["depth"], 1);
    let bad = h
        .post(&path, &author, &json!({"body": "bad", "parent_id": 7}))
        .await;
    assert_eq!(
        bad.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad.text()
    );
    assert_eq!(
        bad.json()["error"]["fields"]["parent_id"],
        json!(["invalid"])
    );
}

#[sqlx::test(migrations = false)]
async fn a_new_comment_shows_in_the_count_at_once(pool: PgPool) {
    let h = Harness::new(pool).await;
    h.state.cache.mark_fresh();
    let author = Actor::plain("count_author");
    let reader = Actor::plain("count_reader");
    let created = h.create_ok(&author, &json!({"syntax": "text"})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let path = format!("/internal/v1/pastes/{id}/view");
    assert_eq!(
        h.get(&path, &reader).await.json()["paste"]["comment_count"],
        0
    );
    let posted = h
        .post(
            &format!("/internal/v1/pastes/{id}/comments"),
            &reader,
            &json!({"body": "first"}),
        )
        .await;
    assert_eq!(posted.status, StatusCode::CREATED, "{}", posted.text());
    assert_eq!(
        h.get(&path, &reader).await.json()["paste"]["comment_count"],
        1
    );
    let comment = posted.json()["comment"]["id"].as_str().unwrap().to_owned();
    let gone = h
        .post(
            &format!("/internal/v1/comments/{comment}/delete"),
            &reader,
            &json!({}),
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text());
    assert_eq!(
        h.get(&path, &reader).await.json()["paste"]["comment_count"],
        0
    );
}

async fn listed_user(h: &Harness, name: &str) -> (Actor, Uuid) {
    let id = Uuid::now_v7();
    let pushed = h
        .post(
            "/internal/v1/users/directory",
            &directory(),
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
    (Actor::user_with(id, name, "user"), id)
}

#[sqlx::test(migrations = false)]
async fn the_relation_carries_the_friend_state_of_both_sides(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (ayla, ayla_id) = listed_user(&h, "ayla_rel").await;
    let (deniz, deniz_id) = listed_user(&h, "deniz_rel").await;
    let relation = |viewer: &Actor, other: Uuid| {
        let target = format!("/internal/v1/users/{other}/relation");
        let viewer = viewer.clone();
        let h = &h;
        async move {
            let reply = h.get(&target, &viewer).await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
            reply.json()
        }
    };
    let before = relation(&ayla, deniz_id).await;
    assert_eq!(before["following"], false);
    assert_eq!(before["friend"]["state"], "none");
    assert_eq!(before["friend"]["can_request"], true);
    let asked = h
        .post("/internal/v1/friends/deniz_rel/request", &ayla, &json!({}))
        .await;
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.text());
    let sent = relation(&ayla, deniz_id).await;
    assert_eq!(sent["friend"]["state"], "sent");
    assert_eq!(sent["friend"]["can_request"], false);
    assert_eq!(
        relation(&deniz, ayla_id).await["friend"]["state"],
        "received"
    );
    let accepted = h
        .post("/internal/v1/friends/ayla_rel/accept", &deniz, &json!({}))
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.text());
    assert_eq!(
        relation(&ayla, deniz_id).await["friend"]["state"],
        "friends"
    );
    let blocked = h
        .post(
            &format!("/internal/v1/users/{deniz_id}/block"),
            &ayla,
            &json!({"on": true}),
        )
        .await;
    assert!(blocked.status.is_success(), "{}", blocked.text());
    let after = relation(&ayla, deniz_id).await;
    assert_eq!(after["blocked"], true);
    assert_eq!(after["friend"]["state"], "none");
    assert_eq!(after["friend"]["can_request"], false);
}
