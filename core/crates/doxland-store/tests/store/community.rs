use doxland_store::{
    AppealDecision, BanSubject, BlobHash, CommentModAction, CommentStatus, FlagInsert, FlagStatus,
    FlagType, HashKind, IpHash, NewBan, NewBlockedHash, NewComment, NewReport, NewScanFlag,
    PageRequest, PasteId, PasteModAction, PasteStatus, ReportReason, ReportStatus, ReportTarget,
    Reporter, Severity, StoreError, TombstoneReason, UserId, Visibility,
};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::{admin, env, first_page, moderator, owned, owner, paste, protect, unlisted};

fn comment(paste_id: &PasteId, author: &doxland_store::Owner, body: &str) -> NewComment {
    NewComment {
        paste_id: paste_id.clone(),
        author: author.clone(),
        body: body.to_owned(),
        ip_hash: Some(IpHash([4u8; 16])),
        envelope: None,
    }
}

#[sqlx::test(migrations = false)]
async fn comments_keep_counts_and_order(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("discuss")).await.unwrap();
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let first = env
        .store
        .add_comment(&comment(&meta.id, &alice, "  first!  "))
        .await
        .unwrap();
    assert_eq!(first.body, "first!");
    assert_eq!(first.status, CommentStatus::Visible);
    let second = env
        .store
        .add_comment(&comment(&meta.id, &bob, "second"))
        .await
        .unwrap();
    let third = env
        .store
        .add_comment(&comment(&meta.id, &alice, "third"))
        .await
        .unwrap();
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().comment_count,
        3
    );
    let page = env
        .store
        .list_comments(&meta.id, false, &first_page(2))
        .await
        .unwrap();
    assert_eq!(
        page.items.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
    let rest = env
        .store
        .list_comments(
            &meta.id,
            false,
            &PageRequest {
                after: page.next.clone(),
                limit: 2,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        rest.items.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![third.id]
    );
    assert!(rest.next.is_none());
    let hidden = env
        .store
        .moderate_comment(second.id, CommentModAction::Hide, &moderator(), "rude")
        .await
        .unwrap();
    assert_eq!(hidden.status, CommentStatus::Hidden);
    assert!(matches!(
        env.store
            .moderate_comment(second.id, CommentModAction::Hide, &moderator(), "rude")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().comment_count,
        2
    );
    assert_eq!(
        env.store
            .list_comments(&meta.id, false, &first_page(10))
            .await
            .unwrap()
            .items
            .len(),
        2
    );
    assert_eq!(
        env.store
            .list_comments(&meta.id, true, &first_page(10))
            .await
            .unwrap()
            .items
            .len(),
        3
    );
    env.store
        .moderate_comment(second.id, CommentModAction::Restore, &moderator(), "ok")
        .await
        .unwrap();
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().comment_count,
        3
    );
    assert!(matches!(
        env.store.delete_own_comment(first.id, bob.id).await,
        Err(StoreError::NotFound)
    ));
    env.store
        .delete_own_comment(first.id, alice.id)
        .await
        .unwrap();
    assert!(matches!(
        env.store.get_comment(first.id).await,
        Err(StoreError::NotFound)
    ));
    env.store
        .moderate_comment(third.id, CommentModAction::Hide, &moderator(), "x")
        .await
        .unwrap();
    let deleted = env
        .store
        .moderate_comment(third.id, CommentModAction::Delete, &moderator(), "gone")
        .await
        .unwrap();
    assert_eq!(deleted.id, third.id);
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().comment_count,
        1
    );
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn comments_are_refused_where_they_are_not_allowed(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut closed = paste("closed");
    closed.comments_enabled = false;
    let closed = env.store.create_paste(&closed).await.unwrap();
    let mut private = protect(owned(paste("private"), &alice));
    private.visibility = Visibility::Private;
    let private = env.store.create_paste(&private).await.unwrap();
    let mut burn = paste("burn");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let burn = env.store.create_paste(&burn).await.unwrap();
    let hidden = env.store.create_paste(&paste("hidden")).await.unwrap();
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "x")
        .await
        .unwrap();
    for id in [&closed.id, &private.id, &burn.id, &hidden.id] {
        assert!(matches!(
            env.store.add_comment(&comment(id, &alice, "hi")).await,
            Err(StoreError::Conflict("comments_disabled"))
        ));
    }
    let deleted = env.store.create_paste(&paste("deleted")).await.unwrap();
    env.store
        .delete_paste(&deleted.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .add_comment(&comment(&deleted.id, &alice, "hi"))
            .await,
        Err(StoreError::Gone(TombstoneReason::Token))
    ));
    assert!(matches!(
        env.store
            .add_comment(&comment(&PasteId::generate(), &alice, "hi"))
            .await,
        Err(StoreError::NotFound)
    ));
    let open = env.store.create_paste(&paste("open")).await.unwrap();
    for body in ["", "   ", &"b".repeat(2001), "a\u{0}b"] {
        assert!(matches!(
            env.store
                .add_comment(&comment(&open.id, &alice, body))
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
}

#[sqlx::test(migrations = false)]
async fn protected_pastes_never_store_plaintext_comments(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let v1 = env
        .store
        .create_paste(&unlisted(paste("sealed without e2e")))
        .await
        .unwrap();
    assert!(matches!(
        env.store.add_comment(&comment(&v1.id, &alice, "hi")).await,
        Err(StoreError::Invalid(_))
    ));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM comments")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

type StoredReportTexts = (String, Option<String>, Option<Vec<u8>>, Option<Vec<u8>>);

#[sqlx::test(migrations = false)]
async fn report_texts_are_sealed_and_shredded_with_the_report(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("report me")).await.unwrap();
    let marker = "CANARY-report-7f3a home address of a private person";
    let report = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::PersonalData,
            details: marker.to_owned(),
            reporter: Reporter::User(UserId(Uuid::now_v7())),
            review_token: None,
        })
        .await
        .unwrap();
    assert_eq!(report.details, marker);
    let resolved = env
        .store
        .resolve_report(
            report.id,
            ReportStatus::Resolved,
            "CANARY-note-91c2",
            &moderator(),
        )
        .await
        .unwrap();
    assert_eq!(
        resolved.resolution_note.as_deref(),
        Some("CANARY-note-91c2")
    );
    let stored: StoredReportTexts = sqlx::query_as(
        "SELECT details, resolution_note, details_sealed, resolution_sealed FROM reports WHERE id = $1",
    )
    .bind(report.id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(stored.0, "");
    assert!(stored.1.is_none());
    for sealed in [stored.2.unwrap(), stored.3.unwrap()] {
        assert_eq!(&sealed[..4], b"DXS1");
        assert!(!sealed.windows(6).any(|w| w == b"CANARY"));
    }
    let fetched = env.store.get_report(report.id).await.unwrap();
    assert_eq!(fetched.details, marker);
    assert_eq!(fetched.resolution_note.as_deref(), Some("CANARY-note-91c2"));
    let legacy: Uuid = sqlx::query_scalar(
        "INSERT INTO reports (paste_id, reason, details, reporter_id, status, resolved_at, \
         resolved_by, resolution_note) VALUES ($1, 'spam', 'CANARY-legacy details', \
         gen_random_uuid(), 'dismissed', now(), gen_random_uuid(), 'CANARY-legacy note') RETURNING id",
    )
    .bind(meta.id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let (done, _) = env.store.seal_legacy(None, 10).await.unwrap();
    assert_eq!(done.reports, 1);
    let plain: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM reports WHERE details <> '' OR resolution_note IS NOT NULL",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(plain, 0);
    let opened = env.store.get_report(legacy).await.unwrap();
    assert_eq!(opened.details, "CANARY-legacy details");
    assert_eq!(
        opened.resolution_note.as_deref(),
        Some("CANARY-legacy note")
    );
    let later = OffsetDateTime::now_utc() + time::Duration::days(366);
    let swept = env.store.run_retention(later, 1).await.unwrap();
    assert_eq!(swept.reports_deleted, 2);
    let keys: i64 = sqlx::query_scalar("SELECT count(*) FROM object_keys WHERE domain = 2")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(keys, 0);
}

#[sqlx::test(migrations = false)]
async fn reports_are_unique_per_open_target_and_reporter(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("report me")).await.unwrap();
    let alice = owner("alice_01");
    let note = env
        .store
        .add_comment(&comment(&meta.id, &alice, "spam link"))
        .await
        .unwrap();
    let user = UserId(Uuid::now_v7());
    let ip = IpHash([8u8; 16]);
    let on_paste = |reporter| NewReport {
        target: ReportTarget::Paste(meta.id.clone()),
        reason: ReportReason::Spam,
        details: "advertising".to_owned(),
        reporter,
        review_token: None,
    };
    let report = env
        .store
        .create_report(&on_paste(Reporter::User(user)))
        .await
        .unwrap();
    assert_eq!(report.status, ReportStatus::Open);
    assert_eq!(report.paste_id, Some(meta.id.clone()));
    assert!(matches!(
        env.store
            .create_report(&on_paste(Reporter::User(user)))
            .await,
        Err(StoreError::Conflict("duplicate_report"))
    ));
    env.store
        .create_report(&on_paste(Reporter::Anonymous(ip)))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_report(&on_paste(Reporter::Anonymous(ip)))
            .await,
        Err(StoreError::Conflict("duplicate_report"))
    ));
    let on_comment = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Comment(note.id),
            reason: ReportReason::Harassment,
            details: String::new(),
            reporter: Reporter::User(user),
            review_token: None,
        })
        .await
        .unwrap();
    assert_eq!(on_comment.target, ReportTarget::Comment(note.id));
    assert_eq!(on_comment.paste_id, Some(meta.id.clone()));
    assert!(on_comment.reporter_id.is_some());
    assert!(matches!(
        env.store
            .create_report(&NewReport {
                target: ReportTarget::Comment(Uuid::now_v7()),
                reason: ReportReason::Other,
                details: String::new(),
                reporter: Reporter::User(user),
                review_token: None,
            })
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store
            .create_report(&NewReport {
                target: ReportTarget::Paste(PasteId::generate()),
                reason: ReportReason::Other,
                details: String::new(),
                reporter: Reporter::User(user),
                review_token: None,
            })
            .await,
        Err(StoreError::NotFound)
    ));
    let mut long = on_paste(Reporter::User(UserId(Uuid::now_v7())));
    long.details = "d".repeat(1001);
    assert!(matches!(
        env.store.create_report(&long).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store
            .resolve_report(report.id, ReportStatus::Open, "", &moderator())
            .await,
        Err(StoreError::Invalid(_))
    ));
    let resolved = env
        .store
        .resolve_report(
            report.id,
            ReportStatus::Resolved,
            " hidden it ",
            &moderator(),
        )
        .await
        .unwrap();
    assert_eq!(resolved.status, ReportStatus::Resolved);
    assert_eq!(resolved.resolution_note.as_deref(), Some("hidden it"));
    assert!(resolved.resolved_at.is_some() && resolved.resolved_by.is_some());
    assert!(matches!(
        env.store
            .resolve_report(report.id, ReportStatus::Dismissed, "", &moderator())
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    env.store
        .create_report(&on_paste(Reporter::User(user)))
        .await
        .unwrap();
    let open = env
        .store
        .list_reports(Some(ReportStatus::Open), None, &first_page(10))
        .await
        .unwrap();
    assert_eq!(open.items.len(), 3);
    let all = env
        .store
        .list_reports(None, None, &first_page(2))
        .await
        .unwrap();
    assert_eq!(all.items.len(), 2);
    assert!(all.next.is_some());
    assert_eq!(
        env.store.reports_for_paste(&meta.id).await.unwrap().len(),
        4
    );
    assert_eq!(env.store.get_report(report.id).await.unwrap(), resolved);
    let stats = env.store.mod_stats().await.unwrap();
    assert_eq!(stats.open_reports, 3);
    env.store
        .delete_paste(&meta.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_report(&on_paste(Reporter::User(UserId(Uuid::now_v7()))))
            .await,
        Err(StoreError::Gone(TombstoneReason::Token))
    ));
}

#[sqlx::test(migrations = false)]
async fn scanner_flags_are_idempotent_and_bound_to_the_blob(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&paste("AKIAIOSFODNN7EXAMPLE"))
        .await
        .unwrap();
    let target = env.store.scan_target(&meta.id, None, 1).await.unwrap();
    assert_eq!(target.content, "AKIAIOSFODNN7EXAMPLE");
    assert_eq!(Some(target.blob_hash), meta.blob_hash);
    let flag = NewScanFlag {
        paste_id: meta.id.clone(),
        blob_hash: target.blob_hash,
        flag_type: FlagType::SecretLeak,
        severity: Severity::High,
        detector: "secrets.aws_access_key".to_owned(),
        summary: "AWS access key id".to_owned(),
        evidence: json!([{"line": 1, "excerpt": "AKIA************MPLE"}]),
    };
    let FlagInsert::Created(created) = env.store.add_scan_flag(&flag).await.unwrap() else {
        panic!("expected a new flag");
    };
    assert_eq!(created.status, FlagStatus::Open);
    let FlagInsert::Duplicate(again) = env.store.add_scan_flag(&flag).await.unwrap() else {
        panic!("expected the existing flag");
    };
    assert_eq!(again.id, created.id);
    let mut stale = flag.clone();
    stale.blob_hash = BlobHash::of(b"other");
    assert!(matches!(
        env.store.add_scan_flag(&stale).await,
        Err(StoreError::Conflict("stale_blob"))
    ));
    for evidence in [
        json!({"line": 1}),
        json!([{"line": 1, "excerpt": "x".repeat(121)}]),
        json!([{"script": "<x>"}]),
    ] {
        let mut bad = flag.clone();
        bad.evidence = evidence;
        assert!(matches!(
            env.store.add_scan_flag(&bad).await,
            Err(StoreError::Invalid(_))
        ));
    }
    let mut bad_detector = flag.clone();
    bad_detector.detector = "../etc".to_owned();
    assert!(matches!(
        env.store.add_scan_flag(&bad_detector).await,
        Err(StoreError::Invalid(_))
    ));
    let encrypted = env
        .store
        .create_paste(&unlisted(paste("{\"v\":1}")))
        .await
        .unwrap();
    assert!(matches!(
        env.store.scan_target(&encrypted.id, None, 1).await,
        Err(StoreError::Conflict("not_scannable"))
    ));
    let resolved = env
        .store
        .resolve_scan_flag(created.id, FlagStatus::Confirmed, "", &moderator())
        .await
        .unwrap();
    assert_eq!(resolved.status, FlagStatus::Confirmed);
    assert!(resolved.resolution_note.is_none());
    assert!(matches!(
        env.store
            .resolve_scan_flag(created.id, FlagStatus::Dismissed, "", &moderator())
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert_eq!(env.store.flags_for_paste(&meta.id).await.unwrap().len(), 1);
    assert_eq!(
        env.store
            .list_scan_flags(Some(FlagStatus::Confirmed), &first_page(10))
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    assert!(
        env.store
            .list_scan_flags(Some(FlagStatus::Open), &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    env.store
        .delete_paste(&meta.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert!(matches!(
        env.store.scan_target(&meta.id, None, 1).await,
        Err(StoreError::Gone(TombstoneReason::Token))
    ));
}

#[sqlx::test(migrations = false)]
async fn blocklist_entries_flag_existing_pastes_and_are_audited(pool: PgPool) {
    let env = env(pool).await;
    let content = "already posted bad thing";
    let a = env.store.create_paste(&paste(content)).await.unwrap();
    let b = env.store.create_paste(&paste(content)).await.unwrap();
    let hash = BlobHash::of(content.as_bytes());
    let entry = NewBlockedHash {
        kind: HashKind::Exact,
        hash,
        reason: "court order".to_owned(),
        source_paste: Some(a.id.clone()),
    };
    assert!(matches!(
        env.store.add_blocked_hash(&entry, &moderator()).await,
        Err(StoreError::Invalid(_))
    ));
    let added = env.store.add_blocked_hash(&entry, &admin()).await.unwrap();
    assert_eq!(added.source_paste, Some(a.id.clone()));
    assert!(matches!(
        env.store.add_blocked_hash(&entry, &admin()).await,
        Err(StoreError::Conflict("duplicate"))
    ));
    for id in [&a.id, &b.id] {
        let flags = env.store.flags_for_paste(id).await.unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].flag_type, FlagType::BlockedHashMatch);
        assert_eq!(flags[0].severity, Severity::Critical);
        assert_eq!(flags[0].detector, "core.blocklist");
        assert_eq!(flags[0].status, FlagStatus::Open);
    }
    let flag_id = env.store.flags_for_paste(&a.id).await.unwrap()[0].id;
    env.store
        .resolve_scan_flag(flag_id, FlagStatus::Dismissed, "fine", &moderator())
        .await
        .unwrap();
    assert!(env.store.is_blocked(HashKind::Exact, &hash).await.unwrap());
    assert!(
        !env.store
            .is_blocked(HashKind::Normalized, &hash)
            .await
            .unwrap()
    );
    let other = BlobHash::of(b"other");
    assert_eq!(
        env.store
            .blocked_matches(HashKind::Exact, &[other, hash])
            .await
            .unwrap(),
        vec![hash]
    );
    assert!(matches!(
        env.store
            .blocked_matches(HashKind::Exact, &vec![other; 1001])
            .await,
        Err(StoreError::Invalid(_))
    ));
    let normalized = env
        .store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Normalized,
                hash: doxland_store::normalized_content_hash(content),
                reason: "variants".to_owned(),
                source_paste: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    let listed = env.store.list_blocked_hashes(&first_page(1)).await.unwrap();
    assert_eq!(listed.items[0].id, normalized.id);
    assert!(listed.next.is_some());
    env.store
        .remove_blocked_hash(added.id, &admin(), "lifted")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .remove_blocked_hash(added.id, &admin(), "again")
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(!env.store.is_blocked(HashKind::Exact, &hash).await.unwrap());
    env.store.add_blocked_hash(&entry, &admin()).await.unwrap();
    let reopened = env.store.get_scan_flag(flag_id).await.unwrap();
    assert_eq!(reopened.status, FlagStatus::Open);
    assert!(reopened.resolved_at.is_none());
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM mod_audit ORDER BY seq")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        actions,
        [
            "blocklist.add",
            "flag.dismiss",
            "blocklist.add",
            "blocklist.remove",
            "blocklist.add"
        ]
    );
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
    assert_eq!(
        env.store.get_paste(&a.id).await.unwrap().status,
        PasteStatus::Active
    );
}

#[sqlx::test(migrations = false)]
async fn blocking_races_with_creation_never_leave_unflagged_copies(pool: PgPool) {
    let env = env(pool).await;
    for round in 0..4 {
        let content = format!("racing content {round}");
        let hash = BlobHash::of(content.as_bytes());
        let mut creators = Vec::new();
        for _ in 0..10 {
            let store = env.store.clone();
            let new = paste(&content);
            creators.push(tokio::spawn(async move { store.create_paste(&new).await }));
        }
        let store = env.store.clone();
        let blocker = tokio::spawn(async move {
            store
                .add_blocked_hash(
                    &NewBlockedHash {
                        kind: HashKind::Exact,
                        hash,
                        reason: "race".to_owned(),
                        source_paste: None,
                    },
                    &admin(),
                )
                .await
        });
        let mut created = Vec::new();
        for task in creators {
            match task.await.unwrap() {
                Ok(meta) => created.push(meta.id),
                Err(StoreError::BlockedContent) => {}
                Err(other) => panic!("unexpected {other:?}"),
            }
        }
        blocker.await.unwrap().unwrap();
        for id in &created {
            let flags = env.store.flags_for_paste(id).await.unwrap();
            assert!(
                flags
                    .iter()
                    .any(|f| f.flag_type == FlagType::BlockedHashMatch
                        && f.status == FlagStatus::Open),
                "paste {id} escaped the blocklist"
            );
        }
        assert!(matches!(
            env.store.create_paste(&paste(&content)).await,
            Err(StoreError::BlockedContent)
        ));
    }
}

fn plain_in(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[sqlx::test(migrations = false)]
async fn flag_texts_are_sealed_at_rest_and_die_with_the_paste(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&paste("evidence words"))
        .await
        .unwrap();
    let target = env.store.scan_target(&meta.id, None, 1).await.unwrap();
    let flag = NewScanFlag {
        paste_id: meta.id.clone(),
        blob_hash: target.blob_hash,
        flag_type: FlagType::Spam,
        severity: Severity::Low,
        detector: "spam.canary".to_owned(),
        summary: "canary summary".to_owned(),
        evidence: json!([{"line": 1, "excerpt": "canary excerpt"}]),
    };
    let FlagInsert::Created(created) = env.store.add_scan_flag(&flag).await.unwrap() else {
        panic!("expected a new flag");
    };
    assert_eq!(created.summary, "canary summary");
    assert_eq!(created.evidence, flag.evidence);
    let resolved = env
        .store
        .resolve_scan_flag(
            created.id,
            FlagStatus::Dismissed,
            "canary note",
            &moderator(),
        )
        .await
        .unwrap();
    assert_eq!(resolved.resolution_note.as_deref(), Some("canary note"));
    let row: (String, String, Option<String>, Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT summary, evidence::text, resolution_note, summary_sealed, evidence_sealed, \
         resolution_sealed FROM scan_flags WHERE id = $1",
    )
    .bind(created.id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(row.0, "");
    assert_eq!(row.1, "[]");
    assert_eq!(row.2, None);
    for sealed in [&row.3, &row.4, &row.5] {
        assert_eq!(&sealed[..4], b"DXS1");
        assert!(!plain_in(sealed, "canary"));
    }
    let read = env.store.get_scan_flag(created.id).await.unwrap();
    assert_eq!(read.summary, "canary summary");
    assert_eq!(read.resolution_note.as_deref(), Some("canary note"));
    assert_eq!(
        env.store.flags_for_paste(&meta.id).await.unwrap()[0].evidence,
        flag.evidence
    );
    env.store
        .moderate_paste(&meta.id, PasteModAction::Purge, &admin(), "cleanup")
        .await
        .unwrap();
    let gone = env.store.get_scan_flag(created.id).await.unwrap();
    assert_eq!(gone.summary, "");
    assert_eq!(gone.evidence, json!([]));
    assert_eq!(gone.resolution_note, None);
}

#[sqlx::test(migrations = false)]
async fn legacy_flag_texts_are_sealed_by_the_job(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("old flag")).await.unwrap();
    let target = env.store.scan_target(&meta.id, None, 1).await.unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO scan_flags (paste_id, blob_hash, flag_type, severity, detector, summary, \
         evidence, status, resolved_at, resolved_by, resolution_note) VALUES ($1, $2, 'spam', \
         'low', 'spam.old', 'old summary', '[{\"line\": 1}]', 'dismissed', now(), $3, 'old note') \
         RETURNING id",
    )
    .bind(meta.id.as_str())
    .bind(target.blob_hash.0)
    .bind(Uuid::now_v7())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let before = env.store.get_scan_flag(id).await.unwrap();
    assert_eq!(before.summary, "old summary");
    let (report, _) = env.store.seal_legacy(None, 50).await.unwrap();
    assert_eq!(report.flags, 1);
    let (summary, note, sealed): (String, Option<String>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT summary, resolution_note, summary_sealed FROM scan_flags WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(summary, "");
    assert_eq!(note, None);
    assert!(sealed.is_some());
    let after = env.store.get_scan_flag(id).await.unwrap();
    assert_eq!(after.summary, "old summary");
    assert_eq!(after.resolution_note.as_deref(), Some("old note"));
    assert_eq!(after.evidence, json!([{"line": 1}]));
}

#[sqlx::test(migrations = false)]
async fn appeal_and_staff_reasons_are_sealed_at_rest(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("appealed words"), &alice))
        .await
        .unwrap();
    env.store
        .moderate_paste(&meta.id, PasteModAction::Hide, &moderator(), "x")
        .await
        .unwrap();
    let appeal = env
        .store
        .create_appeal(
            &meta.id,
            alice.id,
            &alice.name,
            "canary appeal words that are long enough",
        )
        .await
        .unwrap();
    assert_eq!(appeal.reason, "canary appeal words that are long enough");
    let (decided, _) = env
        .store
        .decide_appeal(
            appeal.id,
            AppealDecision::Deny,
            "canary decision note",
            &moderator(),
        )
        .await
        .unwrap();
    assert_eq!(decided.decision_note, "canary decision note");
    let row: (String, String, Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT reason, decision_note, reason_sealed, decision_sealed FROM appeals WHERE id = $1",
    )
    .bind(appeal.id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!((row.0.as_str(), row.1.as_str()), ("", ""));
    assert!(!plain_in(&row.2, "canary"));
    assert!(!plain_in(&row.3, "canary"));
    let ban = env
        .store
        .add_ban(
            &NewBan {
                subject: BanSubject::User(alice.id),
                reason: "canary ban reason".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(ban.reason, "canary ban reason");
    let (plain, sealed): (String, Vec<u8>) =
        sqlx::query_as("SELECT reason, reason_sealed FROM banned_actors WHERE id = $1")
            .bind(ban.id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(plain, "");
    assert!(!plain_in(&sealed, "canary"));
    let listed = env.store.list_bans(false, &first_page(10)).await.unwrap();
    assert_eq!(listed.items[0].reason, "canary ban reason");
    let entry = env
        .store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Exact,
                hash: BlobHash::of(b"blocked canary"),
                reason: "canary block reason".to_owned(),
                source_paste: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(entry.reason, "canary block reason");
    let (plain, sealed): (String, Vec<u8>) =
        sqlx::query_as("SELECT reason, reason_sealed FROM blocked_hashes WHERE id = $1")
            .bind(entry.id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(plain, "");
    assert!(!plain_in(&sealed, "canary"));
    env.store
        .moderate_paste(&meta.id, PasteModAction::Purge, &admin(), "cleanup")
        .await
        .unwrap();
    let gone = env.store.get_appeal(appeal.id).await.unwrap();
    assert_eq!(gone.reason, "");
    assert_eq!(gone.decision_note, "");
}

#[sqlx::test(migrations = false)]
async fn legacy_appeal_and_ban_reasons_are_sealed_by_the_job(pool: PgPool) {
    let env = env(pool).await;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO banned_actors (kind, subject, reason, created_by) \
         VALUES ('ip', $1, 'old ban reason', $2) RETURNING id",
    )
    .bind("0".repeat(32))
    .bind(Uuid::now_v7())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let (report, _) = env.store.seal_legacy(None, 50).await.unwrap();
    assert!(report.reasons >= 1);
    let (plain, sealed): (String, Option<Vec<u8>>) =
        sqlx::query_as("SELECT reason, reason_sealed FROM banned_actors WHERE id = $1")
            .bind(id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(plain, "");
    assert!(sealed.is_some());
    let listed = env.store.list_bans(false, &first_page(10)).await.unwrap();
    assert_eq!(listed.items[0].reason, "old ban reason");
}
