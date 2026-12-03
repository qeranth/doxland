use std::fmt;

use doxland_media::{Transcoded, Variant};
use doxland_seal::dxs1::{self, Binding};
use doxland_seal::media::{MediaIds, MediaObject};
use doxland_seal::registry::Purpose;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::files::{self, Kind};
use super::uploads::{self, TABLE, UploadRow, upload_columns};
use super::{PROCESS_ATTEMPTS, blocklist, media_ids, upload_ref};
use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::keys::sealed_error;
use crate::types::UserId;

pub(crate) const STAGED_TABLE: &str = "staged_variants";
pub(crate) const FILE_COLUMN: &str = "file";
const PHASH_COLUMN: &str = "phash";
const LEASE_SECONDS: i32 = 120;
const CLAIM_MAX: u32 = 4;

pub(super) const CLAIM: &str = concat!(
    "UPDATE staged_uploads SET state = 'processing', attempts = attempts + 1, retry_at = now() + make_interval(secs => $2) \
     WHERE id IN (SELECT id FROM staged_uploads WHERE mode = 'public' AND attempts < $3 AND \
     ((state = 'complete') OR (state = 'processing' AND retry_at <= now())) \
     ORDER BY created_at, id LIMIT $1 FOR UPDATE SKIP LOCKED) RETURNING ",
    upload_columns!()
);
pub(super) const EXHAUSTED: &str = concat!(
    "UPDATE staged_uploads SET state = 'failed', failure = 'worker', retry_at = NULL \
     WHERE id IN (SELECT id FROM staged_uploads WHERE mode = 'public' AND state = 'processing' \
     AND retry_at <= now() AND attempts >= $1 LIMIT 50 FOR UPDATE SKIP LOCKED) RETURNING ",
    upload_columns!()
);

pub struct Claimed {
    pub id: Uuid,
    pub user: UserId,
    pub orientation: u8,
    pub attempts: i16,
    pub input: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for Claimed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Claimed")
            .field("attempts", &self.attempts)
            .field("len", &self.input.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Processed {
    pub transcoded: Transcoded,
    pub phash_distance: u32,
    pub doc_threshold: u16,
}

pub(crate) fn staged_binding(upload: Uuid, variant: Variant) -> String {
    format!("{}/{}", upload_ref(upload), variant.db_code())
}

pub(crate) fn staged_object(binding: &str, len: usize) -> MediaObject<'_> {
    MediaObject {
        purpose: Purpose::STAGED_CHUNK,
        table: STAGED_TABLE,
        column: FILE_COLUMN,
        binding,
        len,
    }
}

pub(crate) fn phash_binding(row: &str) -> Binding<'_> {
    Binding::new(TABLE, PHASH_COLUMN, row, 0)
}

async fn fail_exhausted(store: &Store) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let rows: Vec<UploadRow> = sqlx::query_as(EXHAUSTED)
        .bind(PROCESS_ATTEMPTS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for row in &rows {
        let ids = media_ids(&store.keys, row.ids_version()?).await?;
        uploads::shred(&mut tx, row, &ids).await?;
    }
    tx.commit().await.map_err(db::db)?;
    if !rows.is_empty() {
        metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "failed")
            .increment(u64::try_from(rows.len()).unwrap_or(u64::MAX));
        metrics::counter!("doxland_media_worker_failures_total", "reason" => "exhausted")
            .increment(u64::try_from(rows.len()).unwrap_or(u64::MAX));
    }
    Ok(())
}

pub(crate) async fn claim(store: &Store, limit: u32) -> StoreResult<Vec<Claimed>> {
    fail_exhausted(store).await?;
    let mut tx = store.begin().await?;
    let rows: Vec<UploadRow> = sqlx::query_as(CLAIM)
        .bind(i64::from(limit.clamp(1, CLAIM_MAX)))
        .bind(f64::from(LEASE_SECONDS))
        .bind(PROCESS_ATTEMPTS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut keys = Vec::with_capacity(rows.len());
    for row in &rows {
        keys.push(uploads::upload_key(store, &mut tx, row.id).await?);
    }
    tx.commit().await.map_err(db::db)?;
    let mut out = Vec::with_capacity(rows.len());
    for (row, dek) in rows.iter().zip(keys) {
        let ids = media_ids(&store.keys, row.ids_version()?).await?;
        let input = uploads::assemble(store, row, &ids, &dek).await?;
        let orientation = row
            .orientation
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| db::corrupt_row("upload orientation"))?;
        out.push(Claimed {
            id: row.id,
            user: UserId(row.user_id),
            orientation,
            attempts: row.attempts,
            input,
        });
    }
    Ok(out)
}

async fn processing_row(conn: &mut sqlx::PgConnection, id: Uuid) -> StoreResult<Option<UploadRow>> {
    let row = uploads::load(conn, id, true).await?;
    Ok(row.filter(|row| row.state == "processing"))
}

pub(crate) async fn retry(
    store: &Store,
    claimed: &Claimed,
    failure: &'static str,
) -> StoreResult<bool> {
    let mut tx = store.begin().await?;
    let Some(row) = processing_row(&mut tx, claimed.id).await? else {
        return Ok(false);
    };
    if row.attempts < PROCESS_ATTEMPTS {
        let wait = 5i32 << row.attempts.clamp(0, 6);
        sqlx::query(
            "UPDATE staged_uploads SET retry_at = now() + make_interval(secs => $2) WHERE id = $1",
        )
        .bind(claimed.id)
        .bind(f64::from(wait))
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
        tx.commit().await.map_err(db::db)?;
        return Ok(true);
    }
    let failed = uploads::set_state(&mut tx, row.id, "failed", Some(failure)).await?;
    let ids = media_ids(&store.keys, row.ids_version()?).await?;
    uploads::shred(&mut tx, &failed, &ids).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(false)
}

pub(crate) async fn finish(
    store: &Store,
    claimed: &Claimed,
    result: Result<Processed, &'static str>,
) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let Some(row) = processing_row(&mut tx, claimed.id).await? else {
        tx.commit().await.map_err(db::db)?;
        return Ok(());
    };
    let ids = media_ids(&store.keys, row.ids_version()?).await?;
    let processed = match result {
        Ok(processed) => processed,
        Err(failure) => {
            let failed = uploads::set_state(&mut tx, row.id, "failed", Some(failure)).await?;
            uploads::shred(&mut tx, &failed, &ids).await?;
            tx.commit().await.map_err(db::db)?;
            metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "failed")
                .increment(1);
            return Ok(());
        }
    };
    let transcoded = &processed.transcoded;
    let versions = blocklist::versions(&store.keys).await?;
    let exact = ids_exact(&versions, &transcoded.pixel_digest);
    if blocklist::matches(&mut tx, &exact, transcoded.phash, processed.phash_distance).await? {
        let failed = uploads::set_state(&mut tx, row.id, "failed", Some("blocked")).await?;
        uploads::shred(&mut tx, &failed, &ids).await?;
        tx.commit().await.map_err(db::db)?;
        metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "blocked")
            .increment(1);
        return Ok(());
    }
    let dek = uploads::upload_key(store, &mut tx, row.id).await?;
    let mut written = Vec::with_capacity(transcoded.variants.len());
    for variant in &transcoded.variants {
        let binding = staged_binding(row.id, variant.variant);
        let tag = ids.file_tag(STAGED_TABLE, &binding).map_err(sealed_error)?;
        let sealed = staged_object(&binding, variant.bytes.len())
            .seal(&dek, &variant.bytes)
            .map_err(sealed_error)?;
        files::intend(store, &[tag], Kind::Media).await?;
        files::write(store, tag, Kind::Media, sealed).await?;
        written.push(tag);
        sqlx::query(
            "INSERT INTO staged_variants (upload_id, variant, width, height, stored_bytes, file_tag) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(row.id)
        .bind(variant.variant.db_code())
        .bind(i32::try_from(variant.width).map_err(|_| db::corrupt_row("variant width"))?)
        .bind(i32::try_from(variant.height).map_err(|_| db::corrupt_row("variant height"))?)
        .bind(i32::try_from(variant.bytes.len()).map_err(|_| db::corrupt_row("variant size"))?)
        .bind(tag.to_vec())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    }
    files::keep(&mut tx, &written).await?;
    files::trash(&mut tx, &row.chunk_files(&ids)?, Kind::Chunk).await?;
    let upload = upload_ref(row.id);
    let phash = dxs1::seal(
        &dek,
        Purpose::STAGED_CHUNK,
        &phash_binding(&upload),
        &transcoded.phash.to_be_bytes(),
    )
    .map_err(sealed_error)?;
    sqlx::query(
        "UPDATE staged_uploads SET state = 'ready', retry_at = NULL, content_type = $2, width = $3, height = $4, \
         exact_tag = $5, phash_sealed = $6, hold_document = $7, chunks = '{}' WHERE id = $1",
    )
    .bind(row.id)
    .bind(i16::from(transcoded.content_type.code()))
    .bind(i32::try_from(transcoded.width).map_err(|_| db::corrupt_row("photo width"))?)
    .bind(i32::try_from(transcoded.height).map_err(|_| db::corrupt_row("photo height"))?)
    .bind(
        exact
            .first()
            .ok_or_else(|| db::corrupt_row("media key versions"))?
            .to_vec(),
    )
    .bind(phash)
    .bind(transcoded.doc_score >= processed.doc_threshold)
    .execute(&mut *tx)
    .await
    .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_photo_uploads_total", "mode" => "public", "outcome" => "prepared")
        .increment(1);
    Ok(())
}

fn ids_exact(versions: &[MediaIds], digest: &[u8; 32]) -> Vec<[u8; 32]> {
    versions.iter().map(|ids| ids.exact_tag(digest)).collect()
}
