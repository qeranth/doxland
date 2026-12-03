use doxland_store::{
    BlobHash, FlagType, ModActor, NewPaste, NewScanFlag, Owner, PasteEdit, PasteId, PasteModAction,
    PasteStatus, Rank, RevisionChange, RevisionRemover, SearchPageRequest, Severity, StoreError,
    Tier, TierRule, TombstoneReason, UserId, Visibility,
};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{
    admin, elite, env, first_page, grant, outbox_types, owned, owner, paste, refcount, unlisted,
};

fn edit(id: &PasteId, owner: &Owner, base: i32) -> PasteEdit {
    PasteEdit {
        paste_id: id.clone(),
        owner: owner.id,
        base_revision: base,
        title: None,
        content: None,
        syntax: None,
        display: None,
        intel: doxland_store::IntelChange::Keep,
        search_config: doxland_store::SearchConfig::Simple,
        visibility: None,
        expires_at: None,
        message: String::new(),
        e2e: None,
        photos: None,
        crew_entry: None,
    }
}

fn with_content(id: &PasteId, owner: &Owner, base: i32, content: &str) -> PasteEdit {
    PasteEdit {
        content: Some(content.to_owned()),
        ..edit(id, owner, base)
    }
}

fn e2e(id: char) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("v".to_owned(), Value::from(2));
    map.insert("id".to_owned(), Value::String(id.to_string().repeat(43)));
    map.insert("mode".to_owned(), Value::String("key".to_owned()));
    map
}

fn encrypted(owner: &Owner) -> NewPaste {
    let mut new = owned(paste("ENVELOPEZERO"), owner);
    new.title = String::new();
    new.encrypted = true;
    new.searchable = false;
    new.visibility = Visibility::Unlisted;
    new.e2e = Some(e2e('A'));
    new
}

async fn total_refcount(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(refcount), 0)::int8 FROM blobs), \
         ((SELECT count(*) FROM pastes WHERE blob_hash IS NOT NULL) \
          + (SELECT count(*) FROM paste_revisions WHERE blob_hash IS NOT NULL))::int8",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn an_edit_supersedes_the_current_revision_exactly_once(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("server {\n    listen 8080;\n}\n"), &alice))
        .await
        .unwrap();
    env.store.pin_paste(&meta.id, &admin()).await.unwrap();
    let mut change = with_content(
        &meta.id,
        &alice,
        1,
        "server {\n    listen 127.0.0.1:8080;\n}\n",
    );
    change.title = Some("nginx notes".to_owned());
    change.message = "  fix the listen line  ".to_owned();
    change.syntax = Some(("nginx".to_owned(), true));
    let second = env.store.edit_paste(&change).await.unwrap();
    assert_eq!(second.revision, 2);
    assert_eq!(
        second.revision_changes,
        [
            RevisionChange::Title,
            RevisionChange::Content,
            RevisionChange::Syntax
        ]
    );
    assert_eq!(second.revision_message, "fix the listen line");
    assert!(second.syntax_detected);
    assert!(second.updated_at.unwrap() > meta.created_at);
    assert!(second.pinned);
    let (current, history) = env.store.list_revisions(&meta.id).await.unwrap();
    assert_eq!(current.revision, 2);
    assert_eq!(
        history
            .iter()
            .map(|r| (r.rev, r.current))
            .collect::<Vec<_>>(),
        [(2, true), (1, false)]
    );
    assert_eq!(history[1].changes, [RevisionChange::Created]);
    assert_eq!(history[1].title, "hello world");
    assert_eq!(history[1].superseded_at, second.updated_at);
    assert_eq!(history[0].created_at, second.updated_at.unwrap());
    let old = env.store.read_revision(&meta.id, 1).await.unwrap();
    assert_eq!(&*old.content, "server {\n    listen 8080;\n}\n");
    assert!(!old.revision.current);
    let now = env.store.read_revision(&meta.id, 2).await.unwrap();
    assert!(now.revision.current && now.content.contains("127.0.0.1"));
    assert!(matches!(
        env.store.read_revision(&meta.id, 3).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store.read_revision(&meta.id, 0).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store.edit_paste(&edit(&meta.id, &alice, 2)).await,
        Err(StoreError::Conflict("no_change"))
    ));
    assert!(matches!(
        env.store
            .edit_paste(&with_content(&meta.id, &alice, 1, "stale"))
            .await,
        Err(StoreError::Conflict("revision_conflict"))
    ));
    assert!(matches!(
        env.store
            .edit_paste(&with_content(&meta.id, &owner("mallory_9"), 2, "takeover"))
            .await,
        Err(StoreError::NotFound)
    ));
    let mut bad_message = with_content(&meta.id, &alice, 2, "x");
    bad_message.message = "two\nlines".to_owned();
    assert!(matches!(
        env.store.edit_paste(&bad_message).await,
        Err(StoreError::Invalid(_))
    ));
    let mut private = edit(&meta.id, &alice, 2);
    private.visibility = Some(Visibility::Private);
    assert!(matches!(
        env.store.edit_paste(&private).await,
        Err(StoreError::Field {
            field: "visibility",
            code: "narrowing_requires_new_paste"
        })
    ));
    let mut third = edit(&meta.id, &alice, 2);
    third.title = Some("third title".to_owned());
    let third = env.store.edit_paste(&third).await.unwrap();
    assert_eq!(third.revision_changes, [RevisionChange::Title]);
    assert!(third.updated_at > second.updated_at);
    let changes: Vec<String> = sqlx::query_scalar(
        "SELECT COALESCE(payload ->> 'change', '') FROM outbox WHERE paste_id = $1 ORDER BY id",
    )
    .bind(meta.id.as_str())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(changes.iter().filter(|c| *c == "revision").count(), 2);
}

#[sqlx::test(migrations = false)]
async fn twenty_concurrent_edits_on_one_base_land_exactly_once(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("base"), &alice))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for n in 0..20 {
        let store = env.store.clone();
        let change = with_content(&meta.id, &alice, 1, &format!("edit {n}"));
        tasks.push(tokio::spawn(async move { store.edit_paste(&change).await }));
    }
    let mut landed = 0;
    let mut conflicts = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(meta) => {
                assert_eq!(meta.revision, 2);
                landed += 1;
            }
            Err(StoreError::Conflict("revision_conflict")) => conflicts += 1,
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((landed, conflicts), (1, 19));
    let (_, history) = env.store.list_revisions(&meta.id).await.unwrap();
    assert_eq!(history.len(), 2);
    let (sum, rows) = total_refcount(&env.pool).await;
    assert_eq!(sum, rows);
}

#[sqlx::test(migrations = false)]
async fn the_hundredth_revision_is_the_last(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let meta = env
        .store
        .create_paste(&owned(paste("v1"), &alice))
        .await
        .unwrap();
    for base in 1..100 {
        let next = env
            .store
            .edit_paste(&with_content(
                &meta.id,
                &alice,
                base,
                &format!("v{}", base + 1),
            ))
            .await
            .unwrap();
        assert_eq!(next.revision, base + 1);
    }
    let (current, history) = env.store.list_revisions(&meta.id).await.unwrap();
    assert_eq!((current.revision, history.len()), (100, 100));
    let mut over = with_content(&meta.id, &alice, 100, "v101");
    assert!(matches!(
        env.store.edit_paste(&over).await,
        Err(StoreError::Invalid(_))
    ));
    for base in [99, 50] {
        over.base_revision = base;
        assert!(matches!(
            env.store.edit_paste(&over).await,
            Err(StoreError::LimitExceeded("revisions"))
        ));
    }
}

#[sqlx::test(migrations = false)]
async fn only_active_lasting_owned_pastes_are_editable(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let anonymous = env.store.create_paste(&paste("anon")).await.unwrap();
    assert!(matches!(
        env.store
            .edit_paste(&with_content(&anonymous.id, &alice, 1, "x"))
            .await,
        Err(StoreError::NotFound)
    ));
    let mut burn = owned(paste("burn"), &alice);
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let mut limited = owned(paste("limited"), &alice);
    limited.max_views = Some(3);
    limited.comments_enabled = false;
    limited.searchable = false;
    let limited = unlisted(limited);
    for new in [burn, limited] {
        let meta = env.store.create_paste(&new).await.unwrap();
        assert!(matches!(
            env.store
                .edit_paste(&with_content(&meta.id, &alice, 1, "x"))
                .await,
            Err(StoreError::Conflict("not_editable"))
        ));
    }
    let hidden = env
        .store
        .create_paste(&owned(paste("hide"), &alice))
        .await
        .unwrap();
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .edit_paste(&with_content(&hidden.id, &alice, 1, "x"))
            .await,
        Err(StoreError::Conflict("not_editable"))
    ));
    let mut short = owned(paste("short"), &alice);
    short.expires_at = Some(OffsetDateTime::now_utc() + Duration::minutes(5));
    let short = env.store.create_paste(&short).await.unwrap();
    let mut extend = edit(&short.id, &alice, 1);
    extend.expires_at = Some(Some(OffsetDateTime::now_utc() + Duration::days(400)));
    assert!(matches!(
        env.store.edit_paste(&extend).await,
        Err(StoreError::Invalid(_))
    ));
    extend.expires_at = Some(None);
    assert!(matches!(
        env.store.edit_paste(&extend).await,
        Err(StoreError::TierLimit {
            rule: TierRule::Expiry,
            tier: Tier::User
        })
    ));
    grant(&env.store, alice.id, Rank::Rich).await;
    let lasting = env.store.edit_paste(&extend).await.unwrap();
    assert_eq!(lasting.expires_at, None);
    assert_eq!(lasting.revision_changes, [RevisionChange::Expiry]);
    let mut plain_e2e = edit(&lasting.id, &alice, 2);
    plain_e2e.title = Some("t".to_owned());
    plain_e2e.e2e = Some(e2e('B'));
    assert!(matches!(
        env.store.edit_paste(&plain_e2e).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn encrypted_edits_carry_a_new_envelope_and_its_id(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env.store.create_paste(&encrypted(&alice)).await.unwrap();
    assert_eq!(meta.revision_e2e, Some(e2e('A')));
    let mut title_only = edit(&meta.id, &alice, 1);
    title_only.title = Some("leak".to_owned());
    assert!(matches!(
        env.store.edit_paste(&title_only).await,
        Err(StoreError::Invalid(_))
    ));
    let mut detected = with_content(&meta.id, &alice, 1, "ENVELOPEONE");
    detected.syntax = Some(("rust".to_owned(), true));
    assert!(matches!(
        env.store.edit_paste(&detected).await,
        Err(StoreError::Invalid(_))
    ));
    let mut next = with_content(&meta.id, &alice, 1, "ENVELOPEONE");
    next.e2e = Some(e2e('B'));
    next.visibility = Some(Visibility::Private);
    let second = env.store.edit_paste(&next).await.unwrap();
    assert_eq!(second.revision_e2e, Some(e2e('B')));
    assert_eq!(
        second.revision_changes,
        [RevisionChange::Content, RevisionChange::Visibility]
    );
    let first_id = "A".repeat(43);
    let second_id = "B".repeat(43);
    assert_eq!(
        env.store
            .revision_by_envelope_id(&meta.id, &first_id)
            .await
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        env.store
            .revision_by_envelope_id(&meta.id, &second_id)
            .await
            .unwrap(),
        Some(2)
    );
    assert_eq!(
        env.store
            .revision_by_envelope_id(&meta.id, &"C".repeat(43))
            .await
            .unwrap(),
        None
    );
    assert!(matches!(
        env.store.revision_by_envelope_id(&meta.id, "short").await,
        Err(StoreError::Invalid(_))
    ));
    let (_, history) = env.store.list_revisions(&meta.id).await.unwrap();
    assert_eq!(history[1].e2e, Some(e2e('A')));
    let mut huge = with_content(&meta.id, &alice, 2, "ENVELOPETWO");
    let mut big = Map::new();
    big.insert("pad".to_owned(), Value::String("x".repeat(5000)));
    huge.e2e = Some(big);
    assert!(matches!(
        env.store.edit_paste(&huge).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn search_follows_the_current_revision(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("zanzibar quokka migration"), &alice))
        .await
        .unwrap();
    let search = |query: &'static str| {
        let store = env.store.clone();
        async move {
            store
                .search_v2(
                    query,
                    &SearchPageRequest {
                        after: None,
                        limit: 10,
                        as_of: OffsetDateTime::now_utc(),
                    },
                    None,
                )
                .await
                .unwrap()
                .items
                .len()
        }
    };
    assert_eq!(search("quokka").await, 1);
    let mut retitle = edit(&meta.id, &alice, 1);
    retitle.title = Some("platypus".to_owned());
    env.store.edit_paste(&retitle).await.unwrap();
    assert_eq!(search("quokka").await, 1);
    assert_eq!(search("platypus").await, 1);
    let mut hide = edit(&meta.id, &alice, 2);
    hide.visibility = Some(Visibility::Unlisted);
    assert!(matches!(
        env.store.edit_paste(&hide).await,
        Err(StoreError::Field {
            field: "visibility",
            code: "narrowing_requires_new_paste"
        })
    ));
    assert_eq!(search("quokka").await, 1);
    env.store
        .edit_paste(&with_content(&meta.id, &alice, 2, "wombat only now"))
        .await
        .unwrap();
    assert_eq!(search("quokka").await, 0);
    assert_eq!(search("wombat").await, 1);
}

#[sqlx::test(migrations = false)]
async fn removing_a_revision_erases_it_and_releases_its_blob(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("my secret token 42"), &alice))
        .await
        .unwrap();
    let mut scrub = with_content(&meta.id, &alice, 1, "token removed");
    scrub.message = "remove the token".to_owned();
    env.store.edit_paste(&scrub).await.unwrap();
    env.store
        .edit_paste(&with_content(&meta.id, &alice, 2, "token removed, final"))
        .await
        .unwrap();
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(1));
    assert!(matches!(
        env.store
            .remove_revision(&meta.id, 3, RevisionRemover::Owner(alice.id), None, "")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert!(matches!(
        env.store
            .remove_revision(
                &meta.id,
                1,
                RevisionRemover::Owner(UserId(uuid::Uuid::now_v7())),
                None,
                ""
            )
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store
            .remove_revision(&meta.id, 1, RevisionRemover::Staff, None, "x")
            .await,
        Err(StoreError::Invalid(_))
    ));
    let removed = env
        .store
        .remove_revision(&meta.id, 1, RevisionRemover::Owner(alice.id), None, "")
        .await
        .unwrap();
    assert_eq!(removed.rev, 1);
    assert!(removed.blob_hash.is_none() && removed.title.is_empty());
    assert!(matches!(
        removed.removed,
        Some((_, RevisionRemover::Owner(user))) if user == alice.id
    ));
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(0));
    assert!(matches!(
        env.store.read_revision(&meta.id, 1).await,
        Err(StoreError::RevisionRemoved)
    ));
    assert!(matches!(
        env.store
            .remove_revision(&meta.id, 1, RevisionRemover::Owner(alice.id), None, "")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    let audits_before = crate::common::audit_count(&env.pool).await;
    let staff = env
        .store
        .remove_revision(
            &meta.id,
            2,
            RevisionRemover::Staff,
            Some(&admin()),
            "personal data",
        )
        .await
        .unwrap();
    assert!(matches!(staff.removed, Some((_, RevisionRemover::Staff))));
    assert_eq!(
        crate::common::audit_count(&env.pool).await,
        audits_before + 1
    );
    let entry = env
        .store
        .list_audit(doxland_store::SeqPageRequest {
            before: None,
            limit: 1,
        })
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(entry.action, "revision.remove");
    assert_eq!(entry.details, json!({"revision": 2}));
    let (_, history) = env.store.list_revisions(&meta.id).await.unwrap();
    assert!(history[1].removed.is_some() && history[2].removed.is_some());
    let changes: Vec<String> = sqlx::query_scalar(
        "SELECT COALESCE(payload ->> 'change', '') FROM outbox WHERE paste_id = $1 ORDER BY id",
    )
    .bind(meta.id.as_str())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        changes.iter().filter(|c| *c == "revision_removed").count(),
        2
    );
    let (sum, rows) = total_refcount(&env.pool).await;
    assert_eq!(sum, rows);
}

#[sqlx::test(migrations = false)]
async fn the_scanner_sees_and_flags_every_live_revision(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("AKIAIOSFODNN7EXAMPLE"), &alice))
        .await
        .unwrap();
    let first_blob = meta.blob_hash.unwrap();
    env.store
        .edit_paste(&with_content(&meta.id, &alice, 1, "clean now"))
        .await
        .unwrap();
    env.store
        .edit_paste(&with_content(&meta.id, &alice, 2, "AKIAIOSFODNN7EXAMPLE"))
        .await
        .unwrap();
    assert_eq!(
        env.store
            .revision_of_blob(&meta.id, &first_blob)
            .await
            .unwrap(),
        [1, 3]
    );
    let first = env.store.scan_target(&meta.id, Some(1), 1).await.unwrap();
    assert_eq!((first.revision, first.blob_hash), (1, first_blob));
    let current = env.store.scan_target(&meta.id, None, 1).await.unwrap();
    assert_eq!(current.revision, 3);
    let middle = env.store.scan_target(&meta.id, Some(2), 1).await.unwrap();
    assert_eq!(middle.content, "clean now");
    assert!(matches!(
        env.store.scan_target(&meta.id, Some(9), 1).await,
        Err(StoreError::NotFound)
    ));
    let flag = |blob: BlobHash| NewScanFlag {
        paste_id: meta.id.clone(),
        blob_hash: blob,
        flag_type: FlagType::SecretLeak,
        severity: Severity::High,
        detector: "secrets.aws".to_owned(),
        summary: "key".to_owned(),
        evidence: json!([]),
    };
    env.store
        .add_scan_flag(&flag(middle.blob_hash))
        .await
        .unwrap();
    env.store
        .remove_revision(&meta.id, 2, RevisionRemover::Owner(alice.id), None, "")
        .await
        .unwrap();
    assert!(matches!(
        env.store.scan_target(&meta.id, Some(2), 1).await,
        Err(StoreError::RevisionRemoved)
    ));
    let mut late = flag(middle.blob_hash);
    late.detector = "secrets.other".to_owned();
    assert!(matches!(
        env.store.add_scan_flag(&late).await,
        Err(StoreError::Conflict("stale_blob"))
    ));
    assert!(matches!(
        env.store
            .add_scan_flag(&flag(BlobHash::of(b"never stored")))
            .await,
        Err(StoreError::Conflict("stale_blob"))
    ));
}

#[sqlx::test(migrations = false)]
async fn reference_counts_stay_exact_through_edits_removals_tombstones_and_repair(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let contents = ["alpha", "beta", "gamma", "alpha", "delta", "beta"];
    let mut ids = Vec::new();
    for seed in 0..4 {
        let meta = env
            .store
            .create_paste(&owned(paste(contents[seed % contents.len()]), &alice))
            .await
            .unwrap();
        ids.push(meta.id);
    }
    for (step, id) in ids.iter().cycle().take(24).enumerate() {
        let current = env.store.get_paste(id).await.unwrap();
        if current.status == PasteStatus::Deleted {
            continue;
        }
        let action = step % 6;
        match action {
            0..=2 => {
                let content = contents[(step * 7 + 3) % contents.len()];
                let mut change = with_content(id, &alice, current.revision, content);
                if env.store.read_paste_content(id).await.unwrap().content == content {
                    change.title = Some(format!("title {step}"));
                }
                env.store.edit_paste(&change).await.unwrap();
            }
            3 if current.revision > 1 => {
                let _ = env
                    .store
                    .remove_revision(id, 1, RevisionRemover::Owner(alice.id), None, "")
                    .await;
            }
            5 if step > 12 => {
                env.store
                    .delete_paste(id, TombstoneReason::Owner)
                    .await
                    .unwrap();
            }
            _ => {}
        }
        let (sum, rows) = total_refcount(&env.pool).await;
        assert_eq!(sum, rows, "step {step}");
    }
    sqlx::query("UPDATE blobs SET refcount = refcount + 3, zero_since = NULL")
        .execute(&env.pool)
        .await
        .unwrap();
    let repaired = env.store.gc_blobs(OffsetDateTime::now_utc()).await.unwrap();
    assert!(repaired.refcounts_fixed > 0);
    let (sum, rows) = total_refcount(&env.pool).await;
    assert_eq!(sum, rows);
    let collected = env
        .store
        .gc_blobs(OffsetDateTime::now_utc() + Duration::hours(2))
        .await
        .unwrap();
    assert_eq!(collected.refcounts_fixed, 0);
    let (sum, rows) = total_refcount(&env.pool).await;
    assert_eq!(sum, rows);
}

#[sqlx::test(migrations = false)]
async fn tombstones_drop_the_history_and_every_revision_blob(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("one"), &alice))
        .await
        .unwrap();
    let two = env
        .store
        .edit_paste(&with_content(&meta.id, &alice, 1, "two"))
        .await
        .unwrap();
    let three = env
        .store
        .edit_paste(&with_content(&meta.id, &alice, 2, "three"))
        .await
        .unwrap();
    env.store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    for (rev, hash) in [
        (1, meta.blob_hash),
        (2, two.blob_hash),
        (3, three.blob_hash),
    ] {
        assert_eq!(refcount(&env.pool, hash).await, Some(0), "{rev}");
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM paste_revisions WHERE paste_id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(matches!(
        env.store.list_revisions(&meta.id).await,
        Err(StoreError::Gone(TombstoneReason::Owner))
    ));
    assert!(matches!(
        env.store.read_revision(&meta.id, 1).await,
        Err(StoreError::Gone(TombstoneReason::Owner))
    ));
    let tombstone = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(tombstone.revision, 3);
    assert!(tombstone.revision_message.is_empty() && tombstone.revision_e2e.is_none());
    assert_eq!(
        outbox_types(&env.pool, &meta.id)
            .await
            .last()
            .map(String::as_str),
        Some("paste.deleted")
    );
    let staff: &ModActor = &admin();
    let listed = env
        .store
        .mod_pastes_with_ips(Some(PasteStatus::Deleted), &first_page(10))
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert!(staff.bulk_id.is_none());
}
