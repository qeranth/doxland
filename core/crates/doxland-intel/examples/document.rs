use std::io::Write;
use std::process::ExitCode;

use doxland_intel::limits::{SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use doxland_intel::{Request, View, analyze, language};

const USAGE: &str = "usage: document FILE [--view auto|text|code] [--title TITLE] [--syntax ID]";

struct Options {
    file: String,
    view: View,
    title: String,
    syntax: Option<&'static str>,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut file = None;
    let mut view = View::Auto;
    let mut title = String::new();
    let mut syntax = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--view" => {
                let value = rest.next().ok_or(USAGE)?;
                view = View::parse(value).ok_or_else(|| format!("unknown view {value:?}"))?;
            }
            "--title" => title.clone_from(rest.next().ok_or(USAGE)?),
            "--syntax" => {
                let value = rest.next().ok_or(USAGE)?;
                syntax = Some(
                    language(value)
                        .ok_or_else(|| format!("unknown syntax {value:?}"))?
                        .id,
                );
            }
            _ if file.is_none() && !arg.starts_with("--") => file = Some(arg.clone()),
            _ => return Err(USAGE.to_owned()),
        }
    }
    Ok(Options {
        file: file.ok_or(USAGE)?,
        view,
        title,
        syntax,
    })
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = options(&args)?;
    let content =
        std::fs::read_to_string(&options.file).map_err(|e| format!("{}: {e}", options.file))?;
    let request = Request {
        content: &content,
        title: &options.title,
        view: options.view,
        syntax: options.syntax,
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    };
    let document = analyze(&request, &mut || false);
    #[cfg(feature = "highlight")]
    let document = {
        let mut document = document;
        doxland_intel::highlight(&mut document, &mut || false);
        document
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", document.to_json()).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "document: {message}");
            ExitCode::FAILURE
        }
    }
}
