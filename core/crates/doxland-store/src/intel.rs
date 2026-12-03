use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::pastes::{SELECT_BY_ID, fetch_row, insert_blob_intel};
use crate::types::{
    BacklogCursor, BacklogItem, BlobHash, Degraded, Dir, IntelApply, IntelObservations, IntelRow,
    IntelStats, InvalidValue, Kind, Lang, PasteId, PasteStatus, Script, SearchConfig,
};
use crate::validate;

pub const BACKLOG_LIMIT_MAX: u32 = 200;
pub const BACKLOG_COUNT_CAP: i64 = 100_000;

pub(crate) const BLOB_INTEL: &str = "SELECT engine, kind, confidence, lang, lang_confidence, \
     script, dir, code_lang, stats, observations, degraded FROM blob_intel \
     WHERE blob_hash = $1 AND engine = $2";
macro_rules! backlog {
    ($after:literal, $limit:literal) => {
        concat!(
            "SELECT p.id, p.blob_hash, p.title, coalesce(p.intel_engine, 0) AS engine, \
             p.created_at, p.revision, p.title_sealed, (SELECT k.wrapped FROM object_keys k \
             WHERE k.domain = 1 AND k.ref = p.id) AS key_wrapped \
             FROM pastes p WHERE coalesce(p.intel_engine, 0) < $1 \
             AND NOT p.encrypted AND p.status <> 'deleted'",
            $after,
            " ORDER BY coalesce(p.intel_engine, 0), p.created_at DESC, p.id DESC LIMIT ",
            $limit
        )
    };
}
pub(crate) const BACKLOG_FIRST: &str = backlog!("", "$2");
pub(crate) const BACKLOG_AFTER: &str = backlog!(
    " AND coalesce(p.intel_engine, 0) >= $2 AND (coalesce(p.intel_engine, 0) > $2 \
     OR (p.created_at, p.id) < ($3, $4))",
    "$5"
);
pub(crate) const BACKLOG_COUNT: &str = "SELECT count(*) FROM (SELECT 1 FROM pastes p \
     WHERE coalesce(p.intel_engine, 0) < $1 AND NOT p.encrypted AND p.status <> 'deleted' \
     LIMIT $2) AS backlog";
pub(crate) const APPLY_LOCK: &str = "SELECT blob_hash, status, encrypted, \
     (visibility = 'public' AND created_at > now() - interval '7 days' \
     AND (kind IS DISTINCT FROM $2 OR lang IS DISTINCT FROM $3)) FROM pastes \
     WHERE id = $1 FOR NO KEY UPDATE";
pub(crate) const APPLY: &str = "UPDATE pastes p SET kind = $2, lang = $3, dir = $4, \
     intel_engine = $5, \
     search_config = CASE WHEN p.search_tsv IS NULL THEN 'simple' ELSE $6::text END, \
     syntax = CASE WHEN p.display = 'auto' AND (p.syntax = 'text' OR p.syntax_detected) \
     THEN $7::text ELSE p.syntax END, \
     syntax_detected = CASE WHEN p.display = 'auto' AND (p.syntax = 'text' OR p.syntax_detected) \
     THEN $7::text <> 'text' ELSE p.syntax_detected END \
     WHERE p.id = $1 RETURNING p.search_tsv IS NOT NULL, p.created_at";

#[derive(sqlx::FromRow)]
pub(crate) struct IntelRecord {
    engine: i32,
    kind: String,
    confidence: i16,
    lang: String,
    lang_confidence: i16,
    script: String,
    dir: String,
    code_lang: String,
    stats: Value,
    observations: Value,
    degraded: Option<String>,
}

fn corrupt<E>(_: E) -> StoreError {
    db::corrupt_row("blob intel")
}

impl IntelRecord {
    pub(crate) fn into_row(self) -> StoreResult<IntelRow> {
        let row = IntelRow {
            engine: u16::try_from(self.engine).map_err(corrupt)?,
            kind: Kind::parse(&self.kind).map_err(corrupt)?,
            confidence: u8::try_from(self.confidence).map_err(corrupt)?,
            lang: Lang::parse(&self.lang).map_err(corrupt)?,
            lang_confidence: u8::try_from(self.lang_confidence).map_err(corrupt)?,
            script: Script::parse(&self.script).map_err(corrupt)?,
            dir: Dir::parse(&self.dir).map_err(corrupt)?,
            code_lang: self.code_lang,
            stats: serde_json::from_value::<IntelStats>(self.stats).map_err(corrupt)?,
            observations: serde_json::from_value::<IntelObservations>(self.observations)
                .map_err(corrupt)?,
            degraded: self
                .degraded
                .as_deref()
                .map(Degraded::parse)
                .transpose()
                .map_err(corrupt)?,
        };
        validate::intel(&row).map_err(corrupt)?;
        Ok(row)
    }
}

#[derive(sqlx::FromRow)]
struct BacklogRow {
    id: String,
    blob_hash: Option<[u8; 32]>,
    title: String,
    engine: i32,
    created_at: OffsetDateTime,
    revision: i32,
    title_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
}

impl BacklogRow {
    fn into_item(self, dek: Option<&doxland_seal::DataKey>) -> StoreResult<BacklogItem> {
        let title = if self.title_sealed.is_some() {
            crate::keys::open_text(
                dek,
                doxland_seal::registry::Purpose::TITLE,
                &crate::rows::paste_binding(
                    "title",
                    &self.id,
                    u32::try_from(self.revision).map_err(|_| db::corrupt_row("revision"))?,
                ),
                self.title_sealed.as_deref(),
            )?
        } else {
            self.title
        };
        Ok(BacklogItem {
            paste_id: PasteId::parse(&self.id).map_err(|_| db::corrupt_row("paste id"))?,
            blob_hash: BlobHash(self.blob_hash.ok_or_else(|| db::corrupt_row("blob hash"))?),
            title,
            engine: u16::try_from(self.engine).map_err(|_| db::corrupt_row("intel engine"))?,
            created_at: self.created_at,
        })
    }
}

fn engine_bound(engine: u16) -> StoreResult<i32> {
    if engine == 0 {
        return Err(StoreError::Invalid(InvalidValue("engine")));
    }
    Ok(i32::from(engine))
}

pub(crate) async fn fetch_blob_intel(
    conn: &mut PgConnection,
    hash: &BlobHash,
    engine: u16,
) -> StoreResult<Option<IntelRow>> {
    let engine = engine_bound(engine)?;
    let record: Option<IntelRecord> = sqlx::query_as(BLOB_INTEL)
        .bind(hash.0)
        .bind(engine)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    record.map(IntelRecord::into_row).transpose()
}

pub(crate) async fn blob_intel(
    store: &Store,
    hash: &BlobHash,
    engine: u16,
) -> StoreResult<Option<IntelRow>> {
    let mut conn = store.acquire().await?;
    fetch_blob_intel(&mut conn, hash, engine).await
}

pub(crate) async fn backlog(
    store: &Store,
    engine: u16,
    after: Option<&BacklogCursor>,
    limit: u32,
) -> StoreResult<Vec<BacklogItem>> {
    let engine = engine_bound(engine)?;
    if !(1..=BACKLOG_LIMIT_MAX).contains(&limit) {
        return Err(StoreError::Invalid(InvalidValue("limit")));
    }
    let limit = i64::from(limit);
    let mut conn = store.acquire().await?;
    let rows: Vec<BacklogRow> = match after {
        None => {
            sqlx::query_as(BACKLOG_FIRST)
                .bind(engine)
                .bind(limit)
                .fetch_all(&mut *conn)
                .await
        }
        Some(cursor) => {
            sqlx::query_as(BACKLOG_AFTER)
                .bind(engine)
                .bind(i32::from(cursor.engine))
                .bind(cursor.created_at)
                .bind(cursor.paste_id.as_str())
                .bind(limit)
                .fetch_all(&mut *conn)
                .await
        }
    }
    .map_err(db::db)?;
    drop(conn);
    let sealed: Vec<(doxland_seal::Domain, &str, &[u8])> = rows
        .iter()
        .filter(|row| row.title_sealed.is_some())
        .filter_map(|row| {
            row.key_wrapped
                .as_deref()
                .map(|wrapped| (doxland_seal::Domain::PASTE, row.id.as_str(), wrapped))
        })
        .collect();
    let mut keys = store.keys.unwrap_many(&sealed).await?.into_iter();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let dek = if row.title_sealed.is_some() && row.key_wrapped.is_some() {
            keys.next()
        } else {
            None
        };
        out.push(row.into_item(dek.as_ref())?);
    }
    Ok(out)
}

pub(crate) async fn backlog_count(store: &Store, engine: u16) -> StoreResult<i64> {
    let engine = engine_bound(engine)?;
    let mut conn = store.acquire().await?;
    sqlx::query_scalar(BACKLOG_COUNT)
        .persistent(false)
        .bind(engine)
        .bind(BACKLOG_COUNT_CAP)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn apply(
    store: &Store,
    paste_id: &PasteId,
    blob_hash: &BlobHash,
    row: &IntelRow,
    search_config: SearchConfig,
    content_prefix: &str,
) -> StoreResult<IntelApply> {
    validate::intel(row)?;
    let mut tx = store.begin().await?;
    let locked: Option<(Option<[u8; 32]>, String, bool, bool)> = sqlx::query_as(APPLY_LOCK)
        .bind(paste_id.as_str())
        .bind(row.kind.as_str())
        .bind(row.lang.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let Some((current, status, encrypted, announced)) = locked else {
        return Ok(IntelApply::Stale);
    };
    if current != Some(blob_hash.0) || encrypted || status == PasteStatus::Deleted.as_str() {
        return Ok(IntelApply::Stale);
    }
    insert_blob_intel(&mut tx, blob_hash, row).await?;
    let (searchable, created_at): (bool, time::OffsetDateTime) = sqlx::query_as(APPLY)
        .bind(paste_id.as_str())
        .bind(row.kind.as_str())
        .bind(row.lang.as_str())
        .bind(row.dir.as_str())
        .bind(i32::from(row.engine))
        .bind(search_config.as_str())
        .bind(row.code_lang.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if searchable {
        let mut current = fetch_row(&mut tx, SELECT_BY_ID, paste_id).await?;
        crate::rows::unlock(&store.keys, std::slice::from_mut(&mut current)).await?;
        let title = current.opened_title()?;
        crate::search_index::write(
            store,
            &mut tx,
            &crate::search_index::Indexed {
                paste_id: paste_id.as_str(),
                config: search_config,
                title: &title,
                content: content_prefix,
                created_at,
            },
        )
        .await?;
    }
    crate::channel::append_paste(
        &mut tx,
        paste_id.as_str(),
        announced,
        crate::types::FeedCause::Edited,
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(IntelApply::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlog_statements_bind_in_order() {
        assert!(BACKLOG_FIRST.ends_with("LIMIT $2"));
        assert!(BACKLOG_AFTER.ends_with("LIMIT $5"));
        assert!(BACKLOG_AFTER.contains("(p.created_at, p.id) < ($3, $4)"));
        for sql in [BACKLOG_FIRST, BACKLOG_AFTER, BACKLOG_COUNT] {
            assert!(sql.contains("coalesce(p.intel_engine, 0) < $1"));
            assert!(sql.contains("NOT p.encrypted"));
            assert!(sql.contains("status <> 'deleted'"));
        }
    }
}
