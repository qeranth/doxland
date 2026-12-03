use std::collections::HashMap;

use super::budget::{Budget, Exhausted};
use super::myers;
use super::{Class, Segment};

pub(crate) const MAX_TOKENS: usize = 1000;

pub(crate) type Pair<'a> = (Vec<Segment<'a>>, Vec<Segment<'a>>);
const CHANGED_SHARE_MAX: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Space,
    Other,
}

fn kind(c: char) -> Kind {
    if c.is_alphanumeric() || c == '_' {
        Kind::Word
    } else if c.is_whitespace() {
        Kind::Space
    } else {
        Kind::Other
    }
}

pub(crate) fn tokens(text: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut current: Option<Kind> = None;
    for (at, c) in text.char_indices() {
        let next = kind(c);
        let continues = current == Some(next) && next != Kind::Other;
        if !continues && current.is_some() {
            out.push(&text[start..at]);
            if out.len() > MAX_TOKENS {
                return None;
            }
            start = at;
        }
        current = Some(next);
    }
    if current.is_some() {
        out.push(&text[start..]);
    }
    (out.len() <= MAX_TOKENS).then_some(out)
}

pub(crate) fn whole(text: &str, class: Class) -> Vec<Segment<'_>> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Segment { class, text }]
    }
}

fn segments<'a>(
    text: &'a str,
    parts: &[&'a str],
    changed: &[bool],
    class: Class,
) -> Vec<Segment<'a>> {
    let total = text.chars().count();
    let moved: usize = parts
        .iter()
        .zip(changed)
        .filter(|(_, flag)| **flag)
        .map(|(part, _)| part.chars().count())
        .sum();
    if moved * 100 > total * CHANGED_SHARE_MAX {
        return whole(text, class);
    }
    let mut out: Vec<Segment<'a>> = Vec::new();
    let mut offset = 0;
    for (part, flag) in parts.iter().zip(changed) {
        let wanted = if *flag { class } else { Class::Text };
        let end = offset + part.len();
        match out.last_mut() {
            Some(last) if last.class == wanted => {
                let start = end - part.len() - last.text.len();
                last.text = &text[start..end];
            }
            _ => out.push(Segment {
                class: wanted,
                text: &text[offset..end],
            }),
        }
        offset = end;
    }
    out
}

pub(crate) fn pair<'a>(
    old: &'a str,
    new: &'a str,
    budget: &mut Budget<'_>,
) -> Result<Option<Pair<'a>>, Exhausted> {
    let (Some(left), Some(right)) = (tokens(old), tokens(new)) else {
        return Ok(None);
    };
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut id_of = |token: &'a str| {
        let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        *ids.entry(token).or_insert(next)
    };
    let a: Vec<u32> = left.iter().map(|t| id_of(t)).collect();
    let b: Vec<u32> = right.iter().map(|t| id_of(t)).collect();
    let mut del = vec![false; a.len()];
    let mut ins = vec![false; b.len()];
    myers::diff(&a, &b, &mut del, &mut ins, usize::MAX, budget)?;
    Ok(Some((
        segments(old, &left, &del, Class::Deleted),
        segments(new, &right, &ins, Class::Added),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(segments: &[Segment<'_>]) -> Vec<(char, String)> {
        segments
            .iter()
            .map(|s| (s.class.code(), s.text.to_owned()))
            .collect()
    }

    #[test]
    fn tokens_are_words_spaces_and_single_marks() {
        assert_eq!(
            tokens("  listen 8080;").unwrap(),
            ["  ", "listen", " ", "8080", ";"]
        );
        assert_eq!(tokens("a_b::c").unwrap(), ["a_b", ":", ":", "c"]);
        assert_eq!(tokens("şöyle böyle").unwrap(), ["şöyle", " ", "böyle"]);
        assert_eq!(tokens("").unwrap(), Vec::<&str>::new());
        assert!(tokens(&";".repeat(MAX_TOKENS + 1)).is_none());
        assert!(tokens(&";".repeat(MAX_TOKENS)).is_some());
    }

    #[test]
    fn paired_lines_show_the_changed_words() {
        let mut never = || false;
        let mut budget = Budget::new(u64::MAX, &mut never);
        let (old, new) = pair(
            "    listen 8080;",
            "    listen 127.0.0.1:8080;",
            &mut budget,
        )
        .unwrap()
        .unwrap();
        assert_eq!(texts(&old), [('t', "    listen 8080;".to_owned())]);
        assert_eq!(
            texts(&new),
            [
                ('t', "    listen ".to_owned()),
                ('a', "127.0.0.1:".to_owned()),
                ('t', "8080;".to_owned())
            ]
        );
        let (old, _) = pair("alpha beta gamma", "one two three", &mut budget)
            .unwrap()
            .unwrap();
        assert_eq!(texts(&old), [('d', "alpha beta gamma".to_owned())]);
    }
}
