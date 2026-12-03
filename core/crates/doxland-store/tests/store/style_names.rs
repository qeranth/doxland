use doxland_store::crews::{JoinPolicy, NewCrew};
use doxland_store::styles::{Colour, Effect, Error as StyleError, NameStyle, Refusal};
use doxland_store::{Rank, StoreError};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::{env, grant};
use crate::social_fixtures::member;

#[sqlx::test(migrations = false)]
async fn style_choices_follow_the_rank_and_refs_name_role_style_and_crew(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let styles = store.styles();
    let ana = member(store, "ana_style", 30).await;
    let bo = member(store, "bo_style", 30).await;
    let glow = NameStyle {
        colour: Some(Colour::Sky),
        effect: Effect::Glow,
    };
    let glitch = NameStyle {
        colour: Some(Colour::Aurora),
        effect: Effect::Glitch,
    };
    assert!(matches!(
        styles.set(ana.id, glow).await,
        Err(StoreError::Style(StyleError::Refused(Refusal::NotAllowed)))
    ));
    grant(store, ana.id, Rank::Rich).await;
    assert_eq!(styles.set(ana.id, glow).await.unwrap(), glow);
    assert!(matches!(
        styles.set(ana.id, glitch).await,
        Err(StoreError::Style(StyleError::Refused(Refusal::NotAllowed)))
    ));
    grant(store, ana.id, Rank::Elite).await;
    assert_eq!(styles.set(ana.id, glitch).await.unwrap(), glitch);
    let stored = styles.stored(ana.id).await.unwrap();
    assert_eq!((stored.style, stored.rank), (glitch, Rank::Elite));
    grant(store, ana.id, Rank::None).await;
    let lapsed = styles.stored(ana.id).await.unwrap();
    assert_eq!(
        lapsed.style.shown(lapsed.rank, doxland_store::Role::User),
        None
    );
    store
        .crews()
        .create(
            &NewCrew {
                crew_id: Uuid::now_v7(),
                owner: bo.id,
                tag: "lark".to_owned(),
                name: "Lark Writers".to_owned(),
                description: String::new(),
                join_policy: JoinPolicy::Anyone,
                keys: None,
            },
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let refs = styles.refs(&[ana.id, bo.id, ana.id]).await.unwrap();
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[&bo.id].crew.as_deref(), Some("lark"));
    assert_eq!(refs[&ana.id].crew, None);
    assert_eq!(refs[&ana.id].username.as_str(), "ana_style");
    assert_eq!(
        styles.set(ana.id, NameStyle::PLAIN).await.unwrap(),
        NameStyle::PLAIN
    );
    assert!(styles.refs(&vec![ana.id; 501]).await.is_err());
}
