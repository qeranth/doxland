use std::sync::Arc;
use std::time::{Duration, Instant};

use doxland_intel::{Detection, Source, detect_syntax};

use crate::scope;
use crate::state::AppState;

pub const WAIT: Duration = Duration::from_secs(1);

pub fn fallback() -> Detection {
    Detection {
        syntax: "text",
        confidence: 0,
        source: Source::Fallback,
    }
}

pub async fn run(st: &AppState, title: &str, content: Arc<str>) -> Detection {
    let started = Instant::now();
    let Ok(Ok(permit)) = tokio::time::timeout(
        scope::bounded(WAIT),
        Arc::clone(&st.detections).acquire_owned(),
    )
    .await
    else {
        metrics::counter!("doxland_core_detect_total", "source" => "fallback").increment(1);
        tracing::debug!(
            kind = "detect_no_slot",
            "no detection slot, syntax left as text"
        );
        return fallback();
    };
    let title = title.to_owned();
    let found = tokio::task::spawn_blocking(move || {
        let found = detect_syntax(&title, &content);
        drop(permit);
        found
    })
    .await
    .unwrap_or_else(|_| fallback());
    metrics::counter!("doxland_core_detect_total", "source" => found.source.as_str()).increment(1);
    metrics::histogram!("doxland_core_detect_seconds").record(started.elapsed().as_secs_f64());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_detections_mark_the_syntax_as_detected() {
        assert!(!fallback().detected());
        assert_eq!(fallback().source.as_str(), "fallback");
        assert!(detect_syntax("", "#!/bin/sh\necho hi\n").detected());
    }
}
