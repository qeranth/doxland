use std::time::Instant;

use doxland_store::UserId;
use doxland_store::groups::MemberState;
use uuid::Uuid;

use super::verify;
use crate::jobs::Failure;
use crate::service::traced;
use crate::state::AppState;

pub const SUCCESSIONS_PER_RUN: i64 = 50;

fn failed(code: &'static str) -> impl Fn(crate::error::ApiError) -> Failure {
    move |_| {
        tracing::warn!(code, "group job step failed");
        Failure(code)
    }
}

pub async fn prune(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st).groups().prune().await.map_err(|error| {
        tracing::warn!(
            code = "groups_prune_failed",
            kind = error.kind(),
            "group prune failed"
        );
        Failure("groups_prune_failed")
    })?;
    for (what, rows) in [
        ("expired", report.expired),
        ("passed", report.passed),
        ("photos", report.photos),
        ("acked", report.acked),
        ("copies", report.copies),
        ("sends", report.sends),
        ("invites", report.invites),
        ("refusals", report.refusals),
        ("ended", report.ended),
        ("stale", report.stale),
        ("tagged", report.tagged),
        ("counters", report.counters),
    ] {
        metrics::counter!("doxland_core_groups_pruned_total", "what" => what).increment(rows);
    }
    metrics::gauge!("doxland_core_group_copies_pending").set(f64::from(
        u32::try_from(report.pending_copies).unwrap_or(u32::MAX),
    ));
    let settled = successions(st)
        .await
        .map_err(failed("groups_succession_failed"))?;
    metrics::counter!("doxland_core_groups_total", "op" => "succession", "outcome" => "settled")
        .increment(settled);
    metrics::histogram!("doxland_core_social_job_seconds", "job" => "groups.prune")
        .record(started.elapsed().as_secs_f64());
    Ok(())
}

pub async fn successions(st: &AppState) -> Result<u64, crate::error::ApiError> {
    let due = traced(st)
        .groups()
        .succession_due(SUCCESSIONS_PER_RUN)
        .await?;
    let mut settled = 0;
    for group in due {
        if succeed(st, group).await? {
            settled += 1;
        }
    }
    Ok(settled)
}

pub async fn succeed(st: &AppState, group: Uuid) -> Result<bool, crate::error::ApiError> {
    let (row, people) = traced(st).groups().facts(group).await?;
    if !row.succession_due {
        return Ok(false);
    }
    let state = verify::log_state(st, &row, None).await?;
    let Some(successor) = state.successor().map(|id| UserId(Uuid::from_bytes(id))) else {
        return Ok(false);
    };
    let present = people
        .iter()
        .any(|m| m.user == successor && m.state == MemberState::Member);
    if !present {
        tracing::warn!(
            code = "group_successor_absent",
            "the log's successor is no longer a member; waiting for the log to catch up"
        );
        return Ok(false);
    }
    traced(st)
        .groups()
        .succeed(group, None, successor)
        .await
        .map_err(Into::into)
}
