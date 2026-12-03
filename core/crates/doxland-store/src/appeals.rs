use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, Keys};
use crate::pastes::{self, LOCK_BY_ID, fetch_row, set_status};
use crate::rows::{PasteRow, paste_columns, uuid_keyset};
use crate::types::{
    Appeal, AppealDecision, AppealStatus, ModActor, Page, PageRequest, PasteId, PasteMeta,
    PasteStatus, UserId, Username,
};
use crate::validate;

macro_rules! appeal_columns {
    () => {
        "a.id AS ap_id, a.paste_id AS ap_paste_id, a.owner_id AS ap_owner_id, \
         a.owner_name AS ap_owner_name, a.against_status AS ap_against_status, \
         a.against_changed_at AS ap_against_changed_at, a.reason AS ap_reason, \
         a.status AS ap_status, a.created_at AS ap_created_at, a.decided_at AS ap_decided_at, \
         a.decided_by AS ap_decided_by, a.decided_by_name AS ap_decided_by_name, \
         a.decision_note AS ap_decision_note, a.reason_sealed AS ap_reason_sealed, \
         a.decision_sealed AS ap_decision_sealed, (SELECT ak.wrapped FROM object_keys ak \
         WHERE ak.domain = 4 AND ak.ref = a.id::text) AS ap_key_wrapped"
    };
}

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO appeals AS a (id, paste_id, owner_id, owner_name, against_status, \
     against_changed_at, reason, reason_sealed) VALUES ($1, $2, $3, $4, $5, $6, '', $7) RETURNING ",
    appeal_columns!()
);
pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    appeal_columns!(),
    " FROM appeals a WHERE a.id = $1"
);
pub(crate) const LOCK_APPEAL: &str = concat!(
    "SELECT ",
    appeal_columns!(),
    " FROM appeals a WHERE a.id = $1 FOR UPDATE"
);
pub(crate) const LATEST: &str = concat!(
    "SELECT ",
    appeal_columns!(),
    " FROM appeals a WHERE a.paste_id = $1 ORDER BY a.created_at DESC, a.id DESC LIMIT 1"
);
pub(crate) const OF_USER: &str = concat!(
    "SELECT ",
    appeal_columns!(),
    ", ",
    paste_columns!(),
    " FROM appeals a JOIN pastes p ON p.id = a.paste_id WHERE a.owner_id = $1 \
     AND (a.created_at, a.id) < (COALESCE($2::timestamptz, 'infinity'), \
     COALESCE($3::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY a.created_at DESC, a.id DESC LIMIT $4"
);
pub(crate) const LIST_ANY: &str = concat!(
    "SELECT ",
    appeal_columns!(),
    " FROM appeals a WHERE (a.created_at, a.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY a.created_at DESC, a.id DESC LIMIT $3"
);
macro_rules! list_by_status {
    ($status:literal) => {
        concat!(
            "SELECT ",
            appeal_columns!(),
            " FROM appeals a WHERE a.status = '",
            $status,
            "' AND (a.created_at, a.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
             ORDER BY a.created_at DESC, a.id DESC LIMIT $3"
        )
    };
}
pub(crate) const LIST_OPEN: &str = list_by_status!("open");
pub(crate) const LIST_GRANTED: &str = list_by_status!("granted");
pub(crate) const LIST_DENIED: &str = list_by_status!("denied");
pub(crate) const LIST_CLOSED: &str = list_by_status!("closed");
pub(crate) const DECIDE: &str = concat!(
    "UPDATE appeals a SET status = $2, decided_at = now(), decided_by = $3, \
     decided_by_name = $4, decision_note = '', decision_sealed = $5 WHERE a.id = $1 RETURNING ",
    appeal_columns!()
);

#[derive(sqlx::FromRow)]
struct AppealRow {
    #[sqlx(rename = "ap_id")]
    id: Uuid,
    #[sqlx(rename = "ap_paste_id")]
    paste_id: String,
    #[sqlx(rename = "ap_owner_id")]
    owner_id: Uuid,
    #[sqlx(rename = "ap_owner_name")]
    owner_name: String,
    #[sqlx(rename = "ap_against_status")]
    against_status: String,
    #[sqlx(rename = "ap_against_changed_at")]
    against_changed_at: OffsetDateTime,
    #[sqlx(rename = "ap_reason")]
    reason: String,
    #[sqlx(rename = "ap_status")]
    status: String,
    #[sqlx(rename = "ap_created_at")]
    created_at: OffsetDateTime,
    #[sqlx(rename = "ap_decided_at")]
    decided_at: Option<OffsetDateTime>,
    #[sqlx(rename = "ap_decided_by")]
    decided_by: Option<Uuid>,
    #[sqlx(rename = "ap_decided_by_name")]
    decided_by_name: Option<String>,
    #[sqlx(rename = "ap_decision_note")]
    decision_note: String,
    #[sqlx(rename = "ap_reason_sealed")]
    reason_sealed: Option<Vec<u8>>,
    #[sqlx(rename = "ap_decision_sealed")]
    decision_sealed: Option<Vec<u8>>,
    #[sqlx(rename = "ap_key_wrapped")]
    key_wrapped: Option<Vec<u8>>,
}

#[derive(sqlx::FromRow)]
struct OwnedRow {
    #[sqlx(flatten)]
    appeal: AppealRow,
    #[sqlx(flatten)]
    paste: PasteRow,
}

pub(crate) const APPEALS_TABLE: &str = "core.appeals";

pub(crate) fn appeal_binding<'a>(column: &'a str, row: &'a str) -> Binding<'a> {
    let version = u32::from(column == "decision_note");
    Binding::new(APPEALS_TABLE, column, row, version)
}

impl AppealRow {
    async fn opened(mut self, keys: &Keys) -> StoreResult<Appeal> {
        let row = self.id.hyphenated().to_string();
        if self.reason_sealed.is_some() {
            self.reason = keys::open_row_text(
                keys,
                Domain::APPEAL,
                SealPurpose::APPEAL_REASON,
                &appeal_binding("reason", &row),
                self.reason_sealed.as_deref(),
                self.key_wrapped.as_deref(),
            )
            .await?;
        }
        if self.decision_sealed.is_some() {
            self.decision_note = keys::open_row_text(
                keys,
                Domain::APPEAL,
                SealPurpose::APPEAL_DECISION,
                &appeal_binding("decision_note", &row),
                self.decision_sealed.as_deref(),
                self.key_wrapped.as_deref(),
            )
            .await?;
        }
        self.into_appeal()
    }

    fn into_appeal(self) -> StoreResult<Appeal> {
        let decided_by_name = match self.decided_by_name.as_deref() {
            Some(name) => {
                Some(Username::parse(name).map_err(|_| db::corrupt_row("decided by name"))?)
            }
            None => None,
        };
        Ok(Appeal {
            id: self.id,
            paste_id: PasteId::parse(&self.paste_id).map_err(|_| db::corrupt_row("paste id"))?,
            owner_id: UserId(self.owner_id),
            owner_name: Username::parse(&self.owner_name)
                .map_err(|_| db::corrupt_row("owner name"))?,
            against_status: PasteStatus::parse(&self.against_status)
                .map_err(|_| db::corrupt_row("against status"))?,
            against_changed_at: self.against_changed_at,
            reason: self.reason,
            status: AppealStatus::parse(&self.status)
                .map_err(|_| db::corrupt_row("appeal status"))?,
            created_at: self.created_at,
            decided_at: self.decided_at,
            decided_by: self.decided_by.map(UserId),
            decided_by_name,
            decision_note: self.decision_note,
        })
    }
}

async fn appeals(keys: &Keys, rows: Vec<AppealRow>) -> StoreResult<Vec<Appeal>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.opened(keys).await?);
    }
    Ok(out)
}

pub(crate) async fn create(
    store: &Store,
    paste_id: &PasteId,
    owner: UserId,
    owner_name: &Username,
    reason: &str,
) -> StoreResult<Appeal> {
    let reason = validate::appeal_reason(reason)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, paste_id).await?;
    if row.gone_or_deleted() || row.owner_id != Some(owner.0) {
        return Err(StoreError::NotFound);
    }
    let status = row.stored_status()?;
    if !matches!(status, PasteStatus::Hidden | PasteStatus::Removed) {
        return Err(StoreError::Conflict("not_appealable"));
    }
    let against = row
        .status_changed_at
        .ok_or(StoreError::Conflict("not_appealable"))?;
    let id = Uuid::now_v7();
    let row_id = id.hyphenated().to_string();
    let sealed = keys::seal_row_text(
        &store.keys,
        &mut tx,
        Domain::APPEAL,
        SealPurpose::APPEAL_REASON,
        &appeal_binding("reason", &row_id),
        reason,
    )
    .await?;
    let inserted = sqlx::query_as::<_, AppealRow>(INSERT)
        .bind(id)
        .bind(paste_id.as_str())
        .bind(owner.0)
        .bind(owner_name.as_str())
        .bind(status.as_str())
        .bind(against)
        .bind(sealed)
        .fetch_one(&mut *tx)
        .await;
    let appeal = match inserted {
        Ok(row) => row.opened(&store.keys).await?,
        Err(error)
            if db::unique_violation(
                &error,
                &["appeals_open", "appeals_paste_id_against_changed_at_key"],
            ) =>
        {
            return Err(StoreError::Conflict("appeal_exists"));
        }
        Err(error) => return Err(db::db(error)),
    };
    tx.commit().await.map_err(db::db)?;
    Ok(appeal)
}

pub(crate) async fn latest_for_paste(
    store: &Store,
    paste_id: &PasteId,
) -> StoreResult<Option<Appeal>> {
    let mut conn = store.acquire().await?;
    let row: Option<AppealRow> = sqlx::query_as(LATEST)
        .bind(paste_id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    match row {
        Some(row) => row.opened(&store.keys).await.map(Some),
        None => Ok(None),
    }
}

pub(crate) async fn of_user(
    store: &Store,
    owner: UserId,
    page: &PageRequest,
) -> StoreResult<Page<(Appeal, Option<PasteMeta>)>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let mut conn = store.acquire().await?;
    let mut rows: Vec<OwnedRow> = sqlx::query_as(OF_USER)
        .bind(owner.0)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    crate::rows::unlock_all(&store.keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let mut opened = Vec::with_capacity(rows.len());
    for row in rows {
        opened.push((row.appeal.opened(&store.keys).await?, row.paste));
    }
    let items = opened
        .into_iter()
        .map(|(appeal, paste)| Ok((appeal, Some(paste.into_meta()?))))
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(items, limit, |(appeal, _)| {
        uuid_keyset(appeal.created_at, appeal.id)
    }))
}

pub(crate) async fn get(store: &Store, id: Uuid) -> StoreResult<Appeal> {
    let mut conn = store.acquire().await?;
    sqlx::query_as::<_, AppealRow>(SELECT_BY_ID)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .opened(&store.keys)
        .await
}

pub(crate) async fn list(
    store: &Store,
    status: Option<AppealStatus>,
    page: &PageRequest,
) -> StoreResult<Page<Appeal>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let sql = match status {
        None => LIST_ANY,
        Some(AppealStatus::Open) => LIST_OPEN,
        Some(AppealStatus::Granted) => LIST_GRANTED,
        Some(AppealStatus::Denied) => LIST_DENIED,
        Some(AppealStatus::Closed) => LIST_CLOSED,
    };
    let mut conn = store.acquire().await?;
    let rows: Vec<AppealRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    Ok(db::page(
        appeals(&store.keys, rows).await?,
        limit,
        |appeal| uuid_keyset(appeal.created_at, appeal.id),
    ))
}

pub(crate) async fn decide(
    store: &Store,
    id: Uuid,
    decision: AppealDecision,
    note: &str,
    actor: &ModActor,
) -> StoreResult<(Appeal, PasteMeta)> {
    validate::staff(actor)?;
    let note = validate::decision_note(note, decision == AppealDecision::Deny)?;
    let mut tx = store.begin().await?;
    let paste_id: Option<String> = sqlx::query_scalar("SELECT paste_id FROM appeals WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let paste_id = PasteId::parse(&paste_id.ok_or(StoreError::NotFound)?)
        .map_err(|_| db::corrupt_row("paste id"))?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, &paste_id).await?;
    let current = sqlx::query_as::<_, AppealRow>(LOCK_APPEAL)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .opened(&store.keys)
        .await?;
    if current.status != AppealStatus::Open {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let restored = decision == AppealDecision::Grant;
    if restored {
        let restorable = !row.gone_or_deleted()
            && matches!(
                row.stored_status()?,
                PasteStatus::Hidden | PasteStatus::Removed
            );
        if !restorable {
            return Err(StoreError::Conflict("invalid_transition"));
        }
        set_status(store, &mut tx, &row, &paste_id, PasteStatus::Active).await?;
    }
    let status = if restored {
        AppealStatus::Granted
    } else {
        AppealStatus::Denied
    };
    let row_id = id.hyphenated().to_string();
    let sealed_note = keys::seal_row_text(
        &store.keys,
        &mut tx,
        Domain::APPEAL,
        SealPurpose::APPEAL_DECISION,
        &appeal_binding("decision_note", &row_id),
        note,
    )
    .await?;
    let appeal = sqlx::query_as::<_, AppealRow>(DECIDE)
        .bind(id)
        .bind(status.as_str())
        .bind(actor.id.0)
        .bind(actor.name.as_str())
        .bind(sealed_note)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?
        .opened(&store.keys)
        .await?;
    crate::channel::append_paste(
        &mut tx,
        paste_id.as_str(),
        restored && row.public(),
        crate::types::FeedCause::Status,
    )
    .await?;
    crate::social::notifications::moderated_paste(
        &mut tx,
        paste_id.as_str(),
        crate::social::NotifyEvent::Appeal,
    )
    .await?;
    let target = id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: if restored {
                "appeal.grant"
            } else {
                "appeal.deny"
            },
            target_type: "appeal",
            target_id: &target,
            reason: "",
            details: json!({"paste_id": paste_id.as_str(), "restored": restored}),
        },
    )
    .await?;
    let meta = crate::rows::meta(
        &store.keys,
        fetch_row(&mut tx, pastes::SELECT_BY_ID, &paste_id).await?,
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok((appeal, meta))
}
