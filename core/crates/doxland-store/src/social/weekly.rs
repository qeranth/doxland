use std::collections::HashMap;

use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::rows::{PasteRow, paste_columns, unlock_all};
use crate::social::badges::award;
use crate::social::reactions::{Counts, paste_counts_on};
use crate::social::{Badge, WEEKLY_LOCK, Week, active_ban, qualified};
use crate::types::{PasteMeta, UserId};

pub const LIST_SIZE: usize = 10;
pub const PER_AUTHOR: usize = 2;
pub const ANONYMOUS_MAX: usize = 3;
pub const FREEZE_DELAY: Duration = Duration::hours(48);
pub const CANDIDATES_MAX: i64 = 2000;

pub fn freeze_at(week: Week) -> OffsetDateTime {
    week.end() + FREEZE_DELAY
}

pub(crate) const CANDIDATES: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", COALESCE((SELECT sum(w.top)::float8 FROM (SELECT max(r.weight) AS top FROM paste_reactions r \
     WHERE r.paste_id = p.id AND r.created_at >= $1 AND r.created_at < $3 GROUP BY r.reactor_tag) AS w), 0) \
     AS reacted, \
     COALESCE((SELECT sum(u.uniques) FROM paste_uniques u WHERE u.paste_id = p.id \
     AND u.day >= $4 AND u.day < $5), 0)::int8 AS viewers, \
     (SELECT count(DISTINCT c.author_id) FROM comments c WHERE c.paste_id = p.id \
     AND c.status = 'visible' AND c.created_at < $3 \
     AND c.author_id IS DISTINCT FROM p.owner_id AND ",
    qualified!("c.author_id"),
    ") AS commenters, (SELECT s.sig FROM paste_similarity s WHERE s.paste_id = p.id) AS sig \
     FROM discovery d JOIN pastes p ON p.id = d.paste_id WHERE d.created_at >= $1 AND d.created_at < $2 \
     AND p.status = 'active' AND (p.expires_at IS NULL OR p.expires_at > now()) \
     AND (p.line_count >= 3 OR p.size_bytes >= 80) \
     AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.paste_id = p.id AND r.status = 'open') \
     AND (p.owner_id IS NULL OR NOT (",
    active_ban!("p.owner_id"),
    " OR EXISTS (SELECT 1 FROM user_directory u WHERE u.user_id = p.owner_id AND u.state = 'banned'))) \
     ORDER BY d.created_at, d.paste_id LIMIT $6"
);
pub(crate) const FROZEN: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", w.position, w.score::float8 AS score FROM weekly_best w JOIN pastes p ON p.id = w.paste_id \
     WHERE w.week = $1 ORDER BY w.position"
);
pub(crate) const RUN: &str = "SELECT frozen_at FROM weekly_runs WHERE week = $1";
pub(crate) const INSERT_BEST: &str = "INSERT INTO weekly_best (week, position, paste_id, score) \
     SELECT $1, v.position, v.id, round(v.score::numeric, 4) FROM unnest($2::int2[], $3::text[], \
     $4::float8[]) AS v(position, id, score)";
pub(crate) const INSERT_RUN: &str = "INSERT INTO weekly_runs (week, frozen_at) VALUES ($1, now())";
pub(crate) const UNFROZEN: &str = "SELECT c.week::date FROM generate_series($1::date, $2::date, \
     interval '7 days') AS c(week) WHERE NOT EXISTS (SELECT 1 FROM weekly_runs r \
     WHERE r.week = c.week::date) ORDER BY 1";
pub(crate) const FIRST_DISCOVERY: &str = "SELECT min(created_at) FROM discovery";

#[derive(sqlx::FromRow)]
struct CandidateRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    reacted: f64,
    viewers: i64,
    commenters: i64,
    sig: Option<Vec<u8>>,
}

#[derive(sqlx::FromRow)]
struct FrozenRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    position: i16,
    score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BestItem {
    pub position: i16,
    pub paste: PasteMeta,
    pub score: f64,
    pub reactions: Counts,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BestList {
    pub week: Week,
    pub frozen: bool,
    pub computed_at: OffsetDateTime,
    pub items: Vec<BestItem>,
}

pub fn score(reacted: f64, viewers: i64, commenters: i64) -> f64 {
    let log = |x: f64| (1.0 + x.max(0.0)).log2();
    let viewers = f64::from(u32::try_from(viewers.max(0)).unwrap_or(u32::MAX));
    let commenters = f64::from(u32::try_from(commenters.max(0)).unwrap_or(u32::MAX));
    let raw = 4.0 * log(reacted) + log(viewers) + 2.0 * log(commenters);
    (raw * 10_000.0).round() / 10_000.0
}

pub(crate) struct Candidate {
    pub(crate) row: PasteRow,
    pub(crate) score: f64,
    pub(crate) sig: Option<Vec<u8>>,
}

pub(crate) fn select(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates.retain(|c| c.score > 0.0);
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.row.created_at.cmp(&b.row.created_at))
            .then(a.row.id.cmp(&b.row.id))
    });
    let mut chosen: Vec<Candidate> = Vec::with_capacity(LIST_SIZE);
    let mut per_author: HashMap<Uuid, usize> = HashMap::new();
    let mut anonymous = 0;
    for candidate in candidates {
        if chosen.len() == LIST_SIZE {
            break;
        }
        let duplicate = candidate
            .sig
            .as_ref()
            .is_some_and(|sig| chosen.iter().any(|other| other.sig.as_ref() == Some(sig)));
        if duplicate {
            continue;
        }
        if let Some(owner) = candidate.row.owner_id {
            let count = per_author.entry(owner).or_insert(0);
            if *count >= PER_AUTHOR {
                continue;
            }
            *count += 1;
        } else {
            if anonymous >= ANONYMOUS_MAX {
                continue;
            }
            anonymous += 1;
        }
        chosen.push(candidate);
    }
    chosen
}

async fn compute(store: &Store, week: Week, cutoff: OffsetDateTime) -> StoreResult<Vec<Candidate>> {
    let mut conn = store.acquire().await?;
    let day = |at: OffsetDateTime| -> Date { at.date() };
    let rows: Vec<CandidateRow> = sqlx::query_as(CANDIDATES)
        .bind(week.start())
        .bind(week.end())
        .bind(cutoff)
        .bind(day(week.start()))
        .bind(day(cutoff) + Duration::days(1))
        .bind(CANDIDATES_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let candidates = rows
        .into_iter()
        .map(|row| Candidate {
            score: score(row.reacted, row.viewers, row.commenters),
            sig: row.sig,
            row: row.paste,
        })
        .collect();
    Ok(select(candidates))
}

async fn with_counts(
    store: &Store,
    chosen: Vec<(i16, PasteMeta, f64)>,
) -> StoreResult<Vec<BestItem>> {
    let ids: Vec<&str> = chosen.iter().map(|(_, meta, _)| meta.id.as_str()).collect();
    let mut conn = store.acquire().await?;
    let mut counts = paste_counts_on(&mut conn, &ids).await?;
    Ok(chosen
        .into_iter()
        .map(|(position, paste, score)| BestItem {
            position,
            reactions: counts.remove(paste.id.as_str()).unwrap_or_default(),
            paste,
            score,
        })
        .collect())
}

pub(crate) async fn freeze(store: &Store, week: Week) -> StoreResult<bool> {
    let chosen = compute(store, week, freeze_at(week)).await?;
    let mut tx = store.begin().await?;
    db::xact_lock(&mut tx, WEEKLY_LOCK, week.monday().to_julian_day()).await?;
    let done: Option<OffsetDateTime> = sqlx::query_scalar(RUN)
        .bind(week.monday())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if done.is_some() {
        return Ok(false);
    }
    let positions: Vec<i16> = (1..=i16::try_from(chosen.len()).unwrap_or(0)).collect();
    let ids: Vec<&str> = chosen.iter().map(|c| c.row.id.as_str()).collect();
    let scores: Vec<f64> = chosen.iter().map(|c| c.score).collect();
    sqlx::query(INSERT_BEST)
        .bind(week.monday())
        .bind(&positions)
        .bind(&ids)
        .bind(&scores)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    sqlx::query(INSERT_RUN)
        .bind(week.monday())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    for candidate in &chosen {
        if let Some(owner) = candidate.row.owner_id.map(UserId) {
            award(&mut tx, owner, Badge::WeeklyBest).await?;
        }
    }
    crate::live::contest_event(&mut tx, crate::live::EventKind::Best, week).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(true)
}

impl Store {
    pub async fn best_of_week(&self, week: Week, now: OffsetDateTime) -> StoreResult<BestList> {
        self.timed("best_of_week", async {
            if week.start() > now {
                return Err(StoreError::NotFound);
            }
            let mut conn = self.acquire().await?;
            let frozen: Option<OffsetDateTime> = sqlx::query_scalar(RUN)
                .bind(week.monday())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            if let Some(frozen_at) = frozen {
                let rows: Vec<FrozenRow> = sqlx::query_as(FROZEN)
                    .bind(week.monday())
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                drop(conn);
                let mut rows = rows;
                unlock_all(self.keys(), rows.iter_mut().map(|row| &mut row.paste)).await?;
                let mut chosen = Vec::with_capacity(rows.len());
                for row in rows {
                    chosen.push((row.position, row.paste.into_meta()?, row.score));
                }
                return Ok(BestList {
                    week,
                    frozen: true,
                    computed_at: frozen_at,
                    items: with_counts(self, chosen).await?,
                });
            }
            drop(conn);
            let cutoff = now.min(freeze_at(week));
            let mut chosen = compute(self, week, cutoff).await?;
            unlock_all(self.keys(), chosen.iter_mut().map(|c| &mut c.row)).await?;
            let ranked = chosen
                .into_iter()
                .zip(1..)
                .map(|(c, position)| Ok((position, c.row.into_meta()?, c.score)))
                .collect::<StoreResult<Vec<_>>>()?;
            Ok(BestList {
                week,
                frozen: false,
                computed_at: now,
                items: with_counts(self, ranked).await?,
            })
        })
        .await
    }

    pub async fn freeze_weeks(&self, now: OffsetDateTime) -> StoreResult<u64> {
        self.timed("freeze_weeks", async {
            let mut conn = self.acquire().await?;
            let first: Option<OffsetDateTime> = sqlx::query_scalar(FIRST_DISCOVERY)
                .fetch_one(&mut *conn)
                .await
                .map_err(db::db)?;
            let Some(first) = first else {
                return Ok(0);
            };
            let mut last = Week::containing(now);
            while freeze_at(last) > now {
                last = last.previous();
            }
            let start =
                Week::containing(first).max(last.previous().previous().previous().previous());
            if start > last {
                return Ok(0);
            }
            let weeks: Vec<Date> = sqlx::query_scalar(UNFROZEN)
                .bind(start.monday())
                .bind(last.monday())
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            drop(conn);
            let mut frozen = 0;
            for monday in weeks {
                let week = Week::from_monday(monday).map_err(|_| db::corrupt_row("week"))?;
                if freeze(self, week).await? {
                    frozen += 1;
                }
            }
            Ok(frozen)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_follow_the_formula() {
        assert!((score(0.0, 0, 0)).abs() < f64::EPSILON);
        assert!((score(1.0, 0, 0) - 4.0).abs() < 1e-9);
        assert!((score(0.0, 1, 0) - 1.0).abs() < 1e-9);
        assert!((score(0.0, 0, 1) - 2.0).abs() < 1e-9);
        assert!((score(3.0, 7, 3) - (8.0 + 3.0 + 4.0)).abs() < 1e-9);
        assert!((score(0.5, 0, 0) - 2.3399).abs() < 1e-9);
        assert!(score(-1.0, -5, -5).abs() < f64::EPSILON);
    }

    #[test]
    fn freezing_happens_on_wednesday() {
        let week = Week::parse("2026-w45").unwrap();
        assert_eq!(
            freeze_at(week),
            time::macros::datetime!(2026-11-11 00:00 UTC)
        );
    }
}
