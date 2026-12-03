use doxland_core::tokens;
use doxland_store::PasteId;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, Signing, secrets};

fn consume_body(grant: Option<&str>) -> Value {
    json!({"unlock_token": null, "grant": grant, "as": null})
}

async fn consume(h: &Harness, id: &str, actor: &Actor, grant: Option<&str>) -> Reply {
    h.post(
        &format!("/internal/v1/pastes/{id}/consume"),
        actor,
        &consume_body(grant),
    )
    .await
}

fn grant_of(reply: &Reply) -> String {
    reply.json()["grant"]["token"].as_str().unwrap().to_owned()
}

fn mint(id: &str, unit: i32, exp: i64) -> String {
    tokens::view_grant(
        &secrets().access_token_key,
        &PasteId::parse(id).unwrap(),
        unit,
        exp,
    )
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

async fn age(pool: &PgPool, id: &str, seconds: f64) {
    sqlx::query(
        "UPDATE pastes SET created_at = created_at - make_interval(secs => $2), \
         consumed_at = consumed_at - make_interval(secs => $2) WHERE id = $1",
    )
    .bind(id)
    .bind(seconds)
    .execute(pool)
    .await
    .unwrap();
}

async fn view_with(h: &Harness, id: &str, actor: &Actor, grant: &str) -> Reply {
    h.get(
        &format!("/internal/v1/pastes/{id}/view?grant={grant}"),
        actor,
    )
    .await
}

#[sqlx::test(migrations = false)]
async fn reads_never_consume_and_a_burn_is_consumed_once(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"burn_after_read": true, "content": "secret\n"}),
        )
        .await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created["paste"]["comments_enabled"], false);
    let reader = Actor::anon();
    for path in ["view", "content", "revisions/1/view", "revisions/1/content"] {
        let reply = h
            .get(&format!("/internal/v1/pastes/{id}/{path}"), &reader)
            .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{path}");
        assert_eq!(reply.code(), "burn_confirmation_required");
        assert_eq!(reply.json()["error"]["paste"]["burn_after_read"], true);
    }
    for path in [
        format!("/raw/{id}"),
        format!("/raw/{id}/rev/1"),
        format!("/api/v1/pastes/{id}"),
    ] {
        let reply = h
            .public(Method::GET, &path, "203.0.113.50", None, None)
            .await;
        assert_eq!(reply.code(), "burn_confirmation_required", "{path}");
    }
    let embed = h
        .get(&format!("/internal/v1/pastes/{id}/embed"), &reader)
        .await;
    assert_eq!(embed.code(), "not_embeddable");
    let consumed = consume(&h, &id, &reader, None).await;
    assert_eq!(consumed.status, StatusCode::OK, "{}", consumed.text());
    assert_eq!(consumed.json()["content"]["mode"], "encrypted");
    assert!(
        consumed.json()["content"]["envelope"]
            .as_str()
            .unwrap()
            .starts_with("RFhFMg")
    );
    assert_eq!(consumed.json()["paste"]["consumed"], true);
    let grant = grant_of(&consumed);
    assert!(grant.starts_with("vg1."));
    let again = consume(&h, &id, &Actor::anon(), None).await;
    assert_eq!(again.status, StatusCode::GONE);
    assert_eq!(again.json()["error"]["reason"], "burned");
    let latecomer = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(latecomer.status, StatusCode::GONE, "{}", latecomer.text());
    assert_eq!(latecomer.json()["error"]["reason"], "burned");
    let repeat = consume(&h, &id, &reader, Some(&grant)).await;
    assert_eq!(repeat.status, StatusCode::OK, "{}", repeat.text());
    assert_eq!(grant_of(&repeat), grant);
    let view = view_with(&h, &id, &reader, &grant).await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.text());
    assert_eq!(view.json()["content"]["mode"], "encrypted");
    let plain = h.create_ok(&Actor::anon(), &json!({})).await;
    let not_burn = consume(&h, plain["paste"]["id"].as_str().unwrap(), &reader, None).await;
    assert_eq!(not_burn.code(), "not_burn_after_read");
}

#[sqlx::test(migrations = false)]
async fn grants_only_repeat_a_read_inside_the_grace_window(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let created = h.create_ok(&Actor::anon(), &json!({"max_views": 3})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let other = h.create_ok(&Actor::anon(), &json!({"max_views": 3})).await;
    let other_id = other["paste"]["id"].as_str().unwrap().to_owned();
    let reader = Actor::anon();
    let first = consume(&h, &id, &reader, None).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.json()["grant"]["views_left"], 2);
    let token = grant_of(&first);
    assert_eq!(
        view_with(&h, &id, &reader, &token).await.status,
        StatusCode::OK
    );
    let refused = [
        token.replacen("vg1.", "vg1.9", 1),
        format!("{token}x"),
        mint(&other_id, 1, now() + 60),
        mint(&id, 1, now() - 1),
        mint(&id, 1, now() + 61),
        mint(&id, 2, now() + 60),
        mint(&id, 0, now() + 60),
    ];
    for bad in refused {
        let reply = view_with(&h, &id, &reader, &bad).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{bad}");
        assert_eq!(reply.code(), "view_confirmation_required");
    }
    let foreign = view_with(&h, &other_id, &reader, &token).await;
    assert_eq!(foreign.code(), "view_confirmation_required");
    assert_eq!(
        consume(&h, &id, &Actor::anon(), None).await.status,
        StatusCode::OK
    );
    let last = consume(&h, &id, &Actor::anon(), None).await;
    assert_eq!(last.status, StatusCode::OK);
    assert_eq!(last.json()["paste"]["views_left"], 0);
    assert_eq!(last.json()["paste"]["consumed"], true);
    let exhausted = consume(&h, &id, &Actor::anon(), None).await;
    assert_eq!(exhausted.status, StatusCode::GONE);
    assert_eq!(exhausted.json()["error"]["reason"], "view_limit");
    let latecomer = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &Actor::anon())
        .await;
    assert_eq!(latecomer.status, StatusCode::GONE, "{}", latecomer.text());
    assert_eq!(latecomer.json()["error"]["reason"], "view_limit");
    let stale = view_with(&h, &id, &Actor::anon(), &format!("{token}x")).await;
    assert_eq!(stale.status, StatusCode::GONE);
    let unit_three = mint(&id, 3, now() + 60);
    assert_eq!(
        view_with(&h, &id, &reader, &unit_three).await.status,
        StatusCode::OK
    );
    age(&pool, &id, 61.0).await;
    let late = view_with(&h, &id, &reader, &unit_three).await;
    assert_eq!(late.status, StatusCode::GONE, "{}", late.text());
    assert_eq!(late.json()["error"]["reason"], "view_limit");
    let raw = h
        .public(
            Method::GET,
            &format!("/raw/{id}"),
            "203.0.113.60",
            None,
            None,
        )
        .await;
    assert_eq!(raw.status, StatusCode::GONE);
}

#[sqlx::test(migrations = false)]
async fn exactly_the_view_limit_is_handed_out_under_concurrency(pool: PgPool) {
    let h = Harness::new(pool).await;
    for limit in [1usize, 3, 10] {
        let created = h
            .create_ok(&Actor::anon(), &json!({"max_views": limit}))
            .await;
        let id = created["paste"]["id"].as_str().unwrap().to_owned();
        let mut tasks = Vec::new();
        for _ in 0..50 {
            let internal = h.internal.clone();
            let target = format!("/internal/v1/pastes/{id}/consume");
            tasks.push(tokio::spawn(async move {
                let actor = Actor::anon();
                let body = serde_json::to_vec(&consume_body(None)).unwrap();
                let request = Signing::new(Method::POST, &target, &actor, body).request();
                let reply = Harness::send(&internal, request).await;
                let unit = reply.json()["grant"]["token"]
                    .as_str()
                    .map(|token| token.split('.').nth(2).unwrap().to_owned());
                (reply.status, unit)
            }));
        }
        let mut units = Vec::new();
        let mut gone = 0;
        for task in tasks {
            match task.await.unwrap() {
                (StatusCode::OK, Some(unit)) => units.push(unit),
                (StatusCode::GONE, None) => gone += 1,
                other => panic!("unexpected {other:?}"),
            }
        }
        units.sort();
        units.dedup();
        assert_eq!(units.len(), limit, "limit {limit}");
        assert_eq!(gone, 50 - limit, "limit {limit}");
    }
}

#[sqlx::test(migrations = false)]
async fn owners_read_without_consuming_and_staff_consume_like_anyone(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("limited", "user");
    let created = h
        .create_ok(&owner, &json!({"max_views": 2, "visibility": "unlisted"}))
        .await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &owner)
        .await;
    assert_eq!(view.code(), "view_confirmation_required");
    let read = consume(&h, &id, &owner, None).await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json()["paste"]["views_left"], 2);
    let owner_grant = grant_of(&read);
    assert_eq!(owner_grant.split('.').nth(2), Some("0"));
    assert_eq!(
        view_with(&h, &id, &owner, &owner_grant).await.status,
        StatusCode::OK
    );
    let stolen = view_with(&h, &id, &Actor::anon(), &owner_grant).await;
    assert_eq!(stolen.code(), "view_confirmation_required");
    let staff = consume(&h, &id, &Actor::user("mod_one", "moderator"), None).await;
    assert_eq!(staff.status, StatusCode::OK);
    assert_eq!(staff.json()["paste"]["views_left"], 1);
}

#[sqlx::test(migrations = false)]
async fn one_client_cannot_drain_a_paste_in_a_burst(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &json!({"max_views": 20})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let reader = Actor::anon();
    let mut statuses = Vec::new();
    for _ in 0..7 {
        statuses.push(consume(&h, &id, &reader, None).await.status);
    }
    assert!(
        statuses[..5].iter().all(|s| *s == StatusCode::OK),
        "{statuses:?}"
    );
    assert_eq!(statuses[6], StatusCode::TOO_MANY_REQUESTS);
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert!(meta.json()["paste"]["views_left"].as_i64().unwrap() >= 14);
}

#[sqlx::test(migrations = false)]
async fn view_limits_refuse_burn_and_disable_comments_and_forks(pool: PgPool) {
    let h = Harness::new(pool).await;
    let both = h
        .create(
            &Actor::anon(),
            &json!({"max_views": 2, "burn_after_read": true}),
        )
        .await;
    assert_eq!(both.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        both.json()["error"]["fields"]["max_views"],
        json!(["conflicts_burn"])
    );
    for bad in [json!(0), json!(1001), json!("2"), json!(1.5)] {
        let reply = h.create(&Actor::anon(), &json!({"max_views": bad})).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let limited = h
        .create_ok(
            &Actor::anon(),
            &json!({"max_views": 5, "comments_enabled": true}),
        )
        .await;
    assert_eq!(limited["paste"]["comments_enabled"], false);
    assert_eq!(limited["paste"]["max_views"], 5);
    assert_eq!(limited["paste"]["views_left"], 5);
    let id = limited["paste"]["id"].as_str().unwrap();
    let fork = h
        .create(
            &Actor::anon(),
            &json!({"fork_of": {"paste_id": id, "revision": 1, "unlock_token": null}}),
        )
        .await;
    assert_eq!(fork.code(), "not_forkable");
}
