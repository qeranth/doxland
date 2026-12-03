use doxland_store::{
    ForkRef, NewPaste, Owner, PasteEdit, PasteId, PasteModAction, RevisionRemover, StoreError,
    TombstoneReason, Visibility,
};
use sqlx::PgPool;

use crate::common::{admin, env, first_page, owned, owner, paste, protect, unlisted};

fn fork_of(source: &PasteId, revision: i32, base: NewPaste) -> NewPaste {
    NewPaste {
        forked_from: Some(ForkRef {
            paste_id: source.clone(),
            revision,
        }),
        ..base
    }
}

fn visible(owner: &Owner, visibility: Visibility) -> NewPaste {
    let new = owned(paste("fork body"), owner);
    if visibility == Visibility::Public {
        return new;
    }
    NewPaste {
        visibility,
        ..protect(new)
    }
}

#[sqlx::test(migrations = false)]
async fn forks_never_rank_above_their_source(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let public = env
        .store
        .create_paste(&paste("public source"))
        .await
        .unwrap();
    let unlisted = env
        .store
        .create_paste(&visible(&alice, Visibility::Unlisted))
        .await
        .unwrap();
    let private = env
        .store
        .create_paste(&visible(&alice, Visibility::Private))
        .await
        .unwrap();
    let locked = env
        .store
        .create_paste(&crate::common::unlisted(paste("locked source")))
        .await
        .unwrap();
    for (source, wanted, allowed) in [
        (&public.id, Visibility::Public, true),
        (&public.id, Visibility::Private, true),
        (&unlisted.id, Visibility::Public, false),
        (&unlisted.id, Visibility::Unlisted, true),
        (&private.id, Visibility::Unlisted, false),
        (&private.id, Visibility::Private, true),
        (&locked.id, Visibility::Public, false),
        (&locked.id, Visibility::Unlisted, true),
    ] {
        let created = env
            .store
            .create_paste(&fork_of(source, 1, visible(&bob, wanted)))
            .await;
        match (allowed, created) {
            (true, Ok(meta)) => {
                assert_eq!(
                    meta.forked_from,
                    Some(ForkRef {
                        paste_id: source.clone(),
                        revision: 1
                    })
                );
            }
            (false, Err(StoreError::Invalid(_))) => {}
            (allowed, other) => panic!("{source} {wanted:?} {allowed}: {other:?}"),
        }
    }
    let fork = env
        .store
        .create_paste(&fork_of(
            &unlisted.id,
            1,
            visible(&bob, Visibility::Unlisted),
        ))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .edit_paste(&PasteEdit {
                paste_id: fork.id.clone(),
                owner: bob.id,
                base_revision: 1,
                title: None,
                content: None,
                syntax: None,
                display: None,
                intel: doxland_store::IntelChange::Keep,
                search_config: doxland_store::SearchConfig::Simple,
                visibility: Some(Visibility::Public),
                expires_at: None,
                message: String::new(),
                e2e: None,
                photos: None,
                crew_entry: None,
            })
            .await,
        Err(StoreError::Invalid(_))
    ));
    let mut self_fork = visible(&bob, Visibility::Public);
    self_fork.forked_from = Some(ForkRef {
        paste_id: self_fork.id.clone(),
        revision: 1,
    });
    assert!(matches!(
        env.store.create_paste(&self_fork).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn only_active_lasting_readable_revisions_can_be_forked(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let mut burn = paste("burn source");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let burn = env.store.create_paste(&burn).await.unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(&burn.id, 1, visible(&bob, Visibility::Public)))
            .await,
        Err(StoreError::Conflict("not_forkable"))
    ));
    let hidden = env
        .store
        .create_paste(&paste("hidden source"))
        .await
        .unwrap();
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(&hidden.id, 1, visible(&bob, Visibility::Public)))
            .await,
        Err(StoreError::Conflict("not_forkable"))
    ));
    let source = env
        .store
        .create_paste(&owned(paste("version one"), &alice))
        .await
        .unwrap();
    env.store
        .edit_paste(&PasteEdit {
            paste_id: source.id.clone(),
            owner: alice.id,
            base_revision: 1,
            title: None,
            content: Some("version two".to_owned()),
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
    env.store
        .create_paste(&fork_of(&source.id, 1, visible(&bob, Visibility::Public)))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(&source.id, 3, visible(&bob, Visibility::Public)))
            .await,
        Err(StoreError::NotFound)
    ));
    env.store
        .remove_revision(&source.id, 1, RevisionRemover::Owner(alice.id), None, "")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(&source.id, 1, visible(&bob, Visibility::Public)))
            .await,
        Err(StoreError::RevisionRemoved)
    ));
    let cipher = env
        .store
        .create_paste(&unlisted(owned(paste("CIPHERTEXT"), &alice)))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(&cipher.id, 1, visible(&bob, Visibility::Public)))
            .await,
        Err(StoreError::Invalid(_))
    ));
    env.store
        .create_paste(&fork_of(&cipher.id, 1, visible(&bob, Visibility::Unlisted)))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .create_paste(&fork_of(
                &PasteId::generate(),
                1,
                visible(&bob, Visibility::Public)
            ))
            .await,
        Err(StoreError::NotFound)
    ));
}

#[sqlx::test(migrations = false)]
async fn fork_sources_report_whether_they_may_be_revealed(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let public = env
        .store
        .create_paste(&visible(&alice, Visibility::Public))
        .await
        .unwrap();
    let unlisted = env
        .store
        .create_paste(&visible(&alice, Visibility::Unlisted))
        .await
        .unwrap();
    let from_public = env
        .store
        .create_paste(&fork_of(&public.id, 1, visible(&bob, Visibility::Public)))
        .await
        .unwrap();
    let from_unlisted = env
        .store
        .create_paste(&fork_of(
            &unlisted.id,
            1,
            visible(&bob, Visibility::Unlisted),
        ))
        .await
        .unwrap();
    let source = from_public.fork_source.unwrap();
    assert!(source.live && source.listable);
    assert_eq!(source.owner_id, Some(alice.id));
    let source = from_unlisted.fork_source.unwrap();
    assert!(source.live && !source.listable);
    env.store
        .delete_paste(&public.id, TombstoneReason::Owner)
        .await
        .unwrap();
    let orphan = env.store.get_paste(&from_public.id).await.unwrap();
    assert!(orphan.forked_from.is_some());
    let source = orphan.fork_source.unwrap();
    assert!(!source.live && !source.listable);
    assert!(
        env.store
            .get_paste(&unlisted.id)
            .await
            .unwrap()
            .fork_source
            .is_none()
    );
}

#[sqlx::test(migrations = false)]
async fn fork_lists_show_others_only_listable_forks(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let source = env.store.create_paste(&paste("popular")).await.unwrap();
    let open = env
        .store
        .create_paste(&fork_of(&source.id, 1, visible(&alice, Visibility::Public)))
        .await
        .unwrap();
    let quiet = env
        .store
        .create_paste(&fork_of(&source.id, 1, visible(&bob, Visibility::Unlisted)))
        .await
        .unwrap();
    let secret = env
        .store
        .create_paste(&fork_of(&source.id, 1, visible(&bob, Visibility::Private)))
        .await
        .unwrap();
    let hidden = env
        .store
        .create_paste(&fork_of(&source.id, 1, visible(&bob, Visibility::Public)))
        .await
        .unwrap();
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    let ids = |page: doxland_store::Page<doxland_store::PasteMeta>| {
        page.items
            .into_iter()
            .map(|meta| meta.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(env
            .store
            .list_forks(&source.id, None, false, &first_page(10))
            .await
            .unwrap()),
        vec![open.id.clone()]
    );
    assert_eq!(
        ids(env
            .store
            .list_forks(&source.id, Some(alice.id), false, &first_page(10))
            .await
            .unwrap()),
        vec![open.id.clone()]
    );
    assert_eq!(
        ids(env
            .store
            .list_forks(&source.id, Some(bob.id), false, &first_page(10))
            .await
            .unwrap()),
        vec![
            hidden.id.clone(),
            secret.id.clone(),
            quiet.id.clone(),
            open.id.clone()
        ]
    );
    let staff = ids(env
        .store
        .list_forks(&source.id, None, true, &first_page(10))
        .await
        .unwrap());
    assert_eq!(staff.len(), 4);
    env.store
        .delete_paste(&secret.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert_eq!(
        env.store
            .list_forks(&source.id, None, true, &first_page(10))
            .await
            .unwrap()
            .items
            .len(),
        3
    );
    let first = env
        .store
        .list_forks(&source.id, None, true, &first_page(1))
        .await
        .unwrap();
    let next = env
        .store
        .list_forks(
            &source.id,
            None,
            true,
            &doxland_store::PageRequest {
                after: first.next.clone(),
                limit: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(first.items.len() + next.items.len(), 3);
    assert!(next.items.iter().all(|meta| meta.id != first.items[0].id));
}
