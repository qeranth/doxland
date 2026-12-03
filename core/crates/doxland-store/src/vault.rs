use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use sqlx::PgConnection;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys;
use crate::pastes::{LOCK_BY_ID, fetch_row, gone_row};
use crate::types::{InvalidValue, PasteId, PasteStatus, UserId, VAULT_ENTRY_LEN, VaultEntry};

pub(crate) const VAULT_TABLE: &str = "core.vault_entries";
pub(crate) const ENTRY_MAGIC: &[u8; 4] = b"AKE1";
const LOCK_ENTRY: &str = "SELECT version FROM vault_entries WHERE user_id = $1 AND paste_id = $2 \
     FOR UPDATE";
const UPSERT_ENTRY: &str = "INSERT INTO vault_entries (user_id, paste_id, version, entry_sealed) \
     VALUES ($1, $2, $3, $4) ON CONFLICT (user_id, paste_id) DO UPDATE \
     SET version = excluded.version, entry_sealed = excluded.entry_sealed, updated_at = now() \
     WHERE vault_entries.version = excluded.version - 1";
const SELECT_ENTRIES: &str = "SELECT v.paste_id, v.version, v.entry_sealed, \
     (SELECT k.wrapped FROM object_keys k WHERE k.domain = 1 AND k.ref = v.paste_id) \
     FROM vault_entries v WHERE v.user_id = $1 AND v.paste_id = ANY($2)";

type EntryRow = (String, i32, Vec<u8>, Option<Vec<u8>>);

pub(crate) fn check_entry(entry: &[u8]) -> StoreResult<()> {
    if entry.len() != VAULT_ENTRY_LEN || &entry[..4] != ENTRY_MAGIC || entry[4] != 1 {
        return Err(StoreError::Field {
            field: "vault_entry",
            code: "invalid",
        });
    }
    Ok(())
}

fn row_id(user: UserId, paste: &str) -> String {
    format!("{}/{paste}", user.0.hyphenated())
}

fn binding(row: &str, version: i32) -> StoreResult<Binding<'_>> {
    Ok(Binding::new(
        VAULT_TABLE,
        "entry",
        row,
        u32::try_from(version).map_err(|_| InvalidValue("version"))?,
    ))
}

pub(crate) async fn write(
    store: &Store,
    conn: &mut PgConnection,
    user: UserId,
    paste: &PasteId,
    entry: &[u8],
    version: i32,
) -> StoreResult<()> {
    check_entry(entry)?;
    if version < 1 {
        return Err(StoreError::Invalid(InvalidValue("version")));
    }
    let dek = store
        .keys
        .object_key(conn, Domain::PASTE, paste.as_str())
        .await?
        .ok_or_else(|| db::corrupt_row("object key"))?;
    let row = row_id(user, paste.as_str());
    let sealed = keys::seal_bytes(
        &dek,
        SealPurpose::VAULT_ENTRY,
        &binding(&row, version)?,
        entry,
    )?;
    let written = sqlx::query(UPSERT_ENTRY)
        .bind(user.0)
        .bind(paste.as_str())
        .bind(version)
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    if written.rows_affected() != 1 {
        return Err(StoreError::Conflict("version_conflict"));
    }
    Ok(())
}

pub(crate) async fn put(
    store: &Store,
    user: UserId,
    paste: &PasteId,
    entry: &[u8],
    version: i32,
) -> StoreResult<i32> {
    check_entry(entry)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, paste).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    if row.owner_id != Some(user.0) {
        return Err(StoreError::NotFound);
    }
    if !row.encrypted
        || row.is_bio()
        || row.stored_status()? != PasteStatus::Active
        || row.e2e_root.is_none()
    {
        return Err(StoreError::Conflict("not_protected"));
    }
    let current: Option<i32> = sqlx::query_scalar(LOCK_ENTRY)
        .bind(user.0)
        .bind(paste.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if version != current.map_or(1, |found| found + 1) {
        return Err(StoreError::Conflict("version_conflict"));
    }
    write(store, &mut tx, user, paste, entry, version).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(version)
}

pub(crate) async fn of_pastes(
    store: &Store,
    user: UserId,
    pastes: &[PasteId],
) -> StoreResult<Vec<(PasteId, VaultEntry)>> {
    if pastes.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = pastes.iter().map(PasteId::as_str).collect();
    let mut conn = store.acquire().await?;
    let rows: Vec<EntryRow> = sqlx::query_as(SELECT_ENTRIES)
        .bind(user.0)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let wrapped: Vec<(Domain, &str, &[u8])> = rows
        .iter()
        .map(|(paste, _, _, key)| {
            key.as_deref()
                .map(|key| (Domain::PASTE, paste.as_str(), key))
                .ok_or_else(|| db::corrupt_row("object key"))
        })
        .collect::<StoreResult<_>>()?;
    let deks = store.keys.unwrap_many(&wrapped).await?;
    let mut out = Vec::with_capacity(rows.len());
    for ((paste, version, sealed, _), dek) in rows.iter().zip(deks) {
        let row = row_id(user, paste);
        let entry = keys::open_bytes(
            &dek,
            SealPurpose::VAULT_ENTRY,
            &binding(&row, *version)?,
            sealed,
        )?;
        check_entry(&entry).map_err(|_| db::corrupt_row("vault entry"))?;
        out.push((
            PasteId::parse(paste).map_err(|_| db::corrupt_row("paste id"))?,
            VaultEntry {
                version: *version,
                entry,
            },
        ));
    }
    Ok(out)
}

pub(crate) async fn forget_user(conn: &mut PgConnection, user: UserId) -> StoreResult<u64> {
    let done = sqlx::query("DELETE FROM vault_entries WHERE user_id = $1")
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(done.rows_affected())
}
