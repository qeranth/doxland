use std::collections::BTreeMap;

use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::audit::{self, Entry};
use crate::blob::{self, Encoded, Frame, Storage};
use crate::channel;
use crate::db::{self, BLOB_FILE_LOCK, PIN_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, Keys};
use crate::outbox;
use crate::rows::{self, PasteRow, listable, live, paste_binding, paste_columns, paste_keyset};
use crate::search_index::{self, Indexed};
use crate::types::{
    AccountSummary, BlobData, BlobHash, Consumption, EventType, FeedCause, ForkRef, IntelRow,
    InvalidValue, IpSubject, Kind, ModActor, NewPaste, Page, PageRequest, PasteBlob, PasteContent,
    PasteId, PasteMeta, PasteModAction, PasteSecrets, PasteStatus, Purpose, SearchConfig, Tier,
    TierRule, TokenHash, TombstoneReason, UserId, Visibility,
};
use crate::validate;

const MAX_PINS: i64 = 10;

pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = $1"
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = $1 FOR UPDATE OF p"
);
pub(crate) const NO_KEY_LOCK_BY_ID: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = $1 FOR NO KEY UPDATE OF p"
);
pub(crate) const SHARE_BY_ID: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = $1 FOR SHARE OF p"
);
macro_rules! content_columns {
    () => {
        ", b.storage AS blob_storage, b.data AS blob_data, b.size_bytes AS blob_size, \
         b.stored_bytes AS blob_stored, b.sealed AS blob_sealed FROM pastes p \
         LEFT JOIN blobs b ON b.hash = p.blob_hash WHERE p.id = $1"
    };
}
pub(crate) const CONTENT_BY_ID: &str = concat!("SELECT ", paste_columns!(), content_columns!());
pub(crate) const RECENT_PUBLIC: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE ",
    listable!("p"),
    " ORDER BY p.created_at DESC, p.id DESC LIMIT $1"
);
pub(crate) const PINNED: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pins pi JOIN pastes p ON p.id = pi.paste_id WHERE ",
    listable!("p"),
    " ORDER BY pi.pinned_at DESC, p.id DESC LIMIT 10"
);
pub(crate) const ARCHIVE: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE ",
    listable!("p"),
    " AND (p.created_at, p.id) < (COALESCE($1::timestamptz, 'infinity'), COALESCE($2::text, '')) \
     ORDER BY p.created_at DESC, p.id DESC LIMIT $3"
);
macro_rules! archive_kind {
    ($kind:literal) => {
        concat!(
            "SELECT ",
            paste_columns!(),
            " FROM pastes p WHERE p.kind = '",
            $kind,
            "' AND ",
            listable!("p"),
            " AND NOT p.burn_after_read AND p.max_views IS NULL \
             AND (p.created_at, p.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::text, '')) ORDER BY p.created_at DESC, p.id DESC LIMIT $3"
        )
    };
}
pub(crate) const ARCHIVE_TEXT: &str = archive_kind!("text");
pub(crate) const ARCHIVE_CODE: &str = archive_kind!("code");
pub(crate) const ARCHIVE_MIXED: &str = archive_kind!("mixed");
pub(crate) const ARCHIVE_DATA: &str = archive_kind!("data");
pub(crate) const ARCHIVE_LOG: &str = archive_kind!("log");
pub(crate) const ARCHIVE_DIFF: &str = archive_kind!("diff");
pub(crate) const ARCHIVE_MARKDOWN: &str = archive_kind!("markdown");
pub(crate) const ARCHIVE_ART: &str = archive_kind!("art");
pub(crate) const USER_PUBLIC: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.owner_id = $1 AND p.status <> 'deleted' AND ",
    listable!("p"),
    " AND (p.created_at, p.id) < (COALESCE($2::timestamptz, 'infinity'), COALESCE($3::text, '')) \
     ORDER BY p.created_at DESC, p.id DESC LIMIT $4"
);
pub(crate) const USER_ALL: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.owner_id = $1 AND p.status IN ('active', 'hidden', 'removed') \
     AND p.purpose IS NULL AND ",
    live!("p"),
    " AND (p.created_at, p.id) < (COALESCE($2::timestamptz, 'infinity'), COALESCE($3::text, '')) \
     ORDER BY p.created_at DESC, p.id DESC LIMIT $4"
);
pub(crate) const ACCOUNT_SUMMARY: &str = concat!(
    "SELECT (SELECT count(*) FROM pastes p WHERE p.owner_id = $1 \
     AND p.status IN ('active', 'hidden', 'removed') AND p.purpose IS NULL AND ",
    live!("p"),
    "), (SELECT count(*) FROM bookmarks WHERE user_id = $1), \
     (SELECT count(*) FROM collections WHERE owner_id = $1)"
);
pub(crate) const MOD_ANY: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", (p.creator_ip_hash IS NOT NULL) AS has_creator_ip FROM pastes p \
     WHERE (p.created_at, p.id) < (COALESCE($1::timestamptz, 'infinity'), COALESCE($2::text, '')) \
     ORDER BY p.created_at DESC, p.id DESC LIMIT $3"
);
macro_rules! mod_by_status {
    ($status:literal, $live:expr) => {
        concat!(
            "SELECT ",
            paste_columns!(),
            ", (p.creator_ip_hash IS NOT NULL) AS has_creator_ip FROM pastes p WHERE p.status = '",
            $status,
            "'",
            $live,
            " AND (p.created_at, p.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::text, '')) ORDER BY p.created_at DESC, p.id DESC LIMIT $3"
        )
    };
}
pub(crate) const MOD_ACTIVE: &str = mod_by_status!("active", concat!(" AND ", live!("p")));
pub(crate) const MOD_HIDDEN: &str = mod_by_status!("hidden", concat!(" AND ", live!("p")));
pub(crate) const MOD_REMOVED: &str = mod_by_status!("removed", concat!(" AND ", live!("p")));
pub(crate) const MOD_DELETED: &str = mod_by_status!("deleted", "");
macro_rules! forks {
    ($filter:expr, $after:literal, $limit:literal) => {
        concat!(
            "SELECT ",
            paste_columns!(),
            " FROM pastes p WHERE p.forked_from = $1 AND ",
            $filter,
            " AND (p.created_at, p.id) < (COALESCE(",
            $after,
            "::timestamptz, 'infinity'), COALESCE($",
            $limit,
            "::text, '')) ORDER BY p.created_at DESC, p.id DESC LIMIT $"
        )
    };
}
pub(crate) const FORKS_PUBLIC: &str = concat!(forks!(listable!("p"), "$2", "3"), "4");
pub(crate) const FORKS_SELF: &str = concat!(
    forks!(
        concat!(
            "((",
            listable!("p"),
            ") OR (p.owner_id = $2 AND p.status IN ('active', 'hidden') AND ",
            live!("p"),
            "))"
        ),
        "$3",
        "4"
    ),
    "5"
);
pub(crate) const FORKS_STAFF: &str = concat!(forks!(live!("p"), "$2", "3"), "4");
pub(crate) const INSERT_PASTE: &str = concat!(
    "INSERT INTO pastes AS p (id, owner_id, owner_name, title, syntax, visibility, encrypted, \
     burn_after_read, comments_enabled, blob_hash, size_bytes, line_count, \
     delete_token_hash, creator_ip_hash, creator_api_key, expires_at, search_tsv, \
     syntax_detected, forked_from, forked_from_rev, max_views, title_sealed, display, kind, \
     lang, dir, intel_engine, search_config, purpose, e2e_sealed, e2e_root, title_tag) \
     VALUES ($1, $2, $3, '', $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, \
     CASE WHEN $16 THEN ''::tsvector END, $17, $18, $19, \
     $20, $21, $22, $23, $24, $25, $27, CASE WHEN $16 THEN $26::text ELSE 'simple' END, $28, \
     $29, $30, $31) ON CONFLICT (id) DO NOTHING RETURNING ",
    paste_columns!()
);
pub(crate) const INSERT_BLOB_INTEL: &str = "INSERT INTO blob_intel (blob_hash, engine, kind, \
     confidence, lang, lang_confidence, script, dir, code_lang, stats, observations, degraded) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
     ON CONFLICT (blob_hash, engine) DO NOTHING";
pub(crate) const PRECHECK: &str = "SELECT EXISTS (SELECT 1 FROM pastes WHERE id = $1), \
     EXISTS (SELECT 1 FROM blocked_hashes WHERE kind = 'exact' \
     AND hash = ANY(ARRAY[$2, $3]::bytea[]) AND keyed = (hash = $2))";
pub(crate) const REVISION_STATE: &str =
    "SELECT removed_at IS NOT NULL FROM paste_revisions WHERE paste_id = $1 AND rev = $2";
pub(crate) const CONSUME: &str = "UPDATE pastes p SET \
     views_consumed = p.views_consumed + CASE WHEN p.max_views IS NULL THEN 0 ELSE 1 END, \
     consumed_at = CASE WHEN p.burn_after_read OR p.views_consumed + 1 = p.max_views \
     THEN now() END \
     WHERE p.id = $1 AND p.status = 'active' AND p.consumed_at IS NULL \
     AND (p.expires_at IS NULL OR p.expires_at > now()) \
     AND (p.burn_after_read OR p.views_consumed < p.max_views) \
     RETURNING p.views_consumed, p.consumed_at IS NOT NULL";
pub(crate) const TOMBSTONE: &str = "UPDATE pastes SET status = 'deleted', tombstone_reason = $2, \
     status_changed_at = CASE \
     WHEN $2 IN ('burned', 'view_limit') AND consumed_at IS NOT NULL \
     THEN consumed_at + interval '60 seconds' \
     WHEN $2 = 'expired' AND expires_at IS NOT NULL AND expires_at <= COALESCE($3, now()) \
     THEN expires_at ELSE COALESCE($3, now()) END, \
     title = '', delete_token_hash = NULL, creator_ip_hash = NULL, \
     creator_ip_sealed = NULL, search_tsv = NULL, search_config = 'simple', kind = NULL, lang = NULL, dir = NULL, \
     intel_engine = NULL, size_bytes = 0, line_count = 0, blob_hash = NULL, revision_e2e = NULL, \
     revision_message = '', consumed_at = NULL, title_sealed = NULL, message_sealed = NULL, \
     e2e_sealed = NULL, e2e_root = NULL, title_tag = NULL \
     WHERE id = ANY($1) AND status <> 'deleted' RETURNING id, old.blob_hash, visibility";
const SHRED_APPEALS: &str = "DELETE FROM object_keys WHERE domain = 4 AND ref IN \
     (SELECT id::text FROM appeals WHERE paste_id = ANY($1))";
const STORE_CREATOR_IP: &str = "UPDATE pastes SET creator_ip_sealed = $2 WHERE id = $1";
const CREATOR_IP: &str = "SELECT creator_ip_sealed, created_at FROM pastes WHERE id = $1";
pub(crate) const DROP_REVISIONS: &str =
    "DELETE FROM paste_revisions WHERE paste_id = ANY($1) RETURNING blob_hash";
pub(crate) const LOCK_BLOBS: &str =
    "SELECT hash FROM blobs WHERE hash = ANY($1) ORDER BY hash FOR NO KEY UPDATE";
pub(crate) const RELEASE_BLOBS: &str = "UPDATE blobs b SET refcount = b.refcount - c.n, \
     zero_since = CASE WHEN b.refcount = c.n THEN COALESCE($3, now()) END \
     FROM unnest($1::bytea[], $2::int4[]) AS c(hash, n) \
     WHERE b.hash = c.hash AND b.refcount >= c.n";
pub(crate) const DROP_EXTRAS: [&str; 8] = [
    "DELETE FROM pins WHERE paste_id = ANY($1)",
    "DELETE FROM bookmarks WHERE paste_id = ANY($1)",
    "DELETE FROM collection_items WHERE paste_id = ANY($1)",
    "DELETE FROM trending WHERE paste_id = ANY($1)",
    "DELETE FROM paste_uniques WHERE paste_id = ANY($1)",
    "DELETE FROM profile_pins WHERE paste_id = ANY($1)",
    "DELETE FROM profile_bios WHERE paste_id = ANY($1)",
    "DELETE FROM vault_entries WHERE paste_id = ANY($1)",
];
pub(crate) const CLEAR_REVIEW_TOKENS: &str = "UPDATE reports SET review_token_sealed = NULL \
     WHERE paste_id = ANY($1) AND review_token_sealed IS NOT NULL";
pub(crate) const CLOSE_APPEALS: &str = "UPDATE appeals SET status = 'closed', decided_at = now() \
     WHERE paste_id = ANY($1) AND status = 'open'";
pub(crate) const DELETED_EVENTS: &str = "INSERT INTO outbox (event_type, paste_id, payload, traceparent) \
     SELECT 'paste.deleted', v.id, jsonb_build_object('paste_id', v.id, 'reason', $2::text), $3 \
     FROM unnest($1::text[]) WITH ORDINALITY AS v(id, ord) ORDER BY v.ord";
pub(crate) const BLOB_BY_HASH: &str = "SELECT b.storage, b.data, b.size_bytes, b.stored_bytes, \
     b.sealed, (SELECT k.wrapped FROM object_keys k WHERE k.domain = 1 AND k.ref = $2) \
     FROM blobs b WHERE b.hash = $1 AND b.refcount > 0";

#[derive(sqlx::FromRow)]
pub(crate) struct ContentRow {
    #[sqlx(flatten)]
    pub(crate) paste: PasteRow,
    blob_storage: Option<String>,
    blob_data: Option<Vec<u8>>,
    blob_size: Option<i32>,
    blob_stored: Option<i32>,
    #[sqlx(default)]
    blob_sealed: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct StaffRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    has_creator_ip: bool,
}

type SecretsRow = (Option<[u8; 32]>, Option<[u8; 16]>);
type BlobRow = (String, Option<Vec<u8>>, i32, i32, bool, Option<Vec<u8>>);

#[derive(sqlx::FromRow)]
struct BlobUpsert {
    inserted: bool,
    storage: String,
    stored_bytes: i32,
    sealed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tombstoned {
    pub(crate) pastes: u64,
    pub(crate) appeals_closed: u64,
    pub(crate) public: Vec<String>,
}

impl Tombstoned {
    pub(crate) async fn announce(&self, conn: &mut PgConnection) -> StoreResult<()> {
        let ids: Vec<&str> = self.public.iter().map(String::as_str).collect();
        channel::append_pastes(conn, &ids, FeedCause::Deleted).await
    }
}

pub(crate) fn gone(meta: &PasteMeta) -> StoreError {
    StoreError::Gone(meta.tombstone_reason.unwrap_or(TombstoneReason::Expired))
}

pub(crate) fn gone_row(row: &PasteRow) -> StoreError {
    StoreError::Gone(row.gone_reason().unwrap_or(TombstoneReason::Expired))
}

pub(crate) fn char_prefix(value: &str, chars: usize) -> &str {
    match value.char_indices().nth(chars) {
        Some((index, _)) => &value[..index],
        None => value,
    }
}

pub(crate) async fn fetch_row(
    conn: &mut PgConnection,
    sql: &'static str,
    id: &PasteId,
) -> StoreResult<PasteRow> {
    sqlx::query_as::<_, PasteRow>(sql)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)
}

pub(crate) const BLOBS_TABLE: &str = "core.blobs";

pub(crate) struct StoredBlob {
    pub(crate) storage: String,
    pub(crate) data: Option<Vec<u8>>,
    pub(crate) size: i32,
    pub(crate) stored: i32,
    pub(crate) sealed: Option<bool>,
}

pub(crate) async fn row_key(keys: &Keys, row: &PasteRow) -> StoreResult<Option<DataKey>> {
    if let Some(dek) = &row.dek {
        return Ok(Some(dek.clone()));
    }
    match row.key_wrapped.as_deref() {
        Some(wrapped) => keys.unwrap(Domain::PASTE, &row.id, wrapped).await.map(Some),
        None => Ok(None),
    }
}

fn open_blob(dek: Option<&DataKey>, hash: &BlobHash, record: &[u8]) -> StoreResult<Vec<u8>> {
    let dek = dek.ok_or_else(|| blob::corrupt(hash))?;
    let hex = hash.to_hex();
    keys::open_bytes(
        dek,
        SealPurpose::BLOB,
        &Binding::new(BLOBS_TABLE, "data", &hex, 0),
        record,
    )
    .map_err(|_| blob::corrupt(hash))
}

pub(crate) async fn decode_blob(
    store: &Store,
    dek: Option<DataKey>,
    hash: BlobHash,
    stored_blob: StoredBlob,
) -> StoreResult<(String, Vec<u8>)> {
    let StoredBlob {
        storage,
        data,
        size,
        stored,
        sealed,
    } = stored_blob;
    let size = usize::try_from(size).map_err(|_| blob::corrupt(&hash))?;
    let stored = usize::try_from(stored).map_err(|_| blob::corrupt(&hash))?;
    let dir = store.blob_dir.clone();
    let storage = Storage::parse(&storage)?;
    blob::blocking_store(move || {
        let (bytes, sealed) = match storage {
            Storage::Inline => {
                let data = data.ok_or_else(|| blob::corrupt(&hash))?;
                if data.len() != stored {
                    return Err(blob::corrupt(&hash));
                }
                let sealed = sealed.unwrap_or_else(|| blob::is_sealed_record(&data));
                (data, sealed)
            }
            Storage::File => {
                let sealed = sealed.unwrap_or_else(|| blob::path_for(&dir, &hash, true).exists());
                (blob::read_file(&dir, &hash, sealed, stored)?, sealed)
            }
        };
        if sealed {
            let frame = open_blob(dek.as_ref(), &hash, &bytes)?;
            let content = blob::decode_frame(&frame, size, &hash)?;
            Ok((content, frame))
        } else {
            let content = blob::decode(&bytes, size, &hash)?;
            Ok((content, bytes))
        }
    })
    .await
}

pub(crate) async fn decode_content(
    store: &Store,
    row: &mut ContentRow,
) -> StoreResult<(String, Vec<u8>)> {
    let hash = BlobHash(
        row.paste
            .blob_hash
            .ok_or_else(|| db::corrupt_row("blob hash"))?,
    );
    let (Some(storage), Some(size), Some(stored)) =
        (row.blob_storage.clone(), row.blob_size, row.blob_stored)
    else {
        return Err(blob::corrupt(&hash));
    };
    let dek = row_key(&store.keys, &row.paste).await?;
    row.paste.dek.clone_from(&dek);
    decode_blob(
        store,
        dek,
        hash,
        StoredBlob {
            storage,
            data: row.blob_data.take(),
            size,
            stored,
            sealed: row.blob_sealed,
        },
    )
    .await
}

pub(crate) async fn read_hash(
    store: &Store,
    conn: &mut PgConnection,
    paste: &PasteId,
    hash: &BlobHash,
) -> StoreResult<(String, Vec<u8>)> {
    let row: Option<BlobRow> = sqlx::query_as(BLOB_BY_HASH)
        .bind(hash.0)
        .bind(paste.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (storage, data, size, stored, sealed, wrapped) = row.ok_or_else(|| blob::corrupt(hash))?;
    let dek = match wrapped.as_deref() {
        Some(wrapped) => Some(
            store
                .keys
                .unwrap(Domain::PASTE, paste.as_str(), wrapped)
                .await?,
        ),
        None => None,
    };
    decode_blob(
        store,
        dek,
        *hash,
        StoredBlob {
            storage,
            data,
            size,
            stored,
            sealed: Some(sealed),
        },
    )
    .await
}

pub(crate) fn e2e_root(e2e: Option<&serde_json::Map<String, Value>>) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let id = e2e?.get("id")?.as_str()?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(id)
        .ok()?;
    (bytes.len() == 32).then_some(bytes)
}

pub(crate) async fn seal_blob(
    store: &Store,
    dek: &DataKey,
    paste: &str,
    content: &str,
    frame: &Frame,
) -> StoreResult<Encoded> {
    let ids = store.keys.core_ids().await?;
    let dek = dek.clone();
    let paste = paste.to_owned();
    let content = content.to_owned();
    let size = frame.size;
    let frame = frame.bytes.clone();
    blob::blocking_store(move || {
        let tag = BlobHash(ids.blob(&paste, content.as_bytes()));
        let hex = tag.to_hex();
        let sealed = keys::seal_bytes(
            &dek,
            SealPurpose::BLOB,
            &Binding::new(BLOBS_TABLE, "data", &hex, 0),
            &frame,
        )?;
        let content_hash = BlobHash::of(content.as_bytes());
        Ok(Encoded {
            hash: tag,
            content: content_hash,
            block_tag: Some(ids.block_exact(&content_hash.0)),
            size,
            storage: blob::storage_for(sealed.len()),
            bytes: sealed,
            sealed: true,
        })
    })
    .await
}

pub(crate) struct Prepared {
    frame: Frame,
    line_count: i32,
    searchable: bool,
    has_delete_token: bool,
    purpose: Option<Purpose>,
}

impl Prepared {
    pub(crate) fn has_delete_token(&self) -> bool {
        self.has_delete_token
    }
}

async fn check_fork_source(
    conn: &mut PgConnection,
    paste: &NewPaste,
    fork: &ForkRef,
) -> StoreResult<()> {
    let source = fetch_row(conn, SELECT_BY_ID, &fork.paste_id).await?;
    if source.gone_or_deleted() {
        return Err(gone_row(&source));
    }
    if source.stored_status()? != PasteStatus::Active || source.ephemeral() || source.is_bio() {
        return Err(StoreError::Conflict("not_forkable"));
    }
    if fork.revision > source.revision {
        return Err(StoreError::NotFound);
    }
    if fork.revision < source.revision {
        let removed: Option<bool> = sqlx::query_scalar(REVISION_STATE)
            .bind(fork.paste_id.as_str())
            .bind(fork.revision)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
        match removed {
            None => return Err(StoreError::NotFound),
            Some(true) => return Err(StoreError::RevisionRemoved),
            Some(false) => {}
        }
    }
    let source_rank = crate::types::Visibility::parse(&source.visibility)
        .map_err(|_| db::corrupt_row("visibility"))?
        .rank();
    if paste.visibility.rank() > source_rank {
        return Err(StoreError::Invalid(InvalidValue("visibility")));
    }
    if source.encrypted && !paste.encrypted {
        return Err(StoreError::Invalid(InvalidValue("encrypted")));
    }
    Ok(())
}

pub(crate) async fn tier_of(conn: &mut PgConnection, owner: Option<UserId>) -> StoreResult<Tier> {
    match owner {
        None => Ok(Tier::Guest),
        Some(user) => Ok(channel::rank_for_update(conn, user).await?.tier()),
    }
}

fn check_tier(paste: &NewPaste, tier: Tier, now: OffsetDateTime) -> StoreResult<()> {
    let caps = tier.caps();
    if paste.content.len() > caps.content_bytes {
        return Err(StoreError::TierLimit {
            rule: TierRule::Content,
            tier,
        });
    }
    if !caps.allows_expiry(paste.expires_at, now) {
        return Err(StoreError::TierLimit {
            rule: TierRule::Expiry,
            tier,
        });
    }
    Ok(())
}

fn mandatory_encryption(paste: &NewPaste) -> StoreResult<()> {
    let refuse = |field, code| Err(StoreError::Field { field, code });
    if paste.encrypted && paste.visibility == Visibility::Public {
        return refuse("visibility", "e2e_not_public");
    }
    let protected = paste.visibility != Visibility::Public
        || paste.burn_after_read
        || paste.max_views.is_some();
    if protected && !paste.encrypted {
        return refuse("content", "e2e_required");
    }
    Ok(())
}

pub(crate) async fn prepare(
    store: &Store,
    conn: &mut PgConnection,
    paste: &NewPaste,
) -> StoreResult<Prepared> {
    let now = OffsetDateTime::now_utc();
    validate::new_paste(paste, now)?;
    mandatory_encryption(paste)?;
    let tier = tier_of(conn, paste.owner.as_ref().map(|owner| owner.id)).await?;
    check_tier(paste, tier, now)?;
    prepare_checked(store, conn, paste, None).await
}

pub(crate) async fn prepare_checked(
    store: &Store,
    conn: &mut PgConnection,
    paste: &NewPaste,
    purpose: Option<Purpose>,
) -> StoreResult<Prepared> {
    let line_count = validate::line_count(&paste.content)?;
    let content_hash = BlobHash::of(paste.content.as_bytes());
    let ids = store.keys.core_ids().await?;
    let (taken, blocked): (bool, bool) = sqlx::query_as(PRECHECK)
        .bind(paste.id.as_str())
        .bind(ids.block_exact(&content_hash.0))
        .bind(content_hash.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if blocked {
        return Err(StoreError::BlockedContent);
    }
    if taken {
        return Err(StoreError::Conflict("id"));
    }
    if let Some(fork) = &paste.forked_from {
        check_fork_source(conn, paste, fork).await?;
    }
    let content = paste.content.clone();
    let frame = blob::blocking_store(move || blob::compress(content.as_bytes())).await?;
    Ok(Prepared {
        frame,
        line_count,
        searchable: paste.searchable && validate::searchable(paste),
        has_delete_token: paste.delete_token_hash.is_some(),
        purpose,
    })
}

pub(crate) fn e2e_violation(error: sqlx::Error) -> StoreError {
    if db::check_violation(
        &error,
        &["pastes_revision_e2e", "paste_revisions_e2e_check"],
    ) {
        StoreError::Invalid(InvalidValue("e2e"))
    } else {
        db::db(error)
    }
}

type SealedFields = (Option<Vec<u8>>, Option<Vec<u8>>);

fn seal_fields(dek: &DataKey, paste: &NewPaste) -> StoreResult<SealedFields> {
    let title = keys::seal_text(
        dek,
        SealPurpose::TITLE,
        &paste_binding("title", paste.id.as_str(), 1),
        &paste.title,
    )?;
    let e2e = match &paste.e2e {
        Some(object) => Some(keys::seal_bytes(
            dek,
            SealPurpose::E2E_META,
            &paste_binding("revision_e2e", paste.id.as_str(), 1),
            Value::Object(object.clone()).to_string().as_bytes(),
        )?),
        None => None,
    };
    Ok((title, e2e))
}

fn utc_day(at: OffsetDateTime) -> String {
    let date = at.to_offset(time::UtcOffset::UTC).date();
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn creator_ip_binding(row: &str) -> Binding<'_> {
    Binding::new("core.pastes", "creator_ip", row, 0)
}

async fn seal_creator_ip(
    store: &Store,
    conn: &mut PgConnection,
    id: &str,
    subject: &IpSubject,
    created_at: OffsetDateTime,
) -> StoreResult<()> {
    let key = store
        .keys
        .object_key_or_create(conn, Domain::IP_DAY, &utc_day(created_at))
        .await?;
    let row = format!("pastes/{id}");
    let sealed = keys::seal_text(
        &key,
        SealPurpose::IP,
        &creator_ip_binding(&row),
        subject.as_str(),
    )?;
    sqlx::query(STORE_CREATOR_IP)
        .bind(id)
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn creator_address(store: &Store, id: &PasteId) -> StoreResult<Option<IpSubject>> {
    let mut conn = store.acquire().await?;
    let row: Option<(Option<Vec<u8>>, OffsetDateTime)> = sqlx::query_as(CREATOR_IP)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (sealed, created_at) = row.ok_or(StoreError::NotFound)?;
    let Some(sealed) = sealed else {
        return Ok(None);
    };
    let Some(key) = store
        .keys
        .object_key(&mut conn, Domain::IP_DAY, &utc_day(created_at))
        .await?
    else {
        return Ok(None);
    };
    let row = format!("pastes/{}", id.as_str());
    let subject = keys::open_text(
        Some(&key),
        SealPurpose::IP,
        &creator_ip_binding(&row),
        Some(&sealed),
    )?;
    Ok(Some(IpSubject::new(subject)))
}

async fn index_new(
    store: &Store,
    conn: &mut PgConnection,
    paste: &NewPaste,
    config: SearchConfig,
    created_at: OffsetDateTime,
) -> StoreResult<()> {
    search_index::write(
        store,
        conn,
        &Indexed {
            paste_id: paste.id.as_str(),
            config,
            title: &paste.title,
            content: &paste.content,
            created_at,
        },
    )
    .await
}

pub(crate) async fn bind_photos(
    store: &Store,
    conn: &mut PgConnection,
    meta: &mut PasteMeta,
    owner: Option<UserId>,
    photos: &crate::media::PhotoInput,
) -> StoreResult<()> {
    let owner = owner.ok_or(StoreError::Field {
        field: "attachments",
        code: "upload_mode",
    })?;
    let bound = Box::pin(crate::media::bind_paste(
        store,
        conn,
        &meta.id,
        owner,
        meta.revision,
        photos,
    ))
    .await?;
    meta.photo_count = bound.photo_count;
    Ok(())
}

async fn bind_extras(
    store: &Store,
    conn: &mut PgConnection,
    paste: &NewPaste,
    meta: &mut PasteMeta,
) -> StoreResult<()> {
    if let Some(photos) = &paste.photos {
        let owner = meta.owner_id;
        bind_photos(store, conn, meta, owner, photos).await?;
    }
    if let Some(bound) = &paste.crew {
        let owner = meta.owner_id.ok_or(StoreError::Field {
            field: "crew",
            code: "invalid",
        })?;
        Box::pin(crate::crews::bind_paste(
            conn,
            &store.keys,
            &meta.id,
            owner,
            bound,
        ))
        .await?;
    }
    Ok(())
}

pub(crate) async fn insert(
    store: &Store,
    conn: &mut PgConnection,
    paste: &NewPaste,
    prepared: &Prepared,
) -> StoreResult<PasteMeta> {
    let dek = store
        .keys
        .object_key_or_create(conn, Domain::PASTE, paste.id.as_str())
        .await?;
    let encoded = &seal_blob(
        store,
        &dek,
        paste.id.as_str(),
        &paste.content,
        &prepared.frame,
    )
    .await?;
    reference_blob(store, conn, encoded).await?;
    let (title_sealed, e2e_sealed) = seal_fields(&dek, paste)?;
    let title_tag = store
        .keys
        .core_ids()
        .await?
        .title(paste.id.as_str(), &paste.title);
    if let Some(intel) = &paste.intel {
        insert_blob_intel(conn, &encoded.hash, intel).await?;
    }
    let search_config = if prepared.searchable {
        paste.search_config
    } else {
        SearchConfig::Simple
    };
    let inserted = sqlx::query_as::<_, PasteRow>(INSERT_PASTE)
        .bind(paste.id.as_str())
        .bind(paste.owner.as_ref().map(|owner| owner.id.0))
        .bind(paste.owner.as_ref().map(|owner| owner.name.as_str()))
        .bind(paste.syntax.as_str())
        .bind(paste.visibility.as_str())
        .bind(paste.encrypted)
        .bind(paste.burn_after_read)
        .bind(paste.comments_enabled)
        .bind(encoded.hash.0)
        .bind(encoded.size)
        .bind(prepared.line_count)
        .bind(paste.delete_token_hash.map(|TokenHash(bytes)| bytes))
        .bind(paste.creator_ip_hash.map(|hash| hash.0))
        .bind(paste.creator_api_key)
        .bind(paste.expires_at)
        .bind(prepared.searchable)
        .bind(paste.syntax_detected)
        .bind(
            paste
                .forked_from
                .as_ref()
                .map(|fork| fork.paste_id.as_str()),
        )
        .bind(paste.forked_from.as_ref().map(|fork| fork.revision))
        .bind(paste.max_views)
        .bind(title_sealed)
        .bind(paste.display.as_str())
        .bind(paste.intel.as_ref().map(|intel| intel.kind.as_str()))
        .bind(paste.intel.as_ref().map(|intel| intel.lang.as_str()))
        .bind(paste.intel.as_ref().map(|intel| intel.dir.as_str()))
        .bind(search_config.as_str())
        .bind(paste.intel.as_ref().map(|intel| i32::from(intel.engine)))
        .bind(prepared.purpose.map(Purpose::as_str))
        .bind(e2e_sealed)
        .bind(e2e_root(paste.e2e.as_ref()))
        .bind(title_tag.as_slice())
        .fetch_optional(&mut *conn)
        .await
        .map_err(e2e_violation)?;
    let Some(mut row) = inserted else {
        return Err(StoreError::Conflict("id"));
    };
    if let Some(subject) = &paste.creator_ip {
        seal_creator_ip(store, conn, paste.id.as_str(), subject, row.created_at).await?;
    }
    if prepared.searchable {
        index_new(store, conn, paste, search_config, row.created_at).await?;
    }
    row.dek = Some(dek);
    let mut meta = row.into_meta()?;
    bind_extras(store, conn, paste, &mut meta).await?;
    outbox::push(
        conn,
        store.trace(),
        EventType::PasteCreated,
        meta.id.as_str(),
        &outbox::created_payload(&meta)?,
    )
    .await?;
    channel::append_paste(
        conn,
        meta.id.as_str(),
        meta.visibility == Visibility::Public && !meta.encrypted,
        FeedCause::Created,
    )
    .await?;
    Ok(meta)
}

pub(crate) async fn insert_blob_intel(
    conn: &mut PgConnection,
    hash: &BlobHash,
    intel: &IntelRow,
) -> StoreResult<()> {
    let stats = serde_json::to_value(intel.stats).map_err(|_| InvalidValue("intel stats"))?;
    let observations =
        serde_json::to_value(intel.observations).map_err(|_| InvalidValue("intel observations"))?;
    sqlx::query(INSERT_BLOB_INTEL)
        .bind(hash.0)
        .bind(i32::from(intel.engine))
        .bind(intel.kind.as_str())
        .bind(i16::from(intel.confidence))
        .bind(intel.lang.as_str())
        .bind(i16::from(intel.lang_confidence))
        .bind(intel.script.as_str())
        .bind(intel.dir.as_str())
        .bind(intel.code_lang.as_str())
        .bind(stats)
        .bind(observations)
        .bind(intel.degraded.map(crate::types::Degraded::as_str))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn create(
    store: &Store,
    paste: &NewPaste,
    keep: Option<(UserId, &[u8])>,
) -> StoreResult<PasteMeta> {
    let mut tx = store.begin().await?;
    let prepared = prepare(store, &mut tx, paste).await?;
    let meta = insert(store, &mut tx, paste, &prepared).await?;
    if let Some((owner, entry)) = keep {
        keep_entry(store, &mut tx, &meta, owner, entry).await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(meta)
}

pub(crate) async fn keep_entry(
    store: &Store,
    conn: &mut PgConnection,
    meta: &PasteMeta,
    owner: UserId,
    entry: &[u8],
) -> StoreResult<()> {
    if meta.owner_id != Some(owner) || !meta.encrypted || meta.e2e_root.is_none() {
        return Err(StoreError::Field {
            field: "vault_entry",
            code: "invalid",
        });
    }
    crate::vault::write(store, conn, owner, &meta.id, entry, 1).await
}

pub(crate) async fn reference_blob(
    store: &Store,
    conn: &mut PgConnection,
    encoded: &Encoded,
) -> StoreResult<()> {
    store_blob(store, conn, encoded).await?;
    if crate::blocklist::blocked_on(store, conn, crate::types::HashKind::Exact, &encoded.content)
        .await?
    {
        return Err(StoreError::BlockedContent);
    }
    Ok(())
}

pub(crate) async fn store_blob(
    store: &Store,
    conn: &mut PgConnection,
    encoded: &Encoded,
) -> StoreResult<()> {
    for key in [&encoded.hash, &encoded.content] {
        sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
            .bind(BLOB_FILE_LOCK)
            .bind(db::lock_key(&key.0))
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    let upsert: BlobUpsert = sqlx::query_as(
        "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount, zero_since, \
         sealed, block_tag) VALUES ($1, $2, $3, $4, $5, 1, NULL, $6, $7) \
         ON CONFLICT (hash) DO UPDATE SET refcount = blobs.refcount + 1, zero_since = NULL \
         RETURNING (old.hash IS NULL) AS inserted, new.storage, new.stored_bytes, new.sealed",
    )
    .bind(encoded.hash.0)
    .bind(encoded.size)
    .bind(i32::try_from(encoded.bytes.len()).map_err(|_| InvalidValue("content"))?)
    .bind(encoded.storage.as_str())
    .bind((encoded.storage == Storage::Inline).then_some(encoded.bytes.as_slice()))
    .bind(encoded.sealed)
    .bind(encoded.block_tag.as_ref().map(<[u8; 32]>::as_slice))
    .fetch_one(&mut *conn)
    .await
    .map_err(db::db)?;
    if Storage::parse(&upsert.storage)? == Storage::File {
        ensure_file(store, conn, encoded, &upsert).await?;
    }
    Ok(())
}

async fn ensure_file(
    store: &Store,
    conn: &mut PgConnection,
    encoded: &Encoded,
    upsert: &BlobUpsert,
) -> StoreResult<()> {
    let dir = store.blob_dir.clone();
    let hash = encoded.hash;
    let bytes = encoded.bytes.clone();
    let sealed = upsert.sealed;
    if upsert.sealed != encoded.sealed {
        return Err(blob::corrupt(&hash));
    }
    if upsert.inserted {
        return blob::blocking(move || blob::write_file(&dir, &hash, sealed, &bytes)).await;
    }
    let size = usize::try_from(encoded.size).map_err(|_| InvalidValue("content"))?;
    let stored =
        usize::try_from(upsert.stored_bytes).map_err(|_| db::corrupt_row("stored bytes"))?;
    let rewritten = blob::blocking_store(move || {
        if blob::file_is_valid(&dir, &hash, sealed, size, stored)? {
            Ok(false)
        } else {
            tracing::warn!(
                code = "blob_rewritten",
                "a blob file was missing or invalid and was rewritten"
            );
            blob::write_file(&dir, &hash, sealed, &bytes).map_err(StoreError::Blob)?;
            Ok(true)
        }
    })
    .await?;
    if rewritten && encoded.bytes.len() != stored {
        sqlx::query("UPDATE blobs SET stored_bytes = $2 WHERE hash = $1")
            .bind(encoded.hash.0)
            .bind(i32::try_from(encoded.bytes.len()).map_err(|_| InvalidValue("content"))?)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

pub(crate) async fn release_blobs(
    conn: &mut PgConnection,
    blobs: impl IntoIterator<Item = [u8; 32]>,
    at: Option<OffsetDateTime>,
) -> StoreResult<()> {
    let mut counts: BTreeMap<[u8; 32], i32> = BTreeMap::new();
    for hash in blobs {
        *counts.entry(hash).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return Ok(());
    }
    let hashes: Vec<[u8; 32]> = counts.keys().copied().collect();
    let amounts: Vec<i32> = counts.values().copied().collect();
    sqlx::query(LOCK_BLOBS)
        .bind(&hashes)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let released = sqlx::query(RELEASE_BLOBS)
        .bind(&hashes)
        .bind(&amounts)
        .bind(at)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    if released.rows_affected() != u64::try_from(hashes.len()).unwrap_or(u64::MAX) {
        tracing::warn!(
            code = "refcount_drift",
            expected = hashes.len(),
            released = released.rows_affected(),
            "blob reference counts were lower than the rows referencing them"
        );
    }
    Ok(())
}

pub(crate) async fn get(store: &Store, id: &PasteId) -> StoreResult<PasteMeta> {
    let mut conn = store.acquire().await?;
    let row = fetch_row(&mut conn, SELECT_BY_ID, id).await?;
    drop(conn);
    rows::meta(&store.keys, row).await
}

pub(crate) async fn secrets(store: &Store, id: &PasteId) -> StoreResult<PasteSecrets> {
    let mut conn = store.acquire().await?;
    let row: Option<SecretsRow> =
        sqlx::query_as("SELECT delete_token_hash, creator_ip_hash FROM pastes WHERE id = $1")
            .bind(id.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
    let (delete_token_hash, creator_ip_hash) = row.ok_or(StoreError::NotFound)?;
    Ok(PasteSecrets {
        delete_token_hash: delete_token_hash.map(TokenHash),
        creator_ip_hash: creator_ip_hash.map(crate::types::IpHash),
    })
}

pub(crate) async fn read_blob(store: &Store, id: &PasteId) -> StoreResult<PasteBlob> {
    let mut conn = store.acquire().await?;
    let mut row: ContentRow = sqlx::query_as(CONTENT_BY_ID)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    drop(conn);
    if row.paste.gone_or_deleted() {
        return Err(gone_row(&row.paste));
    }
    let (content, frame) = decode_content(store, &mut row).await?;
    Ok(PasteBlob {
        meta: row.paste.into_meta()?,
        content,
        frame,
    })
}

pub(crate) async fn read_content(store: &Store, id: &PasteId) -> StoreResult<PasteContent> {
    let PasteBlob { meta, content, .. } = read_blob(store, id).await?;
    Ok(PasteContent { meta, content })
}

pub(crate) async fn read_blob_by_hash(
    store: &Store,
    paste: &PasteId,
    hash: &BlobHash,
) -> StoreResult<BlobData> {
    let mut conn = store.acquire().await?;
    let row: Option<BlobRow> = sqlx::query_as(BLOB_BY_HASH)
        .bind(hash.0)
        .bind(paste.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let (storage, data, size, stored, sealed, wrapped) = row.ok_or(StoreError::NotFound)?;
    let dek = match wrapped.as_deref() {
        Some(wrapped) => Some(
            store
                .keys
                .unwrap(Domain::PASTE, paste.as_str(), wrapped)
                .await?,
        ),
        None => None,
    };
    let (content, frame) = decode_blob(
        store,
        dek,
        *hash,
        StoredBlob {
            storage,
            data,
            size,
            stored,
            sealed: Some(sealed),
        },
    )
    .await?;
    Ok(BlobData { content, frame })
}

async fn refused_consumption(conn: &mut PgConnection, id: &PasteId) -> StoreError {
    let row = match fetch_row(conn, SELECT_BY_ID, id).await {
        Ok(row) => row,
        Err(error) => return error,
    };
    if row.gone_or_deleted() {
        return gone_row(&row);
    }
    if !row.ephemeral() {
        return StoreError::Conflict("not_burn_after_read");
    }
    if row.consumed_at.is_some() {
        return StoreError::Gone(if row.burn_after_read {
            TombstoneReason::Burned
        } else {
            TombstoneReason::ViewLimit
        });
    }
    match row.stored_status() {
        Ok(PasteStatus::Active) => StoreError::Conflict("not_burn_after_read"),
        Ok(_) => StoreError::NotFound,
        Err(error) => error,
    }
}

pub(crate) async fn consume(store: &Store, id: &PasteId) -> StoreResult<Consumption> {
    let mut tx = store.begin().await?;
    let consumed: Option<(i32, bool)> = sqlx::query_as(CONSUME)
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let Some((views_consumed, last)) = consumed else {
        return Err(refused_consumption(&mut tx, id).await);
    };
    let mut row: ContentRow = sqlx::query_as(CONTENT_BY_ID)
        .bind(id.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let (content, _) = decode_content(store, &mut row).await?;
    let unit = if row.paste.burn_after_read {
        1
    } else {
        views_consumed
    };
    let meta = row.paste.into_meta()?;
    if last {
        sqlx::query("DELETE FROM pins WHERE paste_id = $1")
            .bind(id.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        outbox::push(
            &mut tx,
            store.trace(),
            EventType::PasteUpdated,
            id.as_str(),
            &json!({"paste_id": id.as_str(), "change": "consumed"}),
        )
        .await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(Consumption {
        content: PasteContent { meta, content },
        unit,
        last,
    })
}

pub(crate) async fn delete(
    store: &Store,
    id: &PasteId,
    reason: TombstoneReason,
) -> StoreResult<()> {
    if !matches!(reason, TombstoneReason::Owner | TombstoneReason::Token) {
        return Err(StoreError::Invalid(InvalidValue("tombstone reason")));
    }
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, id).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    if row.stored_status()? == PasteStatus::Removed {
        return Err(StoreError::NotFound);
    }
    let done = tombstone(&mut tx, store.trace(), &[id.as_str()], reason, None).await?;
    done.announce(&mut tx).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn close_appeals(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<u64> {
    let closed = sqlx::query(CLOSE_APPEALS)
        .bind(ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(closed.rows_affected())
}

pub(crate) async fn tombstone(
    conn: &mut PgConnection,
    trace: Option<&str>,
    ids: &[&str],
    reason: TombstoneReason,
    at: Option<OffsetDateTime>,
) -> StoreResult<Tombstoned> {
    if ids.is_empty() {
        return Ok(Tombstoned::default());
    }
    let tombstoned: Vec<(String, Option<[u8; 32]>, String)> = sqlx::query_as(TOMBSTONE)
        .bind(ids)
        .bind(reason.as_str())
        .bind(at)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if tombstoned.is_empty() {
        return Ok(Tombstoned::default());
    }
    let gone_ids: Vec<&str> = tombstoned.iter().map(|(id, _, _)| id.as_str()).collect();
    sqlx::query(SHRED_APPEALS)
        .bind(&gone_ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let revision_blobs: Vec<Option<[u8; 32]>> = sqlx::query_scalar(DROP_REVISIONS)
        .bind(&gone_ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let blobs = tombstoned
        .iter()
        .filter_map(|(_, blob, _)| *blob)
        .chain(revision_blobs.into_iter().flatten());
    release_blobs(conn, blobs, at).await?;
    for sql in DROP_EXTRAS {
        sqlx::query(sql)
            .bind(&gone_ids)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    crate::social::forget_paste(conn, &gone_ids).await?;
    search_index::remove(conn, &gone_ids).await?;
    keys::shred(conn, Domain::PASTE, &gone_ids).await?;
    crate::media::shred_pastes(conn, &gone_ids).await?;
    sqlx::query(CLEAR_REVIEW_TOKENS)
        .bind(&gone_ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let appeals_closed = close_appeals(conn, &gone_ids).await?;
    sqlx::query(DELETED_EVENTS)
        .bind(&gone_ids)
        .bind(reason.as_str())
        .bind(trace)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(Tombstoned {
        pastes: u64::try_from(tombstoned.len()).unwrap_or(u64::MAX),
        appeals_closed,
        public: tombstoned
            .into_iter()
            .filter(|(_, _, visibility)| visibility == Visibility::Public.as_str())
            .map(|(id, _, _)| id)
            .collect(),
    })
}

pub(crate) async fn recent_public(store: &Store, limit: u32) -> StoreResult<Vec<PasteMeta>> {
    let limit = db::limit(limit);
    let mut conn = store.acquire().await?;
    let rows: Vec<PasteRow> = sqlx::query_as(RECENT_PUBLIC)
        .bind(i64::try_from(limit).unwrap_or(1))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    rows::metas(&store.keys, rows).await
}

pub(crate) async fn pinned(store: &Store) -> StoreResult<Vec<PasteMeta>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<PasteRow> = sqlx::query_as(PINNED)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    rows::metas(&store.keys, rows).await
}

pub(crate) async fn paste_page(
    keys: &Keys,
    rows: Vec<PasteRow>,
    limit: usize,
) -> StoreResult<Page<PasteMeta>> {
    Ok(db::page(
        rows::metas(keys, rows).await?,
        limit,
        paste_keyset,
    ))
}

pub(crate) fn archive_sql(kind: Option<Kind>) -> &'static str {
    match kind {
        None => ARCHIVE,
        Some(Kind::Text) => ARCHIVE_TEXT,
        Some(Kind::Code) => ARCHIVE_CODE,
        Some(Kind::Mixed) => ARCHIVE_MIXED,
        Some(Kind::Data) => ARCHIVE_DATA,
        Some(Kind::Log) => ARCHIVE_LOG,
        Some(Kind::Diff) => ARCHIVE_DIFF,
        Some(Kind::Markdown) => ARCHIVE_MARKDOWN,
        Some(Kind::Art) => ARCHIVE_ART,
    }
}

pub(crate) async fn archive(
    store: &Store,
    kind: Option<Kind>,
    page: &PageRequest,
) -> StoreResult<Page<PasteMeta>> {
    let limit = db::limit(page.limit);
    let (at, id) = db::after_paste(page)?;
    let mut conn = store.acquire().await?;
    let rows: Vec<PasteRow> = sqlx::query_as(archive_sql(kind))
        .bind(at)
        .bind(id)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    paste_page(&store.keys, rows, limit).await
}

pub(crate) async fn user_pastes(
    store: &Store,
    owner: UserId,
    include_non_public: bool,
    page: &PageRequest,
) -> StoreResult<Page<PasteMeta>> {
    let limit = db::limit(page.limit);
    let (at, id) = db::after_paste(page)?;
    let sql = if include_non_public {
        USER_ALL
    } else {
        USER_PUBLIC
    };
    let mut conn = store.acquire().await?;
    let rows: Vec<PasteRow> = sqlx::query_as(sql)
        .bind(owner.0)
        .bind(at)
        .bind(id)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    paste_page(&store.keys, rows, limit).await
}

pub(crate) async fn account_summary(store: &Store, owner: UserId) -> StoreResult<AccountSummary> {
    let mut conn = store.acquire().await?;
    let (pastes, saved, collections): (i64, i64, i64) = sqlx::query_as(ACCOUNT_SUMMARY)
        .bind(owner.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(AccountSummary {
        pastes,
        saved,
        collections,
    })
}

pub(crate) async fn mod_pastes_with_ips(
    store: &Store,
    status: Option<PasteStatus>,
    page: &PageRequest,
) -> StoreResult<Page<(PasteMeta, bool)>> {
    let limit = db::limit(page.limit);
    let (at, id) = db::after_paste(page)?;
    let sql = match status {
        None => MOD_ANY,
        Some(PasteStatus::Active) => MOD_ACTIVE,
        Some(PasteStatus::Hidden) => MOD_HIDDEN,
        Some(PasteStatus::Removed) => MOD_REMOVED,
        Some(PasteStatus::Deleted) => MOD_DELETED,
    };
    let mut conn = store.acquire().await?;
    let mut rows: Vec<StaffRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(id)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    rows::unlock_all(&store.keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let items = rows
        .into_iter()
        .map(|row| Ok((row.paste.into_meta()?, row.has_creator_ip)))
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(items, limit, |(meta, _)| paste_keyset(meta)))
}

pub(crate) async fn list_forks(
    store: &Store,
    id: &PasteId,
    viewer: Option<UserId>,
    staff: bool,
    page: &PageRequest,
) -> StoreResult<Page<PasteMeta>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_paste(page)?;
    let mut conn = store.acquire().await?;
    let query = match (staff, viewer) {
        (true, _) => sqlx::query_as::<_, PasteRow>(FORKS_STAFF).bind(id.as_str()),
        (false, Some(user)) => sqlx::query_as::<_, PasteRow>(FORKS_SELF)
            .bind(id.as_str())
            .bind(user.0),
        (false, None) => sqlx::query_as::<_, PasteRow>(FORKS_PUBLIC).bind(id.as_str()),
    };
    let rows = query
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    paste_page(&store.keys, rows, limit).await
}

fn transition(action: PasteModAction, status: PasteStatus) -> Option<PasteStatus> {
    match (action, status) {
        (PasteModAction::Hide, PasteStatus::Active) => Some(PasteStatus::Hidden),
        (PasteModAction::Remove, PasteStatus::Active | PasteStatus::Hidden) => {
            Some(PasteStatus::Removed)
        }
        (PasteModAction::Restore, PasteStatus::Hidden | PasteStatus::Removed) => {
            Some(PasteStatus::Active)
        }
        (
            PasteModAction::Purge,
            PasteStatus::Active | PasteStatus::Hidden | PasteStatus::Removed,
        ) => Some(PasteStatus::Deleted),
        _ => None,
    }
}

fn mod_action_name(action: PasteModAction) -> &'static str {
    match action {
        PasteModAction::Hide => "paste.hide",
        PasteModAction::Remove => "paste.remove",
        PasteModAction::Restore => "paste.restore",
        PasteModAction::Purge => "paste.purge",
    }
}

pub(crate) async fn set_status(
    store: &Store,
    conn: &mut PgConnection,
    row: &PasteRow,
    id: &PasteId,
    to: PasteStatus,
) -> StoreResult<()> {
    sqlx::query("UPDATE pastes SET status = $2, status_changed_at = now() WHERE id = $1")
        .bind(id.as_str())
        .bind(to.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    outbox::push(
        conn,
        store.trace(),
        EventType::PasteUpdated,
        id.as_str(),
        &outbox::updated_payload(id.as_str(), "status", to, row.pinned),
    )
    .await
}

pub(crate) async fn moderate(
    store: &Store,
    id: &PasteId,
    action: PasteModAction,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<PasteMeta> {
    validate::staff(actor)?;
    if action == PasteModAction::Purge {
        validate::admin(actor)?;
    }
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, id).await?;
    let from = row.stored_status()?;
    let to = if row.live_gone() {
        None
    } else {
        transition(action, from)
    };
    let Some(to) = to else {
        return Err(StoreError::Conflict("invalid_transition"));
    };
    let appeals_closed = if to == PasteStatus::Deleted {
        let done = tombstone(
            &mut tx,
            store.trace(),
            &[id.as_str()],
            TombstoneReason::Purged,
            None,
        )
        .await?;
        done.announce(&mut tx).await?;
        done.appeals_closed
    } else {
        set_status(store, &mut tx, &row, id, to).await?;
        let closed = close_appeals(&mut tx, &[id.as_str()]).await?;
        channel::append_paste(&mut tx, id.as_str(), row.public(), FeedCause::Status).await?;
        closed
    };
    let meta = rows::meta(&store.keys, fetch_row(&mut tx, SELECT_BY_ID, id).await?).await?;
    crate::social::notifications::moderated_paste(
        &mut tx,
        id.as_str(),
        crate::social::NotifyEvent::after(to),
    )
    .await?;
    let mut details = json!({"from": from.as_str(), "to": to.as_str()});
    if appeals_closed > 0
        && let Value::Object(map) = &mut details
    {
        map.insert("appeals_closed".to_owned(), Value::from(appeals_closed));
    }
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: mod_action_name(action),
            target_type: "paste",
            target_id: id.as_str(),
            reason,
            details,
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(meta)
}

pub(crate) async fn pin(store: &Store, id: &PasteId, actor: &ModActor) -> StoreResult<()> {
    validate::staff(actor)?;
    let mut tx = store.begin().await?;
    db::xact_lock(&mut tx, PIN_LOCK, 0).await?;
    let row = fetch_row(&mut tx, SHARE_BY_ID, id).await?;
    if !row.listable() {
        return Err(StoreError::Conflict("not_pinnable"));
    }
    if row.pinned {
        return Ok(());
    }
    let pins: i64 = sqlx::query_scalar("SELECT count(*) FROM pins")
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if pins >= MAX_PINS {
        return Err(StoreError::LimitExceeded("pins"));
    }
    sqlx::query("INSERT INTO pins (paste_id, pinned_by) VALUES ($1, $2)")
        .bind(id.as_str())
        .bind(actor.id.0)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    outbox::push(
        &mut tx,
        store.trace(),
        EventType::PasteUpdated,
        id.as_str(),
        &outbox::updated_payload(id.as_str(), "pin", PasteStatus::Active, true),
    )
    .await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "paste.pin",
            target_type: "paste",
            target_id: id.as_str(),
            reason: "",
            details: json!({}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn unpin(store: &Store, id: &PasteId, actor: &ModActor) -> StoreResult<()> {
    validate::staff(actor)?;
    let mut tx = store.begin().await?;
    db::xact_lock(&mut tx, PIN_LOCK, 0).await?;
    let row = fetch_row(&mut tx, SHARE_BY_ID, id).await?;
    let status = row.stored_status()?;
    let removed = sqlx::query("DELETE FROM pins WHERE paste_id = $1")
        .bind(id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    if removed.rows_affected() == 0 {
        return Ok(());
    }
    outbox::push(
        &mut tx,
        store.trace(),
        EventType::PasteUpdated,
        id.as_str(),
        &outbox::updated_payload(id.as_str(), "pin", status, false),
    )
    .await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "paste.unpin",
            target_type: "paste",
            target_id: id.as_str(),
            reason: "",
            details: json!({}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_respect_char_boundaries() {
        assert_eq!(char_prefix("ééé", 2), "éé");
        assert_eq!(char_prefix("ab", 5), "ab");
    }

    #[test]
    fn transitions_follow_spec() {
        use PasteModAction::{Hide, Purge, Remove, Restore};
        use PasteStatus::{Active, Deleted, Hidden, Removed};
        assert_eq!(transition(Hide, Active), Some(Hidden));
        assert_eq!(transition(Hide, Hidden), None);
        assert_eq!(transition(Remove, Hidden), Some(Removed));
        assert_eq!(transition(Remove, Removed), None);
        assert_eq!(transition(Restore, Removed), Some(Active));
        assert_eq!(transition(Restore, Active), None);
        assert_eq!(transition(Purge, Removed), Some(Deleted));
        assert_eq!(transition(Purge, Deleted), None);
        assert_eq!(transition(Hide, Deleted), None);
    }

    #[test]
    fn fork_queries_bind_in_order() {
        assert!(FORKS_PUBLIC.ends_with("LIMIT $4"));
        assert!(FORKS_PUBLIC.contains("COALESCE($2::timestamptz"));
        assert!(FORKS_PUBLIC.contains("COALESCE($3::text"));
        assert!(FORKS_SELF.ends_with("LIMIT $5"));
        assert!(FORKS_SELF.contains("p.owner_id = $2"));
        assert!(FORKS_SELF.contains("COALESCE($3::timestamptz"));
        assert!(FORKS_SELF.contains("COALESCE($4::text"));
        assert!(FORKS_STAFF.ends_with("LIMIT $4"));
    }
}
