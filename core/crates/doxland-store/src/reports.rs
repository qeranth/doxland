use doxland_seal::Domain;
use doxland_seal::registry::Purpose as SealPurpose;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::Store;
use crate::audit::{self, Entry};
use crate::channel;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{Keys, open_bytes, seal_bytes};
use crate::pastes::{self, fetch_row, gone_row};
use crate::rows::{
    ReportRow, opened_report, report_binding, report_columns, reports, seal_report, uuid_keyset,
};
use crate::types::{
    CollectionId, FeedCause, InvalidValue, ModActor, NewReport, Page, PageRequest, PasteId, Report,
    ReportReason, ReportStatus, ReportTarget, Reporter,
};
use crate::validate;

const FOR_PASTE_MAX: i64 = 200;
pub const REVIEW_TOKEN_LENS: [usize; 2] = [69, 133];

pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    report_columns!(),
    " FROM reports r WHERE r.id = $1"
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    report_columns!(),
    " FROM reports r WHERE r.id = $1 FOR UPDATE"
);
pub(crate) const INSERT: &str = concat!(
    "INSERT INTO reports AS r (id, paste_id, comment_id, collection_id, reason, details, \
     reporter_id, reporter_ip_hash, review_token_sealed, details_sealed, target_user_id, att_id) \
     VALUES ($1, $2, $3, $4, $5, '', $6, $7, $8, $9, $10, $11) RETURNING ",
    report_columns!()
);
pub(crate) const FOR_COLLECTION: &str = concat!(
    "SELECT ",
    report_columns!(),
    " FROM reports r WHERE r.collection_id = $1 ORDER BY r.created_at DESC, r.id DESC LIMIT $2"
);
pub(crate) const REVIEW_TOKEN: &str = "SELECT paste_id, review_token_sealed FROM reports \
     WHERE id = $1 FOR SHARE";
macro_rules! target_filter {
    () => {
        " AND ($4::text IS NULL OR CASE $4::text \
         WHEN 'paste' THEN r.paste_id IS NOT NULL AND r.comment_id IS NULL AND r.att_id IS NULL \
         WHEN 'comment' THEN r.comment_id IS NOT NULL \
         WHEN 'photo' THEN r.att_id IS NOT NULL \
         WHEN 'collection' THEN r.collection_id IS NOT NULL \
         WHEN 'user' THEN r.target_user_id IS NOT NULL \
         WHEN 'message' THEN r.conv_id IS NOT NULL \
         WHEN 'crew' THEN r.crew_id IS NOT NULL \
         WHEN 'group' THEN r.group_id IS NOT NULL \
         ELSE false END)"
    };
}
pub(crate) const LIST_ANY: &str = concat!(
    "SELECT ",
    report_columns!(),
    " FROM reports r WHERE (r.created_at, r.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff'))",
    target_filter!(),
    " ORDER BY r.created_at DESC, r.id DESC LIMIT $3"
);
macro_rules! list_by_status {
    ($status:literal) => {
        concat!(
            "SELECT ",
            report_columns!(),
            " FROM reports r WHERE r.status = '",
            $status,
            "' AND (r.created_at, r.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff'))",
            target_filter!(),
            " ORDER BY r.created_at DESC, r.id DESC LIMIT $3"
        )
    };
}
pub(crate) const LIST_OPEN: &str = list_by_status!("open");
pub(crate) const LIST_RESOLVED: &str = list_by_status!("resolved");
pub(crate) const LIST_DISMISSED: &str = list_by_status!("dismissed");
pub(crate) const FOR_PASTE: &str = concat!(
    "SELECT ",
    report_columns!(),
    " FROM reports r WHERE r.paste_id = $1 ORDER BY r.created_at DESC, r.id DESC LIMIT $2"
);
pub(crate) const RESOLVE: &str = concat!(
    "UPDATE reports r SET status = $2, resolved_at = now(), resolved_by = $3, resolution_note = NULL, \
     resolution_sealed = $4, review_token_sealed = NULL WHERE r.id = $1 RETURNING ",
    report_columns!()
);

#[derive(Default)]
struct Target {
    paste: Option<PasteId>,
    comment: Option<uuid::Uuid>,
    collection: Option<CollectionId>,
    user: Option<Uuid>,
    att: Option<[u8; 16]>,
}

const USER_REPORTABLE: &str =
    "SELECT EXISTS (SELECT 1 FROM user_directory WHERE user_id = $1 AND state <> 'deleted')";
const PHOTO_REPORTABLE: &str = "SELECT EXISTS (SELECT 1 FROM photos WHERE paste_id = $1 AND att_id = $2 \
     AND state NOT IN ('removed', 'blocked'))";

async fn resolve_target(conn: &mut sqlx::PgConnection, report: &NewReport) -> StoreResult<Target> {
    match &report.target {
        ReportTarget::Paste(id) => Ok(Target {
            paste: Some(id.clone()),
            ..Target::default()
        }),
        ReportTarget::User(user) => {
            if !matches!(
                report.reason,
                ReportReason::Harassment
                    | ReportReason::Spam
                    | ReportReason::Impersonation
                    | ReportReason::Other
            ) {
                return Err(StoreError::Invalid(InvalidValue("report reason")));
            }
            if let Reporter::User(reporter) = report.reporter
                && reporter == *user
            {
                return Err(StoreError::Invalid(InvalidValue("report target")));
            }
            let exists: bool = sqlx::query_scalar(USER_REPORTABLE)
                .bind(user.0)
                .fetch_one(&mut *conn)
                .await
                .map_err(db::db)?;
            if !exists {
                return Err(StoreError::NotFound);
            }
            Ok(Target {
                user: Some(user.0),
                ..Target::default()
            })
        }
        ReportTarget::Photo(paste, att) => {
            let exists: bool = sqlx::query_scalar(PHOTO_REPORTABLE)
                .bind(paste.as_str())
                .bind(att.to_vec())
                .fetch_one(&mut *conn)
                .await
                .map_err(db::db)?;
            if !exists {
                return Err(StoreError::NotFound);
            }
            Ok(Target {
                paste: Some(paste.clone()),
                att: Some(*att),
                ..Target::default()
            })
        }
        ReportTarget::Conversation(_) | ReportTarget::Crew(_) | ReportTarget::Group(_) => {
            Err(StoreError::Invalid(InvalidValue("report target")))
        }
        ReportTarget::Comment(comment) => {
            let paste: Option<String> =
                sqlx::query_scalar("SELECT paste_id FROM comments WHERE id = $1")
                    .bind(comment)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
            let paste = paste.ok_or(StoreError::NotFound)?;
            Ok(Target {
                paste: Some(PasteId::parse(&paste).map_err(|_| db::corrupt_row("paste id"))?),
                comment: Some(*comment),
                ..Target::default()
            })
        }
        ReportTarget::Collection(id) => {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM collections WHERE id = $1)")
                    .bind(id.as_str())
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?;
            if !exists {
                return Err(StoreError::NotFound);
            }
            Ok(Target {
                collection: Some(id.clone()),
                ..Target::default()
            })
        }
    }
}

pub(crate) async fn create(store: &Store, report: &NewReport) -> StoreResult<Report> {
    let details = validate::report_details(&report.details)?;
    if let Some(token) = &report.review_token {
        if !REVIEW_TOKEN_LENS.contains(&token.token.len()) {
            return Err(StoreError::Invalid(InvalidValue("review token")));
        }
        if !matches!(
            report.target,
            ReportTarget::Paste(_) | ReportTarget::Comment(_) | ReportTarget::Photo(..)
        ) {
            return Err(StoreError::Invalid(InvalidValue("review token")));
        }
    }
    if matches!(
        report.target,
        ReportTarget::Paste(_)
            | ReportTarget::Comment(_)
            | ReportTarget::Collection(_)
            | ReportTarget::Photo(..)
    ) && matches!(
        report.reason,
        ReportReason::Impersonation | ReportReason::Inappropriate
    ) {
        return Err(StoreError::Invalid(InvalidValue("report reason")));
    }
    let mut tx = store.begin().await?;
    let target = resolve_target(&mut tx, report).await?;
    let mut public = false;
    if let Some(paste_id) = &target.paste {
        let row = fetch_row(&mut tx, pastes::SELECT_BY_ID, paste_id).await?;
        if row.gone_or_deleted() {
            return Err(gone_row(&row));
        }
        if report.review_token.is_some() && !row.encrypted {
            return Err(StoreError::Invalid(InvalidValue("review token")));
        }
        public = row.public();
    }
    let (reporter_id, anonymous_ip) = match report.reporter {
        Reporter::User(user) => (Some(user.0), None),
        Reporter::Anonymous(ip) => (None, Some(ip.0)),
    };
    let id = report
        .review_token
        .as_ref()
        .map_or_else(Uuid::now_v7, |token| token.report_id);
    let sealed = seal_report(&store.keys, &mut tx, id, details, None).await?;
    let review = match &report.review_token {
        Some(token) => Some(seal_review_token(&store.keys, &mut tx, id, &token.token).await?),
        None => None,
    };
    let inserted = sqlx::query_as::<_, ReportRow>(INSERT)
        .bind(id)
        .bind(target.paste.as_ref().map(PasteId::as_str))
        .bind(target.comment)
        .bind(target.collection.as_ref().map(CollectionId::as_str))
        .bind(report.reason.as_str())
        .bind(reporter_id)
        .bind(anonymous_ip)
        .bind(review.as_deref())
        .bind(sealed.details)
        .bind(target.user)
        .bind(target.att.map(|att| att.to_vec()))
        .fetch_one(&mut *tx)
        .await;
    match inserted {
        Ok(row) => {
            let created = opened_report(&store.keys, row).await?;
            if let Some(paste_id) = &target.paste {
                channel::append_paste(&mut tx, paste_id.as_str(), public, FeedCause::Report)
                    .await?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(created)
        }
        Err(error)
            if db::unique_violation(
                &error,
                &[
                    "reports_open_user",
                    "reports_open_ip",
                    "reports_open_collection_user",
                    "reports_open_collection_ip",
                    "reports_open_target_user",
                    "reports_open_target_ip",
                ],
            ) =>
        {
            Err(StoreError::Conflict("duplicate_report"))
        }
        Err(error) if db::unique_violation(&error, &["reports_pkey"]) => {
            Err(StoreError::Invalid(InvalidValue("report id")))
        }
        Err(error) => Err(db::db(error)),
    }
}

pub(crate) async fn get(store: &Store, id: Uuid) -> StoreResult<Report> {
    let mut conn = store.acquire().await?;
    let row = sqlx::query_as::<_, ReportRow>(SELECT_BY_ID)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    opened_report(&store.keys, row).await
}

pub(crate) async fn list(
    store: &Store,
    status: Option<ReportStatus>,
    target: Option<&str>,
    page: &PageRequest,
) -> StoreResult<Page<Report>> {
    if target.is_some_and(|kind| !ReportTarget::KINDS.contains(&kind)) {
        return Err(StoreError::Invalid(InvalidValue("report target")));
    }
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let sql = match status {
        None => LIST_ANY,
        Some(ReportStatus::Open) => LIST_OPEN,
        Some(ReportStatus::Resolved) => LIST_RESOLVED,
        Some(ReportStatus::Dismissed) => LIST_DISMISSED,
    };
    let mut conn = store.acquire().await?;
    let rows: Vec<ReportRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .bind(target)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(db::page(reports(&store.keys, rows).await?, limit, |r| {
        uuid_keyset(r.created_at, r.id)
    }))
}

pub(crate) async fn for_paste(store: &Store, paste_id: &PasteId) -> StoreResult<Vec<Report>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<ReportRow> = sqlx::query_as(FOR_PASTE)
        .bind(paste_id.as_str())
        .bind(FOR_PASTE_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    reports(&store.keys, rows).await
}

pub(crate) async fn for_collection(store: &Store, id: &CollectionId) -> StoreResult<Vec<Report>> {
    let mut conn = store.acquire().await?;
    let rows: Vec<ReportRow> = sqlx::query_as(FOR_COLLECTION)
        .bind(id.as_str())
        .bind(FOR_PASTE_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    reports(&store.keys, rows).await
}

async fn seal_review_token(
    keys: &Keys,
    conn: &mut PgConnection,
    id: Uuid,
    token: &[u8],
) -> StoreResult<Vec<u8>> {
    let row = id.hyphenated().to_string();
    let dek = keys
        .object_key_or_create(conn, Domain::REPORT, &row)
        .await?;
    seal_bytes(
        &dek,
        SealPurpose::REVIEW_TOKEN,
        &report_binding("review_token", &row),
        token,
    )
}

pub(crate) async fn reveal_review_token(
    store: &Store,
    id: Uuid,
    actor: &ModActor,
) -> StoreResult<Option<Zeroizing<Vec<u8>>>> {
    validate::staff(actor)?;
    let mut tx = store.begin().await?;
    let row: Option<(Option<String>, Option<Vec<u8>>)> = sqlx::query_as(REVIEW_TOKEN)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let (paste_id, sealed) = row.ok_or(StoreError::NotFound)?;
    let Some(sealed) = sealed else {
        return Ok(None);
    };
    let target = id.hyphenated().to_string();
    let dek = store
        .keys
        .object_key(&mut tx, Domain::REPORT, &target)
        .await?
        .ok_or_else(|| db::corrupt_row("report key"))?;
    let token = Zeroizing::new(open_bytes(
        &dek,
        SealPurpose::REVIEW_TOKEN,
        &report_binding("review_token", &target),
        &sealed,
    )?);
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "report.review_token",
            target_type: "report",
            target_id: &target,
            reason: "",
            details: json!({"paste_id": paste_id}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(Some(token))
}

pub(crate) async fn resolve(
    store: &Store,
    id: Uuid,
    status: ReportStatus,
    note: &str,
    actor: &ModActor,
) -> StoreResult<Report> {
    validate::staff(actor)?;
    let action = match status {
        ReportStatus::Resolved => "report.resolve",
        ReportStatus::Dismissed => "report.dismiss",
        ReportStatus::Open => return Err(StoreError::Invalid(InvalidValue("report status"))),
    };
    let note = validate::note(note)?;
    let mut tx = store.begin().await?;
    let current = sqlx::query_as::<_, ReportRow>(LOCK_BY_ID)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    let current = opened_report(&store.keys, current).await?;
    if current.status != ReportStatus::Open {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let sealed = seal_report(&store.keys, &mut tx, id, "", note).await?;
    let resolved = sqlx::query_as::<_, ReportRow>(RESOLVE)
        .bind(id)
        .bind(status.as_str())
        .bind(actor.id.0)
        .bind(sealed.resolution)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let report = opened_report(&store.keys, resolved).await?;
    if let Some(paste_id) = &report.paste_id {
        let visibility: Option<String> = sqlx::query_scalar(crate::flags::PASTE_VISIBILITY)
            .bind(paste_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db::db)?;
        channel::append_paste(
            &mut tx,
            paste_id.as_str(),
            visibility.as_deref() == Some("public"),
            FeedCause::Report,
        )
        .await?;
    }
    let target = id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action,
            target_type: "report",
            target_id: &target,
            reason: note.unwrap_or(""),
            details: json!({
                "paste_id": report.paste_id.as_ref().map(PasteId::as_str),
                "collection_id": report.collection_id.as_ref().map(CollectionId::as_str),
                "comment_id": match report.target {
                    ReportTarget::Comment(comment) => Some(comment.hyphenated().to_string()),
                    _ => None,
                },
                "target": report.target.kind(),
                "review_token_erased": current.has_review_token,
                "reason": report.reason.as_str(),
                "status": status.as_str(),
            }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(report)
}
