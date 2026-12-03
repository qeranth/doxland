use doxland_core::ratelimit::{Class, Limiter, Subject, check};
use doxland_store::{IpHash, PasteId, Tier};
use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, header, paste_body, random_ip};

fn limiter(h: &Harness) -> Limiter<'_> {
    Limiter {
        valkey: &h.state.valkey,
        local: &h.state.local_limits,
        actor: "anon",
        tier: Tier::Guest,
    }
}

#[sqlx::test(migrations = false)]
async fn gcra_allows_the_burst_then_refuses(pool: PgPool) {
    let h = Harness::new(pool).await;
    let subject = Subject::Ip(IpHash(doxland_core::crypto::random_bytes::<16>()));
    let mut remaining = Vec::new();
    for _ in 0..3 {
        let state = check(limiter(&h), Class::ReportCreate, &subject)
            .await
            .unwrap();
        remaining.push(state.remaining);
    }
    assert_eq!(remaining, [2, 1, 0]);
    assert!(
        check(limiter(&h), Class::ReportCreate, &subject)
            .await
            .is_err()
    );
    let subject = Subject::PasteIp(
        PasteId::parse("Ab3dE5gH9jK1").unwrap(),
        IpHash(doxland_core::crypto::random_bytes::<16>()),
    );
    let quota = Class::PasteConsume.quota(&subject, Tier::Guest);
    for expected in (0..quota.b).rev() {
        let state = check(limiter(&h), Class::PasteConsume, &subject)
            .await
            .unwrap();
        assert_eq!(state.remaining, u64::from(expected));
    }
    let (error, state) = check(limiter(&h), Class::PasteConsume, &subject)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(state.remaining, 0);
    assert!(state.reset_secs > 0);
}

#[sqlx::test(migrations = false)]
async fn anonymous_creation_without_pow_is_stricter(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon_at(&random_ip());
    assert_eq!(
        h.create(&actor, &json!({})).await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        h.create(&actor, &json!({})).await.status,
        StatusCode::CREATED
    );
    let refused = h.create(&actor, &json!({})).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.code(), "rate_limited");
    let retry = header(&refused, "retry-after").parse::<u64>().unwrap();
    assert!((1..=900).contains(&retry));
    assert_eq!(refused.json()["error"]["retry_after"], retry);
    let invalid_json = h
        .signed(&crate::common::Signing::new(
            Method::POST,
            "/internal/v1/pastes",
            &actor,
            b"{".to_vec(),
        ))
        .await;
    assert_eq!(invalid_json.status, StatusCode::TOO_MANY_REQUESTS);
    let user = Actor::user("alice_01", "user");
    assert_eq!(
        h.create(&user, &json!({})).await.status,
        StatusCode::CREATED
    );

    let ip = "198.51.100.90";
    for _ in 0..2 {
        let ok = h
            .public(
                Method::POST,
                "/api/v1/pastes",
                ip,
                None,
                Some(&paste_body(&json!({}))),
            )
            .await;
        assert_eq!(ok.status, StatusCode::CREATED);
    }
    let limited = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            ip,
            None,
            Some(&paste_body(&json!({}))),
        )
        .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        header(&limited, "ratelimit-policy"),
        "\"paste_create_nopow\";q=4;w=3600"
    );
    assert!(header(&limited, "ratelimit").starts_with("\"paste_create_nopow\";r=0;t="));
    assert!(!header(&limited, "retry-after").is_empty());
}
