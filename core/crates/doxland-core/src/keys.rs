use std::time::{Duration, SystemTime, UNIX_EPOCH};

use doxland_seal::client::{Cause, KeydError, KeydState, Observer, POLL_INTERVAL, PROBE_GAP};
use doxland_seal::proto::{Op, Status};
use doxland_seal::registry::{Epoch, Purpose, PurposeKeyId};
use doxland_seal::{Binding, dxs1};
use doxland_store::Keys;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

pub const CACHE_TABLE: &str = "valkey";
pub const DOC_FAMILY: &str = "doxland:core:doc";
pub const DIFF_FAMILY: &str = "doxland:core:diff";

fn cache_epoch() -> u32 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    Epoch::Hour.number(now)
}

pub fn family_label(family: &str) -> &'static str {
    match family {
        DOC_FAMILY => "doc",
        DIFF_FAMILY => "diff",
        _ => "other",
    }
}

fn seal_error(family: &str, kind: &'static str) {
    metrics::counter!(
        "doxland_core_cache_seal_errors_total",
        "family" => family_label(family),
        "kind" => kind
    )
    .increment(1);
    tracing::warn!(
        code = "cache_seal",
        family = family_label(family),
        kind,
        "a cache record could not be sealed or opened"
    );
}

pub async fn seal_cached(keys: &Keys, family: &str, row: &str, data: &[u8]) -> Option<Vec<u8>> {
    let number = cache_epoch();
    let Ok(key) = keys.epoch(PurposeKeyId::CoreCache, number).await else {
        seal_error(family, "keys");
        return None;
    };
    let binding = Binding::new(CACHE_TABLE, family, row, number);
    let sealed = dxs1::seal_epoch(&key, Purpose::CORE_CACHE, &binding, data).ok();
    if sealed.is_none() {
        seal_error(family, "seal");
    }
    sealed
}

pub async fn open_cached(
    keys: &Keys,
    family: &str,
    row: &str,
    record: &[u8],
    max_plain: usize,
) -> Option<Zeroizing<Vec<u8>>> {
    let Ok(bound) = dxs1::sealed_len(&Purpose::CORE_CACHE, max_plain) else {
        seal_error(family, "bound");
        return None;
    };
    if record.len() > bound {
        seal_error(family, "oversized");
        return None;
    }
    let current = cache_epoch();
    let mut keyed = false;
    for number in [current, current.saturating_sub(1)] {
        let Ok(key) = keys.epoch(PurposeKeyId::CoreCache, number).await else {
            continue;
        };
        keyed = true;
        let binding = Binding::new(CACHE_TABLE, family, row, number);
        if let Ok(plain) = dxs1::open_epoch(&key, Purpose::CORE_CACHE, &binding, record) {
            if plain.len() <= max_plain {
                return Some(plain);
            }
            seal_error(family, "too_long");
            return None;
        }
    }
    seal_error(family, if keyed { "open" } else { "keys" });
    None
}

pub fn lookup(family: &str, outcome: &'static str) {
    metrics::counter!(
        "doxland_core_cache_lookups_total",
        "family" => family_label(family),
        "outcome" => outcome
    )
    .increment(1);
}

pub fn stored(family: &str, outcome: &'static str) {
    metrics::counter!(
        "doxland_core_cache_writes_total",
        "family" => family_label(family),
        "outcome" => outcome
    )
    .increment(1);
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Metrics;

fn op_name(op: Op) -> &'static str {
    match op {
        Op::Hello => "hello",
        Op::NewDek => "new_dek",
        Op::Unwrap => "unwrap",
        Op::Rewrap => "rewrap",
        Op::PurposeKey => "purpose_key",
        Op::GenUsage => "gen_usage",
        _ => "admin",
    }
}

impl Observer for Metrics {
    fn request(&self, op: Op, elapsed: Duration, status: Result<Status, KeydError>) {
        crate::telemetry::spent_keyd(elapsed);
        metrics::histogram!("doxland_keyd_request_seconds", "service" => "core", "op" => op_name(op))
            .record(elapsed.as_secs_f64());
        let code = match status {
            Ok(Status::Ok) => return,
            Ok(other) => other.code(),
            Err(error) => error.code(),
        };
        metrics::counter!("doxland_keyd_errors_total", "service" => "core", "status" => code)
            .increment(1);
    }

    fn unreachable(&self, op: Op, cause: Cause) {
        metrics::counter!(
            "doxland_keyd_unreachable_total",
            "service" => "core",
            "op" => op_name(op),
            "cause" => cause.label()
        )
        .increment(1);
    }

    fn state(&self, state: KeydState, keyring_revision: u64) {
        metrics::gauge!("doxland_keyd_state", "service" => "core").set(f64::from(state.gauge()));
        metrics::gauge!("doxland_keyd_keyring_revision", "service" => "core")
            .set(u32::try_from(keyring_revision).map_or(f64::MAX, f64::from));
    }
}

pub fn probe_wait(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
) -> std::time::Duration {
    last.map_or(std::time::Duration::ZERO, |at| {
        PROBE_GAP.saturating_sub(now.saturating_duration_since(at))
    })
}

pub fn spawn_poller(keys: Keys, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut warned = false;
        let mut last: Option<std::time::Instant> = None;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    metrics::counter!("doxland_core_keyd_probes_total", "source" => "interval")
                        .increment(1);
                }
                () = keys.keyd().probe_wanted() => {
                    tokio::time::sleep(probe_wait(last, std::time::Instant::now())).await;
                    metrics::counter!("doxland_core_keyd_probes_total", "source" => "refusal")
                        .increment(1);
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        keys.keyd().wipe();
                        keys.forget_derived();
                        return;
                    }
                }
            }
            last = Some(std::time::Instant::now());
            let _ = keys.keyd().hello().await;
            let snapshot = keys.keyd().snapshot();
            if snapshot.state != KeydState::Unsealed {
                keys.forget_derived();
            }
            if snapshot.revision_went_down && !warned {
                tracing::error!(
                    code = "keyring_rolled_back",
                    "the key service reports a lower keyring revision than before"
                );
                warned = true;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_probes_are_at_least_a_second_apart() {
        let now = std::time::Instant::now();
        assert_eq!(probe_wait(None, now), std::time::Duration::ZERO);
        assert_eq!(probe_wait(Some(now), now), PROBE_GAP);
        assert_eq!(
            probe_wait(Some(now), now + std::time::Duration::from_millis(400)),
            std::time::Duration::from_millis(600)
        );
        assert_eq!(
            probe_wait(Some(now), now + std::time::Duration::from_secs(3)),
            std::time::Duration::ZERO
        );
    }
}
