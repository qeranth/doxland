use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use doxland_intel::{Dir, Kind, Lang, language};
use serde::Deserialize;

use crate::Failure;

pub const FILE_BYTES_MAX: u64 = 262_144;
pub const CORPUS_BYTES_MAX: u64 = 25_165_824;
pub const PATH_CHARS_MAX: usize = 160;
pub const TITLE_CHARS_MAX: usize = 120;
pub const LICENCES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "CC0-1.0",
    "CC-BY-4.0",
    "Unlicense",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Dev,
    HeldOut,
    Adversarial,
}

impl Split {
    pub fn parse(text: &str) -> Option<Split> {
        [Split::Dev, Split::HeldOut, Split::Adversarial]
            .into_iter()
            .find(|s| s.as_str() == text)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Split::Dev => "dev",
            Split::HeldOut => "held-out",
            Split::Adversarial => "adversarial",
        }
    }

    pub fn min_samples(self) -> usize {
        match self {
            Split::Dev => 600,
            Split::HeldOut => 360,
            Split::Adversarial => 250,
        }
    }

    pub fn references(self) -> &'static [&'static str] {
        match self {
            Split::Dev => &[],
            Split::HeldOut => &["dev"],
            Split::Adversarial => &["dev", "held-out"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockType {
    Paragraph,
    Pre,
    Code,
    Data,
    Log,
    Diff,
    Heading,
    List,
    Quote,
    Rule,
}

impl BlockType {
    pub const ALL: [BlockType; 10] = [
        BlockType::Paragraph,
        BlockType::Pre,
        BlockType::Code,
        BlockType::Data,
        BlockType::Log,
        BlockType::Diff,
        BlockType::Heading,
        BlockType::List,
        BlockType::Quote,
        BlockType::Rule,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BlockType::Paragraph => "paragraph",
            BlockType::Pre => "pre",
            BlockType::Code => "code",
            BlockType::Data => "data",
            BlockType::Log => "log",
            BlockType::Diff => "diff",
            BlockType::Heading => "heading",
            BlockType::List => "list",
            BlockType::Quote => "quote",
            BlockType::Rule => "rule",
        }
    }

    pub fn parse(text: &str) -> Option<BlockType> {
        BlockType::ALL.into_iter().find(|t| t.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedBlock {
    pub kind: BlockType,
    pub from: usize,
    pub to: usize,
    pub lang: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub file: String,
    pub title: String,
    pub kind: Kind,
    pub lang: Lang,
    pub dir: Dir,
    pub code_lang: Option<&'static str>,
    pub clear: bool,
    pub blocks: Vec<ExpectedBlock>,
    pub valid: Option<bool>,
    pub content: String,
}

impl Sample {
    pub fn letters(&self) -> usize {
        self.content.chars().filter(|c| c.is_alphabetic()).count()
    }

    pub fn lines(&self) -> Vec<&str> {
        self.content
            .strip_prefix('\u{feff}')
            .unwrap_or(&self.content)
            .split('\n')
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct Corpus {
    pub dir: PathBuf,
    pub split: Split,
    pub engine: u32,
    pub samples: Vec<Sample>,
    pub bytes: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    split: String,
    engine: u32,
    samples: Vec<RawSample>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSample {
    file: String,
    title: String,
    kind: String,
    lang: String,
    dir: String,
    code_lang: Option<String>,
    clear: bool,
    #[serde(default)]
    blocks: Option<Vec<RawBlock>>,
    source: RawSource,
    #[serde(default)]
    syntax: Option<String>,
    #[serde(default)]
    valid: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawBlock {
    Plain(String, usize, usize),
    Code(String, usize, usize, String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Licence {
    license: String,
    origin: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawSource {
    Agent(String),
    Licensed(Licence),
}

pub fn load(dir: &Path) -> Result<Corpus, Failure> {
    let manifest_path = dir.join("manifest.json");
    let text = read_bounded(&manifest_path, 16 * 1_048_576)?;
    let raw: RawManifest = serde_json::from_str(&text).map_err(|e| {
        Failure::new(format!(
            "{}: malformed manifest: {e}",
            manifest_path.display()
        ))
    })?;
    let split = Split::parse(&raw.split).ok_or_else(|| {
        Failure::new(format!(
            "manifest split {:?} is not dev, held-out or adversarial",
            raw.split
        ))
    })?;
    if raw.engine == 0 || raw.engine > u32::from(u16::MAX) {
        return Err(Failure::new("manifest engine must be 1 to 65535"));
    }
    let mut seen = HashSet::new();
    let mut samples = Vec::with_capacity(raw.samples.len());
    let mut bytes = 0u64;
    for (index, s) in raw.samples.into_iter().enumerate() {
        let sample = validate(dir, s)
            .map_err(|e| Failure::new(format!("manifest sample {index}: {}", e.0)))?;
        if !seen.insert(sample.file.clone()) {
            return Err(Failure::new(format!(
                "manifest sample {index}: duplicate file {}",
                sample.file
            )));
        }
        bytes += sample.content.len() as u64;
        if bytes > CORPUS_BYTES_MAX {
            return Err(Failure::new("corpus is larger than 24 MiB"));
        }
        samples.push(sample);
    }
    Ok(Corpus {
        dir: dir.to_path_buf(),
        split,
        engine: raw.engine,
        samples,
        bytes,
    })
}

fn validate(dir: &Path, s: RawSample) -> Result<Sample, Failure> {
    check_path(&s.file)?;
    if s.title.chars().count() > TITLE_CHARS_MAX {
        return Err(Failure::new("title longer than 120 characters"));
    }
    let kind =
        Kind::parse(&s.kind).ok_or_else(|| Failure::new(format!("unknown kind {:?}", s.kind)))?;
    let lang =
        Lang::parse(&s.lang).ok_or_else(|| Failure::new(format!("unknown lang {:?}", s.lang)))?;
    let dir_label =
        Dir::parse(&s.dir).ok_or_else(|| Failure::new(format!("unknown dir {:?}", s.dir)))?;
    let code_lang = s.code_lang.as_deref().map(language_id).transpose()?;
    if s.clear && kind != Kind::Code {
        return Err(Failure::new("clear is only allowed on kind code"));
    }
    if s.valid.is_some() && kind != Kind::Data {
        return Err(Failure::new("valid is only allowed on kind data"));
    }
    if let Some(syntax) = s.syntax.as_deref() {
        language_id(syntax)?;
    }
    check_source(&s.source)?;
    let content = read_sample(dir, &s.file)?;
    let line_count = content
        .strip_prefix('\u{feff}')
        .unwrap_or(&content)
        .split('\n')
        .count();
    let mut blocks = Vec::new();
    for raw in s.blocks.unwrap_or_default() {
        let (name, from, to, lang) = match raw {
            RawBlock::Plain(name, from, to) => (name, from, to, None),
            RawBlock::Code(name, from, to, lang) => (name, from, to, Some(lang)),
        };
        let kind = BlockType::parse(&name)
            .ok_or_else(|| Failure::new(format!("unknown block type {name:?}")))?;
        if from == 0 || from > to || to > line_count {
            return Err(Failure::new(format!(
                "block {name} {from}..{to} outside 1..{line_count}"
            )));
        }
        let lang = match lang {
            Some(l) if kind == BlockType::Code => Some(language_id(&l)?),
            Some(_) => {
                return Err(Failure::new(
                    "a block language is only allowed on code blocks",
                ));
            }
            None => None,
        };
        blocks.push(ExpectedBlock {
            kind,
            from,
            to,
            lang,
        });
    }
    Ok(Sample {
        file: s.file,
        title: s.title,
        kind,
        lang,
        dir: dir_label,
        code_lang,
        clear: s.clear,
        blocks,
        valid: s.valid,
        content,
    })
}

fn language_id(id: &str) -> Result<&'static str, Failure> {
    language(id)
        .map(|l| l.id)
        .ok_or_else(|| Failure::new(format!("unknown language id {id:?}")))
}

pub fn check_path(file: &str) -> Result<(), Failure> {
    let ok = !file.is_empty()
        && file.len() <= PATH_CHARS_MAX
        && file
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"/._-".contains(&b))
        && !file.starts_with('/')
        && file
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && file != "manifest.json";
    if ok {
        Ok(())
    } else {
        Err(Failure::new(format!("invalid file path {file:?}")))
    }
}

fn check_source(source: &RawSource) -> Result<(), Failure> {
    match source {
        RawSource::Agent(s) if s == "agent" => Ok(()),
        RawSource::Agent(s) => Err(Failure::new(format!("unknown source {s:?}"))),
        RawSource::Licensed(l)
            if LICENCES.contains(&l.license.as_str()) && l.origin.starts_with("https://") =>
        {
            Ok(())
        }
        RawSource::Licensed(l) => Err(Failure::new(format!(
            "licence {:?} or origin not allowed",
            l.license
        ))),
    }
}

fn read_sample(dir: &Path, file: &str) -> Result<String, Failure> {
    let path = dir.join(file);
    let meta = fs::symlink_metadata(&path).map_err(|e| Failure::new(format!("{file}: {e}")))?;
    if !meta.file_type().is_file() {
        return Err(Failure::new(format!("{file}: not a regular file")));
    }
    if meta.len() > FILE_BYTES_MAX {
        return Err(Failure::new(format!("{file}: larger than 256 KiB")));
    }
    read_bounded(&path, FILE_BYTES_MAX)
}

pub fn read_bounded(path: &Path, max: u64) -> Result<String, Failure> {
    let bytes = fs::read(path).map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
    if bytes.len() as u64 > max {
        return Err(Failure::new(format!("{}: too large", path.display())));
    }
    String::from_utf8(bytes).map_err(|_| Failure::new(format!("{}: not UTF-8", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_the_manifest_grammar() {
        for ok in ["text/en/notes-01.txt", "a.txt", "detect/pt-br/07.txt"] {
            assert!(check_path(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/abs.txt",
            "../x.txt",
            "a/../b.txt",
            "a//b.txt",
            "A.txt",
            "a b.txt",
            "a\\b",
            "manifest.json",
            "./a.txt",
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(check_path(&"a".repeat(161)).is_err());
    }

    #[test]
    fn splits_round_trip_and_name_their_references() {
        for s in [Split::Dev, Split::HeldOut, Split::Adversarial] {
            assert_eq!(Split::parse(s.as_str()), Some(s));
        }
        assert_eq!(Split::parse("test"), None);
        assert!(Split::Dev.references().is_empty());
        assert_eq!(Split::Adversarial.references(), ["dev", "held-out"]);
    }

    #[test]
    fn block_types_round_trip() {
        for t in BlockType::ALL {
            assert_eq!(BlockType::parse(t.as_str()), Some(t));
        }
        assert_eq!(BlockType::parse("table"), None);
    }

    #[test]
    fn sources_are_checked() {
        assert!(check_source(&RawSource::Agent("agent".into())).is_ok());
        assert!(check_source(&RawSource::Agent("scraped".into())).is_err());
        let ok = Licence {
            license: "MIT".into(),
            origin: "https://example.org/x".into(),
        };
        assert!(check_source(&RawSource::Licensed(ok)).is_ok());
        let bad = Licence {
            license: "GPL-3.0".into(),
            origin: "https://example.org/x".into(),
        };
        assert!(check_source(&RawSource::Licensed(bad)).is_err());
        let plain = Licence {
            license: "MIT".into(),
            origin: "http://example.org/x".into(),
        };
        assert!(check_source(&RawSource::Licensed(plain)).is_err());
    }
}
