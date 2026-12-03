use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use doxland_store::BlobHash;
use doxland_text::diff;

use crate::error::ApiError;
use crate::keys;
use crate::scope;
use crate::state::AppState;

pub const WAIT: Duration = Duration::from_secs(2);
pub const BUDGET: Duration = Duration::from_millis(1500);
pub const CACHE_TTL_SECS: u64 = 3600;
pub const CACHE_MAX_BYTES: usize = 1024 * 1024;
pub const CACHE_PLAIN_MAX_BYTES: usize = 8 * 1024 * 1024;
const ZSTD_LEVEL: i32 = 3;

#[derive(Debug, Clone)]
pub struct Side {
    pub blob: BlobHash,
    pub content: Arc<str>,
}

pub fn cacheable((from, to): (i32, i32)) -> bool {
    to.checked_sub(from) == Some(1)
}

fn cache_key(st: &AppState, old: &BlobHash, new: &BlobHash) -> String {
    st.valkey.key(&format!(
        "diff:{}:{}:{}",
        old.to_hex(),
        new.to_hex(),
        diff::VERSION
    ))
}

fn unpack(packed: &[u8]) -> Option<String> {
    if packed.len() > CACHE_MAX_BYTES {
        return None;
    }
    let plain = zstd::bulk::decompress(packed, CACHE_PLAIN_MAX_BYTES).ok()?;
    let text = String::from_utf8(plain).ok()?;
    let complete = text.starts_with("\"mode\":")
        && (text.ends_with("\"truncated\":false") || text.ends_with("\"truncated\":true"));
    complete.then_some(text)
}

async fn cached(st: &AppState, key: &str) -> Option<String> {
    let sealed = match st.valkey.get_bytes("diff_get", key).await {
        Ok(Some(sealed)) => sealed,
        Ok(None) => {
            keys::lookup(keys::DIFF_FAMILY, "miss");
            return None;
        }
        Err(_) => {
            keys::lookup(keys::DIFF_FAMILY, "unavailable");
            return None;
        }
    };
    let packed = keys::open_cached(
        st.store.keys(),
        keys::DIFF_FAMILY,
        key,
        &sealed,
        CACHE_MAX_BYTES,
    )
    .await;
    let body = packed.as_deref().and_then(|packed| unpack(packed));
    if body.is_some() {
        keys::lookup(keys::DIFF_FAMILY, "hit");
    } else {
        keys::lookup(keys::DIFF_FAMILY, "corrupt");
        tracing::warn!(kind = "diff_cache_corrupt", "cached diff could not be read");
        if st.valkey.delete("diff_del", key).await.is_err() {
            keys::stored(keys::DIFF_FAMILY, "unavailable");
        }
    }
    body
}

async fn remember(st: &AppState, key: &str, body: &str) {
    if body.len() > CACHE_PLAIN_MAX_BYTES {
        keys::stored(keys::DIFF_FAMILY, "too_large");
        return;
    }
    let packed = match zstd::bulk::compress(body.as_bytes(), ZSTD_LEVEL) {
        Ok(packed) if packed.len() <= CACHE_MAX_BYTES => packed,
        Ok(_) => {
            keys::stored(keys::DIFF_FAMILY, "too_large");
            return;
        }
        Err(_) => {
            keys::stored(keys::DIFF_FAMILY, "compress_failed");
            return;
        }
    };
    let Some(sealed) = keys::seal_cached(st.store.keys(), keys::DIFF_FAMILY, key, &packed).await
    else {
        keys::stored(keys::DIFF_FAMILY, "unsealed");
        return;
    };
    let outcome = match st
        .valkey
        .set_bytes_ex("diff_set", key, &sealed, CACHE_TTL_SECS)
        .await
    {
        Ok(()) => "stored",
        Err(_) => "unavailable",
    };
    keys::stored(keys::DIFF_FAMILY, outcome);
}

struct Outcome {
    body: String,
    mode: &'static str,
    timed_out: bool,
}

fn compute(old: &str, new: &str, deadline: Instant) -> Outcome {
    let timed_out = Cell::new(false);
    let mut expired = || {
        let over = Instant::now() >= deadline;
        if over {
            timed_out.set(true);
        }
        over
    };
    let result = diff::diff(old, new, &mut expired);
    Outcome {
        body: result.body_json(),
        mode: result.mode.as_str(),
        timed_out: timed_out.get(),
    }
}

pub async fn body(st: &AppState, old: Side, new: Side, cache: bool) -> Result<String, ApiError> {
    let key = cache.then(|| cache_key(st, &old.blob, &new.blob));
    if let Some(key) = key.as_deref()
        && let Some(body) = cached(st, key).await
    {
        metrics::counter!("doxland_core_diff_total", "mode" => "cached").increment(1);
        return Ok(body);
    }
    let started = Instant::now();
    let permit =
        match tokio::time::timeout(scope::bounded(WAIT), Arc::clone(&st.diffs).acquire_owned())
            .await
        {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => return Err(ApiError::internal()),
            Err(_) => {
                metrics::counter!("doxland_core_diff_refused_total").increment(1);
                return Err(ApiError::overloaded());
            }
        };
    let deadline = Instant::now() + scope::bounded(BUDGET);
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = compute(&old.content, &new.content, deadline);
        drop(permit);
        outcome
    })
    .await
    .map_err(|_| ApiError::internal())?;
    metrics::counter!("doxland_core_diff_total", "mode" => outcome.mode).increment(1);
    metrics::histogram!("doxland_core_diff_seconds").record(started.elapsed().as_secs_f64());
    if let Some(key) = key.as_deref()
        && !outcome.timed_out
    {
        remember(st, key, &outcome.body).await;
    }
    Ok(outcome.body)
}

pub fn response(paste_json: &str, from: i32, to: i32, body: &str) -> String {
    let from = u32::try_from(from).unwrap_or(0);
    let to = u32::try_from(to).unwrap_or(0);
    format!(
        "{{\"paste\":{paste_json},\"diff\":{}}}",
        diff::with_revisions(from, to, body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_adjacent_revisions_are_cached() {
        assert!(cacheable((1, 2)));
        assert!(cacheable((99, 100)));
        for pair in [(1, 3), (1, 100), (2, 2), (3, 2), (i32::MIN, i32::MAX)] {
            assert!(!cacheable(pair), "{pair:?}");
        }
        let pairs = (1..=100)
            .flat_map(|from| (from + 1..=100).map(move |to| (from, to)))
            .filter(|&pair| cacheable(pair))
            .count();
        assert_eq!(pairs, 99);
    }

    #[test]
    fn a_passed_deadline_is_reported_and_never_cached() {
        let old: String = (0..3000)
            .map(|i| format!("{}\n", i % 7))
            .collect::<Vec<_>>()
            .concat();
        let new: String = (0..3000)
            .map(|i| format!("{}\n", i % 5))
            .collect::<Vec<_>>()
            .concat();
        let late = compute(&old, &new, Instant::now());
        assert!(late.timed_out);
        assert_eq!(late.mode, "coarse");
        let on_time = compute("a\n", "b\n", Instant::now() + Duration::from_secs(5));
        assert!(!on_time.timed_out);
        assert_eq!(on_time.mode, "lines");
    }

    #[test]
    fn cache_entries_round_trip_and_reject_damage() {
        let body = compute("a\nb\n", "a\nc\n", Instant::now() + Duration::from_secs(5)).body;
        let packed = zstd::bulk::compress(body.as_bytes(), ZSTD_LEVEL).unwrap();
        assert_eq!(unpack(&packed).as_deref(), Some(body.as_str()));
        assert!(unpack(b"not zstd").is_none());
        let truncated =
            zstd::bulk::compress(&body.as_bytes()[..body.len() - 3], ZSTD_LEVEL).unwrap();
        assert!(unpack(&truncated).is_none());
        assert!(unpack(&vec![0u8; CACHE_MAX_BYTES + 1]).is_none());
    }

    #[test]
    fn responses_wrap_the_cached_body_with_the_revision_numbers() {
        let body = compute("a\n", "b\n", Instant::now() + Duration::from_secs(5)).body;
        let out = response("{\"id\":\"x\"}", 2, 3, &body);
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["paste"]["id"], "x");
        assert_eq!(parsed["diff"]["from"], 2);
        assert_eq!(parsed["diff"]["to"], 3);
        assert_eq!(parsed["diff"]["mode"], "lines");
    }
}
