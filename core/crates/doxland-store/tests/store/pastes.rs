use doxland_store::{
    BlobHash, CursorKey, HashKind, Keyset, NewBlockedHash, PageRequest, PasteId, PasteStatus,
    StoreError, TombstoneReason, Visibility, decode_cursor, encode_cursor,
};
use serde_json::Value;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{
    admin, env, first_page, outbox_types, owned, owner, paste, protect, refcount, unlisted,
};

#[sqlx::test(migrations = false)]
async fn create_then_read_round_trips(pool: PgPool) {
    let env = env(pool).await;
    let mut new = paste("fn main() {}\nprintln!(\"hi\");\n");
    new.syntax = "rust".to_owned();
    new.display = doxland_store::Display::Code;
    let meta = env.store.create_paste(&new).await.unwrap();
    assert_eq!(meta.id, new.id);
    assert_eq!(meta.display, doxland_store::Display::Code);
    assert_eq!(meta.status, PasteStatus::Active);
    assert_eq!(meta.size_bytes, 29);
    assert_eq!(meta.line_count, 2);
    assert_eq!(meta.syntax, "rust");
    assert!(!meta.pinned && meta.owner_id.is_none());
    assert!(meta.blob_hash.is_some());
    assert_ne!(meta.blob_hash, Some(BlobHash::of(new.content.as_bytes())));
    assert_eq!(env.store.get_paste(&new.id).await.unwrap(), meta);
    let read = env.store.read_paste_content(&new.id).await.unwrap();
    assert_eq!(read.content, new.content);
    assert_eq!(read.meta, meta);
    let payload: Value = sqlx::query_scalar("SELECT payload FROM outbox WHERE paste_id = $1")
        .bind(new.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(payload["paste_id"], new.id.as_str());
    assert_eq!(payload["blob_hash"], meta.blob_hash.unwrap().to_hex());
    assert_eq!(payload["visibility"], "public");
    assert_eq!(payload["size_bytes"], 29);
    assert!(payload["created_at"].as_str().unwrap().ends_with('Z'));
    assert!(payload.get("content").is_none() && payload.get("title").is_none());
}

#[sqlx::test(migrations = false)]
async fn content_is_stored_byte_exact(pool: PgPool) {
    let env = env(pool).await;
    let content = "line\r\nwith crlf\r\n  trailing  \t\n\u{202E}bidi é e\u{301}";
    let meta = env.store.create_paste(&paste(content)).await.unwrap();
    let read = env.store.read_paste_content(&meta.id).await.unwrap();
    assert_eq!(read.content.as_bytes(), content.as_bytes());
}

#[sqlx::test(migrations = false)]
async fn invalid_pastes_are_rejected_before_any_write(pool: PgPool) {
    let env = env(pool).await;
    let someone = owner("alice_01");
    let now = OffsetDateTime::now_utc();
    let cases: Vec<(&str, doxland_store::NewPaste)> = vec![
        ("empty", paste("")),
        ("nul", paste("a\0b")),
        ("too long", paste(&"x".repeat(2 * 1024 * 1024 + 1))),
        ("title bidi", {
            let mut p = paste("x");
            p.title = "evil\u{202E}txt".to_owned();
            p
        }),
        ("title long", {
            let mut p = paste("x");
            p.title = "t".repeat(121);
            p
        }),
        ("syntax", {
            let mut p = paste("x");
            p.syntax = "Py-thon".to_owned();
            p
        }),
        ("encrypted syntax", {
            let mut p = paste("x");
            p.encrypted = true;
            p.searchable = false;
            p.syntax = "python".to_owned();
            p
        }),
        ("burn with comments", {
            let mut p = paste("x");
            p.burn_after_read = true;
            p.searchable = false;
            p
        }),
        ("private anonymous", {
            let mut p = protect(paste("x"));
            p.visibility = Visibility::Private;
            p
        }),
        ("owner with token", {
            let mut p = owned(paste("x"), &someone);
            p.delete_token_hash = Some(doxland_store::TokenHash([1; 32]));
            p
        }),
        ("expired", {
            let mut p = paste("x");
            p.expires_at = Some(now - Duration::seconds(1));
            p
        }),
        ("far future", {
            let mut p = paste("x");
            p.expires_at = Some(now + Duration::days(400));
            p
        }),
        ("searchable private", {
            let mut p = owned(paste("x"), &someone);
            p.visibility = Visibility::Private;
            p
        }),
    ];
    for (name, case) in cases {
        let result = env.store.create_paste(&case).await;
        assert!(
            matches!(result, Err(StoreError::Invalid(_))),
            "{name}: {result:?}"
        );
    }
    let pastes: i64 = sqlx::query_scalar("SELECT count(*) FROM pastes")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    let blobs: i64 = sqlx::query_scalar("SELECT count(*) FROM blobs")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!((pastes, blobs), (0, 0));
}

#[sqlx::test(migrations = false)]
async fn id_collision_is_a_conflict_and_leaves_no_reference(pool: PgPool) {
    let env = env(pool).await;
    let first = paste("one");
    let created = env.store.create_paste(&first).await.unwrap();
    let mut second = paste("two");
    second.id = first.id.clone();
    assert!(matches!(
        env.store.create_paste(&second).await,
        Err(StoreError::Conflict("id"))
    ));
    let blobs: i64 = sqlx::query_scalar("SELECT count(*) FROM blobs")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(blobs, 1);
    assert_eq!(refcount(&env.pool, created.blob_hash).await, Some(1));
}

#[sqlx::test(migrations = false)]
async fn exact_blocklist_refuses_content(pool: PgPool) {
    let env = env(pool).await;
    let content = "forbidden content";
    env.store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Exact,
                hash: BlobHash::of(content.as_bytes()),
                reason: "known abuse".to_owned(),
                source_paste: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert!(matches!(
        env.store.create_paste(&paste(content)).await,
        Err(StoreError::BlockedContent)
    ));
    let blobs: i64 = sqlx::query_scalar("SELECT count(*) FROM blobs")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(blobs, 0);
    env.store
        .create_paste(&paste("forbidden content "))
        .await
        .unwrap();
}

async fn force_expired(pool: &PgPool, id: &PasteId) {
    sqlx::query(
        "UPDATE pastes SET created_at = now() - interval '2 hours', \
         expires_at = now() - interval '1 hour' WHERE id = $1",
    )
    .bind(id.as_str())
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn expired_pastes_read_as_tombstones_before_the_sweep(pool: PgPool) {
    let env = env(pool).await;
    let mut new = paste("short lived searchable words");
    new.expires_at = Some(OffsetDateTime::now_utc() + Duration::minutes(10));
    let meta = env.store.create_paste(&new).await.unwrap();
    env.store.pin_paste(&meta.id, &admin()).await.unwrap();
    force_expired(&env.pool, &meta.id).await;
    let seen = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(seen.status, PasteStatus::Deleted);
    assert_eq!(seen.tombstone_reason, Some(TombstoneReason::Expired));
    assert!(seen.title.is_empty() && seen.blob_hash.is_none() && !seen.pinned);
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Expired))
    ));
    assert!(matches!(
        env.store
            .delete_paste(&meta.id, TombstoneReason::Owner)
            .await,
        Err(StoreError::Gone(TombstoneReason::Expired))
    ));
    assert!(env.store.recent_public(20).await.unwrap().is_empty());
    assert!(env.store.pinned().await.unwrap().is_empty());
    assert!(
        env.store
            .archive(None, &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        env.store
            .search_v2(
                "searchable",
                &doxland_store::SearchPageRequest {
                    after: None,
                    limit: 10,
                    as_of: OffsetDateTime::now_utc(),
                },
                None,
            )
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(env.store.public_stats().await.unwrap().active_pastes, 0);
}

#[sqlx::test(migrations = false)]
async fn feeds_list_only_active_public_pastes(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let public = env.store.create_paste(&paste("public")).await.unwrap();
    let unlisted = unlisted(paste("unlisted"));
    env.store.create_paste(&unlisted).await.unwrap();
    let mut private = protect(owned(paste("private"), &alice));
    private.visibility = Visibility::Private;
    let private = env.store.create_paste(&private).await.unwrap();
    let hidden = env
        .store
        .create_paste(&owned(paste("hidden"), &alice))
        .await
        .unwrap();
    env.store
        .moderate_paste(
            &hidden.id,
            doxland_store::PasteModAction::Hide,
            &admin(),
            "review",
        )
        .await
        .unwrap();
    let mine = env
        .store
        .create_paste(&owned(paste("mine"), &alice))
        .await
        .unwrap();
    let recent: Vec<PasteId> = env
        .store
        .recent_public(20)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(recent, vec![mine.id.clone(), public.id.clone()]);
    let archive = env.store.archive(None, &first_page(50)).await.unwrap();
    assert_eq!(archive.items.len(), 2);
    assert!(archive.next.is_none());
    let public_only: Vec<PasteId> = env
        .store
        .user_pastes(alice.id, false, &first_page(50))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(public_only, vec![mine.id.clone()]);
    let all: Vec<PasteId> = env
        .store
        .user_pastes(alice.id, true, &first_page(50))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(all, vec![mine.id, hidden.id.clone(), private.id]);
    env.store
        .moderate_paste(
            &hidden.id,
            doxland_store::PasteModAction::Remove,
            &admin(),
            "bad",
        )
        .await
        .unwrap();
    let after_remove = env
        .store
        .user_pastes(alice.id, true, &first_page(50))
        .await
        .unwrap();
    assert_eq!(after_remove.items.len(), 3);
    assert_eq!(after_remove.items[1].id, hidden.id);
    assert_eq!(after_remove.items[1].status, PasteStatus::Removed);
    assert!(
        env.store
            .user_pastes(alice.id, false, &first_page(50))
            .await
            .unwrap()
            .items
            .iter()
            .all(|meta| meta.status == PasteStatus::Active)
    );
    let stats = env.store.public_stats().await.unwrap();
    assert_eq!((stats.active_pastes, stats.pastes_last_24h), (4, 2));
}

#[sqlx::test(migrations = false)]
async fn keyset_pagination_walks_every_row_once_with_signed_cursors(pool: PgPool) {
    let env = env(pool).await;
    let mut created = Vec::new();
    for n in 0..7 {
        created.push(
            env.store
                .create_paste(&paste(&format!("paste {n}")))
                .await
                .unwrap()
                .id,
        );
    }
    sqlx::query("UPDATE pastes SET created_at = '2026-10-31T09:00:00Z' WHERE id = ANY($1)")
        .bind(
            created[2..5]
                .iter()
                .map(PasteId::as_str)
                .collect::<Vec<_>>(),
        )
        .execute(&env.pool)
        .await
        .unwrap();
    let key = CursorKey::new([3u8; 32]);
    let mut seen = Vec::new();
    let mut after: Option<Keyset> = None;
    let mut pages = 0;
    loop {
        let page = env
            .store
            .archive(
                None,
                &PageRequest {
                    after: after.clone(),
                    limit: 3,
                },
            )
            .await
            .unwrap();
        pages += 1;
        assert!(page.items.len() <= 3);
        seen.extend(page.items.iter().map(|m| m.id.clone()));
        let Some(next) = page.next else { break };
        let cursor = encode_cursor(&key, "archive", &next).unwrap();
        assert!(decode_cursor(&key, "search:x", &cursor).is_err());
        after = Some(decode_cursor(&key, "archive", &cursor).unwrap());
    }
    assert_eq!(pages, 3);
    let mut expected = created.clone();
    expected.sort();
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!(sorted, expected);
    let feed = env.store.archive(None, &first_page(100)).await.unwrap();
    assert_eq!(
        feed.items.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        seen
    );
    for pair in feed.items.windows(2) {
        assert!(
            (pair[0].created_at, pair[0].id.as_str()) > (pair[1].created_at, pair[1].id.as_str())
        );
    }
}

#[sqlx::test(migrations = false)]
async fn malformed_keysets_are_invalid(pool: PgPool) {
    let env = env(pool).await;
    let bad = PageRequest {
        after: Some(Keyset {
            at: OffsetDateTime::now_utc(),
            id: "x' OR '1'='1".to_owned(),
        }),
        limit: 10,
    };
    assert!(matches!(
        env.store.archive(None, &bad).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.list_reports(None, None, &bad).await,
        Err(StoreError::Invalid(_))
    ));
    let upper = PageRequest {
        after: Some(Keyset {
            at: OffsetDateTime::now_utc(),
            id: "0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B".to_owned(),
        }),
        limit: 10,
    };
    assert!(matches!(
        env.store.list_bans(false, &upper).await,
        Err(StoreError::Invalid(_))
    ));
    let zero = env.store.archive(None, &first_page(0)).await.unwrap();
    assert!(zero.items.is_empty());
}

#[sqlx::test(migrations = false)]
async fn secrets_are_returned_only_while_the_paste_lives(pool: PgPool) {
    let env = env(pool).await;
    let mut plain = paste("plain text");
    plain.visibility = Visibility::Unlisted;
    plain.searchable = false;
    assert!(matches!(
        env.store.create_paste(&plain).await,
        Err(StoreError::Field {
            field: "content",
            code: "e2e_required"
        })
    ));
    let mut new = paste("secret holder");
    new.delete_token_hash = Some(doxland_store::TokenHash([4; 32]));
    new.creator_ip_hash = Some(doxland_store::IpHash([6; 16]));
    let meta = env.store.create_paste(&new).await.unwrap();
    let secrets = env.store.get_paste_secrets(&meta.id).await.unwrap();
    assert_eq!(secrets.delete_token_hash, new.delete_token_hash);
    assert_eq!(secrets.creator_ip_hash, new.creator_ip_hash);
    assert!(!format!("{secrets:?}").contains("0404"));
    env.store
        .delete_paste(&meta.id, TombstoneReason::Token)
        .await
        .unwrap();
    let after = env.store.get_paste_secrets(&meta.id).await.unwrap();
    assert!(after.delete_token_hash.is_none());
    assert!(after.creator_ip_hash.is_none());
    assert!(matches!(
        env.store.get_paste_secrets(&PasteId::generate()).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn delete_tombstones_and_releases_the_blob(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&paste("to be deleted"))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .delete_paste(&meta.id, TombstoneReason::Burned)
            .await,
        Err(StoreError::Invalid(_))
    ));
    env.store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    let gone = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(gone.status, PasteStatus::Deleted);
    assert_eq!(gone.tombstone_reason, Some(TombstoneReason::Owner));
    assert_eq!(
        (gone.title.as_str(), gone.size_bytes, gone.line_count),
        ("", 0, 0)
    );
    assert!(gone.status_changed_at.is_some() && gone.blob_hash.is_none());
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(0));
    assert!(matches!(
        env.store
            .delete_paste(&meta.id, TombstoneReason::Owner)
            .await,
        Err(StoreError::Gone(TombstoneReason::Owner))
    ));
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Owner))
    ));
    assert_eq!(
        outbox_types(&env.pool, &meta.id).await,
        vec!["paste.created", "paste.deleted"]
    );
    let removed = env.store.create_paste(&paste("removed one")).await.unwrap();
    env.store
        .moderate_paste(
            &removed.id,
            doxland_store::PasteModAction::Remove,
            &admin(),
            "abuse",
        )
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .delete_paste(&removed.id, TombstoneReason::Owner)
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store
            .delete_paste(&PasteId::generate(), TombstoneReason::Token)
            .await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn views_are_added_in_batches(pool: PgPool) {
    let env = env(pool).await;
    let a = env.store.create_paste(&paste("a")).await.unwrap();
    let b = env.store.create_paste(&paste("b")).await.unwrap();
    let day = OffsetDateTime::now_utc().date();
    let applied = env
        .store
        .add_views(
            &[
                (a.id.clone(), 3),
                (b.id.clone(), 1),
                (a.id.clone(), 2),
                (PasteId::generate(), 9),
            ],
            day,
        )
        .await
        .unwrap();
    assert_eq!(applied, 2);
    env.store
        .add_views(&[(a.id.clone(), 1)], day)
        .await
        .unwrap();
    assert_eq!(env.store.add_views(&[], day).await.unwrap(), 0);
    for far in [day - Duration::days(2), day + Duration::days(2)] {
        assert!(matches!(
            env.store.add_views(&[(a.id.clone(), 1)], far).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert_eq!(env.store.get_paste(&a.id).await.unwrap().views, 6);
    assert_eq!(env.store.get_paste(&b.id).await.unwrap().views, 1);
    let daily: i64 =
        sqlx::query_scalar("SELECT views FROM paste_views WHERE paste_id = $1 AND day = $2")
            .bind(a.id.as_str())
            .bind(day)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(daily, 6);
    assert!(matches!(
        env.store.add_views(&[(a.id.clone(), -1)], day).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.add_views(&[(a.id.clone(), i64::MAX)], day).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn mod_listing_filters_by_status(pool: PgPool) {
    let env = env(pool).await;
    let a = env.store.create_paste(&paste("a")).await.unwrap();
    let b = env.store.create_paste(&paste("b")).await.unwrap();
    env.store
        .moderate_paste(&b.id, doxland_store::PasteModAction::Hide, &admin(), "x")
        .await
        .unwrap();
    let c = env.store.create_paste(&paste("c")).await.unwrap();
    env.store
        .delete_paste(&c.id, TombstoneReason::Token)
        .await
        .unwrap();
    let ids = |page: doxland_store::Page<(doxland_store::PasteMeta, bool)>| {
        page.items
            .into_iter()
            .map(|(m, _)| m.id)
            .collect::<Vec<_>>()
    };
    let flagged: Vec<(PasteId, bool)> = env
        .store
        .mod_pastes_with_ips(None, &first_page(10))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|(meta, has_ip)| (meta.id, has_ip))
        .collect();
    assert_eq!(
        flagged,
        vec![
            (c.id.clone(), false),
            (b.id.clone(), true),
            (a.id.clone(), true)
        ]
    );
    assert_eq!(
        ids(env
            .store
            .mod_pastes_with_ips(None, &first_page(10))
            .await
            .unwrap()),
        vec![c.id.clone(), b.id.clone(), a.id.clone()]
    );
    assert_eq!(
        ids(env
            .store
            .mod_pastes_with_ips(Some(PasteStatus::Hidden), &first_page(10))
            .await
            .unwrap()),
        vec![b.id]
    );
    assert_eq!(
        ids(env
            .store
            .mod_pastes_with_ips(Some(PasteStatus::Deleted), &first_page(10))
            .await
            .unwrap()),
        vec![c.id]
    );
    let stats = env.store.mod_stats().await.unwrap();
    assert_eq!((stats.active_pastes, stats.hidden_pastes), (1, 1));
}

#[sqlx::test(migrations = false)]
async fn outbox_is_claimed_in_order_and_marked(pool: PgPool) {
    let env = env(pool).await;
    let a = env.store.create_paste(&paste("a")).await.unwrap();
    let b = env.store.create_paste(&paste("b")).await.unwrap();
    let claimed = env.store.claim_outbox(10).await.unwrap();
    assert_eq!(claimed.len(), 2);
    assert_eq!(claimed[0].paste_id, a.id);
    assert_eq!(claimed[1].paste_id, b.id);
    assert!(claimed[0].id < claimed[1].id);
    assert_eq!(
        claimed[0].event_type,
        doxland_store::EventType::PasteCreated
    );
    env.store
        .mark_outbox_published(&[claimed[0].id])
        .await
        .unwrap();
    let rest = env.store.claim_outbox(10).await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].paste_id, b.id);
    assert_eq!(env.store.claim_outbox(0).await.unwrap().len(), 1);
    env.store.mark_outbox_published(&[]).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn round_three_create_fields_are_validated(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut map = serde_json::Map::new();
    map.insert("v".to_owned(), Value::from(2));
    let mut plain = owned(paste("plain"), &alice);
    plain.e2e = Some(map.clone());
    assert!(matches!(
        env.store.create_paste(&plain).await,
        Err(StoreError::Invalid(_))
    ));
    let cipher = unlisted(owned(paste("CIPHER"), &alice));
    let mut detected = cipher.clone();
    detected.id = PasteId::generate();
    detected.syntax_detected = true;
    assert!(matches!(
        env.store.create_paste(&detected).await,
        Err(StoreError::Invalid(_))
    ));
    let mut wide = cipher.clone();
    wide.id = PasteId::generate();
    let mut numbers = serde_json::Map::new();
    numbers.insert(
        "n".to_owned(),
        Value::Array((0..1900).map(|n| Value::from(n % 10)).collect()),
    );
    assert!(serde_json::to_vec(&numbers).unwrap().len() <= 4096);
    let mut wider = wide.clone();
    wider.id = PasteId::generate();
    wide.e2e = Some(numbers.clone());
    assert!(env.store.create_paste(&wide).await.is_ok());
    numbers.insert("m".to_owned(), Value::String("x".repeat(400)));
    assert!(serde_json::to_vec(&numbers).unwrap().len() > 4096);
    wider.e2e = Some(numbers);
    assert!(matches!(
        env.store.create_paste(&wider).await,
        Err(StoreError::Invalid(_))
    ));
    let mut ok = cipher.clone();
    ok.id = PasteId::generate();
    ok.e2e = Some(map);
    let created = env.store.create_paste(&ok).await.unwrap();
    assert!(created.revision_e2e.is_some());
    assert!(!format!("{created:?}").contains("\"v\""));
    let mut detected_plain = owned(paste("fn main() {}"), &alice);
    detected_plain.syntax = "rust".to_owned();
    detected_plain.syntax_detected = true;
    let detected_plain = env.store.create_paste(&detected_plain).await.unwrap();
    assert!(detected_plain.syntax_detected);
    let mut forked_self = owned(paste("me"), &alice);
    forked_self.forked_from = Some(doxland_store::ForkRef {
        paste_id: forked_self.id.clone(),
        revision: 1,
    });
    assert!(matches!(
        env.store.create_paste(&forked_self).await,
        Err(StoreError::Invalid(_))
    ));
    let mut far = owned(paste("far"), &alice);
    far.forked_from = Some(doxland_store::ForkRef {
        paste_id: created.id.clone(),
        revision: 101,
    });
    assert!(matches!(
        env.store.create_paste(&far).await,
        Err(StoreError::Invalid(_))
    ));
}
