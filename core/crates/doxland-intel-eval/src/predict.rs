use std::time::{Duration, Instant};

use doxland_intel::{Dir, Document, Kind, Lang, Request, Script, View, analyze, language};
use serde::Deserialize;

use crate::corpus::BlockType;

pub const RUNS: usize = 3;
pub const PAGE_LINES: u32 = 10_000;
pub const PAGE_BYTES: u32 = 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredictedBlock {
    pub kind: BlockType,
    pub from: usize,
    pub to: usize,
    pub lang: Option<String>,
    pub valid: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prediction {
    pub kind: Option<Kind>,
    pub lang: Option<Lang>,
    pub script: Option<Script>,
    pub dir: Option<Dir>,
    pub code_lang: Option<&'static str>,
    pub blocks: Vec<PredictedBlock>,
    pub degraded: bool,
    pub invariant_failure: Option<String>,
    pub time: Duration,
}

#[derive(Deserialize)]
struct DocJson {
    kind: String,
    lang: String,
    script: String,
    dir: String,
    code_lang: String,
    blocks: Vec<BlockJson>,
    degraded: Option<String>,
}

#[derive(Deserialize)]
struct BlockJson {
    #[serde(rename = "type")]
    kind: String,
    from: usize,
    to: usize,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    valid: Option<bool>,
}

pub fn request<'a>(content: &'a str, title: &'a str) -> Request<'a> {
    Request {
        content,
        title,
        view: View::Auto,
        syntax: None,
        max_lines: PAGE_LINES,
        max_bytes: PAGE_BYTES,
    }
}

pub fn run(content: &str, title: &str) -> (Document, Duration) {
    let req = request(content, title);
    let start = Instant::now();
    let doc = analyze(&req, &mut || false);
    (doc, start.elapsed())
}

pub fn predict(content: &str, title: &str) -> Prediction {
    let (doc, mut time) = run(content, title);
    let json = doc.to_json();
    let mut failure = doc
        .validate()
        .err()
        .map(|e| format!("validate refused {}", e.field));
    for _ in 1..RUNS {
        let (again, t) = run(content, title);
        time = time.min(t);
        if failure.is_none() && again.to_json() != json {
            failure = Some("output differs between runs".to_owned());
        }
    }
    let mut p = decode(&json);
    p.time = time;
    if p.invariant_failure.is_none() {
        p.invariant_failure = failure;
    }
    p
}

pub fn decode(json: &str) -> Prediction {
    let mut p = Prediction {
        kind: None,
        lang: None,
        script: None,
        dir: None,
        code_lang: None,
        blocks: Vec::new(),
        degraded: false,
        invariant_failure: None,
        time: Duration::ZERO,
    };
    let doc: DocJson = match serde_json::from_str(json) {
        Ok(d) => d,
        Err(e) => {
            p.invariant_failure = Some(format!("document JSON unreadable: {e}"));
            return p;
        }
    };
    p.kind = Kind::parse(&doc.kind);
    p.lang = Lang::parse(&doc.lang);
    p.script = Script::parse(&doc.script);
    p.dir = Dir::parse(&doc.dir);
    p.code_lang = language(&doc.code_lang).map(|l| l.id);
    p.degraded = doc.degraded.is_some();
    for b in doc.blocks {
        match BlockType::parse(&b.kind) {
            Some(kind) => p.blocks.push(PredictedBlock {
                kind,
                from: b.from,
                to: b.to,
                lang: b.lang,
                valid: b.valid,
            }),
            None => p.invariant_failure = Some(format!("unknown block type {:?}", b.kind)),
        }
    }
    if p.kind.is_none()
        || p.lang.is_none()
        || p.script.is_none()
        || p.dir.is_none()
        || p.code_lang.is_none()
    {
        p.invariant_failure = Some("top-level value outside its closed list".to_owned());
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_members_it_scores() {
        let json = r#"{"v":1,"engine":1,"view":"auto","kind":"mixed","confidence":88,"lang":"en","lang_confidence":96,
            "script":"Latn","dir":"ltr","code_lang":"python","stats":{},"observations":{},
            "blocks":[{"type":"paragraph","from":1,"to":2,"dir":"ltr","lang":"en","reflow":false,"joins":[],"lines":[]},
                      {"type":"code","from":5,"to":7,"lang":"python","confidence":97,"source":"fence","fence":"python",
                       "highlighted":false,"outline":[],"lines":[]},
                      {"type":"data","from":9,"to":9,"format":"json","valid":false,"error":null,"highlighted":false,"lines":[],"table":null}],
            "shown":{"lines":9,"bytes":236},"truncated":false,"degraded":null}"#;
        let p = decode(json);
        assert_eq!(p.kind, Some(Kind::Mixed));
        assert_eq!(p.lang, Some(Lang::parse("en").unwrap()));
        assert_eq!(p.code_lang, Some("python"));
        assert_eq!(p.blocks.len(), 3);
        assert_eq!(p.blocks[1].lang.as_deref(), Some("python"));
        assert_eq!(p.blocks[2].valid, Some(false));
        assert!(p.invariant_failure.is_none());
        assert!(!p.degraded);
    }

    #[test]
    fn flags_values_outside_the_lists() {
        let json = r#"{"kind":"person","lang":"en","script":"Latn","dir":"ltr","code_lang":"text","blocks":[],"degraded":"size"}"#;
        let p = decode(json);
        assert!(p.kind.is_none());
        assert!(p.invariant_failure.is_some());
        assert!(p.degraded);
        assert!(decode("not json").invariant_failure.is_some());
        let block = r#"{"kind":"text","lang":"en","script":"Latn","dir":"ltr","code_lang":"text","blocks":[{"type":"table","from":1,"to":1}],"degraded":null}"#;
        assert!(decode(block).invariant_failure.is_some());
    }

    #[test]
    fn analyzes_plain_text() {
        let p = predict("a note about the garden\n\nthe second paragraph\n", "notes");
        assert!(p.kind.is_some());
        assert!(p.invariant_failure.is_none(), "{:?}", p.invariant_failure);
    }
}
