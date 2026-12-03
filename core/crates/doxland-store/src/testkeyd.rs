use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::OnceLock;

use doxland_keyd::cli;
use doxland_keyd::ctl;
use doxland_keyd::files;
use doxland_keyd::server::{self, Auth, Listener, Role};
use doxland_keyd::sys::Arena;
use doxland_seal::Principal;
use doxland_seal::client::{Keyd, KeydConfig};
use doxland_seal::proto::{Op, RekeyMethods};

struct Running {
    socket: PathBuf,
    _dir: tempfile::TempDir,
    _wake: OwnedFd,
}

static KEYD: OnceLock<Running> = OnceLock::new();

fn start() -> Running {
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
    let socket = dir.path().join("core.sock");
    let admin = dir.path().join("admin.sock");
    let listeners = vec![
        (
            OwnedFd::from(UnixListener::bind(&socket).unwrap()),
            Role::Service(Some(Principal::Core)),
        ),
        (
            OwnedFd::from(UnixListener::bind(&admin).unwrap()),
            Role::Admin,
        ),
    ];
    let (keep, wake) = server::wake_pair().unwrap();
    let path = files::keyring_path(dir.path());
    let uid = rustix::process::getuid().as_raw();
    std::thread::spawn(move || {
        let arena = Arena::new(2 * server::CONNECTIONS_MAX, false).unwrap();
        let file = files::read_keyring(&path).unwrap();
        let listeners = listeners
            .into_iter()
            .map(|(fd, role)| Listener { fd, role })
            .collect();
        cli::run(arena, path, file, listeners, Auth::Qa { uid }, &wake, false)
    });
    let mut payload = vec![u8::try_from(share.len()).unwrap()];
    payload.extend_from_slice(share.as_bytes());
    ctl::call(&admin, Op::UnsealShare, &payload).unwrap();
    Running {
        socket,
        _dir: dir,
        _wake: keep,
    }
}

pub fn socket() -> PathBuf {
    KEYD.get_or_init(start).socket.clone()
}

pub async fn keyd() -> Keyd {
    let keyd = Keyd::new(KeydConfig::new(socket(), Principal::Core));
    assert!(keyd.hello().await.unwrap().unsealed);
    keyd
}
