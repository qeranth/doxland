use doxland_store::{Rank, UserId};
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, Signing, header, random_ip, solve};

async fn api_key(h: &Harness, actor: &Actor) -> String {
    let reply = h
        .post(
            "/internal/v1/account/api-keys",
            actor,
            &json!({"name": "cli"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()["key"].as_str().unwrap().to_owned()
}

fn user_of(actor: &Actor) -> UserId {
    UserId(Uuid::parse_str(&actor.id()).unwrap())
}

async fn owner_rank(h: &Harness, id: &str) -> Value {
    h.get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await
        .json()["paste"]["owner_rank"]
        .clone()
}

async fn push(h: &Harness, user: &str, body: &Value) -> crate::common::Reply {
    h.put(
        &format!("/internal/v1/accounts/{user}/rank"),
        &Actor::pay(),
        body,
    )
    .await
}

#[sqlx::test(migrations = false)]
async fn only_pay_pushes_ranks_and_newer_versions_win(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::plain("alice_01");
    let user = alice.id();
    let created = h.create_ok(&alice, &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created["paste"]["owner_rank"], Value::Null);
    assert_eq!(owner_rank(&h, &id).await, Value::Null);
    let applied = push(
        &h,
        &user,
        &json!({"rank": "elite", "version": 3, "changed_at": "2026-11-03T09:00:00Z"}),
    )
    .await;
    assert_eq!(applied.status, StatusCode::OK, "{}", applied.text());
    assert_eq!(applied.json(), json!({"applied": true, "version": 3}));
    assert_eq!(owner_rank(&h, &id).await, "elite");
    let stale = push(
        &h,
        &user,
        &json!({"rank": "none", "version": 2, "changed_at": "2026-11-03T09:00:00Z"}),
    )
    .await;
    assert_eq!(stale.json(), json!({"applied": false, "version": 3}));
    assert_eq!(owner_rank(&h, &id).await, "elite");
    let lowered = push(
        &h,
        &user,
        &json!({"rank": "none", "version": 4, "changed_at": "2026-11-03T09:00:00Z"}),
    )
    .await;
    assert_eq!(lowered.json()["applied"], true);
    assert_eq!(owner_rank(&h, &id).await, Value::Null);
    for bad in [
        json!({"rank": "gold", "version": 5, "changed_at": "2026-11-03T09:00:00Z"}),
        json!({"rank": "rich", "version": 0, "changed_at": "2026-11-03T09:00:00Z"}),
        json!({"rank": "rich", "version": 5}),
        json!({"rank": "rich", "version": 5, "changed_at": "2999-01-01T00:00:00Z"}),
        json!({"rank": "rich", "version": 5, "changed_at": "2026-11-03T09:00:00Z", "x": 1}),
    ] {
        assert_eq!(
            push(&h, &user, &bad).await.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }
    let body = json!({"rank": "rich", "version": 9, "changed_at": "2026-11-03T09:00:00Z"});
    for actor in [
        Actor::announcer(),
        Actor::scanner(),
        Actor::anon(),
        Actor::user("admin_01", "admin"),
    ] {
        let refused = h
            .put(&format!("/internal/v1/accounts/{user}/rank"), &actor, &body)
            .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", actor.claim);
    }
    let upper = user.to_uppercase();
    assert_eq!(push(&h, &upper, &body).await.status, StatusCode::NOT_FOUND);
    let wrong_method = h
        .post(
            &format!("/internal/v1/accounts/{user}/rank"),
            &Actor::pay(),
            &body,
        )
        .await;
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);
    let forged = Actor::service("pay-1", "service:announcer");
    assert_eq!(
        h.put(
            &format!("/internal/v1/accounts/{user}/rank"),
            &forged,
            &body
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = false)]
async fn service_callers_reach_only_their_own_routes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = h.create_ok(&Actor::anon(), &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let reads = [
        "/internal/v1/languages".to_owned(),
        "/internal/v1/feed/home".to_owned(),
        "/internal/v1/archive".to_owned(),
        format!("/internal/v1/pastes/{id}/meta"),
        format!("/internal/v1/scanner/pastes/{id}"),
        "/internal/v1/ranks/limits".to_owned(),
        "/internal/v1/mod/stats".to_owned(),
    ];
    for actor in [Actor::pay(), Actor::announcer()] {
        for target in &reads {
            assert_eq!(
                h.get(target, &actor).await.status,
                StatusCode::FORBIDDEN,
                "{} {target}",
                actor.claim
            );
        }
        let create = h.create(&actor, &json!({})).await;
        assert_eq!(create.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(
        h.get("/internal/v1/channel/feed?after=0", &Actor::pay())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    for actor in [
        Actor::anon(),
        Actor::scanner(),
        Actor::user("mod_01", "moderator"),
    ] {
        assert_eq!(
            h.get("/internal/v1/channel/feed?after=0", &actor)
                .await
                .status,
            StatusCode::FORBIDDEN
        );
    }
    let busy = h
        .state
        .announcer
        .clone()
        .acquire_many_owned(8)
        .await
        .unwrap();
    assert_eq!(
        h.get("/internal/v1/channel/feed?after=0", &Actor::announcer())
            .await
            .code(),
        "overloaded"
    );
    drop(busy);
    let held = h.state.pay.clone().acquire_many_owned(4).await.unwrap();
    let user = Uuid::now_v7();
    assert_eq!(
        push(
            &h,
            &user.to_string(),
            &json!({"rank": "rich", "version": 1, "changed_at": "2026-11-03T09:00:00Z"})
        )
        .await
        .code(),
        "overloaded"
    );
    drop(held);
    let claimed = Actor {
        key_id: "tgbot-1",
        claim: "service:announcer".to_owned(),
        name: "-".to_owned(),
        ip: "127.0.0.1".to_owned(),
        rank: None,
    };
    let impostor = Signing::new(
        Method::GET,
        "/internal/v1/channel/feed?after=0",
        &claimed,
        Vec::new(),
    );
    assert_eq!(h.signed(&impostor).await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn lookups_and_limits_answer_the_spec_shapes(pool: PgPool) {
    let h = Harness::new(pool).await;
    let rich = Actor::ranked("rich_01", Rank::Rich);
    let plain = Actor::plain("plain_01");
    h.create_ok(&rich, &json!({})).await;
    let ids = vec![rich.id(), plain.id(), Uuid::now_v7().to_string()];
    let lookup = h
        .post(
            "/internal/v1/ranks/lookup",
            &Actor::anon(),
            &json!({"user_ids": ids}),
        )
        .await;
    assert_eq!(lookup.status, StatusCode::OK, "{}", lookup.text());
    let ranks = lookup.json()["ranks"].clone();
    assert_eq!(ranks[rich.id()], "rich");
    assert_eq!(ranks[plain.id()], Value::Null);
    assert_eq!(ranks.as_object().unwrap().len(), 3);
    for bad in [
        json!({"user_ids": []}),
        json!({"user_ids": [rich.id(), rich.id()]}),
        json!({"user_ids": ["nope"]}),
        json!({"user_ids": (0..201).map(|n| Uuid::from_u128(n).to_string()).collect::<Vec<_>>()}),
    ] {
        assert_eq!(
            h.post("/internal/v1/ranks/lookup", &Actor::anon(), &bad)
                .await
                .status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let tiers = h.get("/internal/v1/ranks/limits", &Actor::anon()).await;
    assert_eq!(tiers.status, StatusCode::OK);
    let expected = serde_json::to_value(doxland_core::ranks::tiers()).unwrap();
    assert_eq!(tiers.json(), expected);
    let public = h
        .public(Method::GET, "/api/v1/ranks", &random_ip(), None, None)
        .await;
    assert_eq!(public.json(), expected);
    assert!(header(&public, "ratelimit-policy").contains("\"list\""));
    let limits = h.get("/internal/v1/account/limits", &rich).await;
    assert_eq!(limits.json()["rank"], "rich");
    assert_eq!(limits.json()["tier"], expected["tiers"][2]);
    assert!(limits.json().get("username").is_none());
    assert_eq!(
        h.get("/internal/v1/account/limits", &plain).await.json()["tier"],
        expected["tiers"][1]
    );
    assert_eq!(
        h.get("/internal/v1/account/limits", &Actor::anon())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let key = api_key(&h, &rich).await;
    let me = h
        .public(Method::GET, "/api/v1/me", &random_ip(), Some(&key), None)
        .await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.text());
    assert_eq!(me.json()["username"], "rich_01");
    assert_eq!(me.json()["rank"], "rich");
    assert_eq!(me.json()["tier"]["tier"], "rich");
    let anonymous = h
        .public(Method::GET, "/api/v1/me", &random_ip(), None, None)
        .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn plain_users_solve_the_proof_of_work_and_paid_ranks_never_do(pool: PgPool) {
    let h = Harness::new(pool).await;
    let mut plain = Actor::plain("plain_01");
    plain.ip = random_ip();
    let mut statuses = Vec::new();
    for _ in 0..4 {
        statuses.push(h.create(&plain, &json!({})).await.status);
    }
    assert_eq!(
        statuses,
        [
            StatusCode::CREATED,
            StatusCode::CREATED,
            StatusCode::CREATED,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    let invalid = h
        .create(
            &plain,
            &json!({"pow": {"challenge": "v1.paste.16.1.a.b", "nonce": "1"}}),
        )
        .await;
    assert_eq!(invalid.code(), "pow_invalid");
    let challenge = h
        .post(
            "/internal/v1/pow/challenge",
            &plain,
            &json!({"scope": "paste"}),
        )
        .await
        .json();
    let text = challenge["challenge"].as_str().unwrap().to_owned();
    let bits = u8::try_from(challenge["bits"].as_u64().unwrap()).unwrap();
    let nonce = solve(&text, bits);
    let pow = json!({"challenge": text, "nonce": nonce});
    let solved = h.create(&plain, &json!({"pow": pow})).await;
    assert_eq!(solved.status, StatusCode::CREATED, "{}", solved.text());
    assert_eq!(
        h.create(&plain, &json!({"pow": pow})).await.code(),
        "pow_invalid"
    );
    for rank in [Rank::Rich, Rank::Elite] {
        let paid = Actor::ranked("paid_01", rank);
        for _ in 0..6 {
            let reply = h
                .create(
                    &paid,
                    &json!({"pow": {"challenge": "v1.paste.16.1.a.b", "nonce": "1"}}),
                )
                .await;
            assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
        }
    }
}

#[sqlx::test(migrations = false)]
async fn expiry_and_size_follow_the_tier_with_explanations(pool: PgPool) {
    let h = Harness::new(pool).await;
    let guest = h.create(&Actor::anon(), &json!({"expiry": "never"})).await;
    assert_eq!(guest.status, StatusCode::UNPROCESSABLE_ENTITY);
    let error = &guest.json()["error"];
    assert_eq!(error["fields"]["expiry"], json!(["rank_required"]));
    assert_eq!(
        error["fields_meta"]["expiry"]["allowed"],
        json!(["10m", "1h", "1d", "1w", "1M"])
    );
    let plain = Actor::plain("plain_01");
    let refused = h.create(&plain, &json!({"expiry": "never"})).await;
    assert_eq!(
        refused.json()["error"]["fields_meta"]["expiry"]["allowed"],
        json!(["10m", "1h", "1d", "1w", "1M", "1y"])
    );
    let year = h.create(&plain, &json!({"expiry": "1y"})).await;
    assert_eq!(year.status, StatusCode::CREATED, "{}", year.text());
    let big = "x".repeat(1_048_577);
    let large = h.create(&plain, &json!({"content": big})).await;
    assert_eq!(large.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        large.json()["error"]["fields"]["content"],
        json!(["too_long"])
    );
    assert_eq!(
        large.json()["error"]["fields_meta"]["content"]["limit"],
        1_048_576
    );
    let rich = Actor::ranked("rich_01", Rank::Rich);
    let lasting = h
        .create(&rich, &json!({"expiry": "never", "content": big}))
        .await;
    assert_eq!(lasting.status, StatusCode::CREATED, "{}", lasting.text());
    assert_eq!(lasting.json()["paste"]["expires_at"], Value::Null);
    let public_guest = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            &random_ip(),
            None,
            Some(&json!({"title": "t", "content": "c", "syntax": "text", "visibility": "public", "burn_after_read": false, "password": null, "encrypted": false, "comments_enabled": true, "pow": null})),
        )
        .await;
    assert_eq!(
        public_guest.status,
        StatusCode::CREATED,
        "{}",
        public_guest.text()
    );
    let expires = public_guest.json()["paste"]["expires_at"]
        .as_str()
        .unwrap()
        .to_owned();
    let at = doxland_core::timefmt::parse(&expires).unwrap();
    let month = time::OffsetDateTime::now_utc() + time::Duration::days(30);
    assert!((month - at).whole_seconds().abs() < 120);
    let elite = Actor::ranked("elite_01", Rank::Elite);
    let key = api_key(&h, &elite).await;
    let keyed = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            &random_ip(),
            Some(&key),
            Some(&json!({"title": "t", "content": "c", "syntax": "text", "visibility": "public", "burn_after_read": false, "password": null, "encrypted": false, "comments_enabled": true, "pow": null})),
        )
        .await;
    assert_eq!(keyed.status, StatusCode::CREATED, "{}", keyed.text());
    assert_eq!(keyed.json()["paste"]["expires_at"], Value::Null);
    assert_eq!(keyed.json()["paste"]["author_rank"], "elite");
    assert_eq!(
        header(&keyed, "ratelimit-policy"),
        "\"paste_create\";q=600;w=3600"
    );
    let read = h
        .public(
            Method::GET,
            &format!(
                "/api/v1/pastes/{}",
                keyed.json()["paste"]["id"].as_str().unwrap()
            ),
            &random_ip(),
            Some(&key),
            None,
        )
        .await;
    assert_eq!(
        header(&read, "ratelimit-policy"),
        "\"paste_read\";q=1200;w=60"
    );
}

#[sqlx::test(migrations = false)]
async fn writes_read_the_exact_rank_while_display_may_lag_the_cache(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::ranked("alice_01", Rank::Elite);
    let created = h.create_ok(&alice, &json!({"expiry": "never"})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert_eq!(meta.json()["paste"]["owner_rank"], "elite");
    sqlx::query("UPDATE user_ranks SET rank = 'none', version = version + 1 WHERE user_id = $1")
        .bind(user_of(&alice).0)
        .execute(&h.pool)
        .await
        .unwrap();
    let cached = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert_eq!(cached.json()["paste"]["owner_rank"], "elite");
    let refused = h.create(&alice, &json!({"expiry": "never"})).await;
    assert_eq!(
        refused.json()["error"]["fields"]["expiry"],
        json!(["rank_required"])
    );
    let fresh = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &Actor::anon())
        .await;
    assert_eq!(fresh.json()["paste"]["owner_rank"], Value::Null);
    sqlx::query("UPDATE user_ranks SET rank = 'rich', version = version + 1 WHERE user_id = $1")
        .bind(user_of(&alice).0)
        .execute(&h.pool)
        .await
        .unwrap();
    let granted = h.create(&alice, &json!({"expiry": "never"})).await;
    assert_eq!(granted.status, StatusCode::CREATED, "{}", granted.text());
}

#[sqlx::test(migrations = false)]
async fn edits_and_collections_refuse_with_rank_limits(pool: PgPool) {
    let h = Harness::new(pool).await;
    let plain = Actor::plain("plain_01");
    let created = h.create_ok(&plain, &json!({"title": ""})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    sqlx::query(
        "UPDATE pastes SET revision = 20, updated_at = now(), revision_changes = ARRAY['title'] \
         WHERE id = $1",
    )
    .bind(&id)
    .execute(&h.pool)
    .await
    .unwrap();
    let edit = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &plain,
            &json!({"base_revision": 20, "title": "next", "content": null, "syntax": null, "display": null, "visibility": null, "expiry": "keep", "message": "", "e2e": null}),
        )
        .await;
    assert_eq!(edit.status, StatusCode::CONFLICT, "{}", edit.text());
    assert_eq!(edit.code(), "limit_reached");
    assert_eq!(
        edit.json()["error"]["fields"]["revisions"],
        json!(["rank_limit"])
    );
    for n in 0..20 {
        let made = h
            .post(
                "/internal/v1/collections",
                &plain,
                &json!({"title": format!("c{n}"), "description": "", "visibility": "public"}),
            )
            .await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    }
    let over = h
        .post(
            "/internal/v1/collections",
            &plain,
            &json!({"title": "c20", "description": "", "visibility": "public"}),
        )
        .await;
    assert_eq!(over.code(), "limit_reached");
    assert_eq!(
        over.json()["error"]["fields"]["collections"],
        json!(["rank_limit"])
    );
}
