use std::path::PathBuf;

use crate::Failure;

pub const USAGE: &str =
    "usage: doxland-intel-eval --corpus DIR [--gate] [--details] [--json FILE] [--bench]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub corpus: PathBuf,
    pub gate: bool,
    pub details: bool,
    pub json: Option<PathBuf>,
    pub bench: bool,
}

pub fn parse(argv: &[String]) -> Result<Options, Failure> {
    let mut corpus = None;
    let mut json = None;
    let mut gate = false;
    let mut details = false;
    let mut bench = false;
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--corpus" => set_path(&mut corpus, it.next(), "--corpus")?,
            "--json" => set_path(&mut json, it.next(), "--json")?,
            "--gate" => set_flag(&mut gate, "--gate")?,
            "--details" => set_flag(&mut details, "--details")?,
            "--bench" => set_flag(&mut bench, "--bench")?,
            other => return Err(Failure::new(format!("unknown argument {other:?}\n{USAGE}"))),
        }
    }
    let corpus = corpus.ok_or_else(|| Failure::new(format!("--corpus is required\n{USAGE}")))?;
    Ok(Options {
        corpus,
        gate,
        details,
        json,
        bench,
    })
}

fn set_path(slot: &mut Option<PathBuf>, value: Option<&String>, name: &str) -> Result<(), Failure> {
    let value = value
        .filter(|v| !v.is_empty() && !v.starts_with("--"))
        .ok_or_else(|| Failure::new(format!("{name} needs a value\n{USAGE}")))?;
    if slot.replace(PathBuf::from(value)).is_some() {
        return Err(Failure::new(format!("{name} given twice\n{USAGE}")));
    }
    Ok(())
}

fn set_flag(slot: &mut bool, name: &str) -> Result<(), Failure> {
    if std::mem::replace(slot, true) {
        return Err(Failure::new(format!("{name} given twice\n{USAGE}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_every_option() {
        let o = parse(&argv(&[
            "--corpus",
            "c",
            "--gate",
            "--details",
            "--json",
            "r.json",
            "--bench",
        ]))
        .unwrap();
        assert_eq!(o.corpus, PathBuf::from("c"));
        assert!(o.gate && o.details && o.bench);
        assert_eq!(o.json, Some(PathBuf::from("r.json")));
    }

    #[test]
    fn defaults_are_off() {
        let o = parse(&argv(&["--corpus", "c"])).unwrap();
        assert!(!o.gate && !o.details && !o.bench);
        assert_eq!(o.json, None);
    }

    #[test]
    fn refuses_bad_arguments() {
        assert!(parse(&argv(&[])).is_err());
        assert!(parse(&argv(&["--corpus"])).is_err());
        assert!(parse(&argv(&["--corpus", "--gate"])).is_err());
        assert!(parse(&argv(&["--corpus", "a", "--corpus", "b"])).is_err());
        assert!(parse(&argv(&["--corpus", "a", "--gate", "--gate"])).is_err());
        assert!(parse(&argv(&["--corpus", "a", "--verbose"])).is_err());
        assert!(parse(&argv(&["--corpus", "a", "--json"])).is_err());
    }
}
