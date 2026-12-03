use std::collections::HashMap;

use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, Domain};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Store;
use crate::blob::Frame;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, open_text};
use crate::pastes::{
    LOCK_BY_ID, StoredBlob, decode_blob, fetch_row, release_blobs, seal_blob, store_blob,
};
use crate::revisions::revision_binding;
use crate::rows::{
    BANS_TABLE, BLOCKLIST_TABLE, PasteRow, paste_binding, reason_binding, seal_comment, seal_report,
};
use crate::search_index::{self, Indexed};
use crate::types::{BlobHash, PasteId, SearchConfig};

pub(crate) const PENDING: &str = "SELECT p.id FROM pastes p LEFT JOIN blobs b ON b.hash = p.blob_hash \
     WHERE ((p.status <> 'deleted' AND (p.title <> '' OR p.revision_message <> '' \
     OR p.revision_e2e IS NOT NULL OR p.title_tag IS NULL OR NOT COALESCE(b.sealed, true) \
     OR (p.search_tsv IS NOT NULL AND NOT EXISTS (SELECT 1 FROM search_index s WHERE s.paste_id = p.id)) \
     OR EXISTS (SELECT 1 FROM paste_revisions r LEFT JOIN blobs rb ON rb.hash = r.blob_hash \
     WHERE r.paste_id = p.id AND r.removed_at IS NULL AND (r.title <> '' OR r.message <> '' \
     OR r.e2e IS NOT NULL OR r.title_tag IS NULL OR NOT COALESCE(rb.sealed, true))))) \
     OR EXISTS (SELECT 1 FROM comments c WHERE c.paste_id = p.id AND c.body_sealed IS NULL \
     AND c.envelope_sealed IS NULL)) \
     AND p.id > COALESCE($2::text, '') ORDER BY p.id LIMIT $1";
const LEGACY_COMMENTS: &str = "SELECT id, body, envelope FROM comments WHERE paste_id = $1 \
     AND body_sealed IS NULL AND envelope_sealed IS NULL ORDER BY id FOR UPDATE";
const SEAL_COMMENT: &str = "UPDATE comments SET body = '', envelope = NULL, body_sealed = $2, \
     envelope_sealed = $3 WHERE id = $1";
const LEGACY_REPORTS: &str = "SELECT id, details, resolution_note FROM reports \
     WHERE (details <> '' AND details_sealed IS NULL) OR resolution_note IS NOT NULL \
     ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_REPORT: &str = "UPDATE reports SET details = '', \
     details_sealed = COALESCE($2, details_sealed), resolution_note = NULL, \
     resolution_sealed = COALESCE($3, resolution_sealed) WHERE id = $1";
const LEGACY_APPEALS: &str = "SELECT id, reason, decision_note FROM appeals \
     WHERE reason_sealed IS NULL ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_APPEAL: &str = "UPDATE appeals SET reason = '', decision_note = '', reason_sealed = $2, \
     decision_sealed = $3 WHERE id = $1";
const LEGACY_BANS: &str = "SELECT id, reason FROM banned_actors WHERE reason_sealed IS NULL \
     ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_BAN: &str = "UPDATE banned_actors SET reason = '', reason_sealed = $2 WHERE id = $1";
const LEGACY_RESTRICTIONS: &str = "SELECT id, reason FROM channel_restrictions \
     WHERE reason_sealed IS NULL ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_RESTRICTION: &str = "UPDATE channel_restrictions SET reason = '', reason_sealed = $2 \
     WHERE id = $1";
const LEGACY_BLOCKS: &str = "SELECT id, reason FROM blocked_hashes WHERE reason_sealed IS NULL \
     ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_BLOCK: &str = "UPDATE blocked_hashes SET reason = '', reason_sealed = $2 WHERE id = $1";
const LEGACY_SUPPRESSIONS: &str = "SELECT paste_id, reason FROM channel_suppressions \
     WHERE reason_sealed IS NULL ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_SUPPRESSION: &str = "UPDATE channel_suppressions SET reason = '', reason_sealed = $2 \
     WHERE paste_id = $1";
const STORED_BLOB: &str =
    "SELECT storage, data, size_bytes, stored_bytes, sealed FROM blobs WHERE hash = $1";
const REVISIONS: &str = "SELECT rev, blob_hash, title, message, e2e, title_sealed, message_sealed, \
     e2e_sealed FROM paste_revisions WHERE paste_id = $1 AND removed_at IS NULL ORDER BY rev";
const UPDATE_REVISION: &str = "UPDATE paste_revisions SET blob_hash = $3, title = '', message = '', \
     e2e = NULL, title_sealed = $4, message_sealed = $5, e2e_sealed = $6, title_tag = $7 \
     WHERE paste_id = $1 AND rev = $2";
const UPDATE_PASTE: &str = "UPDATE pastes SET blob_hash = $2, title = '', revision_message = '', \
     revision_e2e = NULL, title_sealed = $3, message_sealed = $4, e2e_sealed = $5, title_tag = $6 \
     WHERE id = $1";
const MOVE_FLAGS: &str =
    "UPDATE scan_flags SET blob_hash = $3 WHERE paste_id = $1 AND blob_hash = $2";
const MOVE_VERDICTS: &str = "UPDATE scan_verdicts SET blob_hash = $3, title_tag = $5 \
     WHERE paste_id = $1 AND blob_hash = $2 AND title_tag = sha256(convert_to($4::text, 'UTF8'))";
const COPY_INTEL: &str = "INSERT INTO blob_intel (blob_hash, engine, kind, confidence, lang, \
     lang_confidence, script, dir, code_lang, stats, observations, degraded) \
     SELECT $2, engine, kind, confidence, lang, lang_confidence, script, dir, code_lang, stats, \
     observations, degraded FROM blob_intel WHERE blob_hash = $1 ON CONFLICT DO NOTHING";
const INDEX_STATE: &str = "SELECT p.search_tsv IS NOT NULL AND NOT EXISTS \
     (SELECT 1 FROM search_index s WHERE s.paste_id = p.id), p.search_config, p.blob_hash \
     FROM pastes p WHERE p.id = $1";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SealReport {
    pub pastes: u32,
    pub blobs: u32,
    pub revisions: u32,
    pub comments: u32,
    pub reports: u32,
    pub notes: u32,
    pub api_keys: u32,
    pub collections: u32,
    pub flags: u32,
    pub reasons: u32,
    pub unreadable: u32,
}

type RevisionRow = (
    i32,
    Option<[u8; 32]>,
    String,
    String,
    Option<Value>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

struct Moved {
    hash: [u8; 32],
    content: String,
}

struct Migration<'a> {
    store: &'a Store,
    dek: &'a DataKey,
    ids: &'a CoreIds,
    id: &'a str,
    moved: HashMap<[u8; 32], Moved>,
    released: Vec<[u8; 32]>,
    report: SealReport,
}

impl Migration<'_> {
    async fn blob(&mut self, conn: &mut PgConnection, old: [u8; 32]) -> StoreResult<[u8; 32]> {
        if let Some(found) = self.moved.get(&old) {
            let hash = found.hash;
            self.reference(conn, hash).await?;
            self.released.push(old);
            return Ok(hash);
        }
        let row: (String, Option<Vec<u8>>, i32, i32, bool) = sqlx::query_as(STORED_BLOB)
            .bind(old)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        if row.4 {
            return Ok(old);
        }
        let stored = StoredBlob {
            storage: row.0,
            data: row.1,
            size: row.2,
            stored: row.3,
            sealed: Some(false),
        };
        let (content, frame) = match decode_blob(self.store, None, BlobHash(old), stored).await {
            Ok(found) => found,
            Err(StoreError::CorruptBlob) => {
                self.report.unreadable += 1;
                return Ok(old);
            }
            Err(error) => return Err(error),
        };
        let frame = Frame {
            size: row.2,
            bytes: frame,
        };
        let encoded = seal_blob(self.store, self.dek, self.id, &content, &frame).await?;
        store_blob(self.store, conn, &encoded).await?;
        let hash = encoded.hash.0;
        sqlx::query(COPY_INTEL)
            .bind(old)
            .bind(hash)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        sqlx::query(MOVE_FLAGS)
            .bind(self.id)
            .bind(old)
            .bind(hash)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        self.moved.insert(old, Moved { hash, content });
        self.released.push(old);
        self.report.blobs += 1;
        Ok(hash)
    }

    async fn reference(&self, conn: &mut PgConnection, hash: [u8; 32]) -> StoreResult<()> {
        sqlx::query(crate::revisions::ADD_REFERENCE)
            .bind(hash)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        Ok(())
    }

    async fn verdicts(
        &self,
        conn: &mut PgConnection,
        old: [u8; 32],
        new: [u8; 32],
        title: &str,
        tag: [u8; 32],
    ) -> StoreResult<()> {
        sqlx::query(MOVE_VERDICTS)
            .bind(self.id)
            .bind(old)
            .bind(new)
            .bind(title)
            .bind(tag)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        Ok(())
    }
}

fn e2e_text(value: Option<&Value>) -> Option<String> {
    value.map(Value::to_string)
}

fn seal_optional(
    dek: &DataKey,
    purpose: SealPurpose,
    binding: &doxland_seal::Binding<'_>,
    text: Option<&str>,
) -> StoreResult<Option<Vec<u8>>> {
    match text {
        Some(text) => keys::seal_bytes(dek, purpose, binding, text.as_bytes()).map(Some),
        None => Ok(None),
    }
}

async fn revisions(migration: &mut Migration<'_>, conn: &mut PgConnection) -> StoreResult<()> {
    let rows: Vec<RevisionRow> = sqlx::query_as(REVISIONS)
        .bind(migration.id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (rev, blob, title, message, e2e, title_sealed, message_sealed, e2e_sealed) in rows {
        let row_id = format!("{}/{rev}", migration.id);
        let dek = migration.dek;
        let title = match title_sealed.as_deref() {
            Some(_) => open_text(
                Some(dek),
                SealPurpose::TITLE,
                &revision_binding("title", &row_id, rev)?,
                title_sealed.as_deref(),
            )?,
            None => title,
        };
        let message = match message_sealed.as_deref() {
            Some(_) => open_text(
                Some(dek),
                SealPurpose::REVISION_MESSAGE,
                &revision_binding("message", &row_id, rev)?,
                message_sealed.as_deref(),
            )?,
            None => message,
        };
        let e2e = match e2e_sealed.as_deref() {
            Some(sealed) => Some(
                String::from_utf8(keys::open_bytes(
                    dek,
                    SealPurpose::E2E_META,
                    &revision_binding("e2e", &row_id, rev)?,
                    sealed,
                )?)
                .map_err(|_| db::corrupt_row("revision e2e"))?,
            ),
            None => e2e_text(e2e.as_ref()),
        };
        let hash = match blob {
            Some(old) => {
                let new = migration.blob(conn, old).await?;
                let tag = migration.ids.title(migration.id, &title);
                if new != old {
                    migration.verdicts(conn, old, new, &title, tag).await?;
                }
                Some(new)
            }
            None => None,
        };
        sqlx::query(UPDATE_REVISION)
            .bind(migration.id)
            .bind(rev)
            .bind(hash)
            .bind(keys::seal_text(
                dek,
                SealPurpose::TITLE,
                &revision_binding("title", &row_id, rev)?,
                &title,
            )?)
            .bind(keys::seal_text(
                dek,
                SealPurpose::REVISION_MESSAGE,
                &revision_binding("message", &row_id, rev)?,
                &message,
            )?)
            .bind(seal_optional(
                dek,
                SealPurpose::E2E_META,
                &revision_binding("e2e", &row_id, rev)?,
                e2e.as_deref(),
            )?)
            .bind(migration.ids.title(migration.id, &title).as_slice())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        migration.report.revisions += 1;
    }
    Ok(())
}

async fn current(
    migration: &mut Migration<'_>,
    conn: &mut PgConnection,
    row: &PasteRow,
) -> StoreResult<(String, Option<String>)> {
    let id = migration.id;
    let dek = migration.dek;
    let version = u32::try_from(row.revision).map_err(|_| db::corrupt_row("revision"))?;
    let title = row.opened_title()?;
    let message = row.opened_message()?;
    let e2e = e2e_text(row.opened_e2e()?.as_ref());
    let tag = migration.ids.title(id, &title);
    let old = row.blob_hash.ok_or_else(|| db::corrupt_row("blob hash"))?;
    let new = migration.blob(conn, old).await?;
    if new != old {
        migration.verdicts(conn, old, new, &title, tag).await?;
    }
    sqlx::query(UPDATE_PASTE)
        .bind(id)
        .bind(new)
        .bind(keys::seal_text(
            dek,
            SealPurpose::TITLE,
            &paste_binding("title", id, version),
            &title,
        )?)
        .bind(keys::seal_text(
            dek,
            SealPurpose::REVISION_MESSAGE,
            &paste_binding("revision_message", id, version),
            &message,
        )?)
        .bind(seal_optional(
            dek,
            SealPurpose::E2E_META,
            &paste_binding("revision_e2e", id, version),
            e2e.as_deref(),
        )?)
        .bind(tag.as_slice())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let content = migration.moved.get(&old).map(|moved| moved.content.clone());
    Ok((title, content))
}

async fn reindex(
    migration: &Migration<'_>,
    conn: &mut PgConnection,
    row: &PasteRow,
    title: &str,
    content: Option<String>,
) -> StoreResult<()> {
    let (missing, config, hash): (bool, String, [u8; 32]) = sqlx::query_as(INDEX_STATE)
        .bind(migration.id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if !missing {
        return Ok(());
    }
    let content = if let Some(content) = content {
        content
    } else {
        let blob: (String, Option<Vec<u8>>, i32, i32, bool) = sqlx::query_as(STORED_BLOB)
            .bind(hash)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        let stored = StoredBlob {
            storage: blob.0,
            data: blob.1,
            size: blob.2,
            stored: blob.3,
            sealed: Some(blob.4),
        };
        match decode_blob(
            migration.store,
            Some(migration.dek.clone()),
            BlobHash(hash),
            stored,
        )
        .await
        {
            Ok((content, _)) => content,
            Err(StoreError::CorruptBlob) => return Ok(()),
            Err(error) => return Err(error),
        }
    };
    search_index::write(
        migration.store,
        conn,
        &Indexed {
            paste_id: migration.id,
            config: SearchConfig::parse(&config)?,
            title,
            content: &content,
            created_at: row.created_at,
        },
    )
    .await
}

async fn comments(store: &Store, conn: &mut PgConnection, id: &str) -> StoreResult<u32> {
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(LEGACY_COMMENTS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (comment, body, envelope) in rows {
        let done = seal_comment(&store.keys, conn, id, comment, &body, envelope.as_deref()).await?;
        sqlx::query(SEAL_COMMENT)
            .bind(comment)
            .bind(done.body)
            .bind(done.envelope)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    Ok(sealed)
}

async fn reports(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(LEGACY_REPORTS)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, details, note) in rows {
        let done = seal_report(&store.keys, &mut tx, id, &details, note.as_deref()).await?;
        sqlx::query(SEAL_REPORT)
            .bind(id)
            .bind(done.details)
            .bind(done.resolution)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}

async fn one(store: &Store, ids: &CoreIds, id: &PasteId) -> StoreResult<SealReport> {
    let mut tx = store.begin().await?;
    let mut row = fetch_row(&mut tx, LOCK_BY_ID, id).await?;
    if row.gone_or_deleted() {
        let sealed = comments(store, &mut tx, id.as_str()).await?;
        if !row.stored() {
            keys::shred(&mut tx, Domain::PASTE, &[id.as_str()]).await?;
        }
        tx.commit().await.map_err(db::db)?;
        return Ok(SealReport {
            comments: sealed,
            ..SealReport::default()
        });
    }
    let dek = store
        .keys
        .object_key_or_create(&mut tx, Domain::PASTE, id.as_str())
        .await?;
    row.dek = Some(dek.clone());
    let mut migration = Migration {
        store,
        dek: &dek,
        ids,
        id: id.as_str(),
        moved: HashMap::new(),
        released: Vec::new(),
        report: SealReport {
            pastes: 1,
            ..SealReport::default()
        },
    };
    revisions(&mut migration, &mut tx).await?;
    let (title, content) = current(&mut migration, &mut tx, &row).await?;
    reindex(&migration, &mut tx, &row, &title, content).await?;
    migration.report.comments = comments(store, &mut tx, id.as_str()).await?;
    release_blobs(&mut tx, migration.released.iter().copied(), None).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(migration.report)
}

pub(crate) async fn run(
    store: &Store,
    after: Option<&PasteId>,
    batch: i64,
) -> StoreResult<(SealReport, Option<PasteId>)> {
    let pending: Vec<String> = sqlx::query_scalar(PENDING)
        .bind(batch)
        .bind(after.map(PasteId::as_str))
        .fetch_all(&store.pool)
        .await
        .map_err(db::db)?;
    let ids = store.keys.core_ids().await?;
    let mut report = SealReport::default();
    if after.is_none() {
        report.reports = reports(store, batch).await?;
        report.notes = crate::notes::seal_legacy(store, batch).await?;
        report.api_keys = crate::api_keys::seal_legacy(store, batch).await?;
        report.collections = crate::collections::seal_legacy(store, batch).await?;
        report.flags = crate::flags::seal_legacy(store, batch).await?;
        report.reasons = reasons(store, batch).await?;
    }
    let mut last = None;
    for raw in pending {
        let id = PasteId::parse(&raw).map_err(|_| db::corrupt_row("paste id"))?;
        match one(store, &ids, &id).await {
            Ok(done) => {
                if done.unreadable > 0 {
                    tracing::error!(
                        code = "seal_unreadable_blob",
                        "a legacy blob failed verification and stays unsealed"
                    );
                }
                report.pastes += done.pastes;
                report.blobs += done.blobs;
                report.revisions += done.revisions;
                report.comments += done.comments;
                report.unreadable += done.unreadable;
            }
            Err(error) => return Err(error),
        }
        last = Some(id);
    }
    Ok((report, last))
}

async fn reasons_of(
    store: &Store,
    conn: &mut PgConnection,
    select: &'static str,
    update: &'static str,
    (domain, purpose, table): (Domain, SealPurpose, &str),
    batch: i64,
) -> StoreResult<u32> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(select)
        .bind(batch)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, reason) in rows {
        let row = id.hyphenated().to_string();
        let value = keys::seal_row_text(
            &store.keys,
            conn,
            domain,
            purpose,
            &reason_binding(table, &row),
            &reason,
        )
        .await?;
        sqlx::query(update)
            .bind(id)
            .bind(value)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    Ok(sealed)
}

async fn reasons(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let mut sealed = 0u32;
    let appeals: Vec<(Uuid, String, String)> = sqlx::query_as(LEGACY_APPEALS)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for (id, reason, note) in appeals {
        let row = id.hyphenated().to_string();
        let reason = keys::seal_row_text(
            &store.keys,
            &mut tx,
            Domain::APPEAL,
            SealPurpose::APPEAL_REASON,
            &crate::appeals::appeal_binding("reason", &row),
            &reason,
        )
        .await?;
        let note = keys::seal_row_text(
            &store.keys,
            &mut tx,
            Domain::APPEAL,
            SealPurpose::APPEAL_DECISION,
            &crate::appeals::appeal_binding("decision_note", &row),
            &note,
        )
        .await?;
        sqlx::query(SEAL_APPEAL)
            .bind(id)
            .bind(reason)
            .bind(note)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    sealed += reasons_of(
        store,
        &mut tx,
        LEGACY_BANS,
        SEAL_BAN,
        (Domain::BAN, SealPurpose::BAN_REASON, BANS_TABLE),
        batch,
    )
    .await?;
    sealed += reasons_of(
        store,
        &mut tx,
        LEGACY_RESTRICTIONS,
        SEAL_RESTRICTION,
        (
            Domain::BAN,
            SealPurpose::BAN_REASON,
            crate::channel::RESTRICTIONS_TABLE,
        ),
        batch,
    )
    .await?;
    sealed += reasons_of(
        store,
        &mut tx,
        LEGACY_BLOCKS,
        SEAL_BLOCK,
        (
            Domain::BLOCKLIST,
            SealPurpose::BLOCK_REASON,
            BLOCKLIST_TABLE,
        ),
        batch,
    )
    .await?;
    let suppressed: Vec<(String, String)> = sqlx::query_as(LEGACY_SUPPRESSIONS)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for (paste, reason) in suppressed {
        let value = keys::seal_row_text(
            &store.keys,
            &mut tx,
            Domain::PASTE,
            SealPurpose::SUPPRESSION,
            &reason_binding(crate::channel::SUPPRESSIONS_TABLE, &paste),
            &reason,
        )
        .await?;
        sqlx::query(SEAL_SUPPRESSION)
            .bind(paste)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}
