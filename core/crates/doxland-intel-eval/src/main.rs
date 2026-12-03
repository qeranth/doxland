mod args;
mod bench;
mod corpus;
mod gates;
mod leak;
mod metrics;
mod predict;
mod report;

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::corpus::{Corpus, Split};
use crate::gates::Leak;
use crate::leak::Reference;
use crate::report::Report;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl Failure {
    pub fn new(message: impl Into<String>) -> Failure {
        Failure(message.into())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok((text, code)) => {
            let mut out = std::io::stdout().lock();
            if out
                .write_all(text.as_bytes())
                .and_then(|()| out.flush())
                .is_err()
            {
                return ExitCode::from(2);
            }
            code
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "doxland-intel-eval: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(argv: &[String]) -> Result<(String, ExitCode), Failure> {
    let opts = args::parse(argv)?;
    let factor = bench::factor(std::env::var("INTEL_BENCH_FACTOR").ok().as_deref())?;
    let corpus = corpus::load(&opts.corpus)?;
    if opts.details && corpus.split == Split::HeldOut {
        return Err(Failure::new(
            "--details is refused for the held-out split; held-out runs report aggregates only",
        ));
    }
    let preds: Vec<_> = corpus
        .samples
        .iter()
        .map(|s| predict::predict(&s.content, &s.title))
        .collect();
    let metrics = metrics::compute(&corpus, &preds);
    let mut rep = Report::new(&corpus, &metrics);
    if opts.bench {
        rep.bench = Some(bench::measure(&corpus, factor));
    }
    if opts.gate && !corpus.split.references().is_empty() {
        rep.leak = Some(leak_check(&corpus)?);
    }
    if opts.details {
        rep.details = Some(metrics::details(&corpus, &preds));
    }
    if opts.gate || opts.bench {
        rep.gates = gates::evaluate(&corpus, &metrics, rep.bench.as_ref(), rep.leak.as_ref());
        if !opts.gate {
            rep.gates.retain(|g| g.name.ends_with("(ms)"));
        }
    }
    if let Some(path) = &opts.json {
        write_json(path, &rep)?;
    }
    let code = if rep.failed() > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    };
    Ok((report::render(&rep), code))
}

fn write_json(path: &Path, rep: &Report<'_>) -> Result<(), Failure> {
    let json =
        serde_json::to_string_pretty(rep).map_err(|e| Failure::new(format!("JSON report: {e}")))?;
    fs::write(path, json + "\n").map_err(|e| Failure::new(format!("{}: {e}", path.display())))
}

fn reference_dirs(corpus: &Corpus) -> Vec<PathBuf> {
    let base = corpus.dir.parent().unwrap_or(&corpus.dir);
    let mut dirs: Vec<PathBuf> = corpus
        .split
        .references()
        .iter()
        .map(|split| base.join(split))
        .collect();
    if let Some(krate) = base.parent() {
        dirs.push(krate.join("train"));
    }
    dirs
}

fn leak_check(corpus: &Corpus) -> Result<Leak, Failure> {
    let mut reference = Reference::default();
    for dir in reference_dirs(corpus) {
        if !dir.is_dir() {
            return Err(Failure::new(format!("leak check needs {}", dir.display())));
        }
        reference.add_dir(&dir)?;
    }
    reference.finish();
    let leaking_samples = corpus
        .samples
        .iter()
        .filter(|s| reference.shares_window(&s.content))
        .count();
    Ok(Leak {
        reference_files: reference.files,
        leaking_samples,
    })
}
