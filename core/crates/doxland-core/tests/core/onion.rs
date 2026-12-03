use std::net::{Ipv6Addr, SocketAddr};

use axum::body::Body;
use axum::extract::ConnectInfo;
use http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::api_v1::{api_key, session, session_router};
use crate::common::{Actor, BASE_URL, Harness, ONION_BASE_URL, Reply, header, paste_body};

fn circuit(n: u32) -> String {
    Ipv6Addr::from_bits(0xfc00_dead_beef_4dad_0000_0000_0000_0000 | u128::from(n)).to_string()
}

async fn create(h: &Harness, ip: &str, key: Option<&str>, idempotency: Option<&str>) -> Reply {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/pastes")
        .header("x-forwarded-for", ip)
        .header("content-type", "application/json");
    if let Some(key) = key {
        builder = builder.header("authorization", format!("Bearer {key}"));
    }
    if let Some(idempotency) = idempotency {
        builder = builder.header("idempotency-key", idempotency);
    }
    let mut request = builder
        .body(Body::from(
            serde_json::to_vec(&paste_body(&json!({"syntax": "text"}))).unwrap(),
        ))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    Harness::send(&h.public, request).await
}

fn assert_urls(paste: &Value, base: &str) {
    let id = paste["id"].as_str().unwrap();
    assert_eq!(paste["url"], format!("{base}/p/{id}"), "{paste}");
    assert_eq!(paste["raw_url"], format!("{base}/raw/{id}"), "{paste}");
}

#[sqlx::test(migrations = false)]
async fn public_api_urls_follow_the_origin(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = create(&h, &circuit(7), None, None).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let paste = created.json()["paste"].clone();
    assert_urls(&paste, ONION_BASE_URL);
    let id = paste["id"].as_str().unwrap().to_owned();
    for (ip, base) in [
        (circuit(8), ONION_BASE_URL),
        ("198.51.100.41".to_owned(), BASE_URL),
        ("fc00:dead:beef:4dad:0:1:2:3".to_owned(), BASE_URL),
    ] {
        let read = h
            .public(
                Method::GET,
                &format!("/api/v1/pastes/{id}"),
                &ip,
                None,
                None,
            )
            .await;
        assert_eq!(read.status, StatusCode::OK, "{}", read.text());
        assert_urls(&read.json()["paste"], base);
        let listed = h
            .public(Method::GET, "/api/v1/pastes", &ip, None, None)
            .await;
        assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
        let items = listed.json()["items"].as_array().unwrap().clone();
        assert!(!items.is_empty());
        for item in &items {
            assert_urls(item, base);
        }
    }
    let clear = create(&h, "198.51.100.42", None, None).await;
    assert_eq!(clear.status, StatusCode::CREATED, "{}", clear.text());
    assert_urls(&clear.json()["paste"], BASE_URL);
}

#[sqlx::test(migrations = false)]
async fn the_session_api_reads_the_onion_from_the_signed_client_address(pool: PgPool) {
    let h = Harness::new(pool).await;
    let created = create(&h, "198.51.100.43", None, None).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let id = created.json()["paste"]["id"].as_str().unwrap().to_owned();
    let router = session_router(&h);
    for (ip, base) in [
        (circuit(9), ONION_BASE_URL),
        ("2001:db8:1:2::9".to_owned(), BASE_URL),
        ("fc00:dead:beef:4dad:0:1:2:3".to_owned(), BASE_URL),
    ] {
        let reader = Actor::anon_at(&ip);
        let reply = session(
            &router,
            Method::GET,
            &format!("/internal/v1/api/pastes/{id}"),
            &reader,
            None,
            &[],
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{ip}: {}", reply.text());
        assert_urls(&reply.json()["paste"], base);
    }
}

#[sqlx::test(migrations = false)]
async fn a_replayed_create_follows_the_replaying_origin(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let owner = Actor::user("onion_owner", "user");
    let key = api_key(&h, &owner).await;
    let first = create(&h, "198.51.100.44", Some(&key), Some("onion-replay-0001")).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert_urls(&first.json()["paste"], BASE_URL);
    let replayed = create(&h, &circuit(10), Some(&key), Some("onion-replay-0001")).await;
    assert_eq!(replayed.status, StatusCode::CREATED, "{}", replayed.text());
    assert_eq!(header(&replayed, "idempotency-replayed"), "true");
    assert_eq!(replayed.json()["paste"]["id"], first.json()["paste"]["id"]);
    assert_urls(&replayed.json()["paste"], ONION_BASE_URL);
    let again = create(&h, "198.51.100.45", Some(&key), Some("onion-replay-0001")).await;
    assert_eq!(again.json()["paste"], first.json()["paste"]);
}

#[sqlx::test(migrations = false)]
async fn every_circuit_has_its_own_budget(pool: PgPool) {
    let h = Harness::new(pool).await;
    let first = circuit(0x1_0001);
    let mut refused = None;
    for _ in 0..10 {
        let reply = create(&h, &first, None, None).await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(reply);
            break;
        }
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    }
    let refused = refused.expect("one circuit runs out of anonymous creates");
    assert!(header(&refused, "ratelimit-policy").starts_with("\"paste_create"));
    let second = create(&h, &circuit(0x1_0002), None, None).await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.text());
    let near = create(&h, "fc00:dead:beef:4dad:0:1:2:3", None, None).await;
    assert_eq!(near.status, StatusCode::CREATED, "{}", near.text());
}
