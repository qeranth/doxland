use http::StatusCode;
use sqlx::PgPool;

use crate::common::{Actor, Harness};

async fn spent(h: &Harness, class: &str, actor: &Actor) -> bool {
    let key = h.state.valkey.key(&format!("rl:{class}:u:{}", actor.id()));
    h.state
        .valkey
        .get_bytes("test", &key)
        .await
        .unwrap()
        .is_some()
}

#[sqlx::test(migrations = false)]
async fn discover_home_is_served_from_the_shared_cache_and_every_caller_pays(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("latency_01", "user");
    h.create_ok(&owner, &serde_json::json!({"visibility": "public"}))
        .await;
    let first = Actor::user("latency_02", "user");
    let second = Actor::user("latency_03", "user");
    assert!(h.state.discover.get(&0).await.is_none());
    let one = h.get("/internal/v1/discover/home", &first).await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.text());
    assert!(h.state.discover.get(&0).await.is_some());
    assert!(spent(&h, "list", &first).await);
    assert!(!spent(&h, "list", &second).await);
    let two = h.get("/internal/v1/discover/home", &second).await;
    assert_eq!(two.status, StatusCode::OK);
    assert!(
        spent(&h, "list", &second).await,
        "a cache hit still spends the caller's token"
    );
    assert_eq!(one.json()["recent"], two.json()["recent"]);
    let anon = h.get("/internal/v1/discover/home", &Actor::anon()).await;
    assert_eq!(anon.status, StatusCode::OK);
    assert_eq!(anon.json()["recent"], one.json()["recent"]);
    h.state.discover.invalidate_all();
    h.state.discover.run_pending_tasks().await;
    assert!(h.state.discover.get(&0).await.is_none());
}

#[sqlx::test(migrations = false)]
async fn a_member_view_carries_the_first_comment_page_when_asked(pool: PgPool) {
    let h = Harness::new(pool).await;
    let author = Actor::plain("latency_author");
    let reader = Actor::plain("latency_reader");
    let paste = h
        .create_ok(&author, &serde_json::json!({"syntax": "text"}))
        .await;
    let id = paste["paste"]["id"].as_str().unwrap().to_owned();
    let posted = h
        .post(
            &format!("/internal/v1/pastes/{id}/comments"),
            &reader,
            &serde_json::json!({"body": "first", "parent_id": null}),
        )
        .await;
    assert_eq!(posted.status, StatusCode::CREATED, "{}", posted.text());
    let plain = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &reader)
        .await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.text());
    assert!(plain.json().get("comments").is_none());
    let joined = h
        .get(
            &format!("/internal/v1/pastes/{id}/view?comments=20"),
            &reader,
        )
        .await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let listed = h
        .get(
            &format!("/internal/v1/pastes/{id}/comments?limit=20"),
            &reader,
        )
        .await;
    assert_eq!(joined.json()["comments"], listed.json());
    assert_eq!(joined.json()["comments"]["items"][0]["body"], "first");
    for bad in ["0", "51", "x", ""] {
        let reply = h
            .get(
                &format!("/internal/v1/pastes/{id}/view?comments={bad}"),
                &reader,
            )
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let guest = h
        .get(
            &format!("/internal/v1/pastes/{id}/view?comments=20"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(guest.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn a_changed_shown_paste_leaves_the_discover_cache(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("latency_shown", "user");
    let reader = Actor::user("latency_home", "user");
    let id_of = |reply: serde_json::Value| reply["paste"]["id"].as_str().unwrap().to_owned();
    let shown = id_of(h.create_ok(&owner, &serde_json::json!({})).await);
    let other = id_of(h.create_ok(&owner, &serde_json::json!({})).await);
    sqlx::query(
        "INSERT INTO core.discovery (paste_id, owner_id, created_at, kind) \
         SELECT id, owner_id, created_at, 'code' FROM core.pastes WHERE id = $1",
    )
    .bind(&shown)
    .execute(&h.pool)
    .await
    .unwrap();
    let recent = |reply: &crate::common::Reply| -> Vec<String> {
        reply.json()["recent"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let home = h.get("/internal/v1/discover/home", &reader).await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.text());
    assert_eq!(recent(&home), std::slice::from_ref(&shown));
    let deleted = h
        .post(
            &format!("/internal/v1/pastes/{other}/delete"),
            &owner,
            &serde_json::json!({"delete_token": null}),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text());
    assert!(
        h.state.discover.get(&0).await.is_some(),
        "a paste the cache does not show keeps it"
    );
    let removed = h
        .post(
            &format!("/internal/v1/pastes/{shown}/delete"),
            &owner,
            &serde_json::json!({"delete_token": null}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text());
    assert!(h.state.discover.get(&0).await.is_none());
    let again = h.get("/internal/v1/discover/home", &reader).await;
    assert!(recent(&again).is_empty(), "{}", again.text());
}
