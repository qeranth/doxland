use doxland_store::social::PostedComment;
use doxland_store::{
    CommentEnvelope, NewComment, Owner, PageRequest, PasteId, StoreError, Visibility,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::env;
use crate::social_fixtures::{block_sealer, keys, lasting, member, notifications_of, public};

fn comment(paste: &PasteId, author: &Owner, body: &str) -> NewComment {
    NewComment {
        paste_id: paste.clone(),
        author: author.clone(),
        body: body.to_owned(),
        ip_hash: None,
        envelope: None,
    }
}

async fn post(
    store: &doxland_store::Store,
    paste: &PasteId,
    author: &Owner,
    body: &str,
    parent: Option<Uuid>,
) -> PostedComment {
    store
        .post_comment(&keys(), &comment(paste, author, body), parent)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn replies_nest_three_deep_and_orphan_on_delete(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    let c = member(store, "mert_codes", 30).await;
    let meta = public(store, Some(&owner), "thread me\nplease\nnow\n").await;
    let root = post(store, &meta.id, &b, "root", None).await.threaded;
    assert_eq!((root.depth, root.parent_id, root.root_id), (0, None, None));
    let one = post(store, &meta.id, &c, "one", Some(root.comment.id))
        .await
        .threaded;
    assert_eq!(one.depth, 1);
    assert_eq!(one.root_id, Some(root.comment.id));
    let two = post(store, &meta.id, &b, "two", Some(one.comment.id))
        .await
        .threaded;
    let three = post(store, &meta.id, &c, "three", Some(two.comment.id))
        .await
        .threaded;
    assert_eq!(three.depth, 3);
    let four = post(store, &meta.id, &b, "four", Some(three.comment.id))
        .await
        .threaded;
    assert_eq!(four.depth, 3);
    assert_eq!(four.parent_id, Some(two.comment.id));
    assert_eq!(four.root_id, Some(root.comment.id));
    let second = post(store, &meta.id, &c, "second root", None)
        .await
        .threaded;
    let reply = post(store, &meta.id, &owner, "late reply", Some(root.comment.id))
        .await
        .threaded;
    let page = store
        .comment_thread(
            Some(&keys()),
            &meta.id,
            false,
            None,
            &PageRequest {
                after: None,
                limit: 3,
            },
        )
        .await
        .unwrap();
    let mut order: Vec<Uuid> = page.items.iter().map(|v| v.threaded.comment.id).collect();
    let rest = store
        .comment_thread(
            Some(&keys()),
            &meta.id,
            false,
            None,
            &PageRequest {
                after: page.next.clone(),
                limit: 10,
            },
        )
        .await
        .unwrap();
    order.extend(rest.items.iter().map(|v| v.threaded.comment.id));
    assert_eq!(
        order,
        [
            root.comment.id,
            one.comment.id,
            two.comment.id,
            three.comment.id,
            four.comment.id,
            reply.comment.id,
            second.comment.id
        ]
    );
    store
        .delete_own_comment(two.comment.id, b.id)
        .await
        .unwrap();
    let orphan = store.get_threaded_comment(three.comment.id).await.unwrap();
    assert_eq!(orphan.parent_id, None);
    assert_eq!(orphan.root_id, Some(root.comment.id));
    assert_eq!(orphan.depth, 3);
    for bad in [two.comment.id, Uuid::now_v7()] {
        assert!(matches!(
            store
                .post_comment(&keys(), &comment(&meta.id, &c, "x"), Some(bad))
                .await,
            Err(StoreError::Field {
                field: "parent_id",
                code: "invalid"
            })
        ));
    }
    let elsewhere = public(store, Some(&owner), "another paste\nwith\nlines\n").await;
    assert!(matches!(
        store
            .post_comment(
                &keys(),
                &comment(&elsewhere.id, &c, "x"),
                Some(root.comment.id)
            )
            .await,
        Err(StoreError::Field {
            field: "parent_id",
            ..
        })
    ));
}

#[sqlx::test(migrations = false)]
async fn comments_notify_owner_parent_and_mentions(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    let c = member(store, "mert_codes", 30).await;
    let mut others = Vec::new();
    for n in 0..6 {
        others.push(member(store, &format!("friend_{n}"), 30).await);
    }
    let meta = public(store, Some(&owner), "say hi\nto me\nnow\n").await;
    let root = post(store, &meta.id, &b, "hi @ayla_dev", None).await;
    assert_eq!(root.mentions.len(), 1);
    assert_eq!(
        notifications_of(&env.pool, owner.id).await,
        [("comment".to_owned(), Some(b.id.0), 1)],
        "no extra mention row for someone already told"
    );
    let reply = post(
        store,
        &meta.id,
        &c,
        "@deniz_ops @mert_codes @friend_0 @friend_1 @friend_2 @friend_3 @friend_4 @friend_5 @ghost_user",
        Some(root.threaded.comment.id),
    )
    .await;
    assert_eq!(reply.mentions.len(), 8);
    assert_eq!(
        notifications_of(&env.pool, b.id).await,
        [("reply".to_owned(), Some(c.id.0), 1)]
    );
    assert!(
        notifications_of(&env.pool, c.id).await.is_empty(),
        "never self"
    );
    let told: Vec<usize> = {
        let mut out = Vec::new();
        for other in &others {
            out.push(notifications_of(&env.pool, other.id).await.len());
        }
        out
    };
    assert_eq!(
        told,
        [1, 1, 1, 0, 0, 0],
        "first five in the text, self and replied excluded"
    );
    store
        .block_user(&keys(), &block_sealer(4), others[3].id, c.id, true)
        .await
        .unwrap();
    post(store, &meta.id, &c, "@friend_3 @friend_4", None).await;
    assert!(notifications_of(&env.pool, others[3].id).await.is_empty());
    assert_eq!(notifications_of(&env.pool, others[4].id).await.len(), 1);
    let thread = store
        .comment_thread(
            Some(&keys()),
            &meta.id,
            false,
            Some(others[3].id),
            &PageRequest {
                after: None,
                limit: 50,
            },
        )
        .await
        .unwrap();
    assert!(
        thread
            .items
            .iter()
            .filter(|v| v.threaded.comment.author_id == c.id)
            .all(|v| v.blocked)
    );
    assert!(matches!(
        store
            .post_comment(&keys(), &comment(&meta.id, &c, "again"), None)
            .await
            .map(|_| ()),
        Ok(())
    ));
    let mine = public(store, Some(&others[3]), "my own paste\nwith lines\nhere\n").await;
    assert!(matches!(
        store
            .post_comment(&keys(), &comment(&mine.id, &c, "hey"), None)
            .await,
        Err(StoreError::Refused("blocked"))
    ));
}

#[sqlx::test(migrations = false)]
async fn mention_notifications_stop_after_fifty_a_day(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let loud = member(store, "loud_user", 30).await;
    let target = member(store, "target_user", 30).await;
    let meta = public(store, Some(&owner), "busy paste\nwith\nlines\n").await;
    sqlx::query(
        "INSERT INTO notifications (user_id, type, actor_id, paste_id) \
         SELECT $1, 'mention', $2, $3 FROM generate_series(1, 50)",
    )
    .bind(owner.id.0)
    .bind(loud.id.0)
    .bind(meta.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    post(store, &meta.id, &loud, "@target_user hello", None).await;
    assert!(notifications_of(&env.pool, target.id).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn protected_pastes_get_no_mentions(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let b = member(store, "deniz_ops", 30).await;
    let c = member(store, "mert_codes", 30).await;
    let mut unlisted = lasting(Some(&owner), "legacy unlisted text");
    unlisted.visibility = Visibility::Unlisted;
    unlisted.searchable = false;
    unlisted.encrypted = true;
    let meta = store.create_paste(&unlisted).await.unwrap();
    assert!(matches!(
        store
            .post_comment(&keys(), &comment(&meta.id, &b, "hi @mert_codes"), None)
            .await,
        Err(StoreError::Invalid(_))
    ));
    assert!(notifications_of(&env.pool, owner.id).await.is_empty());
    let envelope_id = "A".repeat(43);
    let mut sealed = lasting(Some(&owner), "sealed text");
    sealed.visibility = Visibility::Unlisted;
    sealed.searchable = false;
    sealed.encrypted = true;
    let mut e2e = serde_json::Map::new();
    e2e.insert("v".to_owned(), serde_json::Value::from(2));
    e2e.insert(
        "id".to_owned(),
        serde_json::Value::String(envelope_id.clone()),
    );
    e2e.insert(
        "mode".to_owned(),
        serde_json::Value::String("key".to_owned()),
    );
    sealed.e2e = Some(e2e);
    let sealed = store.create_paste(&sealed).await.unwrap();
    let mut envelope = comment(&sealed.id, &b, "");
    envelope.envelope = Some(CommentEnvelope {
        armored: "Q".repeat(600),
        revision_id: envelope_id,
    });
    let posted = store.post_comment(&keys(), &envelope, None).await.unwrap();
    assert!(posted.mentions.is_empty());
    assert!(notifications_of(&env.pool, c.id).await.is_empty());
    assert_eq!(notifications_of(&env.pool, owner.id).await.len(), 1);
}
