use doxland_store::{
    CommentEnvelope, IpHash, NewComment, NewPaste, NewReport, Owner, PasteEdit, ReportReason,
    ReportStatus, ReportTarget, Reporter, ReviewTokenInput, StoreError, TombstoneReason, UserId,
};
use serde_json::{Map, Value};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::common::{elite, env, first_page, moderator, owned, owner, paste};

fn e2e(id: &str) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("v".to_owned(), Value::from(2));
    map.insert("id".to_owned(), Value::String(id.to_owned()));
    map.insert("mode".to_owned(), Value::String("key".to_owned()));
    map
}

fn encrypted(owner: &Owner, id: &str) -> NewPaste {
    let mut new = owned(paste("CIPHERTEXTENVELOPE"), owner);
    new.title = String::new();
    new.encrypted = true;
    new.searchable = false;
    new.visibility = doxland_store::Visibility::Unlisted;
    new.e2e = Some(e2e(id));
    new
}

fn sealed(comment: &NewComment, armored: &str, revision: &str) -> NewComment {
    NewComment {
        body: String::new(),
        envelope: Some(CommentEnvelope {
            armored: armored.to_owned(),
            revision_id: revision.to_owned(),
        }),
        ..comment.clone()
    }
}

#[sqlx::test(migrations = false)]
async fn encrypted_pastes_take_only_bound_comment_envelopes(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let first = "A".repeat(43);
    let meta = env
        .store
        .create_paste(&encrypted(&alice, &first))
        .await
        .unwrap();
    let plain = NewComment {
        paste_id: meta.id.clone(),
        author: owner("bob_02"),
        body: "readable leak".to_owned(),
        ip_hash: None,
        envelope: None,
    };
    assert!(matches!(
        env.store.add_comment(&plain).await,
        Err(StoreError::Invalid(_))
    ));
    let armored = "Q".repeat(600);
    assert!(matches!(
        env.store
            .add_comment(&sealed(&plain, &armored, &"B".repeat(43)))
            .await,
        Err(StoreError::Conflict("envelope_revision"))
    ));
    for (bad, revision) in [
        ("Q".repeat(490), first.clone()),
        ("Q".repeat(11_073), first.clone()),
        (format!("{}+", "Q".repeat(600)), first.clone()),
        (armored.clone(), "short".to_owned()),
    ] {
        assert!(matches!(
            env.store
                .add_comment(&sealed(&plain, &bad, &revision))
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    let mut with_body = sealed(&plain, &armored, &first);
    with_body.body = "also clear".to_owned();
    assert!(matches!(
        env.store.add_comment(&with_body).await,
        Err(StoreError::Invalid(_))
    ));
    let stored = env
        .store
        .add_comment(&sealed(&plain, &armored, &first))
        .await
        .unwrap();
    assert_eq!(stored.body, "");
    assert_eq!(stored.envelope.as_deref(), Some(armored.as_str()));
    assert!(!format!("{stored:?}").contains(&armored));
    let second = "C".repeat(43);
    let mut next = e2e(&second);
    next.insert("mode".to_owned(), Value::String("key".to_owned()));
    env.store
        .edit_paste(&PasteEdit {
            paste_id: meta.id.clone(),
            owner: alice.id,
            base_revision: 1,
            title: None,
            content: Some("CIPHERTEXTENVELOPETWO".to_owned()),
            syntax: None,
            display: None,
            intel: doxland_store::IntelChange::Keep,
            search_config: doxland_store::SearchConfig::Simple,
            visibility: None,
            expires_at: None,
            message: String::new(),
            e2e: Some(next),
            photos: None,
            crew_entry: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .add_comment(&sealed(&plain, &armored, &first))
            .await,
        Err(StoreError::Conflict("envelope_revision"))
    ));
    env.store
        .add_comment(&sealed(&plain, &armored, &second))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO comments (paste_id, author_id, author_name, body, envelope) \
         SELECT $1, gen_random_uuid(), 'bulk_user', '', repeat('Z', 500) \
         FROM generate_series(1, 9998)",
    )
    .bind(meta.id.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(matches!(
        env.store
            .add_comment(&sealed(&plain, &armored, &second))
            .await,
        Err(StoreError::LimitExceeded("comments"))
    ));
    let clear = env.store.create_paste(&paste("clear paste")).await.unwrap();
    let mut on_clear = sealed(&plain, &armored, &first);
    on_clear.paste_id = clear.id.clone();
    assert!(matches!(
        env.store.add_comment(&on_clear).await,
        Err(StoreError::Invalid(_))
    ));
    let mut v1 = owned(paste("{\"v\":1}"), &alice);
    v1.encrypted = true;
    v1.searchable = false;
    v1.visibility = doxland_store::Visibility::Unlisted;
    let v1 = env.store.create_paste(&v1).await.unwrap();
    let mut on_v1 = plain.clone();
    on_v1.paste_id = v1.id.clone();
    assert!(matches!(
        env.store.add_comment(&on_v1).await,
        Err(StoreError::Invalid(_))
    ));
}

fn token(len: usize) -> ReviewTokenInput {
    ReviewTokenInput {
        report_id: Uuid::now_v7(),
        token: Zeroizing::new(vec![7u8; len]),
    }
}

fn report(target: ReportTarget, review_token: Option<ReviewTokenInput>) -> NewReport {
    NewReport {
        target,
        reason: ReportReason::PersonalData,
        details: String::new(),
        reporter: Reporter::Anonymous(IpHash([9u8; 16])),
        review_token,
    }
}

#[sqlx::test(migrations = false)]
async fn review_tokens_are_sealed_revealed_with_an_audit_row_and_erased(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let meta = env
        .store
        .create_paste(&encrypted(&alice, &"A".repeat(43)))
        .await
        .unwrap();
    let clear = env.store.create_paste(&paste("clear")).await.unwrap();
    for (target, sealed) in [
        (ReportTarget::Paste(meta.id.clone()), token(10)),
        (ReportTarget::Paste(meta.id.clone()), token(134)),
        (ReportTarget::Paste(clear.id.clone()), token(133)),
    ] {
        assert!(matches!(
            env.store.create_report(&report(target, Some(sealed))).await,
            Err(StoreError::Invalid(_))
        ));
    }
    let attached = token(133);
    let created = env
        .store
        .create_report(&report(
            ReportTarget::Paste(meta.id.clone()),
            Some(attached.clone()),
        ))
        .await
        .unwrap();
    assert_eq!(created.id, attached.report_id);
    assert!(created.has_review_token);
    assert!(!format!("{attached:?}").contains("7, 7"));
    let user = crate::common::actor("plain_user", doxland_store::Role::User);
    assert!(matches!(
        env.store.reveal_review_token(created.id, &user).await,
        Err(StoreError::Invalid(_))
    ));
    let before = crate::common::audit_count(&env.pool).await;
    let revealed = env
        .store
        .reveal_review_token(created.id, &moderator())
        .await
        .unwrap();
    assert_eq!(revealed, Some(attached.token.clone()));
    assert_eq!(crate::common::audit_count(&env.pool).await, before + 1);
    let resolved = env
        .store
        .resolve_report(created.id, ReportStatus::Resolved, "reviewed", &moderator())
        .await
        .unwrap();
    assert!(!resolved.has_review_token);
    assert_eq!(
        env.store
            .reveal_review_token(created.id, &moderator())
            .await
            .unwrap(),
        None
    );
    assert_eq!(crate::common::audit_count(&env.pool).await, before + 2);
    let reused = report(ReportTarget::Paste(meta.id.clone()), Some(attached.clone()));
    assert!(matches!(
        env.store.create_report(&reused).await,
        Err(StoreError::Invalid(_))
    ));
    let mut other = report(ReportTarget::Paste(meta.id.clone()), Some(token(69)));
    other.reporter = Reporter::User(UserId(Uuid::now_v7()));
    let pending = env.store.create_report(&other).await.unwrap();
    env.store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert!(
        !env.store
            .get_report(pending.id)
            .await
            .unwrap()
            .has_review_token
    );
    let mut lasting = encrypted(&alice, &"B".repeat(43));
    lasting.expires_at = None;
    let second = env.store.create_paste(&lasting).await.unwrap();
    let aging = env
        .store
        .create_report(&report(
            ReportTarget::Paste(second.id.clone()),
            Some(token(69)),
        ))
        .await
        .unwrap();
    let early = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(early.review_tokens_cleared, 0);
    let late = env
        .store
        .run_retention(OffsetDateTime::now_utc() + Duration::days(31), 1)
        .await
        .unwrap();
    assert_eq!(late.review_tokens_cleared, 1);
    assert!(
        !env.store
            .get_report(aging.id)
            .await
            .unwrap()
            .has_review_token
    );
    let collection_token = report(
        ReportTarget::Collection(doxland_store::CollectionId::generate()),
        Some(token(69)),
    );
    assert!(matches!(
        env.store.create_report(&collection_token).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(
        env.store
            .list_reports(Some(ReportStatus::Open), None, &first_page(10))
            .await
            .unwrap()
            .items
            .iter()
            .all(|report| !report.has_review_token)
    );
}
