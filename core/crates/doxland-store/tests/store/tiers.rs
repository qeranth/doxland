use doxland_store::{
    Expiry, IntelChange, PasteEdit, PasteId, Rank, SearchConfig, StoreError, Tier, TierRule, UserId,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{elite, env, grant, owned, owner, paste};

fn edit(id: &PasteId, owner: UserId, base: i32) -> PasteEdit {
    PasteEdit {
        paste_id: id.clone(),
        owner,
        base_revision: base,
        title: None,
        content: None,
        syntax: None,
        display: None,
        intel: IntelChange::Keep,
        search_config: SearchConfig::Simple,
        visibility: None,
        expires_at: None,
        message: String::new(),
        e2e: None,
        photos: None,
        crew_entry: None,
    }
}

fn refused(result: &Result<impl Sized, StoreError>, rule: TierRule, tier: Tier) -> bool {
    matches!(result, Err(StoreError::TierLimit { rule: found, tier: at }) if *found == rule && *at == tier)
}

#[sqlx::test(migrations = false)]
async fn creates_respect_the_content_cap_and_expiry_list_of_the_tier(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    let mut guest = paste(&"g".repeat(524_288));
    guest.searchable = false;
    env.store.create_paste(&guest).await.unwrap();
    guest = paste(&"g".repeat(524_289));
    guest.searchable = false;
    assert!(refused(
        &env.store.create_paste(&guest).await,
        TierRule::Content,
        Tier::Guest
    ));
    let mut forever = paste("forever");
    forever.expires_at = None;
    assert!(refused(
        &env.store.create_paste(&forever).await,
        TierRule::Expiry,
        Tier::Guest
    ));
    let mut year = paste("a year");
    year.expires_at = Some(now + Duration::days(365));
    assert!(refused(
        &env.store.create_paste(&year).await,
        TierRule::Expiry,
        Tier::Guest
    ));
    let alice = owner("alice_01");
    let mut yearly = owned(paste("a year"), &alice);
    yearly.expires_at = Expiry::OneYear.expires_at(now);
    env.store.create_paste(&yearly).await.unwrap();
    let mut lasting = owned(paste("forever"), &alice);
    lasting.expires_at = None;
    assert!(refused(
        &env.store.create_paste(&lasting).await,
        TierRule::Expiry,
        Tier::User
    ));
    let mut big = owned(paste(&"u".repeat(1_048_577)), &alice);
    big.searchable = false;
    assert!(refused(
        &env.store.create_paste(&big).await,
        TierRule::Content,
        Tier::User
    ));
    grant(&env.store, alice.id, Rank::Rich).await;
    env.store.create_paste(&lasting).await.unwrap();
    big.id = PasteId::generate();
    env.store.create_paste(&big).await.unwrap();
    let mut bigger = owned(paste(&"r".repeat(1_572_865)), &alice);
    bigger.searchable = false;
    assert!(refused(
        &env.store.create_paste(&bigger).await,
        TierRule::Content,
        Tier::Rich
    ));
    grant(&env.store, alice.id, Rank::Elite).await;
    let mut largest = owned(paste(&"e".repeat(doxland_store::CONTENT_MAX_BYTES)), &alice);
    largest.searchable = false;
    env.store.create_paste(&largest).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn edits_keep_what_a_higher_rank_allowed_but_never_grow_past_the_cap(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let mut large = owned(paste(&"a".repeat(1_500_000)), &alice);
    large.expires_at = None;
    large.searchable = false;
    let meta = env.store.create_paste(&large).await.unwrap();
    grant(&env.store, alice.id, Rank::None).await;
    let mut same_size = edit(&meta.id, alice.id, 1);
    same_size.content = Some("b".repeat(1_500_000));
    let edited = env.store.edit_paste(&same_size).await.unwrap();
    assert_eq!(edited.expires_at, None);
    let mut larger = edit(&meta.id, alice.id, 2);
    larger.content = Some("c".repeat(1_500_001));
    assert!(refused(
        &env.store.edit_paste(&larger).await,
        TierRule::Content,
        Tier::User
    ));
    let mut retitle = edit(&meta.id, alice.id, 2);
    retitle.title = Some("still allowed".to_owned());
    env.store.edit_paste(&retitle).await.unwrap();
    let mut shorter = edit(&meta.id, alice.id, 3);
    shorter.expires_at = Some(Expiry::OneWeek.expires_at(OffsetDateTime::now_utc()));
    env.store.edit_paste(&shorter).await.unwrap();
    let mut back = edit(&meta.id, alice.id, 4);
    back.expires_at = Some(None);
    assert!(refused(
        &env.store.edit_paste(&back).await,
        TierRule::Expiry,
        Tier::User
    ));
}

#[sqlx::test(migrations = false)]
async fn revision_caps_follow_the_tier(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("v1"), &alice))
        .await
        .unwrap();
    for (rank, tier, cap) in [(Rank::None, Tier::User, 20), (Rank::Rich, Tier::Rich, 50)] {
        grant(&env.store, alice.id, rank).await;
        let current = env.store.get_paste(&meta.id).await.unwrap().revision;
        for base in current..cap {
            let mut next = edit(&meta.id, alice.id, base);
            next.content = Some(format!("v{}", base + 1));
            env.store.edit_paste(&next).await.unwrap();
        }
        let mut over = edit(&meta.id, alice.id, cap);
        over.content = Some("over".to_owned());
        assert!(refused(
            &env.store.edit_paste(&over).await,
            TierRule::Revisions,
            tier
        ));
    }
    grant(&env.store, alice.id, Rank::Elite).await;
    let mut more = edit(&meta.id, alice.id, 50);
    more.content = Some("v51".to_owned());
    assert_eq!(env.store.edit_paste(&more).await.unwrap().revision, 51);
}

#[sqlx::test(migrations = false)]
async fn a_write_waits_for_a_rank_change_in_flight_and_uses_its_outcome(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let mut change = env.pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE user_ranks SET rank = 'none', version = version + 1000000 WHERE user_id = $1",
    )
    .bind(alice.id.0)
    .execute(&mut *change)
    .await
    .unwrap();
    let store = env.store.clone();
    let mut lasting = owned(paste("forever"), &alice);
    lasting.expires_at = None;
    let pending = tokio::spawn(async move { store.create_paste(&lasting).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!pending.is_finished());
    change.commit().await.unwrap();
    assert!(refused(
        &pending.await.unwrap(),
        TierRule::Expiry,
        Tier::User
    ));
}
