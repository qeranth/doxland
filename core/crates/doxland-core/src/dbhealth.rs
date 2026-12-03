use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use doxland_store::{Store, StoreError};
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub const PROBE_EVERY: Duration = Duration::from_secs(1);
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub const DOWN_FOR: Duration = Duration::from_secs(2);

const CANNOT_CONNECT_NOW: &str = "57P03";

#[derive(Debug)]
pub struct DbHealth {
    started: Instant,
    down_until_ms: AtomicU64,
    suspect: AtomicBool,
    reported_up: AtomicBool,
}

impl Default for DbHealth {
    fn default() -> DbHealth {
        DbHealth {
            started: Instant::now(),
            down_until_ms: AtomicU64::new(0),
            suspect: AtomicBool::new(false),
            reported_up: AtomicBool::new(true),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Up,
    Down(&'static str),
}

impl DbHealth {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub fn is_up(&self) -> bool {
        self.now_ms() >= self.down_until_ms.load(Ordering::Acquire)
    }

    pub fn suspect(&self) {
        self.suspect.store(true, Ordering::Release);
    }

    pub fn needs_probe(&self) -> bool {
        self.suspect.load(Ordering::Acquire) || !self.reported_up.load(Ordering::Acquire)
    }

    pub fn mark_down(&self, reason: &'static str) {
        let until = self
            .now_ms()
            .saturating_add(u64::try_from(DOWN_FOR.as_millis()).unwrap_or(u64::MAX));
        self.down_until_ms.fetch_max(until, Ordering::AcqRel);
        self.suspect.store(true, Ordering::Release);
        if self.reported_up.swap(false, Ordering::AcqRel) {
            tracing::warn!(
                kind = "database_down",
                reason,
                "database unreachable; refusing database routes at once"
            );
        }
        metrics::gauge!("doxland_core_db_up").set(0.0);
    }

    pub fn mark_up(&self) {
        self.down_until_ms.store(0, Ordering::Release);
        self.suspect.store(false, Ordering::Release);
        if !self.reported_up.swap(true, Ordering::AcqRel) {
            tracing::info!(kind = "database_up", "database reachable again");
        }
        metrics::gauge!("doxland_core_db_up").set(1.0);
    }

    pub fn apply(&self, verdict: Verdict) {
        match verdict {
            Verdict::Up => self.mark_up(),
            Verdict::Down(reason) => self.mark_down(reason),
        }
    }
}

pub fn classify<E>(outcome: Result<Result<(), StoreError>, E>) -> Verdict {
    match outcome {
        Err(_) => Verdict::Down("timeout"),
        Ok(Err(StoreError::Database {
            source: sqlx::Error::Io(_) | sqlx::Error::Tls(_),
            ..
        })) => Verdict::Down("unreachable"),
        Ok(Err(error)) if error.sqlstate().as_deref() == Some(CANNOT_CONNECT_NOW) => {
            Verdict::Down("not_accepting")
        }
        Ok(Ok(()) | Err(_)) => Verdict::Up,
    }
}

pub async fn probe(store: &Store, health: &DbHealth) -> Verdict {
    let verdict = classify(tokio::time::timeout(PROBE_TIMEOUT, store.reachable()).await);
    metrics::counter!(
        "doxland_core_db_probes_total",
        "result" => match verdict {
            Verdict::Up => "up",
            Verdict::Down(_) => "down",
        }
    )
    .increment(1);
    health.apply(verdict);
    verdict
}

pub fn spawn_probe(
    store: Store,
    health: std::sync::Arc<DbHealth>,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    metrics::gauge!("doxland_core_db_up").set(1.0);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(PROBE_EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if health.needs_probe() {
                        probe(&store, &health).await;
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_healthy_database_is_not_probed_until_a_request_raises_suspicion() {
        let health = DbHealth::default();
        assert!(health.is_up());
        assert!(!health.needs_probe());
        health.suspect();
        assert!(health.is_up());
        assert!(health.needs_probe());
        health.mark_up();
        assert!(!health.needs_probe());
    }

    #[test]
    fn down_lasts_for_the_window_and_keeps_the_probe_running() {
        let health = DbHealth::default();
        health.mark_down("unreachable");
        assert!(!health.is_up());
        assert!(health.needs_probe());
        health
            .down_until_ms
            .store(health.now_ms().saturating_sub(1), Ordering::Release);
        assert!(health.is_up());
        assert!(health.needs_probe(), "an expired window still probes");
        health.mark_up();
        assert!(health.is_up());
        assert!(!health.needs_probe());
    }

    #[test]
    fn repeated_failures_never_shorten_the_window() {
        let health = DbHealth::default();
        health.mark_down("unreachable");
        let first = health.down_until_ms.load(Ordering::Acquire);
        health
            .down_until_ms
            .store(first.saturating_add(60_000), Ordering::Release);
        health.mark_down("timeout");
        assert_eq!(
            health.down_until_ms.load(Ordering::Acquire),
            first.saturating_add(60_000)
        );
    }

    #[test]
    fn only_unreachable_or_refusing_servers_count_as_down() {
        assert_eq!(classify::<()>(Ok(Ok(()))), Verdict::Up);
        assert_eq!(classify::<()>(Err(())), Verdict::Down("timeout"));
        let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert_eq!(
            classify::<()>(Ok(Err(StoreError::database(
                "probe",
                sqlx::Error::Io(refused)
            )))),
            Verdict::Down("unreachable")
        );
        assert_eq!(
            classify::<()>(Ok(Err(StoreError::database(
                "probe",
                sqlx::Error::PoolTimedOut
            )))),
            Verdict::Up,
            "a busy pool is not an outage"
        );
        assert_eq!(
            classify::<()>(Ok(Err(StoreError::database(
                "probe",
                sqlx::Error::Protocol("unexpected".to_owned())
            )))),
            Verdict::Up
        );
    }
}
