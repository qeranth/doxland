use std::collections::HashMap;

use doxland_seal::Domain;
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Keys;
use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::rows::{PasteRow, paste_columns, unlock_all};
use crate::social::badges::{award, revoke_on};
use crate::social::directory::entries_on;
use crate::social::notifications::{Notice, notify};
use crate::social::{
    Badge, CONTEST_LOCK, CONTEST_VOTER, ContestState, Eligibility, EntryState, IdSealer,
    NotificationType, NotifyEvent, SealPlace, SocialKeys, VoteState, Week, active_ban,
    public_paste,
};
use crate::types::{
    InvalidValue, IpHash, Keyset, ModActor, Page, PageRequest, PasteId, PasteMeta, UserId, Username,
};
use crate::validate;

pub const THEMES: [&str; 48] = [
    "rain",
    "night_train",
    "lighthouse",
    "cat",
    "robot",
    "city",
    "garden",
    "space",
    "ocean",
    "mountain",
    "coffee",
    "music",
    "castle",
    "forest",
    "bicycle",
    "map",
    "clock",
    "bridge",
    "snow",
    "fire",
    "owl",
    "ship",
    "desert",
    "market",
    "keyboard",
    "dragon",
    "tree",
    "window",
    "moon",
    "bird",
    "tea",
    "train_station",
    "island",
    "book",
    "storm",
    "lantern",
    "fish",
    "rocket",
    "village",
    "cave",
    "harvest",
    "kite",
    "river",
    "game",
    "mask",
    "friends",
    "home",
    "door",
];
pub const WEEKS_AHEAD: i64 = 5;
pub const THEME_WEEKS_AHEAD: i64 = 4;
pub const ENTRY_AGE: Duration = Duration::days(3);
pub const VOTER_AGE: Duration = Duration::days(14);
pub const CHANGES_MAX: i16 = 3;
pub const SAME_TAG_FREE: i64 = 2;
pub const GALLERY_MAX: i64 = 500;
pub const VOTE_IDS_MAX: usize = 100;
pub const ENTRY_LINES_MAX: usize = 40;

pub fn default_theme(week: Week) -> &'static str {
    let index = usize::from(week.iso_week().saturating_sub(1)) % THEMES.len();
    THEMES[index]
}

pub fn opens_at(week: Week) -> OffsetDateTime {
    week.start()
}

pub fn entry_closes_at(week: Week) -> OffsetDateTime {
    week.start() + Duration::days(5)
}

pub fn voting_closes_at(week: Week) -> OffsetDateTime {
    week.end()
}

pub fn final_at(week: Week) -> OffsetDateTime {
    week.end() + Duration::hours(12)
}

pub fn phase_at(week: Week, now: OffsetDateTime) -> ContestState {
    if now < opens_at(week) {
        ContestState::Scheduled
    } else if now < entry_closes_at(week) {
        ContestState::Entry
    } else if now < voting_closes_at(week) {
        ContestState::Voting
    } else if now < final_at(week) {
        ContestState::Counting
    } else {
        ContestState::Final
    }
}

pub(crate) fn closes_at(week: Week, state: ContestState) -> Option<OffsetDateTime> {
    match state {
        ContestState::Scheduled => Some(opens_at(week)),
        ContestState::Entry => Some(entry_closes_at(week)),
        ContestState::Voting => Some(voting_closes_at(week)),
        ContestState::Counting => Some(final_at(week)),
        ContestState::Final => None,
    }
}

pub(crate) const ENSURE: &str = "INSERT INTO contests (week, theme) SELECT v.week, v.theme \
     FROM unnest($1::date[], $2::text[]) AS v(week, theme) ON CONFLICT (week) DO NOTHING";
pub(crate) const OPEN: &str = "SELECT week, state FROM contests WHERE state <> 'final' AND week <= $1 \
     ORDER BY week";
pub(crate) const SET_STATE: &str =
    "UPDATE contests SET state = $2 WHERE week = $1 AND state <> 'final'";
pub(crate) const ACCEPT: &str = "UPDATE contest_entries e SET state = 'accepted', accepted_at = now() \
     FROM discovery d WHERE e.week = $1 AND e.state = 'pending' AND d.paste_id = e.paste_id \
     RETURNING e.user_id, e.paste_id";
pub(crate) const REJECT: &str = "UPDATE contest_entries e SET state = 'rejected' WHERE e.week = $1 \
     AND e.state IN ('pending', 'accepted') AND NOT EXISTS (SELECT 1 FROM discovery d \
     WHERE d.paste_id = e.paste_id) RETURNING e.user_id, e.paste_id";
pub(crate) const ACCEPTED_ENTRANTS: &str =
    "SELECT user_id, paste_id FROM contest_entries WHERE week = $1 AND state = 'accepted'";
pub(crate) const LOCK_CONTEST: &str =
    "SELECT theme, state FROM contests WHERE week = $1 FOR UPDATE";
pub(crate) const CONTEST_ROW: &str =
    "SELECT theme, state, finalized_at FROM contests WHERE week = $1";
pub(crate) const VOTES_FOR_REVIEW: &str = "SELECT id, voter_sealed, state FROM contest_votes \
     WHERE week = $1 AND state <> 'void' ORDER BY id";
pub(crate) const VOID_VOTE: &str = "UPDATE contest_votes SET state = 'void' WHERE id = ANY($1)";
pub(crate) const TALLY: &str = "UPDATE contest_entries e SET votes = COALESCE((SELECT count(*) \
     FROM contest_votes v WHERE v.week = e.week AND v.paste_id = e.paste_id \
     AND v.state = 'counted'), 0) WHERE e.week = $1 AND e.state = 'accepted'";
pub(crate) const PLACES: &str = "WITH r AS (SELECT paste_id, row_number() OVER (ORDER BY votes DESC, \
     accepted_at, paste_id)::int2 AS place FROM contest_entries WHERE week = $1 AND state = 'accepted') \
     UPDATE contest_entries e SET place = r.place FROM r WHERE e.week = $1 AND e.paste_id = r.paste_id \
     RETURNING e.user_id, e.paste_id, e.place";
pub(crate) const FINALIZE: &str = "UPDATE contests SET state = 'final', finalized_at = now() \
     WHERE week = $1 AND state <> 'final'";
pub(crate) const CLEAR_IP_TAGS: &str = "UPDATE contest_votes SET ip_tag = NULL WHERE week = $1";
pub(crate) const OLD_VOTES: &str = "SELECT week FROM contests WHERE state = 'final' \
     AND finalized_at <= now() - interval '30 days' AND EXISTS (SELECT 1 FROM contest_votes v \
     WHERE v.week = contests.week) ORDER BY week LIMIT 10";
pub(crate) const DROP_VOTES: &str = "DELETE FROM contest_votes WHERE week = $1";
pub(crate) const ENTRY_ROW: &str = "SELECT paste_id, state FROM contest_entries WHERE week = $1 \
     AND user_id = $2 AND state IN ('pending', 'accepted')";
pub(crate) const CHANGES: &str =
    "SELECT changes FROM contest_entry_changes WHERE week = $1 AND user_id = $2";
pub(crate) const ANY_ENTRY: &str =
    "SELECT EXISTS (SELECT 1 FROM contest_entries WHERE week = $1 AND user_id = $2)";
pub(crate) const BUMP_CHANGES: &str = "INSERT INTO contest_entry_changes AS c (week, user_id, changes) \
     VALUES ($1, $2, 1) ON CONFLICT (week, user_id) DO UPDATE SET changes = c.changes + 1";
pub(crate) const ENTRANT: &str = concat!(
    "SELECT d.joined_at, d.state = 'active', ",
    active_ban!("d.user_id"),
    " FROM user_directory d WHERE d.user_id = $1"
);
pub(crate) const ENTRY_PASTE: &str = concat!(
    "SELECT p.owner_id, p.created_at, p.status, (",
    public_paste!("p"),
    ") AS public_class, p.line_count, EXISTS (SELECT 1 FROM discovery d WHERE d.paste_id = p.id) \
     FROM pastes p WHERE p.id = $1 FOR SHARE"
);
pub(crate) const INSERT_ENTRY: &str = "INSERT INTO contest_entries (week, paste_id, user_id, state, \
     accepted_at) VALUES ($1, $2, $3, $4, CASE WHEN $4 = 'accepted' THEN now() END) \
     ON CONFLICT (week, paste_id) DO UPDATE SET state = EXCLUDED.state, user_id = EXCLUDED.user_id, \
     accepted_at = EXCLUDED.accepted_at, entered_at = now(), votes = 0, place = NULL";
pub(crate) const WITHDRAW: &str = "UPDATE contest_entries SET state = 'withdrawn' WHERE week = $1 \
     AND user_id = $2 AND state IN ('pending', 'accepted')";
pub(crate) const VOTER: &str = concat!(
    "SELECT d.joined_at, d.state = 'active', ",
    active_ban!("d.user_id"),
    ", EXISTS (SELECT 1 FROM discovery x WHERE x.owner_id = d.user_id AND (SELECT count(DISTINCT \
     r.reactor_tag) FROM paste_reactions r WHERE r.paste_id = x.paste_id AND r.weight > 0) >= 3), \
     (SELECT count(DISTINCT (c.created_at AT TIME ZONE 'UTC')::date) FROM comments c \
     JOIN pastes p ON p.id = c.paste_id WHERE c.author_id = d.user_id AND c.status = 'visible' AND ",
    public_paste!("p"),
    ") >= 3, EXISTS (SELECT 1 FROM user_ranks u WHERE u.user_id = d.user_id AND u.rank <> 'none'), \
     EXISTS (SELECT 1 FROM notification_prefs n WHERE n.user_id = d.user_id AND n.telegram_linked) \
     FROM user_directory d WHERE d.user_id = $1"
);
pub(crate) const VOTE_BY_TAG: &str = "SELECT id, paste_id, state, changes FROM contest_votes \
     WHERE week = $1 AND vote_tag = ANY($2) FOR UPDATE";
pub(crate) const ENTRY_OF: &str =
    "SELECT user_id, state FROM contest_entries WHERE week = $1 AND paste_id = $2";
pub(crate) const SAME_TAG: &str = "SELECT count(*) FROM contest_votes WHERE week = $1 AND ip_tag = $2 \
     AND state <> 'void'";
pub(crate) const INSERT_VOTE: &str = "INSERT INTO contest_votes (id, week, vote_tag, voter_sealed, tag_v, \
     paste_id, state, ip_tag) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";
pub(crate) const CHANGE_VOTE: &str = "UPDATE contest_votes SET paste_id = $2, state = $3, \
     changes = changes + 1, cast_at = now() WHERE id = $1";
pub(crate) const WITHDRAW_VOTE: &str =
    "UPDATE contest_votes SET state = 'void', changes = changes + 1 WHERE id = $1";
pub(crate) const GALLERY: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", e.votes, e.place, e.state AS entry_state FROM contest_entries e \
     JOIN pastes p ON p.id = e.paste_id WHERE e.week = $1 AND (e.state = 'accepted' \
     OR (e.state IN ('rejected', 'disqualified') AND e.place IS NOT NULL AND $2)) \
     ORDER BY e.accepted_at, e.paste_id LIMIT $3"
);
pub(crate) const ALL_ENTRIES: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", e.votes, e.place, e.state AS entry_state FROM contest_entries e \
     JOIN pastes p ON p.id = e.paste_id WHERE e.week = $1 ORDER BY e.entered_at, e.paste_id LIMIT $2"
);
pub(crate) const ACCEPTED_COUNT: &str =
    "SELECT count(*) FROM contest_entries WHERE week = $1 AND state = 'accepted'";
pub(crate) const MY_VOTE: &str =
    "SELECT paste_id FROM contest_votes WHERE week = $1 AND vote_tag = ANY($2) AND state <> 'void'";
pub(crate) const HELD: &str = "SELECT id, voter_sealed, paste_id, ip_tag, cast_at FROM contest_votes \
     WHERE week = $1 AND state = 'held' ORDER BY cast_at, id LIMIT 1000";
pub(crate) const LIST: &str = "SELECT c.week, c.theme, c.state, (SELECT count(*) FROM contest_entries e \
     WHERE e.week = c.week AND e.state = 'accepted') FROM contests c WHERE c.week <= $1 \
     AND ($2::date IS NULL OR c.week < $2) ORDER BY c.week DESC LIMIT $3";
pub(crate) const SET_THEME: &str =
    "UPDATE contests SET theme = $2, theme_set_by = $3 WHERE week = $1 AND state = 'scheduled'";
pub(crate) const SET_ENTRY_STATE: &str = "UPDATE contest_entries SET state = $3 WHERE week = $1 \
     AND paste_id = $2 RETURNING user_id";
pub(crate) const VOTE_ACTION: &str = "UPDATE contest_votes SET state = $3, \
     changes = CASE WHEN $3 = 'void' THEN 3 ELSE changes END WHERE week = $1 \
     AND id = ANY($2) AND state = $4";
pub(crate) const OTHER_ENTRY: &str = "SELECT EXISTS (SELECT 1 FROM contest_entries WHERE user_id = $1 \
     AND state = 'accepted' AND NOT (week = $2 AND paste_id = $3))";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContestEntry {
    pub paste: PasteMeta,
    pub state: EntryState,
    pub votes: Option<i32>,
    pub place: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContestMine {
    pub entry: Option<(PasteId, EntryState)>,
    pub vote: Option<PasteId>,
    pub can_enter: bool,
    pub can_vote: bool,
    pub reason: Option<Eligibility>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contest {
    pub week: Week,
    pub theme: String,
    pub state: ContestState,
    pub entries: Vec<ContestEntry>,
    pub mine: Option<ContestMine>,
    pub accepted: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContestSummary {
    pub week: Week,
    pub theme: String,
    pub state: ContestState,
    pub accepted: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldVote {
    pub id: Uuid,
    pub voter_id: UserId,
    pub username: Option<Username>,
    pub paste_id: PasteId,
    pub group: u32,
    pub cast_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModContest {
    pub contest: Contest,
    pub held: Vec<HeldVote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryOutcome {
    pub state: EntryState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoteOutcome {
    pub vote: Option<PasteId>,
    pub state: Option<VoteState>,
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    votes: i32,
    place: Option<i16>,
    entry_state: String,
}

fn voter_place(vote: Uuid) -> String {
    vote.hyphenated().to_string()
}

fn sealed_place(row: &str) -> SealPlace<'_> {
    SealPlace {
        purpose: CONTEST_VOTER,
        table: "core.contest_votes",
        column: "voter_sealed",
        row,
        version: 0,
    }
}

fn state_of(text: &str) -> StoreResult<ContestState> {
    ContestState::parse(text).map_err(|_| db::corrupt_row("contest state"))
}

fn entry_state(text: &str) -> StoreResult<EntryState> {
    EntryState::parse(text).map_err(|_| db::corrupt_row("entry state"))
}

fn closed(state: ContestState) -> StoreError {
    match state {
        ContestState::Final => StoreError::Conflict("contest_final"),
        _ => StoreError::Conflict("contest_closed"),
    }
}

async fn lock_week(conn: &mut PgConnection, week: Week) -> StoreResult<(String, ContestState)> {
    db::xact_lock(conn, CONTEST_LOCK, week_key(week)).await?;
    let row: Option<(String, String)> = sqlx::query_as(LOCK_CONTEST)
        .bind(week.monday())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (theme, state) = row.ok_or(StoreError::NotFound)?;
    Ok((theme, state_of(&state)?))
}

fn week_key(week: Week) -> i32 {
    week.monday().to_julian_day()
}

async fn notify_entrant(
    conn: &mut PgConnection,
    user: UserId,
    paste_id: &str,
    week: Week,
    event: NotifyEvent,
    place: Option<i16>,
) -> StoreResult<()> {
    let mut notice = Notice::new(user, NotificationType::Contest);
    notice.paste_id = Some(paste_id.to_owned());
    notice.week = Some(week);
    notice.event = Some(event);
    notice.place = place;
    notify(conn, notice).await?;
    Ok(())
}

async fn settle_entries(conn: &mut PgConnection, week: Week) -> StoreResult<()> {
    let accepted: Vec<(Uuid, String)> = sqlx::query_as(ACCEPT)
        .bind(week.monday())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (user, paste) in accepted {
        award(conn, UserId(user), Badge::ContestEntrant).await?;
        notify_entrant(
            conn,
            UserId(user),
            &paste,
            week,
            NotifyEvent::Accepted,
            None,
        )
        .await?;
    }
    let rejected: Vec<(Uuid, String)> = sqlx::query_as(REJECT)
        .bind(week.monday())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (user, paste) in rejected {
        notify_entrant(conn, UserId(user), &paste, week, NotifyEvent::Refused, None).await?;
    }
    Ok(())
}

pub(crate) async fn tick(store: &Store, now: OffsetDateTime) -> StoreResult<Vec<Week>> {
    let current = Week::containing(now);
    let mut weeks = Vec::new();
    let mut themes = Vec::new();
    let mut week = current;
    for _ in 0..=WEEKS_AHEAD {
        weeks.push(week.monday());
        themes.push(default_theme(week));
        week = week.next();
    }
    let mut conn = store.acquire().await?;
    sqlx::query(ENSURE)
        .bind(&weeks)
        .bind(&themes)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let open: Vec<(Date, String)> = sqlx::query_as(OPEN)
        .bind(current.monday())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let mut due = Vec::new();
    for (monday, stored) in open {
        let week = Week::from_monday(monday).map_err(|_| db::corrupt_row("week"))?;
        let stored = state_of(&stored)?;
        let target = phase_at(week, now);
        let mut tx = store.begin().await?;
        lock_week(&mut tx, week).await?;
        if stored <= ContestState::Voting && target >= ContestState::Entry {
            settle_entries(&mut tx, week).await?;
        }
        let next = target.min(ContestState::Counting);
        if target == ContestState::Final {
            due.push(week);
        }
        if next != stored {
            sqlx::query(SET_STATE)
                .bind(week.monday())
                .bind(next.as_str())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            if next == ContestState::Voting {
                crate::live::contest_event(&mut tx, crate::live::EventKind::ContestVoting, week)
                    .await?;
                let entrants: Vec<(Uuid, String)> = sqlx::query_as(ACCEPTED_ENTRANTS)
                    .bind(week.monday())
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                for (user, paste) in entrants {
                    notify_entrant(
                        &mut tx,
                        UserId(user),
                        &paste,
                        week,
                        NotifyEvent::Voting,
                        None,
                    )
                    .await?;
                }
            }
        }
        tx.commit().await.map_err(db::db)?;
    }
    let mut conn = store.acquire().await?;
    let old: Vec<Date> = sqlx::query_scalar(OLD_VOTES)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    for monday in old {
        let week = Week::from_monday(monday).map_err(|_| db::corrupt_row("week"))?;
        let mut tx = store.begin().await?;
        sqlx::query(DROP_VOTES)
            .bind(monday)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        crate::keys::shred(&mut tx, Domain::CONTEST, &[&week.day()]).await?;
        tx.commit().await.map_err(db::db)?;
    }
    Ok(due)
}

pub(crate) async fn finalize(
    store: &Store,
    week: Week,
    sealer: &IdSealer,
    now: OffsetDateTime,
) -> StoreResult<bool> {
    let mut tx = store.begin().await?;
    let (_, state) = lock_week(&mut tx, week).await?;
    if state == ContestState::Final || phase_at(week, now) != ContestState::Final {
        return Ok(false);
    }
    let ballots: Vec<(Uuid, Vec<u8>, String)> = sqlx::query_as(VOTES_FOR_REVIEW)
        .bind(week.monday())
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut voters = Vec::with_capacity(ballots.len());
    for (id, sealed, _) in &ballots {
        let row = voter_place(*id);
        voters.push((*id, UserId(sealer.open(&sealed_place(&row), sealed)?)));
    }
    let users: Vec<UserId> = voters.iter().map(|(_, user)| *user).collect();
    let mut known = HashMap::new();
    for chunk in users.chunks(crate::social::directory::DIRECTORY_LOOKUP_MAX) {
        known.extend(entries_on(&mut tx, chunk).await?);
    }
    let gone: Vec<Uuid> = voters
        .iter()
        .filter(|(_, user)| !known.contains_key(user))
        .map(|(id, _)| *id)
        .collect();
    sqlx::query(VOID_VOTE)
        .bind(&gone)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    sqlx::query(TALLY)
        .bind(week.monday())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let places: Vec<(Uuid, String, i16)> = sqlx::query_as(PLACES)
        .bind(week.monday())
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for (user, paste, place) in &places {
        let user = UserId(*user);
        match place {
            1 => {
                award(&mut tx, user, Badge::ContestWinner).await?;
            }
            2 | 3 => {
                award(&mut tx, user, Badge::ContestPodium).await?;
            }
            _ => {}
        }
        notify_entrant(&mut tx, user, paste, week, NotifyEvent::Place, Some(*place)).await?;
    }
    sqlx::query(FINALIZE)
        .bind(week.monday())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    crate::live::contest_event(&mut tx, crate::live::EventKind::ContestResults, week).await?;
    sqlx::query(CLEAR_IP_TAGS)
        .bind(week.monday())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_contest_votes_total", "state" => "void")
        .increment(u64::try_from(gone.len()).unwrap_or(0));
    Ok(true)
}

fn entry_of(row: EntryRow, finished: bool) -> StoreResult<ContestEntry> {
    Ok(ContestEntry {
        state: entry_state(&row.entry_state)?,
        votes: finished.then_some(row.votes),
        place: if finished { row.place } else { None },
        paste: row.paste.into_meta()?,
    })
}

pub(crate) fn gallery_key(seed: &[u8], week: Week, id: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"doxland-gallery-v1\0");
    hasher.update(week.day().as_bytes());
    hasher.update(&[0]);
    hasher.update(seed);
    hasher.update(&[0]);
    hasher.update(id.as_bytes());
    *hasher.finalize().as_bytes()
}

pub(crate) fn gallery_order(entries: &mut [ContestEntry], seed: &[u8], week: Week) {
    entries.sort_by_cached_key(|entry| gallery_key(seed, week, entry.paste.id.as_str()));
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VoterFacts {
    joined_at: OffsetDateTime,
    active: bool,
    banned: bool,
    reacted: bool,
    commented: bool,
    paid: bool,
    linked: bool,
}

async fn voter_facts(conn: &mut PgConnection, user: UserId) -> StoreResult<Option<VoterFacts>> {
    type Row = (OffsetDateTime, bool, bool, bool, bool, bool, bool);
    let row: Option<Row> = sqlx::query_as(VOTER)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(row.map(
        |(joined_at, active, banned, reacted, commented, paid, linked)| VoterFacts {
            joined_at,
            active,
            banned,
            reacted,
            commented,
            paid,
            linked,
        },
    ))
}

pub(crate) fn voter_reason(facts: Option<VoterFacts>, week: Week) -> Option<Eligibility> {
    let Some(facts) = facts else {
        return Some(Eligibility::Account);
    };
    if facts.banned || !facts.active {
        return Some(Eligibility::Banned);
    }
    if facts.joined_at > entry_closes_at(week) - VOTER_AGE {
        return Some(Eligibility::Age);
    }
    if !(facts.reacted || facts.commented || facts.paid || facts.linked) {
        return Some(Eligibility::Activity);
    }
    None
}

async fn entrant_reason(
    conn: &mut PgConnection,
    user: UserId,
    now: OffsetDateTime,
) -> StoreResult<Option<Eligibility>> {
    let row: Option<(OffsetDateTime, bool, bool)> = sqlx::query_as(ENTRANT)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(match row {
        None => Some(Eligibility::Account),
        Some((_, active, banned)) if banned || !active => Some(Eligibility::Banned),
        Some((joined, _, _)) if joined > now - ENTRY_AGE => Some(Eligibility::Age),
        Some(_) => None,
    })
}

async fn same_tag(conn: &mut PgConnection, week: Week, ip_tag: Option<IpHash>) -> StoreResult<i64> {
    match ip_tag {
        Some(tag) => sqlx::query_scalar(SAME_TAG)
            .bind(week.monday())
            .bind(tag.0.as_slice())
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db),
        None => Ok(0),
    }
}

fn vote_tags(keys: &SocialKeys, week: Week, voter: UserId) -> Vec<Vec<u8>> {
    keys.all()
        .iter()
        .map(|k| k.vote(week, voter).to_vec())
        .collect()
}

pub(crate) struct ContestRead<'a> {
    pub(crate) week: Week,
    pub(crate) viewer: Option<UserId>,
    pub(crate) seed: &'a [u8],
    pub(crate) staff_view: bool,
    pub(crate) now: OffsetDateTime,
}

pub(crate) async fn read_contest(
    conn: &mut PgConnection,
    store_keys: &Keys,
    keys: Option<&SocialKeys>,
    read: ContestRead<'_>,
) -> StoreResult<Contest> {
    let ContestRead {
        week,
        viewer,
        seed,
        staff_view,
        now,
    } = read;
    let row: Option<(String, String, Option<OffsetDateTime>)> = sqlx::query_as(CONTEST_ROW)
        .bind(week.monday())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (theme, state, _) = row.ok_or(StoreError::NotFound)?;
    let state = state_of(&state)?;
    let finished = state == ContestState::Final;
    let rows: Vec<EntryRow> = if staff_view {
        sqlx::query_as(ALL_ENTRIES)
            .bind(week.monday())
            .bind(GALLERY_MAX)
            .fetch_all(&mut *conn)
            .await
    } else {
        sqlx::query_as(GALLERY)
            .bind(week.monday())
            .bind(finished)
            .bind(GALLERY_MAX)
            .fetch_all(&mut *conn)
            .await
    }
    .map_err(db::db)?;
    let mut rows = rows;
    unlock_all(store_keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(entry_of(row, finished || staff_view)?);
    }
    if finished {
        entries.sort_by_key(|entry| (entry.place.unwrap_or(i16::MAX), entry.paste.created_at));
    } else if !staff_view {
        gallery_order(&mut entries, seed, week);
    }
    let accepted: i64 = sqlx::query_scalar(ACCEPTED_COUNT)
        .bind(week.monday())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let mine = match viewer.zip(keys) {
        None => None,
        Some((user, keys)) => Some(mine_of(conn, keys, week, state, user, now).await?),
    };
    Ok(Contest {
        week,
        theme,
        state,
        entries,
        mine,
        accepted,
    })
}

async fn mine_of(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    week: Week,
    state: ContestState,
    user: UserId,
    now: OffsetDateTime,
) -> StoreResult<ContestMine> {
    let entry: Option<(String, String)> = sqlx::query_as(ENTRY_ROW)
        .bind(week.monday())
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let entry = match entry {
        Some((paste, entry)) => Some((
            PasteId::parse(&paste).map_err(|_| db::corrupt_row("paste id"))?,
            entry_state(&entry)?,
        )),
        None => None,
    };
    let vote: Option<String> = sqlx::query_scalar(MY_VOTE)
        .bind(week.monday())
        .bind(vote_tags(keys, week, user))
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let vote = vote
        .map(|id| PasteId::parse(&id).map_err(|_| db::corrupt_row("paste id")))
        .transpose()?;
    let (can_enter, can_vote, reason) = match state {
        ContestState::Entry => {
            let reason = entrant_reason(conn, user, now).await?;
            (reason.is_none() && entry.is_none(), false, reason)
        }
        ContestState::Voting => {
            let reason = voter_reason(voter_facts(conn, user).await?, week);
            (false, reason.is_none(), reason)
        }
        _ => (false, false, None),
    };
    Ok(ContestMine {
        entry,
        vote,
        can_enter,
        can_vote,
        reason,
    })
}

type PasteFacts = (Option<Uuid>, OffsetDateTime, String, bool, i32, bool);

async fn entry_paste(conn: &mut PgConnection, entry: &NewEntry<'_>) -> StoreResult<bool> {
    let paste: Option<PasteFacts> = sqlx::query_as(ENTRY_PASTE)
        .bind(entry.paste_id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((owner, created_at, status, public_class, lines, listed)) = paste else {
        return Err(StoreError::NotFound);
    };
    let field = |code| StoreError::Field {
        field: "paste_id",
        code,
    };
    if owner != Some(entry.user.0) {
        return Err(field("not_owner"));
    }
    if status != "active" || !public_class {
        return Err(field("entry_not_public"));
    }
    if created_at < opens_at(entry.week) || created_at >= entry_closes_at(entry.week) {
        return Err(field("entry_too_old"));
    }
    if !entry.fits || usize::try_from(lines).unwrap_or(usize::MAX) > ENTRY_LINES_MAX {
        return Err(field("entry_too_large"));
    }
    Ok(listed)
}

type Existing = (Uuid, String, String, i16);
type HeldRow = (Uuid, Vec<u8>, String, Option<Vec<u8>>, OffsetDateTime);

fn held_state(same: i64) -> VoteState {
    if same >= SAME_TAG_FREE {
        VoteState::Held
    } else {
        VoteState::Counted
    }
}

async fn votable(
    conn: &mut PgConnection,
    week: Week,
    voter: UserId,
    paste: &PasteId,
) -> StoreResult<()> {
    let entry: Option<(Uuid, String)> = sqlx::query_as(ENTRY_OF)
        .bind(week.monday())
        .bind(paste.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match entry {
        Some((owner, _)) if owner == voter.0 => Err(StoreError::Field {
            field: "paste_id",
            code: "own_entry",
        }),
        Some((_, entry)) if entry == EntryState::Accepted.as_str() => Ok(()),
        _ => Err(StoreError::Field {
            field: "paste_id",
            code: "not_an_entry",
        }),
    }
}

async fn cast(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    sealer: &IdSealer,
    vote: &NewVote<'_>,
    existing: Option<Existing>,
) -> StoreResult<VoteOutcome> {
    let (week, voter, paste_id, ip_tag) = (vote.week, vote.voter, vote.paste_id, vote.ip_tag);
    Ok(match (existing, paste_id) {
        (Some((_, current, state, _)), Some(paste))
            if current == paste.as_str() && state != VoteState::Void.as_str() =>
        {
            VoteOutcome {
                vote: Some(paste.clone()),
                state: Some(VoteState::parse(&state).map_err(|_| db::corrupt_row("vote state"))?),
            }
        }
        (Some((_, _, state, _)), None) if state == VoteState::Void.as_str() => VoteOutcome {
            vote: None,
            state: None,
        },
        (Some((_, _, _, changes)), _) if changes >= CHANGES_MAX => {
            return Err(StoreError::Conflict("vote_limit"));
        }
        (Some((id, _, state, _)), Some(paste)) => {
            let state = if state == VoteState::Void.as_str() {
                held_state(same_tag(&mut *conn, week, ip_tag).await?)
            } else {
                VoteState::parse(&state).map_err(|_| db::corrupt_row("vote state"))?
            };
            sqlx::query(CHANGE_VOTE)
                .bind(id)
                .bind(paste.as_str())
                .bind(state.as_str())
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            VoteOutcome {
                vote: Some(paste.clone()),
                state: Some(state),
            }
        }
        (Some((id, _, _, _)), None) => {
            sqlx::query(WITHDRAW_VOTE)
                .bind(id)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            VoteOutcome {
                vote: None,
                state: None,
            }
        }
        (None, None) => VoteOutcome {
            vote: None,
            state: None,
        },
        (None, Some(paste)) => {
            let state = held_state(same_tag(&mut *conn, week, ip_tag).await?);
            let id = Uuid::now_v7();
            let row = voter_place(id);
            let record = sealer.seal(&sealed_place(&row), voter.0)?;
            let current = keys.current();
            sqlx::query(INSERT_VOTE)
                .bind(id)
                .bind(week.monday())
                .bind(current.vote(week, voter).as_slice())
                .bind(&record)
                .bind(current.tag_v())
                .bind(paste.as_str())
                .bind(state.as_str())
                .bind(ip_tag.map(|tag| tag.0.to_vec()))
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            metrics::counter!("doxland_core_contest_votes_total", "state" => state.as_str())
                .increment(1);
            VoteOutcome {
                vote: Some(paste.clone()),
                state: Some(state),
            }
        }
    })
}

#[derive(Debug)]
pub struct NewVote<'a> {
    pub now: OffsetDateTime,
    pub week: Week,
    pub voter: UserId,
    pub paste_id: Option<&'a PasteId>,
    pub ip_tag: Option<IpHash>,
}

#[derive(Debug)]
pub struct NewEntry<'a> {
    pub now: OffsetDateTime,
    pub week: Week,
    pub user: UserId,
    pub paste_id: &'a PasteId,
    pub fits: bool,
}

impl Store {
    pub async fn contest_tick(&self, now: OffsetDateTime) -> StoreResult<Vec<Week>> {
        self.timed("contest_tick", tick(self, now)).await
    }

    pub async fn finalize_contest(
        &self,
        week: Week,
        sealer: &IdSealer,
        now: OffsetDateTime,
    ) -> StoreResult<bool> {
        self.timed("finalize_contest", finalize(self, week, sealer, now))
            .await
    }

    pub async fn contest(
        &self,
        keys: Option<&SocialKeys>,
        week: Week,
        viewer: Option<UserId>,
        seed: &[u8],
        now: OffsetDateTime,
    ) -> StoreResult<Contest> {
        self.timed("contest", async {
            let mut conn = self.acquire().await?;
            read_contest(
                &mut conn,
                self.keys(),
                keys,
                ContestRead {
                    week,
                    viewer,
                    seed,
                    staff_view: false,
                    now,
                },
            )
            .await
        })
        .await
    }

    pub async fn contests(
        &self,
        now: OffsetDateTime,
        page: &PageRequest,
    ) -> StoreResult<Page<ContestSummary>> {
        self.timed("contests", async {
            let limit = db::limit(page.limit);
            let before = match &page.after {
                Some(keyset) => Some(
                    Week::from_monday(keyset.at.date())
                        .map_err(|_| InvalidValue("cursor"))?
                        .monday(),
                ),
                None => None,
            };
            let mut conn = self.acquire().await?;
            let rows: Vec<(Date, String, String, i64)> = sqlx::query_as(LIST)
                .bind(Week::containing(now).monday())
                .bind(before)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let mut items = Vec::with_capacity(rows.len());
            for (monday, theme, state, accepted) in rows {
                items.push(ContestSummary {
                    week: Week::from_monday(monday).map_err(|_| db::corrupt_row("week"))?,
                    theme,
                    state: state_of(&state)?,
                    accepted,
                });
            }
            Ok(db::page(items, limit, |s: &ContestSummary| Keyset {
                at: s.week.start(),
                id: s.week.day(),
            }))
        })
        .await
    }

    pub async fn enter_contest(&self, entry: &NewEntry<'_>) -> StoreResult<EntryOutcome> {
        self.timed("enter_contest", async {
            let now = entry.now;
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, entry.week).await?;
            if phase_at(entry.week, now) != ContestState::Entry || state == ContestState::Final {
                return Err(closed(state));
            }
            if let Some(reason) = entrant_reason(&mut tx, entry.user, now).await? {
                return Err(StoreError::NotEligible(reason.as_str()));
            }
            let existing: Option<(String, String)> = sqlx::query_as(ENTRY_ROW)
                .bind(entry.week.monday())
                .bind(entry.user.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            if existing.is_some() {
                return Err(StoreError::Conflict("entry_exists"));
            }
            let changes: Option<i16> = sqlx::query_scalar(CHANGES)
                .bind(entry.week.monday())
                .bind(entry.user.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let entered_before: bool = sqlx::query_scalar(ANY_ENTRY)
                .bind(entry.week.monday())
                .bind(entry.user.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if entered_before && changes.unwrap_or(0) >= CHANGES_MAX {
                return Err(StoreError::Conflict("entry_limit"));
            }
            let listed = entry_paste(&mut tx, entry).await?;
            if entered_before {
                sqlx::query(BUMP_CHANGES)
                    .bind(entry.week.monday())
                    .bind(entry.user.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
            }
            let state = if listed {
                EntryState::Accepted
            } else {
                EntryState::Pending
            };
            let inserted = sqlx::query(INSERT_ENTRY)
                .bind(entry.week.monday())
                .bind(entry.paste_id.as_str())
                .bind(entry.user.0)
                .bind(state.as_str())
                .execute(&mut *tx)
                .await;
            match inserted {
                Ok(_) => {}
                Err(error) if db::unique_violation(&error, &["contest_entries_one"]) => {
                    return Err(StoreError::Conflict("entry_exists"));
                }
                Err(error) => return Err(db::db(error)),
            }
            if state == EntryState::Accepted {
                award(&mut tx, entry.user, Badge::ContestEntrant).await?;
                notify_entrant(
                    &mut tx,
                    entry.user,
                    entry.paste_id.as_str(),
                    entry.week,
                    NotifyEvent::Accepted,
                    None,
                )
                .await?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(EntryOutcome { state })
        })
        .await
    }

    pub async fn withdraw_entry(
        &self,
        week: Week,
        user: UserId,
        now: OffsetDateTime,
    ) -> StoreResult<()> {
        self.timed("withdraw_entry", async {
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, week).await?;
            if phase_at(week, now) != ContestState::Entry || state == ContestState::Final {
                return Err(closed(state));
            }
            let done = sqlx::query(WITHDRAW)
                .bind(week.monday())
                .bind(user.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            if done.rows_affected() == 0 {
                return Err(StoreError::NotFound);
            }
            tx.commit().await.map_err(db::db)?;
            Ok(())
        })
        .await
    }

    pub async fn vote_contest(
        &self,
        keys: &SocialKeys,
        sealer: &IdSealer,
        vote: &NewVote<'_>,
    ) -> StoreResult<VoteOutcome> {
        self.timed("vote_contest", async {
            let (week, voter, paste_id) = (vote.week, vote.voter, vote.paste_id);
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, week).await?;
            if phase_at(week, vote.now) != ContestState::Voting || state == ContestState::Final {
                return Err(match state {
                    ContestState::Final => StoreError::Conflict("contest_final"),
                    _ => StoreError::Conflict("vote_closed"),
                });
            }
            if let Some(reason) = voter_reason(voter_facts(&mut tx, voter).await?, week) {
                return Err(StoreError::NotEligible(reason.as_str()));
            }
            if let Some(paste) = paste_id {
                votable(&mut tx, week, voter, paste).await?;
            }
            let tags = vote_tags(keys, week, voter);
            let existing: Option<Existing> = sqlx::query_as(VOTE_BY_TAG)
                .bind(week.monday())
                .bind(&tags)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let outcome = cast(&mut tx, keys, sealer, vote, existing).await?;
            tx.commit().await.map_err(db::db)?;
            Ok(outcome)
        })
        .await
    }

    pub async fn mod_contest(
        &self,
        keys: &SocialKeys,
        sealer: &IdSealer,
        week: Week,
        now: OffsetDateTime,
    ) -> StoreResult<ModContest> {
        self.timed("mod_contest", async {
            let mut conn = self.acquire().await?;
            let contest = read_contest(
                &mut conn,
                self.keys(),
                Some(keys),
                ContestRead {
                    week,
                    viewer: None,
                    seed: &[],
                    staff_view: true,
                    now,
                },
            )
            .await?;
            let rows: Vec<HeldRow> = sqlx::query_as(HELD)
                .bind(week.monday())
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let mut groups: Vec<Vec<u8>> = Vec::new();
            let mut opened = Vec::with_capacity(rows.len());
            for (id, sealed, paste, tag, cast_at) in rows {
                let row = voter_place(id);
                let voter = UserId(sealer.open(&sealed_place(&row), &sealed)?);
                let tag = tag.unwrap_or_default();
                let group = groups
                    .iter()
                    .position(|known| *known == tag)
                    .unwrap_or_else(|| {
                        groups.push(tag);
                        groups.len() - 1
                    });
                opened.push((
                    id,
                    voter,
                    paste,
                    u32::try_from(group + 1).unwrap_or(u32::MAX),
                    cast_at,
                ));
            }
            let voters: Vec<UserId> = opened.iter().map(|(_, voter, _, _, _)| *voter).collect();
            let mut names = HashMap::new();
            for chunk in voters.chunks(crate::social::directory::DIRECTORY_LOOKUP_MAX) {
                names.extend(entries_on(&mut conn, chunk).await?);
            }
            let mut held = Vec::with_capacity(opened.len());
            for (id, voter, paste, group, cast_at) in opened {
                held.push(HeldVote {
                    id,
                    voter_id: voter,
                    username: names.get(&voter).map(|e| e.username.clone()),
                    paste_id: PasteId::parse(&paste).map_err(|_| db::corrupt_row("paste id"))?,
                    group,
                    cast_at,
                });
            }
            Ok(ModContest { contest, held })
        })
        .await
    }

    pub async fn set_contest_theme(
        &self,
        week: Week,
        theme: &str,
        actor: &ModActor,
        reason: &str,
        now: OffsetDateTime,
    ) -> StoreResult<()> {
        self.timed("set_contest_theme", async {
            validate::staff(actor)?;
            let reason = validate::reason(reason)?;
            if !THEMES.contains(&theme) {
                return Err(StoreError::Field {
                    field: "theme",
                    code: "invalid",
                });
            }
            if week.start() > Week::containing(now).start() + Duration::weeks(THEME_WEEKS_AHEAD) {
                return Err(StoreError::Field {
                    field: "week",
                    code: "invalid",
                });
            }
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, week).await?;
            if state != ContestState::Scheduled || phase_at(week, now) != ContestState::Scheduled {
                return Err(StoreError::Conflict("contest_started"));
            }
            sqlx::query(SET_THEME)
                .bind(week.monday())
                .bind(theme)
                .bind(actor.id.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            audit::append(
                &self.keys,
                &mut tx,
                actor,
                Entry {
                    action: "contest.theme",
                    target_type: "contest",
                    target_id: &week.day(),
                    reason,
                    details: json!({"theme": theme}),
                },
            )
            .await?;
            tx.commit().await.map_err(db::db)?;
            Ok(())
        })
        .await
    }

    pub async fn judge_entry(
        &self,
        week: Week,
        paste_id: &PasteId,
        disqualify: bool,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<()> {
        self.timed("judge_entry", async {
            validate::staff(actor)?;
            let reason = validate::reason(reason)?;
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, week).await?;
            if state == ContestState::Final {
                return Err(StoreError::Conflict("contest_final"));
            }
            let entry: Option<(Uuid, String)> = sqlx::query_as(ENTRY_OF)
                .bind(week.monday())
                .bind(paste_id.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let (user, current) = entry.ok_or(StoreError::NotFound)?;
            let current = entry_state(&current)?;
            let next = if disqualify {
                if current == EntryState::Disqualified {
                    return Err(StoreError::Conflict("invalid_transition"));
                }
                EntryState::Disqualified
            } else {
                if current != EntryState::Disqualified {
                    return Err(StoreError::Conflict("invalid_transition"));
                }
                let listed: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM discovery WHERE paste_id = $1)",
                )
                .bind(paste_id.as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
                if listed {
                    EntryState::Accepted
                } else {
                    EntryState::Rejected
                }
            };
            let set = sqlx::query(SET_ENTRY_STATE)
                .bind(week.monday())
                .bind(paste_id.as_str())
                .bind(next.as_str())
                .execute(&mut *tx)
                .await;
            match set {
                Ok(_) => {}
                Err(error) if db::unique_violation(&error, &["contest_entries_one"]) => {
                    return Err(StoreError::Conflict("entry_exists"));
                }
                Err(error) => return Err(db::db(error)),
            }
            let user = UserId(user);
            if disqualify {
                let other: bool = sqlx::query_scalar(OTHER_ENTRY)
                    .bind(user.0)
                    .bind(week.monday())
                    .bind(paste_id.as_str())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if !other {
                    revoke_on(&mut tx, user, Badge::ContestEntrant).await?;
                }
                notify_entrant(
                    &mut tx,
                    user,
                    paste_id.as_str(),
                    week,
                    NotifyEvent::Disqualified,
                    None,
                )
                .await?;
            } else if next == EntryState::Accepted {
                award(&mut tx, user, Badge::ContestEntrant).await?;
            }
            audit::append(
                &self.keys,
                &mut tx,
                actor,
                Entry {
                    action: if disqualify {
                        "contest.disqualify"
                    } else {
                        "contest.requalify"
                    },
                    target_type: "contest",
                    target_id: &week.day(),
                    reason,
                    details: json!({"paste_id": paste_id.as_str()}),
                },
            )
            .await?;
            tx.commit().await.map_err(db::db)?;
            Ok(())
        })
        .await
    }

    pub async fn review_votes(
        &self,
        week: Week,
        ids: &[Uuid],
        release: bool,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<u64> {
        self.timed("review_votes", async {
            validate::staff(actor)?;
            let reason = validate::reason(reason)?;
            if ids.is_empty() || ids.len() > VOTE_IDS_MAX {
                return Err(StoreError::Field {
                    field: "ids",
                    code: "invalid",
                });
            }
            let mut tx = self.begin().await?;
            let (_, state) = lock_week(&mut tx, week).await?;
            if state == ContestState::Final {
                return Err(StoreError::Conflict("contest_final"));
            }
            let (to, from) = if release {
                (VoteState::Counted, VoteState::Held)
            } else {
                (VoteState::Void, VoteState::Held)
            };
            let mut changed = sqlx::query(VOTE_ACTION)
                .bind(week.monday())
                .bind(ids)
                .bind(to.as_str())
                .bind(from.as_str())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?
                .rows_affected();
            if !release {
                changed += sqlx::query(VOTE_ACTION)
                    .bind(week.monday())
                    .bind(ids)
                    .bind(VoteState::Void.as_str())
                    .bind(VoteState::Counted.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
            }
            audit::append(
                &self.keys,
                &mut tx,
                actor,
                Entry {
                    action: if release {
                        "contest.votes_release"
                    } else {
                        "contest.votes_void"
                    },
                    target_type: "contest",
                    target_id: &week.day(),
                    reason,
                    details: json!({"count": changed}),
                },
            )
            .await?;
            tx.commit().await.map_err(db::db)?;
            Ok(changed)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn phases_follow_the_schedule() {
        let week = Week::parse("2026-w45").unwrap();
        assert_eq!(
            phase_at(week, datetime!(2026-11-01 23:59:59 UTC)),
            ContestState::Scheduled
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-02 00:00 UTC)),
            ContestState::Entry
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-06 23:59:59 UTC)),
            ContestState::Entry
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-07 00:00 UTC)),
            ContestState::Voting
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-08 23:59:59 UTC)),
            ContestState::Voting
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-09 00:00 UTC)),
            ContestState::Counting
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-09 11:59:59 UTC)),
            ContestState::Counting
        );
        assert_eq!(
            phase_at(week, datetime!(2026-11-09 12:00 UTC)),
            ContestState::Final
        );
    }

    #[test]
    fn default_themes_cycle_through_the_list() {
        assert_eq!(default_theme(Week::parse("2026-w01").unwrap()), "rain");
        assert_eq!(default_theme(Week::parse("2026-w48").unwrap()), "door");
        assert_eq!(default_theme(Week::parse("2026-w49").unwrap()), "rain");
        assert_eq!(default_theme(Week::parse("2020-w53").unwrap()), "robot");
        let mut sorted = THEMES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), THEMES.len());
        assert!(
            THEMES
                .iter()
                .all(|t| t.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        );
    }

    #[test]
    fn voters_need_age_and_one_sign_of_activity() {
        let week = Week::parse("2026-w45").unwrap();
        let base = VoterFacts {
            joined_at: datetime!(2026-10-01 00:00 UTC),
            active: true,
            banned: false,
            reacted: false,
            commented: false,
            paid: false,
            linked: true,
        };
        assert_eq!(voter_reason(Some(base), week), None);
        assert_eq!(voter_reason(None, week), Some(Eligibility::Account));
        assert_eq!(
            voter_reason(
                Some(VoterFacts {
                    banned: true,
                    ..base
                }),
                week
            ),
            Some(Eligibility::Banned)
        );
        assert_eq!(
            voter_reason(
                Some(VoterFacts {
                    joined_at: datetime!(2026-10-24 00:00:01 UTC),
                    ..base
                }),
                week
            ),
            Some(Eligibility::Age)
        );
        assert_eq!(
            voter_reason(
                Some(VoterFacts {
                    joined_at: datetime!(2026-10-24 00:00 UTC),
                    ..base
                }),
                week
            ),
            None
        );
        assert_eq!(
            voter_reason(
                Some(VoterFacts {
                    linked: false,
                    ..base
                }),
                week
            ),
            Some(Eligibility::Activity)
        );
    }

    #[test]
    fn gallery_order_is_stable_per_seed_and_differs_between_seeds() {
        let week = Week::parse("2026-w45").unwrap();
        let ids: Vec<String> = (0..12).map(|n| format!("Ab3dE5gH9j{n:02}")).collect();
        let order = |seed: &[u8]| {
            let mut sorted = ids.clone();
            sorted.sort_by_key(|id| gallery_key(seed, week, id));
            sorted
        };
        assert_eq!(order(b"0123456789abcdef"), order(b"0123456789abcdef"));
        assert_ne!(order(b"0123456789abcdef"), order(b"fedcba9876543210"));
        assert_ne!(
            gallery_key(b"0123456789abcdef", week, &ids[0]),
            gallery_key(b"0123456789abcdef", week.next(), &ids[0])
        );
    }
}
