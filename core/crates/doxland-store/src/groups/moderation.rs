use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use super::members::{active, end_group, load, member_of, outcome};
use super::{
    Family, GROUP_LOCK, GroupState, Groups, MemberState, REPORT_ITEMS_MAX, Refusal, counted,
    refused,
};
use crate::audit::{self, Entry};
use crate::db;
use crate::error::StoreResult;
use crate::keys;
use crate::rows::{report_binding, seal_report};
use crate::types::{
    InvalidValue, Keyset, ModActor, Page, PageRequest, ReportReason, ReportStatus, UserId,
};

const REPORTS: &str = "core.reports";
pub const EVIDENCE_MAX_BYTES: usize = 327_680;
pub const NOTE_MAX_CHARS: usize = 500;
pub const VOLUME_DAYS: i64 = 30;
pub const REPORTED_MAX: i64 = 100;
pub const GROUP_REPORTS_MAX: i64 = 50;
const INSERT: &str = "INSERT INTO reports (id, group_id, reason, details, reporter_id, details_sealed, \
     group_evidence) VALUES ($1, $2, $3, '', $4, $5, $6)";
const EVIDENCE: &str = "SELECT r.group_id, r.group_evidence, k.wrapped FROM reports r \
     LEFT JOIN object_keys k ON k.domain = $2 AND k.ref = r.id::text \
     WHERE r.id = $1 FOR SHARE OF r";
pub(crate) const REPORTED: &str = "SELECT r.group_id, count(*) FROM reports r JOIN groups g ON g.group_id = r.group_id \
     WHERE r.status = 'open' AND r.group_id IS NOT NULL GROUP BY r.group_id \
     ORDER BY max(r.created_at) DESC, r.group_id LIMIT $1";
const OPEN_REPORTS: &str = "SELECT group_id, count(*) FROM reports WHERE status = 'open' \
     AND group_id = ANY($1) GROUP BY group_id";
pub(crate) const NEWEST: &str = "SELECT group_id FROM groups WHERE state = 'active' \
     AND ($1::date IS NULL OR (created_day, group_id) < ($1, $2::uuid)) \
     ORDER BY created_day DESC, group_id DESC LIMIT $3";
const ROWS: &str = "SELECT group_id, family, crew_id, state, epoch, rotation_due, log_head, state_version, \
     members, admins, next_seq, created_day, ended_at, activity_min, succession_due, epoch_since FROM groups \
     WHERE group_id = ANY($1)";
const TAGS: &str = "SELECT crew_id, tag FROM crews WHERE crew_id = ANY($1)";
const VOLUMES: &str = "SELECT group_id, day, messages FROM group_volume \
     WHERE group_id = ANY($1) AND day > $2 ORDER BY group_id, day";
const GROUP_REPORTS: &str = "SELECT r.id, r.reason, r.reporter_id, r.status, r.created_at, r.resolved_at, \
     r.resolved_by, r.details_sealed, r.resolution_sealed, r.group_evidence, k.wrapped FROM reports r \
     LEFT JOIN object_keys k ON k.domain = $2 AND k.ref = r.id::text WHERE r.group_id = $1 \
     ORDER BY (r.status = 'open') DESC, r.created_at DESC, r.id DESC LIMIT $3";
const SUSPEND: &str = "INSERT INTO group_suspensions AS s (user_id, since) SELECT d.user_id, now() \
     FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET since = now(), lifted_at = NULL, lifted_by = NULL \
     WHERE s.lifted_at IS NOT NULL RETURNING s.user_id";
const LIFT: &str = "UPDATE group_suspensions SET lifted_at = now(), lifted_by = $2 \
     WHERE user_id = $1 AND lifted_at IS NULL RETURNING user_id";
const SUSPENDED: &str =
    "SELECT EXISTS (SELECT 1 FROM group_suspensions WHERE user_id = $1 AND lifted_at IS NULL)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupEvidence {
    pub group_id: Uuid,
    pub verified: bool,
    pub items: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGroupReport {
    pub reporter: UserId,
    pub group_id: Uuid,
    pub reason: ReportReason,
    pub note: String,
    pub items: Vec<serde_json::Value>,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModGroup {
    pub group_id: Uuid,
    pub family: Family,
    pub crew_tag: Option<String>,
    pub state: GroupState,
    pub members: i16,
    pub created_day: Date,
    pub reports_open: i64,
    pub messages_per_day: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupReport {
    pub id: Uuid,
    pub reason: ReportReason,
    pub details: String,
    pub reporter: Option<UserId>,
    pub status: ReportStatus,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<UserId>,
    pub resolution_note: Option<String>,
    pub evidence: GroupEvidence,
}

type EvidenceColumns = (Option<Uuid>, Option<Vec<u8>>, Option<Vec<u8>>);

type ReportColumns = (
    Uuid,
    String,
    Option<Uuid>,
    String,
    OffsetDateTime,
    Option<OffsetDateTime>,
    Option<Uuid>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspensionAction {
    Suspend,
    Lift,
}

impl SuspensionAction {
    pub const fn audit(self) -> &'static str {
        match self {
            SuspensionAction::Suspend => "group.suspend",
            SuspensionAction::Lift => "group.unsuspend",
        }
    }

    pub fn parse(value: &str) -> Result<SuspensionAction, InvalidValue> {
        match value {
            "suspend" => Ok(SuspensionAction::Suspend),
            "lift" => Ok(SuspensionAction::Lift),
            _ => Err(InvalidValue("suspension action")),
        }
    }
}

fn evidence_binding(row: &str) -> Binding<'_> {
    Binding::new(REPORTS, "group_evidence", row, 0)
}

const fn reportable(reason: ReportReason) -> bool {
    matches!(
        reason,
        ReportReason::Harassment
            | ReportReason::Spam
            | ReportReason::Illegal
            | ReportReason::Targeting
            | ReportReason::Other
    )
}

fn volume(rows: &[(Date, i32)], today: Date) -> Vec<i64> {
    (0..VOLUME_DAYS)
        .rev()
        .map(|back| {
            let day = today - Duration::days(back);
            rows.iter()
                .find(|(at, _)| *at == day)
                .map_or(0, |(_, count)| i64::from(*count))
        })
        .collect()
}

async fn open_report(
    store: &crate::Store,
    group: Uuid,
    row: ReportColumns,
) -> StoreResult<GroupReport> {
    let (
        id,
        reason,
        reporter,
        status,
        created_at,
        resolved_at,
        resolved_by,
        details,
        resolution,
        evidence,
        wrapped,
    ) = row;
    let name = id.hyphenated().to_string();
    let (Some(evidence), Some(wrapped)) = (evidence, wrapped) else {
        return Err(db::corrupt_row("group report"));
    };
    let dek = store.keys().unwrap(Domain::REPORT, &name, &wrapped).await?;
    let plain = keys::open_bytes(
        &dek,
        Purpose::GROUP_EVIDENCE,
        &evidence_binding(&name),
        &evidence,
    )?;
    let evidence: GroupEvidence =
        serde_json::from_slice(&plain).map_err(|_| db::corrupt_row("evidence"))?;
    if evidence.group_id != group {
        return Err(db::corrupt_row("evidence"));
    }
    let resolution_note = match resolution {
        Some(sealed) => Some(keys::open_text(
            Some(&dek),
            Purpose::REPORT_RESOLUTION,
            &report_binding("resolution_note", &name),
            Some(&sealed),
        )?),
        None => None,
    };
    Ok(GroupReport {
        id,
        reason: ReportReason::parse(&reason).map_err(|_| db::corrupt_row("report reason"))?,
        details: keys::open_text(
            Some(&dek),
            Purpose::REPORT_DETAILS,
            &report_binding("details", &name),
            details.as_deref(),
        )?,
        reporter: reporter.map(UserId),
        status: ReportStatus::parse(&status).map_err(|_| db::corrupt_row("report status"))?,
        created_at,
        resolved_at,
        resolved_by: resolved_by.map(UserId),
        resolution_note,
        evidence,
    })
}

impl Groups<'_> {
    pub async fn report(&self, report: &NewGroupReport) -> StoreResult<Uuid> {
        if !reportable(report.reason)
            || report.items.is_empty()
            || report.items.len() > REPORT_ITEMS_MAX
            || report.note.chars().count() > NOTE_MAX_CHARS
        {
            return Err(InvalidValue("group report").into());
        }
        let result = self
            .store()
            .timed("groups.report", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                let row = active(&mut tx, report.group_id, false).await?;
                let me = member_of(&mut tx, &tags, &row, report.reporter).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                let evidence = GroupEvidence {
                    group_id: row.group_id,
                    verified: report.verified,
                    items: report.items.clone(),
                };
                let plain = serde_json::to_vec(&evidence).map_err(|_| InvalidValue("evidence"))?;
                if plain.len() > EVIDENCE_MAX_BYTES {
                    return Err(InvalidValue("evidence").into());
                }
                let id = Uuid::now_v7();
                let name = id.hyphenated().to_string();
                let sealed = seal_report(store.keys(), &mut tx, id, &report.note, None).await?;
                let dek = store
                    .keys()
                    .object_key_or_create(&mut tx, Domain::REPORT, &name)
                    .await?;
                let evidence_sealed = keys::seal_bytes(
                    &dek,
                    Purpose::GROUP_EVIDENCE,
                    &evidence_binding(&name),
                    &plain,
                )?;
                let inserted = sqlx::query(INSERT)
                    .bind(id)
                    .bind(row.group_id)
                    .bind(report.reason.as_str())
                    .bind(report.reporter.0)
                    .bind(sealed.details)
                    .bind(evidence_sealed)
                    .execute(&mut *tx)
                    .await;
                match inserted {
                    Ok(_) => {}
                    Err(error) if db::unique_violation(&error, &["reports_open_group_user"]) => {
                        return Err(refused(Refusal::DuplicateReport));
                    }
                    Err(error) => return Err(db::db(error)),
                }
                tx.commit().await.map_err(db::db)?;
                Ok(id)
            })
            .await;
        counted("report", outcome(&result));
        result
    }

    pub async fn evidence(
        &self,
        report: Uuid,
        actor: &ModActor,
    ) -> StoreResult<Option<GroupEvidence>> {
        self.store()
            .timed("groups.evidence", async {
                let store = self.store();
                let mut tx = store.begin().await?;
                let row: Option<EvidenceColumns> =
                    sqlx::query_as(EVIDENCE)
                        .bind(report)
                        .bind(i16::from(Domain::REPORT.id()))
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db::db)?;
                let Some((Some(group), Some(sealed), Some(wrapped))) = row else {
                    return Ok(None);
                };
                let name = report.hyphenated().to_string();
                let dek = store.keys().unwrap(Domain::REPORT, &name, &wrapped).await?;
                let plain = keys::open_bytes(
                    &dek,
                    Purpose::GROUP_EVIDENCE,
                    &evidence_binding(&name),
                    &sealed,
                )?;
                let evidence: GroupEvidence =
                    serde_json::from_slice(&plain).map_err(|_| db::corrupt_row("evidence"))?;
                if evidence.group_id != group {
                    return Err(db::corrupt_row("evidence"));
                }
                audit::append(
                    store.keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: "group.report_evidence",
                        target_type: "report",
                        target_id: &name,
                        reason: "",
                        details: json!({"items": evidence.items.len(), "verified": evidence.verified}),
                    },
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                Ok(Some(evidence))
            })
            .await
    }

    pub async fn moderation(&self, page: &PageRequest) -> StoreResult<Page<ModGroup>> {
        let limit = db::limit(page.limit.min(50));
        let (at, after) = db::after_uuid(page)?;
        let day = at.map(|at| at.to_offset(time::UtcOffset::UTC).date());
        self.store()
            .timed("groups.moderation", async {
                let mut conn = self.store().acquire().await?;
                let mut ids: Vec<Uuid> = Vec::new();
                if after.is_none() {
                    let reported: Vec<(Uuid, i64)> = sqlx::query_as(REPORTED)
                        .bind(REPORTED_MAX)
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?;
                    ids.extend(reported.into_iter().map(|(group, _)| group));
                }
                let newest: Vec<Uuid> = sqlx::query_scalar(NEWEST)
                    .bind(day)
                    .bind(after)
                    .bind(db::fetch_limit(limit))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let more = newest.len() > limit;
                let paged: Vec<Uuid> = newest.into_iter().take(limit).collect();
                for group in &paged {
                    if !ids.contains(group) {
                        ids.push(*group);
                    }
                }
                let items = self.describe(&mut conn, &ids).await?;
                let next = if more {
                    paged.last().and_then(|last| {
                        items
                            .iter()
                            .find(|item| item.group_id == *last)
                            .map(|item| Keyset {
                                at: item.created_day.midnight().assume_utc(),
                                id: item.group_id.hyphenated().to_string(),
                            })
                    })
                } else {
                    None
                };
                Ok(Page { items, next })
            })
            .await
    }

    async fn describe(
        &self,
        conn: &mut sqlx::PgConnection,
        ids: &[Uuid],
    ) -> StoreResult<Vec<ModGroup>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<super::RawGroup> = sqlx::query_as(ROWS)
            .bind(ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let open: Vec<(Uuid, i64)> = sqlx::query_as(OPEN_REPORTS)
            .bind(ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let crews: Vec<Uuid> = rows.iter().filter_map(|row| row.crew_id).collect();
        let tags: Vec<(Uuid, String)> = if crews.is_empty() {
            Vec::new()
        } else {
            sqlx::query_as(TAGS)
                .bind(&crews)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?
        };
        let today = OffsetDateTime::now_utc().date();
        let volumes: Vec<(Uuid, Date, i32)> = sqlx::query_as(VOLUMES)
            .bind(ids)
            .bind(today - Duration::days(VOLUME_DAYS))
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(raw) = rows.iter().find(|row| row.group_id == *id) else {
                continue;
            };
            let row = raw.clone().into_row()?;
            let crew_tag = row.crew_id.and_then(|crew| {
                tags.iter()
                    .find(|(id, _)| *id == crew)
                    .map(|(_, tag)| tag.clone())
            });
            if row.family == Family::Crew && crew_tag.is_none() {
                continue;
            }
            let days: Vec<(Date, i32)> = volumes
                .iter()
                .filter(|(group, ..)| group == id)
                .map(|(_, day, n)| (*day, *n))
                .collect();
            out.push(ModGroup {
                group_id: row.group_id,
                family: row.family,
                crew_tag,
                state: row.state,
                members: row.members,
                created_day: row.created_day,
                reports_open: open
                    .iter()
                    .find(|(group, _)| group == id)
                    .map_or(0, |(_, n)| *n),
                messages_per_day: volume(&days, today),
            });
        }
        Ok(out)
    }

    pub async fn moderated(
        &self,
        group: Uuid,
        actor: &ModActor,
    ) -> StoreResult<Option<(ModGroup, Vec<GroupReport>)>> {
        self.store()
            .timed("groups.moderated", async {
                let store = self.store();
                let mut tx = store.begin().await?;
                let Some(found) = self.describe(&mut tx, &[group]).await?.pop() else {
                    return Ok(None);
                };
                let rows: Vec<ReportColumns> = sqlx::query_as(GROUP_REPORTS)
                    .bind(group)
                    .bind(i16::from(Domain::REPORT.id()))
                    .bind(GROUP_REPORTS_MAX)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let mut reports = Vec::with_capacity(rows.len());
                for row in rows {
                    reports.push(open_report(store, group, row).await?);
                }
                if !reports.is_empty() {
                    let target = group.hyphenated().to_string();
                    audit::append(
                        store.keys(),
                        &mut tx,
                        actor,
                        Entry {
                            action: "group.report_evidence",
                            target_type: "group",
                            target_id: &target,
                            reason: "",
                            details: json!({"reports": reports.len()}),
                        },
                    )
                    .await?;
                }
                tx.commit().await.map_err(db::db)?;
                Ok(Some((found, reports)))
            })
            .await
    }

    pub async fn close(&self, group: Uuid, actor: &ModActor, reason: &str) -> StoreResult<()> {
        let result = self
            .store()
            .timed("groups.close", async {
                let store = self.store();
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
                let Some(row) = load(&mut tx, group, true).await? else {
                    return Err(refused(Refusal::NotFound));
                };
                if !row.active() {
                    return Err(refused(Refusal::NotFound));
                }
                end_group(store, &mut tx, &row, GroupState::Closed).await?;
                let target = group.hyphenated().to_string();
                audit::append(
                    store.keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: "group.close",
                        target_type: "group",
                        target_id: &target,
                        reason,
                        details: json!({"family": row.family.as_str(), "members": row.members}),
                    },
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await;
        counted("close", outcome(&result));
        result
    }

    pub async fn suspend(
        &self,
        user: UserId,
        action: SuspensionAction,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<bool> {
        let result = self
            .store()
            .timed("groups.suspend", async {
                let store = self.store();
                let mut tx = store.begin().await?;
                let changed: Option<Uuid> = match action {
                    SuspensionAction::Suspend => sqlx::query_scalar(SUSPEND).bind(user.0),
                    SuspensionAction::Lift => {
                        sqlx::query_scalar(LIFT).bind(user.0).bind(actor.id.0)
                    }
                }
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
                if changed.is_none() {
                    let now: bool = sqlx::query_scalar(SUSPENDED)
                        .bind(user.0)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    let settled = now == (action == SuspensionAction::Suspend);
                    if !settled {
                        return Err(refused(Refusal::NotFound));
                    }
                    tx.commit().await.map_err(db::db)?;
                    return Ok(false);
                }
                let target = user.0.hyphenated().to_string();
                audit::append(
                    store.keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: action.audit(),
                        target_type: "user",
                        target_id: &target,
                        reason,
                        details: json!({}),
                    },
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                Ok(true)
            })
            .await;
        counted("suspend", outcome(&result));
        result
    }

    pub async fn suspended(&self, user: UserId) -> StoreResult<bool> {
        self.store()
            .timed("groups.suspended", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_scalar(SUSPENDED)
                    .bind(user.0)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn volume_fills_thirty_days_oldest_first() {
        let today = time::macros::date!(2026 - 11 - 09);
        let rows = vec![
            (today, 4),
            (today - Duration::days(29), 2),
            (today - Duration::days(40), 9),
        ];
        let days = volume(&rows, today);
        assert_eq!(days.len(), 30);
        assert_eq!(days.first(), Some(&2));
        assert_eq!(days.last(), Some(&4));
        assert_eq!(days.iter().sum::<i64>(), 6);
    }

    #[test]
    fn only_group_reasons_are_reportable() {
        assert!(reportable(ReportReason::Targeting));
        assert!(reportable(ReportReason::Harassment));
        assert!(!reportable(ReportReason::Copyright));
        assert!(!reportable(ReportReason::Impersonation));
        assert_eq!(SuspensionAction::parse("lift"), Ok(SuspensionAction::Lift));
        assert!(SuspensionAction::parse("ban").is_err());
        assert_eq!(SuspensionAction::Suspend.audit(), "group.suspend");
    }
}
