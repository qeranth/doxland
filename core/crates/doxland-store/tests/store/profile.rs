use doxland_store::{
    BanSubject, BioState, CollectionId, FlagInsert, FlagStatus, FlagType, ForkRef, NewBan, NewBio,
    NewCollection, NewReport, NewScanFlag, NewVerdict, Owner, PasteEdit, PasteId, PasteModAction,
    PasteStatus, Purpose, Rank, ReportReason, ReportStatus, ReportTarget, Reporter, ScanFamily,
    Severity, StoreError, Tier, TierRule, TombstoneReason, UserId, VerdictOutcome, Visibility,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{
    Env, admin, elite, env, first_page, grant, moderator, owned, owner, paste, protect, unlisted,
};

fn bio(owner: &Owner, text: &str) -> NewBio {
    NewBio {
        owner: owner.clone(),
        content: text.to_owned(),
        creator_ip_hash: None,
    }
}

async fn clean(env: &Env, id: &PasteId) {
    let meta = env.store.get_paste(id).await.unwrap();
    env.store
        .record_verdict(&NewVerdict {
            paste_id: id.clone(),
            revision: meta.revision,
            blob_hash: meta.blob_hash.unwrap(),
            title_tag: env
                .store
                .keys()
                .core_ids()
                .await
                .unwrap()
                .title(id.as_str(), &meta.title),
            ruleset: "2026.11.3".to_owned(),
            outcome: VerdictOutcome::Clean,
            findings: 0,
            families: ScanFamily::ALL.to_vec(),
        })
        .await
        .unwrap();
}

async fn shown(env: &Env, user: UserId) -> Option<String> {
    env.store
        .profile(user, None, false)
        .await
        .unwrap()
        .bio
        .map(|bio| bio.text)
}

#[sqlx::test(migrations = false)]
async fn only_elite_accounts_keep_a_bio_and_saves_are_edits(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    for rank in [Rank::None, Rank::Rich] {
        grant(&env.store, alice.id, rank).await;
        assert!(matches!(
            env.store.set_bio(&bio(&alice, "hello there")).await,
            Err(StoreError::TierLimit {
                rule: TierRule::Bio,
                ..
            })
        ));
    }
    grant(&env.store, alice.id, Rank::Elite).await;
    let first = env
        .store
        .set_bio(&bio(&alice, "hello there"))
        .await
        .unwrap();
    assert_eq!(first.state, BioState::Pending);
    let meta = first.paste;
    assert_eq!(meta.purpose, Some(Purpose::Bio));
    assert_eq!(meta.visibility, Visibility::Unlisted);
    assert!(!meta.comments_enabled && meta.expires_at.is_none() && meta.title.is_empty());
    assert_eq!(meta.display, doxland_store::Display::Text);
    assert!(matches!(
        env.store.set_bio(&bio(&alice, "hello there")).await,
        Err(StoreError::Conflict("no_change"))
    ));
    let second = env
        .store
        .set_bio(&bio(&alice, "hello again"))
        .await
        .unwrap();
    assert_eq!(second.paste.id, meta.id);
    assert_eq!(second.paste.revision, 2);
    assert_eq!(
        second.paste.revision_changes,
        [doxland_store::RevisionChange::Content]
    );
    for bad in ["", " padded ", "a\rb", "a\u{0}b", &"x".repeat(501)] {
        assert!(matches!(
            env.store.set_bio(&bio(&alice, bad)).await,
            Err(StoreError::Invalid(_))
        ));
    }
    sqlx::query("UPDATE pastes SET revision = 100 WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let replaced = env
        .store
        .set_bio(&bio(&alice, "fresh start"))
        .await
        .unwrap();
    assert_ne!(replaced.paste.id, meta.id);
    assert_eq!(replaced.paste.revision, 1);
    let old = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(
        (old.status, old.tombstone_reason),
        (PasteStatus::Deleted, Some(TombstoneReason::Owner))
    );
    let mine = env
        .store
        .profile(alice.id, Some(alice.id), false)
        .await
        .unwrap();
    assert_eq!(mine.bio.unwrap().text, "fresh start");
    assert_eq!(mine.bio_state, BioState::Pending);
    let dropped = env.store.delete_bio(alice.id).await.unwrap();
    assert_eq!(dropped, replaced.paste.id);
    assert!(matches!(
        env.store.delete_bio(alice.id).await,
        Err(StoreError::NotFound)
    ));
    let none = env
        .store
        .profile(alice.id, Some(alice.id), false)
        .await
        .unwrap();
    assert!(none.bio.is_none());
    assert_eq!(none.bio_state, BioState::None);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_bios")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let again = env.store.set_bio(&bio(&alice, "back again")).await.unwrap();
    assert_ne!(again.paste.id, replaced.paste.id);
}

#[sqlx::test(migrations = false)]
async fn a_bio_shows_only_while_clean_unflagged_unreported_active_and_elite(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let stored = env
        .store
        .set_bio(&bio(&alice, "plain words"))
        .await
        .unwrap();
    let id = stored.paste.id.clone();
    assert_eq!(shown(&env, alice.id).await, None);
    let staff_view = env.store.profile(alice.id, None, true).await.unwrap();
    assert_eq!(staff_view.bio.unwrap().text, "plain words");
    clean(&env, &id).await;
    assert_eq!(shown(&env, alice.id).await.as_deref(), Some("plain words"));
    let flag = match env
        .store
        .add_scan_flag(&NewScanFlag {
            paste_id: id.clone(),
            blob_hash: stored.paste.blob_hash.unwrap(),
            flag_type: FlagType::PersonalData,
            severity: Severity::Medium,
            detector: "pii.email".to_owned(),
            summary: "email".to_owned(),
            evidence: json!([{"count": 1, "sample": "a***@example.com"}]),
        })
        .await
        .unwrap()
    {
        FlagInsert::Created(flag) => flag,
        FlagInsert::Duplicate(_) => panic!("duplicate"),
    };
    assert_eq!(shown(&env, alice.id).await, None);
    assert_eq!(
        env.store
            .profile(alice.id, Some(alice.id), false)
            .await
            .unwrap()
            .bio_state,
        BioState::Held
    );
    env.store
        .resolve_scan_flag(flag.id, FlagStatus::Dismissed, "fine", &moderator())
        .await
        .unwrap();
    assert!(shown(&env, alice.id).await.is_some());
    let mut held = Vec::new();
    for reason in [ReportReason::Spam, ReportReason::Illegal] {
        held.push(
            env.store
                .create_report(&NewReport {
                    target: ReportTarget::Paste(id.clone()),
                    reason,
                    details: String::new(),
                    reporter: Reporter::User(UserId(Uuid::now_v7())),
                    review_token: None,
                })
                .await
                .unwrap(),
        );
        let visible = shown(&env, alice.id).await.is_some();
        assert_eq!(visible, reason == ReportReason::Spam, "{reason}");
    }
    env.store
        .resolve_report(held[1].id, ReportStatus::Dismissed, "", &moderator())
        .await
        .unwrap();
    assert!(shown(&env, alice.id).await.is_some());
    grant(&env.store, alice.id, Rank::Rich).await;
    assert_eq!(shown(&env, alice.id).await, None);
    grant(&env.store, alice.id, Rank::Elite).await;
    assert!(shown(&env, alice.id).await.is_some());
    let ban = env
        .store
        .add_ban(
            &NewBan {
                subject: BanSubject::User(alice.id),
                reason: "abuse".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(shown(&env, alice.id).await, None);
    env.store.lift_ban(ban.id, &admin(), "ok").await.unwrap();
    env.store
        .moderate_paste(&id, PasteModAction::Hide, &moderator(), "check")
        .await
        .unwrap();
    assert_eq!(shown(&env, alice.id).await, None);
    let owner_view = env
        .store
        .profile(alice.id, Some(alice.id), false)
        .await
        .unwrap();
    assert_eq!(owner_view.bio_state, BioState::Hidden);
    assert!(owner_view.bio.is_some());
    assert!(matches!(
        env.store.set_bio(&bio(&alice, "edit while hidden")).await,
        Err(StoreError::Conflict("not_editable"))
    ));
    env.store
        .moderate_paste(&id, PasteModAction::Remove, &moderator(), "removed")
        .await
        .unwrap();
    let owner_view = env
        .store
        .profile(alice.id, Some(alice.id), false)
        .await
        .unwrap();
    assert!(owner_view.bio.is_none());
    assert_eq!(owner_view.bio_state, BioState::Hidden);
    assert!(
        env.store
            .profile(alice.id, None, true)
            .await
            .unwrap()
            .bio
            .is_some()
    );
    env.store.delete_bio(alice.id).await.unwrap();
    assert_eq!(
        env.store.get_paste(&id).await.unwrap().status,
        PasteStatus::Removed
    );
    let fresh = env.store.set_bio(&bio(&alice, "new bio")).await.unwrap();
    assert_ne!(fresh.paste.id, id);
}

#[sqlx::test(migrations = false)]
async fn bio_pastes_are_kept_out_of_lists_edits_forks_collections_and_bookmarks(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let stored = env.store.set_bio(&bio(&alice, "about me")).await.unwrap();
    let id = stored.paste.id;
    let own = env
        .store
        .user_pastes(alice.id, true, &first_page(50))
        .await
        .unwrap();
    assert!(own.items.iter().all(|meta| meta.id != id));
    let mut edit = PasteEdit {
        paste_id: id.clone(),
        owner: alice.id,
        base_revision: 1,
        title: Some("now titled".to_owned()),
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
    };
    assert!(matches!(
        env.store.edit_paste(&edit).await,
        Err(StoreError::Conflict("not_editable"))
    ));
    edit.title = None;
    edit.visibility = Some(Visibility::Public);
    assert!(matches!(
        env.store.edit_paste(&edit).await,
        Err(StoreError::Conflict("not_editable"))
    ));
    let mut fork = unlisted(owned(paste("forked bio"), &alice));
    fork.forked_from = Some(ForkRef {
        paste_id: id.clone(),
        revision: 1,
    });
    assert!(matches!(
        env.store.create_paste(&fork).await,
        Err(StoreError::Conflict("not_forkable"))
    ));
    let collection = env
        .store
        .create_collection(&NewCollection {
            id: CollectionId::generate(),
            owner_id: alice.id,
            owner_name: alice.name.clone(),
            title: "mine".to_owned(),
            description: String::new(),
            visibility: Visibility::Public,
        })
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .add_collection_item(&collection.id, alice.id, &id, "")
            .await,
        Err(StoreError::Conflict("not_collectable"))
    ));
    assert!(matches!(
        env.store.add_bookmark(owner("bob_02").id, &id).await,
        Err(StoreError::NotFound)
    ));
    let purpose: Option<String> = sqlx::query_scalar("SELECT purpose FROM pastes WHERE id = $1")
        .bind(id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(purpose.as_deref(), Some("bio"));
    assert!(
        sqlx::query("UPDATE pastes SET visibility = 'public' WHERE id = $1")
            .bind(id.as_str())
            .execute(&env.pool)
            .await
            .is_err()
    );
    let report = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Paste(id.clone()),
            reason: ReportReason::PersonalData,
            details: String::new(),
            reporter: Reporter::User(UserId(Uuid::now_v7())),
            review_token: None,
        })
        .await;
    assert!(report.is_ok());
}

#[sqlx::test(migrations = false)]
async fn pins_take_up_to_five_own_listable_pastes_for_elite_accounts(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut mine = Vec::new();
    for n in 0..6 {
        mine.push(
            env.store
                .create_paste(&owned(paste(&format!("pin {n}")), &alice))
                .await
                .unwrap()
                .id,
        );
    }
    assert!(matches!(
        env.store.set_pins(alice.id, &mine[..2]).await,
        Err(StoreError::TierLimit {
            rule: TierRule::Pins,
            tier: Tier::User
        })
    ));
    grant(&env.store, alice.id, Rank::Elite).await;
    let order = [mine[3].clone(), mine[0].clone(), mine[4].clone()];
    let pinned = env.store.set_pins(alice.id, &order).await.unwrap();
    assert_eq!(
        pinned
            .iter()
            .map(|meta| meta.id.clone())
            .collect::<Vec<_>>(),
        order
    );
    let profile = env.store.profile(alice.id, None, false).await.unwrap();
    assert_eq!(
        profile
            .pins
            .iter()
            .map(|meta| meta.id.clone())
            .collect::<Vec<_>>(),
        order
    );
    assert!(matches!(
        env.store.set_pins(alice.id, &mine).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store
            .set_pins(alice.id, &[mine[0].clone(), mine[0].clone()])
            .await,
        Err(StoreError::Invalid(_))
    ));
    let bob = owner("bob_02");
    let theirs = env
        .store
        .create_paste(&owned(paste("not mine"), &bob))
        .await
        .unwrap();
    let unlisted = unlisted(owned(paste("unlisted"), &alice));
    let unlisted = env.store.create_paste(&unlisted).await.unwrap();
    let mut locked = protect(owned(paste("locked"), &alice));
    locked.visibility = Visibility::Private;
    let locked = env.store.create_paste(&locked).await.unwrap();
    let mut burn = owned(paste("burn"), &alice);
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = crate::common::unlisted(burn);
    let burn = env.store.create_paste(&burn).await.unwrap();
    let bio = env.store.set_bio(&bio(&alice, "bio")).await.unwrap();
    let missing = PasteId::parse("Missing00001").unwrap();
    for bad in [
        theirs.id,
        unlisted.id,
        locked.id,
        burn.id,
        bio.paste.id,
        missing,
    ] {
        assert!(matches!(
            env.store
                .set_pins(alice.id, &[mine[1].clone(), bad.clone()])
                .await,
            Err(StoreError::Conflict("not_pinnable"))
        ));
    }
    let profile = env.store.profile(alice.id, None, false).await.unwrap();
    assert_eq!(profile.pins.len(), 3);
    env.store
        .delete_paste(&mine[0], TombstoneReason::Owner)
        .await
        .unwrap();
    let profile = env.store.profile(alice.id, None, false).await.unwrap();
    assert_eq!(
        profile
            .pins
            .iter()
            .map(|meta| meta.id.clone())
            .collect::<Vec<_>>(),
        [mine[3].clone(), mine[4].clone()]
    );
    grant(&env.store, alice.id, Rank::Rich).await;
    assert!(
        env.store
            .profile(alice.id, None, false)
            .await
            .unwrap()
            .pins
            .is_empty()
    );
    grant(&env.store, alice.id, Rank::Elite).await;
    assert_eq!(
        env.store
            .profile(alice.id, None, false)
            .await
            .unwrap()
            .pins
            .len(),
        2
    );
    assert!(env.store.set_pins(alice.id, &[]).await.unwrap().is_empty());
    assert!(
        env.store
            .profile(alice.id, None, false)
            .await
            .unwrap()
            .pins
            .is_empty()
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_pins")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}
