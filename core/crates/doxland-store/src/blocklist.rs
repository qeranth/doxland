use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use doxland_seal::Domain;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::tags::CoreIds;

use crate::Store;
use crate::audit::{self, Entry};
use crate::blob;
use crate::channel;
use crate::db::{self, BLOB_FILE_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::keys;
use crate::pastes::{ContentRow, decode_content, gone_row};
use crate::rows::{
    BLOCKLIST_TABLE, BlockedRow, blocked, blocked_columns, paste_columns, reason_binding,
    uuid_keyset,
};
use crate::types::{
    BlobHash, BlockedHash, FeedCause, HashKind, InvalidValue, ModActor, NewBlockedHash, Page,
    PageRequest, PasteId, normalized_content_hash,
};
use crate::validate;

const MATCH_MAX: usize = 1000;
pub(crate) const IS_BLOCKED: &str = "SELECT EXISTS (SELECT 1 FROM blocked_hashes \
     WHERE kind = $1 AND hash = ANY(ARRAY[$2, $3]::bytea[]) AND keyed = (hash = $2))";
pub(crate) const BLOB_BLOCKED: &str = "SELECT EXISTS (SELECT 1 FROM blobs b \
     JOIN blocked_hashes h ON h.kind = 'exact' AND h.keyed AND h.hash = b.block_tag \
     WHERE b.hash = $1)";
const MATCHES: &str = "SELECT hash, keyed FROM blocked_hashes WHERE kind = $1 \
     AND ((keyed AND hash = ANY($2)) OR (NOT keyed AND hash = ANY($3)))";
pub(crate) const BLOCKLIST_SUMMARY: &str = "Content matches an exact-hash blocklist entry.";

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO blocked_hashes AS bh (id, kind, hash, reason, reason_sealed, source_paste, \
     created_by, keyed) VALUES ($1, $2, $3, '', $4, $5, $6, true) RETURNING ",
    blocked_columns!()
);
pub(crate) const INSERT_OR_KEEP: &str = concat!(
    "INSERT INTO blocked_hashes AS bh (id, kind, hash, reason, reason_sealed, source_paste, \
     created_by, keyed) VALUES ($1, $2, $3, '', $4, $5, $6, true) \
     ON CONFLICT (kind, hash) DO NOTHING RETURNING ",
    blocked_columns!()
);
pub(crate) const BY_KEY: &str = concat!(
    "SELECT ",
    blocked_columns!(),
    " FROM blocked_hashes bh WHERE bh.kind = $1 AND bh.hash = $2"
);
pub(crate) const OPEN_MATCH_FLAGS: &str = "INSERT INTO scan_flags (paste_id, blob_hash, flag_type, \
     severity, detector, summary) \
     SELECT m.paste_id, m.blob_hash, 'blocked_hash_match', 'critical', 'core.blocklist', $2 FROM ( \
     SELECT p.id AS paste_id, p.blob_hash FROM blobs b JOIN pastes p ON p.blob_hash = b.hash \
     WHERE b.block_tag = $1 AND p.status <> 'deleted' \
     UNION SELECT r.paste_id, r.blob_hash FROM blobs b JOIN paste_revisions r ON r.blob_hash = b.hash \
     WHERE b.block_tag = $1) AS m \
     ON CONFLICT (paste_id, blob_hash, detector) DO UPDATE SET status = 'open', \
     resolved_at = NULL, resolved_by = NULL, resolution_note = NULL, resolution_sealed = NULL \
     WHERE scan_flags.status <> 'open' RETURNING paste_id";
pub(crate) const PUBLIC_OF: &str = "SELECT id FROM pastes WHERE id = ANY($1) \
     AND visibility = 'public' ORDER BY id";
pub(crate) const SHARE_CONTENT: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", b.storage AS blob_storage, b.data AS blob_data, b.size_bytes AS blob_size, \
     b.stored_bytes AS blob_stored FROM pastes p LEFT JOIN blobs b ON b.hash = p.blob_hash \
     WHERE p.id = $1 FOR SHARE OF p"
);
pub(crate) const DELETE: &str = concat!(
    "DELETE FROM blocked_hashes bh WHERE bh.id = $1 RETURNING ",
    blocked_columns!()
);
pub(crate) const LIST: &str = concat!(
    "SELECT ",
    blocked_columns!(),
    " FROM blocked_hashes bh WHERE (bh.created_at, bh.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY bh.created_at DESC, bh.id DESC LIMIT $3"
);

pub(crate) fn block_tag(ids: &CoreIds, kind: HashKind, hash: &BlobHash) -> [u8; 32] {
    match kind {
        HashKind::Exact => ids.block_exact(&hash.0),
        HashKind::Normalized => ids.block_normalized(&hash.0),
    }
}

pub(crate) async fn blocked_on(
    store: &Store,
    conn: &mut PgConnection,
    kind: HashKind,
    hash: &BlobHash,
) -> StoreResult<bool> {
    let tag = block_tag(&*store.keys.core_ids().await?, kind, hash);
    sqlx::query_scalar(IS_BLOCKED)
        .bind(kind.as_str())
        .bind(tag)
        .bind(hash.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn is_blocked(
    store: &Store,
    kind: HashKind,
    hash: &BlobHash,
) -> StoreResult<bool> {
    let mut conn = store.acquire().await?;
    blocked_on(store, &mut conn, kind, hash).await
}

pub(crate) async fn matches(
    store: &Store,
    kind: HashKind,
    hashes: &[BlobHash],
) -> StoreResult<Vec<BlobHash>> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    if hashes.len() > MATCH_MAX {
        return Err(StoreError::Invalid(InvalidValue("hashes")));
    }
    let ids = store.keys.core_ids().await?;
    let raw: Vec<[u8; 32]> = hashes.iter().map(|hash| hash.0).collect();
    let keyed: Vec<[u8; 32]> = hashes
        .iter()
        .map(|hash| block_tag(&ids, kind, hash))
        .collect();
    let mut conn = store.acquire().await?;
    let found: Vec<([u8; 32], bool)> = sqlx::query_as(MATCHES)
        .bind(kind.as_str())
        .bind(&keyed)
        .bind(&raw)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut out: Vec<BlobHash> = hashes
        .iter()
        .zip(&keyed)
        .filter(|(hash, tag)| {
            found.iter().any(|(stored, is_keyed)| {
                if *is_keyed {
                    stored == *tag
                } else {
                    *stored == hash.0
                }
            })
        })
        .map(|(hash, _)| *hash)
        .collect();
    out.sort_by_key(|hash| hash.0);
    out.dedup();
    Ok(out)
}

pub(crate) async fn add(
    store: &Store,
    entry: &NewBlockedHash,
    actor: &ModActor,
) -> StoreResult<BlockedHash> {
    validate::admin(actor)?;
    let reason = validate::reason(&entry.reason)?;
    let ids = store.keys.core_ids().await?;
    let tag = block_tag(&ids, entry.kind, &entry.hash);
    let mut tx = store.begin().await?;
    if entry.kind == HashKind::Exact {
        db::xact_lock(&mut tx, BLOB_FILE_LOCK, db::lock_key(&entry.hash.0)).await?;
    }
    let id = Uuid::now_v7();
    let sealed = seal_reason(&store.keys, &mut tx, id, reason).await?;
    let inserted = sqlx::query_as::<_, BlockedRow>(INSERT)
        .bind(id)
        .bind(entry.kind.as_str())
        .bind(tag)
        .bind(sealed)
        .bind(entry.source_paste.as_ref().map(PasteId::as_str))
        .bind(actor.id.0)
        .fetch_one(&mut *tx)
        .await;
    let created = match inserted {
        Ok(row) => row.opened(&store.keys).await?,
        Err(error) if db::unique_violation(&error, &["blocked_hashes_kind_hash_key"]) => {
            return Err(StoreError::Conflict("duplicate"));
        }
        Err(error) => return Err(db::db(error)),
    };
    let flagged = open_match_flags(&mut tx, &created).await?;
    announce_flags(&mut tx, &flagged).await?;
    audit_added(&store.keys, &mut tx, actor, &created, reason, flagged.len()).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(created)
}

async fn open_match_flags(
    conn: &mut PgConnection,
    entry: &BlockedHash,
) -> StoreResult<Vec<String>> {
    if entry.kind != HashKind::Exact {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(OPEN_MATCH_FLAGS)
        .bind(entry.hash.0)
        .bind(BLOCKLIST_SUMMARY)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)
}

async fn seal_reason(
    keys: &crate::keys::Keys,
    conn: &mut PgConnection,
    id: Uuid,
    reason: &str,
) -> StoreResult<Option<Vec<u8>>> {
    let row = id.hyphenated().to_string();
    keys::seal_row_text(
        keys,
        conn,
        Domain::BLOCKLIST,
        SealPurpose::BLOCK_REASON,
        &reason_binding(BLOCKLIST_TABLE, &row),
        reason,
    )
    .await
}

async fn announce_flags(conn: &mut PgConnection, flagged: &[String]) -> StoreResult<()> {
    if flagged.is_empty() {
        return Ok(());
    }
    let public: Vec<String> = sqlx::query_scalar(PUBLIC_OF)
        .bind(flagged)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let ids: Vec<&str> = public.iter().map(String::as_str).collect();
    channel::append_pastes(conn, &ids, FeedCause::Flag).await
}

async fn audit_added(
    keys: &crate::keys::Keys,
    conn: &mut PgConnection,
    actor: &ModActor,
    entry: &BlockedHash,
    reason: &str,
    flags_opened: usize,
) -> StoreResult<()> {
    let target = entry.id.hyphenated().to_string();
    audit::append(
        keys,
        conn,
        actor,
        Entry {
            action: "blocklist.add",
            target_type: "blocklist",
            target_id: &target,
            reason,
            details: json!({
                "kind": entry.kind.as_str(),
                "hash": entry.hash.to_hex(),
                "source_paste": entry.source_paste.as_ref().map(PasteId::as_str),
                "flags_opened": flags_opened,
            }),
        },
    )
    .await
}

struct Kept {
    entry: BlockedHash,
    existing: bool,
    flagged: Vec<String>,
}

struct Blocking<'a> {
    keys: &'a crate::keys::Keys,
    ids: &'a CoreIds,
    reason: &'a str,
    source: &'a PasteId,
    actor: &'a ModActor,
}

async fn add_or_keep(
    conn: &mut PgConnection,
    kind: HashKind,
    hash: &BlobHash,
    blocking: &Blocking<'_>,
) -> StoreResult<Kept> {
    let Blocking {
        keys: key_store,
        ids,
        reason,
        source,
        actor,
    } = *blocking;
    if kind == HashKind::Exact {
        db::xact_lock(conn, BLOB_FILE_LOCK, db::lock_key(&hash.0)).await?;
    }
    let tag = block_tag(ids, kind, hash);
    let id = Uuid::now_v7();
    let sealed = seal_reason(key_store, conn, id, reason).await?;
    let inserted: Option<BlockedRow> = sqlx::query_as(INSERT_OR_KEEP)
        .bind(id)
        .bind(kind.as_str())
        .bind(tag)
        .bind(sealed)
        .bind(source.as_str())
        .bind(actor.id.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if let Some(row) = inserted {
        let entry = row.opened(key_store).await?;
        let flagged = open_match_flags(conn, &entry).await?;
        return Ok(Kept {
            entry,
            existing: false,
            flagged,
        });
    }
    let existing: BlockedRow = sqlx::query_as(BY_KEY)
        .bind(kind.as_str())
        .bind(tag)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(Kept {
        entry: existing.opened(key_store).await?,
        existing: true,
        flagged: Vec::new(),
    })
}

pub(crate) async fn block_paste_content(
    store: &Store,
    id: &PasteId,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<[(BlockedHash, bool); 2]> {
    validate::admin(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let mut row: ContentRow = sqlx::query_as(SHARE_CONTENT)
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    if row.paste.gone_or_deleted() {
        return Err(gone_row(&row.paste));
    }
    let ids = store.keys.core_ids().await?;
    let (content, _) = decode_content(store, &mut row).await?;
    let (exact, normalized) = blob::blocking_store(move || {
        Ok((
            BlobHash::of(content.as_bytes()),
            normalized_content_hash(&content),
        ))
    })
    .await?;
    let blocking = Blocking {
        keys: &store.keys,
        ids: &ids,
        reason,
        source: id,
        actor,
    };
    let first = add_or_keep(&mut tx, HashKind::Exact, &exact, &blocking).await?;
    let second = add_or_keep(&mut tx, HashKind::Normalized, &normalized, &blocking).await?;
    let mut flagged: Vec<String> = first
        .flagged
        .iter()
        .chain(&second.flagged)
        .cloned()
        .collect();
    flagged.sort();
    flagged.dedup();
    announce_flags(&mut tx, &flagged).await?;
    for kept in [&first, &second] {
        if !kept.existing {
            audit_added(
                &store.keys,
                &mut tx,
                actor,
                &kept.entry,
                reason,
                kept.flagged.len(),
            )
            .await?;
        }
    }
    tx.commit().await.map_err(db::db)?;
    Ok([
        (first.entry, first.existing),
        (second.entry, second.existing),
    ])
}

pub(crate) async fn remove(
    store: &Store,
    id: Uuid,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<()> {
    validate::admin(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let removed = sqlx::query_as::<_, BlockedRow>(DELETE)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .opened(&store.keys)
        .await?;
    let target = id.hyphenated().to_string();
    keys::shred(&mut tx, Domain::BLOCKLIST, &[target.as_str()]).await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "blocklist.remove",
            target_type: "blocklist",
            target_id: &target,
            reason,
            details: json!({"kind": removed.kind.as_str(), "hash": removed.hash.to_hex()}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn list(store: &Store, page: &PageRequest) -> StoreResult<Page<BlockedHash>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let mut conn = store.acquire().await?;
    let rows: Vec<BlockedRow> = sqlx::query_as(LIST)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    Ok(db::page(blocked(&store.keys, rows).await?, limit, |b| {
        uuid_keyset(b.created_at, b.id)
    }))
}
