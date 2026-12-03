use bytes::Bytes;
use doxland_store::StoreError;
use http::{HeaderMap, StatusCode};
use serde_json::{Map, Value};

use crate::crypto::sha256;
use crate::error::ApiError;
use crate::principal::Ctx;
use crate::service::idempotency::{IdempotencyKey, scope_of};
use crate::service::traced;
use crate::state::AppState;

pub const LEASE_SECS: u32 = 60;
pub const STORED_MAX_BYTES: usize = 65_536;
const IN_PROGRESS: &str = "idempotency_in_progress";
const MISMATCH: &str = "idempotency_key_mismatch";
const QUOTA: &str = "idempotency_keys";
pub const LIVE_KEYS_MAX: u32 = 1000;
pub const CANONICAL_DEPTH_MAX: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    scope: String,
    key_hash: [u8; 32],
}

impl Claim {
    fn keyed(&self) -> (&str, &[u8; 32]) {
        (&self.scope, &self.key_hash)
    }
}

#[derive(Debug)]
pub enum Begun {
    Fresh(Claim),
    Replay { status: StatusCode, body: Bytes },
}

pub fn key_hash(scope: &str, operation: &str, key: &str) -> [u8; 32] {
    let mut input = Vec::with_capacity(32 + scope.len() + operation.len() + key.len());
    input.extend_from_slice(b"doxland-idem-v2|");
    input.extend_from_slice(scope.as_bytes());
    input.push(b'|');
    input.extend_from_slice(operation.as_bytes());
    input.push(b'|');
    input.extend_from_slice(key.as_bytes());
    sha256(&input)
}

fn depth_ok(value: &Value, depth: usize) -> bool {
    if depth > CANONICAL_DEPTH_MAX {
        return false;
    }
    match value {
        Value::Array(items) => items.iter().all(|item| depth_ok(item, depth + 1)),
        Value::Object(map) => map.values().all(|item| depth_ok(item, depth + 1)),
        _ => true,
    }
}

pub fn canonical(body: &[u8], params: &[(String, String)]) -> Vec<u8> {
    let parsed = if body.is_empty() {
        Some(Value::Null)
    } else {
        serde_json::from_slice::<Value>(body)
            .ok()
            .filter(|value| depth_ok(value, 0))
    };
    let body_value =
        parsed.unwrap_or_else(|| Value::String(format!("sha256:{}", hex::encode(sha256(body)))));
    let mut path = Map::new();
    for (name, value) in params {
        path.insert(name.clone(), Value::String(value.clone()));
    }
    let mut root = Map::new();
    root.insert("body".to_owned(), body_value);
    root.insert("path".to_owned(), Value::Object(path));
    root.insert("v".to_owned(), Value::from(2));
    serde_json::to_vec(&Value::Object(root)).unwrap_or_default()
}

pub fn fingerprint(body: &[u8], params: &[(String, String)]) -> [u8; 32] {
    sha256(&canonical(body, params))
}

pub fn record(result: &'static str) {
    metrics::counter!("doxland_api_idempotency_total", "owner" => "core", "result" => result)
        .increment(1);
}

pub async fn begin(
    st: &AppState,
    ctx: &Ctx,
    operation: &'static str,
    headers: &HeaderMap,
    body: &[u8],
    params: &[(String, String)],
) -> Result<Option<Begun>, ApiError> {
    let Some(key) = IdempotencyKey::from_headers(headers)? else {
        return Ok(None);
    };
    let scope = scope_of(ctx).ok_or_else(ApiError::forbidden)?;
    let claim = Claim {
        key_hash: key_hash(&scope, operation, key.expose()),
        scope,
    };
    let fingerprint = fingerprint(body, params);
    let outcome = traced(st)
        .api_idempotency_claim(
            claim.keyed(),
            operation,
            &fingerprint,
            LEASE_SECS,
            LIVE_KEYS_MAX,
        )
        .await;
    match outcome {
        Ok(None) => {
            record("created");
            Ok(Some(Begun::Fresh(claim)))
        }
        Ok(Some((status, stored))) => {
            record("replayed");
            let status = StatusCode::from_u16(status).map_err(|_| ApiError::internal())?;
            Ok(Some(Begun::Replay {
                status,
                body: Bytes::from(stored),
            }))
        }
        Err(StoreError::Conflict(code)) if code == IN_PROGRESS => {
            record("in_progress");
            Err(ApiError::idempotency_in_progress())
        }
        Err(StoreError::Conflict(code)) if code == MISMATCH => {
            record("mismatch");
            Err(ApiError::idempotency_key_mismatch())
        }
        Err(StoreError::LimitExceeded(name)) if name == QUOTA => {
            record("quota");
            Err(ApiError::idempotency_quota())
        }
        Err(error) => Err(error.into()),
    }
}

fn withhold(value: &mut Value, path: &str) -> bool {
    let mut node = value;
    let mut segments = path.split('.').peekable();
    while let Some(segment) = segments.next() {
        let Some(map) = node.as_object_mut() else {
            return false;
        };
        if segments.peek().is_none() {
            return match map.get_mut(segment) {
                Some(slot) if !slot.is_null() => {
                    *slot = Value::Null;
                    true
                }
                _ => false,
            };
        }
        let Some(next) = map.get_mut(segment) else {
            return false;
        };
        node = next;
    }
    false
}

pub fn stored_body(body: &[u8], secret: &[&str]) -> Option<Vec<u8>> {
    if secret.is_empty() || body.is_empty() {
        return Some(body.to_vec());
    }
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let mut withheld = false;
    for path in secret {
        withheld |= withhold(&mut value, path);
    }
    if withheld && let Some(map) = value.as_object_mut() {
        map.insert(
            "replay".to_owned(),
            serde_json::json!({"secret_withheld": true}),
        );
    }
    serde_json::to_vec(&value).ok()
}

pub async fn finish(
    st: &AppState,
    claim: &Claim,
    status: StatusCode,
    body: &[u8],
    secret: &[&str],
) {
    let stored = status
        .is_success()
        .then(|| stored_body(body, secret))
        .flatten()
        .filter(|stored| stored.len() <= STORED_MAX_BYTES);
    let outcome = if let Some(stored) = stored {
        traced(st)
            .api_idempotency_complete(claim.keyed(), status.as_u16(), &stored)
            .await
            .map(|_| ())
    } else {
        if status.is_success() {
            record("unstored");
        }
        traced(st).api_idempotency_release(claim.keyed()).await
    };
    if outcome.is_err() {
        metrics::counter!("doxland_api_idempotency_errors_total", "owner" => "core").increment(1);
        tracing::warn!(
            kind = "api_idempotency",
            "an idempotency record could not be completed"
        );
    }
}

pub const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_mins(10);
pub const PRUNE_BATCH: u32 = 500;
pub const PRUNE_ROUNDS: u32 = 20;

pub async fn prune(st: &AppState) -> u64 {
    let mut removed = 0;
    for _ in 0..PRUNE_ROUNDS {
        let Ok(count) = st.store.api_idempotency_prune(PRUNE_BATCH).await else {
            metrics::counter!("doxland_api_idempotency_errors_total", "owner" => "core")
                .increment(1);
            break;
        };
        removed += count;
        if count < u64::from(PRUNE_BATCH) {
            break;
        }
    }
    metrics::counter!("doxland_api_idempotency_pruned_total").increment(removed);
    removed
}

pub fn spawn_pruner(
    st: AppState,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(PRUNE_EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    prune(&st).await;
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

pub async fn abandon(st: &AppState, claim: &Claim) {
    if traced(st)
        .api_idempotency_release(claim.keyed())
        .await
        .is_err()
    {
        metrics::counter!("doxland_api_idempotency_errors_total", "owner" => "core").increment(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn fingerprints_ignore_member_order_and_whitespace_but_not_values_or_paths() {
        let path = params(&[("id", "Ab3dE5gH9jK1")]);
        let a = fingerprint(br#"{"b":1,"a":[1,2]}"#, &path);
        let b = fingerprint(b"{ \"a\" : [1, 2], \"b\" : 1 }", &path);
        assert_eq!(a, b);
        assert_ne!(a, fingerprint(br#"{"b":2,"a":[1,2]}"#, &path));
        assert_ne!(a, fingerprint(br#"{"b":1,"a":[2,1]}"#, &path));
        assert_ne!(
            a,
            fingerprint(br#"{"b":1,"a":[1,2]}"#, &params(&[("id", "Ab3dE5gH9jK2")]))
        );
        assert_ne!(fingerprint(b"", &path), fingerprint(b"null", &params(&[])));
        assert_ne!(
            fingerprint(b"not json", &path),
            fingerprint(b"not json!", &path)
        );
        assert_eq!(
            String::from_utf8(canonical(br#"{"z":1,"a":true}"#, &path)).unwrap(),
            r#"{"body":{"a":true,"z":1},"path":{"id":"Ab3dE5gH9jK1"},"v":2}"#
        );
    }

    #[test]
    fn key_hashes_separate_scopes_and_operations() {
        let base = key_hash("u:a", "createCollection", "client-key-0001");
        assert_ne!(base, key_hash("k:a", "createCollection", "client-key-0001"));
        assert_ne!(base, key_hash("u:a", "addComment", "client-key-0001"));
        assert_ne!(base, key_hash("u:a", "createCollection", "client-key-0002"));
        assert_eq!(
            base,
            sha256(b"doxland-idem-v2|u:a|createCollection|client-key-0001")
        );
    }

    #[test]
    fn deep_bodies_are_fingerprinted_by_their_bytes() {
        let deep = format!("{}1{}", "[".repeat(40), "]".repeat(40));
        let text = String::from_utf8(canonical(deep.as_bytes(), &[])).unwrap();
        assert!(text.contains("sha256:"));
    }

    #[test]
    fn secrets_are_withheld_from_stored_answers() {
        let body = br#"{"key":"doxland_secret","api_key":{"id":"x","token":"t"},"name":"n"}"#;
        let stored = stored_body(body, &["key", "api_key.token", "missing.path"]).unwrap();
        let value: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(value["key"], Value::Null);
        assert_eq!(value["api_key"]["token"], Value::Null);
        assert_eq!(value["api_key"]["id"], "x");
        assert_eq!(value["name"], "n");
        assert_eq!(value["replay"]["secret_withheld"], true);
        assert!(
            !String::from_utf8(stored)
                .unwrap()
                .contains("doxland_secret")
        );
        assert_eq!(stored_body(br#"{"a":1}"#, &[]).unwrap(), br#"{"a":1}"#);
        let untouched = stored_body(br#"{"name":"n"}"#, &["key"]).unwrap();
        assert!(!String::from_utf8(untouched).unwrap().contains("replay"));
        assert!(stored_body(b"not json", &["key"]).is_none());
    }
}
