use std::fmt;

use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::Store;
use crate::db::{self, IDEMPOTENCY_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::keys;
use crate::pastes;
use crate::types::{
    BlobHash, HashKind, IdempotencyRecord, IntelRow, InvalidValue, NewIdempotency, NewPaste,
    PasteId, PasteMeta, UserId,
};
use crate::validate;

pub(crate) const RESPONSE_MAX_BYTES: usize = 65_536;
pub(crate) const RESPONSE_MAX_DEPTH: usize = 16;
const FORBIDDEN_MEMBER: &str = "delete_token";

pub(crate) const LOCK: &str =
    "SELECT pg_try_advisory_xact_lock($1, hashtext($2 || $3::bytea::text))";
pub(crate) const EXISTING: &str = "WITH expired AS (DELETE FROM idempotency_keys \
     WHERE scope = $1 AND key_hash = $2 AND expires_at <= now()) \
     SELECT fingerprint, paste_id, response, response_sealed, token_box_sealed, created_at \
     FROM idempotency_keys \
     WHERE scope = $1 AND key_hash = $2 AND expires_at > now()";
pub(crate) const INSERT: &str = "INSERT INTO idempotency_keys \
     (scope, key_hash, fingerprint, paste_id, response, response_sealed, token_box_sealed, created_at, \
     expires_at) VALUES ($1, $2, $3, $4, '{}', $5, $6, now(), now() + interval '24 hours')";
const FORGET: &str = "DELETE FROM idempotency_keys WHERE scope = $1 AND key_hash = $2";

#[derive(sqlx::FromRow)]
struct RecordRow {
    fingerprint: [u8; 32],
    paste_id: String,
    response: Value,
    response_sealed: Option<Vec<u8>>,
    token_box_sealed: Option<Vec<u8>>,
    created_at: OffsetDateTime,
}

const IDEMPOTENCY_TABLE: &str = "core.idempotency_keys";

struct Created {
    paste_id: PasteId,
    has_delete_token: bool,
}

pub struct IdempotentTx {
    store: Store,
    tx: Transaction<'static, Postgres>,
    scope: String,
    key_hash: [u8; 32],
    created: Option<Created>,
}

impl fmt::Debug for IdempotentTx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdempotentTx")
            .field(
                "scope",
                &self.scope.split_once(':').map_or("", |(kind, _)| kind),
            )
            .field("created", &self.created.as_ref().map(|c| &c.paste_id))
            .finish_non_exhaustive()
    }
}

fn depth_ok(value: &Value, depth: usize) -> bool {
    if depth > RESPONSE_MAX_DEPTH {
        return false;
    }
    match value {
        Value::Array(items) => items.iter().all(|item| depth_ok(item, depth + 1)),
        Value::Object(map) => map
            .iter()
            .all(|(key, item)| key != FORBIDDEN_MEMBER && depth_ok(item, depth + 1)),
        _ => true,
    }
}

pub(crate) fn response_ok(response: &Value) -> bool {
    response.is_object()
        && depth_ok(response, 0)
        && serde_json::to_vec(response).is_ok_and(|bytes| bytes.len() <= RESPONSE_MAX_BYTES)
}

pub(crate) async fn begin(
    store: &Store,
    scope: &str,
    key_hash: &[u8; 32],
) -> StoreResult<IdempotentTx> {
    validate::idempotency_scope(scope)?;
    let mut tx = store.begin().await?;
    let locked: bool = sqlx::query_scalar(LOCK)
        .bind(IDEMPOTENCY_LOCK)
        .bind(scope)
        .bind(key_hash)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if !locked {
        return Err(StoreError::Conflict("idempotency_in_progress"));
    }
    Ok(IdempotentTx {
        store: store.clone(),
        tx,
        scope: scope.to_owned(),
        key_hash: *key_hash,
        created: None,
    })
}

impl IdempotentTx {
    pub async fn existing(&mut self) -> StoreResult<Option<IdempotencyRecord>> {
        let row: Option<RecordRow> = sqlx::query_as(EXISTING)
            .bind(&self.scope)
            .bind(self.key_hash)
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db::db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let dek = self
            .store
            .keys
            .object_key(&mut self.tx, Domain::PASTE, &row.paste_id)
            .await?;
        let sealed_parts = row.response_sealed.is_some() || row.token_box_sealed.is_some();
        let Some(dek) = dek.filter(|_| sealed_parts) else {
            if sealed_parts {
                sqlx::query(FORGET)
                    .bind(&self.scope)
                    .bind(self.key_hash)
                    .execute(&mut *self.tx)
                    .await
                    .map_err(db::db)?;
                return Ok(None);
            }
            return Ok(Some(IdempotencyRecord {
                fingerprint: row.fingerprint,
                paste_id: PasteId::parse(&row.paste_id).map_err(|_| db::corrupt_row("paste id"))?,
                response: row.response,
                token_box: None,
                created_at: row.created_at,
            }));
        };
        let bound = self.binding_row();
        let response = match &row.response_sealed {
            Some(sealed) => {
                let plain = keys::open_bytes(
                    &dek,
                    SealPurpose::IDEMPOTENCY,
                    &Binding::new(IDEMPOTENCY_TABLE, "response", &bound, 0),
                    sealed,
                )?;
                serde_json::from_slice(&plain)
                    .map_err(|_| db::corrupt_row("idempotency response"))?
            }
            None => row.response,
        };
        let token_box = match &row.token_box_sealed {
            Some(sealed) => {
                let plain = Zeroizing::new(keys::open_bytes(
                    &dek,
                    SealPurpose::IDEMPOTENCY,
                    &Binding::new(IDEMPOTENCY_TABLE, "token_box", &bound, 0),
                    sealed,
                )?);
                Some(
                    <[u8; 32]>::try_from(plain.as_slice())
                        .map_err(|_| db::corrupt_row("idempotency token box"))?,
                )
            }
            None => None,
        };
        Ok(Some(IdempotencyRecord {
            fingerprint: row.fingerprint,
            paste_id: PasteId::parse(&row.paste_id).map_err(|_| db::corrupt_row("paste id"))?,
            response,
            token_box,
            created_at: row.created_at,
        }))
    }

    fn binding_row(&self) -> String {
        format!("{}/{}", self.scope, hex::encode(self.key_hash))
    }

    pub async fn is_blocked(&mut self, kind: HashKind, hash: &BlobHash) -> StoreResult<bool> {
        crate::blocklist::blocked_on(&self.store, &mut self.tx, kind, hash).await
    }

    pub async fn blob_intel(
        &mut self,
        hash: &BlobHash,
        engine: u16,
    ) -> StoreResult<Option<IntelRow>> {
        crate::intel::fetch_blob_intel(&mut self.tx, hash, engine).await
    }

    pub async fn create_paste(&mut self, paste: &NewPaste) -> StoreResult<PasteMeta> {
        self.create_paste_keeping(paste, None).await
    }

    pub async fn create_paste_keeping(
        &mut self,
        paste: &NewPaste,
        keep: Option<(UserId, &[u8])>,
    ) -> StoreResult<PasteMeta> {
        if self.created.is_some() {
            return Err(StoreError::Invalid(InvalidValue("idempotent create")));
        }
        let prepared = pastes::prepare(&self.store, &mut self.tx, paste).await?;
        let mut savepoint = sqlx::Acquire::begin(&mut self.tx).await.map_err(db::db)?;
        let meta = pastes::insert(&self.store, &mut savepoint, paste, &prepared).await?;
        if let Some((owner, entry)) = keep {
            pastes::keep_entry(&self.store, &mut savepoint, &meta, owner, entry).await?;
        }
        savepoint.commit().await.map_err(db::db)?;
        self.created = Some(Created {
            paste_id: meta.id.clone(),
            has_delete_token: prepared.has_delete_token(),
        });
        Ok(meta)
    }

    pub async fn commit(mut self, record: &NewIdempotency) -> StoreResult<()> {
        let Some(created) = self.created.take() else {
            return Err(StoreError::Invalid(InvalidValue("idempotent create")));
        };
        if record.paste_id != created.paste_id {
            return Err(StoreError::Invalid(InvalidValue("idempotency paste id")));
        }
        if record.token_box.is_some() != created.has_delete_token {
            return Err(StoreError::Invalid(InvalidValue("idempotency token box")));
        }
        if !response_ok(&record.response) {
            return Err(StoreError::Invalid(InvalidValue("idempotency response")));
        }
        let dek = self
            .store
            .keys
            .object_key_or_create(&mut self.tx, Domain::PASTE, record.paste_id.as_str())
            .await?;
        let bound = self.binding_row();
        let plain = serde_json::to_vec(&record.response)
            .map_err(|_| StoreError::Invalid(InvalidValue("idempotency response")))?;
        let sealed = keys::seal_bytes(
            &dek,
            SealPurpose::IDEMPOTENCY,
            &Binding::new(IDEMPOTENCY_TABLE, "response", &bound, 0),
            &plain,
        )?;
        let token_box = record
            .token_box
            .as_ref()
            .map(|token_box| {
                keys::seal_bytes(
                    &dek,
                    SealPurpose::IDEMPOTENCY,
                    &Binding::new(IDEMPOTENCY_TABLE, "token_box", &bound, 0),
                    token_box,
                )
            })
            .transpose()?;
        sqlx::query(INSERT)
            .bind(&self.scope)
            .bind(self.key_hash)
            .bind(record.fingerprint)
            .bind(record.paste_id.as_str())
            .bind(sealed)
            .bind(token_box)
            .execute(&mut *self.tx)
            .await
            .map_err(db::db)?;
        self.tx.commit().await.map_err(db::db)
    }
}

pub(crate) const API_TABLE: &str = "core.api_idempotency";
pub(crate) const API_RESPONSE_MAX_BYTES: usize = 65_536;
pub(crate) const API_PRUNE_BATCH: u32 = 500;
pub(crate) const API_IN_PROGRESS: &str = "idempotency_in_progress";
pub(crate) const API_MISMATCH: &str = "idempotency_key_mismatch";
pub(crate) const API_QUOTA: &str = "idempotency_keys";

pub(crate) const API_EXPIRED: &str = "DELETE FROM api_idempotency \
     WHERE scope = $1 AND key_hash = $2 AND expires_at <= now()";
pub(crate) const API_EXISTING: &str = "SELECT operation, fingerprint, state, status, sealed_day, \
     response, lease_until > now() AS leased FROM api_idempotency \
     WHERE scope = $1 AND key_hash = $2 FOR UPDATE";
pub(crate) const API_RENEW: &str = "UPDATE api_idempotency \
     SET lease_until = LEAST(now() + make_interval(secs => $3), expires_at) \
     WHERE scope = $1 AND key_hash = $2 AND state = 'pending'";
pub(crate) const API_LIVE: &str = "SELECT count(*) FROM (SELECT 1 FROM api_idempotency \
     WHERE scope = $1 AND expires_at > now() LIMIT $2) AS live";
pub(crate) const API_INSERT: &str = "INSERT INTO api_idempotency \
     (scope, key_hash, operation, fingerprint, state, lease_until, expires_at) \
     VALUES ($1, $2, $3, $4, 'pending', now() + make_interval(secs => $5), now() + interval '24 hours') \
     ON CONFLICT (scope, key_hash) DO NOTHING RETURNING 1";
pub(crate) const API_COMPLETE: &str = "UPDATE api_idempotency \
     SET state = 'done', status = $3, sealed_day = $4, response = $5 \
     WHERE scope = $1 AND key_hash = $2 AND state = 'pending'";
pub(crate) const API_RELEASE: &str = "DELETE FROM api_idempotency \
     WHERE scope = $1 AND key_hash = $2 AND state = 'pending'";
pub(crate) const API_PRUNE: &str = "DELETE FROM api_idempotency WHERE ctid = ANY(ARRAY( \
     SELECT ctid FROM api_idempotency WHERE expires_at <= now() ORDER BY expires_at LIMIT $1 \
     FOR UPDATE SKIP LOCKED))";

#[derive(sqlx::FromRow)]
struct ApiRow {
    operation: String,
    fingerprint: Vec<u8>,
    state: String,
    status: Option<i16>,
    sealed_day: Option<String>,
    response: Option<Vec<u8>>,
    leased: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ApiKeyed<'a> {
    scope: &'a str,
    key_hash: &'a [u8; 32],
}

impl ApiKeyed<'_> {
    fn binding_row(&self) -> String {
        format!("{}/{}", self.scope, hex::encode(self.key_hash))
    }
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

fn api_operation_valid(operation: &str) -> bool {
    (2..=64).contains(&operation.len())
        && operation
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase())
        && operation.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn api_open(
    keyed: ApiKeyed<'_>,
    dek: &doxland_seal::DataKey,
    sealed: &[u8],
) -> StoreResult<Vec<u8>> {
    keys::open_bytes(
        dek,
        SealPurpose::API_IDEMPOTENCY,
        &Binding::new(API_TABLE, "response", &keyed.binding_row(), 0),
        sealed,
    )
}

impl Store {
    pub async fn api_idempotency_claim(
        &self,
        (scope, key_hash): (&str, &[u8; 32]),
        operation: &str,
        fingerprint: &[u8; 32],
        lease_secs: u32,
        quota: u32,
    ) -> StoreResult<Option<(u16, Vec<u8>)>> {
        let keyed = ApiKeyed { scope, key_hash };
        self.timed("api_idempotency_claim", async {
            validate::idempotency_scope(keyed.scope)?;
            if !api_operation_valid(operation) || lease_secs == 0 || quota == 0 {
                return Err(StoreError::Invalid(InvalidValue("api idempotency claim")));
            }
            let mut tx = self.begin().await?;
            sqlx::query(API_EXPIRED)
                .bind(keyed.scope)
                .bind(keyed.key_hash.as_slice())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            let row: Option<ApiRow> = sqlx::query_as(API_EXISTING)
                .bind(keyed.scope)
                .bind(keyed.key_hash.as_slice())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let outcome = if let Some(row) = row {
                self.api_existing(&mut tx, keyed, operation, fingerprint, lease_secs, row)
                    .await?
            } else {
                let live: i64 = sqlx::query_scalar(API_LIVE)
                    .bind(keyed.scope)
                    .bind(i64::from(quota))
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if live >= i64::from(quota) {
                    return Err(StoreError::LimitExceeded(API_QUOTA));
                }
                let inserted: Option<i32> = sqlx::query_scalar(API_INSERT)
                    .bind(keyed.scope)
                    .bind(keyed.key_hash.as_slice())
                    .bind(operation)
                    .bind(fingerprint.as_slice())
                    .bind(f64::from(lease_secs))
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if inserted.is_none() {
                    return Err(StoreError::Conflict(API_IN_PROGRESS));
                }
                None
            };
            tx.commit().await.map_err(db::db)?;
            Ok(outcome)
        })
        .await
    }

    async fn api_existing(
        &self,
        tx: &mut crate::db::Tx,
        keyed: ApiKeyed<'_>,
        operation: &str,
        fingerprint: &[u8; 32],
        lease_secs: u32,
        row: ApiRow,
    ) -> StoreResult<Option<(u16, Vec<u8>)>> {
        if row.operation != operation || row.fingerprint.as_slice() != fingerprint.as_slice() {
            return Err(StoreError::Conflict(API_MISMATCH));
        }
        if row.state == "pending" {
            if row.leased {
                return Err(StoreError::Conflict(API_IN_PROGRESS));
            }
            sqlx::query(API_RENEW)
                .bind(keyed.scope)
                .bind(keyed.key_hash.as_slice())
                .bind(f64::from(lease_secs))
                .execute(&mut **tx)
                .await
                .map_err(db::db)?;
            return Ok(None);
        }
        let (Some(status), Some(day), Some(sealed)) = (row.status, row.sealed_day, row.response)
        else {
            return Err(db::corrupt_row("api idempotency"));
        };
        let status =
            u16::try_from(status).map_err(|_| db::corrupt_row("api idempotency status"))?;
        let Some(dek) = self.keys.object_key(&mut *tx, Domain::IP_DAY, &day).await? else {
            return Err(db::corrupt_row("api idempotency key"));
        };
        Ok(Some((status, api_open(keyed, &dek, &sealed)?)))
    }

    pub async fn api_idempotency_complete(
        &self,
        (scope, key_hash): (&str, &[u8; 32]),
        status: u16,
        body: &[u8],
    ) -> StoreResult<bool> {
        let keyed = ApiKeyed { scope, key_hash };
        self.timed("api_idempotency_complete", async {
            validate::idempotency_scope(keyed.scope)?;
            if !(200..=299).contains(&status) || body.len() > API_RESPONSE_MAX_BYTES {
                return Err(StoreError::Invalid(InvalidValue(
                    "api idempotency response",
                )));
            }
            let mut tx = self.begin().await?;
            let day = utc_day(OffsetDateTime::now_utc());
            let dek = self
                .keys
                .object_key_or_create(&mut tx, Domain::IP_DAY, &day)
                .await?;
            let sealed = keys::seal_bytes(
                &dek,
                SealPurpose::API_IDEMPOTENCY,
                &Binding::new(API_TABLE, "response", &keyed.binding_row(), 0),
                body,
            )?;
            let done = sqlx::query(API_COMPLETE)
                .bind(keyed.scope)
                .bind(keyed.key_hash.as_slice())
                .bind(
                    i16::try_from(status)
                        .map_err(|_| StoreError::Invalid(InvalidValue("status")))?,
                )
                .bind(&day)
                .bind(sealed)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?
                .rows_affected();
            tx.commit().await.map_err(db::db)?;
            Ok(done == 1)
        })
        .await
    }

    pub async fn api_idempotency_release(
        &self,
        (scope, key_hash): (&str, &[u8; 32]),
    ) -> StoreResult<()> {
        let keyed = ApiKeyed { scope, key_hash };
        self.timed("api_idempotency_release", async {
            validate::idempotency_scope(keyed.scope)?;
            let mut conn = self.acquire().await?;
            sqlx::query(API_RELEASE)
                .bind(keyed.scope)
                .bind(keyed.key_hash.as_slice())
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            Ok(())
        })
        .await
    }

    pub async fn api_idempotency_prune(&self, limit: u32) -> StoreResult<u64> {
        self.timed("api_idempotency_prune", async {
            let mut conn = self.acquire().await?;
            let removed = sqlx::query(API_PRUNE)
                .bind(i64::from(limit.clamp(1, API_PRUNE_BATCH)))
                .execute(&mut *conn)
                .await
                .map_err(db::db)?
                .rows_affected();
            Ok(removed)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn responses_never_carry_delete_tokens() {
        assert!(response_ok(&json!({"paste": {"id": "Ab3dE5gH9jK1"}})));
        assert!(!response_ok(&json!({"paste": {}, "delete_token": "dlt_x"})));
        assert!(!response_ok(&json!({"paste": {"delete_token": "dlt_x"}})));
        assert!(!response_ok(&json!({"list": [{"delete_token": "x"}]})));
        assert!(!response_ok(&json!([1, 2])));
        assert!(!response_ok(&json!("text")));
        assert!(!response_ok(
            &json!({"big": "x".repeat(RESPONSE_MAX_BYTES)})
        ));
        let mut deep = json!({});
        for _ in 0..=RESPONSE_MAX_DEPTH {
            deep = json!({"n": deep});
        }
        assert!(!response_ok(&deep));
    }
}

#[cfg(test)]
mod plans {
    use std::path::Path;

    use serde_json::Value;
    use sqlx::PgPool;

    use super::*;

    const SCOPE: &str = "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";

    async fn store(pool: &PgPool) -> Store {
        let store = Store::from_pool(
            pool.clone(),
            Path::new("/nonexistent"),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        store.migrate().await.unwrap();
        store
    }

    fn indexes(node: &Value, out: &mut Vec<(String, String)>) {
        if let Some(kind) = node.get("Node Type").and_then(Value::as_str) {
            let index = node
                .get("Index Name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            out.push((kind.to_owned(), index.to_owned()));
        }
        for key in ["Plan", "Plans"] {
            match node.get(key) {
                Some(Value::Array(items)) => {
                    for item in items {
                        indexes(item, out);
                    }
                }
                Some(inner) => indexes(inner, out),
                None => {}
            }
        }
        if let Some(items) = node.as_array() {
            for item in items {
                indexes(item, out);
            }
        }
    }

    async fn plan(pool: &PgPool, sql: &str) -> Vec<(String, String)> {
        let text = format!("EXPLAIN (GENERIC_PLAN, FORMAT JSON) {sql}");
        let row: Value = sqlx::raw_sql(sqlx::AssertSqlSafe(text))
            .fetch_one(pool)
            .await
            .and_then(|row| sqlx::Row::try_get(&row, 0))
            .unwrap();
        let mut out = Vec::new();
        indexes(&row, &mut out);
        out
    }

    #[sqlx::test(migrations = false)]
    async fn api_idempotency_statements_use_their_indexes(pool: PgPool) {
        store(&pool).await;
        sqlx::query(
            "INSERT INTO api_idempotency (scope, key_hash, operation, fingerprint, state, \
             lease_until, expires_at, created_at) \
             SELECT 'u:' || gen_random_uuid()::text, sha256(n::text::bytea), 'addComment', \
             sha256(n::text::bytea), 'pending', now(), now() + interval '1 hour', now() \
             FROM generate_series(1, 20000) AS n",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("ANALYZE api_idempotency")
            .execute(&pool)
            .await
            .unwrap();
        for (sql, index) in [
            (API_EXISTING, "api_idempotency_pkey"),
            (API_EXPIRED, "api_idempotency_pkey|api_idempotency_expiry"),
            (API_LIVE, "api_idempotency_pkey"),
            (API_RENEW, "api_idempotency_pkey"),
            (API_COMPLETE, "api_idempotency_pkey"),
            (API_RELEASE, "api_idempotency_pkey"),
            (API_PRUNE, "api_idempotency_expiry"),
        ] {
            let nodes = plan(&pool, sql).await;
            assert!(
                index
                    .split('|')
                    .any(|choice| nodes.iter().any(|(_, used)| used == choice)),
                "{sql}: {nodes:?}"
            );
            assert!(
                !nodes.iter().any(|(kind, _)| kind == "Seq Scan"),
                "{sql}: {nodes:?}"
            );
        }
    }

    #[sqlx::test(migrations = false)]
    async fn api_claims_replay_refuse_mismatches_and_respect_the_quota(pool: PgPool) {
        let store = store(&pool).await;
        let key = [7u8; 32];
        let fingerprint = [1u8; 32];
        let keyed = (SCOPE, &key);
        assert_eq!(
            store
                .api_idempotency_claim(keyed, "addComment", &fingerprint, 60, 10)
                .await
                .unwrap(),
            None
        );
        assert!(matches!(
            store
                .api_idempotency_claim(keyed, "addComment", &fingerprint, 60, 10)
                .await,
            Err(StoreError::Conflict(API_IN_PROGRESS))
        ));
        assert!(matches!(
            store
                .api_idempotency_claim(keyed, "addComment", &[2u8; 32], 60, 10)
                .await,
            Err(StoreError::Conflict(API_MISMATCH))
        ));
        assert!(matches!(
            store
                .api_idempotency_claim(keyed, "createCollection", &fingerprint, 60, 10)
                .await,
            Err(StoreError::Conflict(API_MISMATCH))
        ));
        assert!(
            store
                .api_idempotency_complete(keyed, 201, br#"{"comment":{"id":"x"}}"#)
                .await
                .unwrap()
        );
        let replay = store
            .api_idempotency_claim(keyed, "addComment", &fingerprint, 60, 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replay.0, 201);
        assert_eq!(replay.1, br#"{"comment":{"id":"x"}}"#);
        let sealed: Vec<u8> =
            sqlx::query_scalar("SELECT response FROM api_idempotency WHERE scope = $1")
                .bind(SCOPE)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"comment"));
        assert!(
            store
                .api_idempotency_complete(keyed, 500, b"{}")
                .await
                .is_err()
        );
        let other = [8u8; 32];
        store
            .api_idempotency_claim((SCOPE, &other), "addComment", &fingerprint, 60, 10)
            .await
            .unwrap();
        store
            .api_idempotency_release((SCOPE, &other))
            .await
            .unwrap();
        assert_eq!(
            store
                .api_idempotency_claim((SCOPE, &other), "addComment", &fingerprint, 60, 10)
                .await
                .unwrap(),
            None
        );
        for n in 0..8u8 {
            store
                .api_idempotency_claim((SCOPE, &[100 + n; 32]), "addComment", &fingerprint, 60, 10)
                .await
                .unwrap();
        }
        assert!(matches!(
            store
                .api_idempotency_claim((SCOPE, &[200; 32]), "addComment", &fingerprint, 60, 10)
                .await,
            Err(StoreError::LimitExceeded(API_QUOTA))
        ));
        sqlx::query("UPDATE api_idempotency SET expires_at = created_at + interval '1 second', lease_until = created_at")
            .execute(&pool)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        assert_eq!(store.api_idempotency_prune(500).await.unwrap(), 10);
        assert!(
            store
                .api_idempotency_claim(keyed, "createCollection", &fingerprint, 60, 10)
                .await
                .unwrap()
                .is_none()
        );
    }
}
