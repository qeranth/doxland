use doxland_seal::Domain;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::channel;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys;
use crate::pastes::{SHARE_BY_ID, fetch_row, gone_row};
use crate::rows::{
    FlagRow, flag_columns, flags, opened_flag, seal_flag_note, seal_flag_texts, uuid_keyset,
};
use crate::types::{
    BlobHash, FeedCause, FlagInsert, FlagStatus, InvalidValue, ModActor, NewScanFlag, Page,
    PageRequest, PasteId, PasteStatus, ScanFlag, ScanTarget, normalized_content,
};
use crate::validate;

const FOR_PASTE_MAX: i64 = 200;

pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    flag_columns!(),
    " FROM scan_flags f WHERE f.id = $1"
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    flag_columns!(),
    " FROM scan_flags f WHERE f.id = $1 FOR UPDATE"
);
pub(crate) const SELECT_BY_KEY: &str = concat!(
    "SELECT ",
    flag_columns!(),
    " FROM scan_flags f WHERE f.paste_id = $1 AND f.blob_hash = $2 AND f.detector = $3"
);
pub(crate) const INSERT: &str = concat!(
    "INSERT INTO scan_flags AS f (id, paste_id, blob_hash, flag_type, severity, detector, \
     summary, evidence, summary_sealed, evidence_sealed) \
     VALUES ($1, $2, $3, $4, $5, $6, '', '[]', $7, $8) \
     ON CONFLICT (paste_id, blob_hash, detector) DO NOTHING RETURNING ",
    flag_columns!()
);
pub(crate) const LIST_ANY: &str = concat!(
    "SELECT ",
    flag_columns!(),
    " FROM scan_flags f WHERE (f.created_at, f.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY f.created_at DESC, f.id DESC LIMIT $3"
);
macro_rules! list_by_status {
    ($status:literal) => {
        concat!(
            "SELECT ",
            flag_columns!(),
            " FROM scan_flags f WHERE f.status = '",
            $status,
            "' AND (f.created_at, f.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
             ORDER BY f.created_at DESC, f.id DESC LIMIT $3"
        )
    };
}
pub(crate) const LIST_OPEN: &str = list_by_status!("open");
pub(crate) const LIST_CONFIRMED: &str = list_by_status!("confirmed");
pub(crate) const LIST_DISMISSED: &str = list_by_status!("dismissed");
pub(crate) const FOR_PASTE: &str = concat!(
    "SELECT ",
    flag_columns!(),
    " FROM scan_flags f WHERE f.paste_id = $1 ORDER BY f.created_at DESC, f.id DESC LIMIT $2"
);
pub(crate) const RESOLVE: &str = concat!(
    "UPDATE scan_flags f SET status = $2, resolved_at = now(), resolved_by = $3, \
     resolution_note = NULL, resolution_sealed = $4 WHERE f.id = $1 RETURNING ",
    flag_columns!()
);

pub(crate) const LIVE_BLOB: &str = "SELECT EXISTS (SELECT 1 FROM paste_revisions \
     WHERE paste_id = $1 AND blob_hash = $2)";
pub(crate) const PASTE_VISIBILITY: &str = "SELECT visibility FROM pastes WHERE id = $1";
const LEGACY: &str = "SELECT f.id, f.paste_id, f.summary, f.evidence, f.resolution_note, \
     EXISTS (SELECT 1 FROM pastes p WHERE p.id = f.paste_id AND p.status <> 'deleted') \
     FROM scan_flags f WHERE f.summary_sealed IS NULL AND f.summary <> $2 \
     ORDER BY f.created_at LIMIT $1 FOR UPDATE OF f SKIP LOCKED";
const SEAL_LEGACY: &str = "UPDATE scan_flags SET summary = '', evidence = '[]', \
     resolution_note = NULL, summary_sealed = $2, evidence_sealed = $3, \
     resolution_sealed = COALESCE($4, resolution_sealed) WHERE id = $1";

pub(crate) async fn scan_target(
    store: &Store,
    id: &PasteId,
    revision: Option<i32>,
    engine: u16,
) -> StoreResult<ScanTarget> {
    let meta = crate::pastes::get(store, id).await?;
    if meta.status == PasteStatus::Deleted {
        return Err(crate::pastes::gone(&meta));
    }
    if meta.encrypted {
        return Err(StoreError::Conflict("not_scannable"));
    }
    let loaded = crate::revisions::read(store, id, revision.unwrap_or(meta.revision)).await?;
    if loaded.paste.encrypted {
        return Err(StoreError::Conflict("not_scannable"));
    }
    let blob_hash = loaded
        .revision
        .blob_hash
        .ok_or_else(|| db::corrupt_row("blob hash"))?;
    let kind = if loaded.revision.current {
        loaded.paste.kind
    } else {
        crate::intel::blob_intel(store, &blob_hash, engine)
            .await?
            .map(|row| row.kind)
    };
    let ids = store.keys.core_ids().await?;
    let title_tag = ids.title(loaded.paste.id.as_str(), &loaded.revision.title);
    let title = if loaded.paste.purpose.is_some() {
        String::new()
    } else {
        loaded.revision.title
    };
    let content = loaded.content.to_string();
    let (content, content_tag) = crate::blob::blocking_store(move || {
        let tag = ids.content(normalized_content(&content).as_bytes());
        Ok((content, tag))
    })
    .await?;
    Ok(ScanTarget {
        paste_id: loaded.paste.id,
        revision: loaded.revision.rev,
        blob_hash,
        status: loaded.paste.status,
        visibility: loaded.paste.visibility,
        encrypted: loaded.paste.encrypted,
        kind,
        title_tag,
        content_tag,
        title,
        content,
    })
}

pub(crate) async fn add(store: &Store, flag: &NewScanFlag) -> StoreResult<FlagInsert> {
    validate::detector(&flag.detector)?;
    validate::summary(&flag.summary)?;
    validate::evidence(&flag.evidence)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, SHARE_BY_ID, &flag.paste_id).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    if row.encrypted {
        return Err(StoreError::Conflict("not_scannable"));
    }
    if row.blob_hash.map(BlobHash) != Some(flag.blob_hash) {
        let live: bool = sqlx::query_scalar(LIVE_BLOB)
            .bind(flag.paste_id.as_str())
            .bind(flag.blob_hash.0)
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        if !live {
            return Err(StoreError::Conflict("stale_blob"));
        }
    }
    let id = Uuid::now_v7();
    let dek = store
        .keys
        .object_key_or_create(&mut tx, Domain::PASTE, flag.paste_id.as_str())
        .await?;
    let (summary, evidence) = seal_flag_texts(&dek, id, &flag.summary, &flag.evidence)?;
    let inserted: Option<FlagRow> = sqlx::query_as(INSERT)
        .bind(id)
        .bind(flag.paste_id.as_str())
        .bind(flag.blob_hash.0)
        .bind(flag.flag_type.as_str())
        .bind(flag.severity.as_str())
        .bind(flag.detector.as_str())
        .bind(summary)
        .bind(evidence)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let result = if let Some(inserted) = inserted {
        channel::append_paste(
            &mut tx,
            flag.paste_id.as_str(),
            row.public(),
            FeedCause::Flag,
        )
        .await?;
        if flag.flag_type == crate::types::FlagType::PersonalData {
            crate::media::hold_personal_data(store, &mut tx, flag.paste_id.as_str()).await?;
        }
        FlagInsert::Created(opened_flag(&store.keys, inserted).await?)
    } else {
        let existing: FlagRow = sqlx::query_as(SELECT_BY_KEY)
            .bind(flag.paste_id.as_str())
            .bind(flag.blob_hash.0)
            .bind(flag.detector.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        FlagInsert::Duplicate(opened_flag(&store.keys, existing).await?)
    };
    tx.commit().await.map_err(db::db)?;
    Ok(result)
}

pub(crate) async fn get(store: &Store, id: Uuid) -> StoreResult<ScanFlag> {
    let mut conn = store.acquire().await?;
    let row = sqlx::query_as::<_, FlagRow>(SELECT_BY_ID)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    drop(conn);
    opened_flag(&store.keys, row).await
}

pub(crate) async fn list(
    store: &Store,
    status: Option<FlagStatus>,
    page: &PageRequest,
) -> StoreResult<Page<ScanFlag>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let sql = match status {
        None => LIST_ANY,
        Some(FlagStatus::Open) => LIST_OPEN,
        Some(FlagStatus::Confirmed) => LIST_CONFIRMED,
        Some(FlagStatus::Dismissed) => LIST_DISMISSED,
    };
    let mut conn = store.acquire().await?;
    let rows: Vec<FlagRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    Ok(db::page(flags(&store.keys, rows).await?, limit, |f| {
        uuid_keyset(f.created_at, f.id)
    }))
}

pub(crate) async fn for_paste(store: &Store, paste_id: &PasteId) -> StoreResult<Vec<ScanFlag>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<FlagRow> = sqlx::query_as(FOR_PASTE)
        .bind(paste_id.as_str())
        .bind(FOR_PASTE_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    flags(&store.keys, rows).await
}

pub(crate) async fn resolve(
    store: &Store,
    id: Uuid,
    status: FlagStatus,
    note: &str,
    actor: &ModActor,
) -> StoreResult<ScanFlag> {
    validate::staff(actor)?;
    let action = match status {
        FlagStatus::Confirmed => "flag.confirm",
        FlagStatus::Dismissed => "flag.dismiss",
        FlagStatus::Open => return Err(StoreError::Invalid(InvalidValue("flag status"))),
    };
    let note = validate::note(note)?;
    let mut tx = store.begin().await?;
    let current = sqlx::query_as::<_, FlagRow>(LOCK_BY_ID)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    let current = opened_flag(&store.keys, current).await?;
    if current.status != FlagStatus::Open {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let dek = store
        .keys
        .object_key(&mut tx, Domain::PASTE, current.paste_id.as_str())
        .await?;
    let sealed_note = match (note, dek.as_ref()) {
        (Some(text), Some(dek)) => seal_flag_note(dek, id, text)?,
        _ => None,
    };
    let row = sqlx::query_as::<_, FlagRow>(RESOLVE)
        .bind(id)
        .bind(status.as_str())
        .bind(actor.id.0)
        .bind(sealed_note)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let flag = opened_flag(&store.keys, row).await?;
    let visibility: Option<String> = sqlx::query_scalar(PASTE_VISIBILITY)
        .bind(flag.paste_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    channel::append_paste(
        &mut tx,
        flag.paste_id.as_str(),
        visibility.as_deref() == Some("public"),
        FeedCause::Flag,
    )
    .await?;
    let target = id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action,
            target_type: "flag",
            target_id: &target,
            reason: note.unwrap_or(""),
            details: json!({
                "paste_id": flag.paste_id.as_str(),
                "flag_type": flag.flag_type.as_str(),
                "detector": flag.detector,
                "status": status.as_str(),
            }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(flag)
}

pub(crate) async fn seal_legacy(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, String, String, Value, Option<String>, bool)> = sqlx::query_as(LEGACY)
        .bind(batch)
        .bind(crate::blocklist::BLOCKLIST_SUMMARY)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, paste_id, summary, evidence, note, live) in rows {
        let dek = store
            .keys
            .object_key_or_create(&mut tx, Domain::PASTE, &paste_id)
            .await?;
        let (summary, evidence) = seal_flag_texts(&dek, id, &summary, &evidence)?;
        let note = match note.as_deref() {
            Some(text) => seal_flag_note(&dek, id, text)?,
            None => None,
        };
        sqlx::query(SEAL_LEGACY)
            .bind(id)
            .bind(summary)
            .bind(evidence)
            .bind(note)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        if !live {
            keys::shred(&mut tx, Domain::PASTE, &[paste_id.as_str()]).await?;
        }
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}
