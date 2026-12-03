use doxland_seal::Domain;
use doxland_seal::registry::Purpose as SealPurpose;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Store;
use crate::api_keys;
use crate::audit::{self, Entry};
use crate::channel;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys;
use crate::outbox::rfc3339_seconds;
use crate::rows::{
    BANS_TABLE, BanRow, ban_columns, ban_subject, bans, reason_binding, uuid_keyset,
};
use crate::types::{Ban, BanSubject, FeedCause, InvalidValue, ModActor, NewBan, Page, PageRequest};
use crate::validate;

const ACTIVE_SUBJECTS_MAX: usize = 16;

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO banned_actors AS ba (id, kind, subject, reason, reason_sealed, created_by, \
     expires_at) VALUES ($1, $2, $3, '', $4, $5, $6) RETURNING ",
    ban_columns!()
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    ban_columns!(),
    " FROM banned_actors ba WHERE ba.id = $1 FOR UPDATE"
);
pub(crate) const LIFT: &str = concat!(
    "UPDATE banned_actors ba SET lifted_at = now(), lifted_by = $2 WHERE ba.id = $1 RETURNING ",
    ban_columns!()
);
pub(crate) const LIFT_SUBJECT: &str = concat!(
    "UPDATE banned_actors ba SET lifted_at = now(), lifted_by = $3 \
     WHERE ba.kind = $1 AND ba.subject = $2 AND ba.lifted_at IS NULL RETURNING ",
    ban_columns!()
);
pub(crate) const ACTIVE: &str = concat!(
    "SELECT ",
    ban_columns!(),
    " FROM banned_actors ba JOIN unnest($1::text[], $2::text[]) AS s(kind, subject) \
     ON ba.kind = s.kind AND ba.subject = s.subject \
     WHERE ba.lifted_at IS NULL AND (ba.expires_at IS NULL OR ba.expires_at > $3) \
     ORDER BY ba.created_at DESC, ba.id DESC LIMIT 1"
);
pub(crate) const LIST_ALL: &str = concat!(
    "SELECT ",
    ban_columns!(),
    " FROM banned_actors ba WHERE (ba.created_at, ba.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY ba.created_at DESC, ba.id DESC LIMIT $3"
);
pub(crate) const LIST_ACTIVE: &str = concat!(
    "SELECT ",
    ban_columns!(),
    " FROM banned_actors ba WHERE ba.lifted_at IS NULL \
     AND (ba.expires_at IS NULL OR ba.expires_at > now()) \
     AND (ba.created_at, ba.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY ba.created_at DESC, ba.id DESC LIMIT $3"
);

const MIN_BAN_DURATION: Duration = Duration::minutes(1);

pub(crate) async fn add(store: &Store, ban: &NewBan, actor: &ModActor) -> StoreResult<Ban> {
    validate::admin(actor)?;
    let reason = validate::reason(&ban.reason)?;
    if ban
        .expires_at
        .is_some_and(|expires_at| expires_at < OffsetDateTime::now_utc() + MIN_BAN_DURATION)
    {
        return Err(StoreError::Invalid(InvalidValue("expires_at")));
    }
    let (kind, subject) = ban_subject(&ban.subject);
    let mut tx = store.begin().await?;
    let open: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT id, (expires_at IS NOT NULL AND expires_at <= now()) FROM banned_actors \
         WHERE kind = $1 AND subject = $2 AND lifted_at IS NULL FOR UPDATE",
    )
    .bind(kind)
    .bind(&subject)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db::db)?;
    let lifted_expired = match open {
        Some((_, false)) => return Err(StoreError::Conflict("duplicate")),
        Some((id, true)) => {
            sqlx::query("UPDATE banned_actors SET lifted_at = now(), lifted_by = $2 WHERE id = $1")
                .bind(id)
                .bind(actor.id.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            Some(id.hyphenated().to_string())
        }
        None => None,
    };
    let id = Uuid::now_v7();
    let row_id = id.hyphenated().to_string();
    let sealed = keys::seal_row_text(
        &store.keys,
        &mut tx,
        Domain::BAN,
        SealPurpose::BAN_REASON,
        &reason_binding(BANS_TABLE, &row_id),
        reason,
    )
    .await?;
    let inserted = sqlx::query_as::<_, BanRow>(INSERT)
        .bind(id)
        .bind(kind)
        .bind(&subject)
        .bind(sealed)
        .bind(actor.id.0)
        .bind(ban.expires_at)
        .fetch_one(&mut *tx)
        .await;
    let created = match inserted {
        Ok(row) => row.opened(&store.keys).await?,
        Err(error) if db::unique_violation(&error, &["banned_actors_open"]) => {
            return Err(StoreError::Conflict("duplicate"));
        }
        Err(error) => return Err(db::db(error)),
    };
    let revoked = match ban.subject {
        BanSubject::User(user) => {
            crate::media::shred_owner(store, &mut tx, user).await?;
            crate::dm::close_account(&mut tx, user).await?;
            crate::crews::on_ban(&mut tx, store.trace(), user).await?;
            crate::groups::on_ban(store, &mut tx, user).await?;
            api_keys::revoke_all_on(&mut tx, user).await?
        }
        BanSubject::Ip(_) => 0,
    };
    announce(&mut tx, &ban.subject).await?;
    let expires_at = match created.expires_at {
        Some(at) => Value::String(rfc3339_seconds(at)?),
        None => Value::Null,
    };
    let target = created.id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "ban.add",
            target_type: "ban",
            target_id: &target,
            reason,
            details: json!({
                "kind": kind,
                "subject": subject,
                "expires_at": expires_at,
                "api_keys_revoked": revoked,
                "lifted_expired": lifted_expired,
            }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(created)
}

async fn announce(conn: &mut sqlx::PgConnection, subject: &BanSubject) -> StoreResult<()> {
    match subject {
        BanSubject::User(user) => channel::append_user(conn, *user, FeedCause::Ban).await,
        BanSubject::Ip(_) => Ok(()),
    }
}

async fn audit_lift(
    keys: &crate::keys::Keys,
    conn: &mut sqlx::PgConnection,
    actor: &ModActor,
    ban: &Ban,
    reason: &str,
) -> StoreResult<()> {
    let (kind, subject) = ban_subject(&ban.subject);
    let target = ban.id.hyphenated().to_string();
    audit::append(
        keys,
        conn,
        actor,
        Entry {
            action: "ban.lift",
            target_type: "ban",
            target_id: &target,
            reason,
            details: json!({"kind": kind, "subject": subject}),
        },
    )
    .await
}

pub(crate) async fn lift(
    store: &Store,
    id: Uuid,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<Ban> {
    validate::admin(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let current = sqlx::query_as::<_, BanRow>(LOCK_BY_ID)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .opened(&store.keys)
        .await?;
    if current.lifted_at.is_some() {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let lifted = sqlx::query_as::<_, BanRow>(LIFT)
        .bind(id)
        .bind(actor.id.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?
        .opened(&store.keys)
        .await?;
    announce(&mut tx, &lifted.subject).await?;
    audit_lift(&store.keys, &mut tx, actor, &lifted, reason).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(lifted)
}

pub(crate) async fn lift_subject(
    store: &Store,
    subject: &BanSubject,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<u64> {
    validate::admin(actor)?;
    let reason = validate::reason(reason)?;
    let (kind, subject) = ban_subject(subject);
    let mut tx = store.begin().await?;
    let rows: Vec<BanRow> = sqlx::query_as(LIFT_SUBJECT)
        .bind(kind)
        .bind(&subject)
        .bind(actor.id.0)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let lifted = bans(&store.keys, rows).await?;
    if let Some(first) = lifted.first() {
        announce(&mut tx, &first.subject).await?;
    }
    for ban in &lifted {
        audit_lift(&store.keys, &mut tx, actor, ban, reason).await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(u64::try_from(lifted.len()).unwrap_or(u64::MAX))
}

pub(crate) async fn active(
    store: &Store,
    subjects: &[BanSubject],
    now: OffsetDateTime,
) -> StoreResult<Option<Ban>> {
    if subjects.is_empty() {
        return Ok(None);
    }
    if subjects.len() > ACTIVE_SUBJECTS_MAX {
        return Err(StoreError::Invalid(InvalidValue("ban subjects")));
    }
    let (kinds, values): (Vec<&str>, Vec<String>) = subjects.iter().map(ban_subject).unzip();
    let mut conn = store.acquire().await?;
    let row: Option<BanRow> = sqlx::query_as(ACTIVE)
        .bind(&kinds)
        .bind(&values)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    match row {
        Some(row) => row.opened(&store.keys).await.map(Some),
        None => Ok(None),
    }
}

pub(crate) async fn list(
    store: &Store,
    active_only: bool,
    page: &PageRequest,
) -> StoreResult<Page<Ban>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let sql = if active_only { LIST_ACTIVE } else { LIST_ALL };
    let mut conn = store.acquire().await?;
    let rows: Vec<BanRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    Ok(db::page(bans(&store.keys, rows).await?, limit, |b| {
        uuid_keyset(b.created_at, b.id)
    }))
}
