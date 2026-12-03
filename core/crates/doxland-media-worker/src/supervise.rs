use std::fs;
use std::io::{self, ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use crate::EXIT_SETUP;

pub const WORKERS_MIN: usize = 1;
pub const WORKERS_MAX: usize = 4;
pub const WORKERS_DEFAULT: usize = 2;
pub const JOB_DEADLINE: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_millis(20);
const SOCKET_PATH_MAX: usize = 107;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub path: PathBuf,
    pub workers: usize,
}

impl Options {
    pub fn parse(args: &[&str]) -> Option<Options> {
        let (path, workers) = match args {
            ["--listen", path] => (*path, WORKERS_DEFAULT),
            ["--listen", path, "--workers", count] => {
                let canonical = count.len() == 1 && count.bytes().all(|b| b.is_ascii_digit());
                (*path, canonical.then(|| count.parse().ok()).flatten()?)
            }
            _ => return None,
        };
        let path = PathBuf::from(path);
        let fits = path.is_absolute() && path.as_os_str().len() <= SOCKET_PATH_MAX;
        (fits && (WORKERS_MIN..=WORKERS_MAX).contains(&workers))
            .then_some(Options { path, workers })
    }
}

struct Job {
    child: Child,
    started: Instant,
}

fn note(message: &str) {
    let mut err = io::stderr().lock();
    if err.write_all(message.as_bytes()).is_ok() {
        drop(err.write_all(b"\n"));
    }
}

fn reap(jobs: &mut Vec<Job>) {
    jobs.retain_mut(|job| match job.child.try_wait() {
        Ok(Some(_)) => false,
        Ok(None) if job.started.elapsed() <= JOB_DEADLINE => true,
        Ok(None) | Err(_) => {
            if job.child.kill().is_err() {
                note("media worker: a job could not be stopped at its deadline");
            }
            if job.child.wait().is_err() {
                note("media worker: a stopped job could not be reaped");
            }
            false
        }
    });
}

fn prepare(path: &Path) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "the socket path is taken by something that is not a socket",
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn spawn(program: &Path, stream: std::os::unix::net::UnixStream) -> io::Result<Child> {
    stream.set_nonblocking(false)?;
    let reader = stream.try_clone()?;
    Command::new(program)
        .env_clear()
        .stdin(Stdio::from(OwnedFd::from(reader)))
        .stdout(Stdio::from(OwnedFd::from(stream)))
        .stderr(Stdio::null())
        .spawn()
}

pub fn listen(options: &Options) -> ExitCode {
    let Ok(listener) = prepare(&options.path) else {
        note("media worker: the socket could not be prepared");
        return ExitCode::from(EXIT_SETUP);
    };
    let Ok(program) = std::env::current_exe() else {
        note("media worker: the worker binary could not be located");
        return ExitCode::from(EXIT_SETUP);
    };
    let mut jobs: Vec<Job> = Vec::with_capacity(options.workers);
    loop {
        reap(&mut jobs);
        if jobs.len() >= options.workers {
            std::thread::sleep(IDLE);
            continue;
        }
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(IDLE);
                continue;
            }
            Err(_) => {
                note("media worker: a connection could not be accepted");
                std::thread::sleep(IDLE);
                continue;
            }
        };
        match spawn(&program, stream) {
            Ok(child) => jobs.push(Job {
                child,
                started: Instant::now(),
            }),
            Err(_) => note("media worker: a job process could not be started"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_parsed_strictly() {
        assert_eq!(
            Options::parse(&["--listen", "/run/media.sock"]),
            Some(Options {
                path: PathBuf::from("/run/media.sock"),
                workers: 2
            })
        );
        assert_eq!(
            Options::parse(&["--listen", "/run/media.sock", "--workers", "4"]).map(|o| o.workers),
            Some(4)
        );
        for refused in [
            &["--listen", "relative.sock"][..],
            &["--listen", "/run/media.sock", "--workers", "0"],
            &["--listen", "/run/media.sock", "--workers", "5"],
            &["--listen", "/run/media.sock", "--workers", "02"],
            &["--listen", "/run/media.sock", "--workers"],
            &["--serve"],
            &[],
        ] {
            assert_eq!(Options::parse(refused), None, "{refused:?}");
        }
        let long = format!("/{}", "a".repeat(SOCKET_PATH_MAX));
        assert_eq!(Options::parse(&["--listen", &long]), None);
    }
}
