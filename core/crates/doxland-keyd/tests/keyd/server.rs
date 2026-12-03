use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use doxland_keyd::cli;
use doxland_keyd::ctl::{self, Command, Output};
use doxland_keyd::files;
use doxland_keyd::server::{self, Auth, Listener, Role};
use doxland_keyd::sys::Arena;
use doxland_seal::client::{Keyd, KeydConfig, KeydError, KeydState};
use doxland_seal::proto::{Op, RekeyMethods, Status};
use doxland_seal::registry::Epoch;
use doxland_seal::{Domain, Principal, PurposeKeyId};

struct Running {
    dir: tempfile::TempDir,
    share: String,
    wake: Option<OwnedFd>,
    thread: Option<JoinHandle<u8>>,
}

impl Running {
    fn socket(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn stop(&mut self) -> u8 {
        drop(self.wake.take());
        self.thread.take().map_or(0, |t| t.join().unwrap())
    }
}

fn start(uid_offset: u32) -> Running {
    let dir = tempfile::tempdir().unwrap();
    let mut printed = Vec::new();
    cli::create(
        dir.path(),
        RekeyMethods {
            passphrase: false,
            shares: Some((1, 1)),
        },
        (65_536, 2),
        &mut printed,
    )
    .unwrap();
    let share = String::from_utf8(printed).unwrap().trim().to_owned();
    let bind = |name: &str| OwnedFd::from(UnixListener::bind(dir.path().join(name)).unwrap());
    let listeners = vec![
        (bind("core.sock"), Role::Service(Some(Principal::Core))),
        (bind("web.sock"), Role::Service(Some(Principal::Web))),
        (bind("admin.sock"), Role::Admin),
    ];
    let (keep, wake) = server::wake_pair().unwrap();
    let path = files::keyring_path(dir.path());
    let uid = rustix::process::getuid().as_raw() + uid_offset;
    let thread = std::thread::spawn(move || {
        let arena = Arena::new(32, true).unwrap();
        let file = files::read_keyring(&path).unwrap();
        let listeners = listeners
            .into_iter()
            .map(|(fd, role)| Listener { fd, role })
            .collect();
        cli::run(arena, path, file, listeners, Auth::Qa { uid }, &wake, false)
    });
    Running {
        dir,
        share,
        wake: Some(keep),
        thread: Some(thread),
    }
}

fn client(path: PathBuf, principal: Principal) -> Keyd {
    Keyd::new(KeydConfig::new(path, principal))
}

async fn admin(socket: &Path, op: Op, fields: Vec<u8>) -> Result<Vec<u8>, String> {
    let socket = socket.to_path_buf();
    tokio::task::spawn_blocking(move || {
        ctl::call(&socket, op, &fields)
            .map(|body| body.to_vec())
            .map_err(|e| e.message())
    })
    .await
    .unwrap()
}

async fn unseal(running: &Running) {
    let mut payload = vec![u8::try_from(running.share.len()).unwrap()];
    payload.extend_from_slice(running.share.as_bytes());
    admin(&running.socket("admin.sock"), Op::UnsealShare, payload)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn services_use_their_own_sockets_end_to_end() {
    let mut running = start(0);
    let core = client(running.socket("core.sock"), Principal::Core);
    let hello = core.hello().await.unwrap();
    assert!(!hello.unsealed);
    assert_eq!(hello.principal, Principal::Core.id());
    assert_eq!(core.state(), KeydState::Sealed);
    assert_eq!(
        core.new_dek(Domain::PASTE, "AbCdEfGh1234").await.err(),
        Some(KeydError::Sealed)
    );
    unseal(&running).await;
    assert!(core.hello().await.unwrap().unsealed);
    assert_eq!(core.state(), KeydState::Unsealed);
    let (dek, wrapped) = core.new_dek(Domain::PASTE, "AbCdEfGh1234").await.unwrap();
    assert_eq!(
        core.unwrap(Domain::PASTE, "AbCdEfGh1234", &wrapped)
            .await
            .unwrap(),
        dek
    );
    let mut items = Vec::new();
    let mut expected = Vec::new();
    let refs: Vec<String> = (0..300).map(|i| format!("{i:064}")).collect();
    for reference in &refs {
        let (key, wrapped) = core.new_dek(Domain::NOTE, reference).await.unwrap();
        items.push((Domain::NOTE, reference.as_str(), wrapped));
        expected.push(key);
    }
    let fresh = client(running.socket("core.sock"), Principal::Core);
    fresh.hello().await.unwrap();
    let opened = fresh.unwrap_many(&items).await.unwrap();
    assert_eq!(opened.len(), 300);
    for (got, want) in opened.into_iter().zip(expected) {
        assert_eq!(got.unwrap(), want);
    }
    let wrong = fresh
        .unwrap(Domain::NOTE, "AbCdEfGh1234", &wrapped)
        .await
        .err();
    assert_eq!(wrong, Some(KeydError::Status(Status::AuthFailed)));
    let (version, _) = core.purpose_key(PurposeKeyId::CoreIds, 0).await.unwrap();
    assert_eq!(version, 1);
    let day = Epoch::Day.number(doxland_keyd::log::unix_now());
    let ip_core = core.epoch_key(PurposeKeyId::Ip, day).await.unwrap();
    let web = client(running.socket("web.sock"), Principal::Web);
    web.hello().await.unwrap();
    assert_eq!(web.epoch_key(PurposeKeyId::Ip, day).await.unwrap(), ip_core);
    assert!(web.new_dek(Domain::WEB_USER, "user").await.is_ok());
    assert_eq!(
        web.new_dek(Domain::PASTE, "AbCdEfGh1234").await.err(),
        Some(KeydError::Status(Status::Denied))
    );
    assert_eq!(
        web.purpose_key(PurposeKeyId::CoreIds, 0).await.err(),
        Some(KeydError::Status(Status::Denied))
    );
    let impostor = client(running.socket("web.sock"), Principal::Core);
    impostor.hello().await.unwrap();
    assert_eq!(
        impostor.new_dek(Domain::PASTE, "AbCdEfGh1234").await.err(),
        Some(KeydError::Status(Status::Denied))
    );
    let mut text = Vec::new();
    let admin_socket = running.socket("admin.sock");
    let status_text = tokio::task::spawn_blocking(move || {
        ctl::run(&admin_socket, &Command::Status(Output::Json), &mut text).unwrap();
        String::from_utf8(text).unwrap()
    })
    .await
    .unwrap();
    assert!(status_text.contains("\"state\":\"unsealed\""));
    assert!(status_text.contains("\"core\":"));
    let before = core.snapshot().wipes;
    admin(&running.socket("admin.sock"), Op::Seal, Vec::new())
        .await
        .unwrap();
    assert!(!core.hello().await.unwrap().unsealed);
    assert_eq!(core.state(), KeydState::Sealed);
    assert!(core.snapshot().wipes > before);
    assert_eq!(
        core.unwrap(Domain::PASTE, "AbCdEfGh1234", &wrapped)
            .await
            .err(),
        Some(KeydError::Sealed)
    );
    let denied = admin(&running.socket("core.sock"), Op::Status, Vec::new()).await;
    assert!(denied.is_err());
    assert_eq!(running.stop(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn foreign_uids_are_closed_at_accept() {
    let mut running = start(1);
    let core = client(running.socket("core.sock"), Principal::Core);
    assert_eq!(core.hello().await.err(), Some(KeydError::Unreachable));
    assert!(
        admin(&running.socket("admin.sock"), Op::Status, Vec::new())
            .await
            .is_err()
    );
    assert_eq!(running.stop(), 0);
}
