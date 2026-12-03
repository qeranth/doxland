use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::rows::OutboxRow;
use crate::types::{EventType, InvalidValue, OutboxEvent, PasteMeta, PasteStatus};

const CLAIM_MAX: u32 = 1000;
const MARK_MAX: usize = 10_000;
const SECOND_FORMAT: &[BorrowedFormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");

pub(crate) fn rfc3339_seconds(at: OffsetDateTime) -> StoreResult<String> {
    at.to_offset(time::UtcOffset::UTC)
        .format(SECOND_FORMAT)
        .map_err(|_| StoreError::Invalid(InvalidValue("timestamp")))
}

pub(crate) async fn push(
    conn: &mut PgConnection,
    trace: Option<&str>,
    event: EventType,
    paste_id: &str,
    payload: &Value,
) -> StoreResult<()> {
    if !payload.is_object() {
        return Err(StoreError::Invalid(InvalidValue("outbox payload")));
    }
    sqlx::query(
        "INSERT INTO outbox (event_type, paste_id, payload, traceparent) VALUES ($1, $2, $3, $4)",
    )
    .bind(event.as_str())
    .bind(paste_id)
    .bind(payload)
    .bind(trace)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) fn created_payload(meta: &PasteMeta) -> StoreResult<Value> {
    Ok(json!({
        "paste_id": meta.id.as_str(),
        "blob_hash": meta.blob_hash.map(|hash| hash.to_hex()),
        "visibility": meta.visibility.as_str(),
        "encrypted": meta.encrypted,
        "burn_after_read": meta.burn_after_read,
        "has_password": false,
        "size_bytes": meta.size_bytes,
        "syntax": meta.syntax,
        "created_at": rfc3339_seconds(meta.created_at)?,
    }))
}

pub(crate) fn updated_payload(
    paste_id: &str,
    change: &'static str,
    status: PasteStatus,
    pinned: bool,
) -> Value {
    json!({
        "paste_id": paste_id,
        "change": change,
        "status": status.as_str(),
        "pinned": pinned,
    })
}

pub(crate) const CLAIM: &str = "SELECT id, event_type, paste_id, payload, created_at, traceparent \
     FROM outbox WHERE published_at IS NULL ORDER BY id LIMIT $1";
pub(crate) const MARK_PUBLISHED: &str =
    "UPDATE outbox SET published_at = now() WHERE id = ANY($1) AND published_at IS NULL";

pub(crate) async fn claim(store: &Store, limit: u32) -> StoreResult<Vec<OutboxEvent>> {
    let limit = i64::from(limit.clamp(1, CLAIM_MAX));
    let mut conn = store.acquire().await?;
    let rows: Vec<OutboxRow> = sqlx::query_as(CLAIM)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    rows.into_iter().map(OutboxRow::into_event).collect()
}

pub(crate) async fn mark_published(store: &Store, ids: &[i64]) -> StoreResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    if ids.len() > MARK_MAX {
        return Err(StoreError::Invalid(InvalidValue("outbox ids")));
    }
    if ids.iter().any(|id| *id <= 0) {
        return Err(StoreError::Invalid(InvalidValue("outbox ids")));
    }
    let mut conn = store.acquire().await?;
    sqlx::query(MARK_PUBLISHED)
        .bind(ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}
