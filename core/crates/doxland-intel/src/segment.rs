use std::cell::OnceCell;
use std::collections::BTreeMap;

use crate::assemble::Input;
use crate::comments;
use crate::data::{self, Detected};
use crate::detect::model::{LineScan, scan_line};
use crate::diff;
use crate::ensemble;
use crate::features::{
    BRACE, CALL, COLON_BLOCK, COMMAND, COMMENT, GAPS_MAX, KEYWORD, LineInfo, MEMBER, OPERATOR,
    PREPROCESSOR, SEMI_END, line_info,
};
use crate::languages::{TEXT, alias};
use crate::model::Models;
use crate::text::is_marker;
use crate::types::{CodeSource, Degraded, Role};

const INDENT_STEPS: u32 = 1 << 20;
const BALANCED: u32 = 1 << 21;
const FENCE_INFO_MAX: usize = 32;
const HARMONY_BYTES: usize = 16_384;
const HARMONY_LEAD: i64 = 10_000;
const STEP_COST: u64 = 32;
const STEP_BASE: u64 = 1_000_000;
const POLL_EVERY: u64 = 65_536;

pub(crate) struct Clock<'c> {
    steps: u64,
    limit: u64,
    next_poll: u64,
    cancel: &'c mut dyn FnMut() -> bool,
    pub(crate) stopped: Option<Degraded>,
}

impl<'c> Clock<'c> {
    pub(crate) fn new(analysed: usize, cancel: &'c mut dyn FnMut() -> bool) -> Clock<'c> {
        let bytes = u64::try_from(analysed).unwrap_or(u64::MAX);
        Clock {
            steps: 0,
            limit: STEP_COST.saturating_mul(bytes).saturating_add(STEP_BASE),
            next_poll: POLL_EVERY,
            cancel,
            stopped: None,
        }
    }

    pub(crate) fn charge(&mut self, units: usize) -> bool {
        if self.stopped.is_some() {
            return false;
        }
        self.steps = self
            .steps
            .saturating_add(u64::try_from(units).unwrap_or(u64::MAX));
        if self.steps > self.limit {
            self.stopped = Some(Degraded::Budget);
            return false;
        }
        if self.steps >= self.next_poll {
            self.next_poll = self.steps.saturating_add(POLL_EVERY);
            if (self.cancel)() {
                self.stopped = Some(Degraded::Time);
                return false;
            }
        }
        true
    }

    pub(crate) fn poll(&mut self) -> bool {
        if self.stopped.is_some() {
            return false;
        }
        if (self.cancel)() {
            self.stopped = Some(Degraded::Time);
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Class {
    Paragraph {
        reflow: bool,
    },
    Pre(Role),
    Code {
        lang: &'static str,
        confidence: u8,
        source: CodeSource,
        fence: Option<String>,
    },
    Data(Box<Detected>),
    Log,
    Diff,
}

impl Class {
    pub(crate) fn structured(&self) -> bool {
        matches!(
            self,
            Class::Code { .. } | Class::Data(_) | Class::Log | Class::Diff
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) outer_from: usize,
    pub(crate) outer_to: usize,
    pub(crate) class: Class,
    pub(crate) confidence: u8,
    pub(crate) fenced: bool,
}

#[derive(Debug, Clone, Copy)]
struct Fence {
    ch: u8,
    len: usize,
    info: bool,
}

fn fence(line: &str) -> Option<Fence> {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let ch = *rest.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == ch).count();
    if len < 3 {
        return None;
    }
    let info = rest[len..].trim();
    if ch == b'`' && info.contains('`') {
        return None;
    }
    Some(Fence {
        ch,
        len,
        info: !info.is_empty(),
    })
}

pub(crate) fn fence_info(line: &str) -> Option<String> {
    let trimmed = line.trim_start_matches(' ');
    let info = trimmed.trim_start_matches(['`', '~']).trim();
    let clean: String = info
        .chars()
        .filter(|c| !is_marker(*c) && !c.is_control())
        .take(FENCE_INFO_MAX)
        .collect();
    let clean = clean.trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}

pub(crate) fn fences(lines: &[&str]) -> Vec<(usize, usize)> {
    let marks: Vec<Option<Fence>> = lines.iter().map(|l| fence(l)).collect();
    let mut best = [vec![0usize; lines.len() + 1], vec![0usize; lines.len() + 1]];
    for at in (0..lines.len()).rev() {
        for (slot, ch) in [(0, b'`'), (1, b'~')] {
            let here = marks[at]
                .filter(|f| f.ch == ch && !f.info)
                .map_or(0, |f| f.len);
            best[slot][at] = best[slot][at + 1].max(here);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let Some(open) = marks[at] else {
            at += 1;
            continue;
        };
        let slot = usize::from(open.ch == b'~');
        if best[slot][at + 1] < open.len {
            at += 1;
            continue;
        }
        let close = (at + 1..lines.len())
            .find(|&j| marks[j].is_some_and(|f| f.ch == open.ch && !f.info && f.len >= open.len));
        match close {
            Some(close) => {
                out.push((at, close));
                at = close + 1;
            }
            None => at += 1,
        }
    }
    out
}

pub(crate) fn diffs(lines: &[&str], taken: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if taken[at] {
            at += 1;
            continue;
        }
        let start = diff::starts_at(lines, at) || diff::hunk(lines[at]).is_some();
        if start {
            let end = diff::extent(lines, at)
                .min((at..lines.len()).find(|&j| taken[j]).unwrap_or(lines.len()));
            let mut last = end.saturating_sub(1).max(at);
            while last > at && lines[last].trim().is_empty() {
                last -= 1;
            }
            if end > at + 1 || lines[at].starts_with("diff --git ") {
                out.push((at, last));
                at = last + 1;
                continue;
            }
        }
        at += 1;
    }
    out
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Evidence {
    pub(crate) code: u32,
    pub(crate) prose: u32,
    pub(crate) bits: u32,
    pub(crate) code_lines: usize,
    pub(crate) prose_lines: usize,
    pub(crate) lines: usize,
}

impl Evidence {
    pub(crate) fn distinct(&self) -> u32 {
        self.bits.count_ones()
    }

    pub(crate) fn code_like(&self, relaxed: bool) -> bool {
        let lines = u32::try_from(self.lines).unwrap_or(u32::MAX);
        let (margin, features) = if relaxed { (0, 2) } else { (lines, 3) };
        self.code >= self.prose.saturating_add(margin).saturating_add(1)
            && self.distinct() >= features
            && self.prose_lines * 2 <= self.lines
            && (relaxed || self.code_lines * 3 >= self.lines)
    }

    pub(crate) fn strong_lines(&self) -> bool {
        let lines = u32::try_from(self.lines).unwrap_or(u32::MAX);
        self.code >= self.prose.saturating_add(lines.saturating_mul(2))
            && self.distinct() >= 5
            && self.code_lines * 3 >= self.lines * 2
            && self.prose_lines == 0
    }
}

fn indentation(infos: &[LineInfo]) -> bool {
    let indents: Vec<u16> = infos.iter().map(|i| i.indent).collect();
    let indented = indents.iter().filter(|i| **i > 0).count();
    if indented * 10 < indents.len() * 3 || indented == 0 {
        return false;
    }
    let step = indents
        .iter()
        .copied()
        .filter(|i| *i > 0)
        .min()
        .unwrap_or(0);
    step >= 2
        && indents.iter().all(|i| i % step == 0)
        && indents.iter().any(|i| *i >= step * 2 || *i == step)
}

fn balanced(infos: &[LineInfo]) -> bool {
    let mut depth: i64 = 0;
    let mut open_at_end = false;
    for info in infos {
        if depth + i64::from(info.depth_min) < 0 {
            return false;
        }
        depth += i64::from(info.depth);
        if depth > 0 {
            open_at_end = true;
        }
    }
    depth == 0 && open_at_end
}

fn commented(info: &LineInfo) -> bool {
    info.code & COMMENT != 0
}

pub(crate) fn evidence(infos: &[LineInfo]) -> Evidence {
    let mut e = Evidence {
        lines: infos.len(),
        ..Evidence::default()
    };
    let anchored = infos
        .iter()
        .any(|i| !commented(i) && i.code_points() >= 3 && i.code_points() > i.prose_points());
    for info in infos {
        let comment = anchored && commented(info);
        let code = info.code_points();
        let prose = if comment { 0 } else { info.prose_points() };
        e.code += code;
        e.prose += prose;
        e.bits |= info.code;
        if comment || code >= 3 && code > prose {
            e.code_lines += 1;
        }
        if prose >= 4 && prose > code + 1 {
            e.prose_lines += 1;
        }
    }
    if indentation(infos) {
        e.bits |= INDENT_STEPS;
        e.code += 1;
    }
    if balanced(infos) {
        e.bits |= BALANCED;
        e.code += 2;
    }
    e
}

fn log_region(infos: &[LineInfo]) -> bool {
    let n = infos.len();
    let logs = infos.iter().filter(|i| i.log).count();
    let continued = infos
        .iter()
        .filter(|i| !i.log && i.log_continuation)
        .count();
    n >= 3 && logs >= 2 && logs * 10 >= (n - continued) * 6 && logs * 10 >= n * 3
}

fn art_region(infos: &[LineInfo]) -> bool {
    let n = infos.len();
    if n < 2 {
        return false;
    }
    let boxes = infos.iter().filter(|i| i.boxes > 0).count();
    if boxes * 2 >= n {
        return true;
    }
    let nonspace: u32 = infos.iter().map(|i| i.nonspace).sum();
    let symbols: u32 = infos.iter().map(|i| i.symbols).sum();
    let letters: u32 = infos.iter().map(|i| i.letters).sum();
    let triple = infos.iter().filter(|i| i.triple).count();
    if n == 2 {
        return infos.iter().all(|i| i.letters == 0 && i.nonspace >= 3);
    }
    let bare = infos
        .iter()
        .filter(|i| i.letters == 0 && i.digits == 0 && i.symbols > 0)
        .count();
    let codeless = infos.iter().all(|i| i.code_points() < 3);
    (letters * 10 < nonspace * 3 && symbols * 100 >= nonspace * 45)
        || (letters * 2 < nonspace && triple * 2 >= n && !table_region(infos))
        || (codeless && letters * 5 < nonspace * 3 && bare * 10 >= n * 3 && symbols * 4 >= nonspace)
}

fn table_region(infos: &[LineInfo]) -> bool {
    let n = infos.len();
    if n < 3 {
        return false;
    }
    let piped = infos.iter().filter(|i| i.pipe_row || i.border).count();
    if piped * 10 >= n * 7 {
        return true;
    }
    let spaced = infos
        .iter()
        .filter(|i| i.gaps.len() >= GAPS_MAX && i.plain_words * 10 >= i.tokens * 7)
        .count();
    if spaced * 2 > n {
        return false;
    }
    let mut counts: BTreeMap<u16, usize> = BTreeMap::new();
    for info in infos {
        let mut seen: Vec<u16> = Vec::new();
        for column in info.gaps.columns() {
            for near in [column.saturating_sub(1), *column, column.saturating_add(1)] {
                if !seen.contains(&near) {
                    seen.push(near);
                }
            }
        }
        for column in seen {
            *counts.entry(column).or_default() += 1;
        }
    }
    let mut clusters = 0;
    let mut last: Option<u16> = None;
    for (column, count) in counts {
        if count * 10 >= n * 7 && last.is_none_or(|l| column > l.saturating_add(2)) {
            clusters += 1;
            last = Some(column);
        }
    }
    clusters >= 2
}

pub(crate) fn table_like(infos: &[LineInfo]) -> bool {
    let lines: Vec<LineInfo> = infos.iter().filter(|i| !i.blank).copied().collect();
    table_region(&lines)
}

fn indent_region(infos: &[LineInfo]) -> bool {
    let n = infos.len();
    let ended = infos.iter().filter(|i| i.sentence_end).count();
    infos.iter().all(|i| i.indent >= 2 && i.chars <= 100) && ended * 2 < n
}

pub(crate) fn reflow(infos: &[LineInfo]) -> bool {
    if infos.len() < 3 {
        return false;
    }
    let widest = infos
        .iter()
        .map(|i| i.chars + u32::from(i.indent))
        .max()
        .unwrap_or(0);
    if !(40..=100).contains(&widest) {
        return false;
    }
    let body = &infos[..infos.len() - 1];
    body.iter()
        .all(|i| i.chars + u32::from(i.indent) + 20 >= widest)
        && infos[1..].iter().all(|i| i.indent == 0 && !i.list)
}

pub(crate) struct Context<'s, 'a> {
    pub(crate) input: &'s Input<'a>,
    pub(crate) lines: &'s [&'a str],
    pub(crate) infos: &'s [LineInfo],
    pub(crate) scans: &'s [OnceCell<LineScan<'a>>],
    pub(crate) models: &'s Models,
    pub(crate) hint: Option<&'static str>,
}

impl<'a> Context<'_, 'a> {
    fn scan(&self, at: usize) -> Option<&LineScan<'a>> {
        let cell = self.scans.get(at)?;
        Some(cell.get_or_init(|| scan_line(self.input.text(at))))
    }

    fn guess(
        &self,
        from: usize,
        to: usize,
        prior: Option<&str>,
        hint: Option<&str>,
    ) -> Option<ensemble::Guess> {
        ensemble::guess(
            self.models,
            self.input.slice(from, to),
            prior,
            hint,
            Some(&|k| self.scan(from + k)),
        )
    }
}

#[derive(Debug, Clone)]
struct Region {
    from: usize,
    to: usize,
    short: bool,
    after_paragraph: bool,
    evidence: Evidence,
    wants_language: bool,
    candidate: OnceCell<Option<ensemble::Guess>>,
}

impl Region {
    fn candidate(&self, ctx: &Context<'_, '_>) -> Option<ensemble::Guess> {
        *self.candidate.get_or_init(|| {
            self.wants_language
                .then(|| ctx.guess(self.from, self.to, None, ctx.hint))
                .flatten()
        })
    }
}

fn split_prose(ctx: &Context<'_, '_>, from: usize, to: usize, out: &mut Vec<(usize, usize)>) {
    let infos = &ctx.infos[from..=to];
    let n = infos.len();
    let prose = |i: &LineInfo| {
        i.prose_points() >= 4
            && i.prose_points() > i.code_points() + 1
            && !i.log
            && i.code & !COMMENT == 0
    };
    let lead = infos.iter().take_while(|i| prose(i)).count();
    let tail = infos[lead..].iter().rev().take_while(|i| prose(i)).count();
    let middle = &infos[lead..n - tail];
    let structured = middle.len() >= 3 && (lead > 0 || tail > 0) && {
        let code = middle
            .iter()
            .filter(|i| i.code_points() >= 3 && i.code_points() > i.prose_points())
            .count();
        let logs = middle.iter().filter(|i| i.log).count();
        code * 2 >= middle.len() || logs * 10 >= middle.len() * 6
    };
    if !structured {
        out.push((from, to));
        return;
    }
    if lead > 0 {
        out.push((from, from + lead - 1));
    }
    out.push((from + lead, to - tail));
    if tail > 0 {
        out.push((to - tail + 1, to));
    }
}

fn regions(ctx: &Context<'_, '_>, taken: &[bool], window: usize) -> Vec<(usize, usize)> {
    let mut raw = Vec::new();
    let mut at = 0;
    while at < window {
        if taken[at] || ctx.infos[at].blank {
            at += 1;
            continue;
        }
        let start = at;
        while at < window && !taken[at] && !ctx.infos[at].blank {
            at += 1;
        }
        raw.push((start, at - 1));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (from, to) in raw {
        split_prose(ctx, from, to, &mut out);
    }
    out
}

fn fallback_class(infos: &[LineInfo]) -> (Class, u8) {
    if table_region(infos) {
        return (Class::Pre(Role::Table), 80);
    }
    if indent_region(infos) {
        return (Class::Pre(Role::Indent), 70);
    }
    (
        Class::Paragraph {
            reflow: reflow(infos),
        },
        90,
    )
}

fn regex_shaped(line: &str) -> bool {
    let bytes = line.trim().as_bytes();
    let mut count = 0;
    let mut at = 0;
    while at < bytes.len() && count < 2 {
        match bytes[at] {
            b'\\'
                if bytes
                    .get(at + 1)
                    .is_some_and(|b| b"dDwWsSbB.()[]-+*?/|{}".contains(b)) =>
            {
                count += 1;
                at += 2;
                continue;
            }
            b'[' if bytes[at + 1..].iter().take(32).any(|b| *b == b']') => count += 1,
            b'(' if bytes.get(at + 1) == Some(&b'?') => count += 1,
            b'{' if bytes.get(at + 1).is_some_and(u8::is_ascii_digit) => count += 1,
            b'^' if at == 0 => count += 1,
            b'$' if at + 1 == bytes.len() => count += 1,
            _ => {}
        }
        at += 1;
    }
    count >= 2
}

fn regex_like(lines: &[&str]) -> bool {
    let needed = lines.len().div_ceil(2);
    let mut found = 0;
    for (seen, line) in lines.iter().enumerate() {
        found += usize::from(regex_shaped(line));
        if found >= needed {
            return true;
        }
        if found + (lines.len() - seen - 1) < needed {
            return false;
        }
    }
    found >= needed
}

fn diff_fragment(lines: &[&str]) -> bool {
    let added = lines
        .iter()
        .filter(|l| l.starts_with('+') && !l.starts_with("++"))
        .count();
    let removed = lines
        .iter()
        .filter(|l| l.starts_with('-') && !l.starts_with("--"))
        .count();
    added > 0 && removed > 0 && (added + removed) * 10 >= lines.len() * 6
}

fn first_class(ctx: &Context<'_, '_>, region: &Region) -> Option<(Class, u8)> {
    let infos = &ctx.infos[region.from..=region.to];
    let lines = &ctx.lines[region.from..=region.to];
    let n = infos.len();
    if !region.short {
        let text = ctx.input.slice(region.from, region.to);
        if let Some(found) = data::region(text, n) {
            let confidence = found.confidence;
            return Some((Class::Data(Box::new(found)), confidence));
        }
        if log_region(infos) {
            let logs = infos.iter().filter(|i| i.log).count();
            let confidence = u8::try_from((50 + logs * 50 / n).min(99)).unwrap_or(99);
            return Some((Class::Log, confidence));
        }
        if diff_fragment(lines) {
            return Some(fallback_class(infos));
        }
        if region.wants_language
            && regex_like(lines)
            && let Some(guess) = region.candidate(ctx)
            && guess.lang == "regex"
            && model_code(&guess, &region.evidence)
        {
            return Some((
                code_class(guess, CodeSource::Detect),
                code_confidence(&guess, &region.evidence),
            ));
        }
    }
    if art_region(infos) {
        return Some((Class::Pre(Role::Art), 85));
    }
    if infos[0].shebang
        && let Some(guess) = region.candidate(ctx)
    {
        return Some((
            code_class(guess, CodeSource::Detect),
            guess.confidence.max(90),
        ));
    }
    None
}

fn code_class(guess: ensemble::Guess, source: CodeSource) -> Class {
    Class::Code {
        lang: guess.lang,
        confidence: guess.confidence,
        source,
        fence: None,
    }
}

const OVER_TEXT: i64 = 40_000;

fn strong_code(evidence: &Evidence) -> bool {
    let strong = SEMI_END | BRACE | COLON_BLOCK | OPERATOR | CALL | MEMBER | KEYWORD | PREPROCESSOR;
    (evidence.bits & strong).count_ones() >= 2
}

fn model_shape(evidence: &Evidence) -> bool {
    let lines = u32::try_from(evidence.lines).unwrap_or(u32::MAX);
    evidence.prose_lines * 3 <= evidence.lines
        && evidence.prose <= evidence.code.saturating_add(lines.saturating_mul(2))
}

fn model_code(guess: &ensemble::Guess, evidence: &Evidence) -> bool {
    (guess.features >= 4 && guess.over_text >= OVER_TEXT
        || guess.features >= 3 && guess.over_text >= 2 * OVER_TEXT)
        && model_shape(evidence)
}

fn commands(infos: &[LineInfo]) -> bool {
    infos.iter().filter(|i| i.code & COMMAND != 0).count() * 10 >= infos.len() * 4
}

fn markup_code(guess: &ensemble::Guess, infos: &[LineInfo]) -> bool {
    guess.lang == "latex" && guess.features >= 4 && commands(infos)
}

fn yaml_ok(guess: &ensemble::Guess, infos: &[LineInfo]) -> bool {
    guess.lang != "yaml"
        || infos.iter().filter(|i| i.key_value).count() >= 5
        || infos.iter().any(|i| i.indent > 0 && i.key_value)
}

fn code_confidence(guess: &ensemble::Guess, evidence: &Evidence) -> u8 {
    let lines = u32::try_from(evidence.lines.max(1)).unwrap_or(1);
    let surplus = evidence.code.saturating_sub(evidence.prose) / lines;
    let shape = 60 + surplus.min(9) * 4;
    let shape = u8::try_from(shape.min(99)).unwrap_or(99);
    let model = if guess.over_text >= OVER_TEXT && guess.features >= 4 {
        80
    } else {
        0
    };
    guess.confidence.max(shape).max(model)
}

pub(crate) struct Classified {
    pub(crate) segments: Vec<Segment>,
    pub(crate) stopped_at: Option<usize>,
}

fn prepare(ctx: &Context<'_, '_>, spans: &[(usize, usize)]) -> Vec<Region> {
    let mut regions = Vec::with_capacity(spans.len());
    let mut previous_paragraph_end: Option<usize> = None;
    for &(from, to) in spans {
        let infos = &ctx.infos[from..=to];
        let evidence = evidence(infos);
        let short = infos.len() <= 2 && !infos[0].shebang;
        let indented = infos.iter().all(|i| i.indent >= 4);
        let after_paragraph = indented && previous_paragraph_end.is_some_and(|end| end + 2 >= from);
        let wants_language = infos[0].shebang
            || (!short
                && (evidence.code_like(false)
                    || after_paragraph && evidence.code_like(true)
                    || evidence.prose_lines * 3 <= evidence.lines
                    || commands(infos)));
        let prose_like = evidence.prose > evidence.code && !indented;
        previous_paragraph_end = prose_like.then_some(to);
        regions.push(Region {
            from,
            to,
            short,
            after_paragraph,
            evidence,
            wants_language,
            candidate: OnceCell::new(),
        });
    }
    regions
}

fn region_code(ctx: &Context<'_, '_>, region: &Region) -> Option<(Class, u8)> {
    let e = &region.evidence;
    let infos = &ctx.infos[region.from..=region.to];
    let shaped = e.code_like(false) || region.after_paragraph && e.code_like(true);
    if region.short || !(shaped || model_shape(e) || commands(infos)) {
        return None;
    }
    let guess = region.candidate(ctx).or_else(|| {
        e.strong_lines()
            .then(|| {
                let from = region.from;
                ensemble::guess_relaxed(
                    ctx.models,
                    ctx.input.slice(from, region.to),
                    ctx.hint,
                    Some(&|k| ctx.scan(from + k)),
                )
            })
            .flatten()
    })?;
    if matches!(guess.lang, "markdown" | "diff") || !yaml_ok(&guess, infos) {
        return None;
    }
    if !(shaped || model_code(&guess, e) || markup_code(&guess, infos)) {
        return None;
    }
    let source = if region.after_paragraph {
        CodeSource::Indent
    } else {
        CodeSource::Detect
    };
    Some((code_class(guess, source), code_confidence(&guess, e)))
}

fn classify_regions(
    ctx: &Context<'_, '_>,
    regions: &[Region],
    clock: &mut Clock<'_>,
) -> (Vec<Option<(Class, u8)>>, Option<usize>) {
    let mut out = Vec::with_capacity(regions.len());
    for region in regions {
        let size = ctx.input.slice(region.from, region.to).len();
        if !clock.charge(size.saturating_mul(4).max(64)) || !clock.poll() {
            return (out, Some(region.from));
        }
        let found = first_class(ctx, region).or_else(|| region_code(ctx, region));
        out.push(found);
    }
    (out, None)
}

fn total(regions: &[Region]) -> Evidence {
    regions.iter().fold(Evidence::default(), |mut sum, r| {
        sum.code += r.evidence.code;
        sum.prose += r.evidence.prose;
        sum.bits |= r.evidence.bits;
        sum.code_lines += r.evidence.code_lines;
        sum.prose_lines += r.evidence.prose_lines;
        sum.lines += r.evidence.lines;
        sum
    })
}

fn document_language(
    ctx: &Context<'_, '_>,
    regions: &[Region],
    classes: &[Option<(Class, u8)>],
) -> Option<ensemble::Guess> {
    let seeded = regions
        .iter()
        .zip(classes)
        .any(|(r, c)| !r.short && matches!(c, Some((Class::Code { .. }, _))));
    let sum = total(regions);
    if regions.len() < 2 || sum.prose_lines * 4 > sum.lines {
        return None;
    }
    let first = regions.first()?.from;
    let last = regions.last()?.to;
    let guess = ctx.guess(first, last, None, ctx.hint).filter(|g| {
        !matches!(g.lang, "markdown" | "diff") && yaml_ok(g, &ctx.infos[first..=last])
    })?;
    let strong = (sum.code_like(false) && strong_code(&sum) && guess.features >= 4)
        || model_code(&guess, &sum);
    (strong && (seeded || regions.iter().any(|r| !r.short))).then_some(guess)
}

fn absorbable(ctx: &Context<'_, '_>, region: &Region, lang: &str) -> bool {
    let infos = &ctx.infos[region.from..=region.to];
    let e = &region.evidence;
    if infos
        .iter()
        .all(|i| i.code & COMMENT != 0 || i.code & KEYWORD != 0 && i.words <= 4)
    {
        return true;
    }
    let bracketed = infos.iter().all(|i| i.brackets >= 2 && i.plain_words <= 3);
    if bracketed || (e.prose <= 1 && e.code >= 1) || (e.prose_lines == 0 && e.code >= 2) {
        return true;
    }
    let from = region.from;
    let features = ensemble::features_for(
        ctx.input.slice(from, region.to),
        lang,
        Some(&|k| ctx.scan(from + k)),
    );
    features >= 2 || (features == 1 && e.prose <= e.code + 4)
}

fn continues(ctx: &Context<'_, '_>, previous: &Region, region: &Region) -> bool {
    let last = ctx.lines[previous.to].trim_end();
    let first = &ctx.infos[region.from];
    region.from <= previous.to + 3
        && first.indent > 0
        && (ctx.infos[previous.to].indent > 0 || last.ends_with(['{', ':', '(', '[']))
        && region.evidence.prose_lines * 2 <= region.evidence.lines
}

#[derive(Debug, Clone, Copy)]
struct Note {
    comment: bool,
    hashed: bool,
}

fn note(ctx: &Context<'_, '_>, region: &Region, lang: &str) -> Note {
    let lines = &ctx.lines[region.from..=region.to];
    let comment = comments::block(lines.iter().copied(), lang);
    Note {
        comment,
        hashed: comment
            && comments::hash_comments(lang)
            && lines.iter().any(|l| l.starts_with('#')),
    }
}

fn code_of(class: Option<&(Class, u8)>) -> Option<(&'static str, u8, u8)> {
    match class {
        Some((
            Class::Code {
                lang, confidence, ..
            },
            c,
        )) => Some((lang, *confidence, *c)),
        _ => None,
    }
}

fn absorb(
    ctx: &Context<'_, '_>,
    regions: &[Region],
    classes: &mut [Option<(Class, u8)>],
    whole: Option<ensemble::Guess>,
) {
    if let Some(guess) = whole {
        for (region, class) in regions.iter().zip(classes.iter_mut()) {
            let e = &region.evidence;
            if class.is_none() && !region.short && e.prose_lines * 3 <= e.lines {
                *class = Some((
                    code_class(guess, CodeSource::Detect),
                    code_confidence(&guess, e),
                ));
            }
        }
    }
    let count = regions.len();
    let mut verdicts: Vec<Option<bool>> = vec![None; count];
    let mut notes: Vec<Option<(&'static str, Note)>> = vec![None; count];
    let mut changed = true;
    while changed {
        changed = false;
        for index in 0..count {
            let open = matches!(
                classes[index],
                None | Some((Class::Pre(Role::Art | Role::Table), _))
            );
            let region = &regions[index];
            if !open || classes[index].is_some() && region.short {
                continue;
            }
            let before = (index > 0 && region.from <= regions[index - 1].to + 3)
                .then(|| code_of(classes[index - 1].as_ref()))
                .flatten();
            let after = (index + 1 < count && regions[index + 1].from <= region.to + 3)
                .then(|| code_of(classes[index + 1].as_ref()))
                .flatten();
            let Some((lang, confidence, c)) = before.or(after) else {
                continue;
            };
            let sandwiched = before.zip(after).is_some_and(|(b, a)| b.0 == a.0);
            let note = match notes[index] {
                Some((seen, note)) if seen == lang => note,
                _ => {
                    let note = note(ctx, region, lang);
                    notes[index] = Some((lang, note));
                    note
                }
            };
            let commented = note.comment && (!note.hashed || sandwiched || index == 0);
            let take = commented
                || if region.short {
                    let bare = region.evidence.prose <= 1;
                    let bridged = bare
                        && !sandwiched
                        && before.is_some()
                        && index + 1 < count
                        && classes[index + 1].is_none()
                        && regions[index + 1].short
                        && regions[index + 1].from <= region.to + 3
                        && *verdicts[index + 1]
                            .get_or_insert_with(|| absorbable(ctx, &regions[index + 1], lang));
                    bare && sandwiched
                        || bridged
                        || *verdicts[index].get_or_insert_with(|| absorbable(ctx, region, lang))
                } else {
                    before.is_some() && continues(ctx, &regions[index - 1], region)
                };
            if take {
                classes[index] = Some((
                    Class::Code {
                        lang,
                        confidence,
                        source: CodeSource::Detect,
                        fence: None,
                    },
                    c,
                ));
                changed = true;
            }
        }
    }
}

fn harmonize(ctx: &Context<'_, '_>, regions: &[Region], classes: &mut [Option<(Class, u8)>]) {
    let code: Vec<usize> = (0..regions.len())
        .filter(|&i| matches!(classes[i], Some((Class::Code { .. }, _))))
        .collect();
    let langs: Vec<(&str, u8)> = code
        .iter()
        .filter_map(|&i| match &classes[i] {
            Some((
                Class::Code {
                    lang, confidence, ..
                },
                _,
            )) => Some((*lang, *confidence)),
            _ => None,
        })
        .collect();
    let agree = langs.windows(2).all(|w| w[0].0 == w[1].0);
    if code.len() < 2 || agree && langs.iter().all(|(_, c)| *c >= 80) {
        return;
    }
    let mut text = String::new();
    let mut owners = Vec::new();
    for &i in &code {
        if text.len() >= HARMONY_BYTES {
            break;
        }
        text.push_str(ctx.input.slice(regions[i].from, regions[i].to));
        text.push('\n');
        owners.extend(regions[i].from..=regions[i].to);
    }
    let scans = |k: usize| owners.get(k).and_then(|&at| ctx.scan(at));
    let Some(doc) = ensemble::guess(ctx.models, &text, None, ctx.hint, Some(&scans)) else {
        return;
    };
    if doc.features < 4 || doc.lead < 3 * HARMONY_LEAD || matches!(doc.lang, "markdown" | "diff") {
        return;
    }
    for &i in &code {
        if let Some((
            Class::Code {
                lang, confidence, ..
            },
            c,
        )) = &mut classes[i]
            && *lang != doc.lang
            && *confidence < 80
        {
            *lang = doc.lang;
            *confidence = (*confidence).max(70);
            *c = (*c).max(70);
        }
    }
}

pub(crate) fn classify(ctx: &Context<'_, '_>, window: usize, clock: &mut Clock<'_>) -> Classified {
    let lines = &ctx.lines[..window];
    let fenced = fences(lines);
    let mut taken = vec![false; window];
    for &(open, close) in &fenced {
        taken[open..=close].iter_mut().for_each(|t| *t = true);
    }
    let diff_spans = diffs(lines, &taken);
    for &(from, to) in &diff_spans {
        taken[from..=to].iter_mut().for_each(|t| *t = true);
    }
    let spans = regions(ctx, &taken, window);
    let regions = prepare(ctx, &spans);
    let (mut classes, stopped_at) = classify_regions(ctx, &regions, clock);
    let classified = classes.len();
    let pending = regions
        .iter()
        .zip(&classes)
        .any(|(r, c)| c.is_none() && !r.short && r.evidence.prose_lines * 3 <= r.evidence.lines);
    let whole = if stopped_at.is_none() && pending {
        document_language(ctx, &regions, &classes)
    } else {
        None
    };
    absorb(ctx, &regions[..classified], &mut classes, whole);
    harmonize(ctx, &regions[..classified], &mut classes);
    let mut segments = Vec::new();
    for (region, class) in regions.iter().zip(classes) {
        let infos = &ctx.infos[region.from..=region.to];
        let (class, confidence) = class.unwrap_or_else(|| fallback_class(infos));
        segments.push(Segment {
            from: region.from,
            to: region.to,
            outer_from: region.from,
            outer_to: region.to,
            class,
            confidence,
            fenced: false,
        });
    }
    let stop = stopped_at.unwrap_or(window);
    for (open, close) in fenced.into_iter().filter(|(open, _)| *open < stop) {
        segments.push(fenced_segment(ctx, open, close));
    }
    for (from, to) in diff_spans.into_iter().filter(|(from, _)| *from < stop) {
        segments.push(Segment {
            from,
            to,
            outer_from: from,
            outer_to: to,
            class: Class::Diff,
            confidence: 95,
            fenced: false,
        });
    }
    segments.sort_by_key(|s| s.outer_from);
    Classified {
        segments: merge(segments, ctx),
        stopped_at,
    }
}

fn fenced_segment(ctx: &Context<'_, '_>, open: usize, close: usize) -> Segment {
    let info = fence_info(ctx.lines[open]);
    let prior = info
        .as_deref()
        .and_then(|i| alias(i.split_whitespace().next().unwrap_or("")));
    let (lang, confidence) = if close > open + 1 {
        match ctx.guess(open + 1, close - 1, prior, None) {
            Some(guess) => (guess.lang, guess.confidence),
            None => match prior.and_then(crate::languages::static_id) {
                Some(id) => (id, 90),
                None => (TEXT, 100),
            },
        }
    } else {
        (
            prior.and_then(crate::languages::static_id).unwrap_or(TEXT),
            100,
        )
    };
    Segment {
        from: open + 1,
        to: close - 1,
        outer_from: open,
        outer_to: close,
        class: Class::Code {
            lang,
            confidence,
            source: CodeSource::Fence,
            fence: info,
        },
        confidence: 100,
        fenced: true,
    }
}

fn mergeable(a: &Segment, b: &Segment, ctx: &Context<'_, '_>) -> bool {
    if a.fenced || b.fenced {
        return false;
    }
    let gap = b.outer_from.saturating_sub(a.outer_to + 1);
    match (&a.class, &b.class) {
        (
            Class::Code {
                lang: x,
                source: sx,
                ..
            },
            Class::Code {
                lang: y,
                source: sy,
                ..
            },
        ) => {
            let indented = ctx.infos.get(b.from).is_some_and(|i| i.indent > 0);
            (x == y || *x == TEXT || *y == TEXT) && sx == sy && (gap <= 2 || indented)
        }
        (Class::Log, Class::Log) | (Class::Diff, Class::Diff) => gap <= 2,
        (Class::Pre(x), Class::Pre(y)) => x == y && gap <= 2 && *x != Role::Indent,
        _ => false,
    }
}

fn merge(segments: Vec<Segment>, ctx: &Context<'_, '_>) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::with_capacity(segments.len());
    let mut joined: Vec<bool> = Vec::with_capacity(segments.len());
    for segment in segments {
        if let Some(last) = out.last_mut()
            && mergeable(last, &segment, ctx)
        {
            let differs = match (&last.class, &segment.class) {
                (Class::Code { lang: a, .. }, Class::Code { lang: b, .. }) => a != b,
                _ => false,
            };
            last.to = segment.to;
            last.outer_to = segment.outer_to;
            last.confidence = last.confidence.min(segment.confidence);
            if let Some(flag) = joined.last_mut() {
                *flag |= differs;
            }
            continue;
        }
        out.push(segment);
        joined.push(false);
    }
    for (segment, joined) in out.iter_mut().zip(joined) {
        if !joined {
            continue;
        }
        if let Class::Code {
            lang,
            confidence,
            source: CodeSource::Detect | CodeSource::Indent,
            ..
        } = &mut segment.class
            && segment.to > segment.from
            && let Some(guess) = ctx.guess(segment.from, segment.to, None, ctx.hint)
        {
            *lang = guess.lang;
            let merged = segment.confidence.max(guess.confidence);
            *confidence = merged;
            segment.confidence = merged;
        }
    }
    out
}

pub(crate) fn infos(input: &Input<'_>, window: usize) -> Vec<LineInfo> {
    (0..window).map(|at| line_info(input.text(at))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_need_a_closer_of_the_same_kind() {
        let lines = [
            "text",
            "```python",
            "x = 1",
            "```",
            "~~~",
            "y",
            "````",
            "~~~",
        ];
        assert_eq!(fences(&lines), [(1, 3), (4, 7)]);
        assert!(fences(&["```", "never closed"]).is_empty());
        assert_eq!(fences(&["````", "```", "````"]), [(0, 2)]);
        assert_eq!(fences(&["```js", "```js", "```"]), [(0, 2)]);
        let many: Vec<&str> = std::iter::repeat_n("```x", 50_000).collect();
        assert!(fences(&many).is_empty());
    }

    #[test]
    fn fence_info_is_cleaned_and_bounded() {
        assert_eq!(fence_info("```python").as_deref(), Some("python"));
        assert_eq!(fence_info("```").as_deref(), None);
        assert_eq!(fence_info("~~~ rust ").as_deref(), Some("rust"));
        assert_eq!(fence_info("```a\u{202e}b").as_deref(), Some("ab"));
        assert_eq!(
            fence_info(&format!("```{}", "x".repeat(50))).map(|s| s.len()),
            Some(FENCE_INFO_MAX)
        );
    }

    #[test]
    fn diffs_are_found_outside_fences() {
        let lines = [
            "intro",
            "--- a",
            "+++ b",
            "@@ -1 +1 @@",
            "-x",
            "+y",
            "",
            "after",
        ];
        let taken = vec![false; lines.len()];
        assert_eq!(diffs(&lines, &taken), [(1, 5)]);
        let bare = ["@@ -1,2 +1,2 @@", " a", "-b", "+c"];
        assert_eq!(diffs(&bare, &[false; 4]), [(0, 3)]);
        let plus_minus = ["+ added", "- removed"];
        assert!(diffs(&plus_minus, &[false; 2]).is_empty());
    }
}
