use std::collections::BTreeMap;

use time::{Date, OffsetDateTime};

use crate::Store;
use crate::counters::day_in_range;
use crate::db::{self, TRENDING_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::rows::{PasteRow, listable, paste_columns, unlock_all};
use crate::types::{
    InvalidValue, PasteId, TRENDING_MAX, TrendingItem, TrendingPage, TrendingReport,
    UNIQUES_ENTRIES_MAX, UNIQUES_PER_DAY_MAX,
};

const CHUNK: usize = 1000;

macro_rules! eligible {
    () => {
        concat!(
            listable!("p"),
            " AND NOT p.burn_after_read AND p.max_views IS NULL \
             AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.paste_id = p.id \
             AND r.status = 'open') \
             AND NOT EXISTS (SELECT 1 FROM scan_flags f WHERE f.paste_id = p.id \
             AND f.status IN ('open', 'confirmed') AND f.flag_type IN ('personal_data', \
             'secret_leak', 'malicious_link', 'blocked_hash_match'))"
        )
    };
}

pub(crate) const ADD_UNIQUES: &str = "INSERT INTO paste_uniques (paste_id, day, uniques) \
     SELECT v.id, v.day, v.n FROM unnest($1::text[], $2::date[], $3::int4[]) AS v(id, day, n) \
     JOIN pastes p ON p.id = v.id WHERE p.status <> 'deleted' ORDER BY v.id, v.day \
     ON CONFLICT (paste_id, day) DO UPDATE \
     SET uniques = least(500, paste_uniques.uniques + EXCLUDED.uniques)";
pub(crate) const CLEAR: &str = "DELETE FROM trending";
pub(crate) const COMPUTE: &str = concat!(
    "WITH clock AS (SELECT now() AS at, (now() AT TIME ZONE 'UTC')::date AS today), \
     u AS (SELECT pu.paste_id, sum(least(pu.uniques, 500))::int4 AS uniques, \
           sum(least(pu.uniques, 500) * power(2::float8, -(CASE WHEN pu.day = k.today \
           THEN extract(epoch FROM (k.at - (k.today::timestamp AT TIME ZONE 'UTC'))) / 2 \
           ELSE extract(epoch FROM (k.at - ((pu.day::timestamp + interval '12 hours') \
           AT TIME ZONE 'UTC'))) END) / 86400)) AS weight \
           FROM paste_uniques pu CROSS JOIN clock k \
           WHERE pu.day BETWEEN k.today - 3 AND k.today GROUP BY pu.paste_id), \
     c AS (SELECT e.id, e.created_at, e.uniques, e.score, e.author FROM u CROSS JOIN clock k \
           CROSS JOIN LATERAL (SELECT p.id, p.created_at, u.uniques, \
           round((u.weight / (1 + greatest(0, extract(epoch FROM (k.at - p.created_at)) \
           / 86400 - 7) / 7))::numeric, 4)::float8 AS score, \
           COALESCE(p.owner_id::text, 'ip:' || encode(p.creator_ip_hash, 'hex'), \
           'paste:' || p.id) AS author \
           FROM pastes p WHERE p.id = u.paste_id AND ",
    eligible!(),
    " OFFSET 0) AS e WHERE u.uniques >= 5), \
     q AS (SELECT c.id, c.created_at, c.uniques, c.score, row_number() OVER (PARTITION BY \
           c.author ORDER BY c.score DESC, c.uniques DESC, c.created_at DESC, c.id DESC) AS nth \
           FROM c WHERE c.score >= 0.0001), \
     r AS (SELECT q.id, q.score, q.uniques, row_number() OVER (ORDER BY q.score DESC, \
           q.uniques DESC, q.created_at DESC, q.id DESC)::int2 AS rank FROM q WHERE q.nth <= 3 \
           ORDER BY q.score DESC, q.uniques DESC, q.created_at DESC, q.id DESC LIMIT 100), \
     ins AS (INSERT INTO trending (rank, paste_id, score, uniques, computed_at) \
             SELECT r.rank, r.id, r.score, r.uniques, (SELECT at FROM clock) FROM r RETURNING 1) \
     SELECT (SELECT count(*) FROM c), (SELECT count(*) FROM ins)"
);
pub(crate) const READ: &str = concat!(
    "SELECT t.rank, t.score, t.uniques, ",
    paste_columns!(),
    " FROM trending t JOIN pastes p ON p.id = t.paste_id \
     JOIN discovery d ON d.paste_id = t.paste_id WHERE ",
    eligible!(),
    " ORDER BY t.rank LIMIT $1"
);
pub(crate) const COMPUTED_AT: &str = "SELECT max(computed_at) FROM trending";

#[derive(sqlx::FromRow)]
struct TrendingRow {
    rank: i16,
    score: f64,
    uniques: i32,
    #[sqlx(flatten)]
    paste: PasteRow,
}

pub(crate) async fn add_uniques(
    store: &Store,
    entries: &[(PasteId, Date, i32)],
) -> StoreResult<u64> {
    if entries.len() > UNIQUES_ENTRIES_MAX {
        return Err(StoreError::Invalid(InvalidValue("uniques")));
    }
    let today = OffsetDateTime::now_utc().date();
    let mut totals: BTreeMap<(&str, Date), i32> = BTreeMap::new();
    for (id, day, count) in entries {
        if !day_in_range(*day, today) {
            return Err(StoreError::Invalid(InvalidValue("day")));
        }
        if !(1..=UNIQUES_PER_DAY_MAX).contains(count) {
            return Err(StoreError::Invalid(InvalidValue("uniques")));
        }
        let total = totals.entry((id.as_str(), *day)).or_insert(0);
        *total = (*total + count).min(UNIQUES_PER_DAY_MAX);
    }
    let rows: Vec<((&str, Date), i32)> = totals.into_iter().collect();
    let mut applied = 0u64;
    let mut conn = store.acquire().await?;
    for chunk in rows.chunks(CHUNK) {
        let ids: Vec<&str> = chunk.iter().map(|((id, _), _)| *id).collect();
        let days: Vec<Date> = chunk.iter().map(|((_, day), _)| *day).collect();
        let counts: Vec<i32> = chunk.iter().map(|(_, count)| *count).collect();
        let done = sqlx::query(ADD_UNIQUES)
            .bind(&ids)
            .bind(&days)
            .bind(&counts)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        applied += done.rows_affected();
    }
    Ok(applied)
}

pub(crate) async fn compute(store: &Store) -> StoreResult<TrendingReport> {
    let mut tx = store.begin().await?;
    db::xact_lock(&mut tx, TRENDING_LOCK, 0).await?;
    sqlx::query(CLEAR).execute(&mut *tx).await.map_err(db::db)?;
    let (candidates, ranked): (i64, i64) = sqlx::query_as(COMPUTE)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    let report = TrendingReport {
        candidates: u64::try_from(candidates).unwrap_or(0),
        ranked: u64::try_from(ranked).unwrap_or(0),
    };
    tracing::info!(
        code = "trending_computed",
        candidates = report.candidates,
        ranked = report.ranked
    );
    Ok(report)
}

pub(crate) async fn read(store: &Store, limit: u32) -> StoreResult<TrendingPage> {
    if !(1..=TRENDING_MAX).contains(&limit) {
        return Err(StoreError::Invalid(InvalidValue("limit")));
    }
    let mut conn = store.acquire().await?;
    let computed_at: Option<OffsetDateTime> = sqlx::query_scalar(COMPUTED_AT)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut rows: Vec<TrendingRow> = sqlx::query_as(READ)
        .bind(i64::from(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    unlock_all(store.keys(), rows.iter_mut().map(|row| &mut row.paste)).await?;
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(TrendingItem {
                rank: row.rank,
                score: row.score,
                uniques: row.uniques,
                paste: row.paste.into_meta()?,
            })
        })
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(TrendingPage { computed_at, items })
}
