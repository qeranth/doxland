use doxland_store::{
    AppealDecision, AppealStatus, CollectionId, HashKind, ModActor, NewBlockedHash, NoteTarget,
    PasteEdit, PasteId, PasteModAction, PasteStatus, SeqPageRequest, StoreError, UserId,
    normalized_content_hash,
};
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{admin, audit_count, env, first_page, moderator, owned, owner, paste};

const REASON: &str = "this was a configuration file, not spam";

async fn last_audit(store: &doxland_store::Store) -> doxland_store::AuditEntry {
    store
        .list_audit(SeqPageRequest {
            before: None,
            limit: 1,
        })
        .await
        .unwrap()
        .items
        .remove(0)
}

#[sqlx::test(migrations = false)]
async fn owners_appeal_each_moderation_decision_once(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("my config"), &alice))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_appeal(&meta.id, alice.id, &alice.name, REASON)
            .await,
        Err(StoreError::Conflict("not_appealable"))
    ));
    env.store
        .moderate_paste(&meta.id, PasteModAction::Hide, &moderator(), "spam")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_appeal(&meta.id, owner("bob_02").id, &alice.name, REASON)
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store
            .create_appeal(&meta.id, alice.id, &alice.name, "too short")
            .await,
        Err(StoreError::Invalid(_))
    ));
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let store = env.store.clone();
        let id = meta.id.clone();
        let alice = alice.clone();
        tasks.push(tokio::spawn(async move {
            store
                .create_appeal(&id, alice.id, &alice.name, REASON)
                .await
        }));
    }
    let mut filed = Vec::new();
    let mut refused = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(appeal) => filed.push(appeal),
            Err(StoreError::Conflict("appeal_exists")) => refused += 1,
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((filed.len(), refused), (1, 9));
    let appeal = filed.remove(0);
    assert_eq!(appeal.against_status, PasteStatus::Hidden);
    assert_eq!(appeal.status, AppealStatus::Open);
    assert_eq!(env.store.mod_stats().await.unwrap().open_appeals, 1);
    assert!(matches!(
        env.store
            .decide_appeal(appeal.id, AppealDecision::Deny, "  ", &moderator())
            .await,
        Err(StoreError::Invalid(_))
    ));
    let (denied, still) = env
        .store
        .decide_appeal(
            appeal.id,
            AppealDecision::Deny,
            "the content matches our spam rules",
            &moderator(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status, AppealStatus::Denied);
    assert_eq!(denied.decided_by_name.as_ref().unwrap().as_str(), "mod_one");
    assert_eq!(still.status, PasteStatus::Hidden);
    assert!(matches!(
        env.store
            .decide_appeal(appeal.id, AppealDecision::Grant, "", &moderator())
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert!(matches!(
        env.store
            .create_appeal(&meta.id, alice.id, &alice.name, REASON)
            .await,
        Err(StoreError::Conflict("appeal_exists"))
    ));
    env.store
        .moderate_paste(&meta.id, PasteModAction::Remove, &moderator(), "escalated")
        .await
        .unwrap();
    let second = env
        .store
        .create_appeal(&meta.id, alice.id, &alice.name, REASON)
        .await
        .unwrap();
    assert_eq!(second.against_status, PasteStatus::Removed);
    let audits = audit_count(&env.pool).await;
    let (granted, restored) = env
        .store
        .decide_appeal(second.id, AppealDecision::Grant, "", &admin())
        .await
        .unwrap();
    assert_eq!(granted.status, AppealStatus::Granted);
    assert_eq!(restored.status, PasteStatus::Active);
    assert_eq!(audit_count(&env.pool).await, audits + 1);
    let entry = last_audit(&env.store).await;
    assert_eq!(entry.action, "appeal.grant");
    assert_eq!(entry.target_type, "appeal");
    assert_eq!(
        entry.details,
        json!({"paste_id": meta.id.as_str(), "restored": true})
    );
    let latest = env.store.paste_appeal(&meta.id).await.unwrap().unwrap();
    assert_eq!(latest.id, second.id);
    let mine = env
        .store
        .user_appeals(alice.id, &first_page(10))
        .await
        .unwrap();
    assert_eq!(mine.items.len(), 2);
    assert_eq!(mine.items[0].0.id, second.id);
    assert_eq!(mine.items[0].1.as_ref().unwrap().id, meta.id);
    for (status, count) in [
        (Some(AppealStatus::Granted), 1),
        (Some(AppealStatus::Denied), 1),
        (Some(AppealStatus::Open), 0),
        (None, 2),
    ] {
        assert_eq!(
            env.store
                .list_appeals(status, &first_page(10))
                .await
                .unwrap()
                .items
                .len(),
            count
        );
    }
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn any_other_state_change_closes_an_open_appeal(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let hide = |id: PasteId| {
        let store = env.store.clone();
        async move {
            store
                .moderate_paste(&id, PasteModAction::Hide, &moderator(), "review")
                .await
                .unwrap();
        }
    };
    let restored = env
        .store
        .create_paste(&owned(paste("restored directly"), &alice))
        .await
        .unwrap();
    hide(restored.id.clone()).await;
    let first = env
        .store
        .create_appeal(&restored.id, alice.id, &alice.name, REASON)
        .await
        .unwrap();
    env.store
        .moderate_paste(&restored.id, PasteModAction::Restore, &moderator(), "fine")
        .await
        .unwrap();
    assert_eq!(
        env.store.get_appeal(first.id).await.unwrap().status,
        AppealStatus::Closed
    );
    assert_eq!(last_audit(&env.store).await.details["appeals_closed"], 1);
    let purged = env
        .store
        .create_paste(&owned(paste("purged"), &alice))
        .await
        .unwrap();
    hide(purged.id.clone()).await;
    let second = env
        .store
        .create_appeal(&purged.id, alice.id, &alice.name, REASON)
        .await
        .unwrap();
    env.store
        .moderate_paste(&purged.id, PasteModAction::Purge, &admin(), "illegal")
        .await
        .unwrap();
    let closed = env.store.get_appeal(second.id).await.unwrap();
    assert_eq!(closed.status, AppealStatus::Closed);
    assert!(closed.decided_at.is_some() && closed.decided_by.is_none());
    assert!(matches!(
        env.store
            .decide_appeal(second.id, AppealDecision::Grant, "", &admin())
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    let owned_delete = env
        .store
        .create_paste(&owned(paste("deleted by owner"), &alice))
        .await
        .unwrap();
    hide(owned_delete.id.clone()).await;
    let third = env
        .store
        .create_appeal(&owned_delete.id, alice.id, &alice.name, REASON)
        .await
        .unwrap();
    env.store
        .delete_paste(&owned_delete.id, doxland_store::TombstoneReason::Owner)
        .await
        .unwrap();
    assert_eq!(
        env.store.get_appeal(third.id).await.unwrap().status,
        AppealStatus::Closed
    );
    let mut expiring = owned(paste("expiring"), &alice);
    expiring.expires_at = Some(OffsetDateTime::now_utc() + Duration::minutes(5));
    let expiring = env.store.create_paste(&expiring).await.unwrap();
    hide(expiring.id.clone()).await;
    let fourth = env
        .store
        .create_appeal(&expiring.id, alice.id, &alice.name, REASON)
        .await
        .unwrap();
    env.store
        .run_retention(OffsetDateTime::now_utc() + Duration::minutes(6), 1)
        .await
        .unwrap();
    assert_eq!(
        env.store.get_appeal(fourth.id).await.unwrap().status,
        AppealStatus::Closed
    );
    assert_eq!(env.store.mod_stats().await.unwrap().open_appeals, 0);
}

#[sqlx::test(migrations = false)]
async fn moderator_notes_are_staff_only_audited_and_purged(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("noted")).await.unwrap();
    let user = UserId(Uuid::now_v7());
    let target = NoteTarget::Paste(meta.id.clone());
    let plain = crate::common::actor("plain_user", doxland_store::Role::User);
    assert!(matches!(
        env.store.add_note(&target, "watch this", &plain).await,
        Err(StoreError::Invalid(_))
    ));
    for bad in ["", "   ", &"n".repeat(2001)] {
        assert!(matches!(
            env.store.add_note(&target, bad, &moderator()).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert!(matches!(
        env.store
            .add_note(&NoteTarget::Paste(PasteId::generate()), "x", &moderator())
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        env.store
            .add_note(
                &NoteTarget::Collection(CollectionId::generate()),
                "x",
                &moderator()
            )
            .await,
        Err(StoreError::NotFound)
    ));
    let first = env
        .store
        .add_note(&target, "first\nnote", &moderator())
        .await
        .unwrap();
    let second = env
        .store
        .add_note(&target, "second", &admin())
        .await
        .unwrap();
    let about_user = env
        .store
        .add_note(&NoteTarget::User(user), "repeat offender", &moderator())
        .await
        .unwrap();
    assert_eq!(about_user.target, NoteTarget::User(user));
    let entry = last_audit(&env.store).await;
    assert_eq!(entry.action, "note.add");
    assert_eq!(entry.target_type, "note");
    assert_eq!(
        entry.details,
        json!({"target_type": "user", "target_id": user.0.hyphenated().to_string()})
    );
    let listed = env
        .store
        .list_notes(&target, &first_page(10))
        .await
        .unwrap();
    assert_eq!(
        listed.items.iter().map(|note| note.id).collect::<Vec<_>>(),
        [second.id, first.id]
    );
    env.store
        .delete_note(first.id, &moderator(), "duplicate")
        .await
        .unwrap();
    assert!(matches!(
        env.store.delete_note(first.id, &moderator(), "again").await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(last_audit(&env.store).await.action, "note.delete");
    assert_eq!(
        env.store
            .list_notes(&target, &first_page(10))
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let bodies: Vec<(String, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT body, body_sealed FROM mod_notes ORDER BY id")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(bodies.len(), 3);
    for (body, sealed) in &bodies {
        assert_eq!(body, "");
        let sealed = sealed.as_ref().unwrap();
        assert_eq!(&sealed[..4], b"DXS1");
        assert!(!sealed.windows(6).any(|w| w == b"second"));
    }
    let deleted_key: i64 =
        sqlx::query_scalar("SELECT count(*) FROM object_keys WHERE domain = 3 AND ref = $1")
            .bind(first.id.hyphenated().to_string())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(deleted_key, 0);
    let legacy: Uuid = sqlx::query_scalar(
        "INSERT INTO mod_notes (target_type, target_id, author_id, author_name, body) \
         VALUES ('paste', $1, gen_random_uuid(), 'mod_old', 'legacy note text') RETURNING id",
    )
    .bind(meta.id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let (done, _) = env.store.seal_legacy(None, 10).await.unwrap();
    assert_eq!(done.notes, 1);
    let reopened = env
        .store
        .list_notes(&target, &first_page(10))
        .await
        .unwrap();
    assert!(
        reopened
            .items
            .iter()
            .any(|note| note.id == legacy && note.body == "legacy note text")
    );
    let early = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(early.notes_deleted, 0);
    let late = env
        .store
        .run_retention(OffsetDateTime::now_utc() + Duration::days(31), 1)
        .await
        .unwrap();
    assert_eq!(late.notes_deleted, 1);
}

#[sqlx::test(migrations = false)]
async fn bulk_ids_reach_every_audit_row_of_a_bulk_apply(pool: PgPool) {
    let env = env(pool).await;
    let bulk = Uuid::now_v7();
    let actor = ModActor {
        bulk_id: Some(bulk),
        ..moderator()
    };
    let mut ids = Vec::new();
    for n in 0..3 {
        let meta = env
            .store
            .create_paste(&paste(&format!("bulk {n}")))
            .await
            .unwrap();
        env.store
            .moderate_paste(&meta.id, PasteModAction::Hide, &actor, "spam wave")
            .await
            .unwrap();
        ids.push(meta.id);
    }
    let rows: Vec<serde_json::Value> = env
        .store
        .list_audit(SeqPageRequest {
            before: None,
            limit: 50,
        })
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|entry| entry.action == "paste.hide")
        .map(|entry| entry.details)
        .collect();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|details| details["bulk_id"] == bulk.hyphenated().to_string())
    );
    env.store
        .moderate_paste(&ids[0], PasteModAction::Restore, &moderator(), "single")
        .await
        .unwrap();
    assert!(
        last_audit(&env.store)
            .await
            .details
            .get("bulk_id")
            .is_none()
    );
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn blocking_a_paste_adds_both_entries_in_one_transaction_and_retries_complete(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let content = "Leaked dump  \r\nline two\n";
    let meta = env
        .store
        .create_paste(&owned(paste(content), &alice))
        .await
        .unwrap();
    env.store
        .edit_paste(&PasteEdit {
            paste_id: meta.id.clone(),
            owner: alice.id,
            base_revision: 1,
            title: None,
            content: Some("replaced".to_owned()),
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
        })
        .await
        .unwrap();
    let older = env
        .store
        .create_paste(&owned(paste("replaced"), &owner("bob_02")))
        .await
        .unwrap();
    let normalized = normalized_content_hash("replaced");
    env.store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Normalized,
                hash: normalized,
                reason: "earlier half".to_owned(),
                source_paste: Some(older.id.clone()),
            },
            &admin(),
        )
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .block_paste_content(&meta.id, &moderator(), "doxing")
            .await,
        Err(StoreError::Invalid(_))
    ));
    let audits = audit_count(&env.pool).await;
    let [(exact, exact_existing), (norm, norm_existing)] = env
        .store
        .block_paste_content(&meta.id, &admin(), "doxing")
        .await
        .unwrap();
    assert_eq!((exact.kind, exact_existing), (HashKind::Exact, false));
    assert_eq!((norm.kind, norm_existing), (HashKind::Normalized, true));
    let ids = env.store.keys().core_ids().await.unwrap();
    assert_eq!(norm.hash.0, ids.block_normalized(&normalized.0));
    assert_eq!(
        exact.hash.0,
        ids.block_exact(&doxland_store::BlobHash::of(b"replaced").0)
    );
    assert_eq!(audit_count(&env.pool).await, audits + 1);
    let flags = env.store.flags_for_paste(&older.id).await.unwrap();
    assert_eq!(flags.len(), 1);
    assert_eq!(flags[0].detector, "core.blocklist");
    assert_eq!(env.store.flags_for_paste(&meta.id).await.unwrap().len(), 1);
    let again = env
        .store
        .block_paste_content(&meta.id, &admin(), "doxing")
        .await
        .unwrap();
    assert!(again[0].1 && again[1].1);
    assert_eq!(again[0].0.id, exact.id);
    assert_eq!(audit_count(&env.pool).await, audits + 1);
    assert!(matches!(
        env.store.create_paste(&paste("replaced")).await,
        Err(StoreError::BlockedContent)
    ));
    assert!(matches!(
        env.store
            .block_paste_content(&PasteId::generate(), &admin(), "x")
            .await,
        Err(StoreError::NotFound)
    ));
}
