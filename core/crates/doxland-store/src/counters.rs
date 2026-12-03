use std::collections::BTreeMap;

use rand::RngExt;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::types::{InvalidValue, PasteId};

pub(crate) const MAX_VIEW_INCREMENT: i64 = 1 << 40;
pub(crate) const VIEW_CHUNK: usize = 1000;
pub(crate) const VIEW_IDS_MAX: usize = 100_000;
pub(crate) const RECONCILE_BATCH: i64 = 500;

pub(crate) const ADD_VIEWS: &str = "WITH v AS (SELECT * FROM unnest($1::text[], $2::int8[]) AS t(id, n)), \
     u AS (UPDATE pastes p SET views = p.views + v.n FROM v \
           WHERE p.id = v.id AND p.status <> 'deleted' RETURNING p.id, v.n) \
     INSERT INTO paste_views (paste_id, day, views) SELECT id, $3, n FROM u ORDER BY id \
     ON CONFLICT (paste_id, day) DO UPDATE SET views = paste_views.views + EXCLUDED.views";

pub(crate) const LOCK_PASTES_FROM: &str = "SELECT id FROM pastes WHERE id >= $1 ORDER BY id LIMIT $2 \
     FOR NO KEY UPDATE SKIP LOCKED";
pub(crate) const LOCK_PASTES_BEFORE: &str = "SELECT id FROM pastes WHERE id < $1 ORDER BY id LIMIT $2 \
     FOR NO KEY UPDATE SKIP LOCKED";
pub(crate) const FIX_COMMENT_COUNTS: &str = "UPDATE pastes p SET comment_count = c.n \
     FROM (SELECT v.id, (SELECT count(*) FROM comments m WHERE m.paste_id = v.id \
           AND m.status = 'visible')::int4 AS n FROM unnest($1::text[]) AS v(id)) AS c \
     WHERE p.id = c.id AND p.comment_count <> c.n RETURNING p.id";

pub(crate) const LOCK_BLOBS_FROM: &str = "SELECT hash FROM blobs WHERE hash >= $1 ORDER BY hash LIMIT $2 \
     FOR NO KEY UPDATE SKIP LOCKED";
pub(crate) const LOCK_BLOBS_BEFORE: &str = "SELECT hash FROM blobs WHERE hash < $1 ORDER BY hash LIMIT $2 \
     FOR NO KEY UPDATE SKIP LOCKED";
pub(crate) const FIX_REFCOUNTS: &str = "UPDATE blobs b SET refcount = c.n, \
     zero_since = CASE WHEN c.n = 0 THEN COALESCE(b.zero_since, now()) END \
     FROM (SELECT v.hash, ((SELECT count(*) FROM pastes p WHERE p.blob_hash = v.hash) \
           + (SELECT count(*) FROM paste_revisions r WHERE r.blob_hash = v.hash))::int4 AS n \
           FROM unnest($1::bytea[]) AS v(hash)) AS c \
     WHERE b.hash = c.hash AND b.refcount <> c.n RETURNING b.hash";

pub(crate) fn day_in_range(day: Date, today: Date) -> bool {
    let earliest = today.previous_day().unwrap_or(today);
    let latest = today.next_day().unwrap_or(today);
    (earliest..=latest).contains(&day)
}

pub(crate) async fn add_views(
    store: &Store,
    views: &[(PasteId, i64)],
    day: Date,
) -> StoreResult<u64> {
    if !day_in_range(day, OffsetDateTime::now_utc().date()) {
        return Err(StoreError::Invalid(InvalidValue("day")));
    }
    let mut totals: BTreeMap<&str, i64> = BTreeMap::new();
    for (id, count) in views {
        if !(0..=MAX_VIEW_INCREMENT).contains(count) {
            return Err(StoreError::Invalid(InvalidValue("views")));
        }
        let total = totals.entry(id.as_str()).or_insert(0);
        *total = total
            .checked_add(*count)
            .filter(|sum| *sum <= MAX_VIEW_INCREMENT)
            .ok_or(InvalidValue("views"))?;
    }
    totals.retain(|_, count| *count > 0);
    if totals.len() > VIEW_IDS_MAX {
        return Err(StoreError::Invalid(InvalidValue("views")));
    }
    let entries: Vec<(&str, i64)> = totals.into_iter().collect();
    let mut applied = 0u64;
    let mut conn = store.acquire().await?;
    for chunk in entries.chunks(VIEW_CHUNK) {
        let ids: Vec<&str> = chunk.iter().map(|(id, _)| *id).collect();
        let counts: Vec<i64> = chunk.iter().map(|(_, count)| *count).collect();
        let done = sqlx::query(ADD_VIEWS)
            .bind(&ids)
            .bind(&counts)
            .bind(day)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        crate::social::milestones::check(&mut conn, &ids).await?;
        applied += done.rows_affected();
    }
    Ok(applied)
}

async fn locked_ids(conn: &mut PgConnection, start: &str, limit: i64) -> StoreResult<Vec<String>> {
    let mut ids: Vec<String> = sqlx::query_scalar(LOCK_PASTES_FROM)
        .bind(start)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let missing = limit - i64::try_from(ids.len()).unwrap_or(limit);
    if missing > 0 {
        let wrapped: Vec<String> = sqlx::query_scalar(LOCK_PASTES_BEFORE)
            .bind(start)
            .bind(missing)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        ids.extend(wrapped);
    }
    Ok(ids)
}

pub(crate) async fn reconcile_comment_counts(
    conn: &mut PgConnection,
    start: &str,
) -> StoreResult<u64> {
    let ids = locked_ids(conn, start, RECONCILE_BATCH).await?;
    if ids.is_empty() {
        return Ok(0);
    }
    let fixed: Vec<String> = sqlx::query_scalar(FIX_COMMENT_COUNTS)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if !fixed.is_empty() {
        tracing::warn!(
            code = "counter_drift",
            counter = "comment_count",
            fixed = fixed.len(),
            "comment counts were repaired"
        );
    }
    Ok(u64::try_from(fixed.len()).unwrap_or(u64::MAX))
}

pub(crate) fn random_paste_start() -> String {
    PasteId::generate().as_str().to_owned()
}

pub(crate) fn random_blob_start() -> [u8; 32] {
    rand::rng().random()
}

async fn locked_hashes(
    conn: &mut PgConnection,
    start: &[u8; 32],
    limit: i64,
) -> StoreResult<Vec<[u8; 32]>> {
    let mut hashes: Vec<[u8; 32]> = sqlx::query_scalar(LOCK_BLOBS_FROM)
        .bind(start)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let missing = limit - i64::try_from(hashes.len()).unwrap_or(limit);
    if missing > 0 {
        let wrapped: Vec<[u8; 32]> = sqlx::query_scalar(LOCK_BLOBS_BEFORE)
            .bind(start)
            .bind(missing)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        hashes.extend(wrapped);
    }
    Ok(hashes)
}

pub(crate) async fn reconcile_refcounts(
    conn: &mut PgConnection,
    start: &[u8; 32],
) -> StoreResult<u64> {
    let hashes = locked_hashes(conn, start, RECONCILE_BATCH).await?;
    if hashes.is_empty() {
        return Ok(0);
    }
    let fixed: Vec<[u8; 32]> = sqlx::query_scalar(FIX_REFCOUNTS)
        .bind(&hashes)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for hash in &fixed {
        tracing::warn!(
            code = "counter_drift",
            counter = "blob_refcount",
            blob_hash = %hex::encode(hash),
            "blob reference count was repaired"
        );
    }
    Ok(u64::try_from(fixed.len()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn view_days_must_be_near_today() {
        let today = date!(2026 - 10 - 31);
        assert!(day_in_range(today, today));
        assert!(day_in_range(date!(2026 - 10 - 30), today));
        assert!(day_in_range(date!(2026 - 11 - 01), today));
        assert!(!day_in_range(date!(2026 - 10 - 29), today));
        assert!(!day_in_range(date!(2026 - 11 - 02), today));
        assert!(!day_in_range(date!(2025 - 10 - 31), today));
    }
}
