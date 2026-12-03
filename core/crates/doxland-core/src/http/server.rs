use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::ConnectInfo;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tower::ServiceExt;

pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_HEADERS: usize = 100;
pub const READ_BUFFER: usize = 64 * 1024;
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(15);
pub const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

fn report_open(name: &'static str, max: usize, connections: &Semaphore) {
    let open = max.saturating_sub(connections.available_permits());
    metrics::gauge!("doxland_core_open_connections", "listener" => name)
        .set(u32::try_from(open).map_or(f64::MAX, f64::from));
}

pub async fn serve(
    name: &'static str,
    listener: TcpListener,
    router: Router,
    max_connections: usize,
    mut shutdown: watch::Receiver<bool>,
) {
    let graceful = GracefulShutdown::new();
    let connections = Arc::new(Semaphore::new(max_connections));
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        .max_headers(MAX_HEADERS)
        .max_buf_size(READ_BUFFER)
        .keep_alive(true);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(pair) => pair,
                    Err(error) => {
                        metrics::counter!("doxland_core_accept_errors_total", "listener" => name).increment(1);
                        tracing::warn!(listener = name, io = ?error.kind(), "accept failed");
                        tokio::time::sleep(ACCEPT_BACKOFF).await;
                        continue;
                    }
                };
                let Ok(permit) = Arc::clone(&connections).try_acquire_owned() else {
                    metrics::counter!("doxland_core_connections_refused_total", "listener" => name).increment(1);
                    drop(stream);
                    continue;
                };
                if stream.set_nodelay(true).is_err() {
                    tracing::debug!(listener = name, "connection closed before it was configured");
                    continue;
                }
                report_open(name, max_connections, &connections);
                let service = router
                    .clone()
                    .map_request(move |mut request: http::Request<Incoming>| {
                        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer));
                        request
                    });
                let connection = builder.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
                let watched = graceful.watch(connection);
                let gauge = Arc::clone(&connections);
                tokio::spawn(async move {
                    if watched.await.is_err() {
                        tracing::debug!(listener = name, "connection closed with an error");
                    }
                    drop(permit);
                    report_open(name, max_connections, &gauge);
                });
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
    drop(listener);
    tokio::select! {
        () = graceful.shutdown() => tracing::info!(listener = name, "listener drained"),
        () = tokio::time::sleep(DRAIN_TIMEOUT) => tracing::warn!(listener = name, "listener drain timed out"),
    }
}
