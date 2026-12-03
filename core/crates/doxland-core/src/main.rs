use std::process::ExitCode;

use doxland_core::config::{Config, LogLevel};
use doxland_core::{logging, run};

enum Command {
    Serve,
    Migrate,
}

fn command() -> Option<Command> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => Some(Command::Serve),
        [only] if only == "migrate" => Some(Command::Migrate),
        _ => None,
    }
}

fn main() -> ExitCode {
    let Some(command) = command() else {
        logging::init(LogLevel::Info);
        tracing::error!("usage: doxland-core [migrate]");
        return ExitCode::from(2);
    };
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            logging::init(LogLevel::Info);
            tracing::error!(variable = error.0, "invalid configuration");
            return ExitCode::FAILURE;
        }
    };
    logging::init(config.log_level);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(io = ?error.kind(), "runtime could not start");
            return ExitCode::FAILURE;
        }
    };
    let outcome = match command {
        Command::Serve => runtime.block_on(run::run(config)),
        Command::Migrate => runtime.block_on(run::migrate(&config)),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "doxland-core failed");
            ExitCode::FAILURE
        }
    }
}
