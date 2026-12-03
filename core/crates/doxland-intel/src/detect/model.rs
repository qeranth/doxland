use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::exp::{ONE, exp_neg};
use super::table::{EXTENSIONS, FILE_NAMES, K, LANGS, Special};

const CAP: u8 = 8;
const CURVE: [i64; 9] = [0, 100, 160, 200, 230, 250, 270, 285, 300];
const SCALE: i64 = 2;
const HINT_PRIOR: i64 = 20_000 * SCALE;
const TEXT_BASE: i64 = 15_000 * SCALE;
const TEXT_PROSE: i64 = 60_000 * SCALE;
const TEXT_DATA: i64 = 40_000 * SCALE;
const MIN_PROBABILITY_PERCENT: u128 = 55;
const MIN_LEAD: i64 = 10_000;
const MIN_FEATURES: usize = 3;
pub(crate) const HINT_CONFIDENCE: u8 = 70;
const MAX_TITLE_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Anywhere,
    Line,
    Raw,
    End,
    Special(Special),
}

#[derive(Debug)]
struct Pattern {
    place: Place,
    bytes: &'static [u8],
    fold: bool,
    word: bool,
}

#[derive(Debug)]
struct Index {
    patterns: Vec<Pattern>,
    singles: Vec<Vec<u16>>,
    pair_tables: Vec<u16>,
    pairs: Vec<[u16; 256]>,
    buckets: Vec<Vec<u16>>,
    line: Vec<Vec<u16>>,
    raw: Vec<Vec<u16>>,
    end: Vec<Vec<u16>>,
    specials: Vec<(Special, u16)>,
    langs: Vec<Vec<(u16, i64)>>,
    uses: Vec<Vec<(usize, i64)>>,
}

fn shape(kind: K) -> (Place, bool, bool) {
    match kind {
        K::W => (Place::Anywhere, false, true),
        K::Wi => (Place::Anywhere, true, true),
        K::S => (Place::Anywhere, false, false),
        K::Si => (Place::Anywhere, true, false),
        K::L => (Place::Line, false, false),
        K::Li => (Place::Line, true, false),
        K::R => (Place::Raw, false, false),
        K::E => (Place::End, false, false),
        K::X(special) => (Place::Special(special), false, false),
    }
}

fn anywhere(
    pattern: &Pattern,
    id: u16,
    singles: &mut [Vec<u16>],
    pairs: &mut [BTreeMap<u8, Vec<u16>>],
) {
    let variants = |b: u8| {
        if pattern.fold && b.to_ascii_uppercase() != b.to_ascii_lowercase() {
            vec![b.to_ascii_lowercase(), b.to_ascii_uppercase()]
        } else {
            vec![b]
        }
    };
    match pattern.bytes {
        [] => {}
        [first] => {
            for f in variants(*first) {
                singles[usize::from(f)].push(id);
            }
        }
        [first, second, ..] => {
            for f in variants(*first) {
                for s in variants(*second) {
                    pairs[usize::from(f)].entry(s).or_default().push(id);
                }
            }
        }
    }
}

fn build() -> Index {
    let mut ids: BTreeMap<(Place, bool, bool, &'static [u8]), u16> = BTreeMap::new();
    let mut patterns: Vec<Pattern> = Vec::new();
    let langs = LANGS
        .iter()
        .map(|lang| {
            lang.features
                .iter()
                .map(|feature| {
                    let (place, fold, word) = shape(feature.kind);
                    let bytes = feature.pat.as_bytes();
                    let id = *ids.entry((place, fold, word, bytes)).or_insert_with(|| {
                        patterns.push(Pattern {
                            place,
                            bytes,
                            fold,
                            word,
                        });
                        u16::try_from(patterns.len() - 1).unwrap_or(u16::MAX)
                    });
                    (id, i64::from(feature.weight))
                })
                .collect()
        })
        .collect();
    let mut index = Index {
        patterns: Vec::new(),
        singles: vec![Vec::new(); 256],
        pair_tables: vec![0; 256],
        pairs: Vec::new(),
        buckets: Vec::new(),
        line: vec![Vec::new(); 256],
        raw: vec![Vec::new(); 256],
        end: vec![Vec::new(); 256],
        specials: Vec::new(),
        uses: Vec::new(),
        langs,
    };
    let mut pairs: Vec<BTreeMap<u8, Vec<u16>>> = vec![BTreeMap::new(); 256];
    for (id, pattern) in patterns.iter().enumerate() {
        let id = u16::try_from(id).unwrap_or(u16::MAX);
        let table = match pattern.place {
            Place::Anywhere => {
                anywhere(pattern, id, &mut index.singles, &mut pairs);
                continue;
            }
            Place::Line => &mut index.line,
            Place::Raw => &mut index.raw,
            Place::End => &mut index.end,
            Place::Special(special) => {
                index.specials.push((special, id));
                continue;
            }
        };
        let Some(&first) = pattern.bytes.first() else {
            continue;
        };
        if pattern.fold {
            table[usize::from(first.to_ascii_lowercase())].push(id);
            if first.to_ascii_uppercase() != first.to_ascii_lowercase() {
                table[usize::from(first.to_ascii_uppercase())].push(id);
            }
        } else {
            table[usize::from(first)].push(id);
        }
    }
    for (first, seconds) in pairs.into_iter().enumerate() {
        if seconds.is_empty() {
            continue;
        }
        let mut table = [0u16; 256];
        for (second, ids) in seconds {
            index.buckets.push(ids);
            table[usize::from(second)] = u16::try_from(index.buckets.len()).unwrap_or(0);
        }
        index.pairs.push(table);
        index.pair_tables[first] = u16::try_from(index.pairs.len()).unwrap_or(0);
    }
    index.uses = vec![Vec::new(); patterns.len()];
    for (lang, features) in index.langs.iter().enumerate() {
        for &(id, weight) in features {
            index.uses[usize::from(id)].push((lang, weight));
        }
    }
    index.patterns = patterns;
    index
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(build)
}

fn ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn same(window: &[u8], pattern: &Pattern) -> bool {
    if pattern.fold {
        window.eq_ignore_ascii_case(pattern.bytes)
    } else {
        window == pattern.bytes
    }
}

trait Sink {
    fn bump(&mut self, id: u16);

    fn bump_special(&mut self, index: &Index, special: Special) {
        for &(kind, id) in &index.specials {
            if kind == special {
                self.bump(id);
            }
        }
    }
}

impl Sink for Vec<u16> {
    fn bump(&mut self, id: u16) {
        self.push(id);
    }
}

#[derive(Debug)]
struct Signals {
    counts: Vec<u8>,
    touched: Vec<u16>,
    nonempty: usize,
    prose: usize,
    data: usize,
    in_rule: bool,
    recipe_seen: bool,
}

impl Sink for Signals {
    fn bump(&mut self, id: u16) {
        if let Some(count) = self.counts.get_mut(usize::from(id)) {
            if *count == 0 {
                self.touched.push(id);
            }
            *count = count.saturating_add(1).min(CAP);
        }
    }
}

impl Signals {
    fn new(index: &Index) -> Signals {
        Signals {
            counts: vec![0; index.patterns.len()],
            touched: Vec::new(),
            nonempty: 0,
            prose: 0,
            data: 0,
            in_rule: false,
            recipe_seen: false,
        }
    }

    fn line(&mut self, index: &Index, flags: Flags) {
        if !flags.nonempty {
            return;
        }
        self.nonempty += 1;
        if flags.tab {
            if self.in_rule {
                self.bump_special(index, Special::Recipe);
                if !self.recipe_seen {
                    self.bump_special(index, Special::Rule);
                    self.recipe_seen = true;
                }
            }
        } else {
            self.in_rule = flags.target;
            self.recipe_seen = false;
        }
        if flags.prose {
            self.prose += 1;
        } else if flags.data {
            self.data += 1;
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Flags {
    nonempty: bool,
    tab: bool,
    target: bool,
    prose: bool,
    data: bool,
}

#[derive(Debug)]
pub(crate) struct LineScan<'a> {
    text: &'a str,
    anywhere: Vec<u16>,
    starts: Vec<u16>,
    flags: Flags,
}

pub(crate) fn scan_line(text: &str) -> LineScan<'_> {
    let index = index();
    let mut anywhere = Vec::new();
    scan_anywhere(index, text.as_bytes(), &mut anywhere);
    let mut starts = Vec::new();
    let flags = line_patterns(index, text, &mut starts);
    LineScan {
        text,
        anywhere,
        starts,
        flags,
    }
}

fn try_patterns<S: Sink>(index: &Index, bytes: &[u8], at: usize, ids: &[u16], signals: &mut S) {
    let third = bytes.get(at + 2).copied();
    for &id in ids {
        let pattern = &index.patterns[usize::from(id)];
        if let Some(&want) = pattern.bytes.get(2)
            && third.is_none_or(|have| {
                have != want && !(pattern.fold && have.eq_ignore_ascii_case(&want))
            })
        {
            continue;
        }
        let end = at + pattern.bytes.len();
        let found = bytes
            .get(at..end)
            .is_some_and(|window| same(window, pattern));
        let bounded = !pattern.word || !bytes.get(end).copied().is_some_and(ident);
        if found && bounded {
            signals.bump(id);
        }
    }
}

fn scan_anywhere<S: Sink>(index: &Index, bytes: &[u8], signals: &mut S) {
    let mut previous_ident = false;
    for at in 0..bytes.len() {
        let byte = bytes[at];
        let inside_word = previous_ident && ident(byte);
        previous_ident = ident(byte);
        if inside_word {
            continue;
        }
        let first = usize::from(byte);
        let singles = &index.singles[first];
        if !singles.is_empty() {
            try_patterns(index, bytes, at, singles, signals);
        }
        let table = usize::from(index.pair_tables[first]);
        if table == 0 {
            continue;
        }
        let Some(&next) = bytes.get(at + 1) else {
            continue;
        };
        let bucket = usize::from(index.pairs[table - 1][usize::from(next)]);
        if bucket != 0 {
            try_patterns(index, bytes, at, &index.buckets[bucket - 1], signals);
        }
    }
}

fn scan_starts<S: Sink>(index: &Index, table: &[Vec<u16>], text: &[u8], signals: &mut S) {
    let Some(&first) = text.first() else {
        return;
    };
    for &id in &table[usize::from(first)] {
        let pattern = &index.patterns[usize::from(id)];
        if text
            .get(..pattern.bytes.len())
            .is_some_and(|window| same(window, pattern))
        {
            signals.bump(id);
        }
    }
}

fn code_mark(c: char) -> bool {
    matches!(
        c,
        '{' | '}'
            | ';'
            | '='
            | '<'
            | '>'
            | '['
            | ']'
            | '$'
            | '\\'
            | '|'
            | '&'
            | '#'
            | '@'
            | '_'
            | '*'
            | '^'
            | '~'
            | '`'
    )
}

fn prose(line: &str) -> bool {
    let (mut letters, mut words, mut other, mut run, mut longest) = (0, 0, 0, 0, 0);
    let mut previous = ' ';
    let mut spaced_period = None;
    for c in line.chars() {
        if c.is_alphabetic() {
            if previous == '.'
                && run == 0
                && letters > 0
                && !*spaced_period.get_or_insert_with(|| line.contains(". "))
            {
                return false;
            }
            letters += 1;
            if run == 0 {
                words += 1;
            }
            run += 1;
            longest = longest.max(run);
        } else {
            if (c == '(' && run > 0) || code_mark(c) {
                return false;
            }
            run = 0;
            if !c.is_whitespace() {
                other += 1;
            }
        }
        previous = c;
    }
    letters >= 15 && letters * 4 >= (letters + other) * 3 && (words >= 5 || longest >= 10)
}

fn data(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    if ["http://", "https://", "www."]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
    {
        return true;
    }
    let digits_at = |from: usize| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let lead = digits_at(usize::from(bytes.first() == Some(&b'[')));
    let dated = lead == 4 && bytes.get(4) == Some(&b'-');
    let timed =
        lead == 2 && bytes.get(lead + usize::from(bytes.first() == Some(&b'['))) == Some(&b':');
    if dated || timed {
        return true;
    }
    let (mut commas, mut code, mut visible, mut numeric) = (0usize, false, 0usize, 0usize);
    for &b in bytes {
        commas += usize::from(b == b',');
        code |= matches!(b, b'{' | b'}' | b';' | b'=' | b'(' | b')');
        visible += usize::from(!b.is_ascii_whitespace());
        numeric += usize::from(
            b.is_ascii_digit() || matches!(b, b'.' | b',' | b'-' | b'+' | b'%' | b'/' | b':'),
        );
        if code && (visible - numeric) * 5 > bytes.len() {
            return false;
        }
    }
    (commas >= 2 && !code) || (visible > 0 && numeric * 10 >= visible * 8)
}

fn key_length(body: &[u8]) -> usize {
    let key = body
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        .count();
    if key > 0 && body[0].is_ascii_alphabetic() && body.get(key) == Some(&b':') {
        key
    } else {
        0
    }
}

fn key_value(trimmed: &str) -> bool {
    let body = trimmed.strip_prefix("- ").unwrap_or(trimmed).as_bytes();
    let key = key_length(body);
    key > 0 && body.get(key + 1) == Some(&b' ')
}

fn block_key(trimmed: &str) -> bool {
    let body = trimmed.strip_prefix("- ").unwrap_or(trimmed).as_bytes();
    let key = key_length(body);
    key > 0 && key + 1 == body.len()
}

fn nested_key(line: &str) -> bool {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    indent >= 2 && indent % 2 == 0 && {
        let trimmed = line[indent..].trim_end();
        key_value(trimmed) || block_key(trimmed)
    }
}

pub(crate) const HTML_TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "bdi",
    "bdo",
    "blockquote",
    "body",
    "br",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "datalist",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "menu",
    "meta",
    "meter",
    "nav",
    "noscript",
    "object",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "param",
    "picture",
    "pre",
    "progress",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "script",
    "search",
    "section",
    "select",
    "slot",
    "small",
    "source",
    "span",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "track",
    "u",
    "ul",
    "var",
    "video",
    "wbr",
];

fn tag(trimmed: &str) -> Option<bool> {
    let rest = trimmed.strip_prefix('<')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.'))
        .count();
    let name = &rest[..name_len];
    if name.is_empty() || !name.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    if !matches!(
        rest.as_bytes().get(name_len),
        Some(b' ' | b'>' | b'/') | None
    ) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    Some(HTML_TAGS.binary_search(&lower.as_str()).is_ok())
}

fn regex_dense(trimmed: &str) -> bool {
    if !(trimmed.contains('\\') || trimmed.contains('[') || trimmed.contains("(?")) {
        return false;
    }
    let (mut length, mut spaces, mut meta) = (0usize, 0usize, 0usize);
    for c in trimmed.chars() {
        length += 1;
        if c == ' ' {
            spaces += 1;
            if spaces > 1 {
                return false;
            }
        } else if matches!(
            c,
            '\\' | '^' | '$' | '.' | '|' | '?' | '*' | '+' | '(' | ')' | '[' | ']' | '{' | '}'
        ) {
            meta += 1;
        }
    }
    length >= 6 && meta * 4 >= length
}

fn target(line: &str) -> bool {
    let Some((name, rest)) = line.split_once(':') else {
        return false;
    };
    !name.is_empty()
        && !line.starts_with([' ', '\t', '#'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _.%/$()-".contains(&b))
        && !rest.starts_with([':', '='])
        && !line.trim_end().ends_with([';', '{'])
}

fn line_patterns<S: Sink>(index: &Index, line: &str, signals: &mut S) -> Flags {
    let trimmed_end = line.trim_end();
    if trimmed_end.is_empty() {
        return Flags::default();
    }
    scan_starts(index, &index.raw, line.as_bytes(), signals);
    let trimmed = trimmed_end.trim_start_matches([' ', '\t']);
    scan_starts(index, &index.line, trimmed.as_bytes(), signals);
    if let Some(&last) = trimmed_end.as_bytes().last() {
        for &id in &index.end[usize::from(last)] {
            signals.bump(id);
        }
    }
    let tab = line.starts_with('\t');
    if key_value(trimmed) {
        signals.bump_special(index, Special::KeyValue);
    }
    if block_key(trimmed) {
        signals.bump_special(index, Special::BlockKey);
    }
    if nested_key(trimmed_end) {
        signals.bump_special(index, Special::NestedKey);
    }
    match tag(trimmed) {
        Some(true) => signals.bump_special(index, Special::HtmlTag),
        Some(false) => signals.bump_special(index, Special::OtherTag),
        None => {}
    }
    if regex_dense(trimmed) {
        signals.bump_special(index, Special::RegexDense);
    }
    let prose = prose(trimmed);
    Flags {
        nonempty: true,
        tab,
        target: !tab && target(line),
        prose,
        data: !prose && data(trimmed),
    }
}

fn scan_lines(index: &Index, lines: &[&str], signals: &mut Signals) {
    for line in lines {
        let flags = line_patterns(index, line, signals);
        signals.line(index, flags);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hint {
    One(&'static str),
    ObjcOrMatlab,
}

fn bounded(title: &str) -> &str {
    let mut end = title.len().min(MAX_TITLE_BYTES);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    &title[..end]
}

fn hint(title: &str) -> Option<Hint> {
    let last = bounded(title).split_whitespace().next_back()?;
    if let Ok(at) = FILE_NAMES.binary_search_by(|(name, _)| (*name).cmp(last)) {
        return Some(Hint::One(FILE_NAMES[at].1));
    }
    let (stem, extension) = last.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() || extension.len() > 10 {
        return None;
    }
    let extension = extension.to_ascii_lowercase();
    if extension == "m" {
        return Some(Hint::ObjcOrMatlab);
    }
    EXTENSIONS
        .binary_search_by(|(known, _)| (*known).cmp(extension.as_str()))
        .ok()
        .map(|at| Hint::One(EXTENSIONS[at].1))
}

fn percent(numerator: u64, total: u64) -> u8 {
    let total = u128::from(total.max(1));
    let scaled = u128::from(numerator) * 100 + total / 2;
    u8::try_from((scaled / total).min(100)).unwrap_or(100)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Model(&'static str, u8),
    Filename(&'static str),
    Fallback(u8),
}

fn position(id: &str) -> Option<usize> {
    LANGS.iter().position(|lang| lang.id == id)
}

pub(crate) fn scores(
    title: &str,
    text: &str,
    lines: &[&str],
) -> (Vec<i64>, Vec<usize>, Option<Hint>) {
    let index = index();
    let mut signals = Signals::new(index);
    scan_anywhere(index, text.as_bytes(), &mut signals);
    scan_lines(index, lines, &mut signals);
    finish(index, title, &signals)
}

pub(crate) fn scores_cached<'a>(
    bounded: &str,
    cut: bool,
    lines: &[&str],
    cached: &dyn Fn(usize) -> Option<&'a LineScan<'a>>,
) -> (Vec<i64>, Vec<usize>) {
    let index = index();
    let mut signals = Signals::new(index);
    let mut pieces = bounded.split('\n').enumerate().peekable();
    while let Some((at, piece)) = pieces.next() {
        let complete = !cut || pieces.peek().is_some();
        let stripped = piece.strip_suffix('\r').unwrap_or(piece);
        let Some(scan) = cached(at).filter(|scan| complete && scan.text == stripped) else {
            scan_anywhere(index, piece.as_bytes(), &mut signals);
            if let Some(line) = lines.get(at) {
                let flags = line_patterns(index, line, &mut signals);
                signals.line(index, flags);
            }
            continue;
        };
        for &id in &scan.anywhere {
            signals.bump(id);
        }
        if at < lines.len() {
            for &id in &scan.starts {
                signals.bump(id);
            }
            signals.line(index, scan.flags);
        }
    }
    let (scores, distinct, _) = finish(index, "", &signals);
    (scores, distinct)
}

fn finish(index: &Index, title: &str, signals: &Signals) -> (Vec<i64>, Vec<usize>, Option<Hint>) {
    let mut scores: Vec<i64> = vec![0; LANGS.len()];
    let mut distinct: Vec<usize> = vec![0; LANGS.len()];
    for &id in &signals.touched {
        let count = signals.counts[usize::from(id)];
        for &(lang, weight) in &index.uses[usize::from(id)] {
            scores[lang] += weight * CURVE[usize::from(count)];
            if weight > 0 {
                distinct[lang] += 1;
            }
        }
    }
    for score in &mut scores {
        *score *= SCALE;
    }
    let hinted = hint(title);
    match hinted {
        Some(Hint::One(id)) => {
            if let Some(at) = position(id) {
                scores[at] += HINT_PRIOR;
            }
        }
        Some(Hint::ObjcOrMatlab) => {
            for id in ["objc", "matlab"] {
                if let Some(at) = position(id) {
                    scores[at] += HINT_PRIOR / 2;
                }
            }
        }
        None => {}
    }
    let seen = i64::try_from(signals.nonempty.max(1)).unwrap_or(i64::MAX);
    let prose = i64::try_from(signals.prose).unwrap_or(0);
    let data = i64::try_from(signals.data).unwrap_or(0);
    scores.push(TEXT_BASE + TEXT_PROSE * prose / seen + TEXT_DATA * data / seen);
    (scores, distinct, hinted)
}

pub(crate) fn classify(title: &str, text: &str, lines: &[&str]) -> Verdict {
    let (scores, distinct, hinted) = scores(title, text, lines);
    let (top, second) = best_two(&scores);
    let peak = scores[top];
    let weight = |score: i64| exp_neg(u64::try_from(peak - score).unwrap_or(u64::MAX));
    let total: u64 = scores.iter().map(|score| weight(*score)).sum();
    let lead = peak - scores[second];
    let text_wins = top == LANGS.len();
    if u128::from(ONE) * 100 >= MIN_PROBABILITY_PERCENT * u128::from(total)
        && lead >= MIN_LEAD
        && (text_wins || distinct[top] >= MIN_FEATURES)
    {
        let id = if text_wins { "text" } else { LANGS[top].id };
        return Verdict::Model(id, percent(ONE, total));
    }
    match hinted {
        Some(Hint::One(id)) => Verdict::Filename(id),
        Some(Hint::ObjcOrMatlab) => {
            let objc = position("objc").map_or(0, |at| scores[at]);
            let matlab = position("matlab").map_or(0, |at| scores[at]);
            Verdict::Filename(if matlab > objc { "matlab" } else { "objc" })
        }
        None => Verdict::Fallback(percent(weight(scores[LANGS.len()]), total)),
    }
}

fn best_two(scores: &[i64]) -> (usize, usize) {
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_tables_are_sorted() {
        assert!(EXTENSIONS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(FILE_NAMES.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn titles_give_filename_hints() {
        assert_eq!(hint("main.rs"), Some(Hint::One("rust")));
        assert_eq!(hint("my notes SCRIPT.SH"), Some(Hint::One("bash")));
        assert_eq!(hint("Makefile"), Some(Hint::One("makefile")));
        assert_eq!(hint("view.m"), Some(Hint::ObjcOrMatlab));
        assert_eq!(hint("notes.txt"), None);
        assert_eq!(hint(".rs"), None);
        assert_eq!(hint(""), None);
    }

    #[test]
    fn every_table_entry_is_reachable() {
        let index = index();
        assert!(index.patterns.len() < usize::from(u16::MAX));
        for pattern in &index.patterns {
            assert!(matches!(pattern.place, Place::Special(_)) || !pattern.bytes.is_empty());
            if pattern.place == Place::End {
                assert_eq!(pattern.bytes.len(), 1);
            }
        }
        assert!(
            LANGS
                .iter()
                .all(|lang| lang.features.iter().all(|f| f.weight != 0))
        );
    }

    #[test]
    fn line_shapes_are_classified() {
        assert!(HTML_TAGS.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(tag("<div class=\"x\">"), Some(true));
        assert_eq!(tag("</Book>"), Some(false));
        assert_eq!(tag("<groupId>x</groupId>"), Some(false));
        assert_eq!(tag("< 3"), None);
        assert!(block_key("server:"));
        assert!(!block_key("server: x"));
        assert!(nested_key("  port: 8080"));
        assert!(!nested_key("port: 8080"));
        assert!(!prose("public boolean visible() {"));
        assert!(!prose("    return self.value if value else None"));
        assert!(prose("The quick brown fox jumps over the lazy dog."));
        assert!(prose("今日はとても良い天気ですね。散歩に行きましょう。"));
        assert!(!prose("if (x == 1) { return y; }"));
        assert!(data("2026-10-01 12:00:01 INFO started"));
        assert!(data("[12:00:01] connected"));
        assert!(data("https://example.org/a"));
        assert!(data("1,2,3,4"));
        assert!(data("3.14 2.71 1.41"));
        assert!(key_value("name: doxland"));
        assert!(key_value("- image: nginx"));
        assert!(!key_value("http://x"));
        assert!(regex_dense(r"^\d{3}-\d{4}$"));
        assert!(!regex_dense("let x = y;"));
        assert!(target("all: build"));
        assert!(!target("CC := gcc"));
        assert!(!target("\tgcc -o x x.c"));
    }
}
