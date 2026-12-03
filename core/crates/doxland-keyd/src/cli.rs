use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use doxland_seal::Principal;
use doxland_seal::keyring::{self, ARGON_M_DEFAULT, ARGON_T_DEFAULT};
use doxland_seal::proto::{RekeyMethods, Writer};
use rustix::mm::MlockAllFlags;
use rustix::process::{DumpableBehavior, Resource, Rlimit};

use crate::config::{Config, Env, MemoryLock};
use crate::ctl;
use crate::engine::{self, Engine};
use crate::files;
use crate::log;
use crate::server::{Auth, CONNECTIONS_MAX, Listener, Role, Server};
use crate::sys::{self, Arena};

pub const EXIT_FAILURE: u8 = 1;
const CONFIG_DEFAULT: &str = "/etc/doxland/keyd.toml";
const KEYRING_DIR_DEFAULT: &str = "/var/lib/doxland-keyd";

fn harden() -> io::Result<()> {
    rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    rustix::process::setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    Ok(())
}

fn lock_memory() -> bool {
    rustix::mm::mlockall(MlockAllFlags::CURRENT | MlockAllFlags::FUTURE).is_ok()
}

fn fail(event: &str, detail: &str) -> u8 {
    log::event("error", event, &[("detail", detail)]);
    EXIT_FAILURE
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inherited {
    pub raw: i32,
    pub role: Role,
}

pub fn listen_fds(
    env: Env,
    pid: &str,
    count: &str,
    names: &str,
    own_pid: u32,
) -> Result<Vec<Inherited>, String> {
    if pid.parse::<u32>().ok() != Some(own_pid) {
        return Err("LISTEN_PID does not name this process".to_owned());
    }
    let count: usize = count
        .parse()
        .ok()
        .filter(|n| (2..=5).contains(n))
        .ok_or("LISTEN_FDS must be between 2 and 5")?;
    let names: Vec<&str> = names.split(':').collect();
    if names.len() != count {
        return Err("LISTEN_FDNAMES does not match LISTEN_FDS".to_owned());
    }
    let mut out = Vec::with_capacity(count);
    for (offset, name) in names.iter().enumerate() {
        let role = match (*name, env) {
            ("admin", _) => Role::Admin,
            ("service", Env::Production) => Role::Service(None),
            (qa, Env::Qa) if qa.starts_with("service-") => Role::Service(Some(
                Principal::parse(&qa["service-".len()..]).ok_or("unknown service socket name")?,
            )),
            _ => return Err(format!("socket name {name:?} is not allowed here")),
        };
        if out.iter().any(|i: &Inherited| i.role == role) {
            return Err(format!("socket name {name:?} appears twice"));
        }
        out.push(Inherited {
            raw: 3 + i32::try_from(offset).map_err(|_| "too many sockets")?,
            role,
        });
    }
    let admin = out.iter().filter(|i| i.role == Role::Admin).count();
    let production_service = out.iter().any(|i| i.role == Role::Service(None));
    match env {
        Env::Production if admin != 1 || !production_service || out.len() != 2 => {
            Err("production keyd needs exactly the sockets \"service\" and \"admin\"".to_owned())
        }
        Env::Qa if admin != 1 || out.len() < 2 => {
            Err("qa keyd needs \"admin\" and at least one \"service-<principal>\"".to_owned())
        }
        _ => Ok(out),
    }
}

fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

pub fn serve(args: &[String]) -> u8 {
    if harden().is_err() {
        return fail("start_failed", "could not disable core dumps");
    }
    let config_path = option(args, "--config").unwrap_or_else(|| CONFIG_DEFAULT.to_owned());
    let dir = PathBuf::from(
        option(args, "--keyring-dir").unwrap_or_else(|| KEYRING_DIR_DEFAULT.to_owned()),
    );
    let config = match std::fs::read_to_string(&config_path)
        .map_err(|_| "the config file cannot be read".to_owned())
        .and_then(|text| Config::parse(&text).map_err(|e| e.0))
    {
        Ok(config) => config,
        Err(detail) => return fail("start_failed", &detail),
    };
    let mut locked = false;
    if config.memory_lock == MemoryLock::Required {
        if !lock_memory() {
            return fail("start_failed", "mlockall failed");
        }
        locked = true;
    }
    let Ok(arena) = Arena::new(2 * CONNECTIONS_MAX, true) else {
        return fail("start_failed", "the key arena cannot be mapped");
    };
    if config.memory_lock == MemoryLock::BestEffort {
        locked = lock_memory();
    }
    let path = files::keyring_path(&dir);
    let file = match files::read_keyring(&path) {
        Ok(file) => file,
        Err(error) => return fail("start_failed", &format!("keyring: {}", error.kind())),
    };
    let env_var = |name: &str| std::env::var(name).unwrap_or_default();
    let inherited = match listen_fds(
        config.env,
        &env_var("LISTEN_PID"),
        &env_var("LISTEN_FDS"),
        &env_var("LISTEN_FDNAMES"),
        std::process::id(),
    ) {
        Ok(found) => found,
        Err(detail) => return fail("start_failed", &detail),
    };
    let mut listeners = Vec::with_capacity(inherited.len());
    for item in inherited {
        match sys::adopt_listener(item.raw) {
            Ok(fd) => listeners.push(Listener {
                fd,
                role: item.role,
            }),
            Err(_) => {
                return fail(
                    "start_failed",
                    "an inherited socket is not a listening unix socket",
                );
            }
        }
    }
    let Ok(signals) = sys::termination_signals() else {
        return fail("start_failed", "signals cannot be routed");
    };
    let auth = match config.env {
        Env::Production => Auth::Production(config.clone()),
        Env::Qa => Auth::Qa {
            uid: rustix::process::getuid().as_raw(),
        },
    };
    log::event(
        "info",
        "started",
        &[
            ("state", "sealed"),
            ("revision", &file.revision.to_string()),
            ("arena", arena.kind().name()),
            ("memory", if locked { "locked" } else { "unlocked" }),
            (
                "env",
                if config.env == Env::Qa {
                    "qa"
                } else {
                    "production"
                },
            ),
        ],
    );
    run(arena, path, file, listeners, auth, &signals, locked)
}

pub fn run(
    arena: Arena,
    path: PathBuf,
    file: keyring::KeyringFile,
    listeners: Vec<Listener>,
    auth: Auth,
    wake: &OwnedFd,
    locked: bool,
) -> u8 {
    let clock = log::unix_now;
    let mut engine = Engine::new(arena.clone(), path, file, Box::new(clock), locked);
    let outcome =
        Server::new(&mut engine, arena, listeners, auth, wake, &clock).and_then(|mut s| s.run());
    match outcome {
        Ok(()) => 0,
        Err(_) => fail("stopped", "the event loop failed"),
    }
}

pub fn init(args: &[String], stdout: &mut dyn Write) -> u8 {
    if harden().is_err() {
        return fail("init_failed", "could not disable core dumps");
    }
    let dir = PathBuf::from(
        option(args, "--keyring-dir").unwrap_or_else(|| KEYRING_DIR_DEFAULT.to_owned()),
    );
    let passphrase = args.iter().any(|a| a == "--passphrase");
    let shares = match option(args, "--shares") {
        Some(value) => match ctl::parse_shares(&value) {
            Some(found) => Some(found),
            None => return fail("init_failed", "--shares takes K/N with 1 <= K <= N <= 7"),
        },
        None => None,
    };
    let m_kib = option(args, "--argon2-m").map_or(Some(ARGON_M_DEFAULT), |v| v.parse().ok());
    let t = option(args, "--argon2-t").map_or(Some(ARGON_T_DEFAULT), |v| v.parse().ok());
    let (Some(m_kib), Some(t)) = (m_kib, t) else {
        return fail("init_failed", "--argon2-m and --argon2-t take numbers");
    };
    if !(keyring::ARGON_M_MIN..=keyring::ARGON_M_MAX).contains(&m_kib)
        || !(keyring::ARGON_T_MIN..=keyring::ARGON_T_MAX).contains(&t)
    {
        return fail(
            "init_failed",
            "argon2 parameters are outside 65536..1048576 KiB and 2..10",
        );
    }
    let methods = RekeyMethods { passphrase, shares };
    if !methods.valid() {
        return fail("init_failed", "choose --passphrase, --shares K/N or both");
    }
    match create(&dir, methods, (m_kib, t), stdout) {
        Ok(()) => 0,
        Err(detail) => fail("init_failed", &detail),
    }
}

pub fn create(
    dir: &Path,
    methods: RekeyMethods,
    argon: (u32, u8),
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let path = files::keyring_path(dir);
    if path.exists() {
        return Err("a keyring already exists in that directory".to_owned());
    }
    let arena = Arena::new(1, true).map_err(|_| "the key arena cannot be mapped".to_owned())?;
    let (file, material) = engine::new_keyring(&arena, methods, Some(argon), log::unix_now())
        .map_err(|status| format!("keyring creation failed: {}", status.code()))?;
    let bytes = file
        .to_bytes()
        .map_err(|_| "keyring encoding failed".to_owned())?;
    files::write_atomic(&path, &bytes, files::KEYRING_MODE, true)
        .map_err(|e| format!("keyring write failed: {}", e.kind()))?;
    let mut buffer = vec![0u8; 4_096];
    let mut writer = Writer::response(&mut buffer, doxland_seal::proto::Status::Ok, 1);
    material.write(&mut writer, &file.id);
    let len = writer
        .finish()
        .map_err(|_| "material encoding failed".to_owned())?;
    let rendered = ctl::render_material(
        &buffer[doxland_seal::proto::LENGTH_LEN + doxland_seal::proto::HEADER_LEN..len],
        &file.id,
    )
    .map_err(|e| e.message());
    zeroize::Zeroize::zeroize(&mut buffer);
    let rendered = rendered?;
    stdout
        .write_all(rendered.as_bytes())
        .map_err(|_| "stdout is not writable".to_owned())?;
    let id = log::hex(&file.id);
    let _ = io::stderr()
        .write_all(format!("keyring {id} revision {} written\n", file.revision).as_bytes());
    Ok(())
}

pub fn ctl(args: &[String], stdout: &mut dyn Write) -> u8 {
    if harden().is_err() {
        return fail("ctl_failed", "could not disable core dumps");
    }
    let Some(socket) = option(args, "--socket") else {
        let _ = io::stderr().write_all(b"ctl needs --socket PATH\n");
        return ctl::EXIT_USAGE;
    };
    let rest: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            *a != "--socket"
                && args
                    .get(i.wrapping_sub(1))
                    .is_none_or(|prev| prev != "--socket")
        })
        .map(|(_, a)| a.clone())
        .collect();
    let result =
        ctl::parse(&rest).and_then(|command| ctl::run(Path::new(&socket), &command, stdout));
    match result {
        Ok(()) => ctl::EXIT_OK,
        Err(error) => {
            let _ = io::stderr().write_all(format!("{}\n", error.message()).as_bytes());
            error.exit_code()
        }
    }
}

pub fn main(args: &[String]) -> u8 {
    let mut stdout = io::stdout().lock();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("init") => init(&args[1..], &mut stdout),
        Some("ctl") => ctl(&args[1..], &mut stdout),
        _ => {
            let _ = io::stderr().write_all(
                b"usage: doxland-keyd serve --config PATH --keyring-dir DIR\n       doxland-keyd init --keyring-dir DIR [--passphrase] [--shares K/N] [--argon2-m KIB] [--argon2-t T]\n       doxland-keyd ctl --socket PATH COMMAND\n",
            );
            ctl::EXIT_USAGE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_sockets() {
        let found = listen_fds(Env::Production, "7", "2", "service:admin", 7).unwrap();
        assert_eq!(
            found[0],
            Inherited {
                raw: 3,
                role: Role::Service(None)
            }
        );
        assert_eq!(
            found[1],
            Inherited {
                raw: 4,
                role: Role::Admin
            }
        );
        assert!(listen_fds(Env::Production, "8", "2", "service:admin", 7).is_err());
        assert!(listen_fds(Env::Production, "7", "2", "service:service", 7).is_err());
        assert!(listen_fds(Env::Production, "7", "2", "service-core:admin", 7).is_err());
        assert!(listen_fds(Env::Production, "7", "3", "service:admin:admin", 7).is_err());
        assert!(listen_fds(Env::Production, "7", "1", "admin", 7).is_err());
        assert!(listen_fds(Env::Production, "7", "2", "service", 7).is_err());
    }

    #[test]
    fn qa_sockets() {
        let found = listen_fds(
            Env::Qa,
            "7",
            "5",
            "service-core:service-web:service-tgbot:service-pay:admin",
            7,
        )
        .unwrap();
        assert_eq!(found[1].role, Role::Service(Some(Principal::Web)));
        assert_eq!(
            found[4],
            Inherited {
                raw: 7,
                role: Role::Admin
            }
        );
        assert!(listen_fds(Env::Qa, "7", "2", "service:admin", 7).is_err());
        assert!(listen_fds(Env::Qa, "7", "2", "service-scanner:admin", 7).is_err());
        assert!(listen_fds(Env::Qa, "7", "3", "service-core:service-core:admin", 7).is_err());
        assert!(listen_fds(Env::Qa, "7", "1", "service-core", 7).is_err());
    }
}
