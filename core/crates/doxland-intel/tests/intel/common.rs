use doxland_intel::limits::{
    BLOCKS_MAX, CONTENT_BYTES_MAX, DOCUMENT_JSON_MAX, LINE_LINKS_MAX, LINE_SPANS_MAX, LINKS_MAX,
    LIST_ITEMS_MAX, OUTLINE_MAX, PREVIEW_CELL_CHARS_MAX, PREVIEW_COLUMNS_MAX, PREVIEW_ROWS_MAX,
    SHOWN_BYTES_MAX, SHOWN_LINES_MAX, SPANS_MAX,
};
use doxland_intel::{Block, Degraded, Document, Format, Kind, Line, Request, Span, View, analyze};

pub const VIEWS: [View; 3] = [View::Auto, View::Text, View::Code];

pub fn request<'a>(content: &'a str, title: &'a str, view: View) -> Request<'a> {
    Request {
        content,
        title,
        view,
        syntax: None,
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    }
}

pub fn run(content: &str, title: &str, view: View) -> Document {
    analyze(&request(content, title, view), &mut || false)
}

pub fn marker(c: char) -> bool {
    matches!(
        c,
        '\u{1}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{d}'
            | '\u{e}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{ad}'
            | '\u{34f}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200d}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{2060}'..='\u{2064}'
            | '\u{206a}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

fn visible(c: char) -> bool {
    !c.is_whitespace() && !marker(c)
}

pub fn expected_markers(line: &[char], prose: bool) -> Vec<bool> {
    let mut out = Vec::with_capacity(line.len());
    let mut last_visible = false;
    for (at, &c) in line.iter().enumerate() {
        let marked = if prose {
            match c {
                '\u{200c}' | '\u{200d}' => {
                    !(last_visible && line.get(at + 1).is_some_and(|n| visible(*n)))
                }
                '\u{fe0e}' | '\u{fe0f}' => !last_visible,
                _ => marker(c),
            }
        } else {
            marker(c)
        };
        if marked {
            last_visible = false;
        } else if !matches!(c, '\u{fe0e}' | '\u{fe0f}') {
            last_visible = visible(c);
        }
        out.push(marked);
    }
    out
}

pub fn content_lines(content: &str) -> Vec<&str> {
    let mut end = content.len().min(CONTENT_BYTES_MAX);
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    let content = &content[..end];
    let body = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines: Vec<&str> = body.split('\n').collect();
    if body.ends_with('\n') {
        lines.pop();
    }
    let last = lines.len().saturating_sub(1);
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            if at < last || body.ends_with('\n') {
                line.strip_suffix('\r').unwrap_or(line)
            } else {
                line
            }
        })
        .collect()
}

pub fn href_ok(href: &str) -> bool {
    let rest = href
        .strip_prefix("https://")
        .or_else(|| href.strip_prefix("http://"));
    let Some(rest) = rest else {
        return false;
    };
    let host_end = rest.find([':', '/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    let mut tail = &rest[host_end..];
    if let Some(after) = tail.strip_prefix(':') {
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=5).contains(&digits) {
            return false;
        }
        tail = &after[digits..];
    }
    tail.is_empty()
        || (tail.starts_with(['/', '?', '#'])
            && tail
                .bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && !b"\"'<>\\`".contains(&b)))
}

fn span_text(span: &Span) -> String {
    match span {
        Span::Text(text)
        | Span::Em(text)
        | Span::Strong(text)
        | Span::StrongEm(text)
        | Span::Code(text)
        | Span::Seg(_, text)
        | Span::Ts(text)
        | Span::Lv(text, _) => text.clone(),
        Span::Marker(c) => c.to_string(),
        Span::Link(link) => link.source.clone(),
    }
}

pub fn reconstruct(line: &Line) -> String {
    line.iter().map(span_text).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Prose,
    Pre,
    Code,
    Log,
    Diff,
}

pub struct Totals {
    pub spans: usize,
    pub links: usize,
}

fn check_line(
    line: &Line,
    family: Family,
    markdown: bool,
    totals: &mut Totals,
) -> Result<(), String> {
    if line.len() > LINE_SPANS_MAX {
        return Err(format!("line holds {} spans", line.len()));
    }
    totals.spans += line.len();
    let mut links = 0;
    let chars: Vec<char> = reconstruct(line).chars().collect();
    let expected = expected_markers(&chars, family == Family::Prose);
    let mut at = 0;
    for span in line {
        match span {
            Span::Marker(c) => {
                if !expected.get(at).copied().unwrap_or(false) || !marker(*c) {
                    return Err(format!("marker {c:?} where text is expected"));
                }
                at += 1;
            }
            Span::Link(found) => {
                if !matches!(family, Family::Prose | Family::Pre) {
                    return Err("link outside prose".to_owned());
                }
                links += 1;
                if !href_ok(&found.href) || found.href.len() > doxland_intel::limits::URL_BYTES_MAX
                {
                    return Err(format!("unsafe href {:?}", found.href));
                }
                if found.display.is_empty() || found.display.chars().any(marker) {
                    return Err(format!("bad display {:?}", found.display));
                }
                at += found.source.chars().count();
            }
            other => {
                let text = span_text(other);
                if text.is_empty() || text.contains('\n') {
                    return Err(format!("empty or multi-line span {other:?}"));
                }
                let allowed = match other {
                    Span::Text(_) => family != Family::Code,
                    Span::Em(_) | Span::Strong(_) | Span::StrongEm(_) | Span::Code(_) => {
                        family == Family::Prose && markdown
                    }
                    Span::Seg(..) => family == Family::Code,
                    Span::Ts(_) | Span::Lv(..) => family == Family::Log,
                    Span::Marker(_) | Span::Link(_) => false,
                };
                if !allowed {
                    return Err(format!("span {other:?} in {family:?}"));
                }
                for c in text.chars() {
                    if expected.get(at).copied().unwrap_or(false) {
                        return Err(format!("marker character {c:?} left in text"));
                    }
                    at += 1;
                }
            }
        }
    }
    if links > LINE_LINKS_MAX {
        return Err(format!("{links} links on one line"));
    }
    totals.links += links;
    Ok(())
}

fn block_lines(block: &Block) -> Vec<(&Line, Family)> {
    match block {
        Block::Paragraph(b) => b.lines.iter().map(|l| (l, Family::Prose)).collect(),
        Block::Pre(b) => b.lines.iter().map(|l| (l, Family::Pre)).collect(),
        Block::Code(b) => b.lines.iter().map(|l| (l, Family::Code)).collect(),
        Block::Data(b) => b.lines.iter().map(|l| (l, Family::Code)).collect(),
        Block::Log(b) => b.lines.iter().map(|l| (l, Family::Log)).collect(),
        Block::Diff(b) => b.lines.iter().map(|l| (l, Family::Diff)).collect(),
        Block::Heading(b) => vec![(&b.spans, Family::Prose)],
        Block::List(b) => b
            .items
            .iter()
            .flat_map(|i| i.lines.iter().map(|l| (l, Family::Prose)))
            .collect(),
        Block::Quote(b) => b.lines.iter().map(|l| (l, Family::Prose)).collect(),
        Block::Rule(_) => Vec::new(),
    }
}

fn reconstructible(block: &Block) -> bool {
    match block {
        Block::Paragraph(_) | Block::Pre(_) | Block::Code(_) | Block::Log(_) | Block::Diff(_) => {
            true
        }
        Block::Data(d) => !matches!(d.format, Format::Csv | Format::Tsv),
        _ => false,
    }
}

fn line_count(block: &Block) -> Option<usize> {
    match block {
        Block::Paragraph(b) => Some(b.lines.len()),
        Block::Pre(b) => Some(b.lines.len()),
        Block::Code(b) => Some(b.lines.len()),
        Block::Data(b) if !matches!(b.format, Format::Csv | Format::Tsv) => Some(b.lines.len()),
        Block::Log(b) => Some(b.lines.len()),
        Block::Diff(b) => Some(b.lines.len()),
        Block::Quote(b) => Some(b.lines.len()),
        _ => None,
    }
}

fn fence(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    line.len() - trimmed.len() <= 3 && (trimmed.starts_with("```") || trimmed.starts_with("~~~"))
}

fn check_json(document: &Document) -> Result<(), String> {
    document
        .validate()
        .map_err(|e| format!("validate refused {}", e.field))?;
    let json = document.to_json();
    if json.len() > DOCUMENT_JSON_MAX {
        return Err("document JSON too large".to_owned());
    }
    let decoded =
        Document::from_json(&json).map_err(|e| format!("from_json refused {}", e.field))?;
    if &decoded != document || decoded.to_json() != json {
        return Err("JSON round trip differs".to_owned());
    }
    Ok(())
}

fn check_block_bounds(block: &Block) -> Result<(), String> {
    let ok = match block {
        Block::Code(code) => {
            code.outline.len() <= OUTLINE_MAX
                && code.outline.windows(2).all(|w| w[0].line <= w[1].line)
        }
        Block::List(list) => list.items.len() <= LIST_ITEMS_MAX,
        Block::Data(data) => data.table.as_ref().is_none_or(|table| {
            table.body.len() <= PREVIEW_ROWS_MAX
                && table.body.iter().chain(table.head.iter()).all(|row| {
                    row.len() <= PREVIEW_COLUMNS_MAX
                        && row
                            .iter()
                            .all(|cell| cell.chars().count() <= PREVIEW_CELL_CHARS_MAX + 1)
                })
        }),
        Block::Diff(diff) => diff.ops.len() == diff.lines.len(),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{} exceeds its bounds", block.type_name()))
    }
}

fn check_reconstruction(block: &Block, source: &[&str], first: usize) -> Result<(), String> {
    let lines = match block {
        Block::Paragraph(b) => &b.lines,
        Block::Pre(b) => &b.lines,
        Block::Code(b) => &b.lines,
        Block::Data(b) => &b.lines,
        Block::Log(b) => &b.lines,
        Block::Diff(b) => &b.lines,
        _ => return Ok(()),
    };
    for (offset, line) in lines.iter().enumerate() {
        let rebuilt = reconstruct(line);
        let original = source[first + offset];
        if rebuilt != original {
            return Err(format!(
                "{} line {} rebuilds as {rebuilt:?}, source {original:?}",
                block.type_name(),
                first + offset + 1
            ));
        }
    }
    Ok(())
}

fn check_coverage(document: &Document, source: &[&str], covered: &[u8]) -> Result<(), String> {
    if document.view == View::Code {
        let whole = document.blocks.len() == usize::from(!covered.is_empty())
            && document.blocks.first().is_none_or(|b| {
                matches!(b, Block::Code(_)) && b.from() == 1 && b.to() == document.shown.lines
            });
        return if whole {
            Ok(())
        } else {
            Err("code view is not one whole code block".to_owned())
        };
    }
    for (at, count) in covered.iter().enumerate() {
        let line = source[at];
        let blank = line.trim().is_empty();
        let fence_line = document.view == View::Auto && fence(line);
        if *count > 1 || (*count == 0 && !blank && !fence_line) {
            return Err(format!("line {} covered {count} times: {line:?}", at + 1));
        }
    }
    if document.view == View::Text
        && document
            .blocks
            .iter()
            .any(|b| !matches!(b, Block::Paragraph(_) | Block::Pre(_)))
    {
        return Err("text view holds structured blocks".to_owned());
    }
    Ok(())
}

pub fn check(document: &Document, content: &str) -> Result<(), String> {
    check_json(document)?;
    let source = content_lines(content);
    let shown = usize::try_from(document.shown.lines).unwrap_or(usize::MAX);
    if shown > source.len() {
        return Err("shown exceeds the content".to_owned());
    }
    if document.truncated != (shown < source.len())
        || usize::try_from(document.stats.lines).ok() != Some(source.len())
    {
        return Err(format!(
            "truncated {} with {shown} of {} lines",
            document.truncated,
            source.len()
        ));
    }
    if document.blocks.len() > BLOCKS_MAX {
        return Err("too many blocks".to_owned());
    }
    let markdown = document.kind == Kind::Markdown;
    let degraded_spans = document.degraded == Some(Degraded::Spans);
    let mut covered = vec![0u8; shown];
    let mut previous_to = 0u32;
    let mut totals = Totals { spans: 0, links: 0 };
    for block in &document.blocks {
        let (from, to) = (block.from(), block.to());
        if from == 0 || from > to || to > document.shown.lines || from <= previous_to {
            return Err(format!(
                "block {} {from}..{to} out of order",
                block.type_name()
            ));
        }
        previous_to = to;
        let span = usize::try_from(to - from + 1).unwrap_or(0);
        if line_count(block).is_some_and(|n| n != span) {
            return Err(format!("{} {from}..{to} line count", block.type_name()));
        }
        let first = usize::try_from(from).unwrap_or(1) - 1;
        for slot in covered.iter_mut().skip(first).take(span) {
            *slot += 1;
        }
        check_block_bounds(block)?;
        for (line, family) in block_lines(block) {
            check_line(line, family, markdown, &mut totals)?;
        }
        if reconstructible(block) && !markdown && !degraded_spans {
            check_reconstruction(block, &source, first)?;
        }
    }
    if totals.spans > SPANS_MAX || totals.links > LINKS_MAX {
        return Err("document span or link totals".to_owned());
    }
    check_coverage(document, &source, &covered)?;
    let markdown_block = |b: &Block| {
        matches!(
            b,
            Block::Heading(_) | Block::List(_) | Block::Quote(_) | Block::Rule(_)
        )
    };
    if !markdown && document.blocks.iter().any(markdown_block) {
        return Err("markdown blocks outside a markdown document".to_owned());
    }
    Ok(())
}

pub fn check_views(content: &str, title: &str) -> Result<(), String> {
    let documents: Vec<Document> = VIEWS
        .iter()
        .map(|view| run(content, title, *view))
        .collect();
    for document in &documents {
        check(document, content).map_err(|e| format!("view {}: {e}", document.view.as_str()))?;
        let again = run(content, title, document.view);
        if again.to_json() != document.to_json() {
            return Err("analysis is not deterministic".to_owned());
        }
    }
    let first = documents[0].summary();
    if documents.iter().any(|d| d.summary() != first) {
        return Err("top-level values differ between views".to_owned());
    }
    Ok(())
}
