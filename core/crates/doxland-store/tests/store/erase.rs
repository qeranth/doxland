use doxland_store::{
    CollectionId, NewApiKey, NewCollection, NewComment, PasteModAction, PasteStatus, StoreError,
    TokenHash, Visibility,
};
use sqlx::PgPool;

use crate::common::{admin, env, first_page, moderator, owned, owner, paste};

#[sqlx::test(migrations = false)]
async fn erasing_an_account_runs_in_batches_and_finishes_with_comments_and_keys(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let bob = owner("bob_02");
    let mut mine = Vec::new();
    for n in 0..5 {
        mine.push(
            env.store
                .create_paste(&owned(paste(&format!("mine {n}")), &alice))
                .await
                .unwrap(),
        );
    }
    env.store
        .moderate_paste(&mine[1].id, PasteModAction::Hide, &moderator(), "review")
        .await
        .unwrap();
    env.store
        .moderate_paste(&mine[2].id, PasteModAction::Remove, &moderator(), "bad")
        .await
        .unwrap();
    env.store
        .moderate_paste(&mine[3].id, PasteModAction::Hide, &moderator(), "review")
        .await
        .unwrap();
    let appeal = env
        .store
        .create_appeal(
            &mine[2].id,
            alice.id,
            &alice.name,
            "please look at this again",
        )
        .await
        .unwrap();
    let theirs = env
        .store
        .create_paste(&owned(paste("bob's thread"), &bob))
        .await
        .unwrap();
    for body in ["one", "two", "three"] {
        env.store
            .add_comment(&NewComment {
                paste_id: theirs.id.clone(),
                author: alice.clone(),
                body: body.to_owned(),
                ip_hash: None,
                envelope: None,
            })
            .await
            .unwrap();
    }
    env.store
        .add_comment(&NewComment {
            paste_id: theirs.id.clone(),
            author: bob.clone(),
            body: "reply".to_owned(),
            ip_hash: None,
            envelope: None,
        })
        .await
        .unwrap();
    env.store
        .create_collection(&NewCollection {
            id: CollectionId::generate(),
            owner_id: alice.id,
            owner_name: alice.name.clone(),
            title: "shelf".to_owned(),
            description: String::new(),
            visibility: Visibility::Public,
        })
        .await
        .unwrap();
    env.store.add_bookmark(alice.id, &theirs.id).await.unwrap();
    env.store
        .create_api_key(&NewApiKey {
            owner: alice.clone(),
            name: "laptop".to_owned(),
            key_hash: TokenHash([5u8; 32]),
            prefix: "doxland_Ab12".to_owned(),
        })
        .await
        .unwrap();
    assert!(matches!(
        env.store.erase_account(alice.id, 0).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        env.store.erase_account(alice.id, 2001).await,
        Err(StoreError::Invalid(_))
    ));
    let first = env.store.erase_account(alice.id, 2).await.unwrap();
    assert_eq!((first.pastes_deleted, first.pastes_left), (2, 2));
    assert_eq!(
        (
            first.comments_deleted,
            first.collections_deleted,
            first.api_keys_revoked
        ),
        (0, 0, 0)
    );
    assert_eq!(
        env.store.get_paste(&theirs.id).await.unwrap().comment_count,
        4
    );
    let last = env.store.erase_account(alice.id, 2).await.unwrap();
    assert_eq!((last.pastes_deleted, last.pastes_left), (2, 0));
    assert_eq!(last.comments_deleted, 3);
    assert_eq!(last.collections_deleted, 1);
    assert_eq!(last.bookmarks_deleted, 1);
    assert_eq!(last.api_keys_revoked, 1);
    assert_eq!(last.appeals_closed, 1);
    assert_eq!(
        env.store.get_paste(&theirs.id).await.unwrap().comment_count,
        1
    );
    assert_eq!(
        env.store.get_paste(&mine[2].id).await.unwrap().status,
        PasteStatus::Removed
    );
    assert_eq!(
        env.store.get_appeal(appeal.id).await.unwrap().status,
        doxland_store::AppealStatus::Closed
    );
    for meta in [&mine[0], &mine[1], &mine[3], &mine[4]] {
        assert_eq!(
            env.store.get_paste(&meta.id).await.unwrap().status,
            PasteStatus::Deleted
        );
    }
    assert!(env.store.list_api_keys(alice.id).await.unwrap().is_empty());
    assert!(
        env.store
            .user_collections(alice.id, true, None, &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let again = env.store.erase_account(alice.id, 5).await.unwrap();
    assert_eq!(again, doxland_store::EraseReport::default());
    env.store
        .moderate_paste(
            &mine[2].id,
            PasteModAction::Purge,
            &admin(),
            "evidence kept",
        )
        .await
        .unwrap();
}
