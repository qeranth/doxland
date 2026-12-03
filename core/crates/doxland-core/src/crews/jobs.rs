use std::time::Instant;

use crate::jobs::Failure;
use crate::service::traced;
use crate::state::AppState;

const TEXT_BATCH: i64 = 200;

pub async fn sweep(st: &AppState) -> Result<(), Failure> {
    let started = Instant::now();
    let report = traced(st).crews().sweep().await.map_err(|error| {
        tracing::warn!(
            code = "crew_sweep_failed",
            kind = error.kind(),
            "crew sweep failed"
        );
        Failure("crew_sweep_failed")
    })?;
    for (what, rows) in [
        ("invites", report.invites),
        ("requests", report.requests),
        ("holds", report.holds),
        ("rotations", report.rotations),
    ] {
        metrics::counter!("doxland_core_crews_swept_total", "what" => what).increment(rows);
    }
    let due = traced(st)
        .crews()
        .texts_due(TEXT_BATCH)
        .await
        .map_err(|error| {
            tracing::warn!(
                code = "crew_text_due_failed",
                kind = error.kind(),
                "crew text checks were not queued"
            );
            Failure("crew_sweep_failed")
        })?;
    for (crew, version) in due {
        let data = serde_json::json!({"crew_id": crew, "version": version}).to_string();
        let id = crew.hyphenated().to_string();
        let at = crate::timefmt::seconds(crate::service::now());
        let fields: Vec<(&str, &str)> = vec![
            ("type", "crew.text"),
            ("v", "1"),
            ("crew_id", &id),
            ("at", &at),
            ("data", &data),
        ];
        st.valkey
            .publish_events(&[fields])
            .await
            .map_err(|_| Failure("valkey_unavailable"))?;
        metrics::counter!("doxland_core_crews_text_events_total", "outcome" => "resent")
            .increment(1);
    }
    metrics::histogram!("doxland_core_social_job_seconds", "job" => "crew.sweep")
        .record(started.elapsed().as_secs_f64());
    Ok(())
}
