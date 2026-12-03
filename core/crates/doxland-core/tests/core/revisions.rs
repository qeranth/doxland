use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{Actor, Harness, Reply, Signing, header};

fn id_of(created: &Value) -> String {
    created["paste"]["id"].as_str().unwrap().to_owned()
}

fn edit_body(base: i64, overrides: &Value) -> Value {
    let mut body = json!({
        "base_revision": base,
        "title": null,
        "content": null,
        "syntax": null,
        "display": null,
        "visibility": null,
        "expiry": "keep",
        "message": "",
        "e2e": null
    });
    if let (Some(target), Some(source)) = (body.as_object_mut(), overrides.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    body
}

async fn edit(h: &Harness, id: &str, actor: &Actor, base: i64, overrides: &Value) -> Reply {
    h.post(
        &format!("/internal/v1/pastes/{id}/revisions"),
        actor,
        &edit_body(base, overrides),
    )
    .await
}

async fn raw(h: &Harness, path: &str) -> Reply {
    h.public(Method::GET, path, "203.0.113.90", None, None)
        .await
}

#[sqlx::test(migrations = false)]
async fn owners_edit_with_optimistic_concurrency(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("editor", "user");
    let created = h
        .create_ok(
            &owner,
            &json!({"content": "listen 8080;\n", "syntax": "text"}),
        )
        .await;
    let id = id_of(&created);
    assert_eq!(created["paste"]["revision"], 1);
    assert_eq!(created["paste"]["revision_changes"], json!(["created"]));
    let stranger = edit(
        &h,
        &id,
        &Actor::user("other", "user"),
        1,
        &json!({"title": "x"}),
    )
    .await;
    assert_eq!(stranger.status, StatusCode::FORBIDDEN);
    let anon = edit(&h, &id, &Actor::anon(), 1, &json!({"title": "x"})).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
    let unchanged = edit(&h, &id, &owner, 1, &json!({})).await;
    assert_eq!(unchanged.code(), "no_change");
    let first = edit(
        &h,
        &id,
        &owner,
        1,
        &json!({"content": "listen 127.0.0.1:8080;\n", "title": "nginx", "message": "bind locally"}),
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    let body = first.json();
    assert_eq!(body["paste"]["revision"], 2);
    assert_eq!(body["paste"]["title"], "nginx");
    assert_eq!(
        body["paste"]["revision_changes"],
        json!(["title", "content"])
    );
    assert_eq!(body["revision"]["current"], true);
    assert_eq!(body["revision"]["message"], "bind locally");
    assert!(body["detection"].is_null());
    let stale = edit(&h, &id, &owner, 1, &json!({"title": "late"})).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(stale.code(), "revision_conflict");
    assert_eq!(stale.json()["error"]["paste"]["revision"], 2);
    let kept_text = edit(
        &h,
        &id,
        &owner,
        2,
        &json!({"syntax": "auto", "content": "#!/usr/bin/env python3\nprint('hi')\n"}),
    )
    .await;
    assert_eq!(
        kept_text.status,
        StatusCode::CREATED,
        "{}",
        kept_text.text()
    );
    assert_eq!(kept_text.json()["paste"]["display"], "text");
    assert_eq!(kept_text.json()["paste"]["syntax"], "text");
    assert!(kept_text.json()["detection"].is_null());
    let auto = edit(
        &h,
        &id,
        &owner,
        3,
        &json!({"syntax": "auto", "display": "code"}),
    )
    .await;
    assert_eq!(auto.status, StatusCode::CREATED, "{}", auto.text());
    assert_eq!(auto.json()["paste"]["display"], "code");
    assert_eq!(auto.json()["paste"]["syntax"], "python");
    assert_eq!(auto.json()["paste"]["syntax_detected"], true);
    assert_eq!(auto.json()["detection"]["source"], "shebang");
    assert_eq!(
        auto.json()["paste"]["revision_changes"],
        json!(["syntax", "display"])
    );
    let multiline = edit(
        &h,
        &id,
        &owner,
        4,
        &json!({"message": "a\nb", "title": "y"}),
    )
    .await;
    assert_eq!(multiline.status, StatusCode::UNPROCESSABLE_ENTITY);
    let history = h
        .get(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &Actor::anon(),
        )
        .await;
    let items = history.json()["items"].as_array().unwrap().clone();
    let numbers: Vec<i64> = items
        .iter()
        .map(|r| r["revision"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, [4, 3, 2, 1]);
    assert!(items.iter().all(|r| r.get("blob_hash").is_none()));
    assert_eq!(items[3]["changes"], json!(["created"]));
    let displays: Vec<&str> = items
        .iter()
        .map(|r| r["display"].as_str().unwrap())
        .collect();
    assert_eq!(displays, ["code", "text", "text", "text"]);
}

#[sqlx::test(migrations = false)]
async fn concurrent_edits_with_one_base_create_exactly_one_revision(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("racer", "user");
    let id = id_of(&h.create_ok(&owner, &json!({})).await);
    let mut tasks = Vec::new();
    for n in 0..20 {
        let internal = h.internal.clone();
        let owner = owner.clone();
        let target = format!("/internal/v1/pastes/{id}/revisions");
        tasks.push(tokio::spawn(async move {
            let body =
                serde_json::to_vec(&edit_body(1, &json!({"content": format!("v{n}\n")}))).unwrap();
            let request = Signing::new(Method::POST, &target, &owner, body).request();
            let reply = Harness::send(&internal, request).await;
            (reply.status, reply.code())
        }));
    }
    let mut created = 0;
    let mut conflicts = 0;
    for task in tasks {
        match task.await.unwrap() {
            (StatusCode::CREATED, _) => created += 1,
            (StatusCode::CONFLICT, code) if code == "revision_conflict" => conflicts += 1,
            (StatusCode::TOO_MANY_REQUESTS, _) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(created, 1);
    assert!(conflicts >= 9, "{conflicts}");
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &owner)
        .await;
    assert_eq!(meta.json()["paste"]["revision"], 2);
}

#[sqlx::test(migrations = false)]
async fn edits_are_never_hidden_by_caches_or_validators(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("cacher", "user");
    let id = id_of(
        &h.create_ok(&owner, &json!({"content": "one\n", "syntax": "text"}))
            .await,
    );
    let first = raw(&h, &format!("/raw/{id}")).await;
    assert_eq!(first.text(), "one\n");
    let tag = header(&first, "etag");
    let modified = header(&first, "last-modified");
    let viewer = Actor::anon();
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &viewer)
        .await;
    assert_eq!(view.status, StatusCode::OK);
    let edited = edit(&h, &id, &owner, 1, &json!({"content": "two\n"})).await;
    assert_eq!(edited.status, StatusCode::CREATED);
    let second = raw(&h, &format!("/raw/{id}")).await;
    assert_eq!(second.text(), "two\n");
    assert_ne!(header(&second, "etag"), tag);
    let conditional = h
        .public_with(
            Method::GET,
            &format!("/raw/{id}"),
            &[("if-none-match", tag.as_str())],
        )
        .await;
    assert_eq!(conditional.status, StatusCode::OK);
    let since = h
        .public_with(
            Method::GET,
            &format!("/raw/{id}"),
            &[("if-modified-since", modified.as_str())],
        )
        .await;
    assert_ne!(since.status, StatusCode::NOT_MODIFIED);
    let view = h
        .get(&format!("/internal/v1/pastes/{id}/view"), &viewer)
        .await;
    assert_eq!(view.json()["paste"]["revision"], 2);
    let old = raw(&h, &format!("/raw/{id}/rev/1")).await;
    assert_eq!(old.text(), "one\n");
    assert_ne!(header(&old, "etag"), tag);
    let current = raw(&h, &format!("/raw/{id}/rev/2")).await;
    assert_eq!(header(&current, "etag"), header(&second, "etag"));
    for bad in ["0", "01", "101", "3", "x"] {
        let reply = raw(&h, &format!("/raw/{id}/rev/{bad}")).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{bad}");
    }
}

#[sqlx::test(migrations = false)]
async fn removed_revisions_are_gone_everywhere(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("cleaner", "user");
    let id = id_of(
        &h.create_ok(
            &owner,
            &json!({"content": "token=AKIASECRET\n", "syntax": "text"}),
        )
        .await,
    );
    assert_eq!(
        edit(&h, &id, &owner, 1, &json!({"content": "token=***\n"}))
            .await
            .status,
        StatusCode::CREATED
    );
    assert_eq!(
        edit(&h, &id, &owner, 2, &json!({"content": "token=env\n"}))
            .await
            .status,
        StatusCode::CREATED
    );
    let current = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions/3/remove"),
            &owner,
            &json!({}),
        )
        .await;
    assert_eq!(current.code(), "invalid_transition");
    let stranger = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions/1/remove"),
            &Actor::user("nosy", "user"),
            &json!({}),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::FORBIDDEN);
    let removed = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions/1/remove"),
            &owner,
            &json!({}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.text());
    assert_eq!(removed.json()["revision"]["removed"]["by"], "owner");
    assert_eq!(removed.json()["revision"]["size_bytes"], 0);
    let twice = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions/1/remove"),
            &owner,
            &json!({}),
        )
        .await;
    assert_eq!(twice.code(), "invalid_transition");
    let reader = Actor::anon();
    for path in ["revisions/1/view", "revisions/1/content", "diff/1/2"] {
        let reply = h
            .get(&format!("/internal/v1/pastes/{id}/{path}"), &reader)
            .await;
        assert_eq!(reply.status, StatusCode::GONE, "{path}");
        assert_eq!(
            reply.json()["error"]["reason"],
            "revision_removed",
            "{path}"
        );
    }
    let raw_old = raw(&h, &format!("/raw/{id}/rev/1")).await;
    assert_eq!(raw_old.status, StatusCode::GONE);
    let moderator = Actor::user("mod_rev", "moderator");
    let staff = h
        .post(
            &format!("/internal/v1/mod/pastes/{id}/revisions/2/remove"),
            &moderator,
            &json!({"reason": "leaked credential"}),
        )
        .await;
    assert_eq!(staff.status, StatusCode::OK, "{}", staff.text());
    assert_eq!(staff.json()["revision"]["removed"]["by"], "staff");
    let detail = h
        .get(&format!("/internal/v1/mod/pastes/{id}"), &moderator)
        .await;
    let revisions = detail.json()["revisions"].as_array().unwrap().clone();
    assert_eq!(revisions.len(), 3);
    assert!(revisions.iter().all(|r| r.get("blob_hash").is_some()));
    assert!(revisions[1]["blob_hash"].is_null());
    let history = h
        .get(&format!("/internal/v1/pastes/{id}/revisions"), &reader)
        .await;
    assert_eq!(history.json()["items"][2]["title"], "");
}

#[sqlx::test(migrations = false)]
async fn diffs_compare_two_live_revisions(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("differ", "user");
    let id = id_of(
        &h.create_ok(
            &owner,
            &json!({"content": "server {\n    listen 8080;\n}\n", "syntax": "text"}),
        )
        .await,
    );
    edit(
        &h,
        &id,
        &owner,
        1,
        &json!({"content": "server {\n    listen 127.0.0.1:8080;\n}\n"}),
    )
    .await;
    let reply = h
        .get(
            &format!("/internal/v1/pastes/{id}/diff/1/2"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let diff = reply.json()["diff"].clone();
    assert_eq!(diff["from"], 1);
    assert_eq!(diff["to"], 2);
    assert_eq!(diff["mode"], "lines");
    assert_eq!(
        diff["stats"],
        json!({"added": 1, "removed": 1, "unchanged": 2})
    );
    let lines = diff["hunks"][0]["lines"].as_array().unwrap();
    assert_eq!(lines[2][0], "ins");
    assert!(lines[2][3].as_array().unwrap().iter().any(|s| s[0] == "a"));
    assert_eq!(reply.json()["paste"]["id"], json!(id));
    let cached = h
        .get(
            &format!("/internal/v1/pastes/{id}/diff/1/2"),
            &Actor::anon(),
        )
        .await;
    assert_eq!(cached.json()["diff"], diff);
    for bad in ["2/1", "1/1", "1/3", "0/1"] {
        let reply = h
            .get(
                &format!("/internal/v1/pastes/{id}/diff/{bad}"),
                &Actor::anon(),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{bad}");
    }
    let public = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}/diff/1/2"),
            "203.0.113.91",
            None,
            None,
        )
        .await;
    assert_eq!(public.status, StatusCode::OK);
    assert_eq!(public.json()["diff"], diff);
    assert!(public.json()["paste"]["url"].is_string());
    let (_, envelope) = crate::common::sealed_envelope(5, "x", None);
    let encrypted = h
        .create_ok(
            &owner,
            &json!({"encrypted": true, "content": envelope, "title": "", "syntax": "text"}),
        )
        .await;
    let enc = id_of(&encrypted);
    let refused = h
        .get(&format!("/internal/v1/pastes/{enc}/diff/1/2"), &owner)
        .await;
    assert_eq!(refused.code(), "not_diffable");
}

#[sqlx::test(migrations = false)]
async fn only_diffs_of_adjacent_revisions_reach_the_cache(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("adjacent", "user");
    let id = id_of(&h.create_ok(&owner, &json!({"content": "a\n"})).await);
    edit(&h, &id, &owner, 1, &json!({"content": "b\n"})).await;
    edit(&h, &id, &owner, 2, &json!({"content": "c\n"})).await;
    let reader = Actor::anon();
    for pair in ["1/2", "2/3", "1/3"] {
        let reply = h
            .get(&format!("/internal/v1/pastes/{id}/diff/{pair}"), &reader)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{pair}: {}", reply.text());
    }
    let detail = h
        .get(
            &format!("/internal/v1/mod/pastes/{id}"),
            &Actor::user("mod_adj", "moderator"),
        )
        .await;
    let blobs: Vec<String> = detail.json()["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .map(|r| r["blob_hash"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(blobs.len(), 3);
    for (old, new, cached) in [(0, 1, true), (1, 2, true), (0, 2, false)] {
        let key = h
            .state
            .valkey
            .key(&format!("diff:{}:{}:1", blobs[old], blobs[new]));
        let stored = h.state.valkey.get_bytes("test", &key).await.unwrap();
        assert_eq!(stored.is_some(), cached, "{old} -> {new}");
    }
}

#[sqlx::test(migrations = false)]
async fn ephemeral_and_inactive_pastes_cannot_be_edited(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("fixed", "user");
    let burn = id_of(&h.create_ok(&owner, &json!({"burn_after_read": true})).await);
    assert_eq!(
        edit(&h, &burn, &owner, 1, &json!({"title": "x"}))
            .await
            .code(),
        "not_editable"
    );
    let limited = id_of(&h.create_ok(&owner, &json!({"max_views": 3})).await);
    assert_eq!(
        edit(&h, &limited, &owner, 1, &json!({"title": "x"}))
            .await
            .code(),
        "not_editable"
    );
    let private = id_of(&h.create_ok(&owner, &json!({"visibility": "private"})).await);
    let hidden = edit(
        &h,
        &private,
        &Actor::user("peek", "user"),
        1,
        &json!({"title": "x"}),
    )
    .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let public = h
        .public(
            Method::POST,
            &format!("/api/v1/pastes/{private}/revisions"),
            "203.0.113.92",
            None,
            Some(&json!({"base_revision": 1, "title": "x"})),
        )
        .await;
    assert_eq!(public.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn the_hundredth_revision_is_the_last(pool: PgPool) {
    let h = Harness::new(pool.clone()).await;
    let owner = Actor::user("prolific", "user");
    let id = id_of(
        &h.create_ok(&owner, &json!({"content": "0\n", "title": ""}))
            .await,
    );
    sqlx::query(
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, \
         line_count, changes, created_at, superseded_at) \
         SELECT p.id, g, p.blob_hash, p.syntax, p.visibility, p.size_bytes, p.line_count, \
         CASE WHEN g = 1 THEN ARRAY['created'] ELSE ARRAY['content'] END, \
         p.created_at, p.created_at FROM pastes p, generate_series(1, 98) g WHERE p.id = $1",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE blobs SET refcount = refcount + 98 WHERE hash = (SELECT blob_hash FROM pastes WHERE id = $1)",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pastes SET revision = 99, updated_at = created_at + interval '1 second', \
         revision_changes = ARRAY['content'] WHERE id = $1",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    let last = edit(&h, &id, &owner, 99, &json!({"content": "100\n"})).await;
    assert_eq!(last.status, StatusCode::CREATED, "{}", last.text());
    assert_eq!(last.json()["paste"]["revision"], 100);
    let refused = edit(&h, &id, &owner, 99, &json!({"content": "101\n"})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), "limit_reached");
    assert_eq!(
        refused.json()["error"]["fields"]["revisions"],
        json!(["too_many"])
    );
    let full = h
        .post(
            &format!("/internal/v1/pastes/{id}/revisions"),
            &owner,
            &json!({"base_revision": 100, "title": null, "content": "x\n", "syntax": null, "display": null, "visibility": null, "expiry": "keep", "message": "", "e2e": null}),
        )
        .await;
    assert_eq!(full.status, StatusCode::UNPROCESSABLE_ENTITY);
    let meta = h
        .get(&format!("/internal/v1/pastes/{id}/meta"), &owner)
        .await;
    assert_eq!(meta.json()["viewer"]["can_edit"], false);
}

#[sqlx::test(migrations = false)]
async fn the_scanner_reads_named_revisions_and_flags_live_blobs_only(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("scanned", "user");
    let created = h.create_ok(&owner, &json!({"content": "first\n"})).await;
    let id = id_of(&created);
    edit(&h, &id, &owner, 1, &json!({"content": "second\n"})).await;
    let scanner = Actor::scanner();
    let first = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}?revision=1"),
            &scanner,
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.json()["revision"], 1);
    assert_eq!(first.json()["content"], "first\n");
    let current = h
        .get(&format!("/internal/v1/scanner/pastes/{id}"), &scanner)
        .await;
    assert_eq!(current.json()["revision"], 2);
    let old_blob = first.json()["blob_hash"].as_str().unwrap().to_owned();
    let flag = |blob: String| {
        json!({
            "paste_id": id,
            "blob_hash": blob,
            "flag_type": "secret_leak",
            "severity": "high",
            "detector": "secret.test",
            "summary": "test",
            "evidence": []
        })
    };
    let accepted = h
        .post(
            "/internal/v1/scanner/flags",
            &scanner,
            &flag(old_blob.clone()),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::CREATED, "{}", accepted.text());
    let moderator = Actor::user("mod_scan", "moderator");
    let flag_id = accepted.json()["flag"]["id"].as_str().unwrap().to_owned();
    let detail = h
        .get(&format!("/internal/v1/mod/flags/{flag_id}"), &moderator)
        .await;
    assert_eq!(detail.json()["flag"]["revisions"], json!([1]));
    let stale = h
        .post(
            "/internal/v1/scanner/flags",
            &scanner,
            &flag("ab".repeat(32)),
        )
        .await;
    assert_eq!(stale.code(), "stale_blob");
    let missing = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}?revision=7"),
            &scanner,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let bad = h
        .get(
            &format!("/internal/v1/scanner/pastes/{id}?revision=x"),
            &scanner,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn forks_never_widen_or_leak_their_source(pool: PgPool) {
    let h = Harness::new(pool).await;
    let alice = Actor::user("alice_f", "user");
    let bob = Actor::user("bob_f", "user");
    let unlisted = id_of(
        &h.create_ok(&alice, &json!({"visibility": "unlisted"}))
            .await,
    );
    let fork_of = |id: &str| json!({"paste_id": id, "revision": 1, "unlock_token": null});
    let wider = h
        .create(
            &bob,
            &json!({"visibility": "public", "fork_of": fork_of(&unlisted)}),
        )
        .await;
    assert_eq!(
        wider.json()["error"]["fields"]["visibility"],
        json!(["fork_visibility_wider"])
    );
    let fork = h
        .create_ok(
            &bob,
            &json!({"visibility": "unlisted", "fork_of": fork_of(&unlisted)}),
        )
        .await;
    assert_eq!(
        fork["paste"]["forked_from"],
        json!({"paste_id": unlisted, "revision": 1})
    );
    let fork_id = id_of(&fork);
    let seen_by_alice = h
        .get(&format!("/internal/v1/pastes/{fork_id}/meta"), &alice)
        .await;
    assert_eq!(
        seen_by_alice.json()["paste"]["forked_from"]["paste_id"],
        json!(unlisted)
    );
    let seen_by_stranger = h
        .get(
            &format!("/internal/v1/pastes/{fork_id}/meta"),
            &Actor::anon(),
        )
        .await;
    assert!(seen_by_stranger.json()["paste"]["forked_from"]["paste_id"].is_null());
    let staff = h
        .get(
            &format!("/internal/v1/mod/pastes/{fork_id}"),
            &Actor::user("mod_f", "moderator"),
        )
        .await;
    assert_eq!(staff.json()["paste"]["forked_from_id"], json!(unlisted));
    let public = id_of(&h.create_ok(&alice, &json!({})).await);
    let open_fork = h
        .create_ok(&bob, &json!({"fork_of": fork_of(&public)}))
        .await;
    assert_eq!(open_fork["paste"]["forked_from"]["paste_id"], json!(public));
    let private_fork = h
        .create_ok(
            &bob,
            &json!({"visibility": "private", "fork_of": fork_of(&public)}),
        )
        .await;
    let forks = h
        .get(
            &format!("/internal/v1/pastes/{public}/forks"),
            &Actor::anon(),
        )
        .await;
    let listed: Vec<String> = forks.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(listed, [id_of(&open_fork)]);
    let own = h
        .get(&format!("/internal/v1/pastes/{public}/forks"), &bob)
        .await;
    assert_eq!(own.json()["items"].as_array().unwrap().len(), 2);
    assert!(
        own.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == json!(id_of(&private_fork)))
    );
    let (_, envelope) = crate::common::sealed_envelope(7, "x", None);
    let encrypted = id_of(
        &h.create_ok(
            &alice,
            &json!({"encrypted": true, "content": envelope, "title": "", "syntax": "text"}),
        )
        .await,
    );
    let plain_fork = h
        .create(&bob, &json!({"fork_of": fork_of(&encrypted)}))
        .await;
    assert_eq!(
        plain_fork.json()["error"]["fields"]["encrypted"],
        json!(["fork_requires_encryption"])
    );
    let tokened = h
        .create(
            &bob,
            &json!({"fork_of": {"paste_id": public, "revision": 1, "unlock_token": "ut1.1.AAAA"}}),
        )
        .await;
    assert_eq!(
        tokened.json()["error"]["fields"]["fork_of"],
        json!(["invalid"])
    );
    let missing = h
        .create(
            &bob,
            &json!({"fork_of": {"paste_id": public, "revision": 2, "unlock_token": null}}),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn concurrent_readers_never_see_a_revision_older_than_a_finished_edit(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = Actor::user("race_owner", "user");
    let id = id_of(
        &h.create_ok(&owner, &json!({"content": "r1\n", "syntax": "text"}))
            .await,
    );
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut readers = Vec::new();
    for _ in 0..4 {
        let internal = h.internal.clone();
        let stop = std::sync::Arc::clone(&stop);
        let target = format!("/internal/v1/pastes/{id}/view");
        readers.push(tokio::spawn(async move {
            let actor = Actor::anon();
            let mut reads = 0u32;
            while !stop.load(std::sync::atomic::Ordering::Acquire) {
                let request = Signing::new(Method::GET, &target, &actor, Vec::new()).request();
                let reply = Harness::send(&internal, request).await;
                if reply.status == StatusCode::OK {
                    reads += 1;
                }
                tokio::task::yield_now().await;
            }
            reads
        }));
    }
    let reader = Actor::anon();
    for base in 1..=6 {
        let content = format!("r{}\n", base + 1);
        let edited = edit(&h, &id, &owner, base, &json!({"content": content})).await;
        assert_eq!(edited.status, StatusCode::CREATED, "{}", edited.text());
        let view = h
            .get(&format!("/internal/v1/pastes/{id}/view"), &reader)
            .await;
        assert_eq!(view.json()["paste"]["revision"], base + 1);
        assert_eq!(
            crate::common::shown_lines(&view.json()["content"]),
            [format!("r{}", base + 1)]
        );
        let current = raw(&h, &format!("/raw/{id}")).await;
        assert_eq!(current.text(), content);
    }
    stop.store(true, std::sync::atomic::Ordering::Release);
    let mut total = 0;
    for reader in readers {
        total += reader.await.unwrap();
    }
    assert!(total > 0);
}
