use doxland_store::social::{ReactionCode, ReactionTarget};
use doxland_store::{NewComment, Rank, StoreError, Visibility};
use sqlx::PgPool;

use crate::common::env;
use crate::social_fixtures::{block_sealer, keys, lasting, member, public, rotated};

#[sqlx::test(migrations = false)]
async fn reactions_are_unique_counted_and_anonymous(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let other = member(store, "mert_codes", 30).await;
    let meta = public(store, Some(&author), "eggs\nbread\nolive oil\n").await;
    let target = ReactionTarget::Paste(meta.id.clone());
    let state = store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Plus,
            true,
        )
        .await
        .unwrap();
    assert_eq!(state.counts.items(), [(ReactionCode::Plus, 1)]);
    assert_eq!(state.mine, [ReactionCode::Plus]);
    let twice = store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Plus,
            true,
        )
        .await
        .unwrap();
    assert_eq!(twice.counts.items(), [(ReactionCode::Plus, 1)]);
    store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Lol,
            true,
        )
        .await
        .unwrap();
    let both = store
        .react(
            &keys(),
            other.id,
            Rank::None,
            &target,
            ReactionCode::Plus,
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        both.counts.items(),
        [(ReactionCode::Plus, 2), (ReactionCode::Lol, 1)]
    );
    assert_eq!(both.mine, [ReactionCode::Plus]);
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT reactor_tag, author_tag FROM paste_reactions")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 3);
    for (reactor, author_tag) in &rows {
        for id in [fan.id.0, other.id.0, author.id.0] {
            assert!(!reactor.windows(16).any(|w| w == id.as_bytes()));
            assert!(
                !author_tag
                    .as_ref()
                    .unwrap()
                    .windows(16)
                    .any(|w| w == id.as_bytes())
            );
        }
    }
    let counted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM paste_reactions WHERE paste_id = $1")
            .bind(meta.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(
        counted,
        store
            .reactions(&keys(), &target, None)
            .await
            .unwrap()
            .counts
            .total()
    );
    let off = store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Plus,
            false,
        )
        .await
        .unwrap();
    assert_eq!(off.mine, [ReactionCode::Lol]);
    let seen = store
        .reactions(&rotated(), &target, Some(fan.id))
        .await
        .unwrap();
    assert_eq!(
        seen.mine,
        [ReactionCode::Lol],
        "old tag versions still match"
    );
    let notices: Vec<(i32, Vec<String>)> = sqlx::query_as(
        "SELECT count, codes FROM notifications WHERE user_id = $1 AND type = 'reaction'",
    )
    .bind(author.id.0)
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(notices.len(), 1, "one unread row per target");
    assert_eq!(
        notices[0].0, 2,
        "two people reacted, one of them twice: the row counts reactors, not reactions"
    );
    assert_eq!(notices[0].1, ["lol", "plus"]);
    store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Plus,
            true,
        )
        .await
        .unwrap();
    let again: i32 = sqlx::query_scalar(
        "SELECT count FROM notifications WHERE user_id = $1 AND type = 'reaction'",
    )
    .bind(author.id.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        again, 2,
        "a reactor who still has a reaction is not counted again"
    );
}

#[sqlx::test(migrations = false)]
async fn reactions_refuse_own_premium_blocked_and_protected(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let meta = public(store, Some(&author), "a public list\nwith lines\n").await;
    let target = ReactionTarget::Paste(meta.id.clone());
    assert!(matches!(
        store
            .react(
                &keys(),
                author.id,
                Rank::Elite,
                &target,
                ReactionCode::Plus,
                true
            )
            .await,
        Err(StoreError::Refused("own_content"))
    ));
    assert!(matches!(
        store
            .react(
                &keys(),
                fan.id,
                Rank::None,
                &target,
                ReactionCode::Cheer,
                true
            )
            .await,
        Err(StoreError::Refused("rank_required"))
    ));
    store
        .react(
            &keys(),
            fan.id,
            Rank::Rich,
            &target,
            ReactionCode::Cheer,
            true,
        )
        .await
        .unwrap();
    let kept = store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Wow,
            true,
        )
        .await
        .unwrap();
    assert_eq!(kept.mine, [ReactionCode::Wow, ReactionCode::Cheer]);
    store
        .react(
            &keys(),
            fan.id,
            Rank::None,
            &target,
            ReactionCode::Cheer,
            false,
        )
        .await
        .unwrap();
    store
        .block_user(&keys(), &block_sealer(3), author.id, fan.id, true)
        .await
        .unwrap();
    assert!(matches!(
        store
            .react(
                &keys(),
                fan.id,
                Rank::None,
                &target,
                ReactionCode::Heart,
                true
            )
            .await,
        Err(StoreError::Refused("blocked"))
    ));
    let mut hidden = lasting(Some(&author), "unlisted text");
    hidden.visibility = Visibility::Unlisted;
    hidden.searchable = false;
    hidden.encrypted = true;
    let hidden = store.create_paste(&hidden).await.unwrap();
    assert!(matches!(
        store
            .react(
                &keys(),
                fan.id,
                Rank::None,
                &ReactionTarget::Paste(hidden.id.clone()),
                ReactionCode::Plus,
                true
            )
            .await,
        Err(StoreError::Conflict("reactions_closed"))
    ));
    sqlx::query("UPDATE user_directory SET state = 'banned' WHERE user_id = $1")
        .bind(fan.id.0)
        .execute(&env.pool)
        .await
        .unwrap();
    let other = public(store, None, "anonymous public text\nthat is long enough\n").await;
    assert!(matches!(
        store
            .react(
                &keys(),
                fan.id,
                Rank::None,
                &ReactionTarget::Paste(other.id.clone()),
                ReactionCode::Plus,
                true
            )
            .await,
        Err(StoreError::Refused("banned"))
    ));
}

#[sqlx::test(migrations = false)]
async fn weights_dampen_rings_and_unqualified_accounts(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let fresh = member(store, "new_user", 1).await;
    let mut weights = Vec::new();
    for n in 0..3 {
        let meta = public(
            store,
            Some(&author),
            &format!("paste number {n}\nline\nline\n"),
        )
        .await;
        let target = ReactionTarget::Paste(meta.id.clone());
        store
            .react(
                &keys(),
                fan.id,
                Rank::None,
                &target,
                ReactionCode::Plus,
                true,
            )
            .await
            .unwrap();
        store
            .react(
                &keys(),
                fresh.id,
                Rank::None,
                &target,
                ReactionCode::Plus,
                true,
            )
            .await
            .unwrap();
        let rows: Vec<f64> = sqlx::query_scalar(
            "SELECT weight::float8 FROM paste_reactions WHERE paste_id = $1 ORDER BY weight DESC",
        )
        .bind(meta.id.as_str())
        .fetch_all(&env.pool)
        .await
        .unwrap();
        weights.push(rows);
    }
    let expected = [[1.0, 0.0], [0.5, 0.0], [0.3333, 0.0]];
    for (found, wanted) in weights.iter().zip(expected) {
        assert_eq!(found.len(), 2);
        for (value, want) in found.iter().zip(wanted) {
            assert!((value - want).abs() < 1e-9, "{found:?}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn comment_reactions_follow_the_same_rules(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "ayla_dev", 30).await;
    let writer = member(store, "deniz_ops", 30).await;
    let reader = member(store, "mert_codes", 30).await;
    let meta = public(store, Some(&owner), "talk about this\nplease\nnow\n").await;
    let posted = store
        .post_comment(
            &keys(),
            &NewComment {
                paste_id: meta.id.clone(),
                author: writer.clone(),
                body: "a helpful answer".to_owned(),
                ip_hash: None,
                envelope: None,
            },
            None,
        )
        .await
        .unwrap();
    let target = ReactionTarget::Comment(posted.threaded.comment.id);
    assert!(matches!(
        store
            .react(
                &keys(),
                writer.id,
                Rank::None,
                &target,
                ReactionCode::Thanks,
                true
            )
            .await,
        Err(StoreError::Refused("own_content"))
    ));
    let state = store
        .react(
            &keys(),
            reader.id,
            Rank::None,
            &target,
            ReactionCode::Thanks,
            true,
        )
        .await
        .unwrap();
    assert_eq!(state.counts.items(), [(ReactionCode::Thanks, 1)]);
    let page = store
        .comment_thread(
            Some(&keys()),
            &meta.id,
            false,
            Some(reader.id),
            &doxland_store::PageRequest {
                after: None,
                limit: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(page.items[0].reactions.mine, [ReactionCode::Thanks]);
    store
        .delete_own_comment(posted.threaded.comment.id, writer.id)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM comment_reactions")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "deleting a comment cascades its reactions");
}

#[sqlx::test(migrations = false)]
async fn concurrent_reactions_store_one_row_per_account_and_code(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let author = member(store, "ayla_dev", 30).await;
    let fan = member(store, "deniz_ops", 30).await;
    let meta = public(store, Some(&author), "racing reactions\nline\nline\n").await;
    let target = ReactionTarget::Paste(meta.id.clone());
    let keys = keys();
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let store = store.clone();
            let keys = keys.clone();
            let target = target.clone();
            tokio::spawn(async move {
                store
                    .react(
                        &keys,
                        fan.id,
                        Rank::None,
                        &target,
                        ReactionCode::Heart,
                        true,
                    )
                    .await
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM paste_reactions")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    let told: i32 = sqlx::query_scalar(
        "SELECT count FROM notifications WHERE user_id = $1 AND type = 'reaction'",
    )
    .bind(author.id.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(told, 1, "a refused duplicate never counts as a new reactor");
}
