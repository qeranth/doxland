use super::{DAILY_KEEP_DAYS, Friends, utc_today};
use crate::db;
use crate::error::StoreResult;

pub const PRUNE_BATCH: i64 = 5_000;

const LAPSED: &str = "DELETE FROM friend_requests WHERE ctid = ANY(ARRAY(SELECT ctid FROM friend_requests \
     WHERE expires_day <= $1 LIMIT $2))";
const HOLDS: &str = "DELETE FROM friend_holds WHERE ctid = ANY(ARRAY(SELECT ctid FROM friend_holds \
     WHERE until_day <= $1 LIMIT $2))";
const DAILY: &str = "DELETE FROM friend_daily WHERE ctid = ANY(ARRAY(SELECT ctid FROM friend_daily \
     WHERE day < $1 LIMIT $2))";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub requests: u64,
    pub holds: u64,
    pub daily: u64,
    pub more: bool,
}

impl Friends<'_> {
    pub async fn prune(&self) -> StoreResult<PruneReport> {
        self.store()
            .timed("friends.prune", async {
                let today = utc_today();
                let oldest = today
                    .checked_sub(time::Duration::days(DAILY_KEEP_DAYS))
                    .ok_or_else(|| db::corrupt_row("day"))?;
                let mut conn = self.store().acquire().await?;
                let mut report = PruneReport::default();
                for (sql, day, slot) in [
                    (LAPSED, today, &mut report.requests),
                    (HOLDS, today, &mut report.holds),
                    (DAILY, oldest, &mut report.daily),
                ] {
                    *slot = sqlx::query(sql)
                        .bind(day)
                        .bind(PRUNE_BATCH)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                }
                let full = u64::try_from(PRUNE_BATCH).unwrap_or(u64::MAX);
                report.more = [report.requests, report.holds, report.daily]
                    .iter()
                    .any(|done| *done >= full);
                metrics::counter!("doxland_core_friends_total", "op" => "prune", "outcome" => "ok")
                    .increment(1);
                Ok(report)
            })
            .await
    }
}
