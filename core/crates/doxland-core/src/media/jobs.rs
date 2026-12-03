use std::time::{Duration, Instant};

use doxland_store::media::Processed;

use super::retryable;
use crate::jobs::Failure;
use crate::service::{now, traced};
use crate::state::AppState;

const RUN_BUDGET: Duration = Duration::from_secs(90);
const EXPIRE_BATCH: u32 = 500;
const SWEEP_BATCH: u32 = 2_000;
const REEMIT_BATCH: u32 = 200;

fn store_failure(_: doxland_store::StoreError) -> Failure {
    Failure("store")
}

pub async fn process(st: &AppState) -> Result<(), Failure> {
    if !st.media.available() {
        return Ok(());
    }
    let started = Instant::now();
    let store = traced(st);
    let media = store.media();
    let config = st.media.config();
    let batch = u32::from(config.workers.max(1));
    loop {
        if started.elapsed() >= RUN_BUDGET {
            crate::jobs::again(st, crate::jobs::Kind::MediaProcess).await;
            break;
        }
        let claimed = media.claim_processing(batch).await.map_err(store_failure)?;
        if claimed.is_empty() {
            break;
        }
        let results = transcode_all(st, &claimed).await;
        for (item, result) in claimed.iter().zip(results) {
            match result {
                Ok(transcoded) => {
                    let processed = Processed {
                        transcoded,
                        phash_distance: config.phash_distance,
                        doc_threshold: config.doc_threshold,
                    };
                    media
                        .processed(item, Ok(processed))
                        .await
                        .map_err(store_failure)?;
                }
                Err(reason) if retryable(reason) => {
                    media
                        .retry_processing(item, reason)
                        .await
                        .map_err(store_failure)?;
                }
                Err(reason) => {
                    media
                        .processed(item, Err(reason))
                        .await
                        .map_err(store_failure)?;
                }
            }
        }
    }
    Ok(())
}

async fn transcode_all(
    st: &AppState,
    claimed: &[doxland_store::media::Claimed],
) -> Vec<Result<doxland_media::Transcoded, &'static str>> {
    let mut tasks = tokio::task::JoinSet::new();
    for (index, item) in claimed.iter().enumerate() {
        let media = st.media.clone();
        let input = zeroize::Zeroizing::new(item.input.to_vec());
        let orientation = item.orientation;
        tasks.spawn(async move { (index, media.transcode(&input, orientation).await) });
    }
    let mut out: Vec<Result<doxland_media::Transcoded, &'static str>> =
        claimed.iter().map(|_| Err("worker")).collect();
    while let Some(joined) = tasks.join_next().await {
        if let Ok((index, result)) = joined
            && let Some(slot) = out.get_mut(index)
        {
            *slot = result;
        }
    }
    out
}

pub async fn expire(st: &AppState) -> Result<(), Failure> {
    let store = traced(st);
    let media = store.media();
    let at = now();
    let report = media
        .expire(at, EXPIRE_BATCH)
        .await
        .map_err(store_failure)?;
    let removed = media
        .sweep_files(at, SWEEP_BATCH)
        .await
        .map_err(store_failure)?;
    let reemitted = media
        .reemit(at, REEMIT_BATCH)
        .await
        .map_err(store_failure)?;
    for (state, seconds) in media.oldest().await.map_err(store_failure)? {
        metrics::gauge!("doxland_core_photos_oldest_seconds", "state" => state.as_str())
            .set(f64::from(u32::try_from(seconds).unwrap_or(u32::MAX)));
    }
    if report.uploads + report.pruned + report.holds + removed + reemitted > 0 {
        tracing::info!(
            expired = report.uploads,
            pruned = report.pruned,
            holds_ended = report.holds,
            files_removed = removed,
            reemitted,
            "media expiry ran"
        );
    }
    Ok(())
}

pub async fn quota(st: &AppState) -> Result<(), Failure> {
    let pruned = traced(st)
        .media()
        .prune_quota(now().date())
        .await
        .map_err(store_failure)?;
    tracing::info!(pruned, "photo quota rows pruned");
    Ok(())
}
