use std::collections::HashMap;

use doxland_seal::Domain;
use doxland_seal::registry::Purpose as SealPurpose;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::db::{self, FEED_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::outbox::rfc3339_seconds;
use crate::pastes::{SHARE_BY_ID, fetch_row};
use crate::rows::{PasteRow, listable, paste_columns, reason_binding, uuid_keyset};
use crate::types::{
    AnnounceFacts, BLOCKING_FLAGS, ChannelState, FACTS_MAX, FEED_LIMIT_MAX, FactsAuthor,
    FactsPaste, FeedCause, FeedItem, FeedPage, FeedSubject, FlagType, InvalidValue, IpHash, Keyset,
    ModActor, NewRestriction, NewVerdict, Page, PageRequest, PasteId, PasteMeta, PasteStatus,
    PhotoFacts, RANK_LOOKUP_MAX, RECENT_WINDOW, RESTRICTION_MIN_DURATION, Rank, RankApply,
    RankPush, RecentPaste, Restriction, ScanFamily, UserId, VERDICT_FINDINGS_MAX, VerdictOutcome,
    VerdictState, VerdictStored,
};
use crate::validate;

pub(crate) const APPEND_PASTES: &str = "INSERT INTO channel_feed (paste_id, cause) \
     SELECT v.id, $2 FROM unnest($1::text[]) WITH ORDINALITY AS v(id, ord) ORDER BY v.ord";
pub(crate) const APPEND_USER: &str = "INSERT INTO channel_feed (user_id, cause) VALUES ($1, $2)";
pub(crate) const RANK_PUSH: &str = "INSERT INTO user_ranks AS u (user_id, rank, version, \
     changed_at) VALUES ($1, $2, $3, $4) ON CONFLICT (user_id) DO UPDATE SET \
     rank = EXCLUDED.rank, version = EXCLUDED.version, changed_at = EXCLUDED.changed_at, \
     applied_at = now() WHERE u.version < EXCLUDED.version RETURNING u.version";
pub(crate) const RANK_VERSION: &str = "SELECT version FROM user_ranks WHERE user_id = $1";
pub(crate) const RANKS: &str = "SELECT user_id, rank FROM user_ranks WHERE user_id = ANY($1)";
pub(crate) const RANK_SHARE: &str = "SELECT rank FROM user_ranks WHERE user_id = $1 FOR SHARE";
pub(crate) const REVISION_OF: &str = "SELECT blob_hash, title_tag FROM paste_revisions \
     WHERE paste_id = $1 AND rev = $2 AND removed_at IS NULL";
pub(crate) const CURRENT_TITLE_TAG: &str = "SELECT title_tag FROM pastes WHERE id = $1";

type RevisionTags = (Option<[u8; 32]>, Option<Vec<u8>>);
pub(crate) const UPSERT_VERDICT: &str = "INSERT INTO scan_verdicts AS v (paste_id, blob_hash, \
     title_tag, ruleset, revision, outcome, findings, families) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
     ON CONFLICT (paste_id, blob_hash, title_tag, ruleset) DO UPDATE SET \
     revision = EXCLUDED.revision, outcome = EXCLUDED.outcome, findings = EXCLUDED.findings, \
     families = EXCLUDED.families, scanned_at = now()";
pub(crate) const FEED: &str = "SELECT seq, paste_id, user_id, cause, created_at FROM channel_feed \
     WHERE seq > $1 ORDER BY seq LIMIT $2";
pub(crate) const FEED_STATE: &str = "SELECT pruned_through FROM channel_feed_state WHERE id = 1";
macro_rules! verdict_of {
    ($alias:literal) => {
        concat!(
            "(SELECT v.outcome FROM scan_verdicts v WHERE v.paste_id = ",
            $alias,
            ".id AND v.blob_hash = ",
            $alias,
            ".blob_hash AND v.title_tag = ",
            $alias,
            ".title_tag ORDER BY v.scanned_at DESC, v.ruleset DESC LIMIT 1)"
        )
    };
}
pub(crate) use verdict_of;
macro_rules! blocking_of {
    ($alias:literal) => {
        concat!(
            "ARRAY(SELECT DISTINCT f.flag_type FROM scan_flags f WHERE f.paste_id = ",
            $alias,
            ".id AND f.status IN ('open', 'confirmed') AND f.flag_type IN ('personal_data', \
             'secret_leak', 'malicious_link', 'spam', 'blocked_hash_match') ORDER BY 1)"
        )
    };
}
pub(crate) use blocking_of;
pub(crate) const FACTS: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", p.creator_ip_hash, ",
    verdict_of!("p"),
    " AS verdict, ",
    blocking_of!("p"),
    " AS blocking_flags, \
     (SELECT count(*) FROM reports r WHERE r.paste_id = p.id AND r.status = 'open') AS open_reports, \
     (SELECT count(*) FROM reports r WHERE r.paste_id = p.id AND r.status = 'open' \
     AND r.reason IN ('personal_data', 'illegal', 'malware', 'phishing')) AS severe_reports, \
     EXISTS (SELECT 1 FROM channel_suppressions s WHERE s.paste_id = p.id) AS suppressed, \
     (SELECT count(*) FROM photos ph WHERE ph.paste_id = p.id AND ph.world = 'public' \
     AND ph.state = 'public') AS photos_public, \
     (SELECT count(*) FROM photos ph WHERE ph.paste_id = p.id AND ph.world = 'public' \
     AND ph.state IN ('pending', 'review')) AS photos_held, \
     COALESCE((SELECT u.rank FROM user_ranks u WHERE u.user_id = p.owner_id), 'none') AS owner_rank, \
     (p.owner_id IS NOT NULL AND EXISTS (SELECT 1 FROM banned_actors b WHERE b.kind = 'user' \
     AND b.subject = p.owner_id::text AND b.lifted_at IS NULL \
     AND (b.expires_at IS NULL OR b.expires_at > now()))) AS owner_banned, \
     (p.owner_id IS NOT NULL AND EXISTS (SELECT 1 FROM channel_restrictions c \
     WHERE c.user_id = p.owner_id AND c.lifted_at IS NULL \
     AND (c.expires_at IS NULL OR c.expires_at > now()))) AS owner_restricted \
     FROM pastes p WHERE p.id = ANY($1)"
);
pub(crate) const RECENT: &str = concat!(
    "SELECT p.id, p.created_at FROM pastes p WHERE ",
    listable!("p"),
    " AND p.created_at >= $1 \
     AND (p.created_at, p.id) < (COALESCE($2::timestamptz, 'infinity'), COALESCE($3::text, '')) \
     ORDER BY p.created_at DESC, p.id DESC LIMIT $4"
);
pub(crate) const SUPPRESS: &str = "INSERT INTO channel_suppressions (paste_id, reason, \
     reason_sealed, created_by) VALUES ($1, '', $2, $3) \
     ON CONFLICT (paste_id) DO NOTHING RETURNING created_at";
pub(crate) const UNSUPPRESS: &str =
    "DELETE FROM channel_suppressions WHERE paste_id = $1 RETURNING reason";
macro_rules! restriction_columns {
    () => {
        "c.id, c.user_id, c.reason, c.created_by, c.created_at, c.expires_at, c.lifted_at, \
         c.lifted_by, c.reason_sealed, (SELECT ck.wrapped FROM object_keys ck \
         WHERE ck.domain = 6 AND ck.ref = c.id::text) AS key_wrapped"
    };
}
pub(crate) const OPEN_RESTRICTION_LOCK: &str = "SELECT id, (expires_at IS NOT NULL \
     AND expires_at <= now()) FROM channel_restrictions WHERE user_id = $1 \
     AND lifted_at IS NULL FOR UPDATE";
pub(crate) const LIFT_EXPIRED: &str =
    "UPDATE channel_restrictions SET lifted_at = now(), lifted_by = $2 WHERE id = $1";
pub(crate) const INSERT_RESTRICTION: &str = concat!(
    "INSERT INTO channel_restrictions AS c (id, user_id, reason, reason_sealed, created_by, \
     expires_at) VALUES ($1, $2, '', $3, $4, $5) RETURNING ",
    restriction_columns!()
);
pub(crate) const LOCK_RESTRICTION: &str = concat!(
    "SELECT ",
    restriction_columns!(),
    " FROM channel_restrictions c WHERE c.id = $1 FOR UPDATE"
);
pub(crate) const LIFT_RESTRICTION: &str = concat!(
    "UPDATE channel_restrictions c SET lifted_at = now(), lifted_by = $2 WHERE c.id = $1 RETURNING ",
    restriction_columns!()
);
pub(crate) const OPEN_RESTRICTIONS: &str = concat!(
    "SELECT ",
    restriction_columns!(),
    " FROM channel_restrictions c WHERE c.lifted_at IS NULL \
     AND (c.expires_at IS NULL OR c.expires_at > now()) \
     AND (c.created_at, c.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff')) \
     ORDER BY c.created_at DESC, c.id DESC LIMIT $3"
);
pub(crate) const RESTRICTION_OF: &str = concat!(
    "SELECT ",
    restriction_columns!(),
    " FROM channel_restrictions c WHERE c.user_id = $1 AND c.lifted_at IS NULL \
     AND (c.expires_at IS NULL OR c.expires_at > now())"
);

#[derive(sqlx::FromRow)]
struct FactsRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    creator_ip_hash: Option<[u8; 16]>,
    verdict: Option<String>,
    blocking_flags: Vec<String>,
    open_reports: i64,
    severe_reports: i64,
    suppressed: bool,
    photos_public: i64,
    photos_held: i64,
    owner_rank: String,
    owner_banned: bool,
    owner_restricted: bool,
}

#[derive(sqlx::FromRow)]
struct RestrictionRow {
    id: Uuid,
    user_id: Uuid,
    reason: String,
    created_by: Uuid,
    created_at: OffsetDateTime,
    expires_at: Option<OffsetDateTime>,
    lifted_at: Option<OffsetDateTime>,
    lifted_by: Option<Uuid>,
    reason_sealed: Option<Vec<u8>>,
    key_wrapped: Option<Vec<u8>>,
}

pub(crate) const RESTRICTIONS_TABLE: &str = "core.channel_restrictions";
pub(crate) const SUPPRESSIONS_TABLE: &str = "core.channel_suppressions";

impl RestrictionRow {
    async fn opened(mut self, keys: &crate::keys::Keys) -> StoreResult<Restriction> {
        if self.reason_sealed.is_some() {
            let row = self.id.hyphenated().to_string();
            self.reason = crate::keys::open_row_text(
                keys,
                Domain::BAN,
                SealPurpose::BAN_REASON,
                &reason_binding(RESTRICTIONS_TABLE, &row),
                self.reason_sealed.as_deref(),
                self.key_wrapped.as_deref(),
            )
            .await?;
        }
        Ok(self.into_restriction())
    }

    fn into_restriction(self) -> Restriction {
        Restriction {
            id: self.id,
            user_id: UserId(self.user_id),
            reason: self.reason,
            created_by: UserId(self.created_by),
            created_at: self.created_at,
            expires_at: self.expires_at,
            lifted_at: self.lifted_at,
            lifted_by: self.lifted_by.map(UserId),
        }
    }
}

fn record(cause: FeedCause, rows: u64) {
    metrics::counter!("doxland_core_channel_feed_rows_total", "cause" => cause.as_str())
        .increment(rows);
}

pub(crate) async fn append_pastes(
    conn: &mut PgConnection,
    ids: &[&str],
    cause: FeedCause,
) -> StoreResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    db::xact_lock(conn, FEED_LOCK, 0).await?;
    let written = sqlx::query(APPEND_PASTES)
        .bind(ids)
        .bind(cause.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    record(cause, written.rows_affected());
    Ok(())
}

pub(crate) async fn append_paste(
    conn: &mut PgConnection,
    id: &str,
    public: bool,
    cause: FeedCause,
) -> StoreResult<()> {
    if public {
        append_pastes(conn, &[id], cause).await
    } else {
        Ok(())
    }
}

pub(crate) async fn append_user(
    conn: &mut PgConnection,
    user: UserId,
    cause: FeedCause,
) -> StoreResult<()> {
    db::xact_lock(conn, FEED_LOCK, 0).await?;
    sqlx::query(APPEND_USER)
        .bind(user.0)
        .bind(cause.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    record(cause, 1);
    Ok(())
}

pub(crate) async fn rank_for_update(conn: &mut PgConnection, user: UserId) -> StoreResult<Rank> {
    let stored: Option<String> = sqlx::query_scalar(RANK_SHARE)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    stored.map_or(Ok(Rank::None), |rank| {
        Rank::parse(&rank).map_err(|_| db::corrupt_row("rank"))
    })
}

pub(crate) async fn apply_rank_push(store: &Store, push: &RankPush) -> StoreResult<RankApply> {
    validate::rank_version(push.version)?;
    let mut tx = store.begin().await?;
    let applied: Option<i64> = sqlx::query_scalar(RANK_PUSH)
        .bind(push.user.0)
        .bind(push.rank.as_str())
        .bind(push.version)
        .bind(push.changed_at)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let result = if let Some(version) = applied {
        append_user(&mut tx, push.user, FeedCause::Rank).await?;
        RankApply {
            applied: true,
            version,
        }
    } else {
        let version: i64 = sqlx::query_scalar(RANK_VERSION)
            .bind(push.user.0)
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        RankApply {
            applied: false,
            version,
        }
    };
    tx.commit().await.map_err(db::db)?;
    Ok(result)
}

pub(crate) async fn user_ranks(
    store: &Store,
    users: &[UserId],
) -> StoreResult<HashMap<UserId, Rank>> {
    if users.len() > RANK_LOOKUP_MAX {
        return Err(StoreError::Invalid(InvalidValue("users")));
    }
    let mut out: HashMap<UserId, Rank> = users.iter().map(|user| (*user, Rank::None)).collect();
    if users.is_empty() {
        return Ok(out);
    }
    let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    let mut conn = store.acquire().await?;
    let rows: Vec<(Uuid, String)> = sqlx::query_as(RANKS)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (user, rank) in rows {
        out.insert(
            UserId(user),
            Rank::parse(&rank).map_err(|_| db::corrupt_row("rank"))?,
        );
    }
    Ok(out)
}

fn check_verdict(verdict: &NewVerdict) -> StoreResult<()> {
    validate::revision_number(verdict.revision)?;
    validate::ruleset(&verdict.ruleset)?;
    if !(0..=VERDICT_FINDINGS_MAX).contains(&verdict.findings) {
        return Err(StoreError::Invalid(InvalidValue("findings")));
    }
    let distinct = verdict
        .families
        .iter()
        .enumerate()
        .all(|(at, family)| !verdict.families[..at].contains(family));
    if !distinct || verdict.families.len() > ScanFamily::ALL.len() {
        return Err(StoreError::Invalid(InvalidValue("families")));
    }
    if !verdict
        .outcome
        .consistent(verdict.findings, &verdict.families)
    {
        return Err(StoreError::Invalid(InvalidValue("outcome")));
    }
    Ok(())
}

async fn verdict_matches(
    conn: &mut PgConnection,
    row: &PasteRow,
    verdict: &NewVerdict,
) -> StoreResult<bool> {
    if verdict.revision == row.revision {
        let tag: Option<Vec<u8>> = sqlx::query_scalar(CURRENT_TITLE_TAG)
            .bind(row.id.as_str())
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        return Ok(row.blob_hash == Some(verdict.blob_hash.0)
            && tag.is_some_and(|tag| tag == verdict.title_tag));
    }
    if verdict.revision > row.revision {
        return Ok(false);
    }
    let found: Option<RevisionTags> = sqlx::query_as(REVISION_OF)
        .bind(row.id.as_str())
        .bind(verdict.revision)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(found.is_some_and(|(blob, tag)| {
        blob == Some(verdict.blob_hash.0) && tag.is_some_and(|tag| tag == verdict.title_tag)
    }))
}

pub(crate) async fn record_verdict(
    store: &Store,
    verdict: &NewVerdict,
) -> StoreResult<VerdictStored> {
    check_verdict(verdict)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, SHARE_BY_ID, &verdict.paste_id).await?;
    if row.gone_or_deleted() {
        return Err(StoreError::NotFound);
    }
    if row.encrypted {
        return Err(StoreError::Conflict("not_scannable"));
    }
    if !verdict_matches(&mut tx, &row, verdict).await? {
        return Err(StoreError::Conflict("stale_blob"));
    }
    let families: Vec<&str> = verdict.families.iter().map(|f| f.as_str()).collect();
    sqlx::query(UPSERT_VERDICT)
        .bind(verdict.paste_id.as_str())
        .bind(verdict.blob_hash.0)
        .bind(verdict.title_tag)
        .bind(verdict.ruleset.as_str())
        .bind(verdict.revision)
        .bind(verdict.outcome.as_str())
        .bind(verdict.findings)
        .bind(&families)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let current = verdict.revision == row.revision;
    let announced = current && row.public();
    append_paste(&mut tx, row.id.as_str(), announced, FeedCause::Verdict).await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_verdicts_total", "outcome" => verdict.outcome.as_str())
        .increment(1);
    Ok(VerdictStored { current, announced })
}

fn subject(paste_id: Option<String>, user_id: Option<Uuid>) -> StoreResult<FeedSubject> {
    match (paste_id, user_id) {
        (Some(id), None) => Ok(FeedSubject::Paste(
            PasteId::parse(&id).map_err(|_| db::corrupt_row("feed paste"))?,
        )),
        (None, Some(user)) => Ok(FeedSubject::User(UserId(user))),
        _ => Err(db::corrupt_row("feed subject")),
    }
}

type FeedRow = (i64, Option<String>, Option<Uuid>, String, OffsetDateTime);

pub(crate) async fn feed(store: &Store, after: i64, limit: u32) -> StoreResult<FeedPage> {
    if after < 0 {
        return Err(StoreError::Invalid(InvalidValue("after")));
    }
    if !(1..=FEED_LIMIT_MAX).contains(&limit) {
        return Err(StoreError::Invalid(InvalidValue("limit")));
    }
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let pruned: i64 = sqlx::query_scalar(FEED_STATE)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let rows: Vec<FeedRow> = sqlx::query_as(FEED)
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    let mut items = Vec::with_capacity(rows.len());
    for (seq, paste_id, user_id, cause, at) in rows {
        items.push(FeedItem {
            seq,
            subject: subject(paste_id, user_id)?,
            cause: FeedCause::parse(&cause).map_err(|_| db::corrupt_row("feed cause"))?,
            at,
        });
    }
    let gap = after < pruned;
    if gap {
        tracing::warn!(
            code = "channel_gap",
            after,
            pruned_through = pruned,
            "the channel feed cursor fell behind retention"
        );
    }
    let tail = items.last().map_or(after.max(pruned), |item| item.seq);
    Ok(FeedPage { items, tail, gap })
}

fn verdict_state(row: &FactsRow) -> StoreResult<VerdictState> {
    if !row.blocking_flags.is_empty() {
        return Ok(VerdictState::Flagged);
    }
    match row.verdict.as_deref() {
        None => Ok(VerdictState::Pending),
        Some(outcome) => {
            match VerdictOutcome::parse(outcome).map_err(|_| db::corrupt_row("verdict outcome"))? {
                VerdictOutcome::Clean | VerdictOutcome::Flagged => Ok(VerdictState::Clean),
                VerdictOutcome::Incomplete => Ok(VerdictState::Incomplete),
            }
        }
    }
}

fn protected(meta: &PasteMeta) -> bool {
    meta.encrypted || meta.ephemeral() || meta.purpose.is_some()
}

fn facts_of(row: FactsRow) -> StoreResult<FactsPaste> {
    let state = verdict_state(&row)?;
    let mut flags = Vec::with_capacity(row.blocking_flags.len());
    for flag in &row.blocking_flags {
        let parsed = FlagType::parse(flag).map_err(|_| db::corrupt_row("flag type"))?;
        if BLOCKING_FLAGS.contains(&parsed) {
            flags.push(parsed);
        }
    }
    let rank = Rank::parse(&row.owner_rank).map_err(|_| db::corrupt_row("rank"))?;
    let (banned, restricted, ip) = (row.owner_banned, row.owner_restricted, row.creator_ip_hash);
    let (open, severe, suppressed) = (row.open_reports, row.severe_reports, row.suppressed);
    let meta = row.paste.into_meta()?;
    let gone = meta.status == PasteStatus::Deleted;
    let shown = !gone && meta.visibility == crate::types::Visibility::Public && !protected(&meta);
    let author = match (&meta.owner_id, &meta.owner_name) {
        (Some(user_id), Some(username)) if !gone => Some(FactsAuthor {
            user_id: *user_id,
            username: username.clone(),
            rank,
            banned,
            restricted,
        }),
        _ => None,
    };
    Ok(FactsPaste {
        status: meta.status,
        visibility: meta.visibility,
        encrypted: meta.encrypted,
        has_password: false,
        burn_after_read: meta.burn_after_read,
        max_views: meta.max_views,
        purpose: meta.purpose,
        created_at: meta.created_at,
        expires_at: meta.expires_at,
        revision: meta.revision,
        title: if shown { meta.title } else { String::new() },
        kind: meta.kind.filter(|_| shown),
        lang: meta.lang.filter(|_| shown),
        line_count: shown.then_some(meta.line_count),
        size_bytes: shown.then_some(meta.size_bytes),
        author,
        creator_ip_hash: if gone { None } else { ip.map(IpHash) },
        verdict: if gone { VerdictState::Pending } else { state },
        blocking_flags: if gone { Vec::new() } else { flags },
        open_reports: if gone { 0 } else { open },
        severe_reports: if gone { 0 } else { severe },
        suppressed: !gone && suppressed,
    })
}

fn photo_facts(row: &FactsRow) -> StoreResult<PhotoFacts> {
    if row.paste.status == PasteStatus::Deleted.as_str() {
        return Ok(PhotoFacts::default());
    }
    Ok(PhotoFacts {
        public: photo_total(row.photos_public)?,
        held: photo_total(row.photos_held)?,
    })
}

fn photo_total(count: i64) -> StoreResult<i16> {
    i16::try_from(count)
        .ok()
        .filter(|count| (0..=32).contains(count))
        .ok_or_else(|| db::corrupt_row("photo count"))
}

async fn facts_on(
    keys: &crate::keys::Keys,
    conn: &mut PgConnection,
    ids: &[PasteId],
) -> StoreResult<Vec<AnnounceFacts>> {
    let wanted: Vec<&str> = ids.iter().map(PasteId::as_str).collect();
    let mut rows: Vec<FactsRow> = sqlx::query_as(FACTS)
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    crate::rows::unlock_all(keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let mut found: HashMap<String, FactsRow> = rows
        .into_iter()
        .map(|row| (row.paste.id.clone(), row))
        .collect();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let row = found.remove(id.as_str());
        let photos = row
            .as_ref()
            .map(photo_facts)
            .transpose()?
            .unwrap_or_default();
        let paste = row.map(facts_of).transpose()?;
        out.push(AnnounceFacts {
            paste_id: id.clone(),
            paste,
            photos,
        });
    }
    Ok(out)
}

pub(crate) async fn facts(store: &Store, ids: &[PasteId]) -> StoreResult<Vec<AnnounceFacts>> {
    if ids.is_empty() || ids.len() > FACTS_MAX {
        return Err(StoreError::Invalid(InvalidValue("paste_ids")));
    }
    if ids
        .iter()
        .enumerate()
        .any(|(at, id)| ids[..at].contains(id))
    {
        return Err(StoreError::Invalid(InvalidValue("paste_ids")));
    }
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let out = facts_on(&store.keys, &mut tx, ids).await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_channel_facts_total")
        .increment(u64::try_from(out.len()).unwrap_or(u64::MAX));
    Ok(out)
}

pub(crate) async fn state(store: &Store, id: &PasteId) -> StoreResult<ChannelState> {
    let mut conn = store.acquire().await?;
    let mut facts = facts_on(&store.keys, &mut conn, std::slice::from_ref(id)).await?;
    let paste = facts
        .pop()
        .and_then(|found| found.paste)
        .ok_or(StoreError::NotFound)?;
    let scannable = paste.status != PasteStatus::Deleted && !paste.encrypted;
    Ok(ChannelState {
        suppressed: paste.suppressed,
        verdict: scannable.then_some(paste.verdict),
    })
}

pub(crate) async fn recent(
    store: &Store,
    since: OffsetDateTime,
    page: &PageRequest,
) -> StoreResult<Page<RecentPaste>> {
    let now = OffsetDateTime::now_utc();
    if since < now - RECENT_WINDOW || since > now {
        return Err(StoreError::Invalid(InvalidValue("since")));
    }
    let limit = db::limit(page.limit);
    let (at, after) = db::after_paste(page)?;
    let mut conn = store.acquire().await?;
    let rows: Vec<(String, OffsetDateTime)> = sqlx::query_as(RECENT)
        .bind(since)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut items = Vec::with_capacity(rows.len());
    for (id, created_at) in rows {
        items.push(RecentPaste {
            paste_id: PasteId::parse(&id).map_err(|_| db::corrupt_row("paste id"))?,
            created_at,
        });
    }
    Ok(db::page(items, limit, |item| Keyset {
        at: item.created_at,
        id: item.paste_id.as_str().to_owned(),
    }))
}

async fn suppressible(conn: &mut PgConnection, id: &PasteId) -> StoreResult<PasteRow> {
    let row = fetch_row(conn, SHARE_BY_ID, id).await?;
    if row.gone_or_deleted() {
        return Err(StoreError::NotFound);
    }
    Ok(row)
}

pub(crate) async fn suppress(
    store: &Store,
    id: &PasteId,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<()> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let row = suppressible(&mut tx, id).await?;
    let sealed = crate::keys::seal_row_text(
        &store.keys,
        &mut tx,
        Domain::PASTE,
        SealPurpose::SUPPRESSION,
        &reason_binding(SUPPRESSIONS_TABLE, id.as_str()),
        reason,
    )
    .await?;
    let inserted: Option<OffsetDateTime> = sqlx::query_scalar(SUPPRESS)
        .bind(id.as_str())
        .bind(sealed)
        .bind(actor.id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if inserted.is_none() {
        return Err(StoreError::Conflict("duplicate"));
    }
    append_paste(&mut tx, id.as_str(), row.public(), FeedCause::Suppression).await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "channel.suppress",
            target_type: "paste",
            target_id: id.as_str(),
            reason,
            details: json!({"visibility": row.visibility, "status": row.status}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn unsuppress(
    store: &Store,
    id: &PasteId,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<()> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let row = fetch_row(&mut tx, SHARE_BY_ID, id).await?;
    let removed: Option<String> = sqlx::query_scalar(UNSUPPRESS)
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if removed.is_none() {
        return Err(StoreError::NotFound);
    }
    append_paste(&mut tx, id.as_str(), row.public(), FeedCause::Suppression).await?;
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "channel.unsuppress",
            target_type: "paste",
            target_id: id.as_str(),
            reason,
            details: json!({"visibility": row.visibility, "status": row.status}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

fn expiry_value(at: Option<OffsetDateTime>) -> StoreResult<Value> {
    Ok(match at {
        Some(at) => Value::String(rfc3339_seconds(at)?),
        None => Value::Null,
    })
}

pub(crate) async fn restrict(
    store: &Store,
    restriction: &NewRestriction,
    actor: &ModActor,
) -> StoreResult<Restriction> {
    validate::staff(actor)?;
    let reason = validate::reason(&restriction.reason)?;
    if restriction
        .expires_at
        .is_some_and(|at| at < OffsetDateTime::now_utc() + RESTRICTION_MIN_DURATION)
    {
        return Err(StoreError::Invalid(InvalidValue("expires_at")));
    }
    let mut tx = store.begin().await?;
    let open: Option<(Uuid, bool)> = sqlx::query_as(OPEN_RESTRICTION_LOCK)
        .bind(restriction.user_id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let lifted_expired = match open {
        Some((_, false)) => return Err(StoreError::Conflict("duplicate")),
        Some((id, true)) => {
            sqlx::query(LIFT_EXPIRED)
                .bind(id)
                .bind(actor.id.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            Value::String(id.hyphenated().to_string())
        }
        None => Value::Null,
    };
    let new_id = Uuid::now_v7();
    let row_id = new_id.hyphenated().to_string();
    let sealed = crate::keys::seal_row_text(
        &store.keys,
        &mut tx,
        Domain::BAN,
        SealPurpose::BAN_REASON,
        &reason_binding(RESTRICTIONS_TABLE, &row_id),
        reason,
    )
    .await?;
    let inserted = sqlx::query_as::<_, RestrictionRow>(INSERT_RESTRICTION)
        .bind(new_id)
        .bind(restriction.user_id.0)
        .bind(sealed)
        .bind(actor.id.0)
        .bind(restriction.expires_at)
        .fetch_one(&mut *tx)
        .await;
    let created = match inserted {
        Ok(row) => row.opened(&store.keys).await?,
        Err(error) if db::unique_violation(&error, &["channel_restrictions_open"]) => {
            return Err(StoreError::Conflict("duplicate"));
        }
        Err(error) => return Err(db::db(error)),
    };
    append_user(&mut tx, created.user_id, FeedCause::Restriction).await?;
    let target = created.id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "channel.restrict",
            target_type: "channel",
            target_id: &target,
            reason,
            details: json!({
                "user_id": created.user_id.0.hyphenated().to_string(),
                "expires_at": expiry_value(created.expires_at)?,
                "lifted_expired": lifted_expired,
            }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(created)
}

pub(crate) async fn lift_restriction(
    store: &Store,
    id: Uuid,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<Restriction> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let current = sqlx::query_as::<_, RestrictionRow>(LOCK_RESTRICTION)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?
        .opened(&store.keys)
        .await?;
    let expired = current
        .expires_at
        .is_some_and(|at| at <= OffsetDateTime::now_utc());
    if current.lifted_at.is_some() || expired {
        return Err(StoreError::Conflict("invalid_transition"));
    }
    let lifted = sqlx::query_as::<_, RestrictionRow>(LIFT_RESTRICTION)
        .bind(id)
        .bind(actor.id.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?
        .opened(&store.keys)
        .await?;
    append_user(&mut tx, lifted.user_id, FeedCause::Restriction).await?;
    let target = id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "channel.unrestrict",
            target_type: "channel",
            target_id: &target,
            reason,
            details: json!({"user_id": lifted.user_id.0.hyphenated().to_string()}),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(lifted)
}

pub(crate) async fn restrictions(
    store: &Store,
    page: &PageRequest,
) -> StoreResult<Page<Restriction>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_uuid(page)?;
    let mut conn = store.acquire().await?;
    let rows: Vec<RestrictionRow> = sqlx::query_as(OPEN_RESTRICTIONS)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        items.push(row.opened(&store.keys).await?);
    }
    Ok(db::page(items, limit, |r: &Restriction| {
        uuid_keyset(r.created_at, r.id)
    }))
}

pub(crate) async fn restriction_of(
    store: &Store,
    user: UserId,
) -> StoreResult<Option<Restriction>> {
    let mut conn = store.acquire().await?;
    let row: Option<RestrictionRow> = sqlx::query_as(RESTRICTION_OF)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    match row {
        Some(row) => row.opened(&store.keys).await.map(Some),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::BlobHash;

    fn verdict(outcome: VerdictOutcome, findings: i16, families: &[ScanFamily]) -> NewVerdict {
        NewVerdict {
            paste_id: PasteId::parse("Ab3dE5gH9jK1").unwrap(),
            revision: 1,
            blob_hash: BlobHash([1; 32]),
            title_tag: [2; 32],
            ruleset: "2026.11.3".to_owned(),
            outcome,
            findings,
            families: families.to_vec(),
        }
    }

    #[test]
    fn verdicts_follow_the_table_check() {
        use ScanFamily::{Link, Pii, Secret, Spam, Title};
        let all = [Secret, Link, Spam, Pii, Title];
        assert!(check_verdict(&verdict(VerdictOutcome::Clean, 0, &all)).is_ok());
        assert!(check_verdict(&verdict(VerdictOutcome::Clean, 1, &all)).is_err());
        assert!(check_verdict(&verdict(VerdictOutcome::Clean, 0, &all[..4])).is_err());
        assert!(check_verdict(&verdict(VerdictOutcome::Flagged, 3, &all[..2])).is_ok());
        assert!(check_verdict(&verdict(VerdictOutcome::Flagged, 0, &all)).is_err());
        assert!(check_verdict(&verdict(VerdictOutcome::Incomplete, 0, &all[..4])).is_ok());
        assert!(check_verdict(&verdict(VerdictOutcome::Incomplete, 0, &all)).is_err());
        assert!(check_verdict(&verdict(VerdictOutcome::Incomplete, 2, &all[..1])).is_err());
        let duplicated = [Secret, Secret, Link, Spam, Pii];
        assert!(check_verdict(&verdict(VerdictOutcome::Clean, 0, &duplicated)).is_err());
        assert!(check_verdict(&verdict(VerdictOutcome::Flagged, 1001, &all)).is_err());
        let mut stale = verdict(VerdictOutcome::Clean, 0, &all);
        stale.ruleset = "2026.11".to_owned();
        assert!(check_verdict(&stale).is_err());
        stale.ruleset = "2026.11.3".to_owned();
        stale.revision = 101;
        assert!(check_verdict(&stale).is_err());
    }
}
