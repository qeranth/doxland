use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use doxland_core::http::conditional::{Coding, download_tag, raw_tag};
use http::{Method, Request, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, header, random_ip};

async fn get(h: &Harness, method: Method, target: &str, ip: &str, extra: &[(&str, &str)]) -> Reply {
    let mut builder = Request::builder()
        .method(method)
        .uri(target)
        .header("x-forwarded-for", ip);
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:40000".parse().unwrap(),
    ));
    Harness::send(&h.public, request).await
}

async fn stored_blob(h: &Harness, id: &str) -> String {
    let hash: Vec<u8> = sqlx::query_scalar("SELECT blob_hash FROM pastes WHERE id = $1")
        .bind(id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    hex::encode(hash)
}

async fn public_paste(h: &Harness, content: &str, visibility: &str) -> String {
    h.create_ok(
        &Actor::user("alice_01", "user"),
        &json!({"content": content, "visibility": visibility, "syntax": "text"}),
    )
    .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn remaining(reply: &Reply) -> u64 {
    header(reply, "ratelimit")
        .split("r=")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .unwrap()
        .parse()
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn raw_reads_answer_preconditions_with_304(pool: PgPool) {
    let h = Harness::new(pool).await;
    let id = public_paste(&h, "hello world\n", "public").await;
    let ip = random_ip();
    let target = format!("/raw/{id}");
    let first = get(&h, Method::GET, &target, &ip, &[]).await;
    assert_eq!(first.status, StatusCode::OK);
    let etag = header(&first, "etag");
    let blob = stored_blob(&h, &id).await;
    assert_eq!(
        etag,
        format!("\"{}\"", raw_tag(&id, &blob, Coding::Identity))
    );
    let modified = header(&first, "last-modified");
    assert!(modified.ends_with(" GMT"));
    assert_eq!(header(&first, "accept-ranges"), "bytes");
    let weak = format!("W/{etag}");
    for inm in [
        etag.as_str(),
        weak.as_str(),
        "*",
        &format!("\"other\", {etag}"),
    ] {
        let reply = get(&h, Method::GET, &target, &ip, &[("if-none-match", inm)]).await;
        assert_eq!(reply.status, StatusCode::NOT_MODIFIED, "{inm}");
        assert!(reply.bytes.is_empty());
        assert_eq!(header(&reply, "etag"), etag);
        assert_eq!(header(&reply, "last-modified"), modified);
        assert_eq!(header(&reply, "cache-control"), "public, max-age=60");
        assert_eq!(header(&reply, "vary"), "accept-encoding");
        assert_eq!(header(&reply, "x-content-type-options"), "nosniff");
        assert!(reply.headers.get("content-type").is_none());
        assert!(reply.headers.get("content-length").is_none());
        assert!(!header(&reply, "ratelimit").is_empty());
    }
    let other = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("if-none-match", "\"other\"")],
    )
    .await;
    assert_eq!(other.status, StatusCode::OK);
    assert_eq!(other.bytes, b"hello world\n");
    let since = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("if-modified-since", &modified)],
    )
    .await;
    assert_eq!(since.status, StatusCode::NOT_MODIFIED);
    for (inm, ims) in [("garbage", modified.as_str()), ("", modified.as_str())] {
        let mut extra = vec![("if-modified-since", ims)];
        if !inm.is_empty() {
            extra.push(("if-none-match", inm));
        }
        let reply = get(&h, Method::GET, &target, &ip, &extra).await;
        assert_eq!(reply.status, StatusCode::NOT_MODIFIED, "{inm:?}");
    }
    for ims in [
        "Sun, 06 Nov 1994 08:49:37 GMT",
        "Sunday, 06-Nov-94 08:49:37 GMT",
        "yesterday",
    ] {
        let reply = get(&h, Method::GET, &target, &ip, &[("if-modified-since", ims)]).await;
        assert_eq!(reply.status, StatusCode::OK, "{ims}");
    }
    let both = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[
            ("if-none-match", "\"other\""),
            ("if-modified-since", &modified),
        ],
    )
    .await;
    assert_eq!(both.status, StatusCode::OK);
    let spender = random_ip();
    let mut seen = Vec::new();
    for _ in 0..5 {
        let reply = get(
            &h,
            Method::GET,
            &target,
            &spender,
            &[("if-none-match", &etag)],
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_MODIFIED);
        seen.push(remaining(&reply));
    }
    assert!(seen[4] + 3 <= seen[0], "{seen:?}");
}

#[sqlx::test(migrations = false)]
async fn single_ranges_answer_206_and_unsatisfiable_ones_416(pool: PgPool) {
    let h = Harness::new(pool).await;
    let content = "0123456789".repeat(200);
    let id = public_paste(&h, &content, "public").await;
    let ip = random_ip();
    let target = format!("/raw/{id}");
    let identity = format!(
        "\"{}\"",
        raw_tag(&id, &stored_blob(&h, &id).await, Coding::Identity)
    );
    for (range, start, end) in [
        ("bytes=0-9", 0, 9),
        ("bytes=-5", 1995, 1999),
        ("bytes=1995-", 1995, 1999),
        ("bytes=1990-5000", 1990, 1999),
        ("bytes=7-7", 7, 7),
    ] {
        let reply = get(
            &h,
            Method::GET,
            &target,
            &ip,
            &[("range", range), ("accept-encoding", "zstd, gzip")],
        )
        .await;
        assert_eq!(reply.status, StatusCode::PARTIAL_CONTENT, "{range}");
        assert_eq!(
            header(&reply, "content-range"),
            format!("bytes {start}-{end}/2000")
        );
        assert_eq!(
            header(&reply, "content-length"),
            (end - start + 1).to_string()
        );
        assert_eq!(reply.bytes, content.as_bytes()[start..=end]);
        assert!(reply.headers.get("content-encoding").is_none());
        assert_eq!(header(&reply, "etag"), identity);
        assert_eq!(header(&reply, "cache-control"), "public, max-age=60");
        assert_eq!(header(&reply, "vary"), "accept-encoding");
    }
    for range in ["bytes=2000-", "bytes=-0", "bytes=99999-"] {
        let reply = get(&h, Method::GET, &target, &ip, &[("range", range)]).await;
        assert_eq!(reply.status, StatusCode::RANGE_NOT_SATISFIABLE, "{range}");
        assert_eq!(header(&reply, "content-range"), "bytes */2000");
        let envelope = reply.json();
        assert_eq!(envelope["error"]["code"], "range_not_satisfiable");
        assert_eq!(
            envelope["error"]["message"],
            "The requested range is not satisfiable."
        );
        assert_eq!(
            envelope["error"]["request_id"],
            header(&reply, "x-request-id").as_str()
        );
    }
    for range in ["bytes=0-1,5-6", "lines=0-1", "bytes=9-1", "bytes=abc"] {
        let reply = get(&h, Method::GET, &target, &ip, &[("range", range)]).await;
        assert_eq!(reply.status, StatusCode::OK, "{range}");
        assert_eq!(reply.bytes.len(), 2000);
    }
    let resumed = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("range", "bytes=0-0"), ("if-range", &identity)],
    )
    .await;
    assert_eq!(resumed.status, StatusCode::PARTIAL_CONTENT);
    let zstd_tag = format!(
        "\"{}\"",
        raw_tag(&id, &stored_blob(&h, &id).await, Coding::Zstd)
    );
    let weak = format!("W/{identity}");
    for if_range in [
        zstd_tag.as_str(),
        weak.as_str(),
        "Sat, 31 Oct 2026 09:00:00 GMT",
    ] {
        let reply = get(
            &h,
            Method::GET,
            &target,
            &ip,
            &[("range", "bytes=0-0"), ("if-range", if_range)],
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{if_range}");
        assert_eq!(reply.bytes.len(), 2000);
    }
}

#[sqlx::test(migrations = false)]
async fn raw_bodies_use_the_stored_zstd_frame_or_gzip(pool: PgPool) {
    let h = Harness::new(pool).await;
    let content = "the quick brown fox jumps over the lazy dog\n".repeat(60);
    let id = public_paste(&h, &content, "public").await;
    let ip = random_ip();
    let target = format!("/raw/{id}");
    let zstd = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("accept-encoding", "gzip, zstd")],
    )
    .await;
    assert_eq!(zstd.status, StatusCode::OK);
    assert_eq!(header(&zstd, "content-encoding"), "zstd");
    assert_eq!(
        header(&zstd, "content-length"),
        zstd.bytes.len().to_string()
    );
    let decoded = zstd::stream::decode_all(zstd.bytes.as_slice()).unwrap();
    assert_eq!(decoded, content.as_bytes());
    let zstd_tag = header(&zstd, "etag");
    let not_modified = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("accept-encoding", "zstd"), ("if-none-match", &zstd_tag)],
    )
    .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    let changed_coding = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("if-none-match", &zstd_tag)],
    )
    .await;
    assert_eq!(changed_coding.status, StatusCode::OK);
    assert_ne!(header(&changed_coding, "etag"), zstd_tag);
    let gzip = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("accept-encoding", "gzip")],
    )
    .await;
    assert_eq!(header(&gzip, "content-encoding"), "gzip");
    let mut decoder = flate2::read::GzDecoder::new(gzip.bytes.as_slice());
    let mut text = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut text).unwrap();
    assert_eq!(text, content);
    let refused = get(
        &h,
        Method::GET,
        &target,
        &ip,
        &[("accept-encoding", "zstd;q=0, gzip;q=0")],
    )
    .await;
    assert!(refused.headers.get("content-encoding").is_none());
    assert_eq!(refused.bytes, content.as_bytes());
    let small = public_paste(&h, "tiny", "public").await;
    let tiny = get(
        &h,
        Method::GET,
        &format!("/raw/{small}"),
        &ip,
        &[("accept-encoding", "gzip")],
    )
    .await;
    assert!(tiny.headers.get("content-encoding").is_none());
    let head = get(
        &h,
        Method::HEAD,
        &target,
        &ip,
        &[("accept-encoding", "gzip")],
    )
    .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.bytes.is_empty());
    assert_eq!(
        header(&head, "content-length"),
        gzip.bytes.len().to_string()
    );
    assert_eq!(header(&head, "etag"), header(&gzip, "etag"));
    assert_eq!(header(&head, "content-encoding"), "gzip");
}

async fn api_key(h: &Harness, actor: &Actor) -> String {
    let reply = h
        .post(
            "/internal/v1/account/api-keys",
            actor,
            &json!({"name": "cli"}),
        )
        .await;
    reply.json()["key"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn uncacheable_reads_get_no_validators_and_no_ranges(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let key = api_key(&h, &alice).await;
    let private = h
        .create_ok(
            &alice,
            &json!({"visibility": "private", "content": "secret stuff\n"}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let auth = format!("Bearer {key}");
    let ip = random_ip();
    let reply = get(
        &h,
        Method::GET,
        &format!("/raw/{private}"),
        &ip,
        &[
            ("authorization", &auth),
            ("range", "bytes=0-1"),
            ("if-none-match", "*"),
        ],
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.bytes.starts_with(b"RFhFMg"));
    assert!(reply.headers.get("etag").is_none());
    assert!(reply.headers.get("last-modified").is_none());
    assert_eq!(header(&reply, "accept-ranges"), "none");
    assert_eq!(header(&reply, "cache-control"), "no-store, private");
    assert_eq!(header(&reply, "vary"), "accept-encoding");
    let private = h.create_ok(&alice, &json!({"visibility": "private"})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = get(
        &h,
        Method::GET,
        &format!("/raw/{private}"),
        &ip,
        &[("if-none-match", "*")],
    )
    .await;
    assert_eq!(reply.code(), "not_found");
    assert!(reply.headers.get("etag").is_none());
    let burn = h.create_ok(&alice, &json!({"burn_after_read": true})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = get(
        &h,
        Method::GET,
        &format!("/raw/{burn}"),
        &ip,
        &[("range", "bytes=0-1")],
    )
    .await;
    assert_eq!(reply.code(), "burn_confirmation_required");
    let api = get(
        &h,
        Method::GET,
        &format!("/api/v1/pastes/{private}"),
        &ip,
        &[("authorization", &auth)],
    )
    .await;
    assert_eq!(api.status, StatusCode::OK);
    assert!(api.headers.get("etag").is_none());
    assert_eq!(header(&api, "cache-control"), "no-store");
    assert_eq!(header(&api, "accept-ranges"), "none");
}

#[sqlx::test(migrations = false)]
async fn api_reads_validate_the_body_and_count_views_only_on_200(pool: PgPool) {
    let h = Harness::new(pool).await;
    let id = public_paste(&h, "counted\n", "public").await;
    let ip = random_ip();
    let target = format!("/api/v1/pastes/{id}");
    let first = get(&h, Method::GET, &target, &ip, &[]).await;
    assert_eq!(first.status, StatusCode::OK);
    let etag = header(&first, "etag");
    assert_eq!(
        etag,
        format!(
            "\"{}\"",
            doxland_core::http::conditional::api_tag(&first.bytes)
        )
    );
    assert_eq!(header(&first, "cache-control"), "no-cache");
    assert_eq!(header(&first, "accept-ranges"), "none");
    assert_eq!(
        header(&first, "vary"),
        "accept-encoding, authorization, cookie"
    );
    for _ in 0..3 {
        let reply = get(
            &h,
            Method::GET,
            &target,
            &random_ip(),
            &[("if-none-match", &etag)],
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_MODIFIED);
        assert!(reply.bytes.is_empty());
        assert_eq!(header(&reply, "etag"), etag);
        assert_eq!(header(&reply, "cache-control"), "no-cache");
        assert_eq!(
            header(&reply, "vary"),
            "accept-encoding, authorization, cookie"
        );
    }
    doxland_core::jobs::flush_views(&h.state).await.unwrap();
    let meta = h
        .state
        .store
        .get_paste(&doxland_store::PasteId::parse(&id).unwrap())
        .await
        .unwrap();
    assert_eq!(meta.views, 1);
    let ranged = get(&h, Method::GET, &target, &ip, &[("range", "bytes=0-1")]).await;
    assert_eq!(ranged.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn internal_content_carries_the_download_tag(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_01", "user");
    let id = public_paste(&h, "download me\n", "public").await;
    let reply = h
        .get(&format!("/internal/v1/pastes/{id}/content"), &Actor::anon())
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json()["etag"],
        download_tag(&id, &stored_blob(&h, &id).await)
    );
    let private = h.create_ok(&alice, &json!({"visibility": "private"})).await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let owner = Actor::user_with(alice.id().parse().unwrap(), "alice_01", "user");
    let reply = h
        .get(&format!("/internal/v1/pastes/{private}/content"), &owner)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.json()["etag"].is_null());
}
