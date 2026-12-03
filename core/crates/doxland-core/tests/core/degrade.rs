use std::time::Duration;

use axum::body::Body;
use doxland_core::dbhealth;
use doxland_core::http::Listener;
use doxland_core::http::{Trust, ops};
use http::{Method, Request, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, Signing, header, internal_body, paste_body, random_ip};

async fn until_up(h: &Harness) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while h.state.valkey.probe().await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_valkey_outage_keeps_reads_and_refuses_writes(pool: PgPool) {
    let (h, faults) = Harness::with_faults(pool).await;
    let alice = Actor::user("alice_01", "user");
    let id = h
        .create_ok(&alice, &json!({"content": "still readable\n"}))
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    faults.valkey.cut().await;
    let ip = random_ip();
    let raw = h
        .public(Method::GET, &format!("/raw/{id}"), &ip, None, None)
        .await;
    assert_eq!(raw.status, StatusCode::OK, "{}", raw.text());
    assert_eq!(raw.bytes, b"still readable\n");
    assert!(header(&raw, "ratelimit").starts_with("\"paste_read\""));
    assert!(!h.state.valkey.is_up());
    for _ in 0..3 {
        let again = h
            .public(Method::GET, &format!("/raw/{id}"), &ip, None, None)
            .await;
        assert_eq!(again.status, StatusCode::OK);
    }
    let api = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            &ip,
            None,
            None,
        )
        .await;
    assert_eq!(api.status, StatusCode::OK);
    let created = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            &ip,
            None,
            Some(&paste_body(&json!({}))),
        )
        .await;
    assert_eq!(created.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(created.code(), "service_unavailable");
    assert_eq!(header(&created, "retry-after"), "5");
    let deleted = h
        .public(
            Method::DELETE,
            &format!("/api/v1/pastes/{id}"),
            &ip,
            None,
            None,
        )
        .await;
    assert_eq!(deleted.status, StatusCode::SERVICE_UNAVAILABLE);
    let internal = h.create(&Actor::anon(), &json!({})).await;
    assert_eq!(internal.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header(&internal, "retry-after"), "5");
    let viewer = Actor::anon();
    let target = format!("/internal/v1/pastes/{id}/view");
    let signing = Signing::new(Method::GET, &target, &viewer, Vec::new());
    let view = h.signed(&signing).await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.text());
    let replay = h.signed(&signing).await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);
    faults.valkey.restore();
    until_up(&h).await;
    let replay = h.signed(&signing).await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        h.create(&Actor::anon(), &json!({})).await.status,
        StatusCode::CREATED
    );
    doxland_core::jobs::flush_views(&h.state).await.unwrap();
    let meta = h
        .state
        .store
        .get_paste(&doxland_store::PasteId::parse(&id).unwrap())
        .await
        .unwrap();
    assert_eq!(meta.views, 0);
}

#[sqlx::test(migrations = false)]
async fn the_in_process_limiter_never_lets_reads_run_unlimited(pool: PgPool) {
    let (h, faults) = Harness::with_faults(pool).await;
    let id = h
        .create_ok(&Actor::user("alice_01", "user"), &json!({}))
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    faults.valkey.cut().await;
    let ip = random_ip();
    let mut refused = None;
    for attempt in 0..200 {
        let reply = h
            .public(Method::GET, &format!("/raw/{id}"), &ip, None, None)
            .await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(attempt);
            assert!(header(&reply, "retry-after").parse::<u64>().unwrap() >= 1);
            break;
        }
        assert_eq!(reply.status, StatusCode::OK);
    }
    assert!(
        refused.is_some_and(|attempt| (100..=140).contains(&attempt)),
        "{refused:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_database_outage_answers_503_and_fails_readiness(pool: PgPool) {
    let (h, faults) = Harness::with_faults(pool).await;
    let id = h
        .create_ok(&Actor::user("alice_01", "user"), &json!({}))
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ops = ops::router(
        &h.state,
        Listener::new("metrics", ops::CONCURRENCY, Trust::Loopback),
    );
    let ready = Harness::send(&ops, Request::get("/readyz").body(Body::empty()).unwrap()).await;
    assert_eq!(ready.status, StatusCode::OK);
    faults.database.cut().await;
    let ip = random_ip();
    let mut statuses = Vec::new();
    for _ in 0..2 {
        let reply = h
            .public(
                Method::GET,
                &format!("/api/v1/pastes/{id}"),
                &ip,
                None,
                None,
            )
            .await;
        statuses.push(reply.status);
        if reply.status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(reply.code(), "service_unavailable");
            assert_eq!(header(&reply, "retry-after"), "5");
        }
    }
    assert_eq!(
        statuses.last(),
        Some(&StatusCode::SERVICE_UNAVAILABLE),
        "{statuses:?}"
    );
    let ready = Harness::send(&ops, Request::get("/readyz").body(Body::empty()).unwrap()).await;
    assert_eq!(ready.status, StatusCode::SERVICE_UNAVAILABLE);
    let tiers = h
        .public(Method::GET, "/api/v1/ranks", &random_ip(), None, None)
        .await;
    assert_eq!(tiers.status, StatusCode::OK, "{}", tiers.text());
    assert_eq!(
        h.get("/internal/v1/ranks/limits", &Actor::anon())
            .await
            .status,
        StatusCode::OK
    );
    let created = h
        .post(
            "/internal/v1/pastes",
            &Actor::user("bob_02", "user"),
            &internal_body(&json!({})),
        )
        .await;
    assert_eq!(created.status, StatusCode::SERVICE_UNAVAILABLE);
    faults.database.restore();
    let recovered = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let reply = h
                .public(
                    Method::GET,
                    &format!("/api/v1/pastes/{id}"),
                    &random_ip(),
                    None,
                    None,
                )
                .await;
            if reply.status == StatusCode::OK {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
    assert!(recovered.is_ok());
}

#[sqlx::test(migrations = false)]
async fn a_refusing_database_is_answered_at_once_until_it_returns(pool: PgPool) {
    let (h, gate) = Harness::behind_gate(pool).await;
    let alice = Actor::user("alice_01", "user");
    let id = h.create_ok(&alice, &json!({})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!h.state.db.needs_probe());
    assert_eq!(
        dbhealth::probe(&h.state.store, &h.state.db).await,
        dbhealth::Verdict::Up
    );
    gate.close().await;
    let path = format!("/api/v1/pastes/{id}");
    let slow = h
        .public(
            Method::GET,
            "/api/v1/pastes?limit=5",
            &random_ip(),
            None,
            None,
        )
        .await;
    assert_eq!(slow.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(h.state.db.needs_probe(), "a database 503 raises suspicion");
    assert!(h.state.db.is_up(), "suspicion alone refuses nothing");
    assert_eq!(
        dbhealth::probe(&h.state.store, &h.state.db).await,
        dbhealth::Verdict::Down("unreachable")
    );
    assert!(!h.state.db.is_up());
    for _ in 0..3 {
        let started = std::time::Instant::now();
        let reply = h.public(Method::GET, &path, &random_ip(), None, None).await;
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reply.code(), "service_unavailable");
        assert_eq!(header(&reply, "retry-after"), "5");
    }
    let started = std::time::Instant::now();
    let created = h
        .post("/internal/v1/pastes", &alice, &internal_body(&json!({})))
        .await;
    assert!(started.elapsed() < Duration::from_millis(250));
    assert_eq!(created.status, StatusCode::SERVICE_UNAVAILABLE);
    let health = h
        .public(Method::GET, "/api/v1/health", &random_ip(), None, None)
        .await;
    assert_eq!(
        health.status,
        StatusCode::OK,
        "routes without the database stay up"
    );
    let languages = h
        .public(Method::GET, "/api/v1/languages", &random_ip(), None, None)
        .await;
    assert_eq!(languages.status, StatusCode::OK);
    let ops = ops::router(
        &h.state,
        Listener::new("metrics", ops::CONCURRENCY, Trust::Loopback),
    );
    let started = std::time::Instant::now();
    let ready = Harness::send(&ops, Request::get("/readyz").body(Body::empty()).unwrap()).await;
    assert_eq!(ready.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "readiness fails without a ping"
    );
    gate.open().await;
    assert_eq!(
        dbhealth::probe(&h.state.store, &h.state.db).await,
        dbhealth::Verdict::Up
    );
    assert!(h.state.db.is_up());
    assert!(!h.state.db.needs_probe());
    let recovered = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let reply = h.public(Method::GET, &path, &random_ip(), None, None).await;
            if reply.status == StatusCode::OK {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(recovered.is_ok());
}

#[sqlx::test(migrations = false)]
async fn a_sealed_key_service_closes_every_data_route(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let keyd = doxland_seal::client::Keyd::new(doxland_seal::client::KeydConfig::new(
        dir.path().join("keyd.sock"),
        doxland_seal::Principal::Core,
    ));
    let h = Harness::with_keys(pool, doxland_store::Keys::new(keyd)).await;
    assert!(!h.state.store.keys().serving());
    let alice = Actor::plain("sealed_alice");
    for path in [
        "/api/v1/pastes/AAAAAAAAAAAA",
        "/api/v1/pastes?limit=5",
        "/api/v1/days",
        "/api/v1/contests",
        "/api/v1/search?q=sealed",
    ] {
        let reply = h.public(Method::GET, path, &random_ip(), None, None).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(reply.code(), "keys_unavailable");
        assert_eq!(header(&reply, "retry-after"), "30");
    }
    let unaddressed = doxland_core::principal::Ctx {
        principal: doxland_core::principal::Principal::Anon,
        ip: None,
        origin: None,
        onion: false,
        surface: doxland_core::principal::Surface::Public,
        rate: doxland_core::principal::RateSlot::default(),
        page: None,
    };
    for class in [
        doxland_core::ratelimit::Class::Search,
        doxland_core::ratelimit::Class::List,
        doxland_core::ratelimit::Class::EventsStream,
    ] {
        let refused = doxland_core::api::layer::limit(&h.state, &unaddressed, class)
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "keys_unavailable");
    }
    let created = h
        .post("/internal/v1/pastes", &alice, &internal_body(&json!({})))
        .await;
    assert_eq!(created.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header(&created, "retry-after"), "30");
    let health = h
        .public(Method::GET, "/api/v1/health", &random_ip(), None, None)
        .await;
    assert_eq!(health.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_slow_database_ends_reads_at_their_budget_with_a_retryable_answer(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let id = h
        .create_ok(
            &Actor::user("alice_slow", "user"),
            &json!({"visibility": "public"}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut holder = pool.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *holder).await.unwrap();
    sqlx::query("LOCK TABLE pastes IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let deadline = (now + 1_500).to_string();
    let started = std::time::Instant::now();
    let reply = h
        .public_with(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            &[("x-doxland-deadline", deadline.as_str())],
        )
        .await;
    let waited = started.elapsed();
    sqlx::query("ROLLBACK").execute(&mut *holder).await.unwrap();
    assert!(
        reply.status == StatusCode::GATEWAY_TIMEOUT
            || reply.status == StatusCode::SERVICE_UNAVAILABLE,
        "{} {}",
        reply.status,
        reply.text()
    );
    assert_ne!(reply.code(), "internal");
    assert!(waited < Duration::from_secs(6), "{waited:?}");
    let after = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            &random_ip(),
            None,
            None,
        )
        .await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.text());
}
