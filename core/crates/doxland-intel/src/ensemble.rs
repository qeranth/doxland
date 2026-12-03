use crate::detect::table::LANGS;

use crate::detect::model::LineScan;
use crate::detect::{model, modeline, shebang, structure};
use crate::languages::OBJC_OR_MATLAB;
use crate::model::Models;
use crate::model::tokens::{IDENT, KEYWORD, Tokens, key};
use crate::text::cut;

const TOP: usize = 6;
const TOKENS_MAX: usize = 1_024;
const LINES_MAX: usize = 400;
const ENSEMBLE_BYTES: usize = 16_384;
const FENCE_PRIOR: i64 = 80_000;
const HINT_PRIOR: i64 = 30_000;
const MARGIN: i64 = 10_000;
const TOKEN_WEIGHT: i64 = 2_500;
const CLOSE_CALL: i64 = 4 * MARGIN;
const FEATURES_MIN: usize = 3;
const STRUCTURE_FEATURES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Guess {
    pub(crate) lang: &'static str,
    pub(crate) confidence: u8,
    pub(crate) features: usize,
    pub(crate) lead: i64,
    pub(crate) over_text: i64,
}

fn position(id: &str) -> Option<usize> {
    LANGS.iter().position(|lang| lang.id == id)
}

fn add_prior(scores: &mut [i64], id: Option<&str>, weight: i64) {
    match id {
        Some(OBJC_OR_MATLAB) => {
            for id in ["objc", "matlab"] {
                if let Some(at) = position(id) {
                    scores[at] += weight / 2;
                }
            }
        }
        Some(id) => {
            if let Some(at) = position(id) {
                scores[at] += weight;
            }
        }
        None => {}
    }
}

fn stream<'a>(lines: &[&'a str]) -> Tokens<'a> {
    let mut tokens = Tokens::new(TOKENS_MAX);
    tokens.run(lines.iter().copied());
    tokens
}

fn token_costs(
    models: &Models,
    stream: &Tokens<'_>,
    masks: &[u64],
    candidate: usize,
) -> Option<i64> {
    let table = models.code.langs.get(candidate)?;
    if stream.classes.len() < 3 {
        return None;
    }
    let bit = 1u64 << candidate;
    let mut words = masks.iter();
    let mut window = [0u8; 3];
    let mut total = 0i64;
    for (at, class) in stream.classes.iter().enumerate() {
        let class = if *class == IDENT && words.next().is_some_and(|mask| mask & bit != 0) {
            KEYWORD
        } else {
            *class
        };
        window = [window[1], window[2], class];
        if at >= 2 {
            total += i64::from(table.cost(key(window)));
        }
    }
    let count = i64::try_from(stream.classes.len() - 2).unwrap_or(1);
    Some(total * 16 / count)
}

fn apply_tokens(models: &Models, lines: &[&str], scores: &mut [i64]) {
    let mut order: Vec<usize> = (0..LANGS.len()).collect();
    order.sort_by_key(|&at| (std::cmp::Reverse(scores[at]), at));
    let stream = stream(lines);
    let masks: Vec<u64> = stream
        .words
        .iter()
        .map(|word| models.code.keyword_mask(word))
        .collect();
    let candidates: Vec<(usize, i64)> = order
        .iter()
        .take(TOP)
        .filter_map(|&at| token_costs(models, &stream, &masks, at).map(|cost| (at, cost)))
        .collect();
    if candidates.len() < 2 {
        return;
    }
    let mean = candidates.iter().map(|(_, cost)| cost).sum::<i64>()
        / i64::try_from(candidates.len()).unwrap_or(1);
    for (at, cost) in candidates {
        scores[at] += (mean - cost) * TOKEN_WEIGHT / 16;
    }
}

fn top_two(scores: &[i64]) -> (usize, usize) {
    let mut top = 0;
    for (at, score) in scores.iter().enumerate() {
        if *score > scores[top] {
            top = at;
        }
    }
    let mut second = usize::from(top == 0);
    for (at, score) in scores.iter().enumerate() {
        if at != top && *score > scores[second] {
            second = at;
        }
    }
    (top, second)
}

fn close_call(scores: &[i64], distinct: &[usize]) -> bool {
    let mut best = (i64::MIN, 0);
    let mut second = i64::MIN;
    for (at, score) in scores.iter().enumerate() {
        if *score > best.0 {
            second = best.0;
            best = (*score, at);
        } else if *score > second {
            second = *score;
        }
    }
    best.0.saturating_sub(second) < CLOSE_CALL
        || distinct.get(best.1).is_none_or(|n| *n <= FEATURES_MIN)
}

fn bounded_lines(text: &str) -> (&str, Vec<&str>) {
    let bounded = cut(text, ENSEMBLE_BYTES);
    let lines: Vec<&str> = bounded
        .split('\n')
        .take(LINES_MAX)
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    (bounded, lines)
}

pub(crate) type Scans<'s, 'a> = &'s dyn Fn(usize) -> Option<&'a LineScan<'a>>;

fn scored(
    text: &str,
    bounded: &str,
    lines: &[&str],
    scans: Option<Scans<'_, '_>>,
) -> (Vec<i64>, Vec<usize>) {
    if let Some(scans) = scans {
        return model::scores_cached(bounded, bounded.len() < text.len(), lines, scans);
    }
    let (scores, distinct, _) = model::scores("", bounded, lines);
    (scores, distinct)
}

pub(crate) fn features_for(text: &str, lang: &str, scans: Option<Scans<'_, '_>>) -> usize {
    let Some(at) = position(lang) else {
        return 0;
    };
    let (bounded, lines) = bounded_lines(text);
    let (_, distinct) = scored(text, bounded, &lines, scans);
    distinct.get(at).copied().unwrap_or(0)
}

fn confidence(lead: i64, features: usize) -> u8 {
    let raw = 40 + lead / 2_500 + 4 * i64::try_from(features.min(10)).unwrap_or(10);
    u8::try_from(raw.clamp(1, 99)).unwrap_or(99)
}

pub(crate) fn guess(
    models: &Models,
    text: &str,
    prior: Option<&str>,
    hint: Option<&str>,
    scans: Option<Scans<'_, '_>>,
) -> Option<Guess> {
    decide(models, text, prior, hint, false, scans)
}

pub(crate) fn guess_relaxed(
    models: &Models,
    text: &str,
    hint: Option<&str>,
    scans: Option<Scans<'_, '_>>,
) -> Option<Guess> {
    decide(models, text, None, hint, true, scans)
}

fn decide(
    models: &Models,
    text: &str,
    prior: Option<&str>,
    hint: Option<&str>,
    relaxed: bool,
    scans: Option<Scans<'_, '_>>,
) -> Option<Guess> {
    let (bounded, lines) = bounded_lines(text);
    let first = lines.first().copied().unwrap_or("");
    if let Some(lang) = shebang(first).or_else(|| modeline(&lines)) {
        return Some(Guess {
            lang,
            confidence: 99,
            features: STRUCTURE_FEATURES,
            lead: i64::MAX,
            over_text: i64::MAX,
        });
    }
    if let Some((lang, confidence)) = structure::detect(bounded, &lines) {
        return Some(Guess {
            lang,
            confidence,
            features: STRUCTURE_FEATURES,
            lead: i64::MAX,
            over_text: i64::MAX,
        });
    }
    let (mut scores, distinct) = scored(text, bounded, &lines, scans);
    let text = scores.get(LANGS.len()).copied().unwrap_or(0);
    scores.truncate(LANGS.len());
    add_prior(&mut scores, prior, FENCE_PRIOR);
    add_prior(&mut scores, hint, HINT_PRIOR);
    if close_call(&scores, &distinct) {
        apply_tokens(models, &lines, &mut scores);
    }
    let (top, second) = top_two(&scores);
    let lead = scores[top] - scores[second];
    let features = distinct[top];
    let declared = prior.is_some_and(|p| p == LANGS[top].id) && features >= 1;
    let (features_min, margin) = if relaxed {
        (FEATURES_MIN - 1, MARGIN / 2)
    } else {
        (FEATURES_MIN, MARGIN)
    };
    ((features >= features_min && lead >= margin) || declared).then(|| Guess {
        lang: LANGS[top].id,
        confidence: if declared {
            99
        } else {
            confidence(lead, features)
        },
        features,
        lead,
        over_text: scores[top] - text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(text: &str) -> Option<&'static str> {
        guess(crate::model::models().unwrap(), text, None, None, None).map(|g| g.lang)
    }

    #[test]
    fn clear_code_names_its_language() {
        assert_eq!(
            lang("def load(path):\n    with open(path) as f:\n        return json.load(f)\n"),
            Some("python")
        );
        assert_eq!(
            lang("package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"hi\")\n}\n"),
            Some("go")
        );
        assert_eq!(lang("#!/bin/sh\necho hi\n"), Some("bash"));
        assert_eq!(lang("{\"a\": [1, 2]}"), Some("json"));
    }

    #[test]
    fn prose_names_no_language() {
        assert_eq!(
            lang("We met on friday and talked about the garden.\nThen we went home.\n"),
            None
        );
    }

    #[test]
    fn a_declared_fence_language_wins_with_some_evidence() {
        let found = guess(
            crate::model::models().unwrap(),
            "x = 1\nprint(x)\n",
            Some("python"),
            None,
            None,
        );
        assert_eq!(found.map(|g| g.lang), Some("python"));
    }
}
