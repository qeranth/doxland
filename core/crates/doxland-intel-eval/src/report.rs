use std::fmt::Write as _;

use doxland_intel::Kind;
use serde::Serialize;

use crate::corpus::Corpus;
use crate::gates::{Bench, Gate, Leak};
use crate::metrics::{Detail, Metrics, Ratio, ratio};

#[derive(Debug, Serialize)]
pub struct Report<'a> {
    pub split: &'static str,
    pub engine: u16,
    pub labels_engine: u32,
    pub samples: usize,
    pub bytes: u64,
    pub composition: Vec<(&'static str, usize)>,
    pub metrics: &'a Metrics,
    pub bench: Option<Bench>,
    pub leak: Option<Leak>,
    pub gates: Vec<Gate>,
    pub details: Option<Vec<Detail>>,
}

impl<'a> Report<'a> {
    pub fn new(corpus: &Corpus, metrics: &'a Metrics) -> Report<'a> {
        let composition = Kind::ALL
            .iter()
            .map(|k| {
                (
                    k.as_str(),
                    corpus.samples.iter().filter(|s| s.kind == *k).count(),
                )
            })
            .collect();
        Report {
            split: corpus.split.as_str(),
            engine: doxland_intel::ENGINE,
            labels_engine: corpus.engine,
            samples: corpus.samples.len(),
            bytes: corpus.bytes,
            composition,
            metrics,
            bench: None,
            leak: None,
            gates: Vec::new(),
            details: None,
        }
    }

    pub fn failed(&self) -> usize {
        self.gates.iter().filter(|g| !g.pass).count()
    }
}

fn opt(v: Option<f64>) -> String {
    v.map_or_else(|| "n/a".to_owned(), |x| format!("{x:.3}"))
}

fn r(v: &Ratio) -> String {
    format!("{} ({}/{})", opt(v.value), v.hits, v.total)
}

pub fn render(rep: &Report<'_>) -> String {
    let mut o = String::new();
    header(&mut o, rep);
    kinds(&mut o, rep.metrics);
    agreement(&mut o, rep.metrics);
    extras(&mut o, rep);
    gates(&mut o, rep);
    o
}

fn header(o: &mut String, rep: &Report<'_>) {
    let texts = rep.composition.first().map_or(0, |c| c.1);
    let _ = writeln!(
        o,
        "doxland-intel-eval  split {}  engine {} (labels reviewed against {})",
        rep.split, rep.engine, rep.labels_engine
    );
    let _ = writeln!(
        o,
        "corpus  {} samples, {} bytes, text share {}",
        rep.samples,
        rep.bytes,
        opt(ratio(texts, rep.samples))
    );
    let comp: Vec<String> = rep
        .composition
        .iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect();
    let _ = writeln!(o, "        {}", comp.join(", "));
}

fn kinds(o: &mut String, m: &Metrics) {
    let _ = writeln!(o);
    let _ = writeln!(
        o,
        "{:<10} {:>6} {:>6} {:>10} {:>8} {:>8}",
        "kind", "label", "pred", "precision", "recall", "f1"
    );
    for k in &m.kinds {
        let _ = writeln!(
            o,
            "{:<10} {:>6} {:>6} {:>10} {:>8} {:>8}",
            k.kind,
            k.labelled,
            k.predicted,
            opt(k.precision),
            opt(k.recall),
            opt(k.f1)
        );
    }
    let _ = writeln!(o);
    let _ = writeln!(o, "confusion (rows: label, columns: prediction)");
    let _ = write!(o, "{:<10}", "");
    for k in Kind::ALL {
        let _ = write!(o, "{:>9}", abbreviate(k.as_str()));
    }
    let _ = writeln!(o);
    for (k, row) in Kind::ALL.iter().zip(&m.confusion) {
        let _ = write!(o, "{:<10}", k.as_str());
        for n in row {
            let _ = write!(o, "{n:>9}");
        }
        let _ = writeln!(o);
    }
}

fn agreement(o: &mut String, m: &Metrics) {
    let _ = writeln!(o);
    let _ = writeln!(
        o,
        "natural language  {}  (samples with a registry language and at least 200 letters)",
        r(&m.language)
    );
    for chunk in m.locales.chunks(6) {
        let row: Vec<String> = chunk
            .iter()
            .map(|l| format!("{} {}", l.lang, r(&l.accuracy)))
            .collect();
        let _ = writeln!(o, "  {}", row.join("  "));
    }
    let _ = writeln!(
        o,
        "script            {}  (text and markdown samples of the language population)",
        r(&m.script)
    );
    let _ = writeln!(o, "direction         {}", r(&m.direction));
    let _ = writeln!(
        o,
        "code_lang         clear {}  all labelled {}",
        r(&m.code_lang_clear),
        r(&m.code_lang_all)
    );
    let _ = writeln!(o, "code recall       clear {}", r(&m.code_recall_clear));
    let _ = writeln!(o, "prose called code {}", r(&m.prose_called_code));
    let _ = writeln!(
        o,
        "text shown as code {}  (text samples whose document holds a code block)",
        r(&m.text_with_code)
    );
    let _ = writeln!(
        o,
        "text code lines   {}  (non-blank lines of text samples inside code blocks)",
        r(&m.text_code_lines)
    );
    let _ = writeln!(
        o,
        "prose-as-code     {}  (labelled paragraph lines in predicted code blocks)",
        r(&m.prose_as_code_lines)
    );
    let _ = writeln!(o, "block lines       {}", r(&m.blocks.lines));
    for t in &m.blocks.per_type {
        let _ = writeln!(o, "  {:<10} {}", t.block, r(&t.agreement));
    }
    let _ = writeln!(o, "  code lang  {}", r(&m.blocks.code_language));
    let _ = writeln!(o, "data validity     {}", r(&m.data_validity));
    let _ = writeln!(o, "degraded          {}", m.degraded);
    let _ = writeln!(o, "invariant breaks  {}", m.invariant_failures);
    let l = &m.latency;
    let _ = writeln!(
        o,
        "latency (ms)      p50 {:.3}  p90 {:.3}  p99 {:.3}  max {:.3}",
        l.p50, l.p90, l.p99, l.max
    );
}

fn extras(o: &mut String, rep: &Report<'_>) {
    if let Some(b) = &rep.bench {
        let _ = writeln!(
            o,
            "bench             {} bytes, {} runs, mean {:.3} ms, min {:.3} ms, factor {}",
            b.mix_bytes, b.runs, b.mean_ms, b.min_ms, b.factor
        );
    }
    if let Some(lk) = &rep.leak {
        let _ = writeln!(
            o,
            "leak check        {} {} samples share a 200-byte window with {} reference files",
            lk.leaking_samples, rep.split, lk.reference_files
        );
    }
    if let Some(details) = &rep.details {
        let _ = writeln!(o);
        let _ = writeln!(o, "mismatches ({} samples)", details.len());
        for d in details {
            let _ = writeln!(o, "  {}: {}", d.file, d.mismatches.join("; "));
        }
    }
}

fn gates(o: &mut String, rep: &Report<'_>) {
    if rep.gates.is_empty() {
        return;
    }
    let _ = writeln!(o);
    let _ = writeln!(o, "gates");
    for g in &rep.gates {
        let _ = writeln!(
            o,
            "  {}  {:<62} {:>8} {} {}",
            if g.pass { "pass" } else { "FAIL" },
            g.name,
            opt(g.value),
            g.op.as_str(),
            g.threshold
        );
    }
    let failed = rep.failed();
    let _ = writeln!(
        o,
        "result: {}",
        if failed == 0 {
            "every gate passed".to_owned()
        } else {
            format!("{failed} gates failed")
        }
    );
}

fn abbreviate(kind: &str) -> &str {
    match kind {
        "markdown" => "md",
        other => other,
    }
}
