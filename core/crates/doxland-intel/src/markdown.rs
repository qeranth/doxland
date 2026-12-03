use crate::assemble::{Body, Input, ItemPlan, Planned};
use crate::links;
use crate::script::first_strong;
use crate::spans::{Builder, Style};
use crate::text::{cut, is_marker};
use crate::types::Dir;

pub(crate) const INLINE_CHARS_MAX: usize = 4_096;
const BACKTICK_RUN_MAX: usize = 32;
const LABEL_BYTES_MAX: usize = 512;
const OPENER_SEARCH: usize = 16;

#[derive(Debug, Clone, Copy)]
struct Unit {
    pos: usize,
    ch: char,
    escaped: bool,
}

fn inline_end(text: &str, start: usize, end: usize) -> usize {
    text[start..end]
        .char_indices()
        .nth(INLINE_CHARS_MAX)
        .map_or(end, |(at, _)| start + at)
}

fn backtick_runs(bytes: &[u8], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut at = start;
    while at < end {
        if bytes[at] == b'`' && (at == start || bytes[at - 1] != b'\\') {
            let len = bytes[at..end].iter().take_while(|b| **b == b'`').count();
            runs.push((at, len));
            at += len;
        } else {
            at += 1;
        }
    }
    runs
}

fn closers(runs: &[(usize, usize)]) -> Vec<Option<usize>> {
    let mut by_length: Vec<Vec<usize>> = vec![Vec::new(); BACKTICK_RUN_MAX + 1];
    for (index, (_, len)) in runs.iter().enumerate() {
        if *len <= BACKTICK_RUN_MAX {
            by_length[*len].push(index);
        }
    }
    runs.iter()
        .enumerate()
        .map(|(index, (_, len))| {
            let list = by_length.get(*len)?;
            let next = list.partition_point(|i| *i <= index);
            list.get(next).copied()
        })
        .collect()
}

fn label_dot(c: char) -> bool {
    matches!(
        c,
        '.' | '\u{2024}' | '\u{3002}' | '\u{fe52}' | '\u{ff0e}' | '\u{ff61}'
    )
}

fn host_like(piece: &str) -> bool {
    let piece = piece.trim_matches(|c: char| c == '-' || label_dot(c));
    let mut parts = 0;
    let mut digits = true;
    let mut top = "";
    for part in piece.split(label_dot) {
        if part.is_empty() {
            return false;
        }
        parts += 1;
        digits &= part.bytes().all(|b| b.is_ascii_digit());
        top = part;
    }
    let top_letters = top.chars().filter(|c| c.is_alphabetic()).take(2).count();
    parts >= 2 && (top_letters == 2 || (parts == 4 && digits))
}

fn names_an_address(label: &str) -> bool {
    label.contains("://")
        || label
            .split(|c: char| !(c.is_alphanumeric() || c == '-' || label_dot(c)))
            .any(host_like)
}

fn link_construct(text: &str, at: usize, end: usize) -> Option<(usize, links::Checked, String)> {
    let rest = &text[at + 1..end];
    let close = rest.find(']')?;
    let label = &rest[..close];
    if label.is_empty()
        || label.len() > LABEL_BYTES_MAX
        || label.contains('[')
        || label.chars().any(is_marker)
    {
        return None;
    }
    let after = rest[close + 1..].strip_prefix('(')?;
    let url_end = after.find(')')?;
    let url = &after[..url_end];
    let checked = links::check(url)?;
    let looks_like_address =
        (label.contains(['.', ':', '/']) && !label.contains(' ')) || names_an_address(label);
    let display = if looks_like_address {
        checked.display.clone()
    } else {
        format!("{label} ({})", checked.ascii_host)
    };
    let construct_end = at + 1 + close + 1 + 1 + url_end + 1;
    Some((construct_end, checked, display))
}

fn emit_units(builder: &mut Builder<'_, '_>, units: &[Unit]) {
    let mut at = 0;
    while at < units.len() {
        let start = units[at].pos;
        let mut end = start + units[at].ch.len_utf8();
        let mut next = at + 1;
        while next < units.len() && units[next].pos == end {
            end += units[next].ch.len_utf8();
            next += 1;
        }
        builder.text(start, end);
        at = next;
    }
}

fn emphasis(builder: &mut Builder<'_, '_>, units: &[Unit]) {
    let delimiter = |u: &Unit| !u.escaped && matches!(u.ch, '*' | '_');
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < units.len() {
        if delimiter(&units[at]) {
            let ch = units[at].ch;
            let len = units[at..]
                .iter()
                .take_while(|u| delimiter(u) && u.ch == ch)
                .count();
            runs.push((at, len));
            at += len;
        } else {
            at += 1;
        }
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (index, &(start, len)) in runs.iter().enumerate() {
        if len > 3 {
            stack.clear();
            continue;
        }
        let ch = units[start].ch;
        let before = start.checked_sub(1).map(|p| units[p].ch);
        let after = units.get(start + len).map(|u| u.ch);
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let mut can_open = !space(after);
        let mut can_close = !space(before);
        if ch == '_' {
            can_open &= !word(before);
            can_close &= !word(after);
        }
        if can_close {
            let depth = stack.len().saturating_sub(OPENER_SEARCH);
            let found = (depth..stack.len()).rev().find(|&k| {
                let (o_start, o_len) = runs[stack[k]];
                o_len == len && units[o_start].ch == ch
            });
            if let Some(k) = found {
                pairs.push((stack[k], index));
                stack.truncate(k);
                continue;
            }
        }
        if can_open {
            stack.push(index);
        }
    }
    pairs.sort_unstable();
    let mut cursor = 0;
    for (open, close) in pairs {
        let (o_start, len) = runs[open];
        let (c_start, _) = runs[close];
        if o_start < cursor {
            continue;
        }
        emit_units(builder, &units[cursor..o_start]);
        let content: String = units[o_start + len..c_start].iter().map(|u| u.ch).collect();
        let style = match len {
            1 => Style::Em,
            2 => Style::Strong,
            _ => Style::StrongEm,
        };
        builder.styled(style, &content, units[o_start].pos);
        cursor = c_start + len;
    }
    emit_units(builder, &units[cursor..]);
}

fn flush(builder: &mut Builder<'_, '_>, units: &mut Vec<Unit>) {
    if !units.is_empty() {
        emphasis(builder, units);
        units.clear();
    }
}

fn literal(units: &mut Vec<Unit>, text: &str, from: usize, to: usize, escaped: bool) {
    for (offset, ch) in text[from..to].char_indices() {
        units.push(Unit {
            pos: from + offset,
            ch,
            escaped,
        });
    }
}

pub(crate) fn inline(builder: &mut Builder<'_, '_>, text: &str, start: usize, end: usize) {
    let limit = inline_end(text, start, end);
    let bytes = text.as_bytes();
    let runs = backtick_runs(bytes, start, limit);
    let matches = closers(&runs);
    let mut run_index = 0;
    let mut units: Vec<Unit> = Vec::new();
    let mut at = start;
    while at < limit {
        while run_index < runs.len() && runs[run_index].0 < at {
            run_index += 1;
        }
        let b = bytes[at];
        if b == b'`' && runs.get(run_index).is_some_and(|r| r.0 == at) {
            let (_, len) = runs[run_index];
            if let Some(close) = matches[run_index] {
                let (close_at, _) = runs[close];
                let raw = &text[at + len..close_at];
                let content = if raw.len() >= 2
                    && raw.starts_with(' ')
                    && raw.ends_with(' ')
                    && !raw.trim().is_empty()
                {
                    &raw[1..raw.len() - 1]
                } else {
                    raw
                };
                if !content.is_empty() {
                    flush(builder, &mut units);
                    builder.styled(Style::Code, content, at);
                    at = close_at + len;
                    run_index = close + 1;
                    continue;
                }
            }
            literal(&mut units, text, at, at + len, true);
            at += len;
            continue;
        }
        if b == b'\\' && bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) && at + 1 < limit {
            units.push(Unit {
                pos: at + 1,
                ch: char::from(bytes[at + 1]),
                escaped: true,
            });
            at += 2;
            continue;
        }
        if b == b'!'
            && bytes.get(at + 1) == Some(&b'[')
            && let Some((construct_end, _, _)) = link_construct(text, at + 1, limit)
        {
            literal(&mut units, text, at, construct_end, true);
            at = construct_end;
            continue;
        }
        if b == b'['
            && builder.link_room()
            && let Some((construct_end, checked, display)) = link_construct(text, at, limit)
        {
            flush(builder, &mut units);
            builder.link(at, construct_end, checked, Some(display));
            at = construct_end;
            continue;
        }
        if matches!(b, b'h' | b'H')
            && builder.link_room()
            && let Some((link_end, checked)) = links::link_at(&text[..limit], at, true)
        {
            match checked {
                Some(checked) => {
                    flush(builder, &mut units);
                    builder.link(at, link_end, checked, None);
                }
                None => literal(&mut units, text, at, link_end, false),
            }
            at = link_end;
            continue;
        }
        let Some(ch) = text[at..].chars().next() else {
            break;
        };
        units.push(Unit {
            pos: at,
            ch,
            escaped: false,
        });
        at += ch.len_utf8();
    }
    flush(builder, &mut units);
    if limit < end {
        builder.prose_with_links(limit, end, true);
    }
}

fn indent_of(text: &str) -> usize {
    text.bytes().take_while(|b| *b == b' ').count()
}

pub(crate) fn atx(text: &str) -> Option<u8> {
    let indent = indent_of(text);
    if indent > 3 {
        return None;
    }
    let rest = &text[indent..];
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    let after = &rest[hashes..];
    ((1..=6).contains(&hashes) && (after.is_empty() || after.starts_with([' ', '\t'])))
        .then(|| u8::try_from(hashes).unwrap_or(6))
}

pub(crate) fn heading_range(text: &str) -> (usize, usize) {
    let indent = indent_of(text);
    let hashes = text[indent..].bytes().take_while(|b| *b == b'#').count();
    let start = indent + hashes;
    let body = text[start..].trim_end();
    let mut end = start + body.len();
    let closing = text[start..end].trim_end_matches('#');
    if closing.len() < end - start && (closing.is_empty() || closing.ends_with([' ', '\t'])) {
        end = start + closing.trim_end().len();
    }
    let lead = text[start..end].len() - text[start..end].trim_start().len();
    (start + lead, end.max(start + lead))
}

pub(crate) fn setext(text: &str) -> Option<u8> {
    let indent = indent_of(text);
    if indent > 3 {
        return None;
    }
    let body = text[indent..].trim_end();
    if !body.is_empty() && body.bytes().all(|b| b == b'=') {
        return Some(1);
    }
    (!body.is_empty() && body.bytes().all(|b| b == b'-')).then_some(2)
}

pub(crate) fn thematic(text: &str) -> bool {
    let indent = indent_of(text);
    if indent > 3 {
        return false;
    }
    let body: Vec<u8> = text[indent..]
        .bytes()
        .filter(|b| *b != b' ' && *b != b'\t')
        .collect();
    body.len() >= 3 && matches!(body[0], b'-' | b'*' | b'_') && body.iter().all(|b| *b == body[0])
}

pub(crate) fn quote_depth(text: &str) -> usize {
    let indent = indent_of(text);
    if indent > 3 {
        return 0;
    }
    let mut depth = 0;
    let mut rest = &text[indent..];
    while let Some(after) = rest.strip_prefix('>') {
        depth += 1;
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    depth
}

pub(crate) fn quote_content(text: &str) -> usize {
    let indent = indent_of(text);
    let mut at = indent;
    while text[at..].starts_with('>') {
        at += 1;
        if text[at..].starts_with(' ') {
            at += 1;
        }
    }
    at
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Marker {
    pub(crate) indent: usize,
    pub(crate) ordered: Option<u32>,
    pub(crate) content: usize,
    pub(crate) task: Option<bool>,
}

pub(crate) fn list_marker(text: &str) -> Option<Marker> {
    let indent = text
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let rest = &text[indent..];
    let (ordered, marker_len) = if let Some(c) = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '-' | '*' | '+' | '•'))
    {
        (None, c.len_utf8())
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 || !matches!(rest.as_bytes().get(digits), Some(b'.' | b')')) {
            return None;
        }
        (rest[..digits].parse::<u32>().ok(), digits + 1)
    };
    let after = &rest[marker_len..];
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    let mut content = indent + marker_len + usize::from(!after.is_empty());
    let mut task = None;
    let body = &text[content..];
    for (prefix, value) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
        if body.starts_with(prefix) {
            task = Some(value);
            content += prefix.len();
        }
    }
    if ordered.is_none() && thematic(text) {
        return None;
    }
    Some(Marker {
        indent,
        ordered,
        content,
        task,
    })
}

pub(crate) fn item_content(text: &str) -> Option<usize> {
    list_marker(text).map(|marker| marker.content)
}

pub(crate) fn pipe_delimiter(text: &str) -> bool {
    let t = text.trim();
    t.contains('-') && t.contains('|') && t.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' '))
}

fn dir_of(input: &Input<'_>, from: usize, to: usize, start: usize, fallback: Dir) -> Dir {
    first_strong((from..=to).map(|at| {
        let text = input.text(at);
        if at == from {
            cut(&text[start.min(text.len())..], text.len())
        } else {
            text
        }
    }))
    .unwrap_or(fallback)
}

struct Structurer<'p, 'i, 'a> {
    input: &'i Input<'a>,
    out: &'p mut Vec<Planned>,
    dir: Dir,
    paragraph: Option<usize>,
}

impl Structurer<'_, '_, '_> {
    fn close_paragraph(&mut self, to: usize) {
        if let Some(from) = self.paragraph.take()
            && from <= to
        {
            let dir = dir_of(self.input, from, to, 0, self.dir);
            self.out.push(Planned {
                from,
                to,
                body: Body::Paragraph {
                    dir,
                    lang: None,
                    reflow: false,
                },
            });
        }
    }

    fn list(&mut self, mut at: usize, to: usize) -> usize {
        let Some(first) = list_marker(self.input.text(at)) else {
            return at + 1;
        };
        let ordered = first.ordered.is_some();
        let start = at;
        let mut items: Vec<ItemPlan> = Vec::new();
        let mut indents: Vec<usize> = Vec::new();
        while at <= to {
            let text = self.input.text(at);
            match list_marker(text) {
                Some(marker)
                    if marker.ordered.is_some() == ordered || marker.indent > first.indent =>
                {
                    while indents.last().is_some_and(|top| *top > marker.indent) {
                        indents.pop();
                    }
                    if indents.last().is_none_or(|top| *top < marker.indent) {
                        indents.push(marker.indent);
                    }
                    let depth = u8::try_from(indents.len().saturating_sub(1).min(3)).unwrap_or(3);
                    let dir = dir_of(self.input, at, at, marker.content, self.dir);
                    items.push(ItemPlan {
                        from: at,
                        to: at,
                        depth,
                        task: marker.task,
                        dir,
                        indent: marker.content,
                    });
                }
                Some(_) => break,
                None => {
                    let continues = items.last().is_some_and(|item| {
                        indent_of(text) >= item.indent.min(4) && indent_of(text) > 0
                    }) && !text.trim().is_empty();
                    if !continues || items.len() >= crate::limits::LIST_ITEMS_MAX {
                        break;
                    }
                    if let Some(item) = items.last_mut() {
                        item.to = at;
                    }
                }
            }
            at += 1;
            if items.len() >= crate::limits::LIST_ITEMS_MAX {
                break;
            }
        }
        let end = items.last().map_or(start, |item| item.to);
        self.out.push(Planned {
            from: start,
            to: end,
            body: Body::List {
                ordered,
                start: first.ordered,
                items,
            },
        });
        end + 1
    }

    fn run(&mut self, from: usize, to: usize) {
        let mut at = from;
        while at <= to {
            let text = self.input.text(at);
            if let Some(level) = atx(text) {
                self.close_paragraph(at.saturating_sub(1));
                let (start, _) = heading_range(text);
                let dir = dir_of(self.input, at, at, start, self.dir);
                self.out.push(Planned {
                    from: at,
                    to: at,
                    body: Body::Heading {
                        level,
                        dir,
                        lang: None,
                    },
                });
                at += 1;
                continue;
            }
            if let (Some(level), Some(open)) = (setext(text), self.paragraph) {
                if at > open + 1 {
                    self.close_paragraph(at - 2);
                }
                self.paragraph = None;
                let dir = dir_of(self.input, at - 1, at - 1, 0, self.dir);
                self.out.push(Planned {
                    from: at - 1,
                    to: at,
                    body: Body::Heading {
                        level,
                        dir,
                        lang: None,
                    },
                });
                at += 1;
                continue;
            }
            if thematic(text) {
                self.close_paragraph(at.saturating_sub(1));
                self.out.push(Planned {
                    from: at,
                    to: at,
                    body: Body::Rule,
                });
                at += 1;
                continue;
            }
            let depth = quote_depth(text);
            if depth > 0 {
                self.close_paragraph(at.saturating_sub(1));
                let start = at;
                while at < to && quote_depth(self.input.text(at + 1)) == depth {
                    at += 1;
                }
                let dir = dir_of(
                    self.input,
                    start,
                    at,
                    quote_content(self.input.text(start)),
                    self.dir,
                );
                let depth = u8::try_from(depth.min(3)).unwrap_or(3);
                self.out.push(Planned {
                    from: start,
                    to: at,
                    body: Body::Quote {
                        depth,
                        dir,
                        lang: None,
                    },
                });
                at += 1;
                continue;
            }
            if list_marker(text).is_some() {
                self.close_paragraph(at.saturating_sub(1));
                at = self.list(at, to);
                continue;
            }
            if self.paragraph.is_none() {
                self.paragraph = Some(at);
            }
            at += 1;
        }
        self.close_paragraph(to);
    }
}

pub(crate) fn structure(
    input: &Input<'_>,
    from: usize,
    to: usize,
    dir: Dir,
    out: &mut Vec<Planned>,
) {
    Structurer {
        input,
        out,
        dir,
        paragraph: None,
    }
    .run(from, to);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Constructs {
    pub(crate) atx: bool,
    pub(crate) setext: bool,
    pub(crate) list: bool,
    pub(crate) fence: bool,
    pub(crate) quote: bool,
    pub(crate) strong: bool,
    pub(crate) em: bool,
    pub(crate) code: bool,
    pub(crate) link: bool,
    pub(crate) table: bool,
    pub(crate) rule: bool,
}

impl Constructs {
    pub(crate) fn types(&self) -> usize {
        [
            self.atx,
            self.setext,
            self.list,
            self.fence,
            self.quote,
            self.strong,
            self.em,
            self.code,
            self.link,
            self.table,
            self.rule,
        ]
        .iter()
        .filter(|f| **f)
        .count()
    }

    pub(crate) fn others(&self) -> usize {
        self.types() - usize::from(self.atx)
    }
}

fn closed_pair(text: &str, open: &str) -> bool {
    let Some(at) = text.find(open) else {
        return false;
    };
    let rest = &text[at + open.len()..];
    !rest.starts_with(' ')
        && rest
            .find(open)
            .is_some_and(|end| end > 0 && !rest[..end].ends_with(' '))
}

pub(crate) fn line_constructs(text: &str, previous_text: bool, fence: bool) -> (Constructs, bool) {
    let mut c = Constructs {
        fence,
        ..Constructs::default()
    };
    let line = cut(text, INLINE_CHARS_MAX);
    let lead = line.trim_start_matches([' ', '\t']).bytes().next();
    if lead.is_some_and(|b| {
        matches!(
            b,
            b'#' | b'=' | b'-' | b'*' | b'_' | b'+' | b'>' | b'0'..=b'9'
        ) || !b.is_ascii()
    }) {
        c.atx = atx(line).is_some();
        c.setext = previous_text && setext(line).is_some() && !thematic(line)
            || previous_text && setext(line) == Some(1);
        c.rule = !c.setext && thematic(line);
        c.list = !c.rule && list_marker(line).is_some();
        c.quote = quote_depth(line) > 0;
    }
    let (mut pipe, mut star, mut underscore, mut ticks, mut bracket) =
        (false, false, false, 0usize, false);
    for b in line.bytes() {
        match b {
            b'|' => pipe = true,
            b'*' => star = true,
            b'_' => underscore = true,
            b'`' => ticks += 1,
            b']' => bracket = true,
            _ => {}
        }
    }
    c.table = pipe && pipe_delimiter(line);
    c.strong = (star && closed_pair(line, "**")) || (underscore && closed_pair(line, "__"));
    c.em = star && {
        let stripped = line.replace("**", "");
        closed_pair(&stripped, "*") && !stripped.trim_start().starts_with("* ")
    };
    c.code = ticks >= 2 && closed_pair(line, "`");
    c.link = bracket
        && line
            .find("](http")
            .is_some_and(|at| line[..at].contains('['));
    let marked = c.atx
        || c.setext
        || c.rule
        || c.list
        || c.quote
        || c.table
        || c.strong
        || c.em
        || c.code
        || c.link
        || fence;
    (c, marked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Span;
    use crate::spans::{Budget, Family};

    fn render(text: &str) -> Vec<Span> {
        let mut budget = Budget::default();
        let mut builder = Builder::new(&mut budget, text, Family::Prose);
        inline(&mut builder, text, 0, text.len());
        builder.finish()
    }

    fn t(s: &str) -> Span {
        Span::Text(s.to_owned())
    }

    #[test]
    fn emphasis_and_code_are_parsed_per_line() {
        assert_eq!(render("a *b* c"), [t("a "), Span::Em("b".into()), t(" c")]);
        assert_eq!(
            render("**bold** and __also__"),
            [
                Span::Strong("bold".into()),
                t(" and "),
                Span::Strong("also".into())
            ]
        );
        assert_eq!(render("***both***"), [Span::StrongEm("both".into())]);
        assert_eq!(
            render("use `x * y` here"),
            [t("use "), Span::Code("x * y".into()), t(" here")]
        );
        assert_eq!(render("``a ` b``"), [Span::Code("a ` b".into())]);
        assert_eq!(render("snake_case_name"), [t("snake_case_name")]);
        assert_eq!(render("2 * 3 * 4"), [t("2 * 3 * 4")]);
        assert_eq!(render("\\*not em\\*"), [t("*not em*")]);
        assert_eq!(render("*open only"), [t("*open only")]);
        assert_eq!(render("<b>html</b>"), [t("<b>html</b>")]);
        assert_eq!(
            render("![alt](https://example.org/a.png)"),
            [t("![alt](https://example.org/a.png)")]
        );
    }

    #[test]
    fn links_are_honest() {
        let spans = render("see [the docs](https://example.org/x) now");
        let Span::Link(link) = &spans[1] else {
            panic!("expected a link");
        };
        assert_eq!(link.display, "the docs (example.org)");
        assert_eq!(link.source, "[the docs](https://example.org/x)");
        let spoof = render("[https://bank.example](https://evil.example/login)");
        let Span::Link(link) = &spoof[0] else {
            panic!("expected a link");
        };
        assert_eq!(link.display, "https://evil.example/login");
        let unsafe_scheme = render("[x](javascript:alert(1))");
        assert!(unsafe_scheme.iter().all(|s| !matches!(s, Span::Link(_))));
        let auto = render("<https://example.org/a>");
        assert!(matches!(&auto[1], Span::Link(link) if link.source == "https://example.org/a"));
    }

    #[test]
    fn labels_that_name_an_address_anywhere_show_the_real_one() {
        let display = |label: &str| {
            let spans = render(&format!("[{label}](https://evil.example/login)"));
            let Span::Link(link) = &spans[0] else {
                panic!("expected a link for {label:?}");
            };
            link.display.clone()
        };
        for label in [
            "Log in at bank.example now",
            "sign in to Bank.Example.",
            "write to admin@bank.example today",
            "open http://localhost here",
            "router 192.168.0.1 page",
            "bank\u{3002}example login",
            "bank\u{ff0e}example login",
            "bank\u{2024}example login",
            "the (xn--pypal-4ve.com) site",
            "пример.рф вход",
        ] {
            assert_eq!(display(label), "https://evil.example/login", "{label}");
        }
        for label in [
            "the docs",
            "version 1.2 notes",
            "see e.g. this",
            "Ph.D thesis",
            "3.14 pi",
        ] {
            assert_eq!(display(label), format!("{label} (evil.example)"), "{label}");
        }
    }

    #[test]
    fn adversarial_delimiters_stay_linear() {
        let stars = "*".repeat(5_000);
        let started = std::time::Instant::now();
        let _ = render(&stars);
        let _ = render(&"`".repeat(5_000));
        let _ = render(&"_a ".repeat(2_000));
        let _ = render(&"[x](".repeat(1_000));
        assert!(started.elapsed().as_millis() < 2_000);
    }

    #[test]
    fn block_markers_are_recognised() {
        assert_eq!(atx("## Title"), Some(2));
        assert_eq!(atx("#hashtag"), None);
        assert_eq!(atx("####### seven"), None);
        assert_eq!(heading_range("## Title ##"), (3, 8));
        assert_eq!(setext("====="), Some(1));
        assert_eq!(setext("---"), Some(2));
        assert!(thematic("* * *"));
        assert!(!thematic("**"));
        assert_eq!(quote_depth(">> deep"), 2);
        assert_eq!(quote_content(">> deep"), 3);
        let item = list_marker("  - [x] done").unwrap();
        assert_eq!(
            (item.indent, item.ordered, item.task, item.content),
            (2, None, Some(true), 8)
        );
        assert_eq!(list_marker("12) twelve").unwrap().ordered, Some(12));
        assert!(list_marker("-not a list").is_none());
        assert!(list_marker("---").is_none());
        assert!(pipe_delimiter("|---|:--:|"));
    }
}
