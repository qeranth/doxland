use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use http::{HeaderValue, StatusCode, header};
use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tower_http::catch_panic::CatchPanicLayer;

use crate::crypto::random_bytes;
use crate::error::{ApiError, json_response};
use crate::http::{Listener, method_not_allowed, not_found, observe, panic_response};
use crate::state::AppState;
use crate::telemetry;

pub const CONCURRENCY: usize = 16;
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize)]
struct Status {
    status: &'static str,
}

pub fn router(state: &AppState, listener: Listener) -> Router {
    Router::new()
        .route("/metrics", get(metrics))
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(from_fn_with_state(listener, observe))
        .layer(CatchPanicLayer::custom(panic_response))
        .with_state(state.clone())
}

async fn metrics(State(st): State<AppState>) -> Response {
    st.pages.sweep(std::time::Instant::now());
    let mut response = Response::new(Body::from(telemetry::render()));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn healthz() -> Response {
    json_response(StatusCode::OK, &Status { status: "ok" })
}

async fn blob_dir_writable(st: &AppState) -> bool {
    let probe = st
        .blob_dir
        .join(format!(".readyz-{}", hex::encode(random_bytes::<8>())));
    let written = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&probe)
            .await?;
        file.write_all(b"ok").await?;
        file.sync_all().await
    }
    .await
    .is_ok();
    let removed = tokio::fs::remove_file(&probe).await.is_ok();
    written && removed
}

async fn readyz(State(st): State<AppState>) -> Response {
    let checks = async {
        let database = async {
            if !st.db.is_up() {
                return false;
            }
            let pinged = st.store.ping().await.is_ok();
            if !pinged {
                st.db.suspect();
            }
            pinged
        };
        let (database, valkey, blobs) =
            tokio::join!(database, st.valkey.probe(), blob_dir_writable(&st));
        let keys = st.store.keys().ready();
        for (check, ok) in [
            ("database", database),
            ("valkey", valkey.is_ok()),
            ("blob_dir", blobs),
            ("keys", keys),
        ] {
            metrics::gauge!("doxland_core_ready", "check" => check).set(if ok { 1.0 } else { 0.0 });
            if !ok {
                tracing::warn!(kind = "readiness", check, "readiness check failed");
            }
        }
        database && valkey.is_ok() && blobs && keys
    };
    match tokio::time::timeout(PROBE_TIMEOUT, checks).await {
        Ok(true) => json_response(StatusCode::OK, &Status { status: "ok" }),
        _ => ApiError::service_unavailable().into_response(),
    }
}
