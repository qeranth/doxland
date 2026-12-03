use serde::Serialize;
use wasm_bindgen::prelude::wasm_bindgen;

use crate::limits::{SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use crate::{ENGINE, Request, View, analyze, detect_syntax, language};

#[derive(Serialize)]
struct DetectionJson {
    syntax: &'static str,
    confidence: u8,
    source: &'static str,
}

#[wasm_bindgen]
pub fn analyze_json(
    content: &str,
    title: &str,
    syntax: &str,
    view: &str,
    highlight: bool,
) -> String {
    let request = Request {
        content,
        title,
        view: View::parse(view).unwrap_or(View::Auto),
        syntax: language(syntax).map(|l| l.id),
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    };
    let mut document = analyze(&request, &mut || false);
    if highlight {
        crate::highlight(&mut document, &mut || false);
    }
    document.to_json()
}

#[wasm_bindgen]
pub fn detect_syntax_json(title: &str, content: &str) -> String {
    let detection = detect_syntax(title, content);
    serde_json::to_string(&DetectionJson {
        syntax: detection.syntax,
        confidence: detection.confidence,
        source: detection.source.as_str(),
    })
    .unwrap_or_default()
}

#[wasm_bindgen]
pub fn engine_version() -> u32 {
    u32::from(ENGINE)
}
