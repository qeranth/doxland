use doxland_core::crypto::b64url;
use doxland_messages::identity::{IdentitySecrets, seal_identity_secrets};
use doxland_store::Rank;
use http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, Reply};

async fn listed(h: &Harness, name: &str) -> (Actor, Uuid) {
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
    (Actor::ranked_with(id, name, "user", Rank::None), id)
}

fn refused_as(reply: &Reply) -> String {
    reply.json()["error"]["fields"]["body"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn identity_body(user: Uuid, version: u32, seed: u8) -> serde_json::Value {
    let secrets = IdentitySecrets::new([seed; 32], [seed ^ 0x5A; 32]).unwrap();
    let dxid = secrets.identity(*user.as_bytes(), version).unwrap();
    let aki1 = seal_identity_secrets(
        &[seed ^ 0x33; 32],
        *user.as_bytes(),
        version,
        &secrets,
        [7; 12],
    )
    .unwrap();
    json!({"dxid": b64url(&dxid), "aki1": b64url(&aki1)})
}

#[sqlx::test(migrations = false)]
async fn dm_banned_accounts_cannot_send(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (gwen, gwen_id) = listed(&h, "gwen_dm").await;
    listed(&h, "hugo_dm").await;
    let banned = h
        .post(
            "/internal/v1/mod/bans",
            &Actor::user("root_dm", "admin"),
            &json!({"kind": "user", "subject": gwen_id.hyphenated().to_string(), "reason": "abuse", "expires_at": null}),
        )
        .await;
    assert_eq!(banned.status, StatusCode::CREATED, "{}", banned.text());
    let sent = h
        .post(
            "/internal/v1/dm/send",
            &gwen,
            &json!({
                "to": "hugo_dm",
                "client_id": Uuid::now_v7().hyphenated().to_string(),
                "c_f": b64url(&[1; 32]),
                "envelopes": [{"device": Uuid::now_v7().hyphenated().to_string(), "dxdm": b64url(&[7; 40])}],
            }),
        )
        .await;
    assert_eq!(sent.code(), "banned", "{}", sent.text());
    let copies: i64 = sqlx::query_scalar("SELECT count(*) FROM dm_copies")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(copies, 0);
}

#[sqlx::test(migrations = false)]
async fn dm_identity_routes_verify_what_they_store_and_keep_strangers_out(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (ana, ana_id) = listed(&h, "ana_dmr").await;
    let (bo, bo_id) = listed(&h, "bo_dmr").await;
    let none = h.get("/internal/v1/dm/identity", &ana).await;
    assert_eq!(none.json(), json!({"identity": null}), "{}", none.text());
    let forged = h
        .post(
            "/internal/v1/dm/identity",
            &ana,
            &identity_body(bo_id, 1, 3),
        )
        .await;
    assert_eq!(refused_as(&forged), "dm_identity", "{}", forged.text());
    let made = h
        .post(
            "/internal/v1/dm/identity",
            &ana,
            &identity_body(ana_id, 1, 3),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    assert_eq!(made.json(), json!({"aik_version": 1, "roster_version": 0}));
    let again = h
        .post(
            "/internal/v1/dm/identity",
            &ana,
            &identity_body(ana_id, 1, 4),
        )
        .await;
    assert_eq!(again.code(), "dm_identity_exists", "{}", again.text());
    let stale = h
        .post(
            "/internal/v1/dm/identity/reset",
            &ana,
            &identity_body(ana_id, 1, 5),
        )
        .await;
    assert_eq!(refused_as(&stale), "dm_identity", "{}", stale.text());
    let reset = h
        .post(
            "/internal/v1/dm/identity/reset",
            &ana,
            &identity_body(ana_id, 2, 5),
        )
        .await;
    assert_eq!(reset.status, StatusCode::OK, "{}", reset.text());
    assert_eq!(reset.json()["aik_version"], 2);
    let peer = h.get("/internal/v1/dm/users/ana_dmr/identity", &bo).await;
    assert_eq!(peer.code(), "dm_not_allowed", "{}", peer.text());
    let settings = h.get("/internal/v1/dm/settings", &ana).await;
    assert_eq!(settings.json()["who"], "everyone", "{}", settings.text());
    let friends_only = h
        .put("/internal/v1/dm/settings", &ana, &json!({"who": "friends"}))
        .await;
    assert_eq!(
        friends_only.json()["who"],
        "friends",
        "{}",
        friends_only.text()
    );
    let opened = h
        .put(
            "/internal/v1/dm/settings",
            &ana,
            &json!({"who": "everyone"}),
        )
        .await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.text());
    let visible = h.get("/internal/v1/dm/users/ana_dmr/identity", &bo).await;
    let ghost = h
        .get("/internal/v1/dm/users/nobody_here/identity", &bo)
        .await;
    assert_eq!(ghost.code(), "dm_not_allowed", "{}", ghost.text());
    assert_eq!(visible.code(), "dm_not_allowed", "{}", visible.text());
    let unread = h.get("/internal/v1/dm/unread", &ana).await;
    assert_eq!(unread.status, StatusCode::OK, "{}", unread.text());
    let anon = h.get("/internal/v1/dm/identity", &Actor::anon()).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
    let token = h
        .post(
            "/internal/v1/dm/live-token",
            &ana,
            &json!({"device": Uuid::now_v7().hyphenated().to_string()}),
        )
        .await;
    assert_ne!(token.status, StatusCode::OK, "{}", token.text());
}

#[sqlx::test(migrations = false)]
async fn dm_with_names_the_kind_of_a_first_message(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (ana, _) = listed(&h, "ana_dmw").await;
    let (bo, bo_id) = listed(&h, "bo_dmw").await;
    let stranger = h.get("/internal/v1/dm/with/ana_dmw", &bo).await;
    assert_eq!(stranger.status, StatusCode::OK, "{}", stranger.text());
    assert_eq!(stranger.json()["state"], "waiting", "{}", stranger.text());
    assert_eq!(stranger.json()["first"], "request", "{}", stranger.text());
    assert_eq!(stranger.json()["can_send"], true);
    let followed = h
        .post(
            &format!("/internal/v1/users/{bo_id}/follow"),
            &ana,
            &json!({"on": true}),
        )
        .await;
    assert!(followed.status.is_success(), "{}", followed.text());
    let direct = h.get("/internal/v1/dm/with/ana_dmw", &bo).await;
    assert_eq!(direct.json()["first"], "direct", "{}", direct.text());
    let closed = h
        .put("/internal/v1/dm/settings", &ana, &json!({"who": "nobody"}))
        .await;
    assert_eq!(closed.status, StatusCode::OK, "{}", closed.text());
    let refused = h.get("/internal/v1/dm/with/ana_dmw", &bo).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(refused.code(), "dm_not_allowed", "{}", refused.text());
    let ghost = h.get("/internal/v1/dm/with/nobody_dmw", &bo).await;
    assert_eq!(ghost.status, refused.status, "{}", ghost.text());
    assert_eq!(ghost.text(), refused.text());
    assert!(doxland_core::error::CATALOGUE.contains(&("dm_not_allowed", 403)));
}
