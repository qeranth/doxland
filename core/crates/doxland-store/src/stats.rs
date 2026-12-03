use std::time::{Duration, Instant};

use time::{Date, OffsetDateTime};
use tokio::sync::Mutex;

use crate::Store;
use crate::db::{self, STATS_LOCK};
use crate::error::StoreResult;
use crate::rows::listable;
use crate::types::{Kind, ModStats, PublicStats, PublicStatsV2, StatsRollup};

pub(crate) const PUBLIC_TTL: Duration = Duration::from_secs(5);
pub(crate) const PUBLIC_V2_TTL: Duration = Duration::from_mins(1);
pub(crate) const STATS_DAYS: i32 = 30;
pub(crate) const TOP_SYNTAXES: i64 = 10;

macro_rules! live_count {
    ($status:literal) => {
        concat!(
            "((SELECT count(*) FROM pastes WHERE status = '",
            $status,
            "' AND (expires_at IS NULL OR expires_at > now())) - (SELECT count(*) FROM pastes \
             WHERE consumed_at <= now() - interval '60 seconds' AND status = '",
            $status,
            "' AND (expires_at IS NULL OR expires_at > now())))"
        )
    };
}

pub(crate) const PUBLIC: &str = concat!(
    "SELECT ",
    live_count!("active"),
    ", (SELECT count(*) FROM pastes p WHERE ",
    listable!("p"),
    " AND p.created_at > now() - interval '24 hours')"
);

pub(crate) const MODERATION: &str = concat!(
    "SELECT ",
    live_count!("active"),
    " AS active_pastes, (SELECT count(*) FROM pastes p WHERE ",
    listable!("p"),
    " AND p.created_at > now() - interval '24 hours') AS pastes_last_24h, ",
    live_count!("hidden"),
    " AS hidden_pastes, ",
    live_count!("removed"),
    " AS removed_pastes, \
     (SELECT count(*) FROM reports WHERE status = 'open') AS open_reports, \
     (SELECT count(*) FROM scan_flags WHERE status = 'open') AS open_flags, \
     (SELECT count(*) FROM banned_actors WHERE lifted_at IS NULL \
      AND (expires_at IS NULL OR expires_at > now())) AS active_bans, \
     (SELECT count(*) FROM blocked_hashes) AS blocked_hashes, \
     (SELECT count(*) FROM appeals WHERE status = 'open') AS open_appeals, \
     (SELECT count(*) FROM collections WHERE status = 'hidden') AS hidden_collections, \
     (SELECT count(*) FROM channel_restrictions WHERE lifted_at IS NULL \
      AND (expires_at IS NULL OR expires_at > now())) AS channel_restrictions"
);

pub(crate) const UTC_TODAY: &str = "SELECT (now() AT TIME ZONE 'UTC')::date";
pub(crate) const MISSING_DAYS: &str = "SELECT ($1::date - g.n) FROM generate_series(2, $2) AS g(n) \
     WHERE NOT EXISTS (SELECT 1 FROM daily_stats s WHERE s.day = $1::date - g.n) ORDER BY 1";
pub(crate) const ROLLUP_DAY: &str = "INSERT INTO daily_stats AS s (day, pastes, public_pastes, \
     computed_at) SELECT $1::date, count(*)::int4, \
     (count(*) FILTER (WHERE visibility = 'public' AND NOT encrypted))::int4, now() \
     FROM pastes WHERE created_at >= ($1::date)::timestamp AT TIME ZONE 'UTC' \
     AND created_at < ($1::date + 1)::timestamp AT TIME ZONE 'UTC' \
     ON CONFLICT (day) DO UPDATE SET pastes = EXCLUDED.pastes, \
     public_pastes = EXCLUDED.public_pastes, computed_at = EXCLUDED.computed_at WHERE $2 \
     RETURNING s.day";
pub(crate) const CLEAR_SYNTAX_DAY: &str = "DELETE FROM daily_syntax_stats WHERE day = $1";
pub(crate) const ROLLUP_SYNTAX_DAY: &str = "INSERT INTO daily_syntax_stats (day, syntax, pastes) \
     SELECT $1::date, syntax, count(*)::int4 FROM pastes \
     WHERE created_at >= ($1::date)::timestamp AT TIME ZONE 'UTC' \
     AND created_at < ($1::date + 1)::timestamp AT TIME ZONE 'UTC' \
     AND visibility = 'public' AND NOT encrypted GROUP BY syntax";
pub(crate) const DAYS: &str = "SELECT ($1::date - 29 + g.n) AS day, COALESCE(s.pastes, 0) \
     FROM generate_series(0, 29) AS g(n) LEFT JOIN daily_stats s ON s.day = $1::date - 29 + g.n \
     ORDER BY g.n";
pub(crate) const SYNTAXES: &str = "SELECT syntax, sum(pastes)::int8 FROM daily_syntax_stats \
     WHERE day BETWEEN $1::date - 29 AND $1::date AND syntax <> 'text' GROUP BY syntax \
     ORDER BY 2 DESC, 1 LIMIT $2";
pub(crate) const KINDS: &str = concat!(
    "SELECT p.kind, count(*) FROM pastes p WHERE ",
    listable!("p"),
    " AND NOT p.encrypted AND p.created_at > now() - interval '30 days' GROUP BY p.kind"
);
pub(crate) const TOTALS: &str = concat!(
    "SELECT ",
    live_count!("active"),
    ", ((SELECT count(*) FROM pastes WHERE status = 'active' AND visibility = 'public') \
     - (SELECT count(*) FROM pastes WHERE status = 'active' AND visibility = 'public' \
     AND expires_at <= now()) - (SELECT count(*) FROM pastes WHERE status = 'active' \
     AND visibility = 'public' AND consumed_at IS NOT NULL \
     AND (expires_at IS NULL OR expires_at > now()))), (SELECT count(*) FROM pastes p WHERE ",
    listable!("p"),
    " AND p.created_at > now() - interval '24 hours'), \
     (SELECT count(*) FROM collections WHERE visibility = 'public' AND status = 'active')"
);

#[derive(Debug, Default)]
pub(crate) struct Cache {
    public: Mutex<Option<(Instant, PublicStats)>>,
    public_v2: Mutex<Option<(Instant, PublicStatsV2)>>,
}

#[derive(sqlx::FromRow)]
struct ModStatsRow {
    active_pastes: i64,
    pastes_last_24h: i64,
    hidden_pastes: i64,
    removed_pastes: i64,
    open_reports: i64,
    open_flags: i64,
    active_bans: i64,
    blocked_hashes: i64,
    open_appeals: i64,
    hidden_collections: i64,
    channel_restrictions: i64,
}

pub(crate) async fn public(store: &Store) -> StoreResult<PublicStats> {
    let mut cached = store.stats.public.lock().await;
    if let Some((at, stats)) = *cached
        && at.elapsed() < PUBLIC_TTL
    {
        return Ok(stats);
    }
    let mut conn = store.acquire().await?;
    let (active_pastes, pastes_last_24h): (i64, i64) = sqlx::query_as(PUBLIC)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let stats = PublicStats {
        active_pastes,
        pastes_last_24h,
    };
    *cached = Some((Instant::now(), stats));
    Ok(stats)
}

pub(crate) async fn moderation(store: &Store) -> StoreResult<ModStats> {
    let mut conn = store.acquire().await?;
    let row: ModStatsRow = sqlx::query_as(MODERATION)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(ModStats {
        active_pastes: row.active_pastes,
        pastes_last_24h: row.pastes_last_24h,
        hidden_pastes: row.hidden_pastes,
        removed_pastes: row.removed_pastes,
        open_reports: row.open_reports,
        open_flags: row.open_flags,
        active_bans: row.active_bans,
        blocked_hashes: row.blocked_hashes,
        open_appeals: row.open_appeals,
        hidden_collections: row.hidden_collections,
        channel_restrictions: row.channel_restrictions,
    })
}

async fn rollup_day(conn: &mut sqlx::PgConnection, day: Date, rewrite: bool) -> StoreResult<bool> {
    let written: Option<Date> = sqlx::query_scalar(ROLLUP_DAY)
        .bind(day)
        .bind(rewrite)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if written.is_none() {
        return Ok(false);
    }
    sqlx::query(CLEAR_SYNTAX_DAY)
        .bind(day)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(ROLLUP_SYNTAX_DAY)
        .bind(day)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(true)
}

pub(crate) async fn rollup(store: &Store) -> StoreResult<StatsRollup> {
    let mut tx = store.begin().await?;
    db::xact_lock(&mut tx, STATS_LOCK, 0).await?;
    let today: Date = sqlx::query_scalar(UTC_TODAY)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let missing: Vec<Date> = sqlx::query_scalar(MISSING_DAYS)
        .bind(today)
        .bind(STATS_DAYS - 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut days = 0u32;
    for day in missing {
        if rollup_day(&mut tx, day, false).await? {
            days += 1;
        }
    }
    for day in [today.previous_day().unwrap_or(today), today] {
        if rollup_day(&mut tx, day, true).await? {
            days += 1;
        }
    }
    tx.commit().await.map_err(db::db)?;
    Ok(StatsRollup { days })
}

fn kind_counts(counted: Vec<(Option<String>, i64)>) -> StoreResult<(Vec<(Kind, i64)>, i64)> {
    let mut kinds: Vec<(Kind, i64)> = Kind::ALL.iter().map(|kind| (*kind, 0)).collect();
    let mut pending = 0;
    for (kind, count) in counted {
        match kind.as_deref().map(Kind::parse) {
            None => pending += count,
            Some(Ok(kind)) => {
                if let Some(slot) = kinds.iter_mut().find(|(known, _)| *known == kind) {
                    slot.1 += count;
                }
            }
            Some(Err(_)) => return Err(db::corrupt_row("kind")),
        }
    }
    Ok((kinds, pending))
}

pub(crate) async fn public_v2(store: &Store) -> StoreResult<PublicStatsV2> {
    let mut cached = store.stats.public_v2.lock().await;
    if let Some((at, stats)) = cached.as_ref()
        && at.elapsed() < PUBLIC_V2_TTL
    {
        return Ok(stats.clone());
    }
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let today: Date = sqlx::query_scalar(UTC_TODAY)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let days: Vec<(Date, i32)> = sqlx::query_as(DAYS)
        .bind(today)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let syntaxes: Vec<(String, i64)> = sqlx::query_as(SYNTAXES)
        .bind(today)
        .bind(TOP_SYNTAXES)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let counted: Vec<(Option<String>, i64)> = sqlx::query_as(KINDS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let (active_pastes, public_pastes, pastes_last_24h, collections): (i64, i64, i64, i64) =
        sqlx::query_as(TOTALS)
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    let (kinds, kinds_pending) = kind_counts(counted)?;
    let stats = PublicStatsV2 {
        kinds,
        kinds_pending,
        pastes_30d: days.iter().map(|(_, pastes)| i64::from(*pastes)).sum(),
        days,
        syntaxes,
        active_pastes,
        public_pastes,
        pastes_last_24h,
        collections,
        computed_at: OffsetDateTime::now_utc(),
    };
    *cached = Some((Instant::now(), stats.clone()));
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_counts_keep_every_kind_in_order_and_count_pending_apart() {
        let (kinds, pending) = kind_counts(vec![
            (Some("log".to_owned()), 3),
            (None, 4),
            (Some("text".to_owned()), 9),
        ])
        .unwrap();
        assert_eq!(pending, 4);
        assert_eq!(kinds.len(), Kind::ALL.len());
        assert_eq!(kinds[0], (Kind::Text, 9));
        assert_eq!(kinds[4], (Kind::Log, 3));
        assert_eq!(kinds.iter().filter(|(_, n)| *n == 0).count(), 6);
        assert!(kind_counts(vec![(Some("person".to_owned()), 1)]).is_err());
    }
}
