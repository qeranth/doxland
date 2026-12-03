use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use doxland_seal::Principal;
use doxland_seal::client::{Keyd, KeydConfig};
use doxland_store::{Keys, Store, StoreConfig};
use tokio::net::{TcpListener, TcpSocket};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

use crate::cache;
use crate::config::Config;
use crate::dbhealth;
use crate::http::{self, Listener, Trust, server};
use crate::jobs;
use crate::state::{AppState, Settings};
use crate::telemetry;
use crate::trace;
use crate::valkey::{PREFIX, Valkey};

const PUBLIC_CONNECTIONS: usize = 2048;
const INTERNAL_CONNECTIONS: usize = 512;
const METRICS_CONNECTIONS: usize = 32;
const LISTEN_BACKLOG: u32 = 1024;
pub const SHUTDOWN_BUDGET: Duration = Duration::from_secs(20);
pub const FINAL_FLUSH_RESERVE: Duration = Duration::from_secs(3);
const EVENTS_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    #[error("database unavailable")]
    Database,
    #[error("blob directory unusable")]
    BlobDir,
    #[error("migration failed")]
    Migration,
    #[error("valkey unavailable")]
    Valkey,
    #[error("listener could not bind")]
    Bind,
    #[error("signal handler unavailable")]
    Signal,
    #[error("runtime task failed")]
    Runtime,
}

pub fn keys(config: &Config) -> Keys {
    let mut keyd = KeydConfig::new(config.keyd_socket.clone(), Principal::Core);
    keyd.observer = Some(Arc::new(crate::keys::Metrics));
    Keys::new(Keyd::new(keyd))
}

async fn connect_store(config: &Config, keys: Keys) -> Result<Store, StartError> {
    let store = Store::connect(&StoreConfig {
        database_url: config.database_url.expose().to_owned(),
        max_connections: config.database_max_connections,
        blob_dir: config.blob_dir.clone(),
        keys,
    })
    .await
    .map_err(|error| {
        let kind = error.kind();
        tracing::error!(
            kind = "store_connect",
            code = kind,
            "the store could not start"
        );
        match error {
            doxland_store::StoreError::Blob(_) => StartError::BlobDir,
            _ => StartError::Database,
        }
    })?;
    store.migrate().await.map_err(|error| {
        tracing::error!(
            kind = "store_migrate",
            code = error.kind(),
            "migrations failed"
        );
        StartError::Migration
    })?;
    Ok(store)
}

pub async fn migrate(config: &Config) -> Result<(), StartError> {
    connect_store(config, keys(config)).await?;
    tracing::info!("core schema migrated");
    Ok(())
}

pub async fn build_state(config: &Config) -> Result<AppState, StartError> {
    let keys = keys(config);
    match keys.keyd().hello().await {
        Ok(hello) => tracing::info!(
            kind = "keyd",
            unsealed = hello.unsealed,
            keyring_revision = hello.keyring_revision,
            "key service answered at start"
        ),
        Err(error) => tracing::warn!(
            kind = "keyd",
            code = error.code(),
            "key service did not answer at start; data routes stay closed until it does"
        ),
    }
    metrics::gauge!("doxland_core_ready", "check" => "keys").set(if keys.ready() {
        1.0
    } else {
        0.0
    });
    let store = connect_store(config, keys).await?;
    let valkey = Valkey::connect(&config.valkey_url, PREFIX)
        .await
        .map_err(|_| StartError::Valkey)?;
    crate::intel::warm().await;
    Ok(AppState::new(
        store,
        valkey,
        Settings::from_config(config),
        crate::intel::Slots::default(),
    ))
}

pub fn internal_router(state: &AppState) -> axum::Router {
    let listener = Listener::new("internal", http::internal::CONCURRENCY, Trust::Loopback);
    http::internal::router(state, listener.clone()).merge(crate::api::session(state, listener))
}

fn bind(addr: SocketAddr, name: &'static str, reuse_port: bool) -> Result<TcpListener, StartError> {
    let socket = if addr.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    };
    socket
        .and_then(|socket| {
            socket.set_reuseaddr(true)?;
            socket.set_reuseport(reuse_port)?;
            socket.bind(addr)?;
            socket.listen(LISTEN_BACKLOG)
        })
        .map_err(|error| {
            tracing::error!(listener = name, io = ?error.kind(), "bind failed");
            StartError::Bind
        })
}

fn install_tracer(config: &Config) -> Option<tokio::sync::mpsc::Receiver<trace::FinishedSpan>> {
    let (queue, spans) = match &config.otlp_endpoint {
        Some(_) => {
            let (sender, receiver) = tokio::sync::mpsc::channel(trace::QUEUE_CAPACITY);
            (Some(sender), Some(receiver))
        }
        None => (None, None),
    };
    if !trace::install(config.trace_sample_ratio, queue) {
        tracing::warn!(kind = "tracer", "tracer already installed");
    }
    spans
}

fn spawn_workers(
    state: &AppState,
    config: &Config,
    spans: Option<tokio::sync::mpsc::Receiver<trace::FinishedSpan>>,
    shutdown: &watch::Receiver<bool>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut workers = jobs::spawn(state, shutdown);
    state.events.set_max(config.event_streams_max);
    let listener_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(EVENTS_CONNECT_TIMEOUT)
        .connect_lazy(config.database_url.expose());
    if let Ok(pool) = listener_pool {
        workers.push(crate::api::events::listen::spawn(
            state.clone(),
            pool,
            shutdown.clone(),
        ));
    } else {
        tracing::error!(
            kind = "events_listener",
            "the event listener has no database settings; streams carry only rechecked counts"
        );
    }
    workers.push(crate::api::idem::spawn_pruner(
        state.clone(),
        shutdown.clone(),
    ));
    workers.push(state.valkey.spawn_probe(shutdown.clone()));
    workers.push(crate::keys::spawn_poller(
        state.store.keys().clone(),
        shutdown.clone(),
    ));
    workers.push(dbhealth::spawn_probe(
        state.store.clone(),
        Arc::clone(&state.db),
        shutdown.clone(),
    ));
    if let Some(tailer) = cache::spawn_tailer(
        state.valkey.clone(),
        Arc::clone(&state.cache),
        shutdown.clone(),
    ) {
        workers.push(tailer);
    }
    if let (Some(endpoint), Some(spans)) = (config.otlp_endpoint.clone(), spans) {
        workers.push(trace::spawn_exporter(endpoint, spans, shutdown.clone()));
    }
    workers
}

pub async fn run(config: Config) -> Result<(), StartError> {
    telemetry::install();
    let spans = install_tracer(&config);
    let state = build_state(&config).await?;
    let public = bind(config.public_addr, "public", true)?;
    let internal = bind(config.internal_addr, "internal", true)?;
    let metrics = bind(config.metrics_addr, "metrics", false)?;
    let mut terminate = signal(SignalKind::terminate()).map_err(|_| StartError::Signal)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|_| StartError::Signal)?;
    let (stop, shutdown) = watch::channel(false);

    let workers = spawn_workers(&state, &config, spans, &shutdown);
    let servers = [
        tokio::spawn(server::serve(
            "public",
            public,
            http::public::router(
                &state,
                Listener::new(
                    "public",
                    http::public::CONCURRENCY,
                    Trust::proxies(&config.trusted_proxies),
                ),
            ),
            PUBLIC_CONNECTIONS,
            shutdown.clone(),
        )),
        tokio::spawn(server::serve(
            "internal",
            internal,
            internal_router(&state),
            INTERNAL_CONNECTIONS,
            shutdown.clone(),
        )),
        tokio::spawn(server::serve(
            "metrics",
            metrics,
            http::ops::router(
                &state,
                Listener::new("metrics", http::ops::CONCURRENCY, Trust::Loopback),
            ),
            METRICS_CONNECTIONS,
            shutdown.clone(),
        )),
    ];
    tracing::info!(
        public = %config.public_addr,
        internal = %config.internal_addr,
        metrics = %config.metrics_addr,
        cache_mb = config.cache_mb,
        tracing_export = config.otlp_endpoint.is_some(),
        "doxland-core started"
    );
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    shut_down(&state, &stop, servers, workers).await;
    Ok(())
}

async fn shut_down(
    state: &AppState,
    stop: &watch::Sender<bool>,
    servers: [tokio::task::JoinHandle<()>; 3],
    workers: Vec<tokio::task::JoinHandle<()>>,
) {
    let stopping = std::time::Instant::now();
    tracing::info!("shutdown requested");
    if stop.send(true).is_err() {
        tracing::warn!("shutdown signal had no receivers");
    }
    let drained = tokio::time::timeout(
        SHUTDOWN_BUDGET.saturating_sub(FINAL_FLUSH_RESERVE),
        stop_tasks(servers, workers),
    )
    .await;
    match drained {
        Ok(abnormal) if abnormal > 0 => tracing::warn!(
            kind = "shutdown",
            abnormal,
            "tasks ended abnormally during shutdown"
        ),
        Ok(_) => {}
        Err(_) => {
            metrics::counter!("doxland_core_shutdown_overruns_total").increment(1);
            tracing::warn!(
                kind = "shutdown",
                "listeners or jobs were still busy when the shutdown budget ran out"
            );
        }
    }
    let flush_budget = SHUTDOWN_BUDGET
        .saturating_sub(stopping.elapsed())
        .max(FINAL_FLUSH_RESERVE.saturating_sub(Duration::from_secs(1)));
    match tokio::time::timeout(flush_budget, jobs::flush_views(state)).await {
        Ok(Ok(())) => {}
        Ok(Err(failure)) => tracing::warn!(
            kind = "views_final_flush",
            code = failure.0,
            "final view flush failed"
        ),
        Err(_) => tracing::warn!(
            kind = "views_final_flush",
            code = "timeout",
            "final view flush ran out of time"
        ),
    }
    tracing::info!(
        duration_ms = u64::try_from(stopping.elapsed().as_millis()).unwrap_or(u64::MAX),
        "doxland-core stopped"
    );
}

async fn stop_tasks(
    servers: impl IntoIterator<Item = tokio::task::JoinHandle<()>>,
    workers: Vec<tokio::task::JoinHandle<()>>,
) -> usize {
    let mut tasks = tokio::task::JoinSet::new();
    for handle in servers.into_iter().chain(workers) {
        tasks.spawn(handle);
    }
    let mut abnormal = 0;
    while let Some(joined) = tasks.join_next().await {
        if !matches!(joined, Ok(Ok(()))) {
            abnormal += 1;
        }
    }
    abnormal
}
