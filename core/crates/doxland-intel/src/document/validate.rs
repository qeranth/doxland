use super::json::DecodeError;
use super::{Block, Code, Data, Diff, Document, Line, Span, Table};
use crate::limits::{
    BLOCKS_MAX, LINE_LINKS_MAX, LINE_SPANS_MAX, LINKS_MAX, LIST_ITEMS_MAX, OUTLINE_MAX,
    PREVIEW_CELL_CHARS_MAX, PREVIEW_COLUMNS_MAX, PREVIEW_ROWS_MAX, SHOWN_BYTES_MAX,
    SHOWN_LINES_MAX, SPANS_MAX, URL_BYTES_MAX,
};
use crate::links::href_ok;
use crate::text::{ProseState, is_marker, prose_exception, reading_seconds};
use crate::types::{Class, CodeSource, Dir, Kind, Lang, Op, Role, View};
use crate::{ENGINE_MIN, SCHEMA};

const FENCE_CHARS_MAX: usize = 32;
const OUTLINE_NAME_MAX: usize = 64;
const COLUMNS_MAX: u32 = 1_000;

type Checked = Result<(), DecodeError>;

fn fail(field: &'static str) -> Checked {
    Err(DecodeError { field })
}

fn ensure(ok: bool, field: &'static str) -> Checked {
    if ok { Ok(()) } else { fail(field) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Prose,
    Pre,
    Code,
    Log,
    Diff,
}

struct Counter {
    markdown: bool,
    spans: usize,
    links: usize,
}

fn clean_text(text: &str, family: Family) -> bool {
    !text.is_empty()
        && !text.contains('\n')
        && text
            .chars()
            .all(|c| !is_marker(c) || family == Family::Prose && prose_exception(c))
}

fn span_chars(span: &Span) -> (Vec<char>, bool) {
    match span {
        Span::Text(text)
        | Span::Em(text)
        | Span::Strong(text)
        | Span::StrongEm(text)
        | Span::Code(text) => (text.chars().collect(), true),
        Span::Marker(c) => (vec![*c], false),
        Span::Link(found) => (found.source.chars().collect(), false),
        Span::Seg(_, text) | Span::Ts(text) | Span::Lv(text, _) => (text.chars().collect(), false),
    }
}

fn joiners_in_context(line: &Line) -> bool {
    let spans: Vec<(Vec<char>, bool)> = line.iter().map(span_chars).collect();
    let chars: Vec<(char, bool)> = spans
        .iter()
        .flat_map(|(chars, text)| chars.iter().map(move |c| (*c, *text)))
        .collect();
    let mut state = ProseState::default();
    for (at, &(c, text)) in chars.iter().enumerate() {
        let next = chars.get(at + 1).map(|(n, _)| *n);
        if text
            && prose_exception(c)
            && (!state.after_visible() || (next.is_none() && matches!(c, '\u{200c}' | '\u{200d}')))
        {
            return false;
        }
        state.is_marker(c, next);
    }
    true
}

fn plain_string(text: &str) -> bool {
    !text.is_empty() && !text.contains(['\n', '\r']) && !text.chars().any(is_marker)
}

impl Counter {
    fn line(&mut self, line: &Line, family: Family, highlighted: bool) -> Checked {
        ensure(line.len() <= LINE_SPANS_MAX, "spans")?;
        self.spans = self.spans.saturating_add(line.len());
        ensure(self.spans <= SPANS_MAX, "spans")?;
        let mut line_links = 0usize;
        let mut previous: Option<&Span> = None;
        for span in line {
            if let Some(before) = previous {
                ensure(!mergeable(before, span), "spans")?;
            }
            previous = Some(span);
            match span {
                Span::Marker(c) => ensure(is_marker(*c), "spans")?,
                Span::Text(text) => {
                    ensure(family != Family::Code, "spans")?;
                    ensure(clean_text(text, family), "spans")?;
                }
                Span::Em(text) | Span::Strong(text) | Span::StrongEm(text) | Span::Code(text) => {
                    ensure(family == Family::Prose && self.markdown, "spans")?;
                    ensure(clean_text(text, family), "spans")?;
                }
                Span::Seg(class, text) => {
                    ensure(family == Family::Code, "spans")?;
                    ensure(highlighted || *class == Class::Tx, "highlighted")?;
                    ensure(clean_text(text, family), "spans")?;
                }
                Span::Ts(text) | Span::Lv(text, _) => {
                    ensure(family == Family::Log, "spans")?;
                    ensure(clean_text(text, family), "spans")?;
                }
                Span::Link(found) => {
                    ensure(matches!(family, Family::Prose | Family::Pre), "links")?;
                    line_links += 1;
                    ensure(
                        plain_string(&found.source)
                            && plain_string(&found.display)
                            && found.source.len() <= 4 * URL_BYTES_MAX
                            && found.display.len() <= 4 * URL_BYTES_MAX
                            && href_ok(&found.href),
                        "links",
                    )?;
                }
            }
        }
        ensure(family != Family::Prose || joiners_in_context(line), "spans")?;
        ensure(line_links <= LINE_LINKS_MAX, "links")?;
        self.links = self.links.saturating_add(line_links);
        ensure(self.links <= LINKS_MAX, "links")
    }

    fn lines(
        &mut self,
        lines: &[Line],
        from: u32,
        to: u32,
        family: Family,
        highlighted: bool,
    ) -> Checked {
        ensure(span_len(from, to) == lines.len(), "lines")?;
        lines
            .iter()
            .try_for_each(|line| self.line(line, family, highlighted))
    }
}

fn mergeable(a: &Span, b: &Span) -> bool {
    match (a, b) {
        (Span::Text(_), Span::Text(_)) | (Span::Ts(_), Span::Ts(_)) => true,
        (Span::Seg(x, _), Span::Seg(y, _)) => x == y,
        _ => false,
    }
}

fn span_len(from: u32, to: u32) -> usize {
    usize::try_from(to.saturating_sub(from)).map_or(usize::MAX, |n| n.saturating_add(1))
}

fn top_level(document: &Document) -> Checked {
    ensure(document.v == SCHEMA, "v")?;
    ensure(document.engine >= ENGINE_MIN, "engine")?;
    ensure(document.confidence <= 100, "confidence")?;
    ensure(document.lang_confidence <= 100, "lang_confidence")?;
    ensure(
        document.lang == Lang::Und || document.lang_confidence >= 50,
        "lang",
    )?;
    let stats = &document.stats;
    ensure(
        stats.chars <= stats.bytes
            && stats.cjk_chars <= stats.words
            && stats.words <= stats.chars
            && stats.lines >= 1
            && stats.lines <= stats.bytes.saturating_add(1)
            && stats.reading_seconds == reading_seconds(stats.words, stats.cjk_chars),
        "stats",
    )?;
    let o = &document.observations;
    let line_ok = |count: u32, line: Option<u32>| match line {
        None => count == 0,
        Some(n) => count > 0 && (1..=stats.lines).contains(&n) && count <= stats.chars,
    };
    ensure(
        line_ok(o.invisible, o.invisible_line)
            && line_ok(o.bidi, o.bidi_line)
            && line_ok(o.controls, o.controls_line)
            && o.tabs <= stats.lines
            && o.trailing_spaces <= stats.lines,
        "observations",
    )?;
    let shown = &document.shown;
    ensure(
        shown.lines <= stats.lines
            && shown.bytes <= stats.bytes
            && usize::try_from(shown.lines)
                .is_ok_and(|n| n <= usize::try_from(SHOWN_LINES_MAX).unwrap_or(0))
            && shown.bytes <= SHOWN_BYTES_MAX,
        "shown",
    )?;
    ensure(
        document.truncated == (shown.lines < stats.lines)
            && (document.truncated || shown.bytes == stats.bytes),
        "truncated",
    )
}

fn view_shape(document: &Document) -> Checked {
    match document.view {
        View::Code => {
            if document.shown.lines == 0 {
                return ensure(document.blocks.is_empty(), "blocks");
            }
            let [Block::Code(code)] = document.blocks.as_slice() else {
                return fail("blocks");
            };
            ensure(
                code.from == 1
                    && code.to == document.shown.lines
                    && code.source == CodeSource::Whole
                    && code.fence.is_none(),
                "blocks",
            )
        }
        View::Text => ensure(
            document
                .blocks
                .iter()
                .all(|block| matches!(block, Block::Paragraph(_) | Block::Pre(_))),
            "blocks",
        ),
        View::Auto => ensure(
            document.blocks.iter().all(|block| match block {
                Block::Heading(_) | Block::List(_) | Block::Quote(_) | Block::Rule(_) => {
                    document.kind == Kind::Markdown
                }
                Block::Code(code) => code.source != CodeSource::Whole,
                _ => true,
            }),
            "blocks",
        ),
    }
}

fn code(block: &Code, counter: &mut Counter) -> Checked {
    ensure(block.confidence <= 100, "confidence")?;
    if let Some(fence) = &block.fence {
        ensure(
            plain_string(fence)
                && fence.chars().count() <= FENCE_CHARS_MAX
                && !fence.chars().any(char::is_control),
            "fence",
        )?;
    }
    ensure(block.outline.len() <= OUTLINE_MAX, "outline")?;
    let mut last = block.from;
    for entry in &block.outline {
        ensure(
            entry.line >= last
                && entry.line <= block.to
                && plain_string(&entry.name)
                && entry.name.chars().count() <= OUTLINE_NAME_MAX
                && !entry.name.chars().any(char::is_control),
            "outline",
        )?;
        last = entry.line;
    }
    ensure(!block.highlighted || block.lang != "text", "highlighted")?;
    counter.lines(
        &block.lines,
        block.from,
        block.to,
        Family::Code,
        block.highlighted,
    )
}

fn table(table: &Table) -> Checked {
    let shown_columns = usize::try_from(table.columns)
        .unwrap_or(usize::MAX)
        .min(PREVIEW_COLUMNS_MAX);
    let cell_ok = |cell: &String| {
        cell.chars().count() <= PREVIEW_CELL_CHARS_MAX && !cell.contains(['\n', '\r'])
    };
    ensure(
        (1..=COLUMNS_MAX).contains(&table.columns)
            && table.head.is_some() == table.header
            && table
                .head
                .as_ref()
                .is_none_or(|head| head.len() == shown_columns && head.iter().all(cell_ok))
            && table.body.len() <= PREVIEW_ROWS_MAX
            && usize::try_from(table.rows).is_ok_and(|rows| table.body.len() <= rows)
            && table
                .body
                .iter()
                .all(|row| row.len() <= shown_columns && row.iter().all(cell_ok))
            && table.truncated
                == (usize::try_from(table.rows).map_or(true, |rows| rows > table.body.len())
                    || usize::try_from(table.columns).map_or(true, |c| c > PREVIEW_COLUMNS_MAX)),
        "table",
    )
}

fn data(block: &Data, document: &Document, counter: &mut Counter) -> Checked {
    ensure(block.valid == block.error.is_none(), "valid")?;
    if let Some(error) = &block.error {
        ensure(
            block.format.errors().contains(&error.code)
                && (1..=document.stats.lines).contains(&error.line)
                && error.column >= 1,
            "error",
        )?;
    }
    if block.format.tabular() {
        ensure(block.lines.is_empty() && !block.highlighted, "lines")?;
        let Some(preview) = &block.table else {
            return fail("table");
        };
        table(preview)
    } else {
        ensure(block.table.is_none(), "table")?;
        counter.lines(
            &block.lines,
            block.from,
            block.to,
            Family::Code,
            block.highlighted,
        )
    }
}

fn diff(block: &Diff, counter: &mut Counter) -> Checked {
    ensure(block.ops.len() == span_len(block.from, block.to), "ops")?;
    let count = |op: Op| block.ops.iter().filter(|o| **o == op).count();
    ensure(
        usize::try_from(block.added).is_ok_and(|n| n == count(Op::Add))
            && usize::try_from(block.removed).is_ok_and(|n| n == count(Op::Del))
            && usize::try_from(block.hunks).is_ok_and(|n| n == count(Op::Hunk))
            && usize::try_from(block.files).is_ok_and(|n| n <= block.ops.len()),
        "diff",
    )?;
    counter.lines(&block.lines, block.from, block.to, Family::Diff, false)
}

fn block(block: &Block, last: bool, document: &Document, counter: &mut Counter) -> Checked {
    match block {
        Block::Paragraph(p) => {
            let expected = if p.reflow {
                p.lines.len().saturating_sub(1)
            } else {
                0
            };
            ensure(
                p.joins.len() == expected && (!p.reflow || p.lines.len() >= 2),
                "joins",
            )?;
            ensure(last || p.lines.iter().all(|line| !line.is_empty()), "lines")?;
            counter.lines(&p.lines, p.from, p.to, Family::Prose, false)
        }
        Block::Pre(p) => {
            ensure(p.role == Role::Indent || p.dir == Dir::Ltr, "dir")?;
            counter.lines(&p.lines, p.from, p.to, Family::Pre, false)
        }
        Block::Code(c) => code(c, counter),
        Block::Data(d) => data(d, document, counter),
        Block::Log(l) => {
            ensure(l.levels.total() <= l.lines.len() as u64, "levels")?;
            counter.lines(&l.lines, l.from, l.to, Family::Log, false)
        }
        Block::Diff(d) => diff(d, counter),
        Block::Heading(h) => {
            ensure(
                (1..=6).contains(&h.level) && h.to <= h.from.saturating_add(1),
                "level",
            )?;
            counter.line(&h.spans, Family::Prose, false)
        }
        Block::List(block) => {
            ensure(
                !block.items.is_empty()
                    && block.items.len() <= LIST_ITEMS_MAX
                    && (block.ordered || block.start.is_none()),
                "items",
            )?;
            let mut next = block.from;
            for item in &block.items {
                ensure(
                    item.from >= next
                        && item.from <= item.to
                        && item.to <= block.to
                        && item.depth <= 3,
                    "items",
                )?;
                next = item.to.saturating_add(1);
                counter.lines(&item.lines, item.from, item.to, Family::Prose, false)?;
            }
            Ok(())
        }
        Block::Quote(q) => {
            ensure((1..=3).contains(&q.depth), "depth")?;
            counter.lines(&q.lines, q.from, q.to, Family::Prose, false)
        }
        Block::Rule(r) => ensure(r.from == r.to, "rule"),
    }
}

pub(crate) fn document(document: &Document) -> Checked {
    top_level(document)?;
    ensure(document.blocks.len() <= BLOCKS_MAX, "blocks")?;
    let mut next = 1u32;
    for b in &document.blocks {
        ensure(
            b.from() >= next && b.from() <= b.to() && b.to() <= document.shown.lines,
            "blocks",
        )?;
        next = b.to().saturating_add(1);
    }
    view_shape(document)?;
    let mut counter = Counter {
        markdown: document.kind == Kind::Markdown,
        spans: 0,
        links: 0,
    };
    let count = document.blocks.len();
    for (at, b) in document.blocks.iter().enumerate() {
        block(b, at + 1 == count, document, &mut counter)?;
    }
    Ok(())
}
