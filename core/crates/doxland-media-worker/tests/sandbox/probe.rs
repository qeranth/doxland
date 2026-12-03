use std::os::unix::process::ExitStatusExt;
use std::process::Command;

const PROBE: &str = env!("CARGO_BIN_EXE_doxland-media-sandbox-probe");
const SIGSYS: i32 = 31;

fn run(class: &str) -> std::process::Output {
    Command::new(PROBE).arg(class).env_clear().output().unwrap()
}

#[test]
fn the_sandbox_lets_the_computation_answer() {
    let out = run("none");
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(out.stdout, vec![0]);
}

#[test]
fn every_forbidden_class_of_call_stops_the_process() {
    for class in [
        "open", "create", "socket", "connect", "spawn", "thread", "kill",
    ] {
        let out = run(class);
        assert_eq!(
            out.status.signal(),
            Some(SIGSYS),
            "{class}: {:?}",
            out.status
        );
        assert!(out.stdout.is_empty(), "{class}");
    }
}

#[test]
fn the_address_space_limit_refuses_large_allocations() {
    let out = run("memory");
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(out.stdout, vec![1]);
}

#[test]
fn unknown_classes_are_usage_errors() {
    let out = run("everything");
    assert_eq!(
        out.status.code(),
        Some(i32::from(doxland_media_worker::EXIT_USAGE))
    );
}
