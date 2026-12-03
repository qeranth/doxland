mod assemble;
mod comments;
mod data;
mod detect;
mod diff;
mod document;
mod ensemble;
mod features;
#[cfg(feature = "highlight")]
mod highlight;
mod languages;
mod links;
mod logs;
mod markdown;
mod model;
mod natural;
mod outline;
mod pipeline;
mod script;
mod segment;
mod spans;
mod text;
mod types;
#[cfg(feature = "wasm")]
mod wasm;

pub use detect::{Detection, detect_syntax};
pub use document::{
    Block, Code, Data, DataError, DecodeError, Diff, Document, Heading, Item, Levels, Line, Link,
    List, Log, Observations, OutlineEntry, Paragraph, Pre, Quote, Rule, Shown, Span, Stats,
    Summary, Table,
};
#[cfg(feature = "highlight")]
pub use highlight::{Highlight, highlight};
pub use languages::{Language, language, languages, search_config, title_hint};
pub use types::{
    Class, CodeSource, Degraded, Delimiter, Dir, ErrorCode, Format, HighlightFallback, Join, Kind,
    Lang, Level, LineEndings, Op, OutlineKind, Role, Script, Source, View,
};

pub const SCHEMA: u16 = 1;
pub const ENGINE: u16 = 3;
pub(crate) const ENGINE_MIN: u16 = 1;

pub mod limits {
    pub const ANALYSIS_BYTES: usize = 262_144;
    pub const ANALYSIS_LINES: usize = 10_000;
    pub const SHOWN_LINES_MAX: u32 = 10_000;
    pub const SHOWN_BYTES_MAX: u32 = 1_048_576;
    pub const BLOCKS_MAX: usize = 2_000;
    pub const SPANS_MAX: usize = 100_000;
    pub const LINE_SPANS_MAX: usize = 256;
    pub const LINKS_MAX: usize = 5_000;
    pub const LINE_LINKS_MAX: usize = 64;
    pub const URL_BYTES_MAX: usize = 2_048;
    pub const OUTLINE_MAX: usize = 200;
    pub const PREVIEW_ROWS_MAX: usize = 50;
    pub const PREVIEW_COLUMNS_MAX: usize = 20;
    pub const PREVIEW_CELL_CHARS_MAX: usize = 200;
    pub const LIST_ITEMS_MAX: usize = 1_000;
    pub const DOCUMENT_JSON_MAX: usize = 4_194_304;
    pub const CONTENT_BYTES_MAX: usize = 2_097_152;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    pub content: &'a str,
    pub title: &'a str,
    pub view: View,
    pub syntax: Option<&'a str>,
    pub max_lines: u32,
    pub max_bytes: u32,
}

pub fn analyze(request: &Request<'_>, cancel: &mut dyn FnMut() -> bool) -> Document {
    pipeline::analyze(request, cancel)
}

pub fn plain(request: &Request<'_>) -> Document {
    pipeline::plain(request)
}

pub fn summarize(content: &str, title: &str, cancel: &mut dyn FnMut() -> bool) -> Summary {
    pipeline::summarize(content, title, cancel)
}
