use std::fs;
use std::os::unix::fs::PermissionsExt;

use doxland_store::{Store, StoreConfig, StoreError};

async fn config(blob_dir: std::path::PathBuf, max_connections: u32) -> StoreConfig {
    StoreConfig {
        database_url: std::env::var("DATABASE_URL").unwrap(),
        max_connections,
        blob_dir,
        keys: crate::keyd::store_keys().await,
    }
}

#[tokio::test]
async fn connect_creates_a_private_blob_directory() {
    let parent = tempfile::tempdir().unwrap();
    let blob_dir = parent.path().join("blobs");
    let store = Store::connect(&config(blob_dir.clone(), 2).await)
        .await
        .unwrap();
    store.ping().await.unwrap();
    assert_eq!(
        fs::metadata(&blob_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(fs::read_dir(&blob_dir).unwrap().count(), 0);
    let stats = store.pool_stats();
    assert!(stats.size >= 1 && stats.idle <= stats.size);
}

#[tokio::test]
async fn connect_refuses_shared_blob_directories_and_bad_settings() {
    let shared = tempfile::tempdir().unwrap();
    fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Store::connect(&config(shared.path().to_path_buf(), 2).await).await,
        Err(StoreError::Blob(_))
    ));
    let private = tempfile::tempdir().unwrap();
    assert!(matches!(
        Store::connect(&config(private.path().to_path_buf(), 0).await).await,
        Err(StoreError::Invalid(_))
    ));
    let mut bad = config(private.path().to_path_buf(), 2).await;
    bad.database_url = "not a url".to_owned();
    let error = Store::connect(&bad).await.unwrap_err();
    assert_eq!(error.op(), Some("connect"));
    assert_eq!(error.to_string(), "database error in connect: other");
    let debug = format!("{:?}", config(private.path().to_path_buf(), 2).await);
    assert!(debug.contains("<redacted>") && !debug.contains("postgres://"));
}

#[sqlx::test(migrations = false)]
async fn ping_fails_closed_on_a_read_only_database(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::from_pool(pool.clone(), dir.path(), crate::keyd::store_keys().await);
    store.ping().await.unwrap();
    let options = (*pool.connect_options()).clone();
    let read_only = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|conn, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only = on")
                    .execute(conn)
                    .await
                    .map(|_| ())
            })
        })
        .connect_with(options)
        .await
        .unwrap();
    let error = Store::from_pool(read_only, dir.path(), crate::keyd::store_keys().await)
        .ping()
        .await
        .unwrap_err();
    assert_eq!(error.op(), Some("ping"));
    assert_eq!(error.to_string(), "database error in ping: other");
}

#[sqlx::test(migrations = false)]
async fn reachable_opens_its_own_connection_and_reports_refusals(pool: sqlx::PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let options = (*pool.connect_options()).clone();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .unwrap();
    let held = single.acquire().await.unwrap();
    let store = Store::from_pool(single.clone(), dir.path(), crate::keyd::store_keys().await);
    tokio::time::timeout(std::time::Duration::from_secs(5), store.reachable())
        .await
        .expect("reachable must not wait for a pool slot")
        .unwrap();
    drop(held);
    let closed_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let refusing = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy_with(options.host("127.0.0.1").port(closed_port));
    let started = std::time::Instant::now();
    let error = Store::from_pool(refusing, dir.path(), crate::keyd::store_keys().await)
        .reachable()
        .await
        .unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(matches!(
        error,
        StoreError::Database {
            op: "reachable",
            kind: doxland_store::DbKind::Connection,
            source: sqlx::Error::Io(_),
        }
    ));
    assert_eq!(error.to_string(), "database error in reachable: connection");
}
