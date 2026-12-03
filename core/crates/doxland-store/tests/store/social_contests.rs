use doxland_store::social::{
    ContestState, EntryState, NewEntry, NewVote, VoteState, Week, entry_closes_at, final_at,
    phase_at,
};
use doxland_store::{IpHash, Owner, PasteId, PasteMeta, Store, StoreError};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{admin, env};
use crate::social_fixtures::{backdate, keys, listed, member, notifications_of, vote_sealer};

async fn setup_week(store: &Store) -> (Week, OffsetDateTime) {
    let week = Week::containing(OffsetDateTime::now_utc()).previous();
    store
        .contest_tick(week.start() - Duration::weeks(2))
        .await
        .unwrap();
    (week, week.start() + Duration::days(1))
}

async fn entry_paste(store: &Store, pool: &PgPool, owner: &Owner, at: OffsetDateTime) -> PasteMeta {
    let meta = listed(store, Some(owner), " /\\_/\\\n( o.o )\n > ^ <\n").await;
    backdate(pool, &meta.id, at).await;
    meta
}

fn entry<'a>(week: Week, owner: &Owner, paste: &'a PasteId, now: OffsetDateTime) -> NewEntry<'a> {
    NewEntry {
        now,
        week,
        user: owner.id,
        paste_id: paste,
        fits: true,
    }
}

async fn linked(pool: &PgPool, owner: &Owner) {
    sqlx::query(
        "INSERT INTO notification_prefs (user_id, site, telegram, telegram_linked) \
         VALUES ($1, ARRAY['contest'], ARRAY[]::text[], true)",
    )
    .bind(owner.id.0)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn entries_follow_the_window_and_the_eligibility_rules(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let (week, now) = setup_week(store).await;
    assert_eq!(phase_at(week, now), ContestState::Entry);
    let artist = member(store, "ascii_artist", 30).await;
    let newbie = member(store, "brand_new", 1).await;
    let paste = entry_paste(store, &env.pool, &artist, now - Duration::hours(1)).await;
    let too_old = entry_paste(store, &env.pool, &artist, week.start() - Duration::hours(1)).await;
    assert!(matches!(
        store
            .enter_contest(&entry(week, &newbie, &paste.id, now))
            .await,
        Err(StoreError::NotEligible("age"))
    ));
    assert!(matches!(
        store
            .enter_contest(&entry(week, &artist, &too_old.id, now))
            .await,
        Err(StoreError::Field {
            code: "entry_too_old",
            ..
        })
    ));
    let mut wide = entry(week, &artist, &paste.id, now);
    wide.fits = false;
    assert!(matches!(
        store.enter_contest(&wide).await,
        Err(StoreError::Field {
            code: "entry_too_large",
            ..
        })
    ));
    let other = member(store, "someone_else", 30).await;
    assert!(matches!(
        store
            .enter_contest(&entry(week, &other, &paste.id, now))
            .await,
        Err(StoreError::Field {
            code: "not_owner",
            ..
        })
    ));
    assert!(matches!(
        store
            .enter_contest(&entry(
                week,
                &artist,
                &paste.id,
                week.start() - Duration::hours(2)
            ))
            .await,
        Err(StoreError::Conflict("contest_closed"))
    ));
    let outcome = store
        .enter_contest(&entry(week, &artist, &paste.id, now))
        .await
        .unwrap();
    assert_eq!(outcome.state, EntryState::Accepted);
    assert!(matches!(
        store
            .enter_contest(&entry(week, &artist, &paste.id, now))
            .await,
        Err(StoreError::Conflict("entry_exists"))
    ));
    let kinds: Vec<String> = notifications_of(&env.pool, artist.id)
        .await
        .into_iter()
        .map(|(kind, _, _)| kind)
        .collect();
    assert_eq!(kinds, ["badge", "contest"]);
    for _ in 0..3 {
        store.withdraw_entry(week, artist.id, now).await.unwrap();
        store
            .enter_contest(&entry(week, &artist, &paste.id, now))
            .await
            .unwrap();
    }
    store.withdraw_entry(week, artist.id, now).await.unwrap();
    assert!(matches!(
        store
            .enter_contest(&entry(week, &artist, &paste.id, now))
            .await,
        Err(StoreError::Conflict("entry_limit"))
    ));
}

#[sqlx::test(migrations = false)]
async fn votes_are_secret_held_by_address_and_finalised(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let (week, entering) = setup_week(store).await;
    let voting = entry_closes_at(week) + Duration::hours(1);
    let a = member(store, "artist_one", 40).await;
    let b = member(store, "artist_two", 40).await;
    let pa = entry_paste(store, &env.pool, &a, entering - Duration::hours(2)).await;
    let pb = entry_paste(store, &env.pool, &b, entering - Duration::hours(1)).await;
    store
        .enter_contest(&entry(week, &a, &pa.id, entering))
        .await
        .unwrap();
    store
        .enter_contest(&entry(week, &b, &pb.id, entering))
        .await
        .unwrap();
    let sealer = vote_sealer(8);
    let early = store
        .vote_contest(
            &keys(),
            &sealer,
            &NewVote {
                now: entering,
                week,
                voter: a.id,
                paste_id: Some(&pb.id),
                ip_tag: None,
            },
        )
        .await;
    assert!(matches!(early, Err(StoreError::Conflict("vote_closed"))));
    store.contest_tick(voting).await.unwrap();
    let lurker = member(store, "lurker_one", 40).await;
    assert!(matches!(
        store
            .vote_contest(
                &keys(),
                &sealer,
                &NewVote {
                    now: voting,
                    week,
                    voter: lurker.id,
                    paste_id: Some(&pa.id),
                    ip_tag: None
                }
            )
            .await,
        Err(StoreError::NotEligible("activity"))
    ));
    let young = member(store, "young_one", 3).await;
    linked(&env.pool, &young).await;
    assert!(matches!(
        store
            .vote_contest(
                &keys(),
                &sealer,
                &NewVote {
                    now: voting,
                    week,
                    voter: young.id,
                    paste_id: Some(&pa.id),
                    ip_tag: None
                }
            )
            .await,
        Err(StoreError::NotEligible("age"))
    ));
    linked(&env.pool, &a).await;
    assert!(matches!(
        store
            .vote_contest(
                &keys(),
                &sealer,
                &NewVote {
                    now: voting,
                    week,
                    voter: a.id,
                    paste_id: Some(&pa.id),
                    ip_tag: None
                }
            )
            .await,
        Err(StoreError::Field {
            code: "own_entry",
            ..
        })
    ));
    let tag = IpHash([3; 16]);
    let mut voters = Vec::new();
    for n in 0..4 {
        let voter = member(store, &format!("voter_{n}"), 40).await;
        linked(&env.pool, &voter).await;
        voters.push(voter);
    }
    let mut states = Vec::new();
    for voter in &voters {
        let cast = store
            .vote_contest(
                &keys(),
                &sealer,
                &NewVote {
                    now: voting,
                    week,
                    voter: voter.id,
                    paste_id: Some(&pa.id),
                    ip_tag: Some(tag),
                },
            )
            .await
            .unwrap();
        states.push(cast.state.unwrap());
    }
    assert_eq!(
        states,
        [
            VoteState::Counted,
            VoteState::Counted,
            VoteState::Held,
            VoteState::Held
        ]
    );
    let changed = store
        .vote_contest(
            &keys(),
            &sealer,
            &NewVote {
                now: voting,
                week,
                voter: voters[0].id,
                paste_id: Some(&pb.id),
                ip_tag: Some(tag),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.vote, Some(pb.id.clone()));
    let rows: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT vote_tag, voter_sealed FROM contest_votes")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    for (vote_tag, sealed) in &rows {
        for voter in &voters {
            assert!(!vote_tag.windows(16).any(|w| w == voter.id.0.as_bytes()));
            assert!(!sealed.windows(16).any(|w| w == voter.id.0.as_bytes()));
        }
    }
    let during = store
        .contest(
            Some(&keys()),
            week,
            Some(voters[1].id),
            b"0123456789abcdef",
            voting,
        )
        .await
        .unwrap();
    assert!(
        during
            .entries
            .iter()
            .all(|e| e.votes.is_none() && e.place.is_none())
    );
    assert_eq!(during.mine.unwrap().vote, Some(pa.id.clone()));
    let review = store
        .mod_contest(&keys(), &sealer, week, voting)
        .await
        .unwrap();
    assert_eq!(review.held.len(), 2);
    assert!(review.held.iter().all(|h| h.group == 1));
    let held_ids: Vec<uuid::Uuid> = review.held.iter().map(|h| h.id).collect();
    let counting = week.end() + Duration::hours(1);
    store.contest_tick(counting).await.unwrap();
    assert_eq!(
        store
            .review_votes(week, &held_ids[..1], true, &admin(), "same household, fine")
            .await
            .unwrap(),
        1
    );
    let after = final_at(week) + Duration::minutes(1);
    let due = store.contest_tick(after).await.unwrap();
    assert_eq!(due.last(), Some(&week));
    assert!(store.finalize_contest(week, &sealer, after).await.unwrap());
    let done = store
        .contest(Some(&keys()), week, None, b"0123456789abcdef", after)
        .await
        .unwrap();
    assert_eq!(done.state, ContestState::Final);
    let places: Vec<(PasteId, Option<i32>, Option<i16>)> = done
        .entries
        .iter()
        .map(|e| (e.paste.id.clone(), e.votes, e.place))
        .collect();
    assert_eq!(
        places,
        [
            (pa.id.clone(), Some(2), Some(1)),
            (pb.id.clone(), Some(1), Some(2))
        ]
    );
    let tags: i64 =
        sqlx::query_scalar("SELECT count(*) FROM contest_votes WHERE ip_tag IS NOT NULL")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(tags, 0, "ip tags are cleared at final");
    let badges: Vec<String> =
        sqlx::query_scalar("SELECT badge FROM user_badges WHERE user_id = $1 ORDER BY badge")
            .bind(a.id.0)
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(badges, ["contest_entrant", "contest_winner"]);
    assert!(matches!(
        store
            .review_votes(week, &held_ids, false, &admin(), "too late")
            .await,
        Err(StoreError::Conflict("contest_final"))
    ));
    sqlx::query("UPDATE contests SET finalized_at = now() - interval '31 days' WHERE week = $1")
        .bind(week.monday())
        .execute(&env.pool)
        .await
        .unwrap();
    store.contest_tick(after).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM contest_votes")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "vote rows go 30 days after final");
}

#[sqlx::test(migrations = false)]
async fn themes_can_change_only_before_the_contest_starts(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let (week, entering) = setup_week(store).await;
    let before = week.start() - Duration::days(1);
    store
        .set_contest_theme(week, "lighthouse", &admin(), "seasonal", before)
        .await
        .unwrap();
    assert!(matches!(
        store
            .set_contest_theme(week, "not_a_theme", &admin(), "x", before)
            .await,
        Err(StoreError::Field { field: "theme", .. })
    ));
    store.contest_tick(entering).await.unwrap();
    assert!(matches!(
        store
            .set_contest_theme(week, "robot", &admin(), "late", entering)
            .await,
        Err(StoreError::Conflict("contest_started"))
    ));
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM mod_audit WHERE action = 'contest.theme'")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(audit, 1);
}

#[sqlx::test(migrations = false)]
async fn vote_changes_are_capped_and_staff_voids_stick(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let (week, entering) = setup_week(store).await;
    let voting = entry_closes_at(week) + Duration::hours(1);
    let a = member(store, "artist_one", 40).await;
    let b = member(store, "artist_two", 40).await;
    let pa = entry_paste(store, &env.pool, &a, entering - Duration::hours(2)).await;
    let pb = entry_paste(store, &env.pool, &b, entering - Duration::hours(1)).await;
    store
        .enter_contest(&entry(week, &a, &pa.id, entering))
        .await
        .unwrap();
    store
        .enter_contest(&entry(week, &b, &pb.id, entering))
        .await
        .unwrap();
    store.contest_tick(voting).await.unwrap();
    let sealer = vote_sealer(8);
    let voter = member(store, "voter_one", 40).await;
    linked(&env.pool, &voter).await;
    let social = keys();
    let cast = |paste: Option<PasteId>| {
        let (keys, sealer) = (&social, &sealer);
        async move {
            let vote = NewVote {
                now: voting,
                week,
                voter: voter.id,
                paste_id: paste.as_ref(),
                ip_tag: None,
            };
            store.vote_contest(keys, sealer, &vote).await
        }
    };
    cast(Some(pa.id.clone())).await.unwrap();
    assert!(cast(None).await.unwrap().vote.is_none());
    assert_eq!(
        cast(Some(pb.id.clone())).await.unwrap().state,
        Some(VoteState::Counted)
    );
    assert!(cast(None).await.unwrap().vote.is_none());
    assert!(matches!(
        cast(Some(pa.id.clone())).await,
        Err(StoreError::Conflict("vote_limit"))
    ));
    let other = member(store, "voter_two", 40).await;
    linked(&env.pool, &other).await;
    store
        .vote_contest(
            &keys(),
            &sealer,
            &NewVote {
                now: voting,
                week,
                voter: other.id,
                paste_id: Some(&pa.id),
                ip_tag: None,
            },
        )
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar(
        "SELECT id FROM contest_votes WHERE state = 'counted' ORDER BY cast_at DESC LIMIT 1",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        store
            .review_votes(week, &[id], false, &admin(), "same person twice")
            .await
            .unwrap(),
        1
    );
    assert!(matches!(
        store
            .vote_contest(
                &keys(),
                &sealer,
                &NewVote {
                    now: voting,
                    week,
                    voter: other.id,
                    paste_id: Some(&pb.id),
                    ip_tag: None
                }
            )
            .await,
        Err(StoreError::Conflict("vote_limit"))
    ));
}
