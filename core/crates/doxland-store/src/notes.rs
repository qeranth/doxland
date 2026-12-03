use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, Keys, open_text};
use crate::rows::uuid_keyset;
use crate::types::{
    CollectionId, ModActor, ModNote, NoteTarget, Page, PageRequest, PasteId, UserId, Username,
};
use crate::validate;

macro_rules! note_columns {
    () => {
        "n.id, n.target_type, n.target_id, n.author_id, n.author_name, n.body, n.created_at, \
         n.body_sealed, (SELECT nk.wrapped FROM object_keys nk WHERE nk.domain = 3 \
         AND nk.ref = n.id::text) AS key_wrapped"
    };
}

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO mod_notes AS n (id, target_type, target_id, author_id, author_name, body, \
     body_sealed) VALUES ($1, $2, $3, $4, $5, '', $6) RETURNING ",
    note_columns!()
);
pub(crate) const LEGACY: &str = "SELECT id, body, deleted_at IS NOT NULL FROM mod_notes \
     WHERE body_sealed IS NULL ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_LEGACY: &str = "UPDATE mod_notes SET body = '', body_sealed = $2 WHERE id = $1";
pub(crate) const NOTES_TABLE: &str = "core.mod_notes";
pub(crate) const LIST: &str = concat!(
    "SELECT ",
    note_columns!(),
    " FROM mod_notes n WHERE n.target_type = $1 AND n.target_id = $2 AND n.deleted_at IS NULL \
     AND (n.created_at, n.id) < (COALESCE($3::timestamptz, 'infinity'), \
     COALESCE($4::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY n.created_at DESC, n.id DESC LIMIT $5"
);
pub(crate) const DELETE: &str = "UPDATE mod_notes SET deleted_at = now(), deleted_by = $2 \
     WHERE id = $1 AND deleted_at IS NULL RETURNING target_type, target_id";
const PASTE_EXISTS: &str = "SELECT EXISTS (SELECT 1 FROM pastes WHERE id = $1)";
const COLLECTION_EXISTS: &str = "SELECT EXISTS (SELECT 1 FROM collections WHERE id = $1)";

#[derive(sqlx::FromRow)]
struct NoteRow {
    id: Uuid,
    target_type: String,
    target_id: String,
    author_id: Uuid,
    author_name: String,
    body: String,
    created_at: OffsetDateTime,
    body_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

fn binding(row: &str) -> Binding<'_> {
    Binding::new(NOTES_TABLE, "body", row, 0)
}

async fn seal_body(
    keys: &Keys,
    conn: &mut PgConnection,
    id: Uuid,
    body: &str,
) -> StoreResult<Option<Vec<u8>>> {
    let row = id.hyphenated().to_string();
    let dek = keys.object_key_or_create(conn, Domain::NOTE, &row).await?;
    keys::seal_text(&dek, SealPurpose::NOTE_BODY, &binding(&row), body)
}

async fn unlock(keys: &Keys, rows: &mut [NoteRow]) -> StoreResult<()> {
    let refs: Vec<String> = rows
        .iter()
        .map(|row| row.id.hyphenated().to_string())
        .collect();
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.dek.is_none()
            && row.body_sealed.is_some()
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::NOTE, refs[index].as_str(), wrapped));
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    let opened = keys.unwrap_many(&items).await?;
    for (index, key) in wanted.into_iter().zip(opened) {
        rows[index].dek = Some(key);
    }
    Ok(())
}

pub(crate) async fn seal_legacy(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(LEGACY)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, body, deleted) in rows {
        let done = seal_body(&store.keys, &mut tx, id, &body).await?;
        sqlx::query(SEAL_LEGACY)
            .bind(id)
            .bind(done)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        if deleted {
            keys::shred(
                &mut tx,
                Domain::NOTE,
                &[id.hyphenated().to_string().as_str()],
            )
            .await?;
        }
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}

fn target(kind: &str, id: &str) -> StoreResult<NoteTarget> {
    let corrupt = || db::corrupt_row("note target");
    Ok(match kind {
        "paste" => NoteTarget::Paste(PasteId::parse(id).map_err(|_| corrupt())?),
        "collection" => NoteTarget::Collection(CollectionId::parse(id).map_err(|_| corrupt())?),
        "user" => NoteTarget::User(UserId(db::strict_uuid(id).map_err(|_| corrupt())?)),
        _ => return Err(corrupt()),
    })
}

impl NoteRow {
    fn into_note(self) -> StoreResult<ModNote> {
        let body = if self.body_sealed.is_some() {
            let row = self.id.hyphenated().to_string();
            open_text(
                self.dek.as_ref(),
                SealPurpose::NOTE_BODY,
                &binding(&row),
                self.body_sealed.as_deref(),
            )?
        } else {
            self.body
        };
        Ok(ModNote {
            id: self.id,
            target: target(&self.target_type, &self.target_id)?,
            author_id: UserId(self.author_id),
            author_name: Username::parse(&self.author_name)
                .map_err(|_| db::corrupt_row("author name"))?,
            body,
            created_at: self.created_at,
        })
    }
}

pub(crate) async fn add(
    store: &Store,
    target: &NoteTarget,
    body: &str,
    actor: &ModActor,
) -> StoreResult<ModNote> {
    validate::staff(actor)?;
    let body = validate::note_body(body)?;
    let kind = target.type_str();
    let target_id = target.id_string();
    let mut tx = store.begin().await?;
    let exists = match target {
        NoteTarget::Paste(_) => Some(PASTE_EXISTS),
        NoteTarget::Collection(_) => Some(COLLECTION_EXISTS),
        NoteTarget::User(_) => None,
    };
    if let Some(sql) = exists {
        let found: bool = sqlx::query_scalar(sql)
            .bind(&target_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        if !found {
            return Err(StoreError::NotFound);
        }
    }
    let id = Uuid::now_v7();
    let sealed = seal_body(&store.keys, &mut tx, id, body).await?;
    let mut rows = [sqlx::query_as::<_, NoteRow>(INSERT)
        .bind(id)
        .bind(kind)
        .bind(&target_id)
        .bind(actor.id.0)
        .bind(actor.name.as_str())
        .bind(sealed)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?];
    unlock(&store.keys, &mut rows).await?;
    let [row] = rows;
    let note = row.into_note()?;
    let id = note.id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "note.add",
            target_type: "note",
            target_id: &id,
            reason: "",
            details: json!({"target_type": kind, "target_id": target_id}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(note)
}

pub(crate) async fn list(
    store: &Store,
    target: &NoteTarget,
    page: &PageRequest,
) -> StoreResult<Page<ModNote>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let mut conn = store.acquire().await?;
    let mut rows: Vec<NoteRow> = sqlx::query_as(LIST)
        .bind(target.type_str())
        .bind(target.id_string())
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    unlock(&store.keys, &mut rows).await?;
    let notes = rows
        .into_iter()
        .map(NoteRow::into_note)
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(notes, limit, |note| {
        uuid_keyset(note.created_at, note.id)
    }))
}

pub(crate) async fn delete(
    store: &Store,
    id: Uuid,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<()> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let deleted: Option<(String, String)> = sqlx::query_as(DELETE)
        .bind(id)
        .bind(actor.id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let (target_type, target_id) = deleted.ok_or(StoreError::NotFound)?;
    let note_id = id.hyphenated().to_string();
    keys::shred(&mut tx, Domain::NOTE, &[note_id.as_str()]).await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "note.delete",
            target_type: "note",
            target_id: &note_id,
            reason,
            details: json!({"target_type": target_type, "target_id": target_id}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}
