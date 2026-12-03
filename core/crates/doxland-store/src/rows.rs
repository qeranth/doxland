use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::db::corrupt_row;
use crate::error::StoreResult;
use crate::keys::{Keys, open_text};
use crate::types::{
    ApiKey, Ban, BanSubject, BlobHash, BlockedHash, CollectionId, Comment, CommentStatus, Dir,
    Display, EventType, FlagStatus, FlagType, ForkRef, ForkSource, GRACE_WINDOW, HashKind, IpHash,
    Keyset, Kind, Lang, OutboxEvent, PasteId, PasteMeta, PasteStatus, Purpose, Report,
    ReportReason, ReportStatus, ReportTarget, RevisionChange, ScanFlag, Severity, TombstoneReason,
    UserId, Username, Visibility,
};

macro_rules! effective_display {
    ($alias:literal) => {
        concat!(
            "CASE WHEN ",
            $alias,
            ".display = 'auto' AND ",
            $alias,
            ".syntax <> 'text' AND NOT ",
            $alias,
            ".syntax_detected THEN 'code' ELSE ",
            $alias,
            ".display END AS display"
        )
    };
}
pub(crate) use effective_display;

macro_rules! paste_columns {
    () => {
        concat!(
            "p.id, p.owner_id, p.owner_name, p.title, p.syntax, ",
            $crate::rows::effective_display!("p"),
            ", p.kind, p.lang, p.dir, p.visibility, p.status, \
         p.tombstone_reason, p.encrypted, p.burn_after_read, \
         p.comments_enabled, p.size_bytes, \
         p.line_count, p.views, p.comment_count, \
         EXISTS (SELECT 1 FROM pins pin WHERE pin.paste_id = p.id) AS pinned, \
         p.blob_hash, p.created_at, p.expires_at, p.status_changed_at, \
         (p.expires_at IS NOT NULL AND p.expires_at <= now()) AS expired, \
         p.revision, p.updated_at, p.revision_changes, p.revision_message, p.revision_e2e, \
         p.syntax_detected, p.forked_from, p.forked_from_rev, p.max_views, p.views_consumed, \
         p.consumed_at, p.purpose, \
         (p.consumed_at IS NOT NULL AND p.consumed_at <= now() - interval '60 seconds') \
         AS consumed_gone, \
         CASE WHEN p.forked_from IS NOT NULL THEN COALESCE((SELECT CASE \
         WHEN fs.status = 'deleted' OR (fs.expires_at IS NOT NULL AND fs.expires_at <= now()) \
         OR (fs.consumed_at IS NOT NULL AND fs.consumed_at <= now() - interval '60 seconds') \
         THEN 0::int2 WHEN fs.status = 'active' AND fs.visibility = 'public' \
         AND fs.consumed_at IS NULL THEN 2::int2 ELSE 1::int2 END \
         FROM pastes fs WHERE fs.id = p.forked_from), 0::int2) END AS fork_state, \
         CASE WHEN p.forked_from IS NOT NULL THEN (SELECT fo.owner_id FROM pastes fo \
         WHERE fo.id = p.forked_from) END AS fork_owner, p.title_sealed, p.message_sealed, \
         p.e2e_sealed, p.e2e_root, p.photo_count, (SELECT pk.wrapped FROM object_keys pk \
         WHERE pk.domain = 1 AND pk.ref = p.id) AS key_wrapped"
        )
    };
}
pub(crate) use paste_columns;

macro_rules! listable {
    ($alias:literal) => {
        concat!(
            $alias,
            ".status = 'active' AND ",
            $alias,
            ".visibility = 'public' AND (",
            $alias,
            ".expires_at IS NULL OR ",
            $alias,
            ".expires_at > now()) AND ",
            $alias,
            ".consumed_at IS NULL"
        )
    };
}
pub(crate) use listable;

macro_rules! live {
    ($alias:literal) => {
        concat!(
            $alias,
            ".status <> 'deleted' AND (",
            $alias,
            ".expires_at IS NULL OR ",
            $alias,
            ".expires_at > now()) AND (",
            $alias,
            ".consumed_at IS NULL OR ",
            $alias,
            ".consumed_at > now() - interval '60 seconds')"
        )
    };
}
pub(crate) use live;

macro_rules! comment_columns {
    () => {
        "c.id, c.paste_id, c.author_id, c.author_name, c.body, c.envelope, c.status, c.created_at, \
         c.body_sealed, c.envelope_sealed, (SELECT ck.wrapped FROM object_keys ck \
         WHERE ck.domain = 1 AND ck.ref = c.paste_id) AS key_wrapped"
    };
}
pub(crate) use comment_columns;

macro_rules! report_columns {
    () => {
        "r.id, r.paste_id, r.comment_id, r.collection_id, r.reason, r.details, r.reporter_id, \
         r.status, r.created_at, r.resolved_at, r.resolved_by, r.resolution_note, \
         (r.review_token_sealed IS NOT NULL) AS has_review_token, r.details_sealed, \
         r.resolution_sealed, r.target_user_id, r.att_id, r.conv_id, r.crew_id, r.group_id, \
         (SELECT rk.wrapped FROM object_keys rk \
         WHERE rk.domain = 2 AND rk.ref = r.id::text) AS key_wrapped"
    };
}
pub(crate) use report_columns;

macro_rules! flag_columns {
    () => {
        "f.id, f.paste_id, f.blob_hash, f.flag_type, f.severity, f.detector, f.summary, \
         f.evidence, f.status, f.created_at, f.resolved_at, f.resolved_by, f.resolution_note, \
         f.summary_sealed, f.evidence_sealed, f.resolution_sealed, (SELECT fk.wrapped \
         FROM object_keys fk WHERE fk.domain = 1 AND fk.ref = f.paste_id) AS key_wrapped"
    };
}
pub(crate) use flag_columns;

macro_rules! blocked_columns {
    () => {
        "bh.id, bh.kind, bh.hash, bh.reason, bh.source_paste, bh.created_by, bh.created_at, \
         bh.reason_sealed, (SELECT bk.wrapped FROM object_keys bk \
         WHERE bk.domain = 7 AND bk.ref = bh.id::text) AS key_wrapped"
    };
}
pub(crate) use blocked_columns;

macro_rules! api_key_columns {
    () => {
        "k.id, k.owner_id, k.owner_name, k.name, k.prefix, k.created_at, k.last_used_at, \
         k.revoked_at, k.name_sealed, (SELECT ak.wrapped FROM object_keys ak \
         WHERE ak.domain = 9 AND ak.ref = k.owner_id::text) AS key_wrapped"
    };
}
pub(crate) use api_key_columns;

macro_rules! ban_columns {
    () => {
        "ba.id, ba.kind, ba.subject, ba.reason, ba.created_by, ba.created_at, ba.expires_at, \
         ba.lifted_at, ba.lifted_by, ba.reason_sealed, (SELECT bk.wrapped FROM object_keys bk \
         WHERE bk.domain = 6 AND bk.ref = ba.id::text) AS key_wrapped"
    };
}
pub(crate) use ban_columns;

fn parsed<T, E>(value: Result<T, E>, what: &'static str) -> StoreResult<T> {
    value.map_err(|_| corrupt_row(what))
}

#[derive(sqlx::FromRow)]
pub(crate) struct PasteRow {
    pub(crate) id: String,
    pub(crate) owner_id: Option<Uuid>,
    pub(crate) owner_name: Option<String>,
    pub(crate) title: String,
    pub(crate) syntax: String,
    pub(crate) display: String,
    pub(crate) kind: Option<String>,
    pub(crate) lang: Option<String>,
    pub(crate) dir: Option<String>,
    pub(crate) visibility: String,
    pub(crate) status: String,
    pub(crate) tombstone_reason: Option<String>,
    pub(crate) encrypted: bool,
    pub(crate) burn_after_read: bool,
    pub(crate) comments_enabled: bool,
    pub(crate) size_bytes: i32,
    pub(crate) line_count: i32,
    pub(crate) views: i64,
    pub(crate) comment_count: i32,
    pub(crate) pinned: bool,
    pub(crate) blob_hash: Option<[u8; 32]>,
    pub(crate) created_at: OffsetDateTime,
    pub(crate) expires_at: Option<OffsetDateTime>,
    pub(crate) status_changed_at: Option<OffsetDateTime>,
    pub(crate) expired: bool,
    pub(crate) revision: i32,
    pub(crate) updated_at: Option<OffsetDateTime>,
    pub(crate) revision_changes: Vec<String>,
    pub(crate) revision_message: String,
    pub(crate) revision_e2e: Option<Value>,
    pub(crate) syntax_detected: bool,
    pub(crate) forked_from: Option<String>,
    pub(crate) forked_from_rev: Option<i32>,
    pub(crate) max_views: Option<i32>,
    pub(crate) views_consumed: i32,
    pub(crate) consumed_at: Option<OffsetDateTime>,
    pub(crate) purpose: Option<String>,
    pub(crate) consumed_gone: bool,
    pub(crate) fork_state: Option<i16>,
    pub(crate) fork_owner: Option<Uuid>,
    pub(crate) title_sealed: Option<Vec<u8>>,
    pub(crate) message_sealed: Option<Vec<u8>>,
    pub(crate) e2e_sealed: Option<Vec<u8>>,
    pub(crate) e2e_root: Option<[u8; 32]>,
    pub(crate) photo_count: i16,
    pub(crate) key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    pub(crate) dek: Option<DataKey>,
}

pub(crate) fn changes(values: &[String]) -> StoreResult<Vec<RevisionChange>> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(parsed(RevisionChange::parse(value), "revision changes")?);
    }
    out.sort_by_key(|change| RevisionChange::ALL.iter().position(|c| c == change));
    out.dedup();
    Ok(out)
}

pub(crate) fn optional<T>(
    value: Option<&str>,
    parse: impl Fn(&str) -> Result<T, crate::types::InvalidValue>,
    what: &'static str,
) -> StoreResult<Option<T>> {
    value.map(|text| parsed(parse(text), what)).transpose()
}

pub(crate) const PASTES_TABLE: &str = "core.pastes";

pub(crate) fn paste_binding<'a>(column: &'a str, id: &'a str, version: u32) -> Binding<'a> {
    Binding::new(PASTES_TABLE, column, id, version)
}

pub(crate) fn sealed_e2e(
    dek: Option<&DataKey>,
    binding: &Binding<'_>,
    sealed: Option<&[u8]>,
    plain: Option<Value>,
) -> StoreResult<Option<Value>> {
    if sealed.is_none() {
        return Ok(plain);
    }
    let text = open_text(dek, SealPurpose::E2E_META, binding, sealed)?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| corrupt_row("e2e object"))
}

pub(crate) fn e2e_object(
    value: Option<Value>,
) -> StoreResult<Option<serde_json::Map<String, Value>>> {
    match value {
        None => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(corrupt_row("e2e object")),
    }
}

impl PasteRow {
    pub(crate) fn parsed_display(&self) -> StoreResult<Display> {
        parsed(Display::parse(&self.display), "display")
    }

    pub(crate) fn stored_status(&self) -> StoreResult<PasteStatus> {
        parsed(PasteStatus::parse(&self.status), "paste status")
    }

    pub(crate) fn stored(&self) -> bool {
        self.status != PasteStatus::Deleted.as_str()
    }

    pub(crate) fn consumed_end(&self) -> Option<OffsetDateTime> {
        self.consumed_at.map(|at| at + GRACE_WINDOW)
    }

    pub(crate) fn lazy_tombstone(&self) -> Option<(TombstoneReason, Option<OffsetDateTime>)> {
        if !self.stored() {
            return None;
        }
        let consumed = self.consumed_gone.then(|| self.consumed_end()).flatten();
        let consumed_reason = if self.burn_after_read {
            TombstoneReason::Burned
        } else {
            TombstoneReason::ViewLimit
        };
        match (self.expired, consumed) {
            (true, Some(end)) if self.expires_at.is_some_and(|at| at < end) => {
                Some((TombstoneReason::Expired, self.expires_at))
            }
            (_, Some(end)) => Some((consumed_reason, Some(end))),
            (true, None) => Some((TombstoneReason::Expired, self.expires_at)),
            (false, None) => None,
        }
    }

    pub(crate) fn gone_reason(&self) -> Option<TombstoneReason> {
        if let Some((reason, _)) = self.lazy_tombstone() {
            return Some(reason);
        }
        if self.stored() {
            return None;
        }
        Some(
            self.tombstone_reason
                .as_deref()
                .and_then(|reason| TombstoneReason::parse(reason).ok())
                .unwrap_or(TombstoneReason::Expired),
        )
    }

    pub(crate) fn live_gone(&self) -> bool {
        self.lazy_tombstone().is_some()
    }

    pub(crate) fn gone_or_deleted(&self) -> bool {
        !self.stored() || self.live_gone()
    }

    pub(crate) fn ephemeral(&self) -> bool {
        self.burn_after_read || self.max_views.is_some()
    }

    pub(crate) fn listable(&self) -> bool {
        self.status == PasteStatus::Active.as_str()
            && self.visibility == Visibility::Public.as_str()
            && self.consumed_at.is_none()
            && !self.live_gone()
    }

    pub(crate) fn is_bio(&self) -> bool {
        self.purpose.is_some()
    }

    pub(crate) fn public(&self) -> bool {
        self.visibility == Visibility::Public.as_str()
    }

    fn fork(&self) -> StoreResult<(Option<ForkRef>, Option<ForkSource>)> {
        let (Some(id), Some(revision)) = (self.forked_from.as_deref(), self.forked_from_rev) else {
            return Ok((None, None));
        };
        let source = ForkSource {
            live: self.fork_state.unwrap_or(0) > 0,
            listable: self.fork_state == Some(2),
            owner_id: self.fork_owner.map(UserId),
        };
        Ok((
            Some(ForkRef {
                paste_id: parsed(PasteId::parse(id), "forked from")?,
                revision,
            }),
            Some(source),
        ))
    }

    fn sealed(&self) -> bool {
        self.title_sealed.is_some() || self.message_sealed.is_some() || self.e2e_sealed.is_some()
    }

    fn version(&self) -> StoreResult<u32> {
        u32::try_from(self.revision).map_err(|_| corrupt_row("revision"))
    }

    pub(crate) fn opened_title(&self) -> StoreResult<String> {
        if self.title_sealed.is_none() {
            return Ok(self.title.clone());
        }
        open_text(
            self.dek.as_ref(),
            SealPurpose::TITLE,
            &paste_binding("title", &self.id, self.version()?),
            self.title_sealed.as_deref(),
        )
    }

    pub(crate) fn opened_message(&self) -> StoreResult<String> {
        if self.message_sealed.is_none() {
            return Ok(self.revision_message.clone());
        }
        open_text(
            self.dek.as_ref(),
            SealPurpose::REVISION_MESSAGE,
            &paste_binding("revision_message", &self.id, self.version()?),
            self.message_sealed.as_deref(),
        )
    }

    pub(crate) fn opened_e2e(&self) -> StoreResult<Option<Value>> {
        sealed_e2e(
            self.dek.as_ref(),
            &paste_binding("revision_e2e", &self.id, self.version()?),
            self.e2e_sealed.as_deref(),
            self.revision_e2e.clone(),
        )
    }

    pub(crate) fn into_meta(self) -> StoreResult<PasteMeta> {
        let title = self.opened_title()?;
        let revision_message = self.opened_message()?;
        let revision_e2e = self.opened_e2e()?;
        let owner_id = self.owner_id.map(UserId);
        let owner_name = match self.owner_name.as_deref() {
            Some(name) => Some(parsed(Username::parse(name), "owner name")?),
            None => None,
        };
        let tombstone_reason = match self.tombstone_reason.as_deref() {
            Some(reason) => Some(parsed(TombstoneReason::parse(reason), "tombstone reason")?),
            None => None,
        };
        let status = self.stored_status()?;
        let lazy = self.lazy_tombstone();
        let (forked_from, fork_source) = self.fork()?;
        let meta = PasteMeta {
            id: parsed(PasteId::parse(&self.id), "paste id")?,
            owner_id,
            owner_name,
            display: self.parsed_display()?,
            kind: optional(self.kind.as_deref(), Kind::parse, "kind")?,
            lang: optional(self.lang.as_deref(), Lang::parse, "language")?,
            dir: optional(self.dir.as_deref(), Dir::parse, "direction")?,
            title,
            syntax: self.syntax,
            visibility: parsed(Visibility::parse(&self.visibility), "visibility")?,
            status,
            tombstone_reason,
            encrypted: self.encrypted,
            burn_after_read: self.burn_after_read,
            has_password: false,
            comments_enabled: self.comments_enabled,
            size_bytes: self.size_bytes,
            line_count: self.line_count,
            views: self.views,
            comment_count: self.comment_count,
            pinned: self.pinned,
            blob_hash: self.blob_hash.map(BlobHash),
            created_at: self.created_at,
            expires_at: self.expires_at,
            status_changed_at: self.status_changed_at,
            revision: self.revision,
            updated_at: self.updated_at,
            revision_changes: changes(&self.revision_changes)?,
            revision_message,
            revision_e2e: e2e_object(revision_e2e)?,
            syntax_detected: self.syntax_detected,
            forked_from,
            fork_source,
            max_views: self.max_views,
            views_consumed: self.views_consumed,
            consumed_at: self.consumed_at,
            purpose: optional(self.purpose.as_deref(), Purpose::parse, "purpose")?,
            e2e_root: self.e2e_root,
            photo_count: self.photo_count,
        };
        match lazy {
            Some((reason, at)) => Ok(PasteMeta {
                title: String::new(),
                kind: None,
                lang: None,
                dir: None,
                status: PasteStatus::Deleted,
                tombstone_reason: Some(reason),
                size_bytes: 0,
                line_count: 0,
                pinned: false,
                blob_hash: None,
                status_changed_at: at,
                revision_message: String::new(),
                revision_e2e: None,
                consumed_at: None,
                e2e_root: None,
                photo_count: 0,
                ..meta
            }),
            None => Ok(meta),
        }
    }
}

pub(crate) fn paste_metas(rows: Vec<PasteRow>) -> StoreResult<Vec<PasteMeta>> {
    rows.into_iter().map(PasteRow::into_meta).collect()
}

pub(crate) async fn unlock_all<'a>(
    keys: &Keys,
    rows: impl IntoIterator<Item = &'a mut PasteRow>,
) -> StoreResult<()> {
    let mut locked: Vec<&'a mut PasteRow> = rows
        .into_iter()
        .filter(|row| row.dek.is_none() && row.sealed() && row.key_wrapped.is_some())
        .collect();
    if locked.is_empty() {
        return Ok(());
    }
    let found = {
        let items: Vec<(Domain, &str, &[u8])> = locked
            .iter()
            .filter_map(|row| {
                row.key_wrapped
                    .as_deref()
                    .map(|wrapped| (Domain::PASTE, row.id.as_str(), wrapped))
            })
            .collect();
        keys.unwrap_many(&items).await?
    };
    for (row, key) in locked.iter_mut().zip(found) {
        row.dek = Some(key);
    }
    Ok(())
}

pub(crate) async fn unlock(keys: &Keys, rows: &mut [PasteRow]) -> StoreResult<()> {
    unlock_all(keys, rows.iter_mut()).await
}

pub(crate) async fn meta(keys: &Keys, mut row: PasteRow) -> StoreResult<PasteMeta> {
    unlock(keys, std::slice::from_mut(&mut row)).await?;
    row.into_meta()
}

pub(crate) async fn metas(keys: &Keys, mut rows: Vec<PasteRow>) -> StoreResult<Vec<PasteMeta>> {
    unlock(keys, &mut rows).await?;
    paste_metas(rows)
}

pub(crate) fn paste_keyset(meta: &PasteMeta) -> Keyset {
    Keyset {
        at: meta.created_at,
        id: meta.id.as_str().to_owned(),
    }
}

pub(crate) fn uuid_keyset(at: OffsetDateTime, id: Uuid) -> Keyset {
    Keyset {
        at,
        id: id.hyphenated().to_string(),
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct CommentRow {
    id: Uuid,
    paste_id: String,
    author_id: Uuid,
    author_name: String,
    body: String,
    envelope: Option<String>,
    status: String,
    created_at: OffsetDateTime,
    body_sealed: Option<Vec<u8>>,
    envelope_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

pub(crate) const COMMENTS_TABLE: &str = "core.comments";

pub(crate) struct SealedComment {
    pub(crate) body: Option<Vec<u8>>,
    pub(crate) envelope: Option<Vec<u8>>,
}

pub(crate) async fn seal_comment(
    keys: &Keys,
    conn: &mut sqlx::PgConnection,
    paste_id: &str,
    comment_id: Uuid,
    body: &str,
    envelope: Option<&str>,
) -> StoreResult<SealedComment> {
    let dek = keys
        .object_key_or_create(conn, Domain::PASTE, paste_id)
        .await?;
    let row = comment_id.hyphenated().to_string();
    Ok(SealedComment {
        body: crate::keys::seal_text(
            &dek,
            SealPurpose::COMMENT,
            &Binding::new(COMMENTS_TABLE, "body", &row, 0),
            body,
        )?,
        envelope: match envelope {
            Some(text) => crate::keys::seal_text(
                &dek,
                SealPurpose::COMMENT_ENVELOPE,
                &Binding::new(COMMENTS_TABLE, "envelope", &row, 0),
                text,
            )?,
            None => None,
        },
    })
}

pub(crate) async fn unlock_comments(keys: &Keys, rows: &mut [CommentRow]) -> StoreResult<()> {
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.dek.is_none()
            && (row.body_sealed.is_some() || row.envelope_sealed.is_some())
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::PASTE, row.paste_id.as_str(), wrapped));
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    let keys = keys.unwrap_many(&items).await?;
    for (index, key) in wanted.into_iter().zip(keys) {
        rows[index].dek = Some(key);
    }
    Ok(())
}

impl CommentRow {
    pub(crate) fn into_comment(self) -> StoreResult<Comment> {
        let row = self.id.hyphenated().to_string();
        let body = if self.body_sealed.is_some() {
            open_text(
                self.dek.as_ref(),
                SealPurpose::COMMENT,
                &Binding::new(COMMENTS_TABLE, "body", &row, 0),
                self.body_sealed.as_deref(),
            )?
        } else {
            self.body
        };
        let envelope = if self.envelope_sealed.is_some() {
            Some(open_text(
                self.dek.as_ref(),
                SealPurpose::COMMENT_ENVELOPE,
                &Binding::new(COMMENTS_TABLE, "envelope", &row, 0),
                self.envelope_sealed.as_deref(),
            )?)
        } else {
            self.envelope
        };
        Ok(Comment {
            id: self.id,
            paste_id: parsed(PasteId::parse(&self.paste_id), "paste id")?,
            author_id: UserId(self.author_id),
            author_name: parsed(Username::parse(&self.author_name), "author name")?,
            body,
            envelope,
            status: parsed(CommentStatus::parse(&self.status), "comment status")?,
            created_at: self.created_at,
        })
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct ReportRow {
    id: Uuid,
    paste_id: Option<String>,
    comment_id: Option<Uuid>,
    collection_id: Option<String>,
    reason: String,
    details: String,
    reporter_id: Option<Uuid>,
    status: String,
    created_at: OffsetDateTime,
    resolved_at: Option<OffsetDateTime>,
    resolved_by: Option<Uuid>,
    resolution_note: Option<String>,
    has_review_token: bool,
    details_sealed: Option<Vec<u8>>,
    resolution_sealed: Option<Vec<u8>>,
    target_user_id: Option<Uuid>,
    att_id: Option<Vec<u8>>,
    conv_id: Option<Uuid>,
    crew_id: Option<Uuid>,
    group_id: Option<Uuid>,
    key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

pub(crate) const REPORTS_TABLE: &str = "core.reports";

pub(crate) fn report_binding<'a>(column: &'static str, row: &'a str) -> Binding<'a> {
    let version = u32::from(column == "resolution_note");
    Binding::new(REPORTS_TABLE, column, row, version)
}

pub(crate) struct SealedReport {
    pub(crate) details: Option<Vec<u8>>,
    pub(crate) resolution: Option<Vec<u8>>,
}

pub(crate) async fn seal_report(
    keys: &Keys,
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    details: &str,
    resolution: Option<&str>,
) -> StoreResult<SealedReport> {
    let row = id.hyphenated().to_string();
    let dek = keys
        .object_key_or_create(conn, Domain::REPORT, &row)
        .await?;
    Ok(SealedReport {
        details: crate::keys::seal_text(
            &dek,
            SealPurpose::REPORT_DETAILS,
            &report_binding("details", &row),
            details,
        )?,
        resolution: match resolution {
            Some(note) => crate::keys::seal_text(
                &dek,
                SealPurpose::REPORT_RESOLUTION,
                &report_binding("resolution_note", &row),
                note,
            )?,
            None => None,
        },
    })
}

pub(crate) async fn unlock_reports(keys: &Keys, rows: &mut [ReportRow]) -> StoreResult<()> {
    let refs: Vec<String> = rows
        .iter()
        .map(|row| row.id.hyphenated().to_string())
        .collect();
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.dek.is_none()
            && (row.details_sealed.is_some() || row.resolution_sealed.is_some())
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::REPORT, refs[index].as_str(), wrapped));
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

pub(crate) async fn opened_report(keys: &Keys, row: ReportRow) -> StoreResult<Report> {
    let mut rows = [row];
    unlock_reports(keys, &mut rows).await?;
    let [row] = rows;
    row.into_report()
}

impl ReportRow {
    pub(crate) fn into_report(self) -> StoreResult<Report> {
        let row = self.id.hyphenated().to_string();
        let details = if self.details_sealed.is_some() {
            open_text(
                self.dek.as_ref(),
                SealPurpose::REPORT_DETAILS,
                &report_binding("details", &row),
                self.details_sealed.as_deref(),
            )?
        } else {
            self.details
        };
        let resolution_note = if self.resolution_sealed.is_some() {
            Some(open_text(
                self.dek.as_ref(),
                SealPurpose::REPORT_RESOLUTION,
                &report_binding("resolution_note", &row),
                self.resolution_sealed.as_deref(),
            )?)
        } else {
            self.resolution_note
        };
        let paste_id = match self.paste_id.as_deref() {
            Some(id) => Some(parsed(PasteId::parse(id), "paste id")?),
            None => None,
        };
        let collection_id = match self.collection_id.as_deref() {
            Some(id) => Some(parsed(CollectionId::parse(id), "collection id")?),
            None => None,
        };
        let att: Option<[u8; 16]> = match self.att_id.as_deref() {
            Some(bytes) => Some(
                bytes
                    .try_into()
                    .map_err(|_| corrupt_row("report photo id"))?,
            ),
            None => None,
        };
        let others = (
            self.target_user_id,
            self.conv_id,
            self.crew_id,
            self.group_id,
        );
        let target = match (&paste_id, self.comment_id, att, &collection_id, others) {
            (Some(_), Some(comment), None, None, (None, None, None, None)) => {
                ReportTarget::Comment(comment)
            }
            (Some(paste), None, Some(att), None, (None, None, None, None)) => {
                ReportTarget::Photo(paste.clone(), att)
            }
            (Some(paste), None, None, None, (None, None, None, None)) => {
                ReportTarget::Paste(paste.clone())
            }
            (None, None, None, Some(collection), (None, None, None, None)) => {
                ReportTarget::Collection(collection.clone())
            }
            (None, None, None, None, (Some(user), None, None, None)) => {
                ReportTarget::User(UserId(user))
            }
            (None, None, None, None, (None, Some(conv), None, None)) => {
                ReportTarget::Conversation(conv)
            }
            (None, None, None, None, (None, None, Some(crew), None)) => ReportTarget::Crew(crew),
            (None, None, None, None, (None, None, None, Some(group))) => ReportTarget::Group(group),
            _ => return Err(corrupt_row("report target")),
        };
        Ok(Report {
            id: self.id,
            target,
            paste_id,
            collection_id,
            reason: parsed(ReportReason::parse(&self.reason), "report reason")?,
            details,
            reporter_id: self.reporter_id.map(UserId),
            status: parsed(ReportStatus::parse(&self.status), "report status")?,
            created_at: self.created_at,
            resolved_at: self.resolved_at,
            resolved_by: self.resolved_by.map(UserId),
            resolution_note,
            has_review_token: self.has_review_token,
        })
    }
}

pub(crate) async fn reports(keys: &Keys, mut rows: Vec<ReportRow>) -> StoreResult<Vec<Report>> {
    unlock_reports(keys, &mut rows).await?;
    rows.into_iter().map(ReportRow::into_report).collect()
}

#[derive(sqlx::FromRow)]
pub(crate) struct FlagRow {
    id: Uuid,
    paste_id: String,
    blob_hash: [u8; 32],
    flag_type: String,
    severity: String,
    detector: String,
    summary: String,
    evidence: Value,
    status: String,
    created_at: OffsetDateTime,
    resolved_at: Option<OffsetDateTime>,
    resolved_by: Option<Uuid>,
    resolution_note: Option<String>,
    summary_sealed: Option<Vec<u8>>,
    evidence_sealed: Option<Vec<u8>>,
    resolution_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

fn flag_binding<'a>(column: &'a str, row: &'a str) -> Binding<'a> {
    let version = u32::from(column == "resolution_note");
    Binding::new("core.scan_flags", column, row, version)
}

pub(crate) fn seal_flag_texts(
    dek: &DataKey,
    id: Uuid,
    summary: &str,
    evidence: &Value,
) -> StoreResult<(Vec<u8>, Vec<u8>)> {
    let row = id.hyphenated().to_string();
    let summary = crate::keys::seal_text(
        dek,
        SealPurpose::FLAG,
        &flag_binding("summary", &row),
        summary,
    )?
    .ok_or_else(|| corrupt_row("flag summary"))?;
    let evidence = crate::keys::seal_text(
        dek,
        SealPurpose::FLAG,
        &flag_binding("evidence", &row),
        &evidence.to_string(),
    )?
    .ok_or_else(|| corrupt_row("flag evidence"))?;
    Ok((summary, evidence))
}

pub(crate) fn seal_flag_note(dek: &DataKey, id: Uuid, note: &str) -> StoreResult<Option<Vec<u8>>> {
    let row = id.hyphenated().to_string();
    crate::keys::seal_text(
        dek,
        SealPurpose::FLAG,
        &flag_binding("resolution_note", &row),
        note,
    )
}

pub(crate) async fn unlock_flags(keys: &Keys, rows: &mut [FlagRow]) -> StoreResult<()> {
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.dek.is_none()
            && (row.summary_sealed.is_some() || row.resolution_sealed.is_some())
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::PASTE, row.paste_id.as_str(), wrapped));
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

pub(crate) async fn opened_flag(keys: &Keys, row: FlagRow) -> StoreResult<ScanFlag> {
    let mut rows = [row];
    unlock_flags(keys, &mut rows).await?;
    let [row] = rows;
    row.into_flag()
}

impl FlagRow {
    fn opened(&self, column: &str, sealed: &[u8]) -> StoreResult<Option<String>> {
        let Some(dek) = self.dek.as_ref() else {
            return Ok(None);
        };
        let row = self.id.hyphenated().to_string();
        open_text(
            Some(dek),
            SealPurpose::FLAG,
            &flag_binding(column, &row),
            Some(sealed),
        )
        .map(Some)
    }

    pub(crate) fn into_flag(mut self) -> StoreResult<ScanFlag> {
        if let Some(sealed) = self.summary_sealed.take() {
            self.summary = self.opened("summary", &sealed)?.unwrap_or_default();
        }
        if let Some(sealed) = self.evidence_sealed.take() {
            self.evidence = match self.opened("evidence", &sealed)? {
                Some(text) => {
                    serde_json::from_str(&text).map_err(|_| corrupt_row("flag evidence"))?
                }
                None => Value::Array(Vec::new()),
            };
        }
        if let Some(sealed) = self.resolution_sealed.take() {
            self.resolution_note = self.opened("resolution_note", &sealed)?;
        }
        Ok(ScanFlag {
            id: self.id,
            paste_id: parsed(PasteId::parse(&self.paste_id), "paste id")?,
            blob_hash: BlobHash(self.blob_hash),
            flag_type: parsed(FlagType::parse(&self.flag_type), "flag type")?,
            severity: parsed(Severity::parse(&self.severity), "severity")?,
            detector: self.detector,
            summary: self.summary,
            evidence: self.evidence,
            status: parsed(FlagStatus::parse(&self.status), "flag status")?,
            created_at: self.created_at,
            resolved_at: self.resolved_at,
            resolved_by: self.resolved_by.map(UserId),
            resolution_note: self.resolution_note,
        })
    }
}

pub(crate) async fn flags(keys: &Keys, mut rows: Vec<FlagRow>) -> StoreResult<Vec<ScanFlag>> {
    unlock_flags(keys, &mut rows).await?;
    rows.into_iter().map(FlagRow::into_flag).collect()
}

#[derive(sqlx::FromRow)]
pub(crate) struct BlockedRow {
    id: Uuid,
    kind: String,
    hash: [u8; 32],
    reason: String,
    source_paste: Option<String>,
    created_by: Uuid,
    created_at: OffsetDateTime,
    reason_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
}

pub(crate) const BLOCKLIST_TABLE: &str = "core.blocked_hashes";
pub(crate) const BANS_TABLE: &str = "core.banned_actors";

pub(crate) fn reason_binding<'a>(table: &'a str, row: &'a str) -> Binding<'a> {
    Binding::new(table, "reason", row, 0)
}

impl BlockedRow {
    pub(crate) async fn opened(mut self, keys: &Keys) -> StoreResult<BlockedHash> {
        if self.reason_sealed.is_some() {
            let row = self.id.hyphenated().to_string();
            self.reason = crate::keys::open_row_text(
                keys,
                Domain::BLOCKLIST,
                SealPurpose::BLOCK_REASON,
                &reason_binding(BLOCKLIST_TABLE, &row),
                self.reason_sealed.as_deref(),
                self.key_wrapped.as_deref(),
            )
            .await?;
        }
        self.into_blocked()
    }

    fn into_blocked(self) -> StoreResult<BlockedHash> {
        let source_paste = match self.source_paste.as_deref() {
            Some(id) => Some(parsed(PasteId::parse(id), "paste id")?),
            None => None,
        };
        Ok(BlockedHash {
            id: self.id,
            kind: parsed(HashKind::parse(&self.kind), "hash kind")?,
            hash: BlobHash(self.hash),
            reason: self.reason,
            source_paste,
            created_by: UserId(self.created_by),
            created_at: self.created_at,
        })
    }
}

pub(crate) async fn blocked(keys: &Keys, rows: Vec<BlockedRow>) -> StoreResult<Vec<BlockedHash>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.opened(keys).await?);
    }
    Ok(out)
}

#[derive(sqlx::FromRow)]
pub(crate) struct ApiKeyRow {
    id: Uuid,
    owner_id: Uuid,
    owner_name: String,
    name: String,
    prefix: String,
    created_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
    revoked_at: Option<OffsetDateTime>,
    name_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

pub(crate) const API_KEYS_TABLE: &str = "core.api_keys";

pub(crate) fn api_key_binding(row: &str) -> Binding<'_> {
    Binding::new(API_KEYS_TABLE, "name", row, 0)
}

pub(crate) async fn seal_api_key_name(
    keys: &Keys,
    conn: &mut sqlx::PgConnection,
    owner: Uuid,
    id: Uuid,
    name: &str,
) -> StoreResult<Option<Vec<u8>>> {
    let account = owner.hyphenated().to_string();
    let dek = keys
        .object_key_or_create(conn, Domain::ACCOUNT, &account)
        .await?;
    let row = id.hyphenated().to_string();
    crate::keys::seal_text(
        &dek,
        SealPurpose::API_KEY_NAME,
        &api_key_binding(&row),
        name,
    )
}

pub(crate) async fn opened_api_keys(
    keys: &Keys,
    mut rows: Vec<ApiKeyRow>,
) -> StoreResult<Vec<ApiKey>> {
    let refs: Vec<String> = rows
        .iter()
        .map(|row| row.owner_id.hyphenated().to_string())
        .collect();
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.name_sealed.is_some()
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::ACCOUNT, refs[index].as_str(), wrapped));
        }
    }
    if !items.is_empty() {
        let opened = keys.unwrap_many(&items).await?;
        for (index, key) in wanted.into_iter().zip(opened) {
            rows[index].dek = Some(key);
        }
    }
    rows.into_iter().map(ApiKeyRow::into_api_key).collect()
}

impl ApiKeyRow {
    pub(crate) fn into_api_key(self) -> StoreResult<ApiKey> {
        let name = if self.name_sealed.is_some() {
            let row = self.id.hyphenated().to_string();
            open_text(
                self.dek.as_ref(),
                SealPurpose::API_KEY_NAME,
                &api_key_binding(&row),
                self.name_sealed.as_deref(),
            )?
        } else {
            self.name
        };
        Ok(ApiKey {
            id: self.id,
            owner_id: UserId(self.owner_id),
            owner_name: parsed(Username::parse(&self.owner_name), "owner name")?,
            name,
            prefix: self.prefix,
            created_at: self.created_at,
            last_used_at: self.last_used_at,
            revoked_at: self.revoked_at,
        })
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct BanRow {
    id: Uuid,
    kind: String,
    subject: String,
    reason: String,
    created_by: Uuid,
    created_at: OffsetDateTime,
    expires_at: Option<OffsetDateTime>,
    lifted_at: Option<OffsetDateTime>,
    lifted_by: Option<Uuid>,
    reason_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
}

impl BanRow {
    pub(crate) async fn opened(mut self, keys: &Keys) -> StoreResult<Ban> {
        if self.reason_sealed.is_some() {
            let row = self.id.hyphenated().to_string();
            self.reason = crate::keys::open_row_text(
                keys,
                Domain::BAN,
                SealPurpose::BAN_REASON,
                &reason_binding(BANS_TABLE, &row),
                self.reason_sealed.as_deref(),
                self.key_wrapped.as_deref(),
            )
            .await?;
        }
        self.into_ban()
    }

    fn into_ban(self) -> StoreResult<Ban> {
        let subject = match self.kind.as_str() {
            "user" => BanSubject::User(UserId(parsed(
                crate::db::strict_uuid(&self.subject),
                "ban subject",
            )?)),
            "ip" => BanSubject::Ip(parsed(IpHash::from_hex(&self.subject), "ban subject")?),
            _ => return Err(corrupt_row("ban kind")),
        };
        Ok(Ban {
            id: self.id,
            subject,
            reason: self.reason,
            created_by: UserId(self.created_by),
            created_at: self.created_at,
            expires_at: self.expires_at,
            lifted_at: self.lifted_at,
            lifted_by: self.lifted_by.map(UserId),
        })
    }
}

pub(crate) async fn bans(keys: &Keys, rows: Vec<BanRow>) -> StoreResult<Vec<Ban>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(row.opened(keys).await?);
    }
    Ok(out)
}

pub(crate) fn ban_subject(subject: &BanSubject) -> (&'static str, String) {
    match subject {
        BanSubject::User(id) => ("user", id.0.hyphenated().to_string()),
        BanSubject::Ip(hash) => ("ip", hash.to_hex()),
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct OutboxRow {
    id: i64,
    event_type: String,
    paste_id: String,
    payload: Value,
    created_at: OffsetDateTime,
    traceparent: Option<String>,
}

impl OutboxRow {
    pub(crate) fn into_event(self) -> StoreResult<OutboxEvent> {
        Ok(OutboxEvent {
            id: self.id,
            event_type: parsed(EventType::parse(&self.event_type), "event type")?,
            paste_id: parsed(PasteId::parse(&self.paste_id), "paste id")?,
            payload: self.payload,
            created_at: self.created_at,
            traceparent: self.traceparent,
        })
    }
}
