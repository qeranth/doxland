use rand::RngExt;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use super::Live;
use crate::db;
use crate::error::StoreResult;
use crate::types::PasteId;

pub const POOL_WINDOW_DAYS: i64 = 30;
pub(crate) const POOL_LOCK: i32 = 7143;
const TRIES: usize = 16;
const REPACK_SHARE: i64 = 10;

const ADD: &str = "INSERT INTO random_pool (slot, paste_id, created_at) \
     SELECT top.n + v.k, v.id, v.at FROM (SELECT COALESCE(max(slot), 0) AS n FROM random_pool) AS top, \
     unnest($1::text[], $2::timestamptz[]) WITH ORDINALITY AS v(id, at, k) \
     ON CONFLICT (paste_id) DO NOTHING";
const TOP: &str = "SELECT max(slot) FROM random_pool";
const PROBE: &str = "SELECT r.paste_id FROM random_pool r \
     JOIN discovery d ON d.paste_id = r.paste_id \
     JOIN pastes p ON p.id = r.paste_id \
     WHERE r.slot = $1 AND r.created_at > now() - make_interval(days => $2) \
     AND p.status = 'active' AND p.visibility = 'public' AND (p.expires_at IS NULL OR p.expires_at > now())";
const EXPIRE: &str =
    "DELETE FROM random_pool WHERE created_at <= now() - make_interval(days => $1)";
const SHAPE: &str = "SELECT COALESCE(max(slot), 0)::int8, count(*) FROM random_pool";
const LIFT: &str = "UPDATE random_pool r SET slot = m.rn + $1 FROM (SELECT paste_id, \
     row_number() OVER (ORDER BY slot) AS rn FROM random_pool) AS m WHERE r.paste_id = m.paste_id";
const LOWER: &str = "UPDATE random_pool SET slot = slot - $1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RandomPick {
    pub paste_id: PasteId,
    pub tries: usize,
}

pub(crate) async fn pool_add(
    conn: &mut PgConnection,
    rows: &[(&str, OffsetDateTime)],
    now: OffsetDateTime,
) -> StoreResult<u64> {
    let floor = now - Duration::days(POOL_WINDOW_DAYS);
    let fresh: Vec<&(&str, OffsetDateTime)> = rows.iter().filter(|(_, at)| *at > floor).collect();
    if fresh.is_empty() {
        return Ok(0);
    }
    db::xact_lock(conn, POOL_LOCK, 0).await?;
    let ids: Vec<&str> = fresh.iter().map(|(id, _)| *id).collect();
    let ats: Vec<OffsetDateTime> = fresh.iter().map(|(_, at)| *at).collect();
    let added = sqlx::query(ADD)
        .bind(&ids)
        .bind(&ats)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    Ok(added)
}

pub(crate) async fn pool_prune(conn: &mut PgConnection) -> StoreResult<u64> {
    db::xact_lock(conn, POOL_LOCK, 0).await?;
    let expired = sqlx::query(EXPIRE)
        .bind(i32::try_from(POOL_WINDOW_DAYS).unwrap_or(30))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    let (top, count): (i64, i64) = sqlx::query_as(SHAPE)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let holes = top - count;
    if holes > 0 && holes * REPACK_SHARE > top {
        let offset = i32::try_from(top).map_err(|_| db::corrupt_row("random pool"))?;
        sqlx::query(LIFT)
            .bind(offset)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        sqlx::query(LOWER)
            .bind(offset)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        metrics::counter!("doxland_store_random_pool_repacks_total").increment(1);
    }
    metrics::gauge!("doxland_store_random_pool_size")
        .set(f64::from(u32::try_from(count).unwrap_or(u32::MAX)));
    Ok(expired)
}

impl Live<'_> {
    pub async fn random(&self) -> StoreResult<Option<RandomPick>> {
        self.store()
            .timed("live.random", async {
                let mut conn = self.store().acquire().await?;
                let top: Option<i32> = sqlx::query_scalar(TOP)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some(top) = top.filter(|top| *top >= 1) else {
                    metrics::counter!("doxland_store_random_misses_total").increment(1);
                    return Ok(None);
                };
                for tries in 1..=TRIES {
                    let slot = rand::rng().random_range(1..=top);
                    let found: Option<String> = sqlx::query_scalar(PROBE)
                        .bind(slot)
                        .bind(i32::try_from(POOL_WINDOW_DAYS).unwrap_or(30))
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db::db)?;
                    if let Some(id) = found {
                        metrics::histogram!("doxland_store_random_tries")
                            .record(f64::from(u32::try_from(tries).unwrap_or(u32::MAX)));
                        return Ok(Some(RandomPick {
                            paste_id: PasteId::parse(&id)
                                .map_err(|_| db::corrupt_row("paste id"))?,
                            tries,
                        }));
                    }
                }
                metrics::counter!("doxland_store_random_misses_total").increment(1);
                Ok(None)
            })
            .await
    }
}
