mod budget;
mod compact;
mod json;
mod lines;
mod myers;
mod words;

use budget::Budget;
use lines::Lines;
use words::Pair;

pub const VERSION: u32 = 1;
pub const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_LINES: usize = 20_000;
pub const MAX_DISTANCE: usize = 10_000;
pub const MAX_STEPS: u64 = 50_000_000;
pub const CONTEXT: usize = 3;
pub const MAX_OUTPUT_LINES: usize = 5_000;
pub const MAX_LINE_CHARS: usize = 2_000;
pub const MAX_LINE_SEGMENTS: usize = 64;
pub const MAX_PAIRED_RUN: usize = 64;
pub const MAX_PAIRED_CHARS: usize = 4_096;
const WORD_STEPS: u64 = 20_000_000;
const COMPACT_STEPS: usize = 4_000_000;

pub use json::with_revisions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Lines,
    Coarse,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Lines => "lines",
            Mode::Coarse => "coarse",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Equal,
    Delete,
    Insert,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Equal => "eq",
            Kind::Delete => "del",
            Kind::Insert => "ins",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Text,
    Deleted,
    Added,
}

impl Class {
    pub fn code(self) -> char {
        match self {
            Class::Text => 't',
            Class::Deleted => 'd',
            Class::Added => 'a',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment<'a> {
    pub class: Class,
    pub text: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'a> {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub segments: Vec<Segment<'a>>,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk<'a> {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<Line<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff<'a> {
    pub mode: Mode,
    pub identical: bool,
    pub stats: Stats,
    pub hunks: Vec<Hunk<'a>>,
    pub truncated: bool,
}

impl Diff<'_> {
    pub fn body_json(&self) -> String {
        json::body(self)
    }

    pub fn to_json(&self, from: u32, to: u32) -> String {
        with_revisions(from, to, &self.body_json())
    }
}

#[derive(Debug, Clone, Copy)]
enum Run {
    Equal {
        a: usize,
        b: usize,
        len: usize,
    },
    Change {
        a: usize,
        a_len: usize,
        b: usize,
        b_len: usize,
    },
}

impl Run {
    fn equal_len(self) -> usize {
        match self {
            Run::Equal { len, .. } => len,
            Run::Change { .. } => 0,
        }
    }
}

pub fn diff<'a>(old: &'a str, new: &'a str, expired: &mut dyn FnMut() -> bool) -> Diff<'a> {
    let a = Lines::new(old);
    let b = Lines::new(new);
    if old == new {
        return Diff {
            mode: Mode::Lines,
            identical: true,
            stats: Stats {
                unchanged: a.len(),
                ..Stats::default()
            },
            hunks: Vec::new(),
            truncated: false,
        };
    }
    let mut budget = Budget::new(MAX_STEPS, expired);
    let head = lines::common_prefix(&a, &b);
    let tail = lines::common_suffix(&a, &b, head);
    let bounded = old.len() <= MAX_INPUT_BYTES && new.len() <= MAX_INPUT_BYTES;
    if let Some((del, ins)) = bounded
        .then(|| middle(&a, &b, head, tail, &mut budget))
        .flatten()
    {
        let (del, ins) = compacted(&a, &b, del, ins);
        budget.restart(WORD_STEPS);
        let (diff, timed_out) = render(&a, &b, &del, &ins, Some(&mut budget));
        if !timed_out {
            return diff;
        }
    }
    let (del, ins) = coarse(&a, &b, head, tail);
    let (del, ins) = compacted(&a, &b, del, ins);
    render(&a, &b, &del, &ins, None).0
}

fn coarse(a: &Lines<'_>, b: &Lines<'_>, head: usize, tail: usize) -> (Vec<bool>, Vec<bool>) {
    let mut del = vec![false; a.len()];
    let mut ins = vec![false; b.len()];
    del[head..a.len() - tail].iter_mut().for_each(|f| *f = true);
    ins[head..b.len() - tail].iter_mut().for_each(|f| *f = true);
    (del, ins)
}

fn middle(
    a: &Lines<'_>,
    b: &Lines<'_>,
    head: usize,
    tail: usize,
    budget: &mut Budget<'_>,
) -> Option<(Vec<bool>, Vec<bool>)> {
    let a_range = head..a.len() - tail;
    let b_range = head..b.len() - tail;
    if a_range.len() > MAX_LINES || b_range.len() > MAX_LINES {
        return None;
    }
    let (left, right) = lines::intern(a, a_range.clone(), b, b_range.clone());
    let mut del = vec![false; a.len()];
    let mut ins = vec![false; b.len()];
    myers::diff(
        &left,
        &right,
        &mut del[a_range],
        &mut ins[b_range],
        MAX_DISTANCE / 2,
        budget,
    )
    .ok()?;
    Some((del, ins))
}

fn compacted(
    a: &Lines<'_>,
    b: &Lines<'_>,
    mut del: Vec<bool>,
    mut ins: Vec<bool>,
) -> (Vec<bool>, Vec<bool>) {
    let mut work = COMPACT_STEPS;
    compact::compact(a, &mut del, &ins, &mut work);
    compact::compact(b, &mut ins, &del, &mut work);
    (del, ins)
}

fn runs(del: &[bool], ins: &[bool]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < del.len() || j < ins.len() {
        let a_len = del[i..].iter().take_while(|f| **f).count();
        let b_len = ins[j..].iter().take_while(|f| **f).count();
        if a_len > 0 || b_len > 0 {
            out.push(Run::Change {
                a: i,
                a_len,
                b: j,
                b_len,
            });
            i += a_len;
            j += b_len;
            continue;
        }
        let len = del[i..]
            .iter()
            .zip(&ins[j..])
            .take_while(|(x, y)| !**x && !**y)
            .count();
        if len == 0 {
            out.push(Run::Change {
                a: i,
                a_len: del.len() - i,
                b: j,
                b_len: ins.len() - j,
            });
            break;
        }
        match out.last_mut() {
            Some(Run::Equal { len: previous, .. }) => *previous += len,
            _ => out.push(Run::Equal { a: i, b: j, len }),
        }
        i += len;
        j += len;
    }
    out
}

struct Output<'a> {
    hunks: Vec<Hunk<'a>>,
    emitted: usize,
    truncated: bool,
}

impl<'a> Output<'a> {
    fn push(&mut self, line: Line<'a>) -> bool {
        if self.emitted >= MAX_OUTPUT_LINES {
            self.truncated = true;
            return false;
        }
        let Some(hunk) = self.hunks.last_mut() else {
            return false;
        };
        match line.kind {
            Kind::Equal => {
                hunk.old_count += 1;
                hunk.new_count += 1;
            }
            Kind::Delete => hunk.old_count += 1,
            Kind::Insert => hunk.new_count += 1,
        }
        hunk.lines.push(line);
        self.emitted += 1;
        true
    }
}

fn cut(segments: Vec<Segment<'_>>) -> (Vec<Segment<'_>>, bool) {
    let mut out = Vec::with_capacity(segments.len().min(MAX_LINE_SEGMENTS));
    let mut chars = 0;
    let total = segments.len();
    for (index, segment) in segments.into_iter().enumerate() {
        if out.len() == MAX_LINE_SEGMENTS {
            return (out, true);
        }
        let room = MAX_LINE_CHARS - chars;
        if let Some((at, _)) = segment.text.char_indices().nth(room) {
            if at > 0 {
                out.push(Segment {
                    class: segment.class,
                    text: &segment.text[..at],
                });
            }
            return (out, true);
        }
        chars += segment.text.chars().count();
        out.push(segment);
        if chars == MAX_LINE_CHARS && index + 1 < total {
            return (out, true);
        }
    }
    (out, false)
}

fn line(
    kind: Kind,
    old: Option<usize>,
    new: Option<usize>,
    segments: Vec<Segment<'_>>,
) -> Line<'_> {
    let (segments, cut) = cut(segments);
    Line {
        kind,
        old: old.map(|i| i + 1),
        new: new.map(|j| j + 1),
        segments,
        cut,
    }
}

struct Renderer<'r, 'a, 'b> {
    a: &'r Lines<'a>,
    b: &'r Lines<'a>,
    words: Option<&'r mut Budget<'b>>,
    timed_out: bool,
    out: Output<'a>,
}

impl<'a> Renderer<'_, 'a, '_> {
    fn equal(&mut self, i: usize, j: usize) -> bool {
        let text = self.a.display(i);
        self.out.push(line(
            Kind::Equal,
            Some(i),
            Some(j),
            words::whole(text, Class::Text),
        ))
    }

    fn paired(&mut self, i: usize, j: usize) -> Option<Pair<'a>> {
        let old = self.a.display(i);
        let new = self.b.display(j);
        if old.chars().count() > MAX_PAIRED_CHARS || new.chars().count() > MAX_PAIRED_CHARS {
            return None;
        }
        let budget = self.words.as_deref_mut()?;
        let found = words::pair(old, new, budget);
        if found.is_err() {
            self.timed_out = budget.timed_out();
            self.words = None;
        }
        found.ok().flatten()
    }

    fn change(&mut self, a: usize, a_len: usize, b: usize, b_len: usize) -> bool {
        let pairs = if self.words.is_some()
            && (1..=MAX_PAIRED_RUN).contains(&a_len)
            && (1..=MAX_PAIRED_RUN).contains(&b_len)
        {
            a_len.min(b_len)
        } else {
            0
        };
        let mut old_segments: Vec<Vec<Segment<'a>>> = Vec::with_capacity(pairs);
        let mut new_segments: Vec<Vec<Segment<'a>>> = Vec::with_capacity(pairs);
        for k in 0..pairs {
            let (old, new) = self.paired(a + k, b + k).unwrap_or_else(|| {
                (
                    words::whole(self.a.display(a + k), Class::Deleted),
                    words::whole(self.b.display(b + k), Class::Added),
                )
            });
            if self.timed_out {
                return false;
            }
            old_segments.push(old);
            new_segments.push(new);
        }
        let mut pending_old = old_segments.into_iter();
        for i in a..a + a_len {
            let segments = pending_old
                .next()
                .unwrap_or_else(|| words::whole(self.a.display(i), Class::Deleted));
            if !self.out.push(line(Kind::Delete, Some(i), None, segments)) {
                return false;
            }
        }
        let mut pending_new = new_segments.into_iter();
        for j in b..b + b_len {
            let segments = pending_new
                .next()
                .unwrap_or_else(|| words::whole(self.b.display(j), Class::Added));
            if !self.out.push(line(Kind::Insert, None, Some(j), segments)) {
                return false;
            }
        }
        true
    }

    fn hunk(&mut self, runs: &[Run]) -> bool {
        let (a_pos, b_pos) = match runs.first() {
            Some(Run::Change { a, b, .. } | Run::Equal { a, b, .. }) => (*a, *b),
            None => return true,
        };
        self.out.hunks.push(Hunk {
            old_start: a_pos,
            old_count: 0,
            new_start: b_pos,
            new_count: 0,
            lines: Vec::new(),
        });
        let going = runs.iter().all(|run| match *run {
            Run::Equal { a, b, len } => (0..len).all(|k| self.equal(a + k, b + k)),
            Run::Change { a, a_len, b, b_len } => self.change(a, a_len, b, b_len),
        });
        if let Some(hunk) = self.out.hunks.last_mut() {
            if hunk.old_count > 0 {
                hunk.old_start += 1;
            }
            if hunk.new_count > 0 {
                hunk.new_start += 1;
            }
            if hunk.lines.is_empty() {
                self.out.hunks.pop();
            }
        }
        going
    }
}

fn hunk_runs(runs: &[Run], first: usize, last: usize) -> Vec<Run> {
    let mut out = Vec::with_capacity(last - first + 3);
    if let Some(Run::Equal { a, b, len }) = first.checked_sub(1).and_then(|i| runs.get(i)).copied()
    {
        let take = len.min(CONTEXT);
        out.push(Run::Equal {
            a: a + len - take,
            b: b + len - take,
            len: take,
        });
    }
    out.extend_from_slice(&runs[first..=last]);
    if let Some(Run::Equal { a, b, len }) = runs.get(last + 1).copied() {
        out.push(Run::Equal {
            a,
            b,
            len: len.min(CONTEXT),
        });
    }
    out.retain(|run| !matches!(run, Run::Equal { len: 0, .. }));
    out
}

fn render<'a>(
    a: &Lines<'a>,
    b: &Lines<'a>,
    del: &[bool],
    ins: &[bool],
    words: Option<&mut Budget<'_>>,
) -> (Diff<'a>, bool) {
    let mode = if words.is_some() {
        Mode::Lines
    } else {
        Mode::Coarse
    };
    let removed = del.iter().filter(|f| **f).count();
    let added = ins.iter().filter(|f| **f).count();
    let stats = Stats {
        added,
        removed,
        unchanged: a.len() - removed,
    };
    let runs = runs(del, ins);
    let mut renderer = Renderer {
        a,
        b,
        words,
        timed_out: false,
        out: Output {
            hunks: Vec::new(),
            emitted: 0,
            truncated: false,
        },
    };
    let mut index = 0;
    while index < runs.len() {
        if matches!(runs[index], Run::Equal { .. }) {
            index += 1;
            continue;
        }
        let first = index;
        let mut last = index;
        while last + 2 < runs.len()
            && runs[last + 1].equal_len() <= 2 * CONTEXT
            && matches!(runs[last + 2], Run::Change { .. })
        {
            last += 2;
        }
        if !renderer.hunk(&hunk_runs(&runs, first, last)) {
            break;
        }
        index = last + 1;
    }
    let diff = Diff {
        mode,
        identical: false,
        stats,
        hunks: renderer.out.hunks,
        truncated: renderer.out.truncated,
    };
    (diff, renderer.timed_out)
}

#[cfg(test)]
mod tests;
