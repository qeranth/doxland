mod json;
mod validate;

use serde::{Deserialize, Serialize};

use crate::types::{
    Class, CodeSource, Degraded, Delimiter, Dir, ErrorCode, Format, Join, Kind, Lang, Level,
    LineEndings, Op, OutlineKind, Role, Script, View,
};

pub use json::DecodeError;
pub(crate) use json::encoded_len;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub bytes: u32,
    pub chars: u32,
    pub words: u32,
    pub lines: u32,
    pub cjk_chars: u32,
    pub reading_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observations {
    pub bom: bool,
    pub line_endings: LineEndings,
    pub final_newline: bool,
    pub tabs: u32,
    pub trailing_spaces: u32,
    pub invisible: u32,
    #[serde(deserialize_with = "json::required")]
    pub invisible_line: Option<u32>,
    pub bidi: u32,
    #[serde(deserialize_with = "json::required")]
    pub bidi_line: Option<u32>,
    pub controls: u32,
    #[serde(deserialize_with = "json::required")]
    pub controls_line: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    pub lines: u32,
    pub bytes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub source: String,
    pub href: String,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Link(Box<Link>),
    Marker(char),
    Em(String),
    Strong(String),
    StrongEm(String),
    Code(String),
    Seg(Class, String),
    Ts(String),
    Lv(String, Level),
}

pub type Line = Vec<Span>;
pub type LanguageId = &'static str;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paragraph {
    pub from: u32,
    pub to: u32,
    pub dir: Dir,
    #[serde(deserialize_with = "json::required")]
    pub lang: Option<Lang>,
    pub reflow: bool,
    pub joins: Vec<Join>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pre {
    pub from: u32,
    pub to: u32,
    pub role: Role,
    pub dir: Dir,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineEntry {
    pub kind: OutlineKind,
    pub name: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Code {
    pub from: u32,
    pub to: u32,
    #[serde(with = "json::language_id")]
    pub lang: LanguageId,
    pub confidence: u8,
    pub source: CodeSource,
    #[serde(deserialize_with = "json::required")]
    pub fence: Option<String>,
    pub highlighted: bool,
    pub outline: Vec<OutlineEntry>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataError {
    pub line: u32,
    pub column: u32,
    pub code: ErrorCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub delimiter: Delimiter,
    pub header: bool,
    pub columns: u32,
    pub rows: u32,
    #[serde(deserialize_with = "json::required")]
    pub head: Option<Vec<String>>,
    pub body: Vec<Vec<String>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub from: u32,
    pub to: u32,
    pub format: Format,
    pub valid: bool,
    #[serde(deserialize_with = "json::required")]
    pub error: Option<DataError>,
    pub highlighted: bool,
    pub lines: Vec<Line>,
    #[serde(deserialize_with = "json::required")]
    pub table: Option<Table>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    pub trace: u32,
    pub debug: u32,
    pub info: u32,
    pub notice: u32,
    pub warn: u32,
    pub error: u32,
    pub fatal: u32,
}

impl Levels {
    pub fn count(&mut self, level: Level) {
        let slot = match level {
            Level::Trace => &mut self.trace,
            Level::Debug => &mut self.debug,
            Level::Info => &mut self.info,
            Level::Notice => &mut self.notice,
            Level::Warn => &mut self.warn,
            Level::Error => &mut self.error,
            Level::Fatal => &mut self.fatal,
        };
        *slot = slot.saturating_add(1);
    }

    pub fn total(&self) -> u64 {
        [
            self.trace,
            self.debug,
            self.info,
            self.notice,
            self.warn,
            self.error,
            self.fatal,
        ]
        .iter()
        .map(|n| u64::from(*n))
        .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub from: u32,
    pub to: u32,
    pub levels: Levels,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diff {
    pub from: u32,
    pub to: u32,
    pub files: u32,
    pub hunks: u32,
    pub added: u32,
    pub removed: u32,
    pub valid: bool,
    pub ops: Vec<Op>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heading {
    pub from: u32,
    pub to: u32,
    pub level: u8,
    pub dir: Dir,
    #[serde(deserialize_with = "json::required")]
    pub lang: Option<Lang>,
    pub spans: Line,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub from: u32,
    pub to: u32,
    pub depth: u8,
    #[serde(deserialize_with = "json::required")]
    pub task: Option<bool>,
    pub dir: Dir,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub from: u32,
    pub to: u32,
    pub ordered: bool,
    #[serde(deserialize_with = "json::required")]
    pub start: Option<u32>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quote {
    pub from: u32,
    pub to: u32,
    pub depth: u8,
    pub dir: Dir,
    #[serde(deserialize_with = "json::required")]
    pub lang: Option<Lang>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub from: u32,
    pub to: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Paragraph(Paragraph),
    Pre(Pre),
    Code(Code),
    Data(Data),
    Log(Log),
    Diff(Diff),
    Heading(Heading),
    List(List),
    Quote(Quote),
    Rule(Rule),
}

impl Block {
    pub fn from(&self) -> u32 {
        match self {
            Block::Paragraph(b) => b.from,
            Block::Pre(b) => b.from,
            Block::Code(b) => b.from,
            Block::Data(b) => b.from,
            Block::Log(b) => b.from,
            Block::Diff(b) => b.from,
            Block::Heading(b) => b.from,
            Block::List(b) => b.from,
            Block::Quote(b) => b.from,
            Block::Rule(b) => b.from,
        }
    }

    pub fn to(&self) -> u32 {
        match self {
            Block::Paragraph(b) => b.to,
            Block::Pre(b) => b.to,
            Block::Code(b) => b.to,
            Block::Data(b) => b.to,
            Block::Log(b) => b.to,
            Block::Diff(b) => b.to,
            Block::Heading(b) => b.to,
            Block::List(b) => b.to,
            Block::Quote(b) => b.to,
            Block::Rule(b) => b.to,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Block::Paragraph(_) => "paragraph",
            Block::Pre(_) => "pre",
            Block::Code(_) => "code",
            Block::Data(_) => "data",
            Block::Log(_) => "log",
            Block::Diff(_) => "diff",
            Block::Heading(_) => "heading",
            Block::List(_) => "list",
            Block::Quote(_) => "quote",
            Block::Rule(_) => "rule",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub v: u16,
    pub engine: u16,
    pub view: View,
    pub kind: Kind,
    pub confidence: u8,
    pub lang: Lang,
    pub lang_confidence: u8,
    pub script: Script,
    pub dir: Dir,
    #[serde(with = "json::language_id")]
    pub code_lang: LanguageId,
    pub stats: Stats,
    pub observations: Observations,
    pub blocks: Vec<Block>,
    pub shown: Shown,
    pub truncated: bool,
    #[serde(deserialize_with = "json::required")]
    pub degraded: Option<Degraded>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub kind: Kind,
    pub confidence: u8,
    pub lang: Lang,
    pub lang_confidence: u8,
    pub script: Script,
    pub dir: Dir,
    pub code_lang: &'static str,
    pub stats: Stats,
    pub observations: Observations,
    pub degraded: Option<Degraded>,
}

impl Document {
    pub fn summary(&self) -> Summary {
        Summary {
            kind: self.kind,
            confidence: self.confidence,
            lang: self.lang,
            lang_confidence: self.lang_confidence,
            script: self.script,
            dir: self.dir,
            code_lang: self.code_lang,
            stats: self.stats,
            observations: self.observations,
            degraded: self.degraded,
        }
    }

    pub fn to_json(&self) -> String {
        json::encode(self)
    }

    pub fn from_json(json: &str) -> Result<Document, DecodeError> {
        json::decode(json)
    }

    pub fn validate(&self) -> Result<(), DecodeError> {
        validate::document(self)
    }
}
