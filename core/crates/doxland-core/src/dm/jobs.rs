use std::time::Instant;

use crate::jobs::Failure;
use crate::service::traced;
use crate::state::AppState;

pub async fn prune(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st).dm().prune().await.map_err(|error| {
        tracing::warn!(
            code = "dm_prune_failed",
            kind = error.kind(),
            "message prune failed"
        );
        Failure("dm_prune_failed")
    })?;
    for (what, rows) in [
        ("acked", report.acked),
        ("expired", report.expired),
        ("photos", report.photos),
        ("sends", report.sends),
        ("holds", report.holds),
        ("conversations", report.conversations),
        ("waits", report.waits),
        ("served", report.served),
        ("pairs", report.pairs),
    ] {
        metrics::counter!("doxland_core_dm_pruned_total", "what" => what).increment(rows);
    }
    metrics::gauge!("doxland_core_dm_queue_depth")
        .set(f64::from(u32::try_from(report.queue).unwrap_or(u32::MAX)));
    metrics::histogram!("doxland_core_social_job_seconds", "job" => "dm.prune")
        .record(started.elapsed().as_secs_f64());
    Ok(())
}
