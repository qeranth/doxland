use std::sync::Arc;

use bytes::Bytes;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, Domain};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::audit::{self, Entry};
use crate::blob::{self, Encoded, Frame};
use crate::channel;
use crate::db::{self, BLOB_FILE_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, open_text};
use crate::outbox;
use crate::pastes::{
    self, ContentRow, LOCK_BY_ID, SELECT_BY_ID, char_prefix, decode_content, fetch_row, gone_row,
    insert_blob_intel, read_hash, reference_blob, release_blobs, row_key, seal_blob,
};
use crate::rows::{
    PasteRow, changes, e2e_object, effective_display, paste_binding, paste_columns, sealed_e2e,
};
use crate::search_index::{self, Indexed};
use crate::types::{
    BlobHash, Display, EventType, FeedCause, IntelChange, InvalidValue, ModActor, PasteEdit,
    PasteId, PasteMeta, PasteStatus, REVISIONS_MAX, RevisionChange, RevisionContent, RevisionMeta,
    RevisionRemover, SEARCH_TEXT_MAX_CHARS, SearchConfig, TierRule, UserId, Visibility,
};
use crate::validate;

pub(crate) const LOCK_EDIT: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", (p.search_tsv IS NOT NULL) AS has_tsv, b.storage AS blob_storage, b.data AS blob_data, \
     b.size_bytes AS blob_size, b.stored_bytes AS blob_stored FROM pastes p \
     LEFT JOIN blobs b ON b.hash = p.blob_hash WHERE p.id = $1 FOR UPDATE OF p"
);
pub(crate) const SUPERSEDE: &str = "INSERT INTO paste_revisions (paste_id, rev, blob_hash, title, \
     syntax, syntax_detected, display, visibility, expires_at, size_bytes, line_count, changes, \
     message, e2e, created_at, superseded_at, title_sealed, message_sealed, e2e_sealed, title_tag) \
     SELECT p.id, p.revision, p.blob_hash, '', p.syntax, p.syntax_detected, p.display, \
     p.visibility, p.expires_at, p.size_bytes, p.line_count, p.revision_changes, \
     '', NULL, COALESCE(p.updated_at, p.created_at), \
     greatest(now(), COALESCE(p.updated_at, p.created_at) + interval '1 microsecond'), \
     $3, $4, $5, $6 FROM pastes p WHERE p.id = $1 AND p.revision = $2 RETURNING superseded_at";
pub(crate) const APPLY_EDIT: &str = "UPDATE pastes p SET title = '', title_sealed = $23, \
     title_tag = $24, \
     blob_hash = $2, size_bytes = $3, line_count = $4, syntax = $5, syntax_detected = $6, \
     visibility = $7, expires_at = $8, revision = p.revision + 1, updated_at = $9, \
     revision_changes = $10, revision_message = '', message_sealed = $11, revision_e2e = NULL, \
     e2e_sealed = $12, display = $16, \
     search_tsv = CASE WHEN NOT $13 THEN NULL ELSE ''::tsvector END, \
     search_config = CASE WHEN NOT $13 THEN 'simple' WHEN $14 THEN p.search_config \
     ELSE $17::text END, \
     kind = CASE WHEN $18 THEN p.kind ELSE $19::text END, \
     lang = CASE WHEN $18 THEN p.lang ELSE $20::text END, \
     dir = CASE WHEN $18 THEN p.dir ELSE $21::text END, \
     intel_engine = CASE WHEN $18 THEN p.intel_engine ELSE $22::int4 END \
     WHERE p.id = $1 AND p.revision = $15";
pub(crate) const ADD_REFERENCE: &str = "UPDATE blobs SET refcount = refcount + 1, \
     zero_since = NULL WHERE hash = $1";
macro_rules! revision_columns {
    () => {
        concat!(
            "r.rev, r.blob_hash, r.title, r.syntax, r.syntax_detected, ",
            effective_display!("r"),
            ", r.visibility, r.expires_at, r.size_bytes, r.line_count, r.changes, r.message, \
             r.e2e, r.created_at, r.superseded_at, r.removed_at, r.removed_by, r.title_sealed, \
             r.message_sealed, r.e2e_sealed"
        )
    };
}
pub(crate) const REVISIONS: &str = concat!(
    "SELECT ",
    revision_columns!(),
    " FROM paste_revisions r WHERE r.paste_id = $1 ORDER BY r.rev DESC"
);
pub(crate) const REVISION: &str = concat!(
    "SELECT ",
    revision_columns!(),
    " FROM paste_revisions r WHERE r.paste_id = $1 AND r.rev = $2"
);
pub(crate) const REMOVE: &str = concat!(
    "UPDATE paste_revisions r SET blob_hash = NULL, title = '', message = '', e2e = NULL, \
     title_sealed = NULL, message_sealed = NULL, e2e_sealed = NULL, title_tag = NULL, \
     size_bytes = 0, line_count = 0, removed_at = now(), removed_by = $3 \
     WHERE r.paste_id = $1 AND r.rev = $2 AND r.removed_at IS NULL \
     RETURNING old.blob_hash AS released, ",
    revision_columns!()
);
pub(crate) const OF_BLOB: &str = "SELECT rev FROM paste_revisions WHERE paste_id = $1 \
     AND blob_hash = $2 UNION ALL SELECT revision FROM pastes WHERE id = $1 AND blob_hash = $2 \
     ORDER BY 1";
pub(crate) const ENVELOPE_CANDIDATES: &str = "SELECT rev, e2e, e2e_sealed FROM paste_revisions \
     WHERE paste_id = $1 AND removed_at IS NULL AND (e2e IS NOT NULL OR e2e_sealed IS NOT NULL) \
     ORDER BY rev DESC";
pub(crate) const FORK_SOURCE: &str =
    "SELECT visibility FROM pastes WHERE id = $1 AND status <> 'deleted'";

#[derive(sqlx::FromRow)]
struct EditRow {
    #[sqlx(flatten)]
    content: ContentRow,
    has_tsv: bool,
}

#[derive(sqlx::FromRow)]
pub(crate) struct RevisionRow {
    rev: i32,
    blob_hash: Option<[u8; 32]>,
    title: String,
    syntax: String,
    syntax_detected: bool,
    display: String,
    visibility: String,
    expires_at: Option<OffsetDateTime>,
    size_bytes: i32,
    line_count: i32,
    changes: Vec<String>,
    message: String,
    e2e: Option<Value>,
    created_at: OffsetDateTime,
    superseded_at: OffsetDateTime,
    removed_at: Option<OffsetDateTime>,
    removed_by: Option<String>,
    title_sealed: Option<Vec<u8>>,
    message_sealed: Option<Vec<u8>>,
    e2e_sealed: Option<Vec<u8>>,
}

pub(crate) const REVISIONS_TABLE: &str = "core.paste_revisions";

pub(crate) fn revision_binding<'a>(
    column: &'a str,
    row: &'a str,
    rev: i32,
) -> StoreResult<Binding<'a>> {
    Ok(Binding::new(
        REVISIONS_TABLE,
        column,
        row,
        u32::try_from(rev).map_err(|_| db::corrupt_row("revision"))?,
    ))
}

#[derive(sqlx::FromRow)]
struct RemovedRow {
    released: Option<[u8; 32]>,
    #[sqlx(flatten)]
    revision: RevisionRow,
}

impl RevisionRow {
    fn into_meta(
        self,
        paste_id: &PasteId,
        owner: Option<UserId>,
        dek: Option<&DataKey>,
    ) -> StoreResult<RevisionMeta> {
        let row_id = format!("{}/{}", paste_id.as_str(), self.rev);
        let title = if self.title_sealed.is_some() {
            open_text(
                dek,
                SealPurpose::TITLE,
                &revision_binding("title", &row_id, self.rev)?,
                self.title_sealed.as_deref(),
            )?
        } else {
            self.title
        };
        let message = if self.message_sealed.is_some() {
            open_text(
                dek,
                SealPurpose::REVISION_MESSAGE,
                &revision_binding("message", &row_id, self.rev)?,
                self.message_sealed.as_deref(),
            )?
        } else {
            self.message
        };
        let e2e = sealed_e2e(
            dek,
            &revision_binding("e2e", &row_id, self.rev)?,
            self.e2e_sealed.as_deref(),
            self.e2e,
        )?;
        let removed = match (self.removed_at, self.removed_by.as_deref(), owner) {
            (None, None, _) => None,
            (Some(at), Some("staff"), _) => Some((at, RevisionRemover::Staff)),
            (Some(at), Some("owner"), Some(owner)) => Some((at, RevisionRemover::Owner(owner))),
            _ => return Err(db::corrupt_row("revision removal")),
        };
        Ok(RevisionMeta {
            paste_id: paste_id.clone(),
            rev: self.rev,
            current: false,
            blob_hash: self.blob_hash.map(BlobHash),
            title,
            syntax: self.syntax,
            syntax_detected: self.syntax_detected,
            display: Display::parse(&self.display).map_err(|_| db::corrupt_row("display"))?,
            visibility: Visibility::parse(&self.visibility)
                .map_err(|_| db::corrupt_row("visibility"))?,
            expires_at: self.expires_at,
            size_bytes: self.size_bytes,
            line_count: self.line_count,
            changes: changes(&self.changes)?,
            message,
            e2e: e2e_object(e2e)?,
            created_at: self.created_at,
            superseded_at: Some(self.superseded_at),
            removed,
        })
    }
}

pub(crate) fn current_revision(meta: &PasteMeta) -> RevisionMeta {
    RevisionMeta {
        paste_id: meta.id.clone(),
        rev: meta.revision,
        current: true,
        blob_hash: meta.blob_hash,
        title: meta.title.clone(),
        syntax: meta.syntax.clone(),
        syntax_detected: meta.syntax_detected,
        display: meta.display,
        visibility: meta.visibility,
        expires_at: meta.expires_at,
        size_bytes: meta.size_bytes,
        line_count: meta.line_count,
        changes: meta.revision_changes.clone(),
        message: meta.revision_message.clone(),
        e2e: meta.revision_e2e.clone(),
        created_at: meta.current_time(),
        superseded_at: None,
        removed: None,
    }
}

struct Final {
    title: String,
    blob: BlobHash,
    size_bytes: i32,
    line_count: i32,
    syntax: (String, bool),
    display: Display,
    visibility: Visibility,
    expires_at: Option<OffsetDateTime>,
    changes: Vec<RevisionChange>,
    e2e: Option<Value>,
    searchable: bool,
    keep_tsv: bool,
}

fn changed(row: &PasteRow, next: &Final) -> StoreResult<Vec<RevisionChange>> {
    let visibility =
        Visibility::parse(&row.visibility).map_err(|_| db::corrupt_row("visibility"))?;
    let mut out = Vec::new();
    if next.title != row.opened_title()? {
        out.push(RevisionChange::Title);
    }
    if Some(next.blob.0) != row.blob_hash {
        out.push(RevisionChange::Content);
    }
    if next.syntax.0 != row.syntax || next.syntax.1 != row.syntax_detected {
        out.push(RevisionChange::Syntax);
    }
    if next.display != row.parsed_display()? {
        out.push(RevisionChange::Display);
    }
    if next.visibility != visibility {
        out.push(RevisionChange::Visibility);
    }
    if next.expires_at != row.expires_at {
        out.push(RevisionChange::Expiry);
    }
    Ok(out)
}

fn final_values(
    row: &PasteRow,
    has_tsv: bool,
    edit: &PasteEdit,
    encoded: Option<&Encoded>,
    lines: Option<i32>,
) -> StoreResult<Final> {
    let current = BlobHash(row.blob_hash.ok_or_else(|| db::corrupt_row("blob hash"))?);
    let visibility = match edit.visibility {
        Some(visibility) => visibility,
        None => Visibility::parse(&row.visibility).map_err(|_| db::corrupt_row("visibility"))?,
    };
    let fresh = encoded
        .zip(lines)
        .filter(|(encoded, _)| encoded.hash != current);
    let title = match &edit.title {
        Some(title) => title.clone(),
        None => row.opened_title()?,
    };
    let protected = row.encrypted;
    if row.purpose.is_none() {
        let public_next = visibility == Visibility::Public;
        if protected && public_next {
            return Err(StoreError::Field {
                field: "visibility",
                code: "e2e_not_public",
            });
        }
        if !protected && !public_next {
            return Err(StoreError::Field {
                field: "visibility",
                code: "narrowing_requires_new_paste",
            });
        }
    }
    let mut next = Final {
        title,
        blob: fresh.map_or(current, |(encoded, _)| encoded.hash),
        size_bytes: fresh.map_or(row.size_bytes, |(encoded, _)| encoded.size),
        line_count: fresh.map_or(row.line_count, |(_, lines)| lines),
        syntax: edit
            .syntax
            .clone()
            .unwrap_or_else(|| (row.syntax.clone(), row.syntax_detected)),
        display: match edit.display {
            Some(display) => display,
            None => row.parsed_display()?,
        },
        visibility,
        expires_at: edit.expires_at.unwrap_or(row.expires_at),
        changes: Vec::new(),
        e2e: if row.encrypted {
            edit.e2e.clone().map(Value::Object)
        } else {
            None
        },
        searchable: validate::derived_searchable(visibility, row.encrypted, false),
        keep_tsv: false,
    };
    validate::display(next.display, &next.syntax.0, next.syntax.1, row.encrypted)?;
    next.changes = changed(row, &next)?;
    if next.changes.is_empty() {
        return Err(StoreError::Conflict("no_change"));
    }
    next.keep_tsv = next.searchable
        && has_tsv
        && !next.changes.contains(&RevisionChange::Content)
        && !next.changes.contains(&RevisionChange::Title);
    Ok(next)
}

async fn search_text(
    store: &Store,
    locked: &mut EditRow,
    edit: &PasteEdit,
    next: &Final,
) -> StoreResult<String> {
    if !next.searchable || next.keep_tsv {
        return Ok(String::new());
    }
    if let Some(content) = &edit.content {
        return Ok(char_prefix(content, SEARCH_TEXT_MAX_CHARS).to_owned());
    }
    let (content, _) = decode_content(store, &mut locked.content).await?;
    Ok(char_prefix(&content, SEARCH_TEXT_MAX_CHARS).to_owned())
}

struct Sealed {
    title: Option<Vec<u8>>,
    title_tag: [u8; 32],
    message: Option<Vec<u8>>,
    e2e: Option<Vec<u8>>,
}

fn seal_current(
    dek: &DataKey,
    ids: &CoreIds,
    id: &str,
    revision: i32,
    title: &str,
    message: &str,
    e2e: Option<&Value>,
) -> StoreResult<Sealed> {
    let version = u32::try_from(revision).map_err(|_| db::corrupt_row("revision"))?;
    Ok(Sealed {
        title: keys::seal_text(
            dek,
            SealPurpose::TITLE,
            &paste_binding("title", id, version),
            title,
        )?,
        title_tag: ids.title(id, title),
        message: keys::seal_text(
            dek,
            SealPurpose::REVISION_MESSAGE,
            &paste_binding("revision_message", id, version),
            message,
        )?,
        e2e: match e2e {
            Some(object) => Some(keys::seal_bytes(
                dek,
                SealPurpose::E2E_META,
                &paste_binding("revision_e2e", id, version),
                object.to_string().as_bytes(),
            )?),
            None => None,
        },
    })
}

fn seal_superseded(dek: &DataKey, ids: &CoreIds, row: &PasteRow) -> StoreResult<Sealed> {
    let row_id = format!("{}/{}", row.id, row.revision);
    let title = row.opened_title()?;
    let message = row.opened_message()?;
    let e2e = row.opened_e2e()?;
    Ok(Sealed {
        title: keys::seal_text(
            dek,
            SealPurpose::TITLE,
            &revision_binding("title", &row_id, row.revision)?,
            &title,
        )?,
        title_tag: ids.title(&row.id, &title),
        message: keys::seal_text(
            dek,
            SealPurpose::REVISION_MESSAGE,
            &revision_binding("message", &row_id, row.revision)?,
            &message,
        )?,
        e2e: match e2e {
            Some(object) => Some(keys::seal_bytes(
                dek,
                SealPurpose::E2E_META,
                &revision_binding("e2e", &row_id, row.revision)?,
                object.to_string().as_bytes(),
            )?),
            None => None,
        },
    })
}

struct Applied {
    revision: i32,
    updated_at: OffsetDateTime,
    sealed: Sealed,
}

async fn apply(
    conn: &mut PgConnection,
    edit: &PasteEdit,
    next: &Final,
    applied: Applied,
) -> StoreResult<()> {
    let Applied {
        revision,
        updated_at,
        sealed,
    } = applied;
    let change_names: Vec<&str> = next.changes.iter().map(|change| change.as_str()).collect();
    let set = match &edit.intel {
        IntelChange::Set(row) => Some(row),
        IntelChange::Keep | IntelChange::Clear => None,
    };
    sqlx::query(APPLY_EDIT)
        .bind(edit.paste_id.as_str())
        .bind(next.blob.0)
        .bind(next.size_bytes)
        .bind(next.line_count)
        .bind(next.syntax.0.as_str())
        .bind(next.syntax.1)
        .bind(next.visibility.as_str())
        .bind(next.expires_at)
        .bind(updated_at)
        .bind(&change_names)
        .bind(sealed.message)
        .bind(sealed.e2e)
        .bind(next.searchable)
        .bind(next.keep_tsv)
        .bind(revision)
        .bind(next.display.as_str())
        .bind(edit.search_config.as_str())
        .bind(edit.intel == IntelChange::Keep)
        .bind(set.map(|row| row.kind.as_str()))
        .bind(set.map(|row| row.lang.as_str()))
        .bind(set.map(|row| row.dir.as_str()))
        .bind(set.map(|row| i32::from(row.engine)))
        .bind(sealed.title)
        .bind(sealed.title_tag.as_slice())
        .execute(&mut *conn)
        .await
        .map_err(pastes::e2e_violation)?;
    if next.visibility != Visibility::Public {
        sqlx::query("DELETE FROM pins WHERE paste_id = $1")
            .bind(edit.paste_id.as_str())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

fn revision_event(meta: &PasteMeta) -> Value {
    json!({
        "paste_id": meta.id.as_str(),
        "change": "revision",
        "revision": meta.revision,
        "blob_hash": meta.blob_hash.map(|hash| hash.to_hex()),
        "status": meta.status.as_str(),
        "visibility": meta.visibility.as_str(),
        "encrypted": meta.encrypted,
        "syntax": meta.syntax,
    })
}

async fn check_fork_rank(
    conn: &mut PgConnection,
    row: &PasteRow,
    visibility: Visibility,
) -> StoreResult<()> {
    let Some(source) = row.forked_from.as_deref() else {
        return Ok(());
    };
    let found: Option<String> = sqlx::query_scalar(FORK_SOURCE)
        .bind(source)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(source_visibility) = found else {
        return Ok(());
    };
    let source_rank = Visibility::parse(&source_visibility)
        .map_err(|_| db::corrupt_row("visibility"))?
        .rank();
    if visibility.rank() > source_rank {
        return Err(StoreError::Invalid(InvalidValue("visibility")));
    }
    Ok(())
}

async fn reference_existing(conn: &mut PgConnection, hash: &BlobHash) -> StoreResult<()> {
    db::xact_lock(conn, BLOB_FILE_LOCK, db::lock_key(&hash.0)).await?;
    let added = sqlx::query(ADD_REFERENCE)
        .bind(hash.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    if added.rows_affected() != 1 {
        return Err(blob::corrupt(hash));
    }
    let blocked: bool = sqlx::query_scalar(crate::blocklist::BLOB_BLOCKED)
        .bind(hash.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if blocked {
        return Err(StoreError::BlockedContent);
    }
    Ok(())
}

fn check_edit(edit: &PasteEdit) -> StoreResult<&str> {
    if !(1..REVISIONS_MAX).contains(&edit.base_revision) {
        return Err(StoreError::Invalid(InvalidValue("base_revision")));
    }
    if let Some(title) = &edit.title {
        validate::title(title)?;
    }
    if let Some(content) = &edit.content
        && !(content.is_empty() && edit.photos.as_ref().is_some_and(validate::photographed))
    {
        validate::content(content)?;
    }
    if let Some((syntax, _)) = &edit.syntax
        && !validate::syntax(syntax)
    {
        return Err(StoreError::Invalid(InvalidValue("syntax")));
    }
    if let Some(e2e) = &edit.e2e {
        validate::e2e_object(e2e)?;
    }
    match &edit.intel {
        IntelChange::Set(row) => validate::intel(row)?,
        IntelChange::Clear if edit.search_config != SearchConfig::Simple => {
            return Err(StoreError::Invalid(InvalidValue("search_config")));
        }
        IntelChange::Clear | IntelChange::Keep => {}
    }
    Ok(validate::revision_message(&edit.message)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Paste,
    Bio,
}

fn check_editable(row: &PasteRow, edit: &PasteEdit, target: Target) -> StoreResult<()> {
    if row.gone_or_deleted() {
        return Err(gone_row(row));
    }
    if row.owner_id != Some(edit.owner.0) {
        return Err(StoreError::NotFound);
    }
    if row.stored_status()? != PasteStatus::Active
        || row.ephemeral()
        || row.is_bio() != (target == Target::Bio)
    {
        return Err(StoreError::Conflict("not_editable"));
    }
    if row.revision >= REVISIONS_MAX {
        return Err(StoreError::LimitExceeded("revisions"));
    }
    if row.revision != edit.base_revision {
        return Err(StoreError::Conflict("revision_conflict"));
    }
    if row.encrypted {
        let plain_syntax = edit
            .syntax
            .as_ref()
            .is_none_or(|(syntax, detected)| syntax == "text" && !detected);
        if edit.content.is_none() {
            return Err(StoreError::Invalid(InvalidValue("content")));
        }
        if !plain_syntax {
            return Err(StoreError::Invalid(InvalidValue("syntax")));
        }
        if edit.display.is_some_and(|display| display != Display::Auto) {
            return Err(StoreError::Invalid(InvalidValue("display")));
        }
        if matches!(edit.intel, IntelChange::Set(_)) {
            return Err(StoreError::Invalid(InvalidValue("intel")));
        }
    } else if edit.e2e.is_some() {
        return Err(StoreError::Invalid(InvalidValue("e2e")));
    }
    Ok(())
}

pub(crate) struct Staged<'a> {
    message: &'a str,
    frame: Option<Frame>,
    lines: Option<i32>,
}

pub(crate) async fn stage(edit: &PasteEdit) -> StoreResult<Staged<'_>> {
    let message = check_edit(edit)?;
    let frame = match &edit.content {
        Some(content) => {
            let content = content.clone();
            Some(blob::blocking_store(move || blob::compress(content.as_bytes())).await?)
        }
        None => None,
    };
    let lines = edit
        .content
        .as_deref()
        .map(validate::line_count)
        .transpose()?;
    Ok(Staged {
        message,
        frame,
        lines,
    })
}

async fn check_tier(
    conn: &mut PgConnection,
    row: &PasteRow,
    edit: &PasteEdit,
    now: OffsetDateTime,
) -> StoreResult<()> {
    let tier = channel::rank_for_update(conn, edit.owner).await?.tier();
    let caps = tier.caps();
    let refuse = |rule| Err(StoreError::TierLimit { rule, tier });
    if row.revision >= caps.revisions {
        return refuse(TierRule::Revisions);
    }
    let limit = caps
        .content_bytes
        .max(usize::try_from(row.size_bytes).unwrap_or(0));
    if edit
        .content
        .as_ref()
        .is_some_and(|content| content.len() > limit)
    {
        return refuse(TierRule::Content);
    }
    if let Some(expires_at) = edit.expires_at
        && expires_at != row.expires_at
        && !caps.allows_expiry(expires_at, now)
    {
        return refuse(TierRule::Expiry);
    }
    Ok(())
}

pub(crate) async fn edit(store: &Store, edit: &PasteEdit) -> StoreResult<PasteMeta> {
    let staged = stage(edit).await?;
    let mut tx = store.begin().await?;
    let mut meta = edit_on(store, &mut tx, edit, staged, Target::Paste).await?;
    if let Some(photos) = &edit.photos {
        crate::pastes::bind_photos(store, &mut tx, &mut meta, Some(edit.owner), photos).await?;
    }
    if let Some((epoch, entry, expected)) = &edit.crew_entry {
        crate::crews::refresh_entry(
            &mut tx,
            &store.keys,
            &meta.id,
            edit.owner,
            *epoch,
            entry,
            *expected,
        )
        .await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(meta)
}

async fn supersede(
    tx: &mut PgConnection,
    dek: &DataKey,
    ids: &CoreIds,
    row: &PasteRow,
) -> StoreResult<OffsetDateTime> {
    let superseded = seal_superseded(dek, ids, row)?;
    sqlx::query_scalar(SUPERSEDE)
        .bind(row.id.as_str())
        .bind(row.revision)
        .bind(superseded.title)
        .bind(superseded.message)
        .bind(superseded.e2e)
        .bind(superseded.title_tag.as_slice())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)
}

async fn reference_next(
    store: &Store,
    tx: &mut PgConnection,
    encoded: Option<&Encoded>,
    next: &Final,
) -> StoreResult<()> {
    match encoded {
        Some(encoded)
            if encoded.hash == next.blob && next.changes.contains(&RevisionChange::Content) =>
        {
            reference_blob(store, tx, encoded).await
        }
        _ => reference_existing(tx, &next.blob).await,
    }
}

async fn edit_key(
    store: &Store,
    tx: &mut PgConnection,
    row: &PasteRow,
    edit: &PasteEdit,
) -> StoreResult<DataKey> {
    match row_key(&store.keys, row).await? {
        Some(dek) => Ok(dek),
        None => {
            store
                .keys
                .object_key_or_create(tx, Domain::PASTE, edit.paste_id.as_str())
                .await
        }
    }
}

async fn reindex(
    store: &Store,
    tx: &mut PgConnection,
    edit: &PasteEdit,
    next: &Final,
    (search, created_at): (&str, OffsetDateTime),
) -> StoreResult<()> {
    if !next.searchable {
        return search_index::remove(tx, &[edit.paste_id.as_str()]).await;
    }
    if next.keep_tsv {
        return Ok(());
    }
    search_index::write(
        store,
        tx,
        &Indexed {
            paste_id: edit.paste_id.as_str(),
            config: edit.search_config,
            title: &next.title,
            content: search,
            created_at,
        },
    )
    .await
}

pub(crate) async fn edit_on(
    store: &Store,
    tx: &mut PgConnection,
    edit: &PasteEdit,
    staged: Staged<'_>,
    target: Target,
) -> StoreResult<PasteMeta> {
    let Staged {
        message,
        frame,
        lines,
    } = staged;
    let now = OffsetDateTime::now_utc();
    let mut locked: EditRow = sqlx::query_as(LOCK_EDIT)
        .bind(edit.paste_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    check_editable(&locked.content.paste, edit, target)?;
    let dek = edit_key(store, tx, &locked.content.paste, edit).await?;
    locked.content.paste.dek = Some(dek.clone());
    let encoded = match (&frame, &edit.content) {
        (Some(frame), Some(content)) => {
            Some(seal_blob(store, &dek, edit.paste_id.as_str(), content, frame).await?)
        }
        _ => None,
    };
    if let Some(Some(expires_at)) = edit.expires_at {
        validate::expiry(expires_at, now, locked.content.paste.created_at)?;
    }
    if target == Target::Paste {
        check_tier(tx, &locked.content.paste, edit, now).await?;
    }
    let next = final_values(
        &locked.content.paste,
        locked.has_tsv,
        edit,
        encoded.as_ref(),
        lines,
    )?;
    check_fork_rank(tx, &locked.content.paste, next.visibility).await?;
    let search = search_text(store, &mut locked, edit, &next).await?;
    let revision = locked.content.paste.revision;
    let was_public = locked.content.paste.public();
    let ids = store.keys.core_ids().await?;
    let updated_at = supersede(tx, &dek, &ids, &locked.content.paste).await?;
    reference_next(store, tx, encoded.as_ref(), &next).await?;
    if let IntelChange::Set(row) = &edit.intel {
        insert_blob_intel(tx, &next.blob, row).await?;
    }
    let sealed = seal_current(
        &dek,
        &ids,
        edit.paste_id.as_str(),
        revision + 1,
        &next.title,
        message,
        next.e2e.as_ref(),
    )?;
    apply(
        tx,
        edit,
        &next,
        Applied {
            revision,
            updated_at,
            sealed,
        },
    )
    .await?;
    reindex(
        store,
        tx,
        edit,
        &next,
        (&search, locked.content.paste.created_at),
    )
    .await?;
    let mut row = fetch_row(tx, SELECT_BY_ID, &edit.paste_id).await?;
    row.dek = Some(dek);
    let meta = row.into_meta()?;
    outbox::push(
        tx,
        store.trace(),
        EventType::PasteUpdated,
        meta.id.as_str(),
        &revision_event(&meta),
    )
    .await?;
    channel::append_paste(
        tx,
        meta.id.as_str(),
        was_public || meta.visibility == Visibility::Public,
        FeedCause::Edited,
    )
    .await?;
    Ok(meta)
}

pub(crate) async fn list(
    store: &Store,
    id: &PasteId,
) -> StoreResult<(PasteMeta, Vec<RevisionMeta>)> {
    let mut conn = store.acquire().await?;
    let mut row = fetch_row(&mut conn, SELECT_BY_ID, id).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    let rows: Vec<RevisionRow> = sqlx::query_as(REVISIONS)
        .bind(id.as_str())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let dek = row_key(&store.keys, &row).await?;
    row.dek.clone_from(&dek);
    let meta = row.into_meta()?;
    let mut items = Vec::with_capacity(rows.len() + 1);
    items.push(current_revision(&meta));
    for revision in rows {
        items.push(revision.into_meta(id, meta.owner_id, dek.as_ref())?);
    }
    Ok((meta, items))
}

pub(crate) async fn read(store: &Store, id: &PasteId, rev: i32) -> StoreResult<RevisionContent> {
    if validate::revision_number(rev).is_err() {
        return Err(StoreError::NotFound);
    }
    let mut conn = store.acquire().await?;
    let mut row: ContentRow = sqlx::query_as(pastes::CONTENT_BY_ID)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    if row.paste.gone_or_deleted() {
        return Err(gone_row(&row.paste));
    }
    if rev > row.paste.revision {
        return Err(StoreError::NotFound);
    }
    if rev == row.paste.revision {
        drop(conn);
        let (content, frame) = decode_content(store, &mut row).await?;
        let paste = row.paste.into_meta()?;
        return Ok(RevisionContent {
            revision: current_revision(&paste),
            paste,
            content: Arc::from(content),
            frame: Bytes::from(frame),
        });
    }
    let found: RevisionRow = sqlx::query_as(REVISION)
        .bind(id.as_str())
        .bind(rev)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    let dek = row_key(&store.keys, &row.paste).await?;
    row.paste.dek.clone_from(&dek);
    let paste = row.paste.into_meta()?;
    let revision = found.into_meta(id, paste.owner_id, dek.as_ref())?;
    if revision.removed.is_some() {
        return Err(StoreError::RevisionRemoved);
    }
    let hash = revision
        .blob_hash
        .ok_or_else(|| db::corrupt_row("blob hash"))?;
    let (content, frame) = read_hash(store, &mut conn, id, &hash).await?;
    Ok(RevisionContent {
        paste,
        revision,
        content: Arc::from(content),
        frame: Bytes::from(frame),
    })
}

fn remover<'a>(
    by: RevisionRemover,
    actor: Option<&ModActor>,
    reason: &'a str,
) -> StoreResult<Option<&'a str>> {
    match (by, actor) {
        (RevisionRemover::Staff, Some(actor)) => {
            validate::staff(actor)?;
            Ok(Some(validate::reason(reason)?))
        }
        (RevisionRemover::Owner(_), None) => Ok(None),
        _ => Err(StoreError::Invalid(InvalidValue("actor"))),
    }
}

pub(crate) async fn remove(
    store: &Store,
    id: &PasteId,
    rev: i32,
    by: RevisionRemover,
    actor: Option<&ModActor>,
    reason: &str,
) -> StoreResult<RevisionMeta> {
    let reason = remover(by, actor, reason)?;
    if validate::revision_number(rev).is_err() {
        return Err(StoreError::NotFound);
    }
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, id).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    if let RevisionRemover::Owner(user) = by {
        let status = row.stored_status()?;
        if row.owner_id != Some(user.0)
            || !matches!(status, PasteStatus::Active | PasteStatus::Hidden)
        {
            return Err(StoreError::NotFound);
        }
    }
    if rev == row.revision {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    if rev > row.revision {
        return Err(StoreError::NotFound);
    }
    let removed: Option<RemovedRow> = sqlx::query_as(REMOVE)
        .bind(id.as_str())
        .bind(rev)
        .bind(by.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let Some(removed) = removed else {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM paste_revisions WHERE paste_id = $1 AND rev = $2)",
        )
        .bind(id.as_str())
        .bind(rev)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
        return Err(if exists {
            StoreError::Conflict("invalid_transition")
        } else {
            StoreError::NotFound
        });
    };
    release_blobs(&mut tx, removed.released, None).await?;
    let meta = removed
        .revision
        .into_meta(id, row.owner_id.map(UserId), None)?;
    outbox::push(
        &mut tx,
        store.trace(),
        EventType::PasteUpdated,
        id.as_str(),
        &json!({"paste_id": id.as_str(), "change": "revision_removed", "revision": rev}),
    )
    .await?;
    if let (Some(actor), Some(reason)) = (actor, reason) {
        audit::append(
            &store.keys,
            &mut tx,
            actor,
            Entry {
                action: "revision.remove",
                target_type: "paste",
                target_id: id.as_str(),
                reason,
                details: json!({"revision": rev}),
            },
        )
        .await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(meta)
}

pub(crate) async fn of_blob(store: &Store, id: &PasteId, hash: &BlobHash) -> StoreResult<Vec<i32>> {
    let mut conn = store.acquire().await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pastes WHERE id = $1)")
        .bind(id.as_str())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if !exists {
        return Err(StoreError::NotFound);
    }
    sqlx::query_scalar(OF_BLOB)
        .bind(id.as_str())
        .bind(hash.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn by_envelope_id(
    store: &Store,
    id: &PasteId,
    envelope_id: &str,
) -> StoreResult<Option<i32>> {
    validate::envelope_id(envelope_id)?;
    let mut conn = store.acquire().await?;
    let mut row = fetch_row(&mut conn, SELECT_BY_ID, id).await?;
    let candidates: Vec<(i32, Option<Value>, Option<Vec<u8>>)> =
        sqlx::query_as(ENVELOPE_CANDIDATES)
            .bind(id.as_str())
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
    drop(conn);
    let dek = row_key(&store.keys, &row).await?;
    row.dek.clone_from(&dek);
    let names = |object: Option<Value>| {
        object.is_some_and(|value| value.get("id").and_then(Value::as_str) == Some(envelope_id))
    };
    if names(row.opened_e2e()?) {
        return Ok(Some(row.revision));
    }
    for (rev, plain, sealed) in candidates {
        let row_id = format!("{}/{rev}", id.as_str());
        let object = sealed_e2e(
            dek.as_ref(),
            &revision_binding("e2e", &row_id, rev)?,
            sealed.as_deref(),
            plain,
        )?;
        if names(object) {
            return Ok(Some(rev));
        }
    }
    Ok(None)
}
