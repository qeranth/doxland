use std::collections::HashMap;

use doxland_store::live::{Error as LiveError, EventKind, PickOutcome, Refusal};
use doxland_store::{PasteId, StoreError};
use sqlx::PgPool;
use time::{OffsetDateTime, Time};

use crate::common::{env, moderator, noise};
use crate::social_fixtures::{listed, member};

const POOL: usize = 12;
const DRAWS: u32 = 3_600;
const CHI_SQUARED_11_DOF_P001: f64 = 31.26;

#[sqlx::test(migrations = false)]
async fn live_random_picks_are_uniform_over_the_pool(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "pool_owner", 30).await;
    let mut ids: Vec<PasteId> = Vec::new();
    for n in 0..POOL {
        let content = format!("pool paste {n} {}", noise(64));
        ids.push(listed(store, Some(&owner), &content).await.id);
    }
    let pooled: i64 = sqlx::query_scalar("SELECT count(*) FROM random_pool")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(pooled, i64::try_from(POOL).unwrap());
    let mut counts: HashMap<PasteId, u32> = HashMap::new();
    for _ in 0..DRAWS {
        let pick = store.live().random().await.unwrap().unwrap();
        *counts.entry(pick.paste_id).or_default() += 1;
    }
    assert_eq!(counts.len(), POOL);
    assert!(ids.iter().all(|id| counts.contains_key(id)));
    let expected = f64::from(DRAWS) / f64::from(u32::try_from(POOL).unwrap());
    let chi: f64 = counts
        .values()
        .map(|count| (f64::from(*count) - expected).powi(2) / expected)
        .sum();
    assert!(chi < CHI_SQUARED_11_DOF_P001, "chi squared {chi}");
}

#[sqlx::test(migrations = false)]
async fn live_feed_lists_posted_pastes_newest_first_and_pages_back(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "feed_owner", 30).await;
    let mut ids = Vec::new();
    for n in 0..5 {
        ids.push(
            listed(
                store,
                Some(&owner),
                &format!("feed paste {n} {}", noise(40)),
            )
            .await
            .id,
        );
    }
    let live = store.live();
    let first = live.page(None, 3).await.unwrap();
    assert_eq!(first.items.len(), 3);
    assert!(
        first
            .items
            .iter()
            .all(|item| item.kind == EventKind::Posted)
    );
    let shown: Vec<PasteId> = first
        .items
        .iter()
        .filter_map(|item| item.paste.as_ref().map(|meta| meta.id.clone()))
        .collect();
    assert_eq!(shown, ids.iter().rev().take(3).cloned().collect::<Vec<_>>());
    let seqs: Vec<i64> = first.items.iter().map(|item| item.seq).collect();
    assert!(seqs.windows(2).all(|pair| pair[0] > pair[1]));
    let rest = live.page(first.next_before, 3).await.unwrap();
    assert_eq!(rest.items.len(), 2);
    assert_eq!(rest.next_before, None);
    let newer = live.after(seqs[2], 10).await.unwrap();
    assert_eq!(newer.items.len(), 2);
    assert!(live.page(Some(0), 3).await.is_err());
}

#[sqlx::test(migrations = false)]
async fn live_feed_never_shows_a_paste_that_stopped_being_public(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let owner = member(store, "gate_owner", 30).await;
    let mut ids = Vec::new();
    for n in 0..3 {
        ids.push(
            listed(
                store,
                Some(&owner),
                &format!("gated paste {n} {}", noise(40)),
            )
            .await
            .id,
        );
    }
    let changes = [
        "UPDATE pastes SET status = 'hidden', status_changed_at = now() WHERE id = $1",
        "UPDATE pastes SET created_at = now() - interval '2 minutes', \
         expires_at = now() - interval '1 minute' WHERE id = $1",
    ];
    for (sql, id) in changes.into_iter().zip(&ids) {
        sqlx::query(sql)
            .bind(id.as_str())
            .execute(&env.pool)
            .await
            .unwrap();
    }
    let still: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery WHERE paste_id = ANY($1)")
        .bind(ids.iter().map(PasteId::as_str).collect::<Vec<_>>())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(still, 3);
    let shown: Vec<PasteId> = store
        .live()
        .page(None, 20)
        .await
        .unwrap()
        .items
        .iter()
        .filter_map(|item| item.paste.as_ref().map(|meta| meta.id.clone()))
        .collect();
    assert_eq!(shown, vec![ids[2].clone()]);
    let newer = store.live().after(0, 20).await.unwrap();
    assert_eq!(newer.items.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn live_today_waits_for_its_hour_and_vetoes_need_a_pick(pool: PgPool) {
    let env = env(pool).await;
    let live = env.store.live();
    let today = OffsetDateTime::now_utc().date();
    let early = today
        .with_time(Time::from_hms(0, 5, 0).unwrap())
        .assume_utc();
    let later = today
        .with_time(Time::from_hms(0, 15, 0).unwrap())
        .assume_utc();
    assert_eq!(live.pick(early).await.unwrap(), PickOutcome::Early);
    assert_eq!(live.pick(later).await.unwrap(), PickOutcome::Nothing);
    assert_eq!(live.pick(later).await.unwrap(), PickOutcome::Exists);
    assert!(matches!(
        live.veto(&moderator(), "not today", later).await,
        Err(StoreError::Live(LiveError::Refused(Refusal::NoPick)))
    ));
    let late = today
        .with_time(Time::from_hms(23, 59, 30).unwrap())
        .assume_utc();
    assert!(matches!(
        live.veto(&moderator(), "too late", late).await,
        Err(StoreError::Live(LiveError::Refused(Refusal::VetoClosed)))
    ));
    let pick = live.pick_of(today).await.unwrap().unwrap();
    assert!(pick.paste.is_none());
}
