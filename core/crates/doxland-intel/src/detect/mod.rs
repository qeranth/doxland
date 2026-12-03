mod exp;
pub(crate) mod keywords;
pub(crate) mod model;
mod modeline;
mod shebang;
pub(crate) mod structure;
pub(crate) mod table;

use crate::types::Source;

pub(crate) const MAX_BYTES: usize = 65_536;
pub(crate) const MAX_LINES: usize = 2_000;
const TEXT: &str = "text";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detection {
    pub syntax: &'static str,
    pub confidence: u8,
    pub source: Source,
}

impl Detection {
    pub fn detected(&self) -> bool {
        self.source != Source::Fallback
    }
}

pub(crate) fn prefix(content: &str) -> &str {
    let bounded = crate::text::cut(content, MAX_BYTES);
    match bounded.match_indices('\n').nth(MAX_LINES - 1) {
        Some((at, _)) => &bounded[..at],
        None => bounded,
    }
}

fn found(syntax: &'static str, confidence: u8, source: Source) -> Detection {
    Detection {
        syntax,
        confidence,
        source,
    }
}

pub(crate) fn shebang(first_line: &str) -> Option<&'static str> {
    shebang::detect(first_line.strip_prefix('\u{feff}').unwrap_or(first_line))
}

pub(crate) fn modeline(lines: &[&str]) -> Option<&'static str> {
    modeline::detect(lines)
}

pub fn detect_syntax(title: &str, content: &str) -> Detection {
    let text = prefix(content);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let first = lines.first().copied().unwrap_or("");
    if let Some(syntax) = shebang(first) {
        return found(syntax, 100, Source::Shebang);
    }
    if let Some(syntax) = modeline::detect(&lines) {
        return found(syntax, 100, Source::Modeline);
    }
    if let Some((syntax, confidence)) = structure::detect(text, &lines) {
        return found(syntax, confidence, Source::Structure);
    }
    match model::classify(title, text, &lines) {
        model::Verdict::Model(syntax, confidence) => found(syntax, confidence, Source::Model),
        model::Verdict::Filename(syntax) => found(syntax, model::HINT_CONFIDENCE, Source::Filename),
        model::Verdict::Fallback(confidence) => found(TEXT, confidence, Source::Fallback),
    }
}

#[cfg(test)]
mod tests;
