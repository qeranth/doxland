use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Ok(text) = serde_json::to_string_pretty(&doxland_media::vectors::vectors()) else {
        return ExitCode::FAILURE;
    };
    let mut out = std::io::stdout().lock();
    if out.write_all(text.as_bytes()).is_err() || out.write_all(b"\n").is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
