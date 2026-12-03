use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::fmt;

use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, SeccompRule, TargetArch};

pub const ADDRESS_SPACE_BYTES: u64 = 768 * 1024 * 1024;
pub const CPU_SECONDS: u64 = 30;
pub const OPEN_FILES: u64 = 4;

pub const ALLOWED: [i64; 13] = [
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_close,
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_brk,
    libc::SYS_madvise,
    libc::SYS_futex,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxError {
    Arch,
    Filter,
    Dumpable,
    NoNewPrivs,
    Limit(&'static str),
    Install,
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SandboxError::Arch => f.write_str("unsupported architecture"),
            SandboxError::Filter => f.write_str("seccomp filter could not be built"),
            SandboxError::Dumpable => f.write_str("dumpable flag could not be cleared"),
            SandboxError::NoNewPrivs => f.write_str("no_new_privs could not be set"),
            SandboxError::Limit(name) => write!(f, "resource limit {name} could not be set"),
            SandboxError::Install => f.write_str("seccomp filter could not be installed"),
        }
    }
}

impl std::error::Error for SandboxError {}

fn limit(resource: Resource, name: &'static str, value: u64) -> Result<(), SandboxError> {
    setrlimit(
        resource,
        Rlimit {
            current: Some(value),
            maximum: Some(value),
        },
    )
    .map_err(|_| SandboxError::Limit(name))
}

pub fn filter() -> Result<BpfProgram, SandboxError> {
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(|_| SandboxError::Arch)?;
    let rules: BTreeMap<i64, Vec<SeccompRule>> =
        ALLOWED.iter().map(|call| (*call, Vec::new())).collect();
    SeccompFilter::new(
        rules,
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        arch,
    )
    .map_err(|_| SandboxError::Filter)?
    .try_into()
    .map_err(|_| SandboxError::Filter)
}

pub fn enter() -> Result<(), SandboxError> {
    drop(RandomState::new());
    let program = filter()?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(|_| SandboxError::Dumpable)?;
    rustix::thread::set_no_new_privs(true).map_err(|_| SandboxError::NoNewPrivs)?;
    limit(Resource::Core, "core", 0)?;
    limit(Resource::Fsize, "fsize", 0)?;
    limit(Resource::Nproc, "nproc", 0)?;
    limit(Resource::Nofile, "nofile", OPEN_FILES)?;
    limit(Resource::Cpu, "cpu", CPU_SECONDS)?;
    limit(Resource::As, "as", ADDRESS_SPACE_BYTES)?;
    seccompiler::apply_filter(&program).map_err(|_| SandboxError::Install)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allow_list_is_exactly_the_documented_one() {
        let mut sorted = ALLOWED.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ALLOWED.len());
        for forbidden in [
            libc::SYS_openat,
            libc::SYS_socket,
            libc::SYS_connect,
            libc::SYS_clone,
            libc::SYS_clone3,
            libc::SYS_execve,
            libc::SYS_kill,
            libc::SYS_ptrace,
            libc::SYS_mprotect,
            libc::SYS_clock_gettime,
            libc::SYS_getrandom,
        ] {
            assert!(!ALLOWED.contains(&forbidden), "{forbidden}");
        }
        assert!(filter().is_ok());
    }
}
