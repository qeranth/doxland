use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, header, random_ip, solve};

async fn challenge(h: &Harness, actor: &Actor, scope: &str) -> (String, u8) {
    let reply = h
        .post(
            "/internal/v1/pow/challenge",
            actor,
            &json!({"scope": scope}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    (
        body["challenge"].as_str().unwrap().to_owned(),
        u8::try_from(body["bits"].as_u64().unwrap()).unwrap(),
    )
}

#[sqlx::test(migrations = false)]
async fn solved_challenges_are_single_use_and_bound_to_the_ip(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ip = random_ip();
    let actor = Actor::anon_at(&ip);
    let (text, bits) = challenge(&h, &actor, "paste").await;
    assert_eq!(bits, 16);
    assert!(text.starts_with("v1.paste.16."));
    let nonce = solve(&text, bits);
    let pow = json!({"challenge": text, "nonce": nonce});
    let elsewhere = h.create(&Actor::anon(), &json!({"pow": pow})).await;
    assert_eq!(elsewhere.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(elsewhere.code(), "pow_invalid");
    let created = h.create(&actor, &json!({"pow": pow})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let reused = h.create(&actor, &json!({"pow": pow})).await;
    assert_eq!(reused.code(), "pow_invalid");
    let malformed = h
        .create(&actor, &json!({"pow": {"challenge": "v1.x", "nonce": "1"}}))
        .await;
    assert_eq!(malformed.code(), "pow_invalid");
    let shape = h
        .create(&actor, &json!({"pow": {"challenge": "v1.x"}}))
        .await;
    assert_eq!(shape.json()["error"]["fields"]["pow"], json!(["invalid"]));
}

#[sqlx::test(migrations = false)]
async fn difficulty_rises_with_issued_challenges(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon_at(&random_ip());
    let mut bits = Vec::new();
    for _ in 0..16 {
        bits.push(challenge(&h, &actor, "report").await.1);
    }
    assert_eq!(bits[0], 16);
    assert_eq!(bits[9], 16);
    assert_eq!(bits[10], 17);
    assert_eq!(bits[15], 18);
}

#[sqlx::test(migrations = false)]
async fn registration_challenges_verify_through_web(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::anon_at(&random_ip());
    let (text, bits) = challenge(&h, &actor, "register").await;
    let nonce = solve(&text, bits);
    let body = json!({"scope": "register", "challenge": text, "nonce": nonce});
    let ok = h.post("/internal/v1/pow/verify", &actor, &body).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    assert_eq!(ok.json(), json!({"valid": true}));
    let again = h.post("/internal/v1/pow/verify", &actor, &body).await;
    assert_eq!(again.code(), "pow_invalid");
    let (paste_text, paste_bits) = challenge(&h, &actor, "paste").await;
    let wrong_scope = h
        .post(
            "/internal/v1/pow/verify",
            &actor,
            &json!({"scope": "register", "challenge": paste_text, "nonce": solve(&paste_text, paste_bits)}),
        )
        .await;
    assert_eq!(wrong_scope.code(), "pow_invalid");
    let bad_scope = h
        .post(
            "/internal/v1/pow/challenge",
            &actor,
            &json!({"scope": "login"}),
        )
        .await;
    assert_eq!(
        bad_scope.json()["error"]["fields"]["scope"],
        json!(["invalid"])
    );
}

#[sqlx::test(migrations = false)]
async fn public_challenges_carry_rate_headers(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ip = "203.0.113.77";
    let reply = h
        .public(
            Method::GET,
            "/api/v1/pow/challenge?scope=paste",
            ip,
            None,
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(
        header(&reply, "ratelimit-policy"),
        "\"pow_challenge\";q=60;w=600"
    );
    assert!(header(&reply, "ratelimit").starts_with("\"pow_challenge\";r=19;t="));
    let text = reply.json()["challenge"].as_str().unwrap().to_owned();
    let nonce = solve(&text, 16);
    let created = h
        .public(
            Method::POST,
            "/api/v1/pastes",
            ip,
            None,
            Some(&crate::common::paste_body(
                &json!({"pow": {"challenge": text, "nonce": nonce}}),
            )),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert_eq!(
        header(&created, "ratelimit-policy"),
        "\"paste_create\";q=20;w=3600"
    );
    let register = h
        .public(
            Method::GET,
            "/api/v1/pow/challenge?scope=register",
            ip,
            None,
            None,
        )
        .await;
    assert_eq!(register.status, StatusCode::OK, "{}", register.text());
    assert!(register.json()["challenge"].as_str().unwrap().len() > 10);
    let unknown = h
        .public(
            Method::GET,
            "/api/v1/pow/challenge?scope=login",
            ip,
            None,
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
}
