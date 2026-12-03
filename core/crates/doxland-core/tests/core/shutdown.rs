use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use doxland_core::run::SHUTDOWN_BUDGET;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::common::{POW_SECRET, SCANNER_KEY, WEB_KEY};

const START_WAIT: Duration = Duration::from_mins(1);

fn free_addr() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

fn database_url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").expect("DATABASE_URL");
    let database = pool.connect_options().get_database().unwrap().to_owned();
    let (server, _) = base.rsplit_once('/').unwrap();
    format!("{server}/{database}")
}

async fn status_of(addr: SocketAddr, path: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(addr).await.ok()?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut head = vec![0u8; 12];
    stream.read_exact(&mut head).await.ok()?;
    std::str::from_utf8(&head[9..12]).ok()?.parse().ok()
}

fn spawn(pool: &PgPool, dir: &tempfile::TempDir, addrs: [SocketAddr; 3]) -> Child {
    let [public, internal, metrics] = addrs;
    let secret = |byte: u8| format!("{byte:02x}").repeat(32);
    let log = std::fs::File::create(dir.path().join("core.log")).unwrap();
    let blobs = dir.path().join("blobs");
    Command::new(env!("CARGO_BIN_EXE_doxland-core"))
        .env_clear()
        .env("DOXLAND_ENV", "qa")
        .env("DOXLAND_CORE_PUBLIC_ADDR", public.to_string())
        .env("DOXLAND_CORE_INTERNAL_ADDR", internal.to_string())
        .env("DOXLAND_CORE_METRICS_ADDR", metrics.to_string())
        .env("DOXLAND_CORE_DATABASE_URL", database_url(pool))
        .env("DOXLAND_CORE_DATABASE_MAX_CONNECTIONS", "4")
        .env(
            "DOXLAND_CORE_VALKEY_URL",
            std::env::var("DOXLAND_CORE_TEST_VALKEY_URL").expect("DOXLAND_CORE_TEST_VALKEY_URL"),
        )
        .env("DOXLAND_CORE_BLOB_DIR", &blobs)
        .env("DOXLAND_CORE_PUBLIC_BASE_URL", format!("http://{public}"))
        .env("DOXLAND_CORE_LOG", "info")
        .env("DOXLAND_KEYD_SOCKET", crate::testkeyd::socket())
        .env(
            "INTERNAL_HMAC_KEYS",
            format!("web-1:{WEB_KEY},scanner-1:{SCANNER_KEY}"),
        )
        .env("POW_SECRET", POW_SECRET)
        .env("DELETE_TOKEN_PEPPER", secret(0xe1))
        .env("API_KEY_PEPPER", secret(0xe2))
        .env("CURSOR_KEY", secret(0xe3))
        .env("ACCESS_TOKEN_KEY", secret(0xe4))
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap()
}

async fn wait_exit(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

#[sqlx::test(migrations = false)]
async fn sigterm_drains_the_listeners_and_exits_cleanly(pool: PgPool) {
    crate::testkeyd::keyd().await;
    let dir = tempfile::tempdir().unwrap();
    let addrs = [free_addr(), free_addr(), free_addr()];
    let mut child = spawn(&pool, &dir, addrs);
    let started = Instant::now();
    loop {
        if status_of(addrs[2], "/readyz").await == Some(200) {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "{}",
            std::fs::read_to_string(dir.path().join("core.log")).unwrap()
        );
        assert!(started.elapsed() < START_WAIT, "core did not become ready");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status_of(addrs[0], "/api/v1/health").await, Some(200));
    let idle = TcpStream::connect(addrs[0]).await.unwrap();
    let pid = rustix::process::Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
    let stopping = Instant::now();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let status = wait_exit(&mut child, SHUTDOWN_BUDGET + Duration::from_secs(5)).await;
    let log = std::fs::read_to_string(dir.path().join("core.log")).unwrap();
    let Some(status) = status else {
        child.kill().unwrap();
        panic!("core did not stop in time:\n{log}");
    };
    assert!(status.success(), "{status:?}\n{log}");
    assert!(
        stopping.elapsed() < SHUTDOWN_BUDGET,
        "{:?}",
        stopping.elapsed()
    );
    assert!(log.contains("shutdown requested"), "{log}");
    assert!(log.contains("doxland-core stopped"), "{log}");
    assert!(!log.contains("ERROR"), "{log}");
    drop(idle);
    assert_eq!(status_of(addrs[0], "/api/v1/health").await, None);
}
