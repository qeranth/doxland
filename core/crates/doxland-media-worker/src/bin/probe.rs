#![forbid(unsafe_code)]

use std::io::Write;
use std::process::ExitCode;

const CALLED: u8 = 0;
const REFUSED: u8 = 1;

fn attempt(class: &str) -> Option<bool> {
    Some(match class {
        "none" => true,
        "open" => std::fs::File::open("/proc/self/status").is_ok(),
        "create" => std::fs::File::create("/tmp/doxland-media-probe").is_ok(),
        "socket" => std::net::UdpSocket::bind("127.0.0.1:0").is_ok(),
        "connect" => std::os::unix::net::UnixStream::connect("/run/doxland-probe.sock").is_ok(),
        "spawn" => std::process::Command::new("/bin/true").spawn().is_ok(),
        "thread" => std::thread::Builder::new().spawn(|| ()).is_ok(),
        "kill" => {
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::CONT)
                .is_ok()
        }
        "memory" => {
            let mut grown: Vec<u8> = Vec::new();
            grown.try_reserve_exact(1 << 30).is_ok()
        }
        _ => return None,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [class] = args.as_slice() else {
        return ExitCode::from(doxland_media_worker::EXIT_USAGE);
    };
    if doxland_media_worker::sandbox::enter().is_err() {
        return ExitCode::from(doxland_media_worker::EXIT_SANDBOX);
    }
    let Some(done) = attempt(class) else {
        return ExitCode::from(doxland_media_worker::EXIT_USAGE);
    };
    let code = if done { CALLED } else { REFUSED };
    if std::io::stdout().write_all(&[code]).is_err() {
        return ExitCode::from(doxland_media_worker::EXIT_IO);
    }
    ExitCode::SUCCESS
}
