use std::time::Duration;

use crate::Failure;
use crate::corpus::Corpus;
use crate::gates::Bench;
use crate::metrics::ms;
use crate::predict::run;

pub const MIX_BYTES: usize = 102_400;
pub const WARMUP_RUNS: usize = 3;
pub const TIMED_RUNS: usize = 25;
pub const FACTOR_MAX: u32 = 100;

pub fn factor(value: Option<&str>) -> Result<u32, Failure> {
    match value {
        None => Ok(1),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|f| (1..=FACTOR_MAX).contains(f))
            .ok_or_else(|| {
                Failure::new(format!(
                    "INTEL_BENCH_FACTOR must be a whole number from 1 to {FACTOR_MAX}"
                ))
            }),
    }
}

pub fn mix(corpus: &Corpus) -> String {
    let mut order: Vec<_> = corpus.samples.iter().collect();
    order.sort_by(|a, b| a.file.cmp(&b.file));
    let mut out = String::with_capacity(MIX_BYTES + 4);
    'fill: while out.len() < MIX_BYTES {
        for s in &order {
            if out.len() >= MIX_BYTES {
                break 'fill;
            }
            let body = s.content.strip_prefix('\u{feff}').unwrap_or(&s.content);
            out.push_str(body);
            if !body.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        if order
            .iter()
            .all(|s| s.content.trim_start_matches('\u{feff}').is_empty())
        {
            break;
        }
    }
    let mut cut = MIX_BYTES.min(out.len());
    while !out.is_char_boundary(cut) {
        cut -= 1;
    }
    out.truncate(cut);
    out
}

pub fn measure(corpus: &Corpus, factor: u32) -> Bench {
    let text = mix(corpus);
    for _ in 0..WARMUP_RUNS {
        run(&text, "");
    }
    let mut total = Duration::ZERO;
    let mut min = Duration::MAX;
    for _ in 0..TIMED_RUNS {
        let (_, t) = run(&text, "");
        total += t;
        min = min.min(t);
    }
    let runs = u32::try_from(TIMED_RUNS).unwrap_or(u32::MAX);
    Bench {
        mix_bytes: text.len(),
        runs: TIMED_RUNS,
        mean_ms: ms(total / runs),
        min_ms: ms(min),
        factor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{Sample, Split};
    use doxland_intel::{Dir, Kind, Lang};

    fn corpus(contents: &[&str]) -> Corpus {
        let samples = contents
            .iter()
            .enumerate()
            .map(|(i, c)| Sample {
                file: format!("f{i}.txt"),
                title: String::new(),
                kind: Kind::Text,
                lang: Lang::parse("und").unwrap(),
                dir: Dir::Ltr,
                code_lang: None,
                clear: false,
                blocks: vec![],
                valid: None,
                content: (*c).to_owned(),
            })
            .collect();
        Corpus {
            dir: ".".into(),
            split: Split::Dev,
            engine: 1,
            samples,
            bytes: 0,
        }
    }

    #[test]
    fn mix_is_exactly_100_kib_and_deterministic() {
        let c = corpus(&["\u{feff}first sample\n", "ünïcödé second", "third"]);
        let a = mix(&c);
        assert_eq!(a.len(), MIX_BYTES);
        assert_eq!(a, mix(&c));
        assert!(a.starts_with("first sample\nünïcödé second\nthird\nfirst"));
    }

    #[test]
    fn mix_cuts_at_a_character_boundary() {
        let c = corpus(&["\u{00e9}\u{00e9}\u{00e9}x"]);
        let m = mix(&c);
        assert!(m.len() <= MIX_BYTES && m.len() >= MIX_BYTES - 3);
    }

    #[test]
    fn empty_corpus_gives_an_empty_mix() {
        assert!(mix(&corpus(&[""])).is_empty());
    }

    #[test]
    fn factor_is_validated() {
        assert_eq!(factor(None).unwrap(), 1);
        assert_eq!(factor(Some("3")).unwrap(), 3);
        for bad in ["0", "101", "-1", "2.5", "", "x"] {
            assert!(factor(Some(bad)).is_err(), "{bad}");
        }
    }
}
