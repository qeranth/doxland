mod random;
mod today;

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};

use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::social::Week;
use crate::social::discovery::metas_by_ids;
use crate::types::{InvalidValue, PasteMeta};

pub use random::{POOL_WINDOW_DAYS, RandomPick};
pub(crate) use random::{pool_add, pool_prune};
pub use today::{Candidate, DAYS_PAGE_MAX, Pick, PickOutcome, PickState, TODAY_CANDIDATES};

pub const PAGE_MAX: u32 = 50;
pub const KEEP_DAYS: i64 = 7;
pub const KEEP_MAX: i64 = 10_000;
pub(crate) const LIVE_LOCK: i32 = 7145;

const PAGE: &str = "SELECT e.seq, e.kind, e.paste_id, e.week, e.created_at, c.theme FROM live_events e \
     LEFT JOIN contests c ON c.week = e.week \
     WHERE ($1::bigint IS NULL OR e.seq < $1) \
     AND (e.paste_id IS NULL OR EXISTS (SELECT 1 FROM discovery d WHERE d.paste_id = e.paste_id)) \
     ORDER BY e.seq DESC LIMIT $2";
const AFTER: &str = "SELECT e.seq, e.kind, e.paste_id, e.week, e.created_at, c.theme FROM live_events e \
     LEFT JOIN contests c ON c.week = e.week \
     WHERE e.seq > $1 \
     AND (e.paste_id IS NULL OR EXISTS (SELECT 1 FROM discovery d WHERE d.paste_id = e.paste_id)) \
     ORDER BY e.seq DESC LIMIT $2";
const HEAD: &str = "SELECT COALESCE(max(seq), 0) FROM live_events";
const POSTED: &str = "INSERT INTO live_events (kind, paste_id) SELECT 'posted', v.id \
     FROM unnest($1::text[]) AS v(id) ORDER BY v.id ON CONFLICT DO NOTHING";
const WEEKLY: &str = "INSERT INTO live_events (kind, week) VALUES ($1, $2) ON CONFLICT DO NOTHING";
const OLD: &str = "DELETE FROM live_events WHERE created_at < now() - make_interval(days => $1)";
const EXCESS: &str = "DELETE FROM live_events WHERE seq <= (SELECT seq FROM live_events \
     ORDER BY seq DESC OFFSET $1 LIMIT 1)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Posted,
    Today,
    ContestVoting,
    ContestResults,
    Best,
}

impl EventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            EventKind::Posted => "posted",
            EventKind::Today => "today",
            EventKind::ContestVoting => "contest_voting",
            EventKind::ContestResults => "contest_results",
            EventKind::Best => "best",
        }
    }

    fn parse(value: &str) -> StoreResult<EventKind> {
        match value {
            "posted" => Ok(EventKind::Posted),
            "today" => Ok(EventKind::Today),
            "contest_voting" => Ok(EventKind::ContestVoting),
            "contest_results" => Ok(EventKind::ContestResults),
            "best" => Ok(EventKind::Best),
            _ => Err(db::corrupt_row("live event kind")),
        }
    }

    const fn weekly(self) -> bool {
        matches!(
            self,
            EventKind::ContestVoting | EventKind::ContestResults | EventKind::Best
        )
    }
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEvent {
    pub seq: i64,
    pub kind: EventKind,
    pub at: OffsetDateTime,
    pub paste: Option<PasteMeta>,
    pub week: Option<Week>,
    pub theme: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePage {
    pub items: Vec<LiveEvent>,
    pub head: i64,
    pub next_before: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    VetoClosed,
    NoPick,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::VetoClosed => "today_veto_closed",
            Refusal::NoPick => "not_found",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("discovery refused: {}", .0.code())]
    Refused(Refusal),
}

#[derive(Debug, Clone, Copy)]
pub struct Live<'a> {
    store: &'a Store,
}

type EventRow = (
    i64,
    String,
    Option<String>,
    Option<Date>,
    OffsetDateTime,
    Option<String>,
);

async fn events(
    store: &Store,
    conn: &mut PgConnection,
    rows: Vec<EventRow>,
) -> StoreResult<Vec<LiveEvent>> {
    let ids: Vec<&str> = rows.iter().filter_map(|row| row.2.as_deref()).collect();
    let now = OffsetDateTime::now_utc();
    let metas: HashMap<String, PasteMeta> = metas_by_ids(store.keys(), conn, &ids)
        .await?
        .into_iter()
        .filter(|meta| meta.listable() && meta.expires_at.is_none_or(|at| at > now))
        .map(|meta| (meta.id.as_str().to_owned(), meta))
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    for (seq, kind, paste, week, at, theme) in rows {
        let kind = EventKind::parse(&kind)?;
        let paste = match paste {
            Some(id) => match metas.get(&id) {
                Some(meta) => Some(meta.clone()),
                None => continue,
            },
            None => None,
        };
        let week = week
            .map(Week::from_monday)
            .transpose()
            .map_err(|_| db::corrupt_row("week"))?;
        if kind.weekly() != week.is_some() {
            return Err(db::corrupt_row("live event"));
        }
        out.push(LiveEvent {
            seq,
            kind,
            at,
            paste,
            week,
            theme,
        });
    }
    Ok(out)
}

pub(crate) async fn record_posted(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let added = sqlx::query(POSTED)
        .bind(ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    metrics::counter!("doxland_core_live_events_total", "kind" => "posted").increment(added);
    Ok(added)
}

pub async fn contest_event(
    conn: &mut PgConnection,
    kind: EventKind,
    week: Week,
) -> StoreResult<bool> {
    if !kind.weekly() {
        return Err(InvalidValue("live event").into());
    }
    let added = sqlx::query(WEEKLY)
        .bind(kind.as_str())
        .bind(week.monday())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    metrics::counter!("doxland_core_live_events_total", "kind" => kind.as_str()).increment(added);
    Ok(added > 0)
}

impl<'a> Live<'a> {
    pub(crate) fn new(store: &'a Store) -> Live<'a> {
        Live { store }
    }

    pub(crate) fn store(self) -> &'a Store {
        self.store
    }

    pub async fn page(&self, before: Option<i64>, limit: u32) -> StoreResult<LivePage> {
        if before.is_some_and(|seq| seq < 1) {
            return Err(InvalidValue("cursor").into());
        }
        let limit = i64::from(limit.clamp(1, PAGE_MAX));
        self.store
            .timed("live.page", async {
                let mut tx = self
                    .store
                    .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                    .await?;
                let head: i64 = sqlx::query_scalar(HEAD)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let rows: Vec<EventRow> = sqlx::query_as(PAGE)
                    .bind(before)
                    .bind(limit + 1)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit;
                let mut rows = rows;
                rows.truncate(usize::try_from(limit).unwrap_or(0));
                let last = rows.last().map(|row| row.0);
                let items = events(self.store, &mut tx, rows).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(LivePage {
                    items,
                    head,
                    next_before: last.filter(|_| more),
                })
            })
            .await
    }

    pub async fn after(&self, seq: i64, limit: u32) -> StoreResult<LivePage> {
        if seq < 0 {
            return Err(InvalidValue("seq").into());
        }
        let limit = i64::from(limit.clamp(1, PAGE_MAX));
        self.store
            .timed("live.after", async {
                let mut tx = self
                    .store
                    .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                    .await?;
                let head: i64 = sqlx::query_scalar(HEAD)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let rows: Vec<EventRow> = sqlx::query_as(AFTER)
                    .bind(seq)
                    .bind(limit)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let items = events(self.store, &mut tx, rows).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(LivePage {
                    items,
                    head,
                    next_before: None,
                })
            })
            .await
    }

    pub async fn prune(&self) -> StoreResult<(u64, u64)> {
        self.store
            .timed("live.prune", async {
                let mut tx = self.store.begin().await?;
                db::xact_lock(&mut tx, LIVE_LOCK, 0).await?;
                let old = sqlx::query(OLD)
                    .bind(i32::try_from(KEEP_DAYS).unwrap_or(7))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                let excess = sqlx::query(EXCESS)
                    .bind(KEEP_MAX)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                let pooled = pool_prune(&mut tx).await?;
                tx.commit().await.map_err(db::db)?;
                Ok((old + excess, pooled))
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_and_know_their_week() {
        for kind in [
            EventKind::Posted,
            EventKind::Today,
            EventKind::ContestVoting,
            EventKind::ContestResults,
            EventKind::Best,
        ] {
            assert_eq!(EventKind::parse(kind.as_str()).ok(), Some(kind));
        }
        assert!(EventKind::parse("followed").is_err());
        assert!(EventKind::Best.weekly() && !EventKind::Posted.weekly());
    }
}
