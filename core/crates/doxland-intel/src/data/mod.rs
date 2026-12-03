pub(crate) mod csv;
pub(crate) mod json;
pub(crate) mod xml;
pub(crate) mod yaml;

use crate::document::DataError;
use crate::text::to_u32;
use crate::types::{Delimiter, ErrorCode, Format};

const SNIFF_LINES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fault {
    pub(crate) offset: usize,
    pub(crate) code: ErrorCode,
}

pub(crate) fn position(text: &str, offset: usize) -> (usize, u32) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let mut line = before.bytes().filter(|b| *b == b'\n').count();
    let mut line_start = before.rfind('\n').map_or(0, |at| at + 1);
    if offset == text.len() && text.ends_with('\n') && line > 0 {
        line -= 1;
        line_start = text[..text.len() - 1].rfind('\n').map_or(0, |at| at + 1);
        let column = text[line_start..text.len() - 1]
            .strip_suffix('\r')
            .unwrap_or(&text[line_start..text.len() - 1])
            .chars()
            .count();
        return (line, to_u32(column + 1));
    }
    let column = text[line_start..offset].chars().count();
    (line, to_u32(column + 1))
}

pub(crate) fn error(text: &str, fault: Fault, first_line: u32) -> DataError {
    let (line, column) = position(text, fault.offset);
    DataError {
        line: first_line.saturating_add(to_u32(line)),
        column,
        code: fault.code,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Detected {
    pub(crate) format: Format,
    pub(crate) error: Option<DataError>,
    pub(crate) confidence: u8,
    pub(crate) csv: Option<csv::Csv>,
}

fn first_byte(text: &str) -> Option<u8> {
    text.bytes().find(|b| !b.is_ascii_whitespace())
}

fn comment_line(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("//") || t.starts_with("/*") || t.starts_with('#')
}

fn json_shape(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || comment_line(t) {
        return true;
    }
    let starts = t.starts_with(['{', '}', '[', ']', '"', '-'])
        || t.as_bytes()[0].is_ascii_digit()
        || ["true", "false", "null"].iter().any(|w| t.starts_with(w));
    let ends = t.ends_with(['{', '[', ',', '}', ']', '"', 'e', 'l'])
        || t.as_bytes().last().is_some_and(u8::is_ascii_digit);
    starts && ends
}

fn json_start(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !comment_line(l))
        .is_some_and(|l| l.starts_with(['{', '[']))
}

fn first_element(text: &str) -> Option<&str> {
    let mut rest = text.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("<?") {
            rest = after.split_once("?>")?.1.trim_start();
        } else if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->")?.1.trim_start();
        } else if let Some(after) = rest.strip_prefix("<!") {
            rest = after.split_once('>')?.1.trim_start();
        } else {
            let body = rest.strip_prefix('<')?;
            let end = body
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap_or(body.len());
            return (end > 0).then(|| &body[..end]);
        }
    }
}

fn share_at_least(part: usize, whole: usize, percent: usize) -> bool {
    whole > 0 && part * 100 >= whole * percent
}

fn whole_json(text: &str) -> Option<Detected> {
    match json::check(text) {
        Ok(json::Root::Object | json::Root::Array) => Some(Detected {
            format: Format::Json,
            error: None,
            confidence: 99,
            csv: None,
        }),
        Ok(json::Root::Scalar) => None,
        Err(fault) => {
            let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            let shaped = lines.iter().filter(|l| json_shape(l)).count();
            let mut start = 0;
            let mut first_line = (0, text.len());
            for line in text.split_inclusive('\n') {
                let content = line.trim();
                if !content.is_empty() && !comment_line(content) {
                    first_line = (start, start + line.len());
                    break;
                }
                start += line.len();
            }
            let deep = !(first_line.0..first_line.1).contains(&fault.offset);
            (deep && lines.len() >= 3 && share_at_least(shaped, lines.len(), 90)).then(|| {
                Detected {
                    format: Format::Json,
                    error: Some(error(text, fault, 1)),
                    confidence: 80,
                    csv: None,
                }
            })
        }
    }
}

fn whole_xml(text: &str) -> Option<Detected> {
    let head = text.trim_start();
    match xml::check(text) {
        Ok(info) if info.html_root && !info.declaration => None,
        Ok(info) if info.declaration || info.root_children >= 1 => Some(Detected {
            format: Format::Xml,
            error: None,
            confidence: if info.declaration { 98 } else { 90 },
            csv: None,
        }),
        Ok(_) => None,
        Err(fault) => {
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            let tagged = lines.iter().filter(|l| l.starts_with('<')).count();
            let html = first_element(text).is_none_or(xml::html_element);
            let structured = !html && lines.len() >= 3 && share_at_least(tagged, lines.len(), 90);
            (head.starts_with("<?xml") || structured).then(|| Detected {
                format: Format::Xml,
                error: Some(error(text, fault, 1)),
                confidence: if head.starts_with("<?xml") { 85 } else { 70 },
                csv: None,
            })
        }
    }
}

pub(crate) fn csv_confidence(table: &csv::Csv) -> u8 {
    let mut score: i32 = 55;
    if table.header {
        score += 15;
    }
    score += 8 * i32::try_from(table.numeric_columns.min(3)).unwrap_or(0);
    if table.quoted > 0 {
        score += 5;
    }
    score += i32::try_from(table.records.min(20)).unwrap_or(0);
    if table.delimiter == Delimiter::Tab {
        score += 5;
    }
    let words = i32::try_from(table.words_per_cell_x10.min(100)).unwrap_or(100);
    if words > 25 {
        score -= (words - 25) * 2;
    }
    if !table.header && table.numeric_columns == 0 {
        score -= 20;
    }
    score -= 30 * i32::try_from(table.empty_columns.min(2)).unwrap_or(2);
    let cells = i32::try_from(table.records.max(1) * table.columns.max(1)).unwrap_or(i32::MAX);
    score -= 60
        * i32::try_from(table.code_cells)
            .unwrap_or(i32::MAX)
            .min(cells)
        / cells;
    u8::try_from(score.clamp(0, 100)).unwrap_or(0)
}

fn thousands(text: &str) -> bool {
    let mut commas = 0usize;
    let mut grouped = 0usize;
    for line in text.lines().take(SNIFF_LINES) {
        let bytes = line.as_bytes();
        for (at, b) in bytes.iter().enumerate() {
            if *b != b',' {
                continue;
            }
            commas += 1;
            let before = at > 0 && bytes[at - 1].is_ascii_digit();
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let after = bytes.get(at + 1 + digits);
            if before && digits == 3 && !after.is_some_and(u8::is_ascii_alphanumeric) {
                grouped += 1;
            }
        }
    }
    commas > 0 && grouped * 2 >= commas
}

fn delimited_everywhere(text: &str, delimiter: Delimiter) -> bool {
    let needle = match delimiter {
        Delimiter::Comma => ',',
        Delimiter::Semicolon => ';',
        Delimiter::Tab => '\t',
        Delimiter::Pipe => '|',
    };
    text.lines()
        .take(SNIFF_LINES)
        .filter(|line| !line.trim().is_empty())
        .all(|line| line.contains(needle))
}

fn some_delimiter_everywhere(text: &str) -> bool {
    text.lines()
        .take(SNIFF_LINES)
        .filter(|line| !line.trim().is_empty())
        .all(|line| {
            line.bytes()
                .any(|b| matches!(b, b',' | b';' | b'\t' | b'|'))
        })
}

fn whole_csv(text: &str) -> Option<Detected> {
    if !some_delimiter_everywhere(text) {
        return None;
    }
    let delimiter = csv::sniff(text)?;
    if !delimited_everywhere(text, delimiter) {
        return None;
    }
    if delimiter == Delimiter::Comma && thousands(text) {
        return None;
    }
    let table = csv::parse(text, delimiter);
    if table.records < 3
        || table.columns < 2
        || table.single_field > 0
        || !share_at_least(table.consistent, table.records, 95)
    {
        return None;
    }
    let format = if delimiter == Delimiter::Tab {
        Format::Tsv
    } else {
        Format::Csv
    };
    let confidence = csv_confidence(&table);
    (confidence >= 60).then(|| Detected {
        format,
        error: table.fault.map(|fault| error(text, fault, 1)),
        confidence,
        csv: Some(table),
    })
}

fn whole_yaml(text: &str) -> Option<Detected> {
    if text
        .lines()
        .take(SNIFF_LINES)
        .any(|l| l.starts_with("+++ ") || l.starts_with("@@ ") || l.starts_with("diff --git "))
    {
        return None;
    }
    let (shape, fault) = yaml::check(text)?;
    let qualifies = (shape.doc_start || (shape.keys >= 2 && shape.keys + shape.items >= 5))
        && share_at_least(shape.structural, shape.nonblank, 80);
    if !qualifies {
        return None;
    }
    let mut score: i32 = 50;
    if shape.doc_start {
        score += 25;
    }
    if shape.nested > 0 {
        score += 15;
    }
    if shape.items > 0 {
        score += 5;
    }
    score += 2 * i32::try_from(shape.typed_values.min(10)).unwrap_or(0);
    let spaced = i32::try_from(shape.spaced_keys).unwrap_or(i32::MAX);
    let keys = i32::try_from(shape.keys.max(1)).unwrap_or(1);
    score -= 40 * spaced / keys;
    if shape.nested == 0 && shape.items == 0 && !shape.doc_start {
        score -= 25;
    }
    Some(Detected {
        format: Format::Yaml,
        error: fault.map(|fault| error(text, fault, 1)),
        confidence: u8::try_from(score.clamp(0, 100)).unwrap_or(0),
        csv: None,
    })
}

pub(crate) fn whole(text: &str) -> Option<Detected> {
    if json_start(text) {
        return whole_json(text).or_else(|| whole_yaml(text));
    }
    match first_byte(text)? {
        b'<' => whole_xml(text),
        _ => whole_csv(text).or_else(|| whole_yaml(text)),
    }
}

pub(crate) fn region(text: &str, lines: usize) -> Option<Detected> {
    match first_byte(text)? {
        b'{' | b'[' => match json::check(text) {
            Ok(json::Root::Object | json::Root::Array) => Some(Detected {
                format: Format::Json,
                error: None,
                confidence: 95,
                csv: None,
            }),
            _ => None,
        },
        b'<' => match xml::check(text) {
            Ok(info) if info.declaration || (!info.html_root && info.elements >= 2) => {
                Some(Detected {
                    format: Format::Xml,
                    error: None,
                    confidence: if info.declaration { 95 } else { 80 },
                    csv: None,
                })
            }
            _ => None,
        },
        _ if lines >= 3 => {
            let detected = whole_csv(text)?;
            (detected.error.is_none()).then_some(detected)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_lines_and_scalar_columns() {
        let text = "ab\ncdé\nf";
        assert_eq!(position(text, 0), (0, 1));
        assert_eq!(position(text, 3), (1, 1));
        assert_eq!(position(text, 7), (1, 4));
        assert_eq!(position(text, text.len()), (2, 2));
        assert_eq!(position("ab\n", 3), (0, 3));
        assert_eq!(position("ab\r\n", 4), (0, 3));
        assert_eq!(position("", 0), (0, 1));
    }

    #[test]
    fn whole_documents_are_recognised() {
        let json = whole("{\n  \"a\": [1, 2],\n  \"b\": true\n}\n").unwrap();
        assert_eq!((json.format, json.error), (Format::Json, None));
        let broken = whole("{\n  \"a\": 1,\n  \"b\": 2,\n}\n").unwrap();
        assert_eq!(broken.format, Format::Json);
        assert_eq!(
            broken.error,
            Some(DataError {
                line: 4,
                column: 1,
                code: ErrorCode::UnexpectedCharacter
            })
        );
        assert!(whole("{ not json at all, just braces\nand words\n").is_none());
        let xml = whole("<?xml version=\"1.0\"?>\n<a><b/></a>\n").unwrap();
        assert_eq!(xml.format, Format::Xml);
        assert!(whole("<html><body><p>x</p></body></html>").is_none());
        let csv = whole("name,qty\napple,3\npear,4\n").unwrap();
        assert_eq!(csv.format, Format::Csv);
        assert!(csv.confidence >= 60);
        let tsv = whole("a\tb\n1\t2\n3\t4\n").unwrap();
        assert_eq!(tsv.format, Format::Tsv);
        assert!(whole("hello, world\nthis is, a letter\n").is_none());
        let yaml = whole("---\nname: x\nitems:\n  - a\n  - b\n").unwrap();
        assert_eq!(yaml.format, Format::Yaml);
        assert!(yaml.confidence >= 60);
    }

    #[test]
    fn colon_lists_are_weak_yaml() {
        let list = whole("Name: Ada\nDay: Monday\nTime: noon\nPlace: the park\nTopic: kites\n");
        assert!(list.is_none_or(|d| d.confidence < 60));
    }

    #[test]
    fn regions_need_valid_structure() {
        assert!(region("{\"a\": 1}", 1).is_some());
        assert!(region("{\"a\": 1,}", 1).is_none());
        assert!(region("<cfg><item/></cfg>", 1).is_some());
        assert!(region("<cfg/>", 1).is_none());
        assert!(region("<div><p>x</p></div>", 1).is_none());
        assert!(region("a,b\n1,2\n3,4", 3).is_some());
        assert!(region("a,b\n1,2", 2).is_none());
    }
}
