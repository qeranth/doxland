use std::time::Instant;

use time::{Duration, OffsetDateTime};

use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::social::notifications::{DELIVERY_RETENTION, READ_RETENTION, RETENTION};

pub const BATCH: i64 = 1000;
pub const FOLLOW_NOTICE_RETENTION: Duration = Duration::days(30);

pub(crate) const STEPS: [(&str, &str); 4] = [
    (
        "notifications_read",
        "DELETE FROM notifications WHERE ctid = ANY(ARRAY(SELECT ctid FROM notifications \
         WHERE read_at IS NOT NULL AND read_at < $1 ORDER BY read_at LIMIT $2))",
    ),
    (
        "notifications_old",
        "DELETE FROM notifications WHERE ctid = ANY(ARRAY(SELECT ctid FROM notifications \
         WHERE created_at < $1 ORDER BY created_at LIMIT $2))",
    ),
    (
        "deliveries",
        "DELETE FROM notify_deliveries WHERE ctid = ANY(ARRAY(SELECT ctid FROM notify_deliveries \
         WHERE created_at < $1 ORDER BY created_at LIMIT $2))",
    ),
    (
        "follow_notices",
        "DELETE FROM follow_notices WHERE ctid = ANY(ARRAY(SELECT ctid FROM follow_notices \
         WHERE notified_at < $1 ORDER BY notified_at LIMIT $2))",
    ),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub deleted: u64,
    pub truncated: bool,
}

fn cutoff(step: usize, now: OffsetDateTime) -> OffsetDateTime {
    match step {
        0 => now - READ_RETENTION,
        1 => now - RETENTION,
        2 => now - DELIVERY_RETENTION,
        _ => now - FOLLOW_NOTICE_RETENTION,
    }
}

impl Store {
    pub async fn prune_social(
        &self,
        now: OffsetDateTime,
        deadline: Instant,
    ) -> StoreResult<PruneReport> {
        self.timed("prune_social", async {
            let mut report = PruneReport::default();
            for (at, &(name, sql)) in STEPS.iter().enumerate() {
                let mut total = 0;
                loop {
                    if Instant::now() >= deadline {
                        report.truncated = true;
                        return Ok(report);
                    }
                    let mut conn = self.acquire().await?;
                    let deleted = sqlx::query(sql)
                        .bind(cutoff(at, now))
                        .bind(BATCH)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                    total += deleted;
                    if deleted < u64::try_from(BATCH).unwrap_or(u64::MAX) {
                        break;
                    }
                }
                if total > 0 {
                    tracing::info!(code = "social_prune", step = name, rows = total);
                }
                report.deleted += total;
            }
            Ok(report)
        })
        .await
    }
}
