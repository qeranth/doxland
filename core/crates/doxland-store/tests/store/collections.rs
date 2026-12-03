use std::collections::BTreeSet;

use doxland_store::{
    CollectionId, CollectionModAction, CollectionStatus, CollectionUpdate, IpHash, ItemView,
    NewCollection, NewPaste, NewReport, Owner, PageRequest, PasteId, PasteModAction, Rank,
    ReportReason, ReportTarget, Reporter, StoreError, Tier, TierRule, TombstoneReason, UserId,
    Visibility,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{
    admin, elite, env, first_page, grant, moderator, owned, owner, paste, protect, unlisted,
};

fn collection(owner: &Owner, visibility: Visibility) -> NewCollection {
    NewCollection {
        id: CollectionId::generate(),
        owner_id: owner.id,
        owner_name: owner.name.clone(),
        title: "my links".to_owned(),
        description: "  notes\nabout things  ".to_owned(),
        visibility,
    }
}

async fn bulk_pastes(pool: &PgPool, owner: &Owner, count: i64) -> Vec<PasteId> {
    let ids: Vec<String> = sqlx::query_scalar(
        "WITH b AS (INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
         VALUES (sha256(convert_to('bulk' || $1::text, 'UTF8')), 4, 4, 'inline', '\\x00000000', $2::int4) \
         ON CONFLICT (hash) DO UPDATE SET refcount = blobs.refcount + $2::int4 RETURNING hash) \
         INSERT INTO pastes (id, owner_id, owner_name, title, visibility, blob_hash, size_bytes, line_count) \
         SELECT 'B' || lpad(g.n::text, 7, '0') || substr(md5($1::text), 1, 4), $1, $3, 'bulk ' || g.n, \
         'public', b.hash, 4, 1 FROM generate_series(1, $2::int4) AS g(n), b RETURNING id",
    )
    .bind(owner.id.0)
    .bind(i32::try_from(count).unwrap())
    .bind(owner.name.as_str())
    .fetch_all(pool)
    .await
    .unwrap();
    ids.iter().map(|id| PasteId::parse(id).unwrap()).collect()
}

#[sqlx::test(migrations = false)]
async fn collections_are_created_updated_and_capped(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let created = env
        .store
        .create_collection(&collection(&alice, Visibility::Public))
        .await
        .unwrap();
    assert_eq!(created.description, "notes\nabout things");
    assert_eq!(
        (created.items, created.status),
        (0, CollectionStatus::Active)
    );
    for bad in ["", " padded ", "a\u{202E}b", &"t".repeat(121)] {
        let mut new = collection(&alice, Visibility::Public);
        new.title = bad.to_owned();
        assert!(matches!(
            env.store.create_collection(&new).await,
            Err(StoreError::Invalid(_))
        ));
    }
    let mut long = collection(&alice, Visibility::Public);
    long.description = "d".repeat(1001);
    assert!(matches!(
        env.store.create_collection(&long).await,
        Err(StoreError::Invalid(_))
    ));
    let mut dup = collection(&alice, Visibility::Public);
    dup.id = created.id.clone();
    assert!(matches!(
        env.store.create_collection(&dup).await,
        Err(StoreError::Conflict("id"))
    ));
    let update = CollectionUpdate {
        title: "renamed".to_owned(),
        description: String::new(),
        visibility: Visibility::Unlisted,
    };
    let updated = env
        .store
        .update_collection(&created.id, alice.id, &update)
        .await
        .unwrap();
    assert_eq!(updated.visibility, Visibility::Unlisted);
    assert!(updated.updated_at >= created.updated_at);
    assert!(matches!(
        env.store
            .update_collection(&created.id, owner("bob_02").id, &update)
            .await,
        Err(StoreError::NotFound)
    ));
    let mut tasks = Vec::new();
    for _ in 0..110 {
        let store = env.store.clone();
        let new = collection(&alice, Visibility::Private);
        tasks.push(tokio::spawn(
            async move { store.create_collection(&new).await },
        ));
    }
    let mut made = 0;
    let mut refused = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => made += 1,
            Err(StoreError::LimitExceeded("collections")) => refused += 1,
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((made, refused), (99, 11));
    assert!(matches!(
        env.store
            .delete_collection(&created.id, owner("bob_02").id)
            .await,
        Err(StoreError::NotFound)
    ));
    env.store
        .delete_collection(&created.id, alice.id)
        .await
        .unwrap();
    assert!(matches!(
        env.store.get_collection(&created.id).await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn others_see_only_listable_items_and_unlisted_owner_pastes_in_unlisted_collections(
    pool: PgPool,
) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let make = |visibility: Visibility, who: &Owner| {
        let new = owned(paste(&format!("{visibility:?} {}", who.name.as_str())), who);
        if visibility == Visibility::Public {
            return new;
        }
        NewPaste {
            visibility,
            ..protect(new)
        }
    };
    let own_public = env
        .store
        .create_paste(&make(Visibility::Public, &alice))
        .await
        .unwrap();
    let own_unlisted = env
        .store
        .create_paste(&make(Visibility::Unlisted, &alice))
        .await
        .unwrap();
    let own_private = env
        .store
        .create_paste(&make(Visibility::Private, &alice))
        .await
        .unwrap();
    let other_public = env
        .store
        .create_paste(&make(Visibility::Public, &bob))
        .await
        .unwrap();
    let other_unlisted = env
        .store
        .create_paste(&make(Visibility::Unlisted, &bob))
        .await
        .unwrap();
    let other_private = env
        .store
        .create_paste(&make(Visibility::Private, &bob))
        .await
        .unwrap();
    let mut limited = make(Visibility::Public, &bob);
    limited.max_views = Some(2);
    limited.comments_enabled = false;
    limited.searchable = false;
    let limited = unlisted(limited);
    let limited = env.store.create_paste(&limited).await.unwrap();
    for visibility in [
        Visibility::Public,
        Visibility::Unlisted,
        Visibility::Private,
    ] {
        let box_ = env
            .store
            .create_collection(&collection(&alice, visibility))
            .await
            .unwrap();
        for id in [
            &own_public.id,
            &own_unlisted.id,
            &own_private.id,
            &other_public.id,
        ] {
            env.store
                .add_collection_item(&box_.id, alice.id, id, "")
                .await
                .unwrap();
        }
        assert!(matches!(
            env.store
                .add_collection_item(&box_.id, alice.id, &other_unlisted.id, "")
                .await,
            Err(StoreError::Conflict("not_collectable"))
        ));
        assert!(matches!(
            env.store
                .add_collection_item(&box_.id, alice.id, &other_private.id, "")
                .await,
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            env.store
                .add_collection_item(&box_.id, alice.id, &limited.id, "")
                .await,
            Err(StoreError::Conflict("not_collectable"))
        ));
        assert!(matches!(
            env.store
                .add_collection_item(&box_.id, alice.id, &own_public.id, "")
                .await,
            Err(StoreError::Conflict("duplicate"))
        ));
        assert!(matches!(
            env.store
                .add_collection_item(&box_.id, bob.id, &other_public.id, "")
                .await,
            Err(StoreError::NotFound)
        ));
        let manage = env
            .store
            .collection_page(&box_.id, ItemView::Manage, 1)
            .await
            .unwrap();
        assert_eq!((manage.collection.items, manage.entries.len()), (4, 4));
        let shown = env
            .store
            .collection_page(&box_.id, ItemView::Public, 1)
            .await;
        match visibility {
            Visibility::Private | Visibility::Crew => {
                assert!(matches!(shown, Err(StoreError::NotFound)));
            }
            Visibility::Public => {
                let page = shown.unwrap();
                let ids: BTreeSet<PasteId> = page
                    .entries
                    .into_iter()
                    .map(|entry| entry.paste.id)
                    .collect();
                assert_eq!(
                    ids,
                    BTreeSet::from([own_public.id.clone(), other_public.id.clone()])
                );
                assert_eq!(page.collection.items, 2);
            }
            Visibility::Unlisted => {
                let page = shown.unwrap();
                let ids: BTreeSet<PasteId> = page
                    .entries
                    .into_iter()
                    .map(|entry| entry.paste.id)
                    .collect();
                assert_eq!(
                    ids,
                    BTreeSet::from([
                        own_public.id.clone(),
                        own_unlisted.id.clone(),
                        other_public.id.clone()
                    ])
                );
            }
        }
    }
    env.store
        .moderate_paste(&other_public.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    let listed = env
        .store
        .user_collections(alice.id, false, None, &first_page(10))
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].0.items, 1);
    assert_eq!(listed.items[0].1, None);
    let all = env
        .store
        .user_collections(alice.id, true, Some(&own_private.id), &first_page(10))
        .await
        .unwrap();
    assert_eq!(all.items.len(), 3);
    assert!(
        all.items
            .iter()
            .all(|(c, contains)| c.items == 4 && *contains == Some(true))
    );
    env.store
        .delete_paste(&own_public.id, TombstoneReason::Owner)
        .await
        .unwrap();
    let after = env
        .store
        .user_collections(alice.id, true, Some(&own_public.id), &first_page(10))
        .await
        .unwrap();
    assert!(
        after
            .items
            .iter()
            .all(|(c, contains)| c.items == 3 && *contains == Some(false))
    );
}

#[sqlx::test(migrations = false)]
async fn items_are_capped_ordered_and_renumbered(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let box_ = env
        .store
        .create_collection(&collection(&alice, Visibility::Public))
        .await
        .unwrap();
    let ids = bulk_pastes(&env.pool, &alice, 501).await;
    sqlx::query(
        "INSERT INTO collection_items (collection_id, paste_id, position) \
         SELECT $1, id, row_number() OVER (ORDER BY id)::int4 FROM unnest($2::text[]) AS id",
    )
    .bind(box_.id.as_str())
    .bind(ids[..499].iter().map(PasteId::as_str).collect::<Vec<_>>())
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM collection_items WHERE collection_id = $1 AND position = 10")
        .bind(box_.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE collection_items SET position = 500 WHERE collection_id = $1 AND position = 499",
    )
    .bind(box_.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    let renumbered = env
        .store
        .add_collection_item(&box_.id, alice.id, &ids[499], "  one line note  ")
        .await
        .unwrap();
    assert_eq!(
        (renumbered.position, renumbered.note.as_str()),
        (499, "one line note")
    );
    let positions: Vec<i32> = sqlx::query_scalar(
        "SELECT position FROM collection_items WHERE collection_id = $1 ORDER BY position",
    )
    .bind(box_.id.as_str())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(positions, (1..=499).collect::<Vec<i32>>());
    let last = env
        .store
        .add_collection_item(&box_.id, alice.id, &ids[9], "")
        .await
        .unwrap();
    assert_eq!(last.position, 500);
    assert!(matches!(
        env.store
            .add_collection_item(&box_.id, alice.id, &ids[500], "")
            .await,
        Err(StoreError::LimitExceeded("collection_items"))
    ));
    assert!(matches!(
        env.store
            .add_collection_item(&box_.id, alice.id, &ids[500], "two\nlines")
            .await,
        Err(StoreError::Invalid(_))
    ));
    let mut tasks = Vec::new();
    for n in 0..20usize {
        let store = env.store.clone();
        let id = box_.id.clone();
        let paste_id = ids[n * 7].clone();
        let to = i32::try_from(1 + (n * 37) % 500).unwrap();
        tasks.push(tokio::spawn(async move {
            store
                .move_collection_item(&id, alice.id, &paste_id, to)
                .await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let positions: Vec<i32> = sqlx::query_scalar(
        "SELECT position FROM collection_items WHERE collection_id = $1 ORDER BY position",
    )
    .bind(box_.id.as_str())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(positions, (1..=500).collect::<Vec<i32>>());
    env.store
        .move_collection_item(&box_.id, alice.id, &ids[42], 1)
        .await
        .unwrap();
    let page = env
        .store
        .collection_page(&box_.id, ItemView::Public, 1)
        .await
        .unwrap();
    assert_eq!(page.entries[0].paste.id, ids[42]);
    assert_eq!((page.pages, page.entries.len()), (10, 50));
    let tenth = env
        .store
        .collection_page(&box_.id, ItemView::Public, 10)
        .await
        .unwrap();
    assert_eq!(tenth.entries.len(), 50);
    for bad in [0, 11] {
        assert!(matches!(
            env.store
                .collection_page(&box_.id, ItemView::Public, bad)
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    for bad in [0, 501] {
        assert!(matches!(
            env.store
                .move_collection_item(&box_.id, alice.id, &ids[42], bad)
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    env.store
        .remove_collection_item(&box_.id, alice.id, &ids[42])
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .remove_collection_item(&box_.id, alice.id, &ids[42])
            .await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(env.store.get_collection(&box_.id).await.unwrap().items, 499);
}

#[sqlx::test(migrations = false)]
async fn staff_hide_restore_and_remove_collections_with_an_audit_row(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let box_ = env
        .store
        .create_collection(&collection(&alice, Visibility::Public))
        .await
        .unwrap();
    let report = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Collection(box_.id.clone()),
            reason: ReportReason::PersonalData,
            details: "gathers posts about one person".to_owned(),
            reporter: Reporter::User(UserId(Uuid::now_v7())),
            review_token: None,
        })
        .await
        .unwrap();
    assert_eq!(report.collection_id, Some(box_.id.clone()));
    assert_eq!(report.paste_id, None);
    assert_eq!(report.target, ReportTarget::Collection(box_.id.clone()));
    let anonymous = |ip: u8| NewReport {
        target: ReportTarget::Collection(box_.id.clone()),
        reason: ReportReason::Spam,
        details: String::new(),
        reporter: Reporter::Anonymous(IpHash([ip; 16])),
        review_token: None,
    };
    env.store.create_report(&anonymous(1)).await.unwrap();
    assert!(matches!(
        env.store.create_report(&anonymous(1)).await,
        Err(StoreError::Conflict("duplicate_report"))
    ));
    assert!(matches!(
        env.store
            .create_report(&NewReport {
                target: ReportTarget::Collection(CollectionId::generate()),
                ..anonymous(2)
            })
            .await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(
        env.store
            .reports_for_collection(&box_.id)
            .await
            .unwrap()
            .len(),
        2
    );
    let hidden = env
        .store
        .moderate_collection(&box_.id, CollectionModAction::Hide, &moderator(), "review")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hidden.status, CollectionStatus::Hidden);
    assert!(hidden.status_changed_at.is_some());
    assert!(matches!(
        env.store
            .collection_page(&box_.id, ItemView::Public, 1)
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(
        env.store
            .collection_page(&box_.id, ItemView::Manage, 1)
            .await
            .is_ok()
    );
    assert!(matches!(
        env.store
            .moderate_collection(&box_.id, CollectionModAction::Hide, &moderator(), "again")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    assert_eq!(env.store.mod_stats().await.unwrap().hidden_collections, 1);
    let staff = env
        .store
        .mod_collections(Some(CollectionStatus::Hidden), &first_page(10))
        .await
        .unwrap();
    assert_eq!(staff.items.len(), 1);
    let restored = env
        .store
        .moderate_collection(&box_.id, CollectionModAction::Restore, &moderator(), "fine")
        .await
        .unwrap()
        .unwrap();
    assert!(restored.status_changed_at.is_none());
    assert!(
        env.store
            .mod_collections(Some(CollectionStatus::Hidden), &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let user = crate::common::actor("plain_user", doxland_store::Role::User);
    assert!(matches!(
        env.store
            .moderate_collection(&box_.id, CollectionModAction::Remove, &user, "no")
            .await,
        Err(StoreError::Invalid(_))
    ));
    assert!(
        env.store
            .moderate_collection(&box_.id, CollectionModAction::Remove, &admin(), "doxing")
            .await
            .unwrap()
            .is_none()
    );
    let audit = env
        .store
        .list_audit(doxland_store::SeqPageRequest {
            before: None,
            limit: 3,
        })
        .await
        .unwrap();
    let actions: Vec<&str> = audit
        .items
        .iter()
        .map(|entry| entry.action.as_str())
        .collect();
    assert_eq!(
        actions,
        ["collection.remove", "collection.restore", "collection.hide"]
    );
    assert!(audit.items[0].details.get("title").is_none());
    assert_eq!(audit.items[0].target_type, "collection");
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
    assert!(matches!(
        env.store.get_collection(&box_.id).await,
        Err(StoreError::NotFound)
    ));
    let listing = env
        .store
        .mod_collections(
            None,
            &PageRequest {
                after: None,
                limit: 5,
            },
        )
        .await
        .unwrap();
    assert!(listing.items.is_empty());
}

#[sqlx::test(migrations = false)]
async fn collection_and_item_caps_follow_the_rank_and_never_shrink_what_exists(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut made = Vec::new();
    for _ in 0..20 {
        made.push(
            env.store
                .create_collection(&collection(&alice, Visibility::Public))
                .await
                .unwrap(),
        );
    }
    assert!(matches!(
        env.store
            .create_collection(&collection(&alice, Visibility::Public))
            .await,
        Err(StoreError::TierLimit {
            rule: TierRule::Collections,
            tier: Tier::User
        })
    ));
    grant(&env.store, alice.id, Rank::Rich).await;
    for _ in 20..50 {
        env.store
            .create_collection(&collection(&alice, Visibility::Public))
            .await
            .unwrap();
    }
    assert!(matches!(
        env.store
            .create_collection(&collection(&alice, Visibility::Public))
            .await,
        Err(StoreError::TierLimit {
            rule: TierRule::Collections,
            tier: Tier::Rich
        })
    ));
    let target = &made[0];
    let ids = bulk_pastes(&env.pool, &alice, 251).await;
    sqlx::query(
        "INSERT INTO collection_items (collection_id, paste_id, position) \
         SELECT $1, id, row_number() OVER (ORDER BY id)::int4 FROM unnest($2::text[]) AS id",
    )
    .bind(target.id.as_str())
    .bind(ids[..250].iter().map(PasteId::as_str).collect::<Vec<_>>())
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(matches!(
        env.store
            .add_collection_item(&target.id, alice.id, &ids[250], "")
            .await,
        Err(StoreError::TierLimit {
            rule: TierRule::Items,
            tier: Tier::Rich
        })
    ));
    grant(&env.store, alice.id, Rank::None).await;
    let kept = env.store.get_collection(&target.id).await.unwrap();
    assert_eq!(kept.items, 250);
    assert!(matches!(
        env.store
            .add_collection_item(&target.id, alice.id, &ids[250], "")
            .await,
        Err(StoreError::TierLimit {
            rule: TierRule::Items,
            tier: Tier::User
        })
    ));
    let page = env
        .store
        .collection_page(&target.id, ItemView::Manage, 5)
        .await
        .unwrap();
    assert_eq!(page.entries.len(), 50);
    grant(&env.store, alice.id, Rank::Elite).await;
    env.store
        .add_collection_item(&target.id, alice.id, &ids[250], "")
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn collection_texts_are_sealed_at_rest_and_bound_to_their_row(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let first = env
        .store
        .create_collection(&collection(&alice, Visibility::Public))
        .await
        .unwrap();
    let mut other = collection(&alice, Visibility::Private);
    other.title = "second list".to_owned();
    let second = env.store.create_collection(&other).await.unwrap();
    let item = env
        .store
        .create_paste(&owned(paste("collected words"), &alice))
        .await
        .unwrap()
        .id;
    env.store
        .add_collection_item(&first.id, alice.id, &item, "a private note")
        .await
        .unwrap();
    let (title, description, sealed, version): (String, String, Vec<u8>, i32) = sqlx::query_as(
        "SELECT title, description, title_sealed, seal_v FROM collections WHERE id = $1",
    )
    .bind(first.id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!((title.as_str(), description.as_str(), version), ("", "", 0));
    assert_eq!(&sealed[..4], b"DXS1");
    let (note, note_sealed): (String, Vec<u8>) =
        sqlx::query_as("SELECT note, note_sealed FROM collection_items WHERE collection_id = $1")
            .bind(first.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(note, "");
    assert_eq!(&note_sealed[..4], b"DXS1");
    let read = env.store.get_collection(&first.id).await.unwrap();
    assert_eq!(read.title, "my links");
    assert_eq!(read.description, "notes\nabout things");
    let page = env
        .store
        .collection_page(&first.id, ItemView::Manage, 1)
        .await
        .unwrap();
    assert_eq!(page.collection.title, "my links");
    assert_eq!(page.entries[0].note, "a private note");
    let update = CollectionUpdate {
        title: "renamed".to_owned(),
        description: String::new(),
        visibility: Visibility::Public,
    };
    let updated = env
        .store
        .update_collection(&first.id, alice.id, &update)
        .await
        .unwrap();
    assert_eq!(
        (updated.title.as_str(), updated.description.as_str()),
        ("renamed", "")
    );
    let version: i32 = sqlx::query_scalar("SELECT seal_v FROM collections WHERE id = $1")
        .bind(first.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(version, 1);
    sqlx::query(
        "UPDATE collections SET title_sealed = (SELECT title_sealed FROM collections WHERE id = $1) \
         WHERE id = $2",
    )
    .bind(first.id.as_str())
    .bind(second.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(env.store.get_collection(&second.id).await.is_err());
    env.store
        .delete_collection(&first.id, alice.id)
        .await
        .unwrap();
    let keys: i64 =
        sqlx::query_scalar("SELECT count(*) FROM object_keys WHERE domain = 5 AND ref = $1")
            .bind(first.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(keys, 0);
}

#[sqlx::test(migrations = false)]
async fn legacy_collection_texts_are_sealed_by_the_job(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let item = env
        .store
        .create_paste(&owned(paste("collected words"), &alice))
        .await
        .unwrap()
        .id;
    let id = CollectionId::generate();
    sqlx::query(
        "INSERT INTO collections (id, owner_id, owner_name, title, description, visibility) \
         VALUES ($1, $2, $3, 'old title', 'old words', 'public')",
    )
    .bind(id.as_str())
    .bind(alice.id.0)
    .bind(alice.name.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO collection_items (collection_id, paste_id, position, note) \
         VALUES ($1, $2, 1, 'old note')",
    )
    .bind(id.as_str())
    .bind(item.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        env.store.get_collection(&id).await.unwrap().title,
        "old title"
    );
    let (report, _) = env.store.seal_legacy(None, 50).await.unwrap();
    assert_eq!(report.collections, 2);
    let plain: (String, String, String) = sqlx::query_as(
        "SELECT c.title, c.description, i.note FROM collections c \
         JOIN collection_items i ON i.collection_id = c.id WHERE c.id = $1",
    )
    .bind(id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(plain, (String::new(), String::new(), String::new()));
    let page = env
        .store
        .collection_page(&id, ItemView::Manage, 1)
        .await
        .unwrap();
    assert_eq!(
        (
            page.collection.title.as_str(),
            page.collection.description.as_str()
        ),
        ("old title", "old words")
    );
    assert_eq!(page.entries[0].note, "old note");
}
