use std::collections::HashMap;
use std::collections::hash_map::Entry;

use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::devices::{Prekey, own_device};

use super::{ACK_MAX, Dm, PENDING_MAX, conversation_ref, open_copy, utc_day};
use crate::db;
use crate::error::StoreResult;
use crate::types::{InvalidValue, UserId};

type PendingRow = (Uuid, Uuid, i64, Vec<u8>, Vec<u8>, Uuid);

const TOUCH: &str = "UPDATE dm_devices SET last_fetch_day = $2 WHERE device_id = $1 \
     AND last_fetch_day IS DISTINCT FROM $2";
const PENDING: &str = "SELECT c.copy_id, c.conv_id, c.seq, c.envelope_sealed, c.meta_sealed, \
     CASE WHEN v.user_lo = $2 THEN v.user_hi ELSE v.user_lo END \
     FROM dm_copies c JOIN dm_conversations v ON v.conv_id = c.conv_id \
     WHERE c.recipient_device = $1 AND c.acked_at IS NULL AND c.expires_at > now() \
     ORDER BY c.conv_id, c.seq LIMIT $3";
const PHOTOS: &str = "SELECT conv_id, seq, att_id, variant FROM dm_photos \
     WHERE (conv_id, seq) IN (SELECT * FROM unnest($1::uuid[], $2::int8[])) AND expires_at > now() \
     ORDER BY conv_id, seq, att_id, variant";
const ACK: &str = "UPDATE dm_copies SET acked_at = now() WHERE recipient_device = $1 \
     AND acked_at IS NULL AND copy_id = ANY($2)";
const COUNTS: &str = "SELECT count(*) FILTER (WHERE kind = 1), count(*) FILTER (WHERE kind = 2) \
     FROM dm_prekeys WHERE device_id = $1";
const COUNT: &str = "SELECT count(*) FROM (SELECT 1 FROM dm_copies c JOIN dm_devices d \
     ON d.device_id = c.recipient_device WHERE c.recipient_device = $1 AND d.user_id = $2 \
     AND c.acked_at IS NULL AND c.expires_at > now() LIMIT 100) AS waiting";
const UNREADABLE: &str = "DELETE FROM dm_copies WHERE conv_id = ANY($1)";
const MORE: &str = "SELECT EXISTS (SELECT 1 FROM dm_copies WHERE recipient_device = $1 \
     AND acked_at IS NULL AND expires_at > now() AND (conv_id, seq) > ($2, $3))";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub id: Uuid,
    pub conv_id: Uuid,
    pub seq: i64,
    pub with: UserId,
    pub envelope: Vec<u8>,
    pub meta: Vec<u8>,
    pub photos: Vec<([u8; 16], i16)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCopies {
    pub copies: Vec<Copy>,
    pub more: bool,
    pub prekeys: Prekey,
}

async fn attach_photos(conn: &mut PgConnection, copies: &mut [Copy]) -> StoreResult<()> {
    if copies.is_empty() {
        return Ok(());
    }
    let convs: Vec<Uuid> = copies.iter().map(|copy| copy.conv_id).collect();
    let seqs: Vec<i64> = copies.iter().map(|copy| copy.seq).collect();
    let photos: Vec<(Uuid, i64, Vec<u8>, i16)> = sqlx::query_as(PHOTOS)
        .bind(&convs)
        .bind(&seqs)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (conv_id, seq, att, variant) in photos {
        let att: [u8; 16] = att
            .as_slice()
            .try_into()
            .map_err(|_| db::corrupt_row("att id"))?;
        if let Some(copy) = copies
            .iter_mut()
            .find(|copy| copy.conv_id == conv_id && copy.seq == seq)
        {
            copy.photos.push((att, variant));
        }
    }
    Ok(())
}

impl Dm<'_> {
    pub async fn pending(
        &self,
        user: UserId,
        device: Uuid,
        limit: i64,
    ) -> StoreResult<PendingCopies> {
        let limit = limit.clamp(1, PENDING_MAX);
        self.store()
            .timed("dm.pending", async {
                let now = OffsetDateTime::now_utc();
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, user, device).await?;
                sqlx::query(TOUCH)
                    .bind(device)
                    .bind(utc_day(now))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let rows: Vec<PendingRow> = sqlx::query_as(PENDING)
                    .bind(device)
                    .bind(user.0)
                    .bind(limit)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let mut keys: HashMap<Uuid, DataKey> = HashMap::new();
                let mut unreadable: Vec<Uuid> = Vec::new();
                let mut copies = Vec::with_capacity(rows.len());
                for (id, conv_id, seq, envelope, meta, with) in rows {
                    let dek = match keys.entry(conv_id) {
                        Entry::Occupied(found) => found.into_mut(),
                        Entry::Vacant(slot) => {
                            let found = self
                                .store()
                                .keys()
                                .object_key(
                                    &mut tx,
                                    Domain::CONVERSATION,
                                    &conversation_ref(conv_id),
                                )
                                .await?;
                            let Some(dek) = found else {
                                metrics::counter!("doxland_store_dm_unreadable_total").increment(1);
                                unreadable.push(conv_id);
                                continue;
                            };
                            slot.insert(dek)
                        }
                    };
                    let (envelope, meta) = open_copy(dek, conv_id, seq, device, &envelope, &meta)?;
                    copies.push(Copy {
                        id,
                        conv_id,
                        seq,
                        with: UserId(with),
                        envelope,
                        meta,
                        photos: Vec::new(),
                    });
                }
                if !unreadable.is_empty() {
                    sqlx::query(UNREADABLE)
                        .bind(&unreadable)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                }
                attach_photos(&mut tx, &mut copies).await?;
                let more = match copies.last() {
                    Some(last) => sqlx::query_scalar(MORE)
                        .bind(device)
                        .bind(last.conv_id)
                        .bind(last.seq)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?,
                    None => false,
                };
                let (one_time, fallback): (i64, i64) = sqlx::query_as(COUNTS)
                    .bind(device)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                metrics::histogram!("doxland_store_dm_pending_batch")
                    .record(f64::from(u32::try_from(copies.len()).unwrap_or(u32::MAX)));
                Ok(PendingCopies {
                    copies,
                    more,
                    prekeys: Prekey {
                        one_time,
                        fallback: fallback > 0,
                    },
                })
            })
            .await
    }

    pub async fn pending_count(&self, user: UserId, device: Uuid) -> StoreResult<i64> {
        self.store()
            .timed("dm.pending_count", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_scalar(COUNT)
                    .bind(device)
                    .bind(user.0)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }

    pub async fn ack(&self, user: UserId, device: Uuid, ids: &[Uuid]) -> StoreResult<u64> {
        if ids.is_empty() || ids.len() > ACK_MAX || ids.iter().any(Uuid::is_nil) {
            return Err(InvalidValue("ack").into());
        }
        self.store()
            .timed("dm.ack", async {
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, user, device).await?;
                let acked = sqlx::query(ACK)
                    .bind(device)
                    .bind(ids)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_acks_total").increment(acked);
                Ok(acked)
            })
            .await
    }
}
