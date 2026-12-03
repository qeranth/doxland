use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::threads::thread;
use super::{Dm, REPORT_ITEMS_MAX, Refusal, refused};
use crate::audit::{self, Entry};
use crate::db;
use crate::error::StoreResult;
use crate::keys;
use crate::rows::seal_report;
use crate::types::{InvalidValue, ModActor, ReportReason, UserId};

type EvidenceRow = (Option<Uuid>, Option<Vec<u8>>, Option<Vec<u8>>);

const REPORTS: &str = "core.reports";
const EVIDENCE_MAX_BYTES: usize = 327_680;
const INSERT: &str = "INSERT INTO reports (id, conv_id, reason, details, reporter_id, details_sealed, \
     evidence_sealed) VALUES ($1, $2, $3, '', $4, $5, $6)";
const EVIDENCE: &str = "SELECT r.conv_id, r.evidence_sealed, k.wrapped FROM reports r \
     LEFT JOIN object_keys k ON k.domain = $2 AND k.ref = r.id::text \
     WHERE r.id = $1 FOR SHARE OF r";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub seq: i64,
    pub minute: i64,
    pub from_device: Uuid,
    pub to_device: Uuid,
    pub record: String,
    pub fk: String,
    pub c_f: String,
    pub rt: String,
    pub verified: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessageReport {
    pub reporter: UserId,
    pub with: UserId,
    pub reason: ReportReason,
    pub note: String,
    pub items: Vec<EvidenceItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub conv_id: Uuid,
    pub verified: bool,
    pub items: Vec<EvidenceItem>,
}

fn evidence_binding(row: &str) -> Binding<'_> {
    Binding::new(REPORTS, "evidence", row, 0)
}

impl Dm<'_> {
    pub async fn report(&self, report: &NewMessageReport) -> StoreResult<(Uuid, bool)> {
        let reason_ok = matches!(
            report.reason,
            ReportReason::Harassment
                | ReportReason::Spam
                | ReportReason::Illegal
                | ReportReason::Other
        );
        if !reason_ok
            || report.items.is_empty()
            || report.items.len() > REPORT_ITEMS_MAX
            || report.note.chars().count() > 500
        {
            return Err(InvalidValue("message report").into());
        }
        self.store()
            .timed("dm.report", async {
                let mut tx = self.store().begin().await?;
                let Some(found) = thread(&mut tx, report.reporter, report.with, false).await?
                else {
                    return Err(refused(Refusal::NotFound));
                };
                let mut seqs: Vec<i64> = report.items.iter().map(|item| item.seq).collect();
                seqs.sort_unstable();
                seqs.dedup();
                if seqs.len() != report.items.len()
                    || seqs.iter().any(|seq| *seq < 1 || *seq >= found.next_seq)
                {
                    return Err(InvalidValue("message report").into());
                }
                let verified = report.items.iter().all(|item| item.verified);
                let evidence = Evidence {
                    conv_id: found.conv_id,
                    verified,
                    items: report.items.clone(),
                };
                let plain = serde_json::to_vec(&evidence).map_err(|_| InvalidValue("evidence"))?;
                if plain.len() > EVIDENCE_MAX_BYTES {
                    return Err(InvalidValue("evidence").into());
                }
                let id = Uuid::now_v7();
                let row = id.hyphenated().to_string();
                let sealed =
                    seal_report(self.store().keys(), &mut tx, id, &report.note, None).await?;
                let dek = self
                    .store()
                    .keys()
                    .object_key_or_create(&mut tx, Domain::REPORT, &row)
                    .await?;
                let evidence_sealed =
                    keys::seal_bytes(&dek, Purpose::DM_EVIDENCE, &evidence_binding(&row), &plain)?;
                let inserted = sqlx::query(INSERT)
                    .bind(id)
                    .bind(found.conv_id)
                    .bind(report.reason.as_str())
                    .bind(report.reporter.0)
                    .bind(sealed.details)
                    .bind(evidence_sealed)
                    .execute(&mut *tx)
                    .await;
                match inserted {
                    Ok(_) => {}
                    Err(error) if db::unique_violation(&error, &["reports_open_conv_user"]) => {
                        return Err(refused(Refusal::DuplicateReport));
                    }
                    Err(error) => return Err(db::db(error)),
                }
                tx.commit().await.map_err(db::db)?;
                metrics::counter!(
                    "doxland_store_dm_reports_total",
                    "verified" => if verified { "yes" } else { "no" }
                )
                .increment(1);
                Ok((id, verified))
            })
            .await
    }

    pub async fn evidence(&self, report: Uuid, actor: &ModActor) -> StoreResult<Option<Evidence>> {
        self.store()
            .timed("dm.evidence", async {
                let mut tx = self.store().begin().await?;
                let row: Option<EvidenceRow> = sqlx::query_as(EVIDENCE)
                        .bind(report)
                        .bind(i16::from(Domain::REPORT.id()))
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db::db)?;
                let Some((Some(conv), Some(sealed), Some(wrapped))) = row else {
                    return Ok(None);
                };
                let name = report.hyphenated().to_string();
                let dek = self
                    .store()
                    .keys()
                    .unwrap(Domain::REPORT, &name, &wrapped)
                    .await?;
                let plain = keys::open_bytes(&dek, Purpose::DM_EVIDENCE, &evidence_binding(&name), &sealed)?;
                let evidence: Evidence =
                    serde_json::from_slice(&plain).map_err(|_| db::corrupt_row("evidence"))?;
                if evidence.conv_id != conv {
                    return Err(db::corrupt_row("evidence"));
                }
                audit::append(
                    self.store().keys(),
                    &mut tx,
                    actor,
                    Entry {
                        action: "message.report_evidence",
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
}
