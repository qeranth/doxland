use std::collections::HashMap;

use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime, Time};
use uuid::Uuid;

use super::{Error, Live, Refusal};
use crate::audit::{self, Entry};
use crate::db;
use crate::error::StoreResult;
use crate::keys::{self, Keys};
use crate::rows::{PasteRow, metas, paste_columns};
use crate::social::notifications::{Notice, notify};
use crate::social::{BADGE_LOCK, NotificationType, active_ban, qualified, weekly};
use crate::types::{InvalidValue, ModActor, PasteMeta, UserId};
use crate::validate;

pub const TODAY_CANDIDATES: usize = 5;
pub const WINDOW_HOURS: i64 = 72;
pub const AUTHOR_COOLDOWN_DAYS: i64 = 14;
pub const PICK_AT: Time = time::macros::time!(0:10);
pub const VETO_UNTIL: Time = time::macros::time!(23:59);
pub const DAYS_PAGE_MAX: u32 = 30;
pub const REMOVED_SCAN_DAYS: i64 = 30;
const CANDIDATES_MAX: i64 = 2_000;
const TODAY_LOCK: i32 = 7144;
const VETOES: &str = "core.daily_vetoes";

const CANDIDATES: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", COALESCE((SELECT sum(w.top)::float8 FROM (SELECT max(r.weight) AS top FROM paste_reactions r \
     WHERE r.paste_id = p.id AND r.created_at >= $1 AND r.created_at < $2 GROUP BY r.reactor_tag) AS w), 0) \
     AS reacted, \
     COALESCE((SELECT sum(u.uniques) FROM paste_uniques u WHERE u.paste_id = p.id \
     AND u.day >= $1::date AND u.day < $2::date), 0)::int8 AS viewers, \
     (SELECT count(DISTINCT c.author_id) FROM comments c WHERE c.paste_id = p.id \
     AND c.status = 'visible' AND c.created_at < $2 \
     AND c.author_id IS DISTINCT FROM p.owner_id AND ",
    qualified!("c.author_id"),
    ") AS commenters \
     FROM discovery d JOIN pastes p ON p.id = d.paste_id WHERE d.created_at >= $1 AND d.created_at < $2 \
     AND p.status = 'active' AND (p.expires_at IS NULL OR p.expires_at > now()) \
     AND (p.line_count >= 3 OR p.size_bytes >= 80 OR p.photo_count > 0) \
     AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.paste_id = p.id AND r.status = 'open') \
     AND NOT EXISTS (SELECT 1 FROM daily_picks k WHERE k.paste_id = p.id) \
     AND NOT EXISTS (SELECT 1 FROM daily_vetoes v WHERE v.day = $3 AND v.paste_id = p.id) \
     AND (p.owner_id IS NULL OR NOT (",
    active_ban!("p.owner_id"),
    " OR EXISTS (SELECT 1 FROM user_directory u WHERE u.user_id = p.owner_id AND u.state = 'banned') \
     OR EXISTS (SELECT 1 FROM daily_picks k WHERE k.author_id = p.owner_id AND k.state <> 'none' \
     AND k.day >= $3 - $4::int AND k.day < $3))) \
     ORDER BY d.created_at, d.paste_id LIMIT $5"
);
const EXISTING: &str = "SELECT day, paste_id, author_id, score, state, picked_at FROM daily_picks \
     WHERE day = $1";
const EXISTING_LOCK: &str = "SELECT day, paste_id, author_id, score, state, picked_at FROM daily_picks \
     WHERE day = $1 FOR UPDATE";
const INSERT_PICK: &str = "INSERT INTO daily_picks (day, paste_id, author_id, score, state) \
     VALUES ($1, $2, $3, $4, $5)";
const DELETE_PICK: &str = "DELETE FROM daily_picks WHERE day = $1";
const DAYS: &str = "SELECT day, paste_id, author_id, score, state, picked_at FROM daily_picks \
     WHERE state <> 'none' AND ($1::date IS NULL OR day < $1) AND day <= $2 ORDER BY day DESC LIMIT $3";
const AWARD: &str = "INSERT INTO user_badges AS b (user_id, badge) SELECT d.user_id, 'paste_of_the_day' \
     FROM user_directory d WHERE d.user_id = $1 ON CONFLICT (user_id, badge) DO UPDATE SET \
     times = CASE WHEN b.revoked_at IS NULL THEN LEAST(b.times + 1, 10000) ELSE 1 END, \
     revoked_at = NULL, earned_at = now()";
const WITHDRAW: &str = "UPDATE user_badges SET times = times - 1 WHERE user_id = $1 \
     AND badge = 'paste_of_the_day' AND revoked_at IS NULL AND times > 1";
const REVOKE: &str = "UPDATE user_badges SET revoked_at = now() WHERE user_id = $1 \
     AND badge = 'paste_of_the_day' AND revoked_at IS NULL AND times = 1";
const TODAY_EVENT: &str =
    "INSERT INTO live_events (kind, paste_id) VALUES ('today', $1) ON CONFLICT DO NOTHING";
const DROP_EVENT: &str = "DELETE FROM live_events WHERE kind = 'today' AND paste_id = $1";
const INSERT_VETO: &str = "INSERT INTO daily_vetoes (day, paste_id, vetoed_by, reason_sealed) \
     VALUES ($1, $2, $3, $4) ON CONFLICT (day, paste_id) DO NOTHING";
const REMOVED: &str = "UPDATE daily_picks k SET state = 'removed' FROM pastes p \
     WHERE p.id = k.paste_id AND k.state = 'picked' AND k.day >= $1 \
     AND (p.status IN ('hidden', 'removed') OR (p.status = 'deleted' AND p.tombstone_reason = 'purged')) \
     RETURNING k.author_id";

#[derive(sqlx::FromRow)]
struct CandidateRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    reacted: f64,
    viewers: i64,
    commenters: i64,
}

type PickRow = (
    Date,
    Option<String>,
    Option<Uuid>,
    Option<f64>,
    String,
    OffsetDateTime,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickState {
    Picked,
    None,
    Removed,
}

impl PickState {
    pub const fn as_str(self) -> &'static str {
        match self {
            PickState::Picked => "picked",
            PickState::None => "none",
            PickState::Removed => "removed",
        }
    }

    fn parse(value: &str) -> StoreResult<PickState> {
        match value {
            "picked" => Ok(PickState::Picked),
            "none" => Ok(PickState::None),
            "removed" => Ok(PickState::Removed),
            _ => Err(db::corrupt_row("pick state")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub day: Date,
    pub state: PickState,
    pub score: Option<f64>,
    pub picked_at: OffsetDateTime,
    pub paste_id: Option<String>,
    pub paste: Option<PasteMeta>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub paste: PasteMeta,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PickOutcome {
    Picked(Box<Pick>),
    Nothing,
    Exists,
    Early,
}

fn day_start(day: Date) -> OffsetDateTime {
    day.midnight().assume_utc()
}

fn ranked(rows: Vec<CandidateRow>) -> Vec<(PasteRow, f64)> {
    let mut scored: Vec<(PasteRow, f64)> = rows
        .into_iter()
        .map(|row| {
            let score = weekly::score(row.reacted, row.viewers, row.commenters);
            (row.paste, score)
        })
        .filter(|(_, score)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(a.0.created_at.cmp(&b.0.created_at))
            .then(a.0.id.cmp(&b.0.id))
    });
    scored
}

async fn candidates(conn: &mut PgConnection, day: Date) -> StoreResult<Vec<(PasteRow, f64)>> {
    let end = day_start(day);
    let rows: Vec<CandidateRow> = sqlx::query_as(CANDIDATES)
        .bind(end - Duration::hours(WINDOW_HOURS))
        .bind(end)
        .bind(day)
        .bind(i32::try_from(AUTHOR_COOLDOWN_DAYS).unwrap_or(14))
        .bind(CANDIDATES_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(ranked(rows))
}

async fn award(conn: &mut PgConnection, author: UserId) -> StoreResult<()> {
    db::xact_lock_for(conn, BADGE_LOCK, author.0).await?;
    sqlx::query(AWARD)
        .bind(author.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn withdraw(conn: &mut PgConnection, author: UserId) -> StoreResult<()> {
    db::xact_lock_for(conn, BADGE_LOCK, author.0).await?;
    let lowered = sqlx::query(WITHDRAW)
        .bind(author.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    if lowered == 0 {
        sqlx::query(REVOKE)
            .bind(author.0)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

async fn choose(conn: &mut PgConnection, day: Date) -> StoreResult<Option<(PasteRow, f64)>> {
    Ok(candidates(conn, day).await?.into_iter().next())
}

async fn record(
    conn: &mut PgConnection,
    day: Date,
    chosen: Option<&(PasteRow, f64)>,
) -> StoreResult<()> {
    let (paste, author, score, state) = match chosen {
        Some((row, score)) => (
            Some(row.id.as_str()),
            row.owner_id,
            Some(*score),
            PickState::Picked,
        ),
        None => (None, None, None, PickState::None),
    };
    sqlx::query(INSERT_PICK)
        .bind(day)
        .bind(paste)
        .bind(author)
        .bind(score)
        .bind(state.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    if let Some((row, _)) = chosen {
        sqlx::query(TODAY_EVENT)
            .bind(row.id.as_str())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        if let Some(author) = row.owner_id {
            award(conn, UserId(author)).await?;
            let mut notice = Notice::new(UserId(author), NotificationType::Today);
            notice.paste_id = Some(row.id.as_str().to_owned());
            notify(conn, notice).await?;
        }
    }
    metrics::counter!(
        "doxland_core_today_picks_total",
        "outcome" => if chosen.is_some() { "picked" } else { "none" }
    )
    .increment(1);
    Ok(())
}

async fn outcome(
    keys: &Keys,
    day: Date,
    now: OffsetDateTime,
    chosen: Option<(PasteRow, f64)>,
) -> StoreResult<PickOutcome> {
    let Some((row, score)) = chosen else {
        return Ok(PickOutcome::Nothing);
    };
    let paste_id = row.id.clone();
    let paste = metas(keys, vec![row]).await?.into_iter().next();
    Ok(PickOutcome::Picked(Box::new(Pick {
        day,
        state: PickState::Picked,
        score: Some(score),
        picked_at: now,
        paste_id: Some(paste_id),
        paste,
    })))
}

impl Live<'_> {
    async fn pick_row(&self, conn: &mut PgConnection, row: PickRow) -> StoreResult<Pick> {
        let (day, paste_id, _, score, state, picked_at) = row;
        let state = PickState::parse(&state)?;
        let paste = match (&paste_id, state) {
            (Some(id), PickState::Picked) => {
                let found = crate::social::discovery::metas_by_ids(
                    self.store().keys(),
                    conn,
                    &[id.as_str()],
                )
                .await?;
                found.into_iter().next().filter(|meta| {
                    meta.status == crate::types::PasteStatus::Active
                        && meta
                            .expires_at
                            .is_none_or(|at| at > OffsetDateTime::now_utc())
                })
            }
            _ => None,
        };
        let discoverable = match &paste {
            Some(meta) => {
                crate::social::discovery::still_discoverable(self.store(), &meta.id).await?
            }
            None => false,
        };
        Ok(Pick {
            day,
            state,
            score,
            picked_at,
            paste_id,
            paste: paste.filter(|_| discoverable),
        })
    }

    pub async fn pick_of(&self, day: Date) -> StoreResult<Option<Pick>> {
        self.store()
            .timed("live.pick_of", async {
                let mut conn = self.store().acquire().await?;
                let row: Option<PickRow> = sqlx::query_as(EXISTING)
                    .bind(day)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                match row {
                    Some(row) => Ok(Some(self.pick_row(&mut conn, row).await?)),
                    None => Ok(None),
                }
            })
            .await
    }

    pub async fn days(
        &self,
        before: Option<Date>,
        limit: u32,
    ) -> StoreResult<(Vec<Pick>, Option<Date>)> {
        let limit = i64::from(limit.clamp(1, DAYS_PAGE_MAX));
        self.store()
            .timed("live.days", async {
                let mut conn = self.store().acquire().await?;
                let today = OffsetDateTime::now_utc().date();
                let rows: Vec<PickRow> = sqlx::query_as(DAYS)
                    .bind(before)
                    .bind(today)
                    .bind(limit + 1)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit;
                let mut picks = Vec::with_capacity(rows.len());
                for row in rows.into_iter().take(usize::try_from(limit).unwrap_or(0)) {
                    picks.push(self.pick_row(&mut conn, row).await?);
                }
                let next = picks.last().map(|pick| pick.day).filter(|_| more);
                Ok((picks, next))
            })
            .await
    }

    pub async fn pick(&self, now: OffsetDateTime) -> StoreResult<PickOutcome> {
        let now = now.to_offset(time::UtcOffset::UTC);
        let day = now.date();
        if now.time() < PICK_AT {
            return Ok(PickOutcome::Early);
        }
        self.store()
            .timed("live.pick", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock(&mut tx, TODAY_LOCK, day.to_julian_day()).await?;
                let existing: Option<PickRow> = sqlx::query_as(EXISTING_LOCK)
                    .bind(day)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if existing.is_some() {
                    let removed = self.sweep_removed(&mut tx, day).await?;
                    tx.commit().await.map_err(db::db)?;
                    if removed > 0 {
                        metrics::counter!("doxland_core_today_picks_total", "outcome" => "removed")
                            .increment(removed);
                    }
                    return Ok(PickOutcome::Exists);
                }
                let chosen = choose(&mut tx, day).await?;
                record(&mut tx, day, chosen.as_ref()).await?;
                let outcome = outcome(self.store().keys(), day, now, chosen).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(outcome)
            })
            .await
    }

    async fn sweep_removed(&self, conn: &mut PgConnection, day: Date) -> StoreResult<u64> {
        let authors: Vec<Option<Uuid>> = sqlx::query_scalar(REMOVED)
            .bind(day - Duration::days(REMOVED_SCAN_DAYS))
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        for author in authors.iter().flatten() {
            withdraw(conn, UserId(*author)).await?;
        }
        Ok(u64::try_from(authors.len()).unwrap_or(0))
    }

    pub async fn candidates(&self, day: Date) -> StoreResult<Vec<Candidate>> {
        self.store()
            .timed("live.candidates", async {
                let mut conn = self.store().acquire().await?;
                let ranked = candidates(&mut conn, day).await?;
                let (rows, scores): (Vec<PasteRow>, Vec<f64>) =
                    ranked.into_iter().take(TODAY_CANDIDATES).unzip();
                let metas = metas(self.store().keys(), rows).await?;
                Ok(metas
                    .into_iter()
                    .zip(scores)
                    .map(|(paste, score)| Candidate { paste, score })
                    .collect())
            })
            .await
    }

    pub async fn veto(
        &self,
        actor: &ModActor,
        reason: &str,
        now: OffsetDateTime,
    ) -> StoreResult<PickOutcome> {
        validate::staff(actor)?;
        let reason = validate::reason(reason)?;
        if reason.is_empty() {
            return Err(InvalidValue("reason").into());
        }
        let now = now.to_offset(time::UtcOffset::UTC);
        let day = now.date();
        if now.time() >= VETO_UNTIL {
            return Err(Error::Refused(Refusal::VetoClosed).into());
        }
        self.store()
            .timed("live.veto", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock(&mut tx, TODAY_LOCK, day.to_julian_day()).await?;
                let existing: Option<PickRow> = sqlx::query_as(EXISTING_LOCK)
                    .bind(day)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let Some((_, Some(vetoed), author, _, state, _)) = existing else {
                    return Err(Error::Refused(Refusal::NoPick).into());
                };
                if PickState::parse(&state)? != PickState::Picked {
                    return Err(Error::Refused(Refusal::NoPick).into());
                }
                let place = format!("today/{day}/{vetoed}");
                let dek = self
                    .store()
                    .keys()
                    .object_key_or_create(&mut tx, Domain::SOCIAL, &place)
                    .await?;
                let sealed = keys::seal_text(
                    &dek,
                    Purpose::TODAY_VETO,
                    &Binding::new(VETOES, "reason", &place, 0),
                    reason,
                )?
                .ok_or(InvalidValue("reason"))?;
                sqlx::query(INSERT_VETO)
                    .bind(day)
                    .bind(&vetoed)
                    .bind(actor.id.0)
                    .bind(sealed)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DELETE_PICK)
                    .bind(day)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DROP_EVENT)
                    .bind(&vetoed)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if let Some(author) = author {
                    withdraw(&mut tx, UserId(author)).await?;
                }
                let chosen = choose(&mut tx, day).await?;
                record(&mut tx, day, chosen.as_ref()).await?;
                let replacement = chosen.as_ref().map(|(row, _)| row.id.clone());
                let target = day.to_string();
                audit::append(
                    self.store().keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: "today.veto",
                        target_type: "today",
                        target_id: &target,
                        reason,
                        details: json!({"paste_id": vetoed, "replacement": replacement}),
                    },
                )
                .await?;
                let outcome = outcome(self.store().keys(), day, now, chosen).await?;
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_core_today_picks_total", "outcome" => "vetoed")
                    .increment(1);
                Ok(outcome)
            })
            .await
    }

    pub async fn veto_reasons(&self, day: Date) -> StoreResult<HashMap<String, String>> {
        self.store()
            .timed("live.veto_reasons", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
                    "SELECT paste_id, reason_sealed FROM daily_vetoes WHERE day = $1",
                )
                .bind(day)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
                let mut out = HashMap::with_capacity(rows.len());
                for (paste, sealed) in rows {
                    let place = format!("today/{day}/{paste}");
                    let Some(dek) = self
                        .store()
                        .keys()
                        .object_key(&mut conn, Domain::SOCIAL, &place)
                        .await?
                    else {
                        continue;
                    };
                    let reason = keys::open_text(
                        Some(&dek),
                        Purpose::TODAY_VETO,
                        &Binding::new(VETOES, "reason", &place, 0),
                        Some(&sealed),
                    )?;
                    out.insert(paste, reason);
                }
                Ok(out)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pick_window_and_veto_close_are_fixed() {
        assert_eq!(PICK_AT, time::macros::time!(0:10));
        assert_eq!(VETO_UNTIL, time::macros::time!(23:59));
        let day = time::macros::date!(2026 - 11 - 08);
        assert_eq!(
            day_start(day),
            time::macros::datetime!(2026-11-08 00:00 UTC)
        );
        for state in [PickState::Picked, PickState::None, PickState::Removed] {
            assert_eq!(PickState::parse(state.as_str()).ok(), Some(state));
        }
    }
}
