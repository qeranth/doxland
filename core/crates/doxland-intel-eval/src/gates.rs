use serde::Serialize;

use crate::corpus::Corpus;
use crate::metrics::{
    LOCALE_GATE_SAMPLES_MIN, MIX_MS_MAX, Metrics, Ratio, SAMPLE_MS_MAX, TEXT_SHARE_MIN, ratio,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Op {
    #[serde(rename = ">=")]
    AtLeast,
    #[serde(rename = "<=")]
    AtMost,
}

impl Op {
    pub fn as_str(self) -> &'static str {
        match self {
            Op::AtLeast => ">=",
            Op::AtMost => "<=",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Gate {
    pub name: String,
    pub value: Option<f64>,
    pub op: Op,
    pub threshold: f64,
    pub pass: bool,
}

impl Gate {
    pub fn new(name: impl Into<String>, value: Option<f64>, op: Op, threshold: f64) -> Gate {
        let pass = match (value, op) {
            (None, _) => true,
            (Some(v), Op::AtLeast) => v >= threshold,
            (Some(v), Op::AtMost) => v <= threshold,
        };
        Gate {
            name: name.into(),
            value,
            op,
            threshold,
            pass,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Bench {
    pub mix_bytes: usize,
    pub runs: usize,
    pub mean_ms: f64,
    pub min_ms: f64,
    pub factor: u32,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Leak {
    pub reference_files: usize,
    pub leaking_samples: usize,
}

const KIND_GATES: &[(&str, f64, f64)] = &[
    ("data", 0.95, 0.90),
    ("diff", 0.95, 0.90),
    ("log", 0.90, 0.85),
    ("markdown", 0.90, 0.85),
    ("art", 0.85, 0.80),
    ("mixed", 0.80, 0.75),
];

pub fn evaluate(
    corpus: &Corpus,
    m: &Metrics,
    bench: Option<&Bench>,
    leak: Option<&Leak>,
) -> Vec<Gate> {
    let mut g = corpus_gates(corpus);
    g.extend(kind_gates(m));
    g.extend(language_gates(m));
    g.push(Gate::new(
        "slowest sample (ms)",
        Some(m.latency.max),
        Op::AtMost,
        SAMPLE_MS_MAX,
    ));
    if let Some(b) = bench {
        g.push(Gate::new(
            "100 KiB mean (ms)",
            Some(b.mean_ms),
            Op::AtMost,
            MIX_MS_MAX * f64::from(b.factor),
        ));
    }
    g.push(Gate::new(
        "documents breaking an invariant",
        ratio(m.invariant_failures, 1),
        Op::AtMost,
        0.0,
    ));
    if let Some(l) = leak {
        g.push(Gate::new(
            format!(
                "{} samples sharing a 200-byte window with train/ or {}",
                corpus.split.as_str(),
                corpus.split.references().join(" or ")
            ),
            ratio(l.leaking_samples, 1),
            Op::AtMost,
            0.0,
        ));
    }
    g
}

fn corpus_gates(corpus: &Corpus) -> Vec<Gate> {
    let n = corpus.samples.len();
    let texts = corpus
        .samples
        .iter()
        .filter(|s| s.kind == doxland_intel::Kind::Text)
        .count();
    vec![
        Gate::new(
            "corpus samples",
            ratio(n, 1),
            Op::AtLeast,
            as_f64(corpus.split.min_samples()),
        ),
        Gate::new(
            "text share of the corpus",
            ratio(texts, n),
            Op::AtLeast,
            TEXT_SHARE_MIN,
        ),
    ]
}

fn kind_gates(m: &Metrics) -> Vec<Gate> {
    let mut g = Vec::new();
    let row = |k: &str| m.kinds.iter().find(|r| r.kind == k);
    if let Some(r) = row("text") {
        g.push(Gate::new("text precision", r.precision, Op::AtLeast, 0.98));
        g.push(Gate::new("text recall", r.recall, Op::AtLeast, 0.97));
    }
    g.push(Gate::new(
        "prose called code (text samples predicted code or mixed)",
        m.prose_called_code.value,
        Op::AtMost,
        0.01,
    ));
    g.push(Gate::new(
        "text shown as code (text samples with a code block)",
        m.text_with_code.value,
        Op::AtMost,
        0.01,
    ));
    g.push(Gate::new(
        "prose-as-code line rate",
        m.prose_as_code_lines.value,
        Op::AtMost,
        0.005,
    ));
    g.push(Gate::new(
        "code recall on clear code",
        m.code_recall_clear.value,
        Op::AtLeast,
        0.95,
    ));
    if let Some(r) = row("code") {
        g.push(Gate::new(
            "code precision",
            r.precision.or(zero_if_labelled(r.labelled)),
            Op::AtLeast,
            0.95,
        ));
    }
    g.push(Gate::new(
        "code_lang top-1 on clear code",
        m.code_lang_clear.value,
        Op::AtLeast,
        0.90,
    ));
    for (kind, p, r) in KIND_GATES {
        if let Some(row) = row(kind) {
            g.push(Gate::new(
                format!("{kind} precision"),
                row.precision.or(zero_if_labelled(row.labelled)),
                Op::AtLeast,
                *p,
            ));
            g.push(Gate::new(
                format!("{kind} recall"),
                row.recall,
                Op::AtLeast,
                *r,
            ));
        }
    }
    g
}

fn language_gates(m: &Metrics) -> Vec<Gate> {
    let mut g = vec![Gate::new(
        "natural language accuracy",
        m.language.value,
        Op::AtLeast,
        0.92,
    )];
    for l in &m.locales {
        if l.accuracy.total >= LOCALE_GATE_SAMPLES_MIN {
            g.push(Gate::new(
                format!("natural language accuracy {}", l.lang),
                l.accuracy.value,
                Op::AtLeast,
                0.80,
            ));
        }
    }
    g.push(Gate::new(
        "document direction accuracy",
        m.direction.value,
        Op::AtLeast,
        0.99,
    ));
    g
}

fn zero_if_labelled(labelled: usize) -> Option<f64> {
    (labelled > 0).then_some(0.0)
}

fn as_f64(n: usize) -> f64 {
    Ratio::new(n, 1).value.unwrap_or(f64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_directions() {
        assert!(Gate::new("a", Some(0.98), Op::AtLeast, 0.98).pass);
        assert!(!Gate::new("a", Some(0.979), Op::AtLeast, 0.98).pass);
        assert!(Gate::new("b", Some(0.01), Op::AtMost, 0.01).pass);
        assert!(!Gate::new("b", Some(0.011), Op::AtMost, 0.01).pass);
        assert!(Gate::new("c", None, Op::AtLeast, 0.5).pass);
    }

    #[test]
    fn unpredicted_kinds_fail_precision() {
        assert_eq!(zero_if_labelled(3), Some(0.0));
        assert_eq!(zero_if_labelled(0), None);
    }
}
