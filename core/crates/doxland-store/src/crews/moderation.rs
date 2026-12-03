use rand::RngExt;
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::membership::dissolve;
use super::{
    CREW_LOCK, Crew, CrewRow, Crews, ROTATE_DAYS, Refusal, STAFF_TAG_HOLD_DAYS, TextState, counted,
    crew_key, locked, refused, seal_texts,
};
use crate::audit::{self, Entry};
use crate::db;
use crate::error::StoreResult;
use crate::keys::Keys;
use crate::rows::seal_report;
use crate::types::{InvalidValue, IpHash, Keyset, ModActor, Page, PageRequest, Reporter};
use crate::validate;

const TEXT_RESEND_MINUTES: i64 = 10;
const SWEEP_BATCH: i64 = 1_000;
const TEXT_DUE: &str = "UPDATE crews SET text_sent_at = now() WHERE crew_id IN (SELECT crew_id FROM crews \
     WHERE text_state = 'checking' AND (text_sent_at IS NULL OR text_sent_at < now() - make_interval(mins => $1)) \
     ORDER BY created_at LIMIT $2 FOR UPDATE SKIP LOCKED) RETURNING crew_id, text_v";
const VERDICT: &str = "UPDATE crews SET text_state = $3 WHERE crew_id = $1 AND text_v = $2 \
     AND text_state = 'checking' RETURNING crew_id";
const SET_STATE: &str = "UPDATE crews SET state = $2 WHERE crew_id = $1";
const RESET_TEXT: &str = "UPDATE crews SET name_sealed = $2, description_sealed = NULL, text_v = $3, \
     text_state = 'clear' WHERE crew_id = $1";
const RESET_TAG: &str = "UPDATE crews SET tag = $2, tag_changed_at = now() WHERE crew_id = $1";
const HOLD_TAG: &str = "INSERT INTO crew_tag_holds AS h (tag, until) VALUES ($1, $2) \
     ON CONFLICT (tag) DO UPDATE SET until = GREATEST(h.until, EXCLUDED.until)";
const TAG_FREE: &str = "SELECT NOT EXISTS (SELECT 1 FROM crews WHERE tag = $1) \
     AND NOT EXISTS (SELECT 1 FROM crew_tag_holds WHERE tag = $1 AND until > now())";
const EXPIRED_INVITES: &str = "DELETE FROM crew_invites WHERE ctid = ANY(ARRAY(SELECT ctid FROM crew_invites \
     WHERE expires_at <= now() LIMIT $1)) RETURNING crew_id, user_id, signed";
const EXPIRED_REQUESTS: &str = "DELETE FROM crew_requests WHERE ctid = ANY(ARRAY(SELECT ctid FROM crew_requests \
     WHERE expires_at <= now() LIMIT $1))";
const TAG_HOLDS: &str = "DELETE FROM crew_tag_holds WHERE until <= now()";
const CREW_HOLDS: &str = "DELETE FROM crew_holds WHERE until <= now()";
const DAILY: &str = "DELETE FROM crew_daily WHERE day < current_date - 2";
const ACTIVITY: &str = "DELETE FROM crew_activity WHERE day < current_date - 2";
const STALE_EPOCHS: &str = "UPDATE crews SET rotation_due = true WHERE NOT rotation_due AND key_epoch >= 1 \
     AND epoch_since < now() - make_interval(days => $1)";
const ROTATE_DUE: &str =
    "UPDATE crews SET rotation_due = true, membership_v = membership_v + 1 WHERE crew_id = ANY($1)";
const FORGET_GRANTS: &str = "DELETE FROM crew_grants g USING unnest($1::uuid[], $2::uuid[]) AS v(crew, usr) \
     WHERE g.crew_id = v.crew AND g.user_id = v.usr";
const INSERT_REPORT: &str = "INSERT INTO reports (id, crew_id, reason, details, reporter_id, reporter_ip_hash, \
     details_sealed) VALUES ($1, $2, $3, '', $4, $5, $6)";
const OPEN_REPORTS: &str = "SELECT count(*) FROM reports WHERE crew_id = $1 AND status = 'open'";
const TAG_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewModAction {
    ResetName,
    ResetTag,
    Hide,
    Unhide,
    Remove,
}

impl CrewModAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            CrewModAction::ResetName => "crew.reset_name",
            CrewModAction::ResetTag => "crew.reset_tag",
            CrewModAction::Hide => "crew.hide",
            CrewModAction::Unhide => "crew.unhide",
            CrewModAction::Remove => "crew.remove",
        }
    }

    pub fn parse(value: &str) -> Result<CrewModAction, InvalidValue> {
        match value {
            "reset-name" => Ok(CrewModAction::ResetName),
            "reset-tag" => Ok(CrewModAction::ResetTag),
            "hide" => Ok(CrewModAction::Hide),
            "unhide" => Ok(CrewModAction::Unhide),
            "remove" => Ok(CrewModAction::Remove),
            _ => Err(InvalidValue("crew action")),
        }
    }

    pub const fn admin_only(self) -> bool {
        matches!(self, CrewModAction::Remove)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewReason {
    Spam,
    Harassment,
    Impersonation,
    Inappropriate,
    Targeting,
    Other,
}

impl CrewReason {
    pub const ALL: [CrewReason; 6] = [
        CrewReason::Spam,
        CrewReason::Harassment,
        CrewReason::Impersonation,
        CrewReason::Inappropriate,
        CrewReason::Targeting,
        CrewReason::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            CrewReason::Spam => "spam",
            CrewReason::Harassment => "harassment",
            CrewReason::Impersonation => "impersonation",
            CrewReason::Inappropriate => "inappropriate",
            CrewReason::Targeting => "targeting",
            CrewReason::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Result<CrewReason, InvalidValue> {
        CrewReason::ALL
            .into_iter()
            .find(|reason| reason.as_str() == value)
            .ok_or(InvalidValue("crew report reason"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaffFilter {
    All,
    Held,
    Hidden,
    Reported,
}

impl StaffFilter {
    pub const fn as_str(self) -> &'static str {
        match self {
            StaffFilter::All => "all",
            StaffFilter::Held => "held",
            StaffFilter::Hidden => "hidden",
            StaffFilter::Reported => "reported",
        }
    }

    pub fn parse(value: &str) -> Result<StaffFilter, InvalidValue> {
        match value {
            "all" => Ok(StaffFilter::All),
            "held" => Ok(StaffFilter::Held),
            "hidden" => Ok(StaffFilter::Hidden),
            "reported" => Ok(StaffFilter::Reported),
            _ => Err(InvalidValue("crew filter")),
        }
    }

    const fn sql(self) -> &'static str {
        match self {
            StaffFilter::All => STAFF_ALL,
            StaffFilter::Held => STAFF_HELD,
            StaffFilter::Hidden => STAFF_HIDDEN,
            StaffFilter::Reported => STAFF_REPORTED,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StaffCrew {
    pub crew: Crew,
    pub reports_open: i64,
}

pub const STAFF_PAGE_MAX: u32 = 50;
pub const PREFIX_MAX: usize = 5;

macro_rules! staff_list {
    ($filter:literal) => {
        concat!(
            "SELECT c.crew_id, c.tag, c.name_sealed, c.description_sealed, c.text_v, c.text_state, \
             c.state, c.join_policy, c.owner_id, c.members, c.key_epoch, c.rotation_due, c.log_head, \
             c.epoch_since, c.tag_changed_at, c.membership_v, c.created_at, c.succession_due \
             FROM crews c WHERE ",
            $filter,
            " AND ($1::timestamptz IS NULL OR (c.created_at, c.crew_id) < ($1, $2::uuid)) \
             ORDER BY c.created_at DESC, c.crew_id DESC LIMIT $3"
        )
    };
}
pub(crate) const STAFF_ALL: &str = staff_list!("true");
pub(crate) const STAFF_HELD: &str = staff_list!("c.text_state <> 'clear'");
const STAFF_HIDDEN: &str = staff_list!("c.state = 'hidden'");
const STAFF_REPORTED: &str = staff_list!(
    "EXISTS (SELECT 1 FROM reports r WHERE r.crew_id = c.crew_id AND r.status = 'open')"
);
pub(crate) const STAFF_PREFIX: &str = "SELECT c.crew_id, c.tag, c.name_sealed, c.description_sealed, c.text_v, \
     c.text_state, c.state, c.join_policy, c.owner_id, c.members, c.key_epoch, c.rotation_due, c.log_head, \
     c.epoch_since, c.tag_changed_at, c.membership_v, c.created_at, c.succession_due \
     FROM crews c WHERE c.tag LIKE $1 ORDER BY c.tag LIMIT $2";
const STAFF_REPORTS: &str = "SELECT crew_id, count(*) FROM reports WHERE status = 'open' \
     AND crew_id = ANY($1) GROUP BY crew_id";

pub fn valid_prefix(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    (1..=PREFIX_MAX).contains(&bytes.len())
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

async fn staff_rows(
    keys: &Keys,
    conn: &mut sqlx::PgConnection,
    rows: Vec<CrewRow>,
) -> StoreResult<Vec<StaffCrew>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.crew_id).collect();
    let open: Vec<(Uuid, i64)> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(STAFF_REPORTS)
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let dek = crew_key(keys, conn, row.crew_id).await?;
        let crew = row.open(&dek)?;
        let reports_open = open
            .iter()
            .find(|(id, _)| *id == crew.crew_id)
            .map_or(0, |(_, n)| *n);
        out.push(StaffCrew { crew, reports_open });
    }
    Ok(out)
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScanTarget {
    pub crew_id: Uuid,
    pub version: i32,
    pub name: String,
    pub description: String,
}

impl std::fmt::Debug for ScanTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanTarget")
            .field("crew_id", &self.crew_id)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    pub invites: u64,
    pub requests: u64,
    pub holds: u64,
    pub rotations: u64,
}

fn random_tag() -> String {
    let mut rng = rand::rng();
    let mut tag = String::from("c");
    for _ in 0..4 {
        let index = rng.random_range(0..TAG_ALPHABET.len());
        tag.push(char::from(TAG_ALPHABET[index]));
    }
    tag
}

async fn reset_tag(conn: &mut PgConnection, crew: Uuid, old: &str) -> StoreResult<String> {
    let mut fresh = random_tag();
    let mut tries = 0;
    loop {
        let free: bool = sqlx::query_scalar(TAG_FREE)
            .bind(&fresh)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        if free {
            break;
        }
        tries += 1;
        if tries >= 16 {
            return Err(refused(Refusal::TagTaken));
        }
        fresh = random_tag();
    }
    sqlx::query(HOLD_TAG)
        .bind(old)
        .bind(OffsetDateTime::now_utc() + Duration::days(STAFF_TAG_HOLD_DAYS))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(RESET_TAG)
        .bind(crew)
        .bind(&fresh)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(fresh)
}

impl Crews<'_> {
    pub async fn moderate(
        &self,
        crew: Uuid,
        action: CrewModAction,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<Option<Crew>> {
        if action.admin_only() {
            validate::admin(actor)?;
        } else {
            validate::staff(actor)?;
        }
        let reason = validate::reason(reason)?;
        if reason.is_empty() {
            return Err(InvalidValue("reason").into());
        }
        self.store()
            .timed("crews.moderate", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                let row = locked(&mut tx, crew).await?;
                let mut details = json!({"tag": row.tag, "members": row.members});
                match action {
                    CrewModAction::ResetName => {
                        let version = row.text_v.checked_add(1).ok_or(InvalidValue("version"))?;
                        let dek = crew_key(self.store().keys(), &mut tx, crew).await?;
                        let name = format!("crew {}", row.tag);
                        let (name, _) = seal_texts(&dek, crew, version, &name, "")?;
                        sqlx::query(RESET_TEXT)
                            .bind(crew)
                            .bind(name)
                            .bind(version)
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                    CrewModAction::ResetTag => {
                        let fresh = reset_tag(&mut tx, crew, &row.tag).await?;
                        details = json!({"tag": row.tag, "new_tag": fresh, "members": row.members});
                    }
                    CrewModAction::Hide | CrewModAction::Unhide => {
                        let state = if action == CrewModAction::Hide { "hidden" } else { "active" };
                        sqlx::query(SET_STATE)
                            .bind(crew)
                            .bind(state)
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                    CrewModAction::Remove => {
                        let pastes = dissolve(&mut tx, self.store().trace(), &row, STAFF_TAG_HOLD_DAYS).await?;
                        details = json!({"tag": row.tag, "members": row.members, "members_only_pastes": pastes});
                    }
                }
                let target = crew.hyphenated().to_string();
                audit::append(
                    self.store().keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: action.as_str(),
                        target_type: "crew",
                        target_id: &target,
                        reason,
                        details,
                    },
                )
                .await?;
                let after: Option<CrewRow> = if action == CrewModAction::Remove {
                    None
                } else {
                    Some(locked(&mut tx, crew).await?)
                };
                let opened = match after {
                    Some(row) => {
                        let dek = crew_key(self.store().keys(), &mut tx, crew).await?;
                        Some(row.open(&dek)?)
                    }
                    None => None,
                };
                tx.commit().await.map_err(db::db)?;
                counted(action.as_str());
                Ok(opened)
            })
            .await
    }

    pub async fn staff_list(
        &self,
        filter: StaffFilter,
        page: &PageRequest,
    ) -> StoreResult<Page<StaffCrew>> {
        let limit = usize::try_from(page.limit.clamp(1, STAFF_PAGE_MAX)).unwrap_or(1);
        let (at, after) = db::after_uuid(page)?;
        self.store()
            .timed("crews.staff_list", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<CrewRow> = sqlx::query_as(filter.sql())
                    .bind(at)
                    .bind(after)
                    .bind(db::fetch_limit(limit))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let items = staff_rows(self.store().keys(), &mut conn, rows).await?;
                Ok(db::page(items, limit, |item: &StaffCrew| Keyset {
                    at: item.crew.created_at,
                    id: item.crew.crew_id.hyphenated().to_string(),
                }))
            })
            .await
    }

    pub async fn staff_search(&self, prefix: &str) -> StoreResult<Vec<StaffCrew>> {
        if !valid_prefix(prefix) {
            return Err(InvalidValue("crew prefix").into());
        }
        self.store()
            .timed("crews.staff_search", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<CrewRow> = sqlx::query_as(STAFF_PREFIX)
                    .bind(format!("{prefix}%"))
                    .bind(i64::from(STAFF_PAGE_MAX))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                staff_rows(self.store().keys(), &mut conn, rows).await
            })
            .await
    }

    pub async fn open_reports(&self, crew: Uuid) -> StoreResult<i64> {
        self.store()
            .timed("crews.open_reports", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_scalar(OPEN_REPORTS)
                    .bind(crew)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }

    pub async fn texts_due(&self, limit: i64) -> StoreResult<Vec<(Uuid, i32)>> {
        self.store()
            .timed("crews.texts_due", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_as(TEXT_DUE)
                    .bind(i32::try_from(TEXT_RESEND_MINUTES).unwrap_or(10))
                    .bind(limit.clamp(1, 500))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }

    pub async fn scan_target(&self, crew: Uuid) -> StoreResult<Option<ScanTarget>> {
        let Some(found) = self.by_id(crew).await? else {
            return Ok(None);
        };
        Ok(Some(ScanTarget {
            crew_id: found.crew_id,
            version: found.text_v,
            name: found.name,
            description: found.description,
        }))
    }

    pub async fn scan_verdict(&self, crew: Uuid, version: i32, clean: bool) -> StoreResult<bool> {
        self.store()
            .timed("crews.scan_verdict", async {
                let mut conn = self.store().acquire().await?;
                let state = if clean {
                    TextState::Clear
                } else {
                    TextState::Held
                };
                let updated: Option<Uuid> = sqlx::query_scalar(VERDICT)
                    .bind(crew)
                    .bind(version)
                    .bind(state.as_str())
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                counted(if clean { "text_clear" } else { "text_held" });
                Ok(updated.is_some())
            })
            .await
    }

    pub async fn report(
        &self,
        crew: Uuid,
        reporter: Reporter,
        reason: CrewReason,
        details: &str,
    ) -> StoreResult<Uuid> {
        let details = validate::report_details(details)?;
        self.store()
            .timed("crews.report", async {
                let mut tx = self.store().begin().await?;
                locked(&mut tx, crew).await?;
                let id = Uuid::now_v7();
                let sealed = seal_report(self.store().keys(), &mut tx, id, details, None).await?;
                let (user, ip): (Option<Uuid>, Option<IpHash>) = match reporter {
                    Reporter::User(user) => (Some(user.0), None),
                    Reporter::Anonymous(ip) => (None, Some(ip)),
                };
                let inserted = sqlx::query(INSERT_REPORT)
                    .bind(id)
                    .bind(crew)
                    .bind(reason.as_str())
                    .bind(user)
                    .bind(ip.map(|hash| hash.0.to_vec()))
                    .bind(sealed.details)
                    .execute(&mut *tx)
                    .await;
                match inserted {
                    Ok(_) => {}
                    Err(error)
                        if db::unique_violation(
                            &error,
                            &["reports_open_crew_user", "reports_open_crew_ip"],
                        ) =>
                    {
                        return Err(refused(Refusal::Duplicate));
                    }
                    Err(error) => return Err(db::db(error)),
                }
                tx.commit().await.map_err(db::db)?;
                counted("reported");
                Ok(id)
            })
            .await
    }

    pub async fn sweep(&self) -> StoreResult<SweepReport> {
        self.store()
            .timed("crews.sweep", async {
                let mut report = SweepReport::default();
                let mut tx = self.store().begin().await?;
                let invites: Vec<(Uuid, Uuid, bool)> = sqlx::query_as(EXPIRED_INVITES)
                    .bind(SWEEP_BATCH)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                report.invites = u64::try_from(invites.len()).unwrap_or(0);
                let signed: Vec<(Uuid, Uuid)> = invites
                    .iter()
                    .filter(|(_, _, signed)| *signed)
                    .map(|(crew, user, _)| (*crew, *user))
                    .collect();
                let mut crews: Vec<Uuid> = signed.iter().map(|(crew, _)| *crew).collect();
                crews.sort_unstable();
                crews.dedup();
                sqlx::query(ROTATE_DUE)
                    .bind(&crews)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(FORGET_GRANTS)
                    .bind(signed.iter().map(|(crew, _)| *crew).collect::<Vec<_>>())
                    .bind(signed.iter().map(|(_, user)| *user).collect::<Vec<_>>())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                report.requests = sqlx::query(EXPIRED_REQUESTS)
                    .bind(SWEEP_BATCH)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                for sql in [TAG_HOLDS, CREW_HOLDS, DAILY, ACTIVITY] {
                    report.holds += sqlx::query(sql)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                }
                report.rotations = sqlx::query(STALE_EPOCHS)
                    .bind(i32::try_from(ROTATE_DAYS).unwrap_or(30))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                tx.commit().await.map_err(db::db)?;
                Ok(report)
            })
            .await
    }
}
