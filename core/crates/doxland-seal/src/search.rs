use std::collections::BTreeSet;

use crate::error::SealError;
use crate::keys::PurposeKey;
use crate::registry::PurposeKeyId;
use crate::tags::{Subkey, hmac_sha256};

pub const TRGM_CONFIG: &str = "trgm";
pub const BODY_TOKENS_MAX: usize = 8_192;
pub const TITLE_TOKENS_MAX: usize = 64;
pub const GRAM_TOKENS_MAX: usize = 512;
pub const QUERY_TERMS_MAX: usize = 8;
pub const QUERY_INPUT_MAX: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    BodyLexeme,
    TitleLexeme,
    TitleTrigram,
    TitleBigram,
}

impl TokenKind {
    pub const fn id(self) -> u8 {
        match self {
            TokenKind::BodyLexeme => 1,
            TokenKind::TitleLexeme => 2,
            TokenKind::TitleTrigram => 3,
            TokenKind::TitleBigram => 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchKey {
    version: u32,
    token: Subkey,
}

impl SearchKey {
    pub fn new(key: &PurposeKey, version: u32) -> Result<SearchKey, SealError> {
        Ok(SearchKey {
            version,
            token: Subkey::derive(key, PurposeKeyId::CoreSearch, "token")?,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn token(&self, kind: TokenKind, config: &str, text: &str) -> i64 {
        let config_len = u8::try_from(config.len()).unwrap_or(u8::MAX);
        let config = &config.as_bytes()[..usize::from(config_len)];
        let mac = hmac_sha256(
            self.token.expose(),
            &[
                b"doxland-search-v1\0",
                &[kind.id(), config_len],
                config,
                text.as_bytes(),
            ],
        );
        i64::from_be_bytes([
            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], mac[6], mac[7],
        ])
    }

    pub fn tokens<'a>(
        &self,
        kind: TokenKind,
        config: &str,
        items: impl IntoIterator<Item = &'a str>,
        max: usize,
    ) -> Vec<i64> {
        let mut out: Vec<i64> = items
            .into_iter()
            .take(max)
            .map(|item| self.token(kind, config, item))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

pub fn is_unspaced_script(c: char) -> bool {
    matches!(c,
        '\u{0E00}'..='\u{0E7F}'
        | '\u{1100}'..='\u{11FF}'
        | '\u{3040}'..='\u{30FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{31F0}'..='\u{31FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7AF}'
        | '\u{D7B0}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF66}'..='\u{FF9F}'
        | '\u{FFA1}'..='\u{FFDC}'
        | '\u{1B000}'..='\u{1B16F}'
        | '\u{20000}'..='\u{3134F}')
}

pub fn trigrams(text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut word: Vec<char> = Vec::new();
    let flush = |word: &mut Vec<char>, out: &mut BTreeSet<String>| {
        if word.is_empty() {
            return;
        }
        let mut padded = vec![' ', ' '];
        for c in word.drain(..) {
            padded.extend(c.to_lowercase());
        }
        padded.push(' ');
        for window in padded.windows(3) {
            out.insert(window.iter().collect());
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
        }
    }
    flush(&mut word, &mut out);
    out.into_iter().collect()
}

pub fn bigrams(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let set: BTreeSet<String> = chars
        .windows(2)
        .filter(|pair| pair.iter().all(|c| is_unspaced_script(*c)))
        .map(|pair| pair.iter().collect())
        .collect();
    set.into_iter().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub groups: Vec<Vec<Vec<String>>>,
    pub negated: Vec<Vec<String>>,
}

impl Query {
    pub fn positive_terms(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for alternative in self.groups.iter().flatten() {
            for term in alternative {
                if !out.contains(&term.as_str()) {
                    out.push(term);
                }
            }
        }
        out
    }

    pub fn all_terms(&self) -> Vec<&str> {
        let mut out = self.positive_terms();
        for term in self.negated.iter().flatten() {
            if !out.contains(&term.as_str()) {
                out.push(term);
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

#[derive(Debug)]
enum Piece {
    Words(Vec<String>, bool),
    Or,
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| word.trim_matches('"').to_owned())
        .filter(|word| !word.is_empty())
        .collect()
}

fn pieces(input: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = input.trim();
    while !rest.is_empty() {
        let negated = rest.starts_with('-') && rest.len() > 1;
        let body = if negated { &rest[1..] } else { rest };
        if let Some(inner) = body.strip_prefix('"') {
            let (phrase, tail) = match inner.find('"') {
                Some(end) => (&inner[..end], &inner[end + 1..]),
                None => (inner, ""),
            };
            let found = words(phrase);
            if !found.is_empty() {
                out.push(Piece::Words(found, negated));
            }
            rest = tail.trim_start();
            continue;
        }
        let end = body
            .find(|c: char| c.is_whitespace() || c == '"')
            .unwrap_or(body.len());
        let (token, tail) = body.split_at(end);
        if !negated && token.eq_ignore_ascii_case("or") {
            out.push(Piece::Or);
        } else if !token.is_empty() {
            out.push(Piece::Words(vec![token.to_owned()], negated));
        }
        rest = tail.trim_start_matches('"').trim_start();
    }
    out
}

pub fn parse_query(input: &str) -> Query {
    let mut input = input;
    if input.len() > QUERY_INPUT_MAX {
        let mut end = QUERY_INPUT_MAX;
        while !input.is_char_boundary(end) {
            end -= 1;
        }
        input = &input[..end];
    }
    let mut query = Query::default();
    let mut terms = 0usize;
    let mut pending_or = false;
    let mut last_positive = false;
    for piece in pieces(input) {
        match piece {
            Piece::Or => pending_or = last_positive,
            Piece::Words(mut found, negated) => {
                let room = QUERY_TERMS_MAX.saturating_sub(terms);
                if room == 0 {
                    break;
                }
                found.truncate(room);
                terms += found.len();
                last_positive = !negated;
                if negated {
                    query.negated.push(found);
                } else if pending_or {
                    if let Some(group) = query.groups.last_mut() {
                        group.push(found);
                    }
                } else {
                    query.groups.push(vec![found]);
                }
                pending_or = false;
            }
        }
    }
    query
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SearchKey {
        SearchKey::new(&PurposeKey::from_bytes([9; 32]).unwrap(), 1).unwrap()
    }

    #[test]
    fn tokens_are_separated_by_kind_and_config() {
        let k = key();
        let a = k.token(TokenKind::BodyLexeme, "english", "rust");
        assert_eq!(a, k.token(TokenKind::BodyLexeme, "english", "rust"));
        assert_ne!(a, k.token(TokenKind::TitleLexeme, "english", "rust"));
        assert_ne!(a, k.token(TokenKind::BodyLexeme, "simple", "rust"));
        assert_ne!(
            k.token(TokenKind::BodyLexeme, "a", "bc"),
            k.token(TokenKind::BodyLexeme, "ab", "c")
        );
        let other = SearchKey::new(&PurposeKey::from_bytes([8; 32]).unwrap(), 2).unwrap();
        assert_ne!(a, other.token(TokenKind::BodyLexeme, "english", "rust"));
        let list = k.tokens(TokenKind::BodyLexeme, "simple", ["b", "a", "b"], 10);
        assert_eq!(list.len(), 2);
        assert!(list.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            k.tokens(TokenKind::BodyLexeme, "simple", ["a", "b", "c"], 2)
                .len(),
            2
        );
    }

    #[test]
    fn trigrams_match_pg_trgm() {
        assert_eq!(
            trigrams("Hello"),
            ["  h", " he", "ell", "hel", "llo", "lo "]
        );
        assert_eq!(trigrams("a"), ["  a", " a "]);
        assert_eq!(trigrams("ab, ab!"), ["  a", " ab", "ab "]);
        assert!(trigrams("!!!").is_empty());
        assert_eq!(trigrams("Şu"), ["  ş", " şu", "şu "]);
    }

    #[test]
    fn bigrams_match_title_bigrams() {
        assert_eq!(bigrams("東京タワー"), ["タワ", "ワー", "京タ", "東京"]);
        assert_eq!(bigrams("go 世界"), ["世界"]);
        assert!(bigrams("hello").is_empty());
        assert_eq!(bigrams("ภาษา"), ["ภา", "ษา", "าษ"]);
    }

    #[test]
    fn websearch_grammar() {
        let q = parse_query("Rust \"tokio runtime\" -java or foo");
        assert_eq!(
            q.groups,
            vec![
                vec![vec!["Rust".to_owned()]],
                vec![vec!["tokio".to_owned(), "runtime".to_owned()]],
            ]
            .into_iter()
            .chain([vec![vec!["foo".to_owned()]]])
            .collect::<Vec<_>>()
        );
        assert_eq!(q.negated, vec![vec!["java".to_owned()]]);
        let q = parse_query("cats or dogs");
        assert_eq!(
            q.groups,
            vec![vec![vec!["cats".to_owned()], vec!["dogs".to_owned()]]]
        );
        let q = parse_query("or cats");
        assert_eq!(q.groups, vec![vec![vec!["cats".to_owned()]]]);
        let q = parse_query("-\"bad thing\" good");
        assert_eq!(q.negated, vec![vec!["bad".to_owned(), "thing".to_owned()]]);
        assert_eq!(q.positive_terms(), ["good"]);
        assert_eq!(parse_query("-only").groups.len(), 0);
        assert!(parse_query("\"\"").is_empty());
        assert!(parse_query("").is_empty());
        let q = parse_query("\"unclosed phrase");
        assert_eq!(q.positive_terms(), ["unclosed", "phrase"]);
        let q = parse_query("a b c d e f g h i j");
        assert_eq!(q.positive_terms().len(), QUERY_TERMS_MAX);
        assert_eq!(parse_query("a\"b").positive_terms(), ["a", "b"]);
    }

    #[test]
    fn parser_survives_hostile_input() {
        for input in [
            "\"", "-", "--", "-\"", "\"-\"", "or or or", "- - -", "\"\"\"\"", "é\"ü",
        ] {
            let q = parse_query(input);
            assert!(q.all_terms().len() <= QUERY_TERMS_MAX);
        }
        let long = "x ".repeat(5_000);
        assert_eq!(parse_query(&long).positive_terms(), ["x"]);
        let multibyte = "é".repeat(2_000);
        assert_eq!(parse_query(&multibyte).positive_terms().len(), 1);
    }
}
