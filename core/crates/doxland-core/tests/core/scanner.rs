use http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use crate::common::{Actor, Harness};

#[sqlx::test(migrations = false)]
async fn scanner_reads_content_and_files_flags(pool: PgPool) {
    let h = Harness::new(pool).await;
    let scanner = Actor::scanner();
    let created = h
        .create_ok(
            &Actor::anon(),
            &json!({"content": "key = AKIAIOSFODNN7EXAMPLE\n"}),
        )
        .await;
    let id = created["paste"]["id"].as_str().unwrap().to_owned();
    let target = h
        .get(&format!("/internal/v1/scanner/pastes/{id}"), &scanner)
        .await;
    assert_eq!(target.status, StatusCode::OK, "{}", target.text());
    let body = target.json();
    assert_eq!(body["content"], "key = AKIAIOSFODNN7EXAMPLE\n");
    assert_eq!(
        body["blocklist"],
        json!({"exact": false, "normalized": false})
    );
    let blob = body["blob_hash"].as_str().unwrap().to_owned();
    let flag = json!({
        "paste_id": id,
        "blob_hash": blob,
        "flag_type": "secret_leak",
        "severity": "high",
        "detector": "secret.aws_access_key",
        "summary": "AWS access key id",
        "evidence": [{"line": 1, "excerpt": "AKIA************MPLE"}]
    });
    let first = h.post("/internal/v1/scanner/flags", &scanner, &flag).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert_eq!(first.json()["created"], true);
    let second = h.post("/internal/v1/scanner/flags", &scanner, &flag).await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.json()["created"], false);
    assert_eq!(second.json()["flag"]["id"], first.json()["flag"]["id"]);
    let mut stale = flag.clone();
    stale["blob_hash"] = json!("ab".repeat(32));
    let refused = h.post("/internal/v1/scanner/flags", &scanner, &stale).await;
    assert_eq!(refused.code(), "stale_blob");
    let mut leaky = flag.clone();
    leaky["evidence"] = json!([{"line": 1, "excerpt": "x".repeat(121)}]);
    assert_eq!(
        h.post("/internal/v1/scanner/flags", &scanner, &leaky)
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let moderator = Actor::user("mod_ayse", "moderator");
    let flag_id = first.json()["flag"]["id"].as_str().unwrap().to_owned();
    let detail = h
        .get(&format!("/internal/v1/mod/flags/{flag_id}"), &moderator)
        .await;
    assert_eq!(detail.json()["paste"]["id"], id);
    let resolved = h
        .post(
            &format!("/internal/v1/mod/flags/{flag_id}/resolve"),
            &moderator,
            &json!({"status": "confirmed", "note": "rotated"}),
        )
        .await;
    assert_eq!(resolved.json()["flag"]["status"], "confirmed");
    let wrong = h
        .post(
            &format!("/internal/v1/mod/flags/{flag_id}/resolve"),
            &moderator,
            &json!({"status": "resolved", "note": ""}),
        )
        .await;
    assert_eq!(
        wrong.json()["error"]["fields"]["status"],
        json!(["invalid"])
    );
}

#[sqlx::test(migrations = false)]
async fn encrypted_and_deleted_pastes_are_not_scanned(pool: PgPool) {
    let h = Harness::new(pool).await;
    let scanner = Actor::scanner();
    let (_, envelope) = crate::common::sealed_envelope(9, "secret", None);
    let encrypted = h
        .create_ok(
            &Actor::anon(),
            &json!({"encrypted": true, "content": envelope, "syntax": "text", "title": ""}),
        )
        .await;
    let id = encrypted["paste"]["id"].as_str().unwrap();
    let reply = h
        .get(&format!("/internal/v1/scanner/pastes/{id}"), &scanner)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "not_scannable");
    let created = h.create_ok(&Actor::anon(), &json!({})).await;
    let id = created["paste"]["id"].as_str().unwrap();
    let token = created["delete_token"].as_str().unwrap();
    h.post(
        &format!("/internal/v1/pastes/{id}/delete"),
        &Actor::anon(),
        &json!({"delete_token": token}),
    )
    .await;
    assert_eq!(
        h.get(&format!("/internal/v1/scanner/pastes/{id}"), &scanner)
            .await
            .status,
        StatusCode::GONE
    );
    assert_eq!(
        h.get("/internal/v1/scanner/pastes/AAAAAAAAAAAA", &scanner)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}
