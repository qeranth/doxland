use std::time::Instant;

use crate::jobs::Failure;
use crate::service::traced;
use crate::state::AppState;

pub async fn prune(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let (events, pooled) = traced(st).live().prune().await.map_err(|error| {
        tracing::warn!(
            code = "live_prune_failed",
            kind = error.kind(),
            "live prune failed"
        );
        Failure("live_prune_failed")
    })?;
    metrics::counter!("doxland_core_live_pruned_total", "what" => "events").increment(events);
    metrics::counter!("doxland_core_live_pruned_total", "what" => "random_pool").increment(pooled);
    metrics::histogram!("doxland_core_social_job_seconds", "job" => "live.prune")
        .record(started.elapsed().as_secs_f64());
    Ok(())
}
