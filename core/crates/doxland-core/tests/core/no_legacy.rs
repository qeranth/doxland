use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use serde_json::Value;

use crate::common::{Actor, Harness, paste_body};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

const IP: &str = "203.0.113.61";

#[sqlx::test(migrations = false)]
async fn the_unlock_routes_are_gone(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_g9", "user");
    let id = id_of(&h.create_ok(&alice, &json!({})).await);
    let internal = h
        .post(
            &format!("/internal/v1/pastes/{id}/unlock"),
            &Actor::anon(),
            &json!({"password": "correct horse"}),
        )
        .await;
    assert_eq!(internal.status, StatusCode::NOT_FOUND);
    let public = h
        .public(
            Method::POST,
            &format!("/api/v1/pastes/{id}/unlock"),
            IP,
            None,
            Some(&json!({"password": "correct horse"})),
        )
        .await;
    assert_eq!(public.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn unlock_members_are_refused_everywhere(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_g9", "user");
    let id = id_of(&h.create_ok(&alice, &json!({})).await);
    let reader = Actor::anon();
    for target in [
        format!("/internal/v1/pastes/{id}/view?unlock=ut1.1.AAAA"),
        format!("/internal/v1/pastes/{id}/content?unlock=ut1.1.AAAA"),
        format!("/internal/v1/pastes/{id}/comments?unlock=ut1.1.AAAA"),
        format!("/internal/v1/pastes/{id}/revisions/1/view?unlock=ut1.1.AAAA"),
    ] {
        let reply = h.get(&target, &reader).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{target}");
    }
    let burn = id_of(&h.create_ok(&alice, &json!({"burn_after_read": true})).await);
    let consume = h
        .post(
            &format!("/internal/v1/pastes/{burn}/consume"),
            &reader,
            &json!({"unlock_token": "ut1.1.AAAA", "grant": null, "as": null}),
        )
        .await;
    assert_eq!(consume.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        consume.json()["error"]["fields"]["unlock_token"],
        json!(["invalid"])
    );
    let public = h
        .public(
            Method::POST,
            &format!("/api/v1/pastes/{burn}/consume"),
            IP,
            None,
            Some(&json!({"password": "correct horse"})),
        )
        .await;
    assert_eq!(public.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        public.json()["error"]["fields"]["password"],
        json!(["invalid"])
    );
    let fork = h
        .create(
            &alice,
            &json!({"fork_of": {"paste_id": id, "revision": 1, "unlock_token": "ut1.1.AAAA"}}),
        )
        .await;
    assert_eq!(
        fork.json()["error"]["fields"]["fork_of"],
        json!(["invalid"])
    );
    let password = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            IP,
            None,
            Some(&paste_body(&json!({"password": "correct horse"}))),
        )
        .await;
    assert_eq!(
        password.json()["error"]["fields"]["password"],
        json!(["e2e_required"])
    );
}

#[sqlx::test(migrations = false)]
async fn burn_reads_need_no_password_and_null_members_stay_accepted(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_g9", "user");
    let burn = id_of(&h.create_ok(&alice, &json!({"burn_after_read": true})).await);
    let consumed = h
        .public(
            Method::POST,
            &format!("/api/v1/pastes/{burn}/consume"),
            IP,
            None,
            Some(&json!({"password": null})),
        )
        .await;
    assert_eq!(consumed.status, StatusCode::OK, "{}", consumed.text());
    assert_eq!(consumed.json()["paste"]["has_password"], false);
    let other = id_of(&h.create_ok(&alice, &json!({"burn_after_read": true})).await);
    let bare = h
        .public(
            Method::POST,
            &format!("/api/v1/pastes/{other}/consume"),
            IP,
            None,
            Some(&json!({})),
        )
        .await;
    assert_eq!(bare.status, StatusCode::OK, "{}", bare.text());
}

#[sqlx::test(migrations = false)]
async fn the_schema_holds_no_legacy_columns(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns \
         WHERE table_schema = 'core' AND table_name = 'pastes' \
         AND column_name IN ('legacy_until', 'password_hash')",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(columns.is_empty(), "{columns:?}");
    let alice = Actor::user("alice_g9", "user");
    let id = id_of(&h.create_ok(&alice, &json!({})).await);
    let plain_protected = sqlx::query(
        "UPDATE core.pastes SET visibility = 'unlisted', search_tsv = NULL WHERE id = $1",
    )
    .bind(&id)
    .execute(&pool)
    .await;
    assert!(plain_protected.is_err());
}
