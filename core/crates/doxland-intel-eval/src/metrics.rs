use std::collections::BTreeMap;
use std::time::Duration;

use doxland_intel::{Kind, Lang, Script};
use serde::Serialize;

use crate::corpus::{BlockType, Corpus, Sample};
use crate::predict::Prediction;

pub const LANG_LETTERS_MIN: usize = 200;
pub const LOCALE_GATE_SAMPLES_MIN: usize = 5;
pub const SAMPLE_MS_MAX: f64 = 50.0;
pub const MIX_MS_MAX: f64 = 8.0;
pub const TEXT_SHARE_MIN: f64 = 0.40;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Ratio {
    pub hits: usize,
    pub total: usize,
    pub value: Option<f64>,
}

impl Ratio {
    pub fn new(hits: usize, total: usize) -> Ratio {
        Ratio {
            hits,
            total,
            value: ratio(hits, total),
        }
    }
}

pub fn ratio(hits: usize, total: usize) -> Option<f64> {
    let h = u32::try_from(hits).ok()?;
    let t = u32::try_from(total).ok()?;
    (t > 0).then(|| f64::from(h) / f64::from(t))
}

#[derive(Debug, Clone, Serialize)]
pub struct KindRow {
    pub kind: &'static str,
    pub labelled: usize,
    pub predicted: usize,
    pub precision: Option<f64>,
    pub recall: Option<f64>,
    pub f1: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocaleRow {
    pub lang: &'static str,
    pub accuracy: Ratio,
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeRow {
    pub block: &'static str,
    pub agreement: Ratio,
}

#[derive(Debug, Clone, Serialize)]
pub struct Blocks {
    pub lines: Ratio,
    pub per_type: Vec<TypeRow>,
    pub code_language: Ratio,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Latency {
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Detail {
    pub file: String,
    pub mismatches: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Metrics {
    pub kinds: Vec<KindRow>,
    pub confusion: Vec<Vec<usize>>,
    pub language: Ratio,
    pub locales: Vec<LocaleRow>,
    pub script: Ratio,
    pub direction: Ratio,
    pub code_lang_clear: Ratio,
    pub code_lang_all: Ratio,
    pub code_recall_clear: Ratio,
    pub prose_called_code: Ratio,
    pub text_with_code: Ratio,
    pub text_code_lines: Ratio,
    pub prose_as_code_lines: Ratio,
    pub blocks: Blocks,
    pub data_validity: Ratio,
    pub degraded: usize,
    pub invariant_failures: usize,
    pub latency: Latency,
}

pub fn expected_script(lang: Lang) -> Option<Script> {
    let code = match lang.as_str() {
        "und" => return None,
        "ar" | "fa" | "ur" => "Arab",
        "bn" => "Beng",
        "hi" => "Deva",
        "ja" => "Jpan",
        "ko" => "Hang",
        "ru" | "uk" => "Cyrl",
        "th" => "Thai",
        "zh-CN" => "Hani",
        _ => "Latn",
    };
    Script::parse(code)
}

fn kind_index(kind: Kind) -> usize {
    Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

#[derive(Debug, Clone, Copy, Default)]
struct Count {
    hits: usize,
    total: usize,
}

impl Count {
    fn add(&mut self, hit: bool) {
        self.hits += usize::from(hit);
        self.total += 1;
    }

    fn ratio(self) -> Ratio {
        Ratio::new(self.hits, self.total)
    }
}

#[derive(Default)]
struct Tally {
    confusion: Vec<Vec<usize>>,
    predicted: Vec<usize>,
    labelled: Vec<usize>,
    language: Count,
    locales: BTreeMap<&'static str, Count>,
    script: Count,
    direction: Count,
    code_lang_clear: Count,
    code_lang_all: Count,
    code_recall_clear: Count,
    prose_called: Count,
    text_with_code: Count,
    text_lines: usize,
    text_code_lines: usize,
    validity: Count,
    lines: LineTally,
    degraded: usize,
    invariant_failures: usize,
    times: Vec<Duration>,
}

impl Tally {
    fn new() -> Tally {
        let n = Kind::ALL.len();
        Tally {
            confusion: vec![vec![0; n]; n],
            predicted: vec![0; n],
            labelled: vec![0; n],
            ..Tally::default()
        }
    }

    fn add(&mut self, s: &Sample, p: &Prediction) {
        let li = kind_index(s.kind);
        self.labelled[li] += 1;
        if let Some(k) = p.kind {
            self.confusion[li][kind_index(k)] += 1;
            self.predicted[kind_index(k)] += 1;
        }
        if scored(s.lang) && s.letters() >= LANG_LETTERS_MIN {
            let hit = p.lang == Some(s.lang);
            self.language.add(hit);
            self.locales.entry(s.lang.as_str()).or_default().add(hit);
            if matches!(s.kind, Kind::Text | Kind::Markdown) {
                self.script
                    .add(p.script.is_some() && p.script == expected_script(s.lang));
            }
        }
        self.direction.add(p.dir == Some(s.dir));
        if let Some(cl) = s.code_lang {
            self.code_lang_all.add(p.code_lang == Some(cl));
            if s.clear {
                self.code_lang_clear.add(p.code_lang == Some(cl));
            }
        }
        if s.clear {
            self.code_recall_clear.add(p.kind == Some(Kind::Code));
        }
        if s.kind == Kind::Text {
            self.prose_called
                .add(matches!(p.kind, Some(Kind::Code | Kind::Mixed)));
            self.text_as_code(s, p);
        }
        if s.kind == Kind::Data
            && let Some(v) = p
                .blocks
                .iter()
                .find(|b| b.kind == BlockType::Data)
                .and_then(|b| b.valid)
        {
            self.validity.add(v == s.valid.unwrap_or(true));
        }
        self.lines.add(s, p);
        self.degraded += usize::from(p.degraded);
        self.invariant_failures += usize::from(p.invariant_failure.is_some());
        self.times.push(p.time);
    }

    fn text_as_code(&mut self, s: &Sample, p: &Prediction) {
        let code: Vec<(usize, usize)> = p
            .blocks
            .iter()
            .filter(|b| b.kind == BlockType::Code)
            .map(|b| (b.from, b.to))
            .collect();
        self.text_with_code.add(!code.is_empty());
        for (index, line) in s.lines().iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let number = index + 1;
            self.text_lines += 1;
            self.text_code_lines += usize::from(
                code.iter()
                    .any(|(from, to)| *from <= number && number <= *to),
            );
        }
    }

    fn kinds(&self) -> Vec<KindRow> {
        Kind::ALL
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let precision = ratio(self.confusion[i][i], self.predicted[i]);
                let recall = ratio(self.confusion[i][i], self.labelled[i]);
                let f1 = match (precision, recall) {
                    (Some(p), Some(r)) if p + r > 0.0 => Some(2.0 * p * r / (p + r)),
                    (Some(_), Some(_)) => Some(0.0),
                    _ => None,
                };
                KindRow {
                    kind: k.as_str(),
                    labelled: self.labelled[i],
                    predicted: self.predicted[i],
                    precision,
                    recall,
                    f1,
                }
            })
            .collect()
    }

    fn finish(mut self) -> Metrics {
        Metrics {
            kinds: self.kinds(),
            language: self.language.ratio(),
            locales: self
                .locales
                .iter()
                .map(|(lang, c)| LocaleRow {
                    lang,
                    accuracy: c.ratio(),
                })
                .collect(),
            script: self.script.ratio(),
            direction: self.direction.ratio(),
            code_lang_clear: self.code_lang_clear.ratio(),
            code_lang_all: self.code_lang_all.ratio(),
            code_recall_clear: self.code_recall_clear.ratio(),
            prose_called_code: self.prose_called.ratio(),
            text_with_code: self.text_with_code.ratio(),
            text_code_lines: Ratio::new(self.text_code_lines, self.text_lines),
            prose_as_code_lines: Ratio::new(self.lines.prose_in_code, self.lines.prose),
            blocks: self.lines.finish(),
            data_validity: self.validity.ratio(),
            degraded: self.degraded,
            invariant_failures: self.invariant_failures,
            latency: latency(&mut self.times),
            confusion: self.confusion,
        }
    }
}

pub fn compute(corpus: &Corpus, preds: &[Prediction]) -> Metrics {
    let mut tally = Tally::new();
    for (s, p) in corpus.samples.iter().zip(preds) {
        tally.add(s, p);
    }
    tally.finish()
}

pub fn scored(lang: Lang) -> bool {
    lang.as_str() != "und"
}

#[derive(Default)]
struct LineTally {
    per_type: BTreeMap<BlockType, (usize, usize)>,
    code_lang: (usize, usize),
    prose: usize,
    prose_in_code: usize,
}

impl LineTally {
    fn add(&mut self, s: &Sample, p: &Prediction) {
        if s.blocks.is_empty() {
            return;
        }
        let source = s.lines();
        let mut at: Vec<Option<(BlockType, Option<&str>)>> = vec![None; source.len() + 1];
        for b in &p.blocks {
            let to = b.to.min(source.len());
            for slot in at.iter_mut().take(to + 1).skip(b.from.max(1)) {
                *slot = Some((b.kind, b.lang.as_deref()));
            }
        }
        for e in &s.blocks {
            for line in e.from..=e.to.min(source.len()) {
                if source[line - 1].trim().is_empty() {
                    continue;
                }
                let got = at[line];
                let entry = self.per_type.entry(e.kind).or_default();
                entry.0 += usize::from(got.map(|g| g.0) == Some(e.kind));
                entry.1 += 1;
                if e.kind == BlockType::Paragraph {
                    self.prose += 1;
                    self.prose_in_code += usize::from(got.map(|g| g.0) == Some(BlockType::Code));
                }
                if let Some(lang) = e.lang {
                    self.code_lang.0 += usize::from(got == Some((BlockType::Code, Some(lang))));
                    self.code_lang.1 += 1;
                }
            }
        }
    }

    fn finish(&self) -> Blocks {
        let hits = self.per_type.values().map(|v| v.0).sum();
        let total = self.per_type.values().map(|v| v.1).sum();
        Blocks {
            lines: Ratio::new(hits, total),
            per_type: self
                .per_type
                .iter()
                .map(|(t, (h, n))| TypeRow {
                    block: t.as_str(),
                    agreement: Ratio::new(*h, *n),
                })
                .collect(),
            code_language: Ratio::new(self.code_lang.0, self.code_lang.1),
        }
    }
}

pub fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn latency(times: &mut [Duration]) -> Latency {
    times.sort_unstable();
    let pick = |permille: usize| -> f64 {
        if times.is_empty() {
            return 0.0;
        }
        let idx = (permille * times.len())
            .div_ceil(1000)
            .saturating_sub(1)
            .min(times.len() - 1);
        ms(times[idx])
    };
    Latency {
        p50: pick(500),
        p90: pick(900),
        p99: pick(990),
        max: pick(1000),
    }
}

pub fn details(corpus: &Corpus, preds: &[Prediction]) -> Vec<Detail> {
    let mut out = Vec::new();
    for (s, p) in corpus.samples.iter().zip(preds) {
        let mut m = Vec::new();
        let got_kind = p.kind.map_or("invalid", Kind::as_str);
        if p.kind != Some(s.kind) {
            m.push(format!("kind {} -> {got_kind}", s.kind.as_str()));
        }
        if scored(s.lang) && p.lang != Some(s.lang) {
            m.push(format!(
                "lang {} -> {}",
                s.lang.as_str(),
                p.lang.map_or("invalid", Lang::as_str)
            ));
        }
        if p.dir != Some(s.dir) {
            m.push(format!(
                "dir {} -> {}",
                s.dir.as_str(),
                p.dir.map_or("invalid", doxland_intel::Dir::as_str)
            ));
        }
        if let Some(cl) = s.code_lang
            && p.code_lang != Some(cl)
        {
            m.push(format!(
                "code_lang {cl} -> {}",
                p.code_lang.unwrap_or("invalid")
            ));
        }
        let mut tally = LineTally::default();
        tally.add(s, p);
        let b = tally.finish();
        if b.lines.hits < b.lines.total {
            let worst: Vec<String> = b
                .per_type
                .iter()
                .filter(|r| r.agreement.hits < r.agreement.total)
                .map(|r| format!("{} {}/{}", r.block, r.agreement.hits, r.agreement.total))
                .collect();
            m.push(format!(
                "block lines {}/{} ({})",
                b.lines.hits,
                b.lines.total,
                worst.join(", ")
            ));
        }
        if let Some(f) = &p.invariant_failure {
            m.push(format!("invariant: {f}"));
        }
        if ms(p.time) > SAMPLE_MS_MAX {
            m.push(format!("slow: {:.1} ms", ms(p.time)));
        }
        if !m.is_empty() {
            out.push(Detail {
                file: s.file.clone(),
                mismatches: m,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{ExpectedBlock, Split};
    use crate::predict::PredictedBlock;
    use doxland_intel::Dir;

    fn sample(kind: Kind, lang: &str, content: &str, blocks: Vec<ExpectedBlock>) -> Sample {
        Sample {
            file: format!("s{}.txt", content.len()),
            title: String::new(),
            kind,
            lang: Lang::parse(lang).unwrap(),
            dir: Dir::Ltr,
            code_lang: (kind == Kind::Code).then_some("python"),
            clear: kind == Kind::Code,
            blocks,
            valid: None,
            content: content.to_owned(),
        }
    }

    fn pred(
        kind: Kind,
        lang: &str,
        code_lang: &'static str,
        blocks: Vec<PredictedBlock>,
    ) -> Prediction {
        Prediction {
            kind: Some(kind),
            lang: Lang::parse(lang),
            script: Script::parse("Latn"),
            dir: Some(Dir::Ltr),
            code_lang: Some(code_lang),
            blocks,
            degraded: false,
            invariant_failure: None,
            time: Duration::from_micros(300),
        }
    }

    fn corpus(samples: Vec<Sample>) -> Corpus {
        Corpus {
            dir: ".".into(),
            split: Split::Dev,
            engine: 1,
            samples,
            bytes: 0,
        }
    }

    #[test]
    fn precision_recall_and_confusion() {
        let prose = "word ".repeat(60);
        let c = corpus(vec![
            sample(Kind::Text, "en", &prose, vec![]),
            sample(Kind::Text, "en", &prose, vec![]),
            sample(
                Kind::Code,
                "und",
                "def f():\n    return 1\n\nprint(f())\n",
                vec![],
            ),
        ]);
        let preds = vec![
            pred(Kind::Text, "en", "text", vec![]),
            pred(Kind::Code, "en", "python", vec![]),
            pred(Kind::Code, "und", "python", vec![]),
        ];
        let m = compute(&c, &preds);
        let text = &m.kinds[0];
        assert_eq!((text.labelled, text.predicted), (2, 1));
        assert_eq!(text.precision, Some(1.0));
        assert_eq!(text.recall, Some(0.5));
        let code = &m.kinds[1];
        assert_eq!(code.precision, Some(0.5));
        assert_eq!(code.recall, Some(1.0));
        assert_eq!(m.confusion[0][1], 1);
        assert_eq!(m.prose_called_code, Ratio::new(1, 2));
        assert_eq!(m.code_recall_clear, Ratio::new(1, 1));
        assert_eq!(m.code_lang_clear, Ratio::new(1, 1));
        assert_eq!(m.language, Ratio::new(2, 2));
        assert_eq!(m.kinds[3].precision, None);
    }

    #[test]
    fn block_lines_and_prose_in_code() {
        let content = "intro line\nsecond line\n\nx = 1\ny = 2\nz = 3\n";
        let expected = vec![
            ExpectedBlock {
                kind: BlockType::Paragraph,
                from: 1,
                to: 2,
                lang: None,
            },
            ExpectedBlock {
                kind: BlockType::Code,
                from: 4,
                to: 6,
                lang: Some("python"),
            },
        ];
        let c = corpus(vec![sample(Kind::Mixed, "en", content, expected)]);
        let got = vec![
            PredictedBlock {
                kind: BlockType::Code,
                from: 2,
                to: 6,
                lang: Some("python".into()),
                valid: None,
            },
            PredictedBlock {
                kind: BlockType::Paragraph,
                from: 1,
                to: 1,
                lang: None,
                valid: None,
            },
        ];
        let m = compute(&c, &[pred(Kind::Mixed, "en", "python", got)]);
        assert_eq!(m.blocks.lines, Ratio::new(4, 5));
        assert_eq!(m.prose_as_code_lines, Ratio::new(1, 2));
        assert_eq!(m.blocks.code_language, Ratio::new(3, 3));
    }

    #[test]
    fn text_shown_as_code_counts_samples_and_lines_without_labels() {
        let note = "milk\n\nbread\neggs\n\nsoap\n";
        let c = corpus(vec![
            sample(Kind::Text, "en", note, vec![]),
            sample(Kind::Text, "en", note, vec![]),
            sample(Kind::Code, "und", "def f():\n    return 1\n", vec![]),
        ]);
        let code = |from, to| PredictedBlock {
            kind: BlockType::Code,
            from,
            to,
            lang: Some("python".into()),
            valid: None,
        };
        let m = compute(
            &c,
            &[
                pred(Kind::Text, "en", "text", vec![code(2, 4)]),
                pred(Kind::Text, "en", "text", vec![]),
                pred(Kind::Code, "und", "python", vec![code(1, 2)]),
            ],
        );
        assert_eq!(m.text_with_code, Ratio::new(1, 2));
        assert_eq!(m.text_code_lines, Ratio::new(2, 8));
        assert_eq!(m.prose_called_code, Ratio::new(0, 2));
    }

    #[test]
    fn language_needs_enough_letters() {
        let c = corpus(vec![
            sample(Kind::Text, "de", "kurz", vec![]),
            sample(Kind::Text, "und", &"x ".repeat(300), vec![]),
        ]);
        let m = compute(
            &c,
            &[
                pred(Kind::Text, "en", "text", vec![]),
                pred(Kind::Text, "en", "text", vec![]),
            ],
        );
        assert_eq!(m.language.total, 0);
        assert!(m.locales.is_empty());
    }

    #[test]
    fn latency_percentiles() {
        let mut t: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        let l = latency(&mut t);
        assert!((l.p50 - 50.0).abs() < 1e-9);
        assert!((l.p90 - 90.0).abs() < 1e-9);
        assert!((l.p99 - 99.0).abs() < 1e-9);
        assert!((l.max - 100.0).abs() < 1e-9);
        assert!((latency(&mut []).max).abs() < 1e-9);
    }

    #[test]
    fn scripts_follow_the_locale() {
        assert_eq!(
            expected_script(Lang::parse("ja").unwrap()),
            Script::parse("Jpan")
        );
        assert_eq!(
            expected_script(Lang::parse("pt-BR").unwrap()),
            Script::parse("Latn")
        );
        assert_eq!(expected_script(Lang::parse("und").unwrap()), None);
    }

    #[test]
    fn details_name_every_mismatch() {
        let c = corpus(vec![sample(Kind::Code, "und", "a\nb\nc\n", vec![])]);
        let d = details(&c, &[pred(Kind::Text, "und", "text", vec![])]);
        assert_eq!(d.len(), 1);
        assert!(d[0].mismatches.iter().any(|m| m == "kind code -> text"));
        assert!(
            d[0].mismatches
                .iter()
                .any(|m| m == "code_lang python -> text")
        );
    }
}
