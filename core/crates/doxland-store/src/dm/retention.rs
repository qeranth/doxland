use doxland_seal::Domain;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ACKED_KEEP_MINUTES, Dm, WAIT_DAYS, conversation_ref};
use crate::db;
use crate::error::StoreResult;
use crate::keys;

const BATCH: i64 = 1_000;
const ACKED: &str = "DELETE FROM dm_copies WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_copies \
     WHERE acked_at < now() - make_interval(mins => $1) LIMIT $2))";
const EXPIRED: &str = "DELETE FROM dm_copies WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_copies \
     WHERE expires_at <= now() LIMIT $1))";
const SENDS: &str = "DELETE FROM dm_sends WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_sends \
     WHERE expires_at <= now() LIMIT $1))";
const HOLDS: &str = "DELETE FROM dm_holds WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_holds \
     WHERE until <= now() LIMIT $1))";
const DAILY: &str = "DELETE FROM dm_daily WHERE day < current_date - 2";
const PREVIOUS: &str = "UPDATE dm_identities SET previous_version = NULL, previous_sealed = NULL, \
     previous_until = NULL WHERE previous_until <= now()";
const ABANDONED: &str = "DELETE FROM dm_conversations c WHERE c.conv_id IN (SELECT v.conv_id \
     FROM dm_conversations v WHERE v.lo_hidden AND v.hi_hidden \
     AND NOT EXISTS (SELECT 1 FROM dm_copies p WHERE p.conv_id = v.conv_id) \
     AND NOT EXISTS (SELECT 1 FROM dm_photos f WHERE f.conv_id = v.conv_id) LIMIT $1) RETURNING c.conv_id";
const QUEUE: &str = "SELECT count(*) FROM dm_copies WHERE acked_at IS NULL";
const WAITS: &str = "DELETE FROM dm_waits WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_waits \
     WHERE notified_at < now() - make_interval(days => $1) LIMIT $2))";
const WAIT_DAILY: &str = "DELETE FROM dm_wait_daily WHERE day < current_date - 2";
const SERVED: &str = "DELETE FROM dm_served_keys WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_served_keys \
     WHERE expires_at <= now() LIMIT $1))";
pub(crate) const PAIRS: &str = "DELETE FROM dm_bundle_pairs WHERE ctid = ANY(ARRAY(SELECT ctid FROM dm_bundle_pairs \
     WHERE expires_at <= now() LIMIT $1))";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub acked: u64,
    pub expired: u64,
    pub photos: u64,
    pub sends: u64,
    pub holds: u64,
    pub conversations: u64,
    pub waits: u64,
    pub served: u64,
    pub pairs: u64,
    pub queue: i64,
}

impl Dm<'_> {
    pub async fn prune(&self) -> StoreResult<PruneReport> {
        self.store()
            .timed("dm.prune", async {
                let mut report = PruneReport::default();
                let mut tx = self.store().begin().await?;
                report.acked = sqlx::query(ACKED)
                    .bind(i32::try_from(ACKED_KEEP_MINUTES).unwrap_or(10))
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                report.expired = sqlx::query(EXPIRED)
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                report.sends = sqlx::query(SENDS)
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                report.holds = sqlx::query(HOLDS)
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                sqlx::query(DAILY).execute(&mut *tx).await.map_err(db::db)?;
                report.waits = sqlx::query(WAITS)
                    .bind(i32::try_from(WAIT_DAYS).unwrap_or(7))
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                sqlx::query(WAIT_DAILY)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                report.served = sqlx::query(SERVED)
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                report.pairs = sqlx::query(PAIRS)
                    .bind(BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                sqlx::query(PREVIOUS)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let gone: Vec<Uuid> = sqlx::query_scalar(ABANDONED)
                    .bind(BATCH)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let gone_refs: Vec<String> =
                    gone.iter().map(|conv| conversation_ref(*conv)).collect();
                let gone_names: Vec<&str> = gone_refs.iter().map(String::as_str).collect();
                keys::shred(&mut tx, Domain::CONVERSATION, &gone_names).await?;
                report.conversations = u64::try_from(gone.len()).unwrap_or(0);
                report.queue = sqlx::query_scalar(QUEUE)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                report.photos = crate::media::expire_message_photos(
                    self.store(),
                    OffsetDateTime::now_utc(),
                    u32::try_from(BATCH).unwrap_or(1_000),
                )
                .await?;
                Ok(report)
            })
            .await
    }
}
