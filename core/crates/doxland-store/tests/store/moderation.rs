use doxland_store::{
    PasteModAction, PasteStatus, Role, SeqPageRequest, StoreError, TombstoneReason,
};
use sqlx::PgPool;

use crate::common::{
    actor, admin, audit_count, env, moderator, outbox_types, paste, refcount, unlisted,
};

#[sqlx::test(migrations = false)]
async fn transitions_follow_the_moderation_rules(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("moderate me")).await.unwrap();
    let staff = moderator();
    let hidden = env
        .store
        .moderate_paste(&meta.id, PasteModAction::Hide, &staff, "  needs review  ")
        .await
        .unwrap();
    assert_eq!(hidden.status, PasteStatus::Hidden);
    assert!(hidden.status_changed_at.is_some());
    assert!(matches!(
        env.store
            .moderate_paste(&meta.id, PasteModAction::Hide, &staff, "again")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    let removed = env
        .store
        .moderate_paste(&meta.id, PasteModAction::Remove, &staff, "confirmed")
        .await
        .unwrap();
    assert_eq!(removed.status, PasteStatus::Removed);
    let restored = env
        .store
        .moderate_paste(&meta.id, PasteModAction::Restore, &staff, "appeal")
        .await
        .unwrap();
    assert_eq!(restored.status, PasteStatus::Active);
    assert!(matches!(
        env.store
            .moderate_paste(&meta.id, PasteModAction::Restore, &staff, "noop")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert!(matches!(
        env.store
            .moderate_paste(
                &meta.id,
                PasteModAction::Purge,
                &staff,
                "moderators cannot purge"
            )
            .await,
        Err(StoreError::Invalid(_))
    ));
    for bad_reason in ["", "   ", &"r".repeat(501)] {
        assert!(matches!(
            env.store
                .moderate_paste(&meta.id, PasteModAction::Hide, &staff, bad_reason)
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    let purged = env
        .store
        .moderate_paste(&meta.id, PasteModAction::Purge, &admin(), "illegal")
        .await
        .unwrap();
    assert_eq!(purged.status, PasteStatus::Deleted);
    assert_eq!(purged.tombstone_reason, Some(TombstoneReason::Purged));
    assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(0));
    assert!(matches!(
        env.store
            .moderate_paste(&meta.id, PasteModAction::Purge, &admin(), "twice")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert_eq!(
        outbox_types(&env.pool, &meta.id).await,
        vec![
            "paste.created",
            "paste.updated",
            "paste.updated",
            "paste.updated",
            "paste.deleted"
        ]
    );
    let audit = env
        .store
        .list_audit(SeqPageRequest {
            before: None,
            limit: 100,
        })
        .await
        .unwrap();
    let actions: Vec<&str> = audit.items.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        vec!["paste.purge", "paste.restore", "paste.remove", "paste.hide"]
    );
    assert_eq!(audit.items[3].reason, "needs review");
    assert_eq!(audit.items[3].details["from"], "active");
    assert_eq!(audit.items[3].details["to"], "hidden");
    assert_eq!(audit.items[3].actor_role, Role::Moderator);
    let verification = env.store.verify_audit_chain().await.unwrap();
    assert!(verification.ok);
    assert_eq!(verification.checked, 4);
    let user = actor("plain_user", Role::User);
    assert!(matches!(
        env.store
            .moderate_paste(&meta.id, PasteModAction::Hide, &user, "no")
            .await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store
            .moderate_paste(
                &doxland_store::PasteId::generate(),
                PasteModAction::Hide,
                &staff,
                "x"
            )
            .await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn audit_chain_detects_tampering(pool: PgPool) {
    let env = env(pool).await;
    for n in 0..5 {
        let meta = env
            .store
            .create_paste(&paste(&format!("p{n}")))
            .await
            .unwrap();
        env.store
            .moderate_paste(&meta.id, PasteModAction::Hide, &admin(), "batch")
            .await
            .unwrap();
    }
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
    let third: i64 = sqlx::query_scalar("SELECT seq FROM mod_audit ORDER BY seq OFFSET 2 LIMIT 1")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    let mut conn = env.pool.acquire().await.unwrap();
    sqlx::query("ALTER TABLE mod_audit DISABLE TRIGGER mod_audit_no_update")
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE mod_audit SET reason_sealed = overlay(reason_sealed PLACING \
         decode(lpad(to_hex(get_byte(reason_sealed, 60) # 1), 2, '0'), 'hex') FROM 61 FOR 1) \
         WHERE seq = $1",
    )
    .bind(third)
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE mod_audit ENABLE TRIGGER mod_audit_no_update")
        .execute(&mut *conn)
        .await
        .unwrap();
    drop(conn);
    let verification = env.store.verify_audit_chain().await.unwrap();
    assert!(!verification.ok);
    assert_eq!(verification.first_bad_seq, Some(third));
    assert_eq!(verification.checked, 3);
}

#[sqlx::test(migrations = false)]
async fn audit_pages_newest_first(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("pager")).await.unwrap();
    for _ in 0..3 {
        env.store
            .moderate_paste(&meta.id, PasteModAction::Hide, &admin(), "h")
            .await
            .unwrap();
        env.store
            .moderate_paste(&meta.id, PasteModAction::Restore, &admin(), "r")
            .await
            .unwrap();
    }
    let first = env
        .store
        .list_audit(SeqPageRequest {
            before: None,
            limit: 4,
        })
        .await
        .unwrap();
    assert_eq!(first.items.len(), 4);
    let second = env
        .store
        .list_audit(SeqPageRequest {
            before: first.next_before,
            limit: 4,
        })
        .await
        .unwrap();
    assert_eq!(second.items.len(), 2);
    assert!(second.next_before.is_none());
    let seqs: Vec<i64> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|e| e.seq)
        .collect();
    assert!(seqs.windows(2).all(|w| w[0] > w[1]));
    assert_eq!(first.items[0].at.nanosecond() % 1000, 0);
    assert_eq!(first.items[1].hash, first.items[0].prev_hash);
}

#[sqlx::test(migrations = false)]
async fn pins_are_limited_and_listed_newest_first(pool: PgPool) {
    let env = env(pool).await;
    let staff = moderator();
    let unlisted = unlisted(paste("unlisted"));
    let unlisted = env.store.create_paste(&unlisted).await.unwrap();
    assert!(matches!(
        env.store.pin_paste(&unlisted.id, &staff).await,
        Err(StoreError::Conflict("not_pinnable"))
    ));
    let mut ids = Vec::new();
    for n in 0..10 {
        let meta = env
            .store
            .create_paste(&paste(&format!("pin {n}")))
            .await
            .unwrap();
        env.store.pin_paste(&meta.id, &staff).await.unwrap();
        ids.push(meta.id);
    }
    let audit_before = audit_count(&env.pool).await;
    env.store.pin_paste(&ids[0], &staff).await.unwrap();
    assert_eq!(audit_count(&env.pool).await, audit_before);
    let extra = env
        .store
        .create_paste(&paste("one too many"))
        .await
        .unwrap();
    assert!(matches!(
        env.store.pin_paste(&extra.id, &staff).await,
        Err(StoreError::LimitExceeded("pins"))
    ));
    let pinned: Vec<_> = env
        .store
        .pinned()
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    let mut expected = ids.clone();
    expected.reverse();
    assert_eq!(pinned, expected);
    assert!(env.store.get_paste(&ids[3]).await.unwrap().pinned);
    env.store
        .moderate_paste(&ids[3], PasteModAction::Hide, &staff, "x")
        .await
        .unwrap();
    assert_eq!(env.store.pinned().await.unwrap().len(), 9);
    env.store.unpin_paste(&ids[3], &staff).await.unwrap();
    env.store.unpin_paste(&ids[3], &staff).await.unwrap();
    env.store.pin_paste(&extra.id, &staff).await.unwrap();
    assert_eq!(env.store.pinned().await.unwrap()[0].id, extra.id);
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM mod_audit ORDER BY seq DESC LIMIT 3")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(actions, ["paste.pin", "paste.unpin", "paste.hide"]);
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn concurrent_pins_never_exceed_the_limit(pool: PgPool) {
    let env = env(pool).await;
    let mut tasks = Vec::new();
    for n in 0..14 {
        let meta = env
            .store
            .create_paste(&paste(&format!("race {n}")))
            .await
            .unwrap();
        let store = env.store.clone();
        tasks.push(tokio::spawn(async move {
            store.pin_paste(&meta.id, &moderator()).await
        }));
    }
    let mut ok = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(()) => ok += 1,
            Err(StoreError::LimitExceeded("pins")) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(ok, 10);
    let pins: i64 = sqlx::query_scalar("SELECT count(*) FROM pins")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(pins, 10);
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn concurrent_audit_appends_keep_the_chain_intact(pool: PgPool) {
    let env = env(pool).await;
    let mut tasks = Vec::new();
    for n in 0..20 {
        let meta = env
            .store
            .create_paste(&paste(&format!("chain {n}")))
            .await
            .unwrap();
        let store = env.store.clone();
        tasks.push(tokio::spawn(async move {
            store
                .moderate_paste(&meta.id, PasteModAction::Hide, &admin(), "parallel")
                .await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let verification = env.store.verify_audit_chain().await.unwrap();
    assert!(verification.ok);
    assert_eq!(verification.checked, 20);
}

#[sqlx::test(migrations = false)]
async fn audit_texts_are_sealed_under_the_month_key(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&paste("sealed audit"))
        .await
        .unwrap();
    env.store
        .moderate_paste(
            &meta.id,
            PasteModAction::Hide,
            &admin(),
            "contains a phone number",
        )
        .await
        .unwrap();
    let (reason, details, reason_sealed, details_sealed): (
        String,
        serde_json::Value,
        Vec<u8>,
        Vec<u8>,
    ) = sqlx::query_as(
        "SELECT reason, details, reason_sealed, details_sealed FROM mod_audit \
             ORDER BY seq DESC LIMIT 1",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(reason, "");
    assert_eq!(details, serde_json::json!({}));
    assert_eq!(&reason_sealed[..4], b"DXS1");
    assert_eq!(&details_sealed[..4], b"DXS1");
    let month: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM object_keys WHERE domain = 8 AND ref = to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM')",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(month, 1);
    let page = env
        .store
        .list_audit(SeqPageRequest {
            before: None,
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(page.items[0].reason, "contains a phone number");
    assert_eq!(page.items[0].details["to"], "hidden");
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}
