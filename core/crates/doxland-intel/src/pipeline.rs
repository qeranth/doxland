use std::cell::OnceCell;
use std::collections::BTreeMap;

use crate::Request;
use crate::assemble::{self, Body, Frame, Head, Input, Planned};
use crate::data::{self, Detected};
use crate::detect::model::LineScan;
use crate::document::{Document, Observations, Stats, Summary};
use crate::features::LineInfo;
use crate::languages::{TEXT, language, title_hint};
use crate::limits::{CONTENT_BYTES_MAX, SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use crate::markdown::{self, Constructs};
use crate::model::{Models, models};
use crate::natural::{
    self, DOCUMENT_LETTERS_MAX, DOCUMENT_LETTERS_MIN, PARAGRAPH_LETTERS_MAX, PARAGRAPH_LETTERS_MIN,
};
use crate::script::{Letters, Memo, first_strong};
use crate::segment::{self, Class, Clock, Context, Segment, fences};
use crate::text::{BOM, cut, measure};
use crate::types::{CodeSource, Degraded, Dir, Format, Kind, Lang, Role, View};

const BIAS: u8 = 60;

fn bounds(request: &Request<'_>) -> (usize, usize) {
    let lines = request.max_lines.clamp(1, SHOWN_LINES_MAX);
    let bytes = request.max_bytes.clamp(1, SHOWN_BYTES_MAX);
    (
        usize::try_from(lines).unwrap_or(1),
        usize::try_from(bytes).unwrap_or(1),
    )
}

fn letters(input: &Input<'_>, limit: usize, memo: &mut Memo) -> Letters {
    let mut letters = Letters::default();
    for at in 0..limit.min(input.lines.len()) {
        letters.push_str(input.text(at), memo);
    }
    letters
}

fn code_plan(input: &Input<'_>, lang: &'static str, confidence: u8) -> Vec<Planned> {
    if input.shown == 0 {
        return Vec::new();
    }
    vec![Planned {
        from: 0,
        to: input.shown - 1,
        body: Body::Code {
            lang,
            confidence,
            source: CodeSource::Whole,
            fence: None,
        },
    }]
}

struct Prepared<'a> {
    input: Input<'a>,
    stats: Stats,
    observations: Observations,
    letters: Letters,
}

fn prepare<'a>(request: &Request<'a>) -> Prepared<'a> {
    let content = cut(request.content, CONTENT_BYTES_MAX);
    let mut memo = Memo::new();
    let (stats, observations) = measure(content, &mut memo);
    let (max_lines, max_bytes) = bounds(request);
    let input = Input::new(content, max_lines, max_bytes);
    let letters = letters(&input, input.window, &mut memo);
    Prepared {
        input,
        stats,
        observations,
        letters,
    }
}

pub(crate) fn plain(request: &Request<'_>) -> Document {
    let prepared = prepare(request);
    let input = &prepared.input;
    let dir = prepared.letters.dir();
    let plan = match request.view {
        View::Code => {
            let chosen = request.syntax.and_then(language).map_or(TEXT, |l| l.id);
            code_plan(input, chosen, if chosen == TEXT { 0 } else { 100 })
        }
        View::Auto | View::Text => {
            let mut plan = Vec::new();
            assemble::paragraphs(input, 0, input.shown, dir, &mut plan);
            plan
        }
    };
    let head = Head {
        view: request.view,
        kind: Kind::Text,
        confidence: 0,
        lang: Lang::Und,
        lang_confidence: 0,
        script: prepared.letters.dominant(),
        dir,
        code_lang: TEXT,
        stats: prepared.stats,
        observations: prepared.observations,
        degraded: Some(Degraded::Plain),
    };
    assemble::finish(
        &head,
        &Frame {
            input,
            plan: &plan,
            kind: Kind::Text,
            dir,
        },
    )
}

#[derive(Debug, Default, Clone, Copy)]
struct Coverage {
    nonblank: usize,
    code: usize,
    paragraph: usize,
    log: usize,
    art: usize,
    diff: usize,
    data: usize,
    structured: bool,
}

fn coverage(segments: &[Segment], infos: &[LineInfo], covered: usize) -> Coverage {
    let mut c = Coverage {
        nonblank: infos[..covered.min(infos.len())]
            .iter()
            .filter(|i| !i.blank)
            .count(),
        ..Coverage::default()
    };
    for segment in segments {
        if segment.from > segment.to {
            continue;
        }
        let lines = infos
            .get(segment.from..=segment.to.min(infos.len().saturating_sub(1)))
            .map_or(0, |s| s.iter().filter(|i| !i.blank).count());
        match &segment.class {
            Class::Code { .. } => c.code += lines,
            Class::Paragraph { .. } => c.paragraph += lines,
            Class::Log => c.log += lines,
            Class::Diff => c.diff += lines,
            Class::Data(_) => c.data += lines,
            Class::Pre(Role::Art) => c.art += lines,
            Class::Pre(_) => {}
        }
        c.structured |= segment.class.structured();
    }
    c
}

fn percent(part: usize, whole: usize) -> usize {
    (part * 100).checked_div(whole).unwrap_or(0)
}

fn constructs(input: &Input<'_>, infos: &[LineInfo], covered: usize) -> (Constructs, usize) {
    let lines: Vec<&str> = (0..covered).map(|at| input.text(at)).collect();
    let fenced = fences(&lines);
    let mut inside = vec![false; covered];
    for &(open, close) in &fenced {
        inside[open..=close].iter_mut().for_each(|f| *f = true);
    }
    let mut total = Constructs {
        fence: !fenced.is_empty(),
        ..Constructs::default()
    };
    let mut marked = 0;
    let mut previous_text = false;
    for (at, line) in lines.iter().enumerate() {
        if inside[at] {
            marked += 1;
            previous_text = false;
            continue;
        }
        let (found, any) = markdown::line_constructs(line, previous_text, false);
        total.atx |= found.atx;
        total.setext |= found.setext;
        total.list |= found.list;
        total.quote |= found.quote;
        total.strong |= found.strong;
        total.em |= found.em;
        total.code |= found.code;
        total.link |= found.link;
        total.table |= found.table;
        total.rule |= found.rule;
        marked += usize::from(any);
        previous_text = !infos[at].blank && !found.list && !found.atx;
    }
    (total, marked)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hint {
    None,
    Text,
    Markdown,
    Data,
    Log,
    Diff,
    Code,
}

fn hint_of(token: Option<&str>) -> Hint {
    match token {
        None => Hint::None,
        Some("text") => Hint::Text,
        Some("markdown") => Hint::Markdown,
        Some("csv" | "tsv" | "json" | "yaml" | "xml") => Hint::Data,
        Some("log") => Hint::Log,
        Some("diff") => Hint::Diff,
        Some(_) => Hint::Code,
    }
}

fn weighted_confidence(segments: &[Segment], wanted: fn(&Class) -> bool) -> usize {
    let (sum, lines) = segments
        .iter()
        .filter(|s| wanted(&s.class) && s.from <= s.to)
        .fold((0usize, 0usize), |(sum, lines), s| {
            let n = s.to - s.from + 1;
            (sum + usize::from(s.confidence) * n, lines + n)
        });
    sum.checked_div(lines).unwrap_or(0)
}

fn clamp_confidence(value: usize) -> u8 {
    u8::try_from(value.min(100)).unwrap_or(100)
}

fn decide(segments: &[Segment], c: Coverage, md: (Constructs, usize), hint: Hint) -> (Kind, u8) {
    let n = c.nonblank.max(1);
    let (code, paragraph, log, art, diff) = (
        percent(c.code, n),
        percent(c.paragraph, n),
        percent(c.log, n),
        percent(c.art, n),
        percent(c.diff, n),
    );
    let diff_needed = if hint == Hint::Diff { 70 } else { 80 };
    if diff >= diff_needed {
        return (
            Kind::Diff,
            clamp_confidence(70 + (diff - diff_needed.min(diff)) * 3 / 2),
        );
    }
    let code_needed = match hint {
        Hint::Code => 80,
        Hint::Text => 90,
        _ => 85,
    };
    if code >= code_needed && paragraph <= 10 {
        let blocks = weighted_confidence(segments, |c| matches!(c, Class::Code { .. }));
        let cover = 60 + (code - code_needed) * 3;
        return (
            Kind::Code,
            clamp_confidence(usize::midpoint(blocks, cover.min(100))),
        );
    }
    let log_needed = if hint == Hint::Log { 60 } else { 70 };
    if log >= log_needed {
        let blocks = weighted_confidence(segments, |c| matches!(c, Class::Log));
        return (
            Kind::Log,
            clamp_confidence((blocks + 60 + (log - log_needed)) / 2 + 10),
        );
    }
    let (found, marked) = md;
    let types = found.types();
    let markdown_types = if hint == Hint::Markdown { 2 } else { 3 };
    let markdown = c.paragraph > 0
        && ((found.atx && found.others() >= 2)
            || (types >= markdown_types && percent(marked, n) >= 30));
    if markdown {
        return (Kind::Markdown, clamp_confidence(55 + 8 * types));
    }
    if art >= 60 && paragraph < 30 {
        return (Kind::Art, clamp_confidence(60 + art - 60));
    }
    if c.structured && paragraph >= 15 {
        let blocks = weighted_confidence(segments, Class::structured);
        return (Kind::Mixed, clamp_confidence(blocks.min(85)));
    }
    let structured = percent(c.code + c.log + c.diff + c.data, n);
    (Kind::Text, clamp_confidence(100 - structured.min(50)))
}

fn downgrade(segment: &mut Segment, infos: &[LineInfo]) {
    let slice = &infos[segment.outer_from..=segment.outer_to.min(infos.len() - 1)];
    let indented = slice.iter().filter(|i| !i.blank).all(|i| i.indent >= 2);
    segment.class = if indented {
        Class::Pre(Role::Indent)
    } else if crate::segment::table_like(slice) {
        Class::Pre(Role::Table)
    } else {
        Class::Paragraph { reflow: false }
    };
    segment.from = segment.outer_from;
    segment.to = segment.outer_to;
    segment.confidence = 60;
}

fn bias(kind: Kind, confidence: u8, segments: &mut [Segment], infos: &[LineInfo]) -> (Kind, u8) {
    let kind = if kind != Kind::Text && confidence < BIAS {
        Kind::Text
    } else {
        kind
    };
    for segment in segments.iter_mut() {
        if segment.class.structured() && !segment.fenced && segment.confidence < BIAS {
            downgrade(segment, infos);
        }
    }
    let structured = segments.iter().any(|s| s.class.structured());
    if kind == Kind::Mixed && !structured {
        return (Kind::Text, confidence);
    }
    (
        kind,
        if kind == Kind::Text && confidence < BIAS {
            100 - confidence
        } else {
            confidence
        },
    )
}

fn largest_code(segments: &[Segment], with_language: bool) -> &'static str {
    let mut best: Option<(usize, &'static str)> = None;
    for segment in segments {
        if let Class::Code { lang, .. } = segment.class
            && (!with_language || lang != TEXT)
            && segment.from <= segment.to
        {
            let size = segment.to - segment.from + 1;
            if best.is_none_or(|(n, _)| size > n) {
                best = Some((size, lang));
            }
        }
    }
    best.map_or(TEXT, |(_, lang)| lang)
}

fn code_lang(kind: Kind, segments: &[Segment]) -> &'static str {
    match kind {
        Kind::Code => largest_code(segments, false),
        Kind::Mixed => largest_code(segments, true),
        Kind::Markdown => "markdown",
        Kind::Diff => "diff",
        Kind::Data => segments
            .iter()
            .find_map(|s| match &s.class {
                Class::Data(d) => Some(match d.format {
                    Format::Json => "json",
                    Format::Yaml => "yaml",
                    Format::Xml => "xml",
                    Format::Csv | Format::Tsv => TEXT,
                }),
                _ => None,
            })
            .unwrap_or(TEXT),
        Kind::Text | Kind::Log | Kind::Art => TEXT,
    }
}

struct Analysis {
    kind: Kind,
    confidence: u8,
    code_lang: &'static str,
    segments: Vec<Segment>,
    covered: usize,
    whole: bool,
    stopped: Option<Degraded>,
}

fn whole_data(input: &Input<'_>, infos: &[LineInfo], found: Detected) -> Analysis {
    let last = input.shown.max(input.window).saturating_sub(1);
    let confidence = found.confidence;
    let mut segments = vec![Segment {
        from: 0,
        to: last,
        outer_from: 0,
        outer_to: last,
        class: Class::Data(Box::new(found)),
        confidence,
        fenced: false,
    }];
    let (kind, confidence) = bias(Kind::Data, confidence, &mut segments, infos);
    if !matches!(segments[0].class, Class::Data(_)) {
        segments = split_paragraphs(input, infos, 0, last);
    }
    Analysis {
        kind,
        confidence,
        code_lang: code_lang(kind, &segments),
        segments,
        covered: last + 1,
        whole: true,
        stopped: None,
    }
}

fn split_paragraphs(input: &Input<'_>, infos: &[LineInfo], from: usize, to: usize) -> Vec<Segment> {
    let mut plan = Vec::new();
    assemble::paragraphs(input, from, to + 1, Dir::Ltr, &mut plan);
    plan.into_iter()
        .map(|p| Segment {
            from: p.from,
            to: p.to,
            outer_from: p.from,
            outer_to: p.to,
            class: Class::Paragraph {
                reflow: segment::reflow(&infos[p.from..=p.to.min(infos.len() - 1)]),
            },
            confidence: 90,
            fenced: false,
        })
        .collect()
}

fn segmented(
    input: &Input<'_>,
    infos: &[LineInfo],
    models: &Models,
    hint: Option<&'static str>,
    clock: &mut Clock<'_>,
) -> Analysis {
    let lines: Vec<&str> = (0..input.window).map(|at| input.text(at)).collect();
    let scans: Vec<OnceCell<LineScan<'_>>> = (0..input.window).map(|_| OnceCell::new()).collect();
    let ctx = Context {
        input,
        lines: &lines,
        infos,
        scans: &scans,
        models,
        hint,
    };
    let classified = segment::classify(&ctx, input.window, clock);
    let covered = classified.stopped_at.unwrap_or(input.window);
    let mut segments = classified.segments;
    let found = coverage(&segments, infos, covered);
    let md = constructs(input, infos, covered);
    let (kind, confidence) = decide(&segments, found, md, hint_of(hint));
    let (kind, confidence) = bias(kind, confidence, &mut segments, infos);
    Analysis {
        kind,
        confidence,
        code_lang: code_lang(kind, &segments),
        segments,
        covered,
        whole: false,
        stopped: clock.stopped,
    }
}

type Known = BTreeMap<(usize, usize), Option<Lang>>;

fn profile(
    models: &Models,
    input: &Input<'_>,
    planned: &Planned,
    memo: &mut Memo,
) -> natural::Profile {
    let last = input.lines.len().saturating_sub(1);
    let mut profile = natural::Profile::new(&models.lang);
    for at in planned.from..=planned.to.min(last) {
        if profile.used() >= PARAGRAPH_LETTERS_MAX {
            break;
        }
        profile.add(&models.lang, input.text(at), PARAGRAPH_LETTERS_MAX, memo);
    }
    profile
}

fn languages(models: &Models, input: &Input<'_>, plan: &mut [Planned]) -> (natural::Guess, Known) {
    let mut memo = Memo::new();
    let mut doc = natural::Profile::new(&models.lang);
    let mut known = Known::new();
    for planned in plan.iter_mut() {
        let prose = match &planned.body {
            Body::Paragraph { .. }
            | Body::Heading { .. }
            | Body::List { .. }
            | Body::Quote { .. } => true,
            Body::Pre { role, .. } => *role != Role::Art,
            _ => false,
        };
        if !prose {
            continue;
        }
        let profile = profile(models, input, planned, &mut memo);
        let range = (planned.from, planned.to);
        if let Body::Paragraph { lang, .. }
        | Body::Heading { lang, .. }
        | Body::Quote { lang, .. } = &mut planned.body
        {
            *lang = profile
                .decide(&models.lang, PARAGRAPH_LETTERS_MIN)
                .lang
                .registry();
            known.insert(range, *lang);
        }
        if doc.used() < DOCUMENT_LETTERS_MAX {
            doc.merge(&profile);
        }
    }
    (doc.decide(&models.lang, DOCUMENT_LETTERS_MIN), known)
}

fn view_languages(models: &Models, input: &Input<'_>, plan: &mut [Planned], known: &Known) {
    let mut memo = Memo::new();
    for planned in plan.iter_mut() {
        let range = (planned.from, planned.to);
        let decided = match known.get(&range) {
            Some(lang) => *lang,
            None if matches!(
                planned.body,
                Body::Paragraph { .. } | Body::Heading { .. } | Body::Quote { .. }
            ) =>
            {
                profile(models, input, planned, &mut memo)
                    .decide(&models.lang, PARAGRAPH_LETTERS_MIN)
                    .lang
                    .registry()
            }
            None => continue,
        };
        if let Body::Paragraph { lang, .. }
        | Body::Heading { lang, .. }
        | Body::Quote { lang, .. } = &mut planned.body
        {
            *lang = decided;
        }
    }
}

fn dir_of(input: &Input<'_>, from: usize, to: usize, fallback: Dir) -> Dir {
    first_strong((from..=to).map(|at| input.text(at))).unwrap_or(fallback)
}

fn auto_plan(analysis: &Analysis, input: &Input<'_>, dir: Dir) -> Vec<Planned> {
    let mut plan = Vec::new();
    let markdown = analysis.kind == Kind::Markdown;
    for segment in &analysis.segments {
        if segment.from > segment.to {
            continue;
        }
        let (from, to) = (segment.from, segment.to);
        let body = match &segment.class {
            Class::Paragraph { .. } | Class::Pre(Role::Indent) if markdown => {
                markdown::structure(input, from, to, dir, &mut plan);
                continue;
            }
            Class::Paragraph { reflow } => Body::Paragraph {
                dir: dir_of(input, from, to, dir),
                lang: None,
                reflow: *reflow,
            },
            Class::Pre(role) => Body::Pre {
                role: *role,
                dir: if *role == Role::Indent {
                    dir_of(input, from, to, dir)
                } else {
                    Dir::Ltr
                },
            },
            Class::Code {
                lang,
                confidence,
                source,
                fence,
            } => Body::Code {
                lang,
                confidence: *confidence,
                source: *source,
                fence: fence.clone(),
            },
            Class::Data(found) => Body::Data {
                format: found.format,
                error: found.error,
                whole: analysis.whole,
            },
            Class::Log => Body::Log,
            Class::Diff => Body::Diff,
        };
        plan.push(Planned { from, to, body });
    }
    plan
}

fn text_plan(analysis: &Analysis, input: &Input<'_>, dir: Dir) -> Vec<Planned> {
    let mut plan = Vec::new();
    for segment in &analysis.segments {
        let (from, to) = (segment.outer_from, segment.outer_to);
        let body = match &segment.class {
            Class::Code { .. } | Class::Data(_) | Class::Diff => Body::Pre {
                role: Role::Indent,
                dir: dir_of(input, from, to, dir),
            },
            Class::Log => {
                assemble::paragraphs(input, from, to + 1, dir, &mut plan);
                continue;
            }
            Class::Paragraph { reflow } => Body::Paragraph {
                dir: dir_of(input, from, to, dir),
                lang: None,
                reflow: *reflow,
            },
            Class::Pre(role) => Body::Pre {
                role: *role,
                dir: if *role == Role::Indent {
                    dir_of(input, from, to, dir)
                } else {
                    Dir::Ltr
                },
            },
        };
        plan.push(Planned { from, to, body });
    }
    plan
}

fn view_plan(
    request: &Request<'_>,
    analysis: &Analysis,
    input: &Input<'_>,
    dir: Dir,
) -> Vec<Planned> {
    match request.view {
        View::Code => {
            let chosen = request.syntax.and_then(language).map(|l| l.id);
            let lang = chosen.unwrap_or(analysis.code_lang);
            let confidence = if chosen.is_some() {
                100
            } else if lang == TEXT {
                0
            } else {
                analysis.confidence
            };
            code_plan(input, lang, confidence)
        }
        View::Auto => auto_plan(analysis, input, dir),
        View::Text => text_plan(analysis, input, dir),
    }
}

pub(crate) fn analyze(request: &Request<'_>, cancel: &mut dyn FnMut() -> bool) -> Document {
    let Some(models) = models() else {
        return plain(request);
    };
    let prepared = prepare(request);
    let input = &prepared.input;
    let window_bytes = input
        .lines
        .get(input.window.wrapping_sub(1))
        .map_or(0, |line| line.end);
    let mut clock = Clock::new(window_bytes, cancel);
    let infos = segment::infos(input, input.window);
    let dir = prepared.letters.dir();
    let hint = title_hint(request.title);
    let body = input.content.strip_prefix(BOM).unwrap_or(input.content);
    let analysis = match data::whole(body) {
        Some(found) => whole_data(input, &infos, found),
        None => segmented(input, &infos, models, hint, &mut clock),
    };
    let mut auto = auto_plan(&analysis, input, dir);
    let (document_lang, known) = languages(models, input, &mut auto);
    let mut plan = if request.view == View::Auto {
        auto
    } else {
        let mut plan = view_plan(request, &analysis, input, dir);
        view_languages(models, input, &mut plan, &known);
        plan
    };
    let continued = !analysis.whole && analysis.covered < input.shown;
    if continued && request.view != View::Code {
        assemble::continue_plan(&mut plan, input, analysis.covered, dir);
    }
    let degraded = if continued && input.window < input.shown {
        Some(Degraded::Size)
    } else {
        analysis.stopped
    };
    let head = Head {
        view: request.view,
        kind: analysis.kind,
        confidence: analysis.confidence,
        lang: document_lang.lang,
        lang_confidence: document_lang.confidence,
        script: prepared.letters.dominant(),
        dir,
        code_lang: analysis.code_lang,
        stats: prepared.stats,
        observations: prepared.observations,
        degraded,
    };
    assemble::finish(
        &head,
        &Frame {
            input,
            plan: &plan,
            kind: analysis.kind,
            dir,
        },
    )
}

pub(crate) fn summarize(content: &str, title: &str, cancel: &mut dyn FnMut() -> bool) -> Summary {
    let request = Request {
        content,
        title,
        view: View::Auto,
        syntax: None,
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    };
    analyze(&request, cancel).summary()
}
