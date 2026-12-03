use doxland_core::crypto::{b64url, random_bytes};
use http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, Signing, random_ip};

fn page_id() -> String {
    b64url(&random_bytes::<16>())
}

async fn on_page(h: &Harness, method: Method, target: &str, actor: &Actor, page: &str) -> Reply {
    let body = if method == Method::GET {
        Vec::new()
    } else {
        serde_json::to_vec(&json!({})).unwrap()
    };
    let mut signing = Signing::new(method, target, actor, body);
    signing.page = Some(page.to_owned());
    h.signed(&signing).await
}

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
async fn a_page_spends_one_token_and_eight_more_reads_are_free(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_01", "user");
    let page = page_id();
    for call in 1..=9 {
        let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &page).await;
        assert_eq!(reply.status, StatusCode::OK, "call {call}");
        assert!(!spent(&h, "list", &actor).await, "call {call}");
    }
    assert!(spent(&h, "page_view", &actor).await);
    let tenth = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &page).await;
    assert_eq!(tenth.status, StatusCode::OK);
    assert!(spent(&h, "list", &actor).await);
}

#[sqlx::test(migrations = false)]
async fn calls_without_a_page_id_spend_their_class_every_time(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_02", "user");
    assert_eq!(
        h.get("/internal/v1/archive", &actor).await.status,
        StatusCode::OK
    );
    assert!(spent(&h, "list", &actor).await);
    assert!(!spent(&h, "page_view", &actor).await);
}

#[sqlx::test(migrations = false)]
async fn writes_inside_a_page_are_always_charged(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_03", "user");
    let page = page_id();
    let mut signing = Signing::new(
        Method::POST,
        "/internal/v1/pastes",
        &actor,
        serde_json::to_vec(&crate::common::internal_body(&json!({}))).unwrap(),
    );
    signing.page = Some(page.clone());
    let created = h.signed(&signing).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert!(spent(&h, "paste_create", &actor).await);
    assert!(spent(&h, "page_view", &actor).await);
}

#[sqlx::test(migrations = false)]
async fn staff_reads_spend_page_view_and_staff_writes_spend_mod(pool: PgPool) {
    let h = Harness::new(pool).await;
    let staff = Actor::user("pages_mod", "moderator");
    let page = page_id();
    for _ in 0..5 {
        let reply = on_page(&h, Method::GET, "/internal/v1/mod/stats", &staff, &page).await;
        assert_eq!(reply.status, StatusCode::OK);
    }
    assert!(spent(&h, "page_view", &staff).await);
    assert!(!spent(&h, "mod", &staff).await);
    let reply = h.get("/internal/v1/mod/stats", &staff).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(spent(&h, "mod", &staff).await);
}

#[sqlx::test(migrations = false)]
async fn guests_open_many_more_pages_than_calls_without_page_ids(pool: PgPool) {
    let h = Harness::new(pool).await;
    let paged = Actor::anon_at(&random_ip());
    for number in 0..50 {
        let page = page_id();
        for call in 0..3 {
            let reply = on_page(&h, Method::GET, "/internal/v1/archive", &paged, &page).await;
            assert_eq!(reply.status, StatusCode::OK, "page {number} call {call}");
        }
    }
    let unpaged = Actor::anon_at(&random_ip());
    let mut refused = None;
    for call in 0..150 {
        if h.get("/internal/v1/archive", &unpaged).await.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(call);
            break;
        }
    }
    assert!(refused.is_some_and(|call| call <= 60), "{refused:?}");
}

#[sqlx::test(migrations = false)]
async fn page_ids_are_signed_and_only_web_page_actors_carry_them(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_04", "user");
    let page = page_id();
    let mut unsigned = Signing::new(Method::GET, "/internal/v1/archive", &actor, Vec::new());
    unsigned.headers.push(("x-doxland-page", page.clone()));
    assert_eq!(h.signed(&unsigned).await.status, StatusCode::UNAUTHORIZED);
    for bad in ["short", "AAECAwQFBgcICQoLDA0ODx", "AAECAwQFBgcICQoLDA0OD=="] {
        let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, bad).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    let mut twice = Signing::new(Method::GET, "/internal/v1/archive", &actor, Vec::new());
    twice.page = Some(page.clone());
    twice.headers.push(("x-doxland-page", page.clone()));
    assert_eq!(h.signed(&twice).await.status, StatusCode::UNAUTHORIZED);
    let scanner = Actor::scanner();
    let reply = on_page(&h, Method::GET, "/internal/v1/languages", &scanner, &page).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let good = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &page).await;
    assert_eq!(good.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn without_valkey_pages_are_counted_in_memory(pool: PgPool) {
    let (h, faults) = Harness::with_faults(pool).await;
    let actor = Actor::anon_at(&random_ip());
    faults.valkey.cut().await;
    let page = page_id();
    for call in 1..=12 {
        let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &page).await;
        assert_eq!(reply.status, StatusCode::OK, "call {call}");
    }
    assert!(h.state.pages.sweep(std::time::Instant::now()) >= 1);
    faults.valkey.restore();
}

fn prefetch_id() -> String {
    format!("{}.p", page_id())
}

#[sqlx::test(migrations = false)]
async fn a_prefetch_spends_its_own_bucket_and_never_a_page_view(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_05", "user");
    let page = prefetch_id();
    for call in 1..=9 {
        let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &page).await;
        assert_eq!(reply.status, StatusCode::OK, "call {call}");
    }
    assert!(spent(&h, "page_prefetch", &actor).await);
    assert!(!spent(&h, "page_view", &actor).await);
    assert!(!spent(&h, "list", &actor).await);
    let navigate = page.trim_end_matches(".p").to_owned();
    let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &navigate).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(spent(&h, "page_view", &actor).await);
}

#[sqlx::test(migrations = false)]
async fn prefetches_that_would_count_burn_mint_or_write_are_refused_without_effect(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("pages_06", "user");
    let created = h.create_ok(&owner, &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let viewer = Actor::user("pages_07", "user");
    for target in [
        format!("/internal/v1/pastes/{id}/view"),
        format!("/internal/v1/pastes/{id}/content"),
        format!("/internal/v1/pastes/{id}/meta"),
        format!("/internal/v1/pastes/{id}/next"),
        "/internal/v1/discover/random".to_owned(),
        "/internal/v1/notifications".to_owned(),
        "/internal/v1/no-such-route".to_owned(),
    ] {
        let reply = on_page(&h, Method::GET, &target, &viewer, &prefetch_id()).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{target}");
        assert_eq!(reply.code(), "prefetch_refused", "{target}");
    }
    for target in ["/internal/v1/pow/challenge", "/internal/v1/archive"] {
        let reply = on_page(&h, Method::POST, target, &viewer, &prefetch_id()).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{target}");
        assert_eq!(reply.code(), "prefetch_refused", "{target}");
    }
    assert!(!spent(&h, "page_prefetch", &viewer).await);
    assert!(!spent(&h, "page_view", &viewer).await);
    assert!(!spent(&h, "pow_challenge", &viewer).await);
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &owner)
        .await;
    assert_eq!(meta.json()["paste"]["views"], 0);
}

#[sqlx::test(migrations = false)]
async fn prefetch_marks_are_signed_and_only_web_page_actors_carry_them(pool: PgPool) {
    let h = Harness::new(pool).await;
    let actor = Actor::user("pages_08", "user");
    let page = prefetch_id();
    let mut swapped = Signing::new(Method::GET, "/internal/v1/archive", &actor, Vec::new());
    swapped.page = Some(page.trim_end_matches(".p").to_owned());
    let mut request = swapped.request();
    request
        .headers_mut()
        .insert("x-doxland-page", page.parse().unwrap());
    assert_eq!(
        Harness::send(&h.internal, request).await.status,
        StatusCode::UNAUTHORIZED
    );
    for bad in [
        format!("{page}.p"),
        page.replace(".p", ".q"),
        page.replace(".p", ".P"),
    ] {
        let reply = on_page(&h, Method::GET, "/internal/v1/archive", &actor, &bad).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    let scanner = Actor::scanner();
    let reply = on_page(&h, Method::GET, "/internal/v1/languages", &scanner, &page).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let anon = Actor::anon_at(&random_ip());
    let reply = on_page(&h, Method::GET, "/internal/v1/archive", &anon, &page).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn the_prefetch_bucket_is_bounded_on_its_own(pool: PgPool) {
    let h = Harness::new(pool).await;
    let guest = Actor::anon_at(&random_ip());
    let mut refused = None;
    for number in 0..80 {
        let reply = on_page(
            &h,
            Method::GET,
            "/internal/v1/archive",
            &guest,
            &prefetch_id(),
        )
        .await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(number);
            break;
        }
        assert_eq!(reply.status, StatusCode::OK, "prefetch {number}");
    }
    assert!(
        refused.is_some_and(|n| (30..=40).contains(&n)),
        "{refused:?}"
    );
    let reply = on_page(&h, Method::GET, "/internal/v1/archive", &guest, &page_id()).await;
    assert_eq!(reply.status, StatusCode::OK);
}
