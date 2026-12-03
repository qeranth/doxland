use std::sync::Arc;

use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};

pub const LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plain {
    text: Arc<str>,
    limit: usize,
    truncated: bool,
}

pub fn split_lines(content: &str) -> impl Iterator<Item = &str> {
    content
        .strip_suffix('\n')
        .unwrap_or(content)
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

impl Plain {
    pub fn new(content: impl Into<Arc<str>>, limit: usize) -> Plain {
        let text: Arc<str> = content.into();
        let truncated = split_lines(&text).nth(limit).is_some();
        Plain {
            text,
            limit,
            truncated,
        }
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

struct Lines<'a>(&'a Plain);

impl Serialize for Lines<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            split_lines(&self.0.text)
                .take(self.0.limit)
                .map(|line| [("tx", line)]),
        )
    }
}

impl Serialize for Plain {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Plain", 3)?;
        out.serialize_field("mode", "plain")?;
        out.serialize_field("lines", &Lines(self))?;
        out.serialize_field("truncated", &self.truncated)?;
        out.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_like_the_spec() {
        assert_eq!(split_lines("a\nb\n").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(split_lines("a\r\nb").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(split_lines("a\r\r\n").collect::<Vec<_>>(), ["a\r"]);
        assert_eq!(split_lines("\n").collect::<Vec<_>>(), [""]);
        assert_eq!(split_lines("x\n\n").collect::<Vec<_>>(), ["x", ""]);
    }

    #[test]
    fn previews_keep_the_round_one_plain_shape_and_cut_at_the_limit() {
        let out = Plain::new("a\nb\nc\n", 2);
        assert!(out.truncated());
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"mode":"plain","lines":[[["tx","a"]],[["tx","b"]]],"truncated":true}"#
        );
        assert!(!Plain::new("a\nb", 2).truncated());
        assert_eq!(
            serde_json::to_string(&Plain::new("x\n\n<b>\u{202e}\r\n", LINES)).unwrap(),
            "{\"mode\":\"plain\",\"lines\":[[[\"tx\",\"x\"]],[[\"tx\",\"\"]],[[\"tx\",\"<b>\u{202e}\"]]],\"truncated\":false}"
        );
    }

    #[test]
    fn a_preview_keeps_one_copy_of_the_text_whatever_the_line_count() {
        let content = "\n".repeat(400_000);
        let out = Plain::new(content.clone(), LINES);
        assert_eq!(out.text.len(), content.len());
        assert!(out.truncated());
        let json = serde_json::to_string(&out).unwrap();
        assert_eq!(json.matches(r#"[["tx",""]]"#).count(), LINES);
    }
}
