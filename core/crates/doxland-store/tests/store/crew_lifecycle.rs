use doxland_store::crews::{
    CrewRole, Error as CrewError, JoinPolicy, KeyMaterial, NewCrew, Refusal, TextState,
};
use doxland_store::{Owner, Store, StoreError};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::env;
use crate::social_fixtures::member;

fn refused(result: Result<impl std::fmt::Debug, StoreError>) -> Refusal {
    match result {
        Err(StoreError::Crew(CrewError::Refused(refusal))) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn crew(owner: &Owner, tag: &str, policy: JoinPolicy) -> NewCrew {
    NewCrew {
        crew_id: Uuid::now_v7(),
        owner: owner.id,
        tag: tag.to_owned(),
        name: format!("The {tag} crew"),
        description: "We write together.".to_owned(),
        join_policy: policy,
        keys: None,
    }
}

async fn started(store: &Store, owner: &Owner, tag: &str, policy: JoinPolicy) -> Uuid {
    let new = crew(owner, tag, policy);
    store
        .crews()
        .create(&new, OffsetDateTime::now_utc())
        .await
        .unwrap();
    new.crew_id
}

#[sqlx::test(migrations = false)]
async fn crew_tags_are_unique_held_after_deletion_and_new_accounts_wait(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let crews = store.crews();
    let ana = member(store, "ana_crew", 30).await;
    let bo = member(store, "bo_crew", 30).await;
    let fresh = member(store, "fresh_crew", 2).await;
    let now = OffsetDateTime::now_utc();
    assert_eq!(
        refused(
            crews
                .create(&crew(&fresh, "zz1", JoinPolicy::Anyone), now)
                .await
        ),
        Refusal::TooNew
    );
    let id = started(store, &ana, "ink", JoinPolicy::Anyone).await;
    assert_eq!(
        refused(
            crews
                .create(&crew(&bo, "ink", JoinPolicy::Anyone), now)
                .await
        ),
        Refusal::TagTaken
    );
    assert_eq!(
        refused(
            crews
                .create(&crew(&ana, "ink2", JoinPolicy::Anyone), now)
                .await
        ),
        Refusal::AlreadyMember
    );
    assert!(matches!(
        crews
            .create(&crew(&bo, "INK", JoinPolicy::Anyone), now)
            .await,
        Err(StoreError::Invalid(_))
    ));
    let found = crews.by_tag("ink").await.unwrap().unwrap();
    assert_eq!(found.crew_id, id);
    assert_eq!((found.members, found.owner_id), (1, ana.id));
    assert_eq!(found.name, "The ink crew");
    assert_eq!(found.text_state, TextState::Checking);
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT name_sealed FROM crews WHERE crew_id = $1")
        .bind(id)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(&sealed[..4], b"DXS1");
    assert!(!sealed.windows(3).any(|w| w == b"ink"));
    assert_eq!(
        crews.membership(ana.id).await.unwrap(),
        Some((id, CrewRole::Owner))
    );
    assert_eq!(crews.delete(id, bo.id).await.map_err(|_| ()), Err(()));
    crews.delete(id, ana.id).await.unwrap();
    assert!(crews.by_tag("ink").await.unwrap().is_none());
    assert_eq!(crews.membership(ana.id).await.unwrap(), None);
    assert_eq!(
        refused(
            crews
                .create(&crew(&bo, "ink", JoinPolicy::Anyone), now)
                .await
        ),
        Refusal::TagHeld
    );
    assert_eq!(
        refused(
            crews
                .create(&crew(&ana, "ink3", JoinPolicy::Anyone), now)
                .await
        ),
        Refusal::CreateLimit
    );
    assert!(
        crews
            .create(
                &crew(&ana, "ink3", JoinPolicy::Anyone),
                now + Duration::days(31)
            )
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = false)]
async fn crew_invites_requests_roles_and_the_owner_rules(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let crews = store.crews();
    let social = store.social_keys().await.unwrap();
    let ana = member(store, "ana_roles", 30).await;
    let bo = member(store, "bo_roles", 30).await;
    let cy = member(store, "cy_roles", 30).await;
    let dee = member(store, "dee_roles", 30).await;
    let id = started(store, &ana, "quill", JoinPolicy::Invite).await;
    assert_eq!(
        refused(crews.ask(id, cy.id, &social).await),
        Refusal::RequestHeld
    );
    assert_eq!(
        refused(
            crews
                .invite(id, bo.id, cy.id, &KeyMaterial::NONE, &social)
                .await
        ),
        Refusal::Forbidden
    );
    crews
        .invite(id, ana.id, bo.id, &KeyMaterial::NONE, &social)
        .await
        .unwrap();
    let account = crews.account(bo.id).await.unwrap();
    assert_eq!(account.invites.len(), 1);
    crews.answer_invite(id, bo.id, true).await.unwrap();
    assert_eq!(
        crews.membership(bo.id).await.unwrap(),
        Some((id, CrewRole::Member))
    );
    crews
        .set_policy(id, ana.id, JoinPolicy::Anyone)
        .await
        .unwrap();
    crews.ask(id, cy.id, &social).await.unwrap();
    assert_eq!(
        refused(
            crews
                .answer_request(id, bo.id, cy.id, true, &KeyMaterial::NONE)
                .await
        ),
        Refusal::Forbidden
    );
    crews
        .set_role(id, ana.id, bo.id, CrewRole::Admin, None)
        .await
        .unwrap();
    crews
        .answer_request(id, bo.id, cy.id, true, &KeyMaterial::NONE)
        .await
        .unwrap();
    let page = crews.members(id, None, 30).await.unwrap();
    let roles: Vec<(String, CrewRole)> = page
        .items
        .iter()
        .map(|m| (m.username.as_str().to_owned(), m.role))
        .collect();
    assert_eq!(
        roles,
        vec![
            ("ana_roles".to_owned(), CrewRole::Owner),
            ("bo_roles".to_owned(), CrewRole::Admin),
            ("cy_roles".to_owned(), CrewRole::Member),
        ]
    );
    assert_eq!(
        refused(crews.remove(id, bo.id, ana.id, None).await),
        Refusal::Forbidden
    );
    crews.remove(id, bo.id, cy.id, None).await.unwrap();
    assert_eq!(crews.membership(cy.id).await.unwrap(), None);
    assert_eq!(
        refused(crews.ask(id, cy.id, &social).await),
        Refusal::RequestHeld
    );
    assert_eq!(
        refused(crews.leave(id, ana.id, None).await),
        Refusal::OwnerMustTransfer
    );
    assert_eq!(
        refused(crews.transfer(id, ana.id, dee.id, None).await),
        Refusal::NotMember
    );
    crews.transfer(id, ana.id, bo.id, None).await.unwrap();
    crews.leave(id, ana.id, None).await.unwrap();
    let after = crews.by_tag("quill").await.unwrap().unwrap();
    assert_eq!((after.owner_id, after.members), (bo.id, 1));
    assert!(after.membership_v > 1);
    assert!(crews.set_invites(dee.id, false).await.is_ok_and(|on| !on));
    assert_eq!(
        refused(
            crews
                .invite(id, bo.id, dee.id, &KeyMaterial::NONE, &social)
                .await
        ),
        Refusal::CannotInvite
    );
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT type FROM notifications WHERE user_id = $1 ORDER BY created_at, id",
    )
    .bind(bo.id.0)
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert!(kinds.iter().any(|kind| kind == "crew_invite"));
    assert!(kinds.iter().any(|kind| kind == "crew_role"));
}
