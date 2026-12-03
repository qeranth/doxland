use crate::data::csv;
use crate::diff;
use crate::document::{
    Block, Code, Data, DataError, Diff, Document, Heading, Item, Levels, Line, List, Log,
    Paragraph, Pre, Quote, Rule, Shown, Table,
};
use crate::limits::{ANALYSIS_BYTES, ANALYSIS_LINES, BLOCKS_MAX, DOCUMENT_JSON_MAX};
use crate::logs;
use crate::markdown;
use crate::outline;
use crate::spans::{self, Budget, Builder, Family};
use crate::text::{RawLine, lines, to_u32};
use crate::types::{CodeSource, Degraded, Dir, Format, Join, Kind, Lang, Role, View};

#[derive(Debug)]
pub(crate) struct Input<'a> {
    pub(crate) content: &'a str,
    pub(crate) lines: Vec<RawLine<'a>>,
    pub(crate) total: usize,
    pub(crate) shown: usize,
    pub(crate) shown_bytes: usize,
    pub(crate) window: usize,
}

impl<'a> Input<'a> {
    pub(crate) fn new(content: &'a str, max_lines: usize, max_bytes: usize) -> Input<'a> {
        let mut collected = Vec::new();
        let (mut shown, mut shown_bytes, mut window) = (0usize, 0usize, 0usize);
        let mut showing = true;
        for (at, line) in lines(content).enumerate() {
            if showing && at < max_lines && line.end <= max_bytes {
                shown = at + 1;
                shown_bytes = line.end;
            } else {
                showing = false;
            }
            let in_window = at < ANALYSIS_LINES && line.start < ANALYSIS_BYTES;
            if in_window {
                window = at + 1;
            }
            if !showing && !in_window {
                break;
            }
            collected.push(line);
        }
        Input {
            content,
            total: crate::text::line_count(content),
            lines: collected,
            shown,
            shown_bytes,
            window,
        }
    }

    pub(crate) fn text(&self, at: usize) -> &'a str {
        self.lines.get(at).map_or("", |line| line.text)
    }

    pub(crate) fn blank(&self, at: usize) -> bool {
        self.text(at).trim().is_empty()
    }

    pub(crate) fn slice(&self, from: usize, to: usize) -> &'a str {
        let (Some(first), Some(last)) = (self.lines.get(from), self.lines.get(to)) else {
            return "";
        };
        let end = first.start.max(last.start + last.text.len());
        self.content.get(first.start..end).unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemPlan {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) depth: u8,
    pub(crate) task: Option<bool>,
    pub(crate) dir: Dir,
    pub(crate) indent: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Paragraph {
        dir: Dir,
        lang: Option<Lang>,
        reflow: bool,
    },
    Pre {
        role: Role,
        dir: Dir,
    },
    Code {
        lang: &'static str,
        confidence: u8,
        source: CodeSource,
        fence: Option<String>,
    },
    Data {
        format: Format,
        error: Option<DataError>,
        whole: bool,
    },
    Log,
    Diff,
    Heading {
        level: u8,
        dir: Dir,
        lang: Option<Lang>,
    },
    List {
        ordered: bool,
        start: Option<u32>,
        items: Vec<ItemPlan>,
    },
    Quote {
        depth: u8,
        dir: Dir,
        lang: Option<Lang>,
    },
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) body: Body,
}

impl Planned {
    fn extendable(&self) -> bool {
        match &self.body {
            Body::Code { .. } | Body::Log | Body::Diff | Body::Pre { .. } => true,
            Body::Data { format, .. } => !format.tabular(),
            _ => false,
        }
    }
}

pub(crate) fn paragraphs(
    input: &Input<'_>,
    from: usize,
    to: usize,
    dir: Dir,
    plan: &mut Vec<Planned>,
) {
    let mut at = from;
    while at < to {
        if input.blank(at) {
            at += 1;
            continue;
        }
        let start = at;
        while at < to && !input.blank(at) {
            at += 1;
        }
        let texts = (start..at).map(|line| input.text(line));
        let dir = crate::script::first_strong(texts).unwrap_or(dir);
        plan.push(Planned {
            from: start,
            to: at - 1,
            body: Body::Paragraph {
                dir,
                lang: None,
                reflow: false,
            },
        });
    }
}

pub(crate) fn continue_plan(plan: &mut Vec<Planned>, input: &Input<'_>, from: usize, dir: Dir) {
    let end = input.shown.max(from);
    if from >= end {
        return;
    }
    if let Some(last) = plan.last_mut()
        && last.extendable()
        && last.to + 1 >= from.saturating_sub(2)
    {
        let mut to = end - 1;
        while to > last.to && input.blank(to) {
            to -= 1;
        }
        last.to = last.to.max(to);
        return;
    }
    paragraphs(input, from, end, dir, plan);
}

pub(crate) struct Frame<'f, 'a> {
    pub(crate) input: &'f Input<'a>,
    pub(crate) plan: &'f [Planned],
    pub(crate) kind: Kind,
    pub(crate) dir: Dir,
}

fn number(at: usize) -> u32 {
    to_u32(at + 1)
}

struct Assembler<'f, 'a> {
    frame: &'f Frame<'f, 'a>,
    shown: usize,
    budget: Budget,
}

fn joins(texts: &[&str]) -> Vec<Join> {
    texts
        .windows(2)
        .map(|pair| {
            let last = pair[0].trim_end().chars().next_back();
            let before = pair[0].trim_end().chars().rev().nth(1);
            let first = pair[1].trim_start().chars().next();
            let hyphenated = last == Some('-')
                && before.is_some_and(char::is_alphabetic)
                && first.is_some_and(char::is_lowercase);
            let cjk = |c: Option<char>| {
                c.is_some_and(|c| {
                    use unicode_script::UnicodeScript;
                    crate::text::is_cjk(c.script())
                })
            };
            if hyphenated || (cjk(last) && cjk(first)) {
                Join::Glue
            } else {
                Join::Space
            }
        })
        .collect()
}

impl Assembler<'_, '_> {
    fn reserve(&mut self, at: usize) {
        self.budget.reserve(self.shown.saturating_sub(at + 1));
    }

    fn prose_line(&mut self, at: usize, markdown: bool) -> Line {
        self.reserve(at);
        let text = self.frame.input.text(at);
        let mut builder = Builder::new(&mut self.budget, text, Family::Prose);
        if markdown {
            markdown::inline(&mut builder, text, 0, text.len());
        } else {
            builder.prose_with_links(0, text.len(), false);
        }
        builder.finish()
    }

    fn markdown_part(&mut self, at: usize, from: usize, end: usize) -> Line {
        self.reserve(at);
        let text = self.frame.input.text(at);
        let end = end.min(text.len());
        let from = from.min(end);
        let mut builder = Builder::new(&mut self.budget, text, Family::Prose);
        markdown::inline(&mut builder, text, from, end);
        builder.finish()
    }

    fn family_line(&mut self, at: usize, family: Family) -> Line {
        self.reserve(at);
        spans::line(&mut self.budget, self.frame.input.text(at), family)
    }

    fn markdown(&self) -> bool {
        self.frame.kind == Kind::Markdown
    }

    fn paragraph(
        &mut self,
        from: usize,
        to: usize,
        dir: Dir,
        lang: Option<Lang>,
        reflow: bool,
    ) -> Block {
        let markdown = self.markdown();
        let lines: Vec<Line> = (from..=to)
            .map(|at| self.prose_line(at, markdown))
            .collect();
        let joins = if reflow {
            let texts: Vec<&str> = (from..=to).map(|at| self.frame.input.text(at)).collect();
            joins(&texts)
        } else {
            Vec::new()
        };
        Block::Paragraph(Paragraph {
            from: number(from),
            to: number(to),
            dir,
            lang,
            reflow,
            joins,
            lines,
        })
    }

    fn code(
        &mut self,
        from: usize,
        to: usize,
        lang: &'static str,
        confidence: u8,
        source: CodeSource,
        fence: Option<String>,
    ) -> Block {
        let lines: Vec<Line> = (from..=to)
            .map(|at| self.family_line(at, Family::Code))
            .collect();
        let outline = outline::extract(
            lang,
            (from..=to).map(|at| (number(at), self.frame.input.text(at))),
        );
        Block::Code(Code {
            from: number(from),
            to: number(to),
            lang,
            confidence,
            source,
            fence,
            highlighted: false,
            outline,
            lines,
        })
    }

    fn data(
        &mut self,
        from: usize,
        to: usize,
        format: Format,
        error: Option<DataError>,
        whole: bool,
    ) -> Block {
        let (lines, table) = if format.tabular() {
            let text = if whole {
                let end = self
                    .frame
                    .input
                    .shown_bytes
                    .min(self.frame.input.content.len());
                let start = self.frame.input.lines.first().map_or(0, |l| l.start);
                self.frame.input.content.get(start..end).unwrap_or("")
            } else {
                self.frame.input.slice(from, to)
            };
            let delimiter = if format == Format::Tsv {
                crate::types::Delimiter::Tab
            } else {
                csv::sniff(text).unwrap_or(crate::types::Delimiter::Comma)
            };
            let parsed = csv::parse(text, delimiter);
            let table = Table {
                delimiter,
                header: parsed.header,
                columns: to_u32(parsed.columns.max(1)),
                rows: to_u32(parsed.rows()),
                truncated: parsed.truncated(),
                head: parsed.head,
                body: parsed.body,
            };
            (Vec::new(), Some(table))
        } else {
            let lines = (from..=to)
                .map(|at| self.family_line(at, Family::Code))
                .collect();
            (lines, None)
        };
        Block::Data(Data {
            from: number(from),
            to: number(to),
            format,
            valid: error.is_none(),
            error,
            highlighted: false,
            lines,
            table,
        })
    }

    fn log(&mut self, from: usize, to: usize) -> Block {
        let mut levels = Levels::default();
        let mut lines = Vec::with_capacity(to + 1 - from);
        for at in from..=to {
            self.reserve(at);
            let text = self.frame.input.text(at);
            let parsed = logs::parse(text);
            let mut builder = Builder::new(&mut self.budget, text, Family::Log);
            let mut cursor = 0;
            if let Some((start, end)) = parsed.ts {
                builder.text(0, start);
                builder.ts(start, end);
                cursor = end;
            }
            if let Some((start, end, level)) = parsed.level {
                levels.count(level);
                builder.text(cursor, start);
                builder.level(start, end, level);
                cursor = end;
            }
            builder.text(cursor, text.len());
            lines.push(builder.finish());
        }
        Block::Log(Log {
            from: number(from),
            to: number(to),
            levels,
            lines,
        })
    }

    fn diff(&mut self, from: usize, to: usize) -> Block {
        let scan = diff::scan((from..=to).map(|at| self.frame.input.text(at)));
        let lines = (from..=to)
            .map(|at| self.family_line(at, Family::Diff))
            .collect();
        Block::Diff(Diff {
            from: number(from),
            to: number(to),
            files: scan.files,
            hunks: scan.hunks,
            added: scan.added,
            removed: scan.removed,
            valid: scan.valid,
            ops: scan.ops,
            lines,
        })
    }

    fn list(
        &mut self,
        from: usize,
        to: usize,
        ordered: bool,
        start: Option<u32>,
        items: &[ItemPlan],
    ) -> Block {
        let mut out = Vec::new();
        let shown = self.shown;
        for item in items.iter().filter(|item| item.from < shown) {
            let last = item.to.min(self.shown - 1);
            let mut lines = Vec::new();
            for at in item.from..=last {
                let text = self.frame.input.text(at);
                let begin = if at == item.from {
                    markdown::item_content(text).unwrap_or(0)
                } else {
                    text.len() - text.trim_start().len()
                };
                lines.push(self.markdown_part(at, begin, text.len()));
            }
            out.push(Item {
                from: number(item.from),
                to: number(last),
                depth: item.depth,
                task: item.task,
                dir: item.dir,
                lines,
            });
        }
        Block::List(List {
            from: number(from),
            to: number(to),
            ordered,
            start,
            items: out,
        })
    }

    fn block(&mut self, planned: &Planned, to: usize) -> Block {
        let from = planned.from;
        match &planned.body {
            Body::Paragraph { dir, lang, reflow } => {
                let reflow = *reflow && to == planned.to && to > from + 1;
                self.paragraph(from, to, *dir, *lang, reflow)
            }
            Body::Pre { role, dir } => {
                let lines = (from..=to)
                    .map(|at| self.family_line(at, Family::Pre))
                    .collect();
                Block::Pre(Pre {
                    from: number(from),
                    to: number(to),
                    role: *role,
                    dir: *dir,
                    lines,
                })
            }
            Body::Code {
                lang,
                confidence,
                source,
                fence,
            } => self.code(from, to, lang, *confidence, *source, fence.clone()),
            Body::Data {
                format,
                error,
                whole,
            } => self.data(from, to, *format, *error, *whole),
            Body::Log => self.log(from, to),
            Body::Diff => self.diff(from, to),
            Body::Heading { level, dir, lang } => {
                let text = self.frame.input.text(from);
                let (begin, end) = markdown::heading_range(text);
                let spans = self.markdown_part(from, begin, end);
                Block::Heading(Heading {
                    from: number(from),
                    to: number(to),
                    level: *level,
                    dir: *dir,
                    lang: *lang,
                    spans,
                })
            }
            Body::List {
                ordered,
                start,
                items,
            } => self.list(from, to, *ordered, *start, items),
            Body::Quote { depth, dir, lang } => {
                let lines = (from..=to)
                    .map(|at| {
                        let text = self.frame.input.text(at);
                        let begin = markdown::quote_content(text);
                        self.markdown_part(at, begin, text.len())
                    })
                    .collect();
                Block::Quote(Quote {
                    from: number(from),
                    to: number(to),
                    depth: *depth,
                    dir: *dir,
                    lang: *lang,
                    lines,
                })
            }
            Body::Rule => Block::Rule(Rule {
                from: number(from),
                to: number(to),
            }),
        }
    }

    fn overflow(&mut self, from: usize, to: usize) -> Block {
        let lines = (from..=to)
            .map(|at| {
                if self.frame.input.text(at).is_empty() {
                    Vec::new()
                } else {
                    self.prose_line(at, false)
                }
            })
            .collect();
        Block::Paragraph(Paragraph {
            from: number(from),
            to: number(to),
            dir: self.frame.dir,
            lang: None,
            reflow: false,
            joins: Vec::new(),
            lines,
        })
    }

    fn run(&mut self) -> Vec<Block> {
        let plan: Vec<&Planned> = self
            .frame
            .plan
            .iter()
            .filter(|p| p.from < self.shown)
            .collect();
        let mut blocks = Vec::with_capacity(plan.len().min(BLOCKS_MAX));
        for (at, planned) in plan.iter().enumerate() {
            let to = planned.to.min(self.shown - 1);
            if blocks.len() + 1 == BLOCKS_MAX && at + 1 < plan.len() {
                let last = plan.last().map_or(to, |p| p.to.min(self.shown - 1));
                blocks.push(self.overflow(planned.from, last));
                break;
            }
            blocks.push(self.block(planned, to));
        }
        blocks
    }
}

pub(crate) struct Outcome {
    pub(crate) blocks: Vec<Block>,
    pub(crate) shown: usize,
    pub(crate) shown_bytes: usize,
    pub(crate) spans_degraded: bool,
}

fn build(frame: &Frame<'_, '_>, shown: usize) -> Outcome {
    let mut assembler = Assembler {
        frame,
        shown,
        budget: Budget::default(),
    };
    let blocks = if shown == 0 {
        Vec::new()
    } else {
        assembler.run()
    };
    let shown_bytes = if shown == frame.input.shown {
        frame.input.shown_bytes
    } else {
        frame
            .input
            .lines
            .get(shown.wrapping_sub(1))
            .map_or(0, |line| line.end)
    };
    Outcome {
        blocks,
        shown,
        shown_bytes,
        spans_degraded: assembler.budget.degraded,
    }
}

pub(crate) struct Head {
    pub(crate) view: View,
    pub(crate) kind: Kind,
    pub(crate) confidence: u8,
    pub(crate) lang: Lang,
    pub(crate) lang_confidence: u8,
    pub(crate) script: crate::types::Script,
    pub(crate) dir: Dir,
    pub(crate) code_lang: &'static str,
    pub(crate) stats: crate::document::Stats,
    pub(crate) observations: crate::document::Observations,
    pub(crate) degraded: Option<Degraded>,
}

fn document(head: &Head, outcome: Outcome, total: usize) -> Document {
    let degraded = head
        .degraded
        .or_else(|| outcome.spans_degraded.then_some(Degraded::Spans));
    Document {
        v: crate::SCHEMA,
        engine: crate::ENGINE,
        view: head.view,
        kind: head.kind,
        confidence: head.confidence,
        lang: head.lang,
        lang_confidence: head.lang_confidence,
        script: head.script,
        dir: head.dir,
        code_lang: head.code_lang,
        stats: head.stats,
        observations: head.observations,
        blocks: outcome.blocks,
        shown: Shown {
            lines: to_u32(outcome.shown),
            bytes: to_u32(outcome.shown_bytes),
        },
        truncated: outcome.shown < total,
        degraded,
    }
}

pub(crate) fn finish(head: &Head, frame: &Frame<'_, '_>) -> Document {
    let total = frame.input.total;
    let full = document(head, build(frame, frame.input.shown), total);
    if data_json_fits(&full) {
        return full;
    }
    let (mut low, mut high) = (0usize, frame.input.shown);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if data_json_fits(&document(head, build(frame, middle), total)) {
            low = middle;
        } else {
            high = middle;
        }
    }
    document(head, build(frame, low), total)
}

fn data_json_fits(document: &Document) -> bool {
    crate::document::encoded_len(document) <= DOCUMENT_JSON_MAX
}
