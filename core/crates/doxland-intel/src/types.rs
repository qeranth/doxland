use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};

pub trait Closed: Sized + Copy + 'static {
    const NAME: &'static str;
    fn parse(text: &str) -> Option<Self>;
}

struct ClosedVisitor<T>(PhantomData<T>);

impl<T: Closed> Visitor<'_> for ClosedVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(T::NAME)
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<T, E> {
        T::parse(value).ok_or_else(|| E::custom(T::NAME))
    }
}

pub(crate) fn deserialize_closed<'de, D: Deserializer<'de>, T: Closed>(
    deserializer: D,
) -> Result<T, D::Error> {
    deserializer.deserialize_str(ClosedVisitor(PhantomData))
}

macro_rules! closed {
    ($name:ident, $label:literal { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn parse(text: &str) -> Option<$name> {
                match text {
                    $($text => Some($name::$variant),)+
                    _ => None,
                }
            }
        }

        impl Closed for $name {
            const NAME: &'static str = $label;

            fn parse(text: &str) -> Option<$name> {
                $name::parse(text)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<$name, D::Error> {
                deserialize_closed(deserializer)
            }
        }
    };
}

closed!(View, "view" { Auto => "auto", Text => "text", Code => "code" });

closed!(Kind, "kind" {
    Text => "text",
    Code => "code",
    Mixed => "mixed",
    Data => "data",
    Log => "log",
    Diff => "diff",
    Markdown => "markdown",
    Art => "art",
});

closed!(Dir, "dir" { Ltr => "ltr", Rtl => "rtl" });

closed!(Lang, "lang" {
    Ar => "ar",
    Bn => "bn",
    Cs => "cs",
    De => "de",
    En => "en",
    Es => "es",
    Fa => "fa",
    Fil => "fil",
    Fr => "fr",
    Hi => "hi",
    Id => "id",
    It => "it",
    Ja => "ja",
    Ko => "ko",
    Ms => "ms",
    Nl => "nl",
    Pl => "pl",
    PtBr => "pt-BR",
    Ro => "ro",
    Ru => "ru",
    Sw => "sw",
    Th => "th",
    Tr => "tr",
    Uk => "uk",
    Ur => "ur",
    Vi => "vi",
    ZhCn => "zh-CN",
    Und => "und",
});

closed!(Script, "script" {
    Latn => "Latn",
    Cyrl => "Cyrl",
    Grek => "Grek",
    Armn => "Armn",
    Hebr => "Hebr",
    Arab => "Arab",
    Deva => "Deva",
    Beng => "Beng",
    Guru => "Guru",
    Gujr => "Gujr",
    Taml => "Taml",
    Telu => "Telu",
    Knda => "Knda",
    Mlym => "Mlym",
    Sinh => "Sinh",
    Thai => "Thai",
    Laoo => "Laoo",
    Khmr => "Khmr",
    Mymr => "Mymr",
    Geor => "Geor",
    Ethi => "Ethi",
    Hang => "Hang",
    Hani => "Hani",
    Jpan => "Jpan",
    Zyyy => "Zyyy",
    Zzzz => "Zzzz",
});

closed!(Source, "source" {
    Shebang => "shebang",
    Modeline => "modeline",
    Filename => "filename",
    Structure => "structure",
    Model => "model",
    Fallback => "fallback",
});

closed!(Degraded, "degraded" {
    Size => "size",
    Budget => "budget",
    Time => "time",
    Spans => "spans",
    Plain => "plain",
});

closed!(HighlightFallback, "highlight fallback" {
    Size => "size",
    LongLine => "long_line",
    Budget => "budget",
});

closed!(Role, "role" { Art => "art", Table => "table", Indent => "indent" });

closed!(CodeSource, "code source" {
    Fence => "fence",
    Indent => "indent",
    Detect => "detect",
    Whole => "whole",
});

closed!(Format, "format" {
    Json => "json",
    Yaml => "yaml",
    Xml => "xml",
    Csv => "csv",
    Tsv => "tsv",
});

closed!(Level, "level" {
    Trace => "trace",
    Debug => "debug",
    Info => "info",
    Notice => "notice",
    Warn => "warn",
    Error => "error",
    Fatal => "fatal",
});

closed!(Op, "op" {
    Meta => "meta",
    Hunk => "hunk",
    Ctx => "ctx",
    Add => "add",
    Del => "del",
    Note => "note",
});

closed!(OutlineKind, "outline kind" {
    Function => "function",
    Class => "class",
    Type => "type",
    Module => "module",
    Table => "table",
});

closed!(LineEndings, "line endings" {
    Lf => "lf",
    Crlf => "crlf",
    Mixed => "mixed",
    None => "none",
});

closed!(Class, "class" {
    Tx => "tx",
    Co => "co",
    Re => "re",
    St => "st",
    Es => "es",
    Nu => "nu",
    Cn => "cn",
    Op => "op",
    Kw => "kw",
    Fn => "fn",
    Ty => "ty",
    Tg => "tg",
    At => "at",
    Va => "va",
    Pp => "pp",
    Hd => "hd",
    Em => "em",
    Ad => "ad",
    De => "de",
    Ch => "ch",
    Pu => "pu",
    Er => "er",
});

closed!(ErrorCode, "error code" {
    UnexpectedCharacter => "unexpected_character",
    UnexpectedEnd => "unexpected_end",
    InvalidEscape => "invalid_escape",
    InvalidNumber => "invalid_number",
    ControlCharacter => "control_character",
    Depth => "depth",
    TrailingContent => "trailing_content",
    UnclosedTag => "unclosed_tag",
    MismatchedTag => "mismatched_tag",
    BadAttribute => "bad_attribute",
    DuplicateAttribute => "duplicate_attribute",
    BadReference => "bad_reference",
    TabIndent => "tab_indent",
    BadIndent => "bad_indent",
    UnclosedQuote => "unclosed_quote",
    UnclosedFlow => "unclosed_flow",
    DuplicateKey => "duplicate_key",
    BadMapping => "bad_mapping",
    BadQuote => "bad_quote",
    FieldCount => "field_count",
});

closed!(Delimiter, "delimiter" {
    Comma => ",",
    Semicolon => ";",
    Tab => "\t",
    Pipe => "|",
});

closed!(Join, "join" { Space => " ", Glue => "" });

impl Format {
    pub fn errors(self) -> &'static [ErrorCode] {
        use ErrorCode::{
            BadAttribute, BadIndent, BadMapping, BadQuote, BadReference, ControlCharacter, Depth,
            DuplicateAttribute, DuplicateKey, FieldCount, InvalidEscape, InvalidNumber,
            MismatchedTag, TabIndent, TrailingContent, UnclosedFlow, UnclosedQuote, UnclosedTag,
            UnexpectedCharacter, UnexpectedEnd,
        };
        match self {
            Format::Json => &[
                UnexpectedCharacter,
                UnexpectedEnd,
                InvalidEscape,
                InvalidNumber,
                ControlCharacter,
                Depth,
                TrailingContent,
            ],
            Format::Xml => &[
                UnexpectedCharacter,
                UnclosedTag,
                MismatchedTag,
                BadAttribute,
                DuplicateAttribute,
                BadReference,
                UnexpectedEnd,
                Depth,
                TrailingContent,
            ],
            Format::Yaml => &[
                TabIndent,
                BadIndent,
                UnclosedQuote,
                UnclosedFlow,
                DuplicateKey,
                BadMapping,
                Depth,
            ],
            Format::Csv | Format::Tsv => &[UnclosedQuote, BadQuote, FieldCount],
        }
    }

    pub fn tabular(self) -> bool {
        matches!(self, Format::Csv | Format::Tsv)
    }
}

impl Lang {
    pub fn registry(self) -> Option<Lang> {
        (self != Lang::Und).then_some(self)
    }
}

impl Level {
    pub fn index(self) -> usize {
        match self {
            Level::Trace => 0,
            Level::Debug => 1,
            Level::Info => 2,
            Level::Notice => 3,
            Level::Warn => 4,
            Level::Error => 5,
            Level::Fatal => 6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T: Closed + Serialize + for<'de> Deserialize<'de> + PartialEq + fmt::Debug>(
        all: &[T],
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for value in all {
            let json = serde_json::to_string(value).unwrap();
            assert_eq!(serde_json::from_str::<T>(&json).unwrap(), *value);
            let text: String = serde_json::from_str(&json).unwrap();
            assert_eq!(T::parse(&text), Some(*value));
            assert!(seen.insert(json.clone()), "{json}");
        }
        assert_eq!(T::parse("unknown value"), None);
        assert!(serde_json::from_str::<T>("\"unknown value\"").is_err());
        assert!(serde_json::from_str::<T>("1").is_err());
    }

    #[test]
    fn every_closed_list_round_trips() {
        round_trip(View::ALL);
        round_trip(Kind::ALL);
        round_trip(Dir::ALL);
        round_trip(Lang::ALL);
        round_trip(Script::ALL);
        round_trip(Source::ALL);
        round_trip(Degraded::ALL);
        round_trip(HighlightFallback::ALL);
        round_trip(Role::ALL);
        round_trip(CodeSource::ALL);
        round_trip(Format::ALL);
        round_trip(Level::ALL);
        round_trip(Op::ALL);
        round_trip(OutlineKind::ALL);
        round_trip(LineEndings::ALL);
        round_trip(Class::ALL);
        round_trip(ErrorCode::ALL);
        round_trip(Delimiter::ALL);
        round_trip(Join::ALL);
        assert_eq!(Lang::ALL.len(), 28);
        assert_eq!(Script::ALL.len(), 26);
        assert_eq!(Class::ALL.len(), 22);
        assert_eq!(Kind::ALL.len(), 8);
    }

    #[test]
    fn spellings_follow_the_registry() {
        assert_eq!(Lang::PtBr.as_str(), "pt-BR");
        assert_eq!(Lang::ZhCn.as_str(), "zh-CN");
        assert_eq!(Lang::parse("pt-br"), None);
        assert_eq!(Script::parse("latn"), None);
        assert_eq!(Delimiter::Tab.as_str(), "\t");
        assert_eq!(Join::Glue.as_str(), "");
        assert_eq!(Lang::Und.registry(), None);
        assert_eq!(Lang::Tr.registry(), Some(Lang::Tr));
    }

    #[test]
    fn levels_index_in_order() {
        for (at, level) in Level::ALL.iter().enumerate() {
            assert_eq!(level.index(), at);
        }
    }
}
