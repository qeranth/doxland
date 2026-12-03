use std::fmt;
use std::io;

use serde::de::{self, Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde::ser::{SerializeTuple, Serializer};
use serde::{Deserialize, Serialize};

use super::{Document, Link, Span};
use crate::limits::DOCUMENT_JSON_MAX;
use crate::types::{Class, Level};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError {
    pub field: &'static str,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid document field {}", self.field)
    }
}

impl std::error::Error for DecodeError {}

pub(crate) fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

pub(crate) mod language_id {
    use serde::de::{self, Deserializer, Visitor};
    use serde::{Serialize, Serializer};

    struct IdVisitor;

    impl Visitor<'_> for IdVisitor {
        type Value = &'static str;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a language id")
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<&'static str, E> {
            crate::languages::static_id(value).ok_or_else(|| E::custom("language"))
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub(crate) fn serialize<S: Serializer>(
        id: &&'static str,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        id.serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<&'static str, D::Error> {
        deserializer.deserialize_str(IdVisitor)
    }
}

pub(crate) fn hex(c: char) -> String {
    format!("{:04X}", u32::from(c))
}

fn parse_hex(text: &str) -> Option<char> {
    if !(4..=6).contains(&text.len())
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    {
        return None;
    }
    let value = u32::from_str_radix(text, 16).ok()?;
    let c = char::from_u32(value)?;
    (hex(c) == text).then_some(c)
}

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Span::Text(text) => pair(serializer, "t", text),
            Span::Em(text) => pair(serializer, "i", text),
            Span::Strong(text) => pair(serializer, "b", text),
            Span::StrongEm(text) => pair(serializer, "bi", text),
            Span::Code(text) => pair(serializer, "c", text),
            Span::Seg(class, text) => pair(serializer, class.as_str(), text),
            Span::Ts(text) => pair(serializer, "ts", text),
            Span::Marker(c) => pair(serializer, "x", &hex(*c)),
            Span::Lv(text, level) => {
                let mut tuple = serializer.serialize_tuple(3)?;
                tuple.serialize_element("lv")?;
                tuple.serialize_element(text)?;
                tuple.serialize_element(level.as_str())?;
                tuple.end()
            }
            Span::Link(link) => {
                let mut tuple = serializer.serialize_tuple(4)?;
                tuple.serialize_element("l")?;
                tuple.serialize_element(&link.source)?;
                tuple.serialize_element(&link.href)?;
                tuple.serialize_element(&link.display)?;
                tuple.end()
            }
        }
    }
}

fn pair<S: Serializer>(serializer: S, form: &str, text: &str) -> Result<S::Ok, S::Error> {
    let mut tuple = serializer.serialize_tuple(2)?;
    tuple.serialize_element(form)?;
    tuple.serialize_element(text)?;
    tuple.end()
}

struct SpanVisitor;

fn element<'de, A: SeqAccess<'de>>(seq: &mut A, at: usize) -> Result<String, A::Error> {
    seq.next_element::<String>()?
        .ok_or_else(|| de::Error::invalid_length(at, &"a span"))
}

impl<'de> Visitor<'de> for SpanVisitor {
    type Value = Span;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a span")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Span, A::Error> {
        let form = element(&mut seq, 0)?;
        let text = element(&mut seq, 1)?;
        let span = match form.as_str() {
            "t" => Span::Text(text),
            "i" => Span::Em(text),
            "b" => Span::Strong(text),
            "bi" => Span::StrongEm(text),
            "c" => Span::Code(text),
            "ts" => Span::Ts(text),
            "x" => Span::Marker(parse_hex(&text).ok_or_else(|| de::Error::custom("marker"))?),
            "lv" => {
                let level = element(&mut seq, 2)?;
                Span::Lv(
                    text,
                    Level::parse(&level).ok_or_else(|| de::Error::custom("level"))?,
                )
            }
            "l" => {
                let href = element(&mut seq, 2)?;
                let display = element(&mut seq, 3)?;
                Span::Link(Box::new(Link {
                    source: text,
                    href,
                    display,
                }))
            }
            other => Span::Seg(
                Class::parse(other).ok_or_else(|| de::Error::custom("span form"))?,
                text,
            ),
        };
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(de::Error::custom("span length"));
        }
        Ok(span)
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Span, D::Error> {
        deserializer.deserialize_seq(SpanVisitor)
    }
}

pub(crate) fn encode(document: &Document) -> String {
    serde_json::to_string(document).unwrap_or_default()
}

#[derive(Debug, Default)]
struct Counter(usize);

impl io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn encoded_len(document: &Document) -> usize {
    let mut counter = Counter::default();
    match serde_json::to_writer(&mut counter, document) {
        Ok(()) => counter.0,
        Err(_) => usize::MAX,
    }
}

pub(crate) fn decode(json: &str) -> Result<Document, DecodeError> {
    if json.len() > DOCUMENT_JSON_MAX {
        return Err(DecodeError { field: "document" });
    }
    let document: Document =
        serde_json::from_str(json).map_err(|_| DecodeError { field: "json" })?;
    document.validate()?;
    if encode(&document) != json {
        return Err(DecodeError { field: "canonical" });
    }
    Ok(document)
}
