use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::db::{self, API_KEY_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::rows::{ApiKeyRow, api_key_columns, opened_api_keys, seal_api_key_name};
use crate::types::{ApiKey, InvalidValue, MAX_ACTIVE_API_KEYS, NewApiKey, TokenHash, UserId};
use crate::validate;

const TOUCH_SKEW: time::Duration = time::Duration::minutes(1);

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO api_keys AS k (id, owner_id, owner_name, name, name_sealed, prefix, key_hash) \
     VALUES ($1, $2, $3, '', $4, $5, $6) RETURNING ",
    api_key_columns!()
);
pub(crate) const LIST: &str = concat!(
    "SELECT ",
    api_key_columns!(),
    " FROM api_keys k WHERE k.owner_id = $1 AND k.revoked_at IS NULL \
     ORDER BY k.created_at DESC, k.id DESC"
);
pub(crate) const FIND: &str = concat!(
    "SELECT ",
    api_key_columns!(),
    " FROM api_keys k WHERE k.key_hash = $1 AND k.revoked_at IS NULL"
);

pub(crate) async fn create(store: &Store, key: &NewApiKey) -> StoreResult<ApiKey> {
    let name = validate::api_key_name(&key.name)?;
    validate::api_key_prefix(&key.prefix)?;
    let mut tx = store.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
        .bind(API_KEY_LOCK)
        .bind(key.owner.id.0)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM api_keys WHERE owner_id = $1 AND revoked_at IS NULL",
    )
    .bind(key.owner.id.0)
    .fetch_one(&mut *tx)
    .await
    .map_err(db::db)?;
    if active >= MAX_ACTIVE_API_KEYS {
        return Err(StoreError::LimitExceeded("api_keys"));
    }
    let id = Uuid::now_v7();
    let sealed = seal_api_key_name(&store.keys, &mut tx, key.owner.id.0, id, name).await?;
    let inserted = sqlx::query_as::<_, ApiKeyRow>(INSERT)
        .bind(id)
        .bind(key.owner.id.0)
        .bind(key.owner.name.as_str())
        .bind(sealed)
        .bind(key.prefix.as_str())
        .bind(key.key_hash.0)
        .fetch_one(&mut *tx)
        .await;
    let created = match inserted {
        Ok(row) => opened_api_keys(&store.keys, vec![row])
            .await?
            .pop()
            .ok_or_else(|| db::corrupt_row("api key"))?,
        Err(error) if db::unique_violation(&error, &["api_keys_key_hash_key"]) => {
            return Err(StoreError::Conflict("api_key"));
        }
        Err(error) => return Err(db::db(error)),
    };
    tx.commit().await.map_err(db::db)?;
    Ok(created)
}

pub(crate) async fn list(store: &Store, owner: UserId) -> StoreResult<Vec<ApiKey>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<ApiKeyRow> = sqlx::query_as(LIST)
        .bind(owner.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    opened_api_keys(&store.keys, rows).await
}

pub(crate) async fn find(store: &Store, hash: &TokenHash) -> StoreResult<Option<ApiKey>> {
    let mut conn = store.acquire().await?;
    let row: Option<ApiKeyRow> = sqlx::query_as(FIND)
        .bind(hash.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match row {
        Some(row) => Ok(opened_api_keys(&store.keys, vec![row]).await?.pop()),
        None => Ok(None),
    }
}

pub(crate) async fn touch(store: &Store, id: Uuid, at: OffsetDateTime) -> StoreResult<()> {
    if at > OffsetDateTime::now_utc().saturating_add(TOUCH_SKEW) {
        return Err(StoreError::Invalid(InvalidValue("last used at")));
    }
    let mut conn = store.acquire().await?;
    sqlx::query(
        "UPDATE api_keys SET last_used_at = $2 WHERE id = $1 AND revoked_at IS NULL \
         AND (last_used_at IS NULL OR last_used_at < $2)",
    )
    .bind(id)
    .bind(at)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn revoke(store: &Store, owner: UserId, id: Uuid) -> StoreResult<()> {
    let mut conn = store.acquire().await?;
    let revoked = sqlx::query(
        "UPDATE api_keys SET revoked_at = now() WHERE id = $1 AND owner_id = $2 AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(owner.0)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    if revoked.rows_affected() == 0 {
        Err(StoreError::NotFound)
    } else {
        Ok(())
    }
}

pub(crate) async fn revoke_all(store: &Store, owner: UserId) -> StoreResult<u64> {
    let mut conn = store.acquire().await?;
    revoke_all_on(&mut conn, owner).await
}

pub(crate) async fn revoke_all_on(
    conn: &mut sqlx::PgConnection,
    owner: UserId,
) -> StoreResult<u64> {
    let revoked = sqlx::query(
        "UPDATE api_keys SET revoked_at = now() WHERE owner_id = $1 AND revoked_at IS NULL",
    )
    .bind(owner.0)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(revoked.rows_affected())
}

const LEGACY: &str = "SELECT id, owner_id, name FROM api_keys WHERE name_sealed IS NULL \
     ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_LEGACY: &str = "UPDATE api_keys SET name = '', name_sealed = $2 WHERE id = $1";

pub(crate) async fn seal_legacy(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(LEGACY)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, owner, name) in rows {
        let done = seal_api_key_name(&store.keys, &mut tx, owner, id, &name).await?;
        sqlx::query(SEAL_LEGACY)
            .bind(id)
            .bind(done)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}
