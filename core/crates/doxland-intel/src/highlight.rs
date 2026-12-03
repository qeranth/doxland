use std::sync::OnceLock;

use syntect::easy::ScopeRangeIterator;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

use crate::document::{Block, Document, Line, Span, encoded_len};
use crate::languages::language;
use crate::limits::{DOCUMENT_JSON_MAX, LINE_SPANS_MAX, SPANS_MAX};
use crate::text::is_marker;
use crate::types::{Class, Format, HighlightFallback};

const BYTES_MAX: usize = 524_288;
const LINES_MAX: usize = 20_000;
const LINE_BYTES_MAX: usize = 16_384;

const RULES: &[(Class, &[&str])] = &[
    (Class::Co, &["comment"]),
    (Class::Re, &["string.regexp"]),
    (
        Class::St,
        &["string", "punctuation.definition.string", "markup.raw"],
    ),
    (Class::Es, &["constant.character.escape"]),
    (Class::Nu, &["constant.numeric"]),
    (
        Class::Cn,
        &[
            "constant.language",
            "constant.other",
            "constant",
            "support.constant",
        ],
    ),
    (Class::Op, &["keyword.operator"]),
    (Class::Kw, &["keyword", "storage"]),
    (
        Class::Fn,
        &[
            "entity.name.function",
            "support.function",
            "meta.function-call",
            "variable.function",
        ],
    ),
    (
        Class::Ty,
        &[
            "entity.name.type",
            "entity.name.class",
            "entity.name.struct",
            "entity.name.enum",
            "entity.other.inherited-class",
            "support.type",
            "support.class",
        ],
    ),
    (Class::Tg, &["entity.name.tag"]),
    (Class::At, &["entity.other.attribute-name"]),
    (Class::Va, &["variable"]),
    (
        Class::Pp,
        &[
            "meta.preprocessor",
            "meta.annotation",
            "entity.name.function.preprocessor",
        ],
    ),
    (Class::Hd, &["markup.heading"]),
    (
        Class::Em,
        &["markup.bold", "markup.italic", "markup.underline"],
    ),
    (Class::Ad, &["markup.inserted"]),
    (Class::De, &["markup.deleted"]),
    (Class::Ch, &["markup.changed"]),
    (Class::Pu, &["punctuation"]),
    (Class::Er, &["invalid"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Highlight {
    pub blocks: u32,
    pub fallback: Option<HighlightFallback>,
}

struct Engine {
    syntaxes: SyntaxSet,
    rules: Vec<(Scope, Class)>,
}

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| Engine {
        syntaxes: SyntaxSet::load_defaults_newlines(),
        rules: RULES
            .iter()
            .flat_map(|(class, prefixes)| {
                prefixes
                    .iter()
                    .filter_map(move |prefix| Scope::new(prefix).ok().map(|scope| (scope, *class)))
            })
            .collect(),
    })
}

impl Engine {
    fn classify(&self, stack: &ScopeStack) -> Class {
        for scope in stack.as_slice().iter().rev() {
            for (prefix, class) in &self.rules {
                if prefix.is_prefix_of(*scope) {
                    return *class;
                }
            }
        }
        Class::Tx
    }
}

fn source_line(line: &Line) -> String {
    let mut text = String::new();
    for span in line {
        match span {
            Span::Seg(_, part) => text.push_str(part),
            Span::Marker(c) => text.push(*c),
            _ => {}
        }
    }
    text
}

fn push_segment(out: &mut Line, class: Class, text: &str) {
    let mut chunk = 0;
    for (at, c) in text.char_indices() {
        if is_marker(c) {
            if chunk < at {
                push_merged(out, Span::Seg(class, text[chunk..at].to_owned()));
            }
            out.push(Span::Marker(c));
            chunk = at + c.len_utf8();
        }
    }
    if chunk < text.len() {
        push_merged(out, Span::Seg(class, text[chunk..].to_owned()));
    }
}

fn push_merged(out: &mut Line, span: Span) {
    if let (Some(Span::Seg(last_class, last)), Span::Seg(class, text)) = (out.last_mut(), &span)
        && last_class == class
    {
        last.push_str(text);
        return;
    }
    out.push(span);
}

enum Stop {
    LongLine,
    Budget,
    Failed,
}

fn highlight_lines(
    engine: &Engine,
    syntax_name: &str,
    sources: &[String],
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<Line>, Stop> {
    let syntax = engine
        .syntaxes
        .find_syntax_by_name(syntax_name)
        .ok_or(Stop::Failed)?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut buffer = String::new();
    let mut out = Vec::with_capacity(sources.len());
    for source in sources {
        if cancel() {
            return Err(Stop::Budget);
        }
        if source.len() > LINE_BYTES_MAX {
            return Err(Stop::LongLine);
        }
        buffer.clear();
        buffer.push_str(source);
        buffer.push('\n');
        let ops = state
            .parse_line(&buffer, &engine.syntaxes)
            .map_err(|_| Stop::Failed)?;
        let mut line: Line = Vec::new();
        for (range, op) in ScopeRangeIterator::new(&ops, &buffer) {
            stack.apply(op).map_err(|_| Stop::Failed)?;
            let start = range.start.min(source.len());
            let end = range.end.min(source.len());
            if start >= end {
                continue;
            }
            let text = source.get(start..end).ok_or(Stop::Failed)?;
            push_segment(&mut line, engine.classify(&stack), text);
        }
        out.push(line);
    }
    Ok(out)
}

fn target(block: &Block) -> Option<(&'static str, &[Line])> {
    match block {
        Block::Code(code) => language(code.lang)
            .and_then(|l| l.syntect)
            .map(|name| (name, code.lines.as_slice())),
        Block::Data(data) => {
            let name = match data.format {
                Format::Json => "JSON",
                Format::Yaml => "YAML",
                Format::Xml => "XML",
                Format::Csv | Format::Tsv => return None,
            };
            Some((name, data.lines.as_slice()))
        }
        _ => None,
    }
}

fn set_lines(block: &mut Block, lines: Vec<Line>, highlighted: bool) {
    match block {
        Block::Code(code) => {
            code.lines = lines;
            code.highlighted = highlighted;
        }
        Block::Data(data) => {
            data.lines = lines;
            data.highlighted = highlighted;
        }
        _ => {}
    }
}

fn span_count(document: &Document) -> usize {
    let lines = |lines: &[Line]| lines.iter().map(Vec::len).sum::<usize>();
    document
        .blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(b) => lines(&b.lines),
            Block::Pre(b) => lines(&b.lines),
            Block::Code(b) => lines(&b.lines),
            Block::Data(b) => lines(&b.lines),
            Block::Log(b) => lines(&b.lines),
            Block::Diff(b) => lines(&b.lines),
            Block::Heading(b) => b.spans.len(),
            Block::List(b) => b.items.iter().map(|item| lines(&item.lines)).sum(),
            Block::Quote(b) => lines(&b.lines),
            Block::Rule(_) => 0,
        })
        .sum()
}

pub fn highlight(document: &mut Document, cancel: &mut dyn FnMut() -> bool) -> Highlight {
    let engine = engine();
    let mut result = Highlight {
        blocks: 0,
        fallback: None,
    };
    let mut bytes = 0usize;
    let mut lines = 0usize;
    let mut spans = span_count(document);
    let mut saved: Vec<(usize, Vec<Line>)> = Vec::new();
    for index in 0..document.blocks.len() {
        let Some((name, current)) = target(&document.blocks[index]) else {
            continue;
        };
        let sources: Vec<String> = current.iter().map(source_line).collect();
        let size: usize = sources.iter().map(|s| s.len() + 1).sum();
        if bytes + size > BYTES_MAX || lines + sources.len() > LINES_MAX {
            result.fallback.get_or_insert(HighlightFallback::Size);
            break;
        }
        let before: usize = current.iter().map(Vec::len).sum();
        match highlight_lines(engine, name, &sources, cancel) {
            Ok(out) => {
                let after: usize = out.iter().map(Vec::len).sum();
                let fits = out.iter().all(|line| line.len() <= LINE_SPANS_MAX)
                    && spans - before + after <= SPANS_MAX;
                if !fits {
                    result.fallback.get_or_insert(HighlightFallback::Size);
                    continue;
                }
                spans = spans - before + after;
                bytes += size;
                lines += sources.len();
                let previous = std::mem::take(match &mut document.blocks[index] {
                    Block::Code(code) => &mut code.lines,
                    Block::Data(data) => &mut data.lines,
                    _ => continue,
                });
                saved.push((index, previous));
                set_lines(&mut document.blocks[index], out, true);
                result.blocks += 1;
            }
            Err(Stop::LongLine) => {
                result.fallback.get_or_insert(HighlightFallback::LongLine);
            }
            Err(Stop::Budget) => {
                result.fallback.get_or_insert(HighlightFallback::Budget);
                break;
            }
            Err(Stop::Failed) => {}
        }
    }
    if result.blocks > 0 && encoded_len(document) > DOCUMENT_JSON_MAX {
        for (index, previous) in saved {
            set_lines(&mut document.blocks[index], previous, false);
        }
        result.blocks = 0;
        result.fallback.get_or_insert(HighlightFallback::Size);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Request, View, analyze};

    fn request<'a>(content: &'a str, view: View, syntax: Option<&'static str>) -> Request<'a> {
        Request {
            content,
            title: "",
            view,
            syntax,
            max_lines: 10_000,
            max_bytes: 1_048_576,
        }
    }

    #[test]
    fn every_language_resolves_in_the_bundled_set() {
        let engine = engine();
        for language in crate::languages() {
            if let Some(name) = language.syntect {
                assert!(
                    engine.syntaxes.find_syntax_by_name(name).is_some(),
                    "{name}"
                );
            }
        }
        for name in ["JSON", "YAML", "XML"] {
            assert!(engine.syntaxes.find_syntax_by_name(name).is_some());
        }
        let count: usize = RULES.iter().map(|(_, p)| p.len()).sum();
        assert_eq!(engine.rules.len(), count);
    }

    #[test]
    fn code_view_lines_are_highlighted_and_markers_kept() {
        let source = "fn main() {\n    let s = \"x\u{202e}\";\n}\n";
        let mut document = analyze(&request(source, View::Code, Some("rust")), &mut || false);
        let result = highlight(&mut document, &mut || false);
        assert_eq!(
            result,
            Highlight {
                blocks: 1,
                fallback: None
            }
        );
        let Block::Code(code) = &document.blocks[0] else {
            panic!("expected a code block");
        };
        assert!(code.highlighted);
        assert_eq!(code.lines[0][0], Span::Seg(Class::Kw, "fn".to_owned()));
        assert!(code.lines[1].contains(&Span::Marker('\u{202e}')));
        assert_eq!(source_line(&code.lines[1]), "    let s = \"x\u{202e}\";");
        assert!(document.validate().is_ok());
    }

    #[test]
    fn long_lines_and_cancellation_fall_back() {
        let long = format!("let x = \"{}\";\n", "a".repeat(LINE_BYTES_MAX + 1));
        let mut document = analyze(&request(&long, View::Code, Some("rust")), &mut || false);
        let result = highlight(&mut document, &mut || false);
        assert_eq!(result.fallback, Some(HighlightFallback::LongLine));
        let mut document = analyze(
            &request("fn x() {}\n", View::Code, Some("rust")),
            &mut || false,
        );
        let result = highlight(&mut document, &mut || true);
        assert_eq!(
            result,
            Highlight {
                blocks: 0,
                fallback: Some(HighlightFallback::Budget)
            }
        );
        assert!(document.validate().is_ok());
    }

    #[test]
    fn plain_text_code_is_not_highlighted() {
        let mut document = analyze(&request("x = 1\n", View::Code, Some("text")), &mut || false);
        assert_eq!(highlight(&mut document, &mut || false).blocks, 0);
    }
}
