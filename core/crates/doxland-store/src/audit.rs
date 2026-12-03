use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use uuid::Uuid;

use crate::Store;
use crate::db::{self, AUDIT_LOCK, corrupt_row};
use crate::error::{StoreError, StoreResult};
use crate::keys::{Keys, open_text, seal_text};
use crate::types::{
    AuditEntry, AuditVerification, InvalidValue, ModActor, Role, SeqPage, SeqPageRequest, UserId,
    Username,
};
use crate::validate;

const AT_FORMAT: &[BorrowedFormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]Z");
const VERIFY_BATCH: i64 = 1000;
pub(crate) const LIST: &str = "SELECT seq, at, actor_id, actor_name, actor_role, action, \
     target_type, target_id, reason, details, prev_hash, hash, reason_sealed, details_sealed \
     FROM mod_audit WHERE seq < COALESCE($1::int8, 9223372036854775807) ORDER BY seq DESC LIMIT $2";
const GENESIS: [u8; 32] = [0u8; 32];
const TABLE: &str = "core.mod_audit";

pub(crate) struct Entry<'a> {
    pub(crate) action: &'static str,
    pub(crate) target_type: &'static str,
    pub(crate) target_id: &'a str,
    pub(crate) reason: &'a str,
    pub(crate) details: Value,
}

fn format_at(at: OffsetDateTime) -> StoreResult<String> {
    at.to_offset(time::UtcOffset::UTC)
        .format(AT_FORMAT)
        .map_err(|_| StoreError::Invalid(InvalidValue("audit time")))
}

fn write_string(value: &str, out: &mut String) -> Result<(), InvalidValue> {
    if value.contains('\0') {
        return Err(InvalidValue("details"));
    }
    let encoded = serde_json::to_string(value).map_err(|_| InvalidValue("details"))?;
    out.push_str(&encoded);
    Ok(())
}

fn canonical(value: &Value, out: &mut String) -> Result<(), InvalidValue> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if number.is_i64() || number.is_u64() {
                out.push_str(&number.to_string());
            } else {
                return Err(InvalidValue("details"));
            }
        }
        Value::String(text) => write_string(text, out)?,
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            out.push('{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(key, out)?;
                out.push(':');
                canonical(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

pub(crate) fn canonical_json(value: &Value) -> Result<String, InvalidValue> {
    let mut out = String::new();
    canonical(value, &mut out)?;
    Ok(out)
}

enum Texts<'a> {
    Plain {
        reason: &'a str,
        details: &'a Value,
    },
    Sealed {
        reason: Option<&'a [u8]>,
        details: &'a [u8],
    },
}

struct Hashed<'a> {
    at: &'a str,
    actor_id: Uuid,
    actor_name: &'a str,
    actor_role: &'a str,
    action: &'a str,
    target_type: &'a str,
    target_id: &'a str,
    texts: Texts<'a>,
}

fn entry_hash(prev: &[u8; 32], entry: &Hashed<'_>) -> Result<[u8; 32], InvalidValue> {
    let mut object = json!({
        "action": entry.action,
        "actor_id": entry.actor_id.hyphenated().to_string(),
        "actor_name": entry.actor_name,
        "actor_role": entry.actor_role,
        "at": entry.at,
        "target_id": entry.target_id,
        "target_type": entry.target_type,
    });
    let Value::Object(map) = &mut object else {
        return Err(InvalidValue("details"));
    };
    match &entry.texts {
        Texts::Plain { reason, details } => {
            map.insert("details".to_owned(), (*details).clone());
            map.insert("reason".to_owned(), Value::String((*reason).to_owned()));
        }
        Texts::Sealed { reason, details } => {
            map.insert(
                "details_sealed".to_owned(),
                Value::String(URL_SAFE_NO_PAD.encode(details)),
            );
            map.insert(
                "reason_sealed".to_owned(),
                Value::String(
                    reason
                        .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
                        .unwrap_or_default(),
                ),
            );
        }
    }
    let bytes = canonical_json(&object)?;
    let mut hasher = Sha256::new();
    hasher.update(prev);
    hasher.update(bytes.as_bytes());
    Ok(hasher.finalize().into())
}

fn month_of(at: OffsetDateTime) -> String {
    let at = at.to_offset(time::UtcOffset::UTC);
    format!("{:04}-{:02}", at.year(), u8::from(at.month()))
}

fn binding<'a>(column: &'static str, row: &'a str) -> Binding<'a> {
    Binding::new(TABLE, column, row, 0)
}

pub(crate) async fn append(
    keys: &Keys,
    conn: &mut PgConnection,
    actor: &ModActor,
    entry: Entry<'_>,
) -> StoreResult<()> {
    validate::staff(actor)?;
    let mut details = entry.details;
    let Value::Object(map) = &mut details else {
        return Err(StoreError::Invalid(InvalidValue("details")));
    };
    if let Some(bulk_id) = actor.bulk_id {
        map.insert(
            "bulk_id".to_owned(),
            Value::String(bulk_id.hyphenated().to_string()),
        );
    }
    let reason = validate::text(entry.reason, "reason", 0, crate::types::REASON_MAX_CHARS)?;
    let at = OffsetDateTime::now_utc().truncate_to_microsecond();
    let at_text = format_at(at)?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(AUDIT_LOCK)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let prev: Option<[u8; 32]> =
        sqlx::query_scalar("SELECT hash FROM mod_audit ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
    let prev = prev.unwrap_or(GENESIS);
    let row = hex::encode(prev);
    let dek = keys
        .object_key_or_create(conn, Domain::AUDIT, &month_of(at))
        .await?;
    let reason_sealed = seal_text(
        &dek,
        SealPurpose::AUDIT_REASON,
        &binding("reason", &row),
        reason,
    )?;
    let details_sealed = seal_text(
        &dek,
        SealPurpose::AUDIT_DETAILS,
        &binding("details", &row),
        &canonical_json(&details)?,
    )?
    .ok_or(StoreError::Invalid(InvalidValue("details")))?;
    let hash = entry_hash(
        &prev,
        &Hashed {
            at: &at_text,
            actor_id: actor.id.0,
            actor_name: actor.name.as_str(),
            actor_role: actor.role.as_str(),
            action: entry.action,
            target_type: entry.target_type,
            target_id: entry.target_id,
            texts: Texts::Sealed {
                reason: reason_sealed.as_deref(),
                details: &details_sealed,
            },
        },
    )?;
    sqlx::query(
        "INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, \
         target_id, reason, details, reason_sealed, details_sealed, prev_hash, hash) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, '', '{}'::jsonb, $8, $9, $10, $11)",
    )
    .bind(at)
    .bind(actor.id.0)
    .bind(actor.name.as_str())
    .bind(actor.role.as_str())
    .bind(entry.action)
    .bind(entry.target_type)
    .bind(entry.target_id)
    .bind(reason_sealed)
    .bind(details_sealed)
    .bind(prev)
    .bind(hash)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct AuditRow {
    seq: i64,
    at: OffsetDateTime,
    actor_id: Uuid,
    actor_name: String,
    actor_role: String,
    action: String,
    target_type: String,
    target_id: String,
    reason: String,
    details: Value,
    prev_hash: [u8; 32],
    hash: [u8; 32],
    reason_sealed: Option<Vec<u8>>,
    details_sealed: Option<Vec<u8>>,
}

impl AuditRow {
    fn computed_hash(&self) -> Option<[u8; 32]> {
        let at = format_at(self.at).ok()?;
        let texts = match &self.details_sealed {
            Some(details) => Texts::Sealed {
                reason: self.reason_sealed.as_deref(),
                details,
            },
            None => Texts::Plain {
                reason: &self.reason,
                details: &self.details,
            },
        };
        entry_hash(
            &self.prev_hash,
            &Hashed {
                at: &at,
                actor_id: self.actor_id,
                actor_name: &self.actor_name,
                actor_role: &self.actor_role,
                action: &self.action,
                target_type: &self.target_type,
                target_id: &self.target_id,
                texts,
            },
        )
        .ok()
    }

    fn into_entry(mut self, dek: Option<&DataKey>) -> StoreResult<AuditEntry> {
        if let Some(details) = self.details_sealed.as_deref() {
            let row = hex::encode(self.prev_hash);
            self.reason = open_text(
                dek,
                SealPurpose::AUDIT_REASON,
                &binding("reason", &row),
                self.reason_sealed.as_deref(),
            )?;
            let text = open_text(
                dek,
                SealPurpose::AUDIT_DETAILS,
                &binding("details", &row),
                Some(details),
            )?;
            self.details = serde_json::from_str(&text).map_err(|_| corrupt_row("audit details"))?;
        }
        Ok(AuditEntry {
            seq: self.seq,
            at: self.at,
            actor_id: UserId(self.actor_id),
            actor_name: Username::parse(&self.actor_name).map_err(|_| corrupt_row("actor name"))?,
            actor_role: Role::parse(&self.actor_role).map_err(|_| corrupt_row("actor role"))?,
            action: self.action,
            target_type: self.target_type,
            target_id: self.target_id,
            reason: self.reason,
            details: self.details,
            prev_hash: self.prev_hash,
            hash: self.hash,
        })
    }
}

pub(crate) async fn list(store: &Store, page: SeqPageRequest) -> StoreResult<SeqPage<AuditEntry>> {
    let limit = db::limit(page.limit);
    let mut conn = store.acquire().await?;
    let rows: Vec<AuditRow> = sqlx::query_as(LIST)
        .bind(page.before)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut months: Vec<String> = rows
        .iter()
        .filter(|row| row.details_sealed.is_some())
        .map(|row| month_of(row.at))
        .collect();
    months.sort();
    months.dedup();
    let mut deks: Vec<(String, DataKey)> = Vec::with_capacity(months.len());
    for month in months {
        let dek = store
            .keys
            .object_key(&mut conn, Domain::AUDIT, &month)
            .await?
            .ok_or_else(|| corrupt_row("audit key"))?;
        deks.push((month, dek));
    }
    drop(conn);
    let mut items = rows
        .into_iter()
        .map(|row| {
            let month = month_of(row.at);
            let dek = deks
                .iter()
                .find(|(key, _)| *key == month)
                .map(|(_, dek)| dek);
            row.into_entry(dek)
        })
        .collect::<StoreResult<Vec<_>>>()?;
    let next_before = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|entry| entry.seq)
    } else {
        None
    };
    Ok(SeqPage { items, next_before })
}

pub(crate) async fn verify(store: &Store) -> StoreResult<AuditVerification> {
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let mut prev = GENESIS;
    let mut after = 0i64;
    let mut checked = 0i64;
    loop {
        let rows: Vec<AuditRow> = sqlx::query_as(
            "SELECT seq, at, actor_id, actor_name, actor_role, action, target_type, target_id, \
             reason, details, prev_hash, hash, reason_sealed, details_sealed FROM mod_audit \
             WHERE seq > $1 ORDER BY seq LIMIT $2",
        )
        .bind(after)
        .bind(VERIFY_BATCH)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
        let Some(last) = rows.last() else {
            break;
        };
        after = last.seq;
        for row in &rows {
            checked += 1;
            if row.prev_hash != prev || row.computed_hash() != Some(row.hash) {
                tx.rollback().await.map_err(db::db)?;
                return Ok(AuditVerification {
                    ok: false,
                    checked,
                    first_bad_seq: Some(row.seq),
                });
            }
            prev = row.hash;
        }
    }
    tx.commit().await.map_err(db::db)?;
    Ok(AuditVerification {
        ok: true,
        checked,
        first_bad_seq: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_and_rejects_floats_and_nul() {
        let value = json!({"b": 1, "a": {"d": [true, null, "x"], "c": -2}, "é": "ü/\n"});
        assert_eq!(
            canonical_json(&value).unwrap(),
            "{\"a\":{\"c\":-2,\"d\":[true,null,\"x\"]},\"b\":1,\"é\":\"ü/\\n\"}"
        );
        assert!(canonical_json(&json!({"f": 1.5})).is_err());
        assert!(canonical_json(&json!({"s": "a\u{0}b"})).is_err());
    }

    #[test]
    fn at_has_microsecond_precision() {
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_793_437_200_123_456_789)
            .unwrap()
            .truncate_to_microsecond();
        assert_eq!(format_at(at).unwrap(), "2026-10-31T09:00:00.123456Z");
        let whole = OffsetDateTime::from_unix_timestamp(1_793_437_200).unwrap();
        assert_eq!(format_at(whole).unwrap(), "2026-10-31T09:00:00.000000Z");
    }

    #[test]
    fn hash_chains_over_previous_hash() {
        let details = json!({"from": "active", "to": "hidden"});
        let entry = Hashed {
            at: "2026-10-31T09:00:00.000000Z",
            actor_id: Uuid::nil(),
            actor_name: "alice_01",
            actor_role: "admin",
            action: "paste.hide",
            target_type: "paste",
            target_id: "Ab3dE5gH9jK1",
            texts: Texts::Plain {
                reason: "spam",
                details: &details,
            },
        };
        let first = entry_hash(&GENESIS, &entry).unwrap();
        let canonical = "{\"action\":\"paste.hide\",\"actor_id\":\"00000000-0000-0000-0000-000000000000\",\
                         \"actor_name\":\"alice_01\",\"actor_role\":\"admin\",\"at\":\"2026-10-31T09:00:00.000000Z\",\
                         \"details\":{\"from\":\"active\",\"to\":\"hidden\"},\"reason\":\"spam\",\
                         \"target_id\":\"Ab3dE5gH9jK1\",\"target_type\":\"paste\"}";
        let mut hasher = Sha256::new();
        hasher.update(GENESIS);
        hasher.update(canonical.as_bytes());
        let expected: [u8; 32] = hasher.finalize().into();
        assert_eq!(first, expected);
        assert_ne!(entry_hash(&first, &entry).unwrap(), first);
    }
}
