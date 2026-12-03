use crate::document::{Line, Link, Span};
use crate::limits::{LINE_LINKS_MAX, LINE_SPANS_MAX, LINKS_MAX, SPANS_MAX};
use crate::links::{self, Checked};
use crate::text::{ProseState, is_marker};
use crate::types::{Class, Level};

pub(crate) const REPLACEMENT: char = '\u{fffd}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Prose,
    Pre,
    Code,
    Log,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Em,
    Strong,
    StrongEm,
    Code,
}

#[derive(Debug, Default)]
pub(crate) struct Budget {
    total: usize,
    links: usize,
    reserve: usize,
    exhausted: bool,
    pub(crate) degraded: bool,
}

impl Budget {
    pub(crate) fn reserve(&mut self, lines_after: usize) {
        self.reserve = lines_after;
    }

    pub(crate) fn links_left(&self) -> usize {
        LINKS_MAX.saturating_sub(self.links)
    }
}

pub(crate) struct Builder<'b, 't> {
    budget: &'b mut Budget,
    text: &'t str,
    family: Family,
    out: Vec<Span>,
    prose: ProseState,
    done: bool,
    links: usize,
}

fn replaced(text: &str) -> String {
    text.chars()
        .map(|c| if is_marker(c) { REPLACEMENT } else { c })
        .collect()
}

fn plain_ascii(byte: u8) -> bool {
    (0x20..0x7f).contains(&byte) || byte == b'\t'
}

impl<'b, 't> Builder<'b, 't> {
    pub(crate) fn new(budget: &'b mut Budget, text: &'t str, family: Family) -> Builder<'b, 't> {
        let mut builder = Builder {
            budget,
            text,
            family,
            out: Vec::new(),
            prose: ProseState::default(),
            done: false,
            links: 0,
        };
        if builder.budget.exhausted {
            builder.overflow(0);
        }
        builder
    }

    fn fallback_span(&self, text: String) -> Span {
        match self.family {
            Family::Code => Span::Seg(Class::Tx, text),
            Family::Prose | Family::Pre | Family::Log | Family::Diff => Span::Text(text),
        }
    }

    fn overflow(&mut self, from: usize) {
        self.done = true;
        let rest = self.text.get(from..).unwrap_or("");
        if rest.is_empty() {
            return;
        }
        self.budget.degraded = true;
        let text = replaced(rest);
        let span = self.fallback_span(text);
        if let Some(last) = self.out.last_mut()
            && merge(last, &span)
        {
            return;
        }
        self.out.push(span);
        self.budget.total = self.budget.total.saturating_add(1);
    }

    fn push(&mut self, span: Span, start: usize) {
        if self.done {
            return;
        }
        if let Some(last) = self.out.last_mut()
            && merge(last, &span)
        {
            return;
        }
        let line_room = self.out.len() + 2 <= LINE_SPANS_MAX;
        let doc_room = self.budget.total + 2 + self.budget.reserve <= SPANS_MAX;
        if !doc_room {
            self.budget.exhausted = true;
        }
        if !line_room || !doc_room {
            self.overflow(start);
            return;
        }
        self.out.push(span);
        self.budget.total += 1;
    }

    fn marked(&mut self, c: char, at: usize) -> bool {
        match self.family {
            Family::Prose => {
                let next = self.text[at + c.len_utf8()..].chars().next();
                self.prose.is_marker(c, next)
            }
            Family::Pre | Family::Code | Family::Log | Family::Diff => is_marker(c),
        }
    }

    fn run(&mut self, start: usize, end: usize, make: &dyn Fn(&str) -> Span) {
        let bytes = self.text.as_bytes();
        let mut chunk = start;
        let mut at = start;
        while at < end {
            if plain_ascii(bytes[at]) {
                let run_end = bytes[at..end]
                    .iter()
                    .position(|b| !plain_ascii(*b))
                    .map_or(end, |n| at + n);
                if self.family == Family::Prose {
                    self.prose.is_marker(char::from(bytes[run_end - 1]), None);
                }
                at = run_end;
                continue;
            }
            let Some(c) = self.text[at..].chars().next() else {
                break;
            };
            if self.marked(c, at) {
                if chunk < at {
                    self.push(make(&self.text[chunk..at]), chunk);
                }
                self.push(Span::Marker(c), at);
                chunk = at + c.len_utf8();
            }
            at += c.len_utf8();
        }
        if chunk < end {
            self.push(make(&self.text[chunk..end]), chunk);
        }
    }

    pub(crate) fn text(&mut self, start: usize, end: usize) {
        self.run(start, end, &|s| Span::Text(s.to_owned()));
    }

    pub(crate) fn seg(&mut self, class: Class, start: usize, end: usize) {
        self.run(start, end, &|s| Span::Seg(class, s.to_owned()));
    }

    pub(crate) fn ts(&mut self, start: usize, end: usize) {
        self.run(start, end, &|s| Span::Ts(s.to_owned()));
    }

    pub(crate) fn level(&mut self, start: usize, end: usize, level: Level) {
        self.run(start, end, &|s| Span::Lv(s.to_owned(), level));
    }

    pub(crate) fn styled(&mut self, style: Style, text: &str, start: usize) {
        if self.done {
            return;
        }
        let make = |s: &str| match style {
            Style::Em => Span::Em(s.to_owned()),
            Style::Strong => Span::Strong(s.to_owned()),
            Style::StrongEm => Span::StrongEm(s.to_owned()),
            Style::Code => Span::Code(s.to_owned()),
        };
        let mut state = self.prose;
        let mut chunk = 0;
        let mut iter = text.char_indices().peekable();
        while let Some((at, c)) = iter.next() {
            let next = iter.peek().map(|(_, n)| *n);
            if state.is_marker(c, next) {
                if chunk < at {
                    self.push(make(&text[chunk..at]), start);
                }
                self.push(Span::Marker(c), start);
                chunk = at + c.len_utf8();
            }
        }
        if chunk < text.len() {
            self.push(make(&text[chunk..]), start);
        }
        self.prose = state;
    }

    pub(crate) fn link_room(&self) -> bool {
        self.links < LINE_LINKS_MAX && self.budget.links_left() > 0 && !self.done
    }

    pub(crate) fn link(
        &mut self,
        start: usize,
        end: usize,
        checked: Checked,
        display: Option<String>,
    ) {
        if !self.link_room() {
            self.text(start, end);
            return;
        }
        let source = &self.text[start..end];
        for c in source.chars() {
            self.prose.is_marker(c, None);
        }
        self.links += 1;
        self.budget.links += 1;
        let display = display.unwrap_or(checked.display);
        self.push(
            Span::Link(Box::new(Link {
                source: source.to_owned(),
                href: checked.href,
                display,
            })),
            start,
        );
    }

    pub(crate) fn prose_with_links(&mut self, start: usize, end: usize, markdown: bool) {
        let mut at = start;
        let slice = &self.text[..end];
        while at < end {
            if !self.link_room() {
                break;
            }
            let Some((link_start, link_end, checked)) = links::next_link(slice, at, markdown)
            else {
                break;
            };
            match checked {
                Some(checked) => {
                    self.text(at, link_start);
                    self.link(link_start, link_end, checked, None);
                }
                None => self.text(at, link_end),
            }
            at = link_end;
        }
        if at < end {
            self.text(at, end);
        }
    }

    pub(crate) fn rest(&mut self, from: usize) {
        let end = self.text.len();
        match self.family {
            Family::Prose | Family::Pre => self.prose_with_links(from, end, false),
            Family::Code => self.seg(Class::Tx, from, end),
            Family::Log | Family::Diff => self.text(from, end),
        }
    }

    pub(crate) fn finish(self) -> Line {
        self.out
    }
}

fn merge(last: &mut Span, next: &Span) -> bool {
    match (last, next) {
        (Span::Text(a), Span::Text(b)) | (Span::Ts(a), Span::Ts(b)) => {
            a.push_str(b);
            true
        }
        (Span::Seg(x, a), Span::Seg(y, b)) if x == y => {
            a.push_str(b);
            true
        }
        _ => false,
    }
}

pub(crate) fn line(budget: &mut Budget, text: &str, family: Family) -> Line {
    let mut builder = Builder::new(budget, text, family);
    builder.rest(0);
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &Line) -> String {
        line.iter()
            .map(|span| match span {
                Span::Text(text)
                | Span::Seg(_, text)
                | Span::Ts(text)
                | Span::Lv(text, _)
                | Span::Em(text)
                | Span::Strong(text)
                | Span::StrongEm(text)
                | Span::Code(text) => text.clone(),
                Span::Marker(c) => c.to_string(),
                Span::Link(found) => found.source.clone(),
            })
            .collect()
    }

    #[test]
    fn markers_are_split_out_in_every_family() {
        let mut budget = Budget::default();
        for family in [
            Family::Prose,
            Family::Pre,
            Family::Code,
            Family::Log,
            Family::Diff,
        ] {
            let out = line(&mut budget, "a\u{200b}b\u{202e}c\u{7}", family);
            assert_eq!(out.len(), 6, "{family:?}");
            assert_eq!(out[1], Span::Marker('\u{200b}'));
            assert_eq!(out[5], Span::Marker('\u{7}'));
            assert_eq!(texts(&out), "a\u{200b}b\u{202e}c\u{7}");
        }
        let joined = line(&mut budget, "می\u{200c}خواهم", Family::Prose);
        assert_eq!(joined, vec![Span::Text("می\u{200c}خواهم".to_owned())]);
        for family in [Family::Pre, Family::Code] {
            assert_eq!(
                line(&mut budget, "می\u{200c}خواهم", family).len(),
                3,
                "{family:?}"
            );
        }
        assert!(!budget.degraded);
    }

    #[test]
    fn links_appear_only_in_prose() {
        let mut budget = Budget::default();
        let prose = line(&mut budget, "see https://example.org/x.", Family::Prose);
        assert!(matches!(&prose[1], Span::Link(link) if link.href == "https://example.org/x"));
        assert_eq!(texts(&prose), "see https://example.org/x.");
        let code = line(&mut budget, "see https://example.org/x.", Family::Code);
        assert_eq!(code.len(), 1);
    }

    #[test]
    fn long_lines_end_in_one_replacement_span() {
        let mut budget = Budget::default();
        let text = "a\u{200b}".repeat(400);
        let out = line(&mut budget, &text, Family::Prose);
        assert!(out.len() >= LINE_SPANS_MAX - 1 && out.len() <= LINE_SPANS_MAX);
        assert!(budget.degraded);
        let Some(Span::Text(last)) = out.last() else {
            panic!("expected a closing text span");
        };
        assert!(last.contains(REPLACEMENT));
        assert!(!last.chars().any(is_marker));
    }

    #[test]
    fn the_document_cap_is_never_exceeded() {
        let mut budget = Budget::default();
        let text = "a\u{200b}".repeat(200);
        let lines = 1_000;
        let mut total = 0;
        for at in 0..lines {
            budget.reserve(lines - at - 1);
            let out = line(&mut budget, &text, Family::Code);
            total += out.len();
        }
        assert!(total <= SPANS_MAX, "{total}");
        assert!(budget.exhausted);
    }
}
