use std::time::Instant;

use crate::jobs::Failure;
use crate::service::traced;
use crate::state::AppState;

pub async fn prune(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st).friends().prune().await.map_err(|error| {
        tracing::warn!(
            code = "friends_prune_failed",
            kind = error.kind(),
            "friend prune failed"
        );
        Failure("friends_prune_failed")
    })?;
    for (what, rows) in [
        ("requests", report.requests),
        ("holds", report.holds),
        ("daily", report.daily),
    ] {
        metrics::counter!("doxland_core_friends_pruned_total", "what" => what).increment(rows);
    }
    if report.more {
        metrics::counter!("doxland_core_friends_prune_backlog_total").increment(1);
    }
    metrics::histogram!("doxland_core_social_job_seconds", "job" => "friends.prune")
        .record(started.elapsed().as_secs_f64());
    Ok(())
}
