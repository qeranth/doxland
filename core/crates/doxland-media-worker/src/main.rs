#![forbid(unsafe_code)]

use std::process::ExitCode;

use doxland_media_worker::{EXIT_SANDBOX, EXIT_USAGE};

#[cfg(target_os = "linux")]
fn one_job() -> ExitCode {
    if doxland_media_worker::sandbox::enter().is_err() {
        return ExitCode::from(EXIT_SANDBOX);
    }
    doxland_media_worker::serve_one(&mut std::io::stdin().lock(), &mut std::io::stdout().lock())
}

#[cfg(not(target_os = "linux"))]
fn one_job() -> ExitCode {
    ExitCode::from(EXIT_SANDBOX)
}

#[cfg(target_os = "linux")]
fn supervise(args: &[&str]) -> ExitCode {
    match doxland_media_worker::supervise::Options::parse(args) {
        Some(options) => doxland_media_worker::supervise::listen(&options),
        None => ExitCode::from(EXIT_USAGE),
    }
}

#[cfg(not(target_os = "linux"))]
fn supervise(_: &[&str]) -> ExitCode {
    ExitCode::from(EXIT_USAGE)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if args.is_empty() {
        one_job()
    } else {
        supervise(&args)
    }
}
