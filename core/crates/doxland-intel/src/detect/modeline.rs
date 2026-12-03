const MAX_NAME: usize = 32;
const MAX_LINE: usize = 1024;
const VIM_LINES: usize = 5;
const EMACS_LINES: usize = 2;

const ALIASES: &[(&str, &str)] = &[
    ("bash", "bash"),
    ("bat", "batch"),
    ("batch", "batch"),
    ("c", "c"),
    ("c++", "cpp"),
    ("clj", "clojure"),
    ("clojure", "clojure"),
    ("cmd", "batch"),
    ("common-lisp", "lisp"),
    ("cperl", "perl"),
    ("cpp", "cpp"),
    ("cs", "csharp"),
    ("csharp", "csharp"),
    ("css", "css"),
    ("d", "d"),
    ("diff", "diff"),
    ("dosbatch", "batch"),
    ("el", "lisp"),
    ("emacs-lisp", "lisp"),
    ("erl", "erlang"),
    ("erlang", "erlang"),
    ("go", "go"),
    ("golang", "go"),
    ("groovy", "groovy"),
    ("haskell", "haskell"),
    ("hs", "haskell"),
    ("html", "html"),
    ("java", "java"),
    ("javascript", "javascript"),
    ("js", "javascript"),
    ("js2", "javascript"),
    ("json", "json"),
    ("ksh", "bash"),
    ("latex", "latex"),
    ("lisp", "lisp"),
    ("lua", "lua"),
    ("make", "makefile"),
    ("makefile", "makefile"),
    ("markdown", "markdown"),
    ("matlab", "matlab"),
    ("md", "markdown"),
    ("mhtml", "html"),
    ("nxml", "xml"),
    ("objc", "objc"),
    ("objective-c", "objc"),
    ("ocaml", "ocaml"),
    ("octave", "matlab"),
    ("pascal", "pascal"),
    ("patch", "diff"),
    ("perl", "perl"),
    ("php", "php"),
    ("pl", "perl"),
    ("plaintex", "latex"),
    ("py", "python"),
    ("python", "python"),
    ("python3", "python"),
    ("r", "r"),
    ("rb", "ruby"),
    ("regex", "regex"),
    ("ruby", "ruby"),
    ("rust", "rust"),
    ("scala", "scala"),
    ("sh", "bash"),
    ("shell-script", "bash"),
    ("sql", "sql"),
    ("tcl", "tcl"),
    ("tex", "latex"),
    ("text", "text"),
    ("tuareg", "ocaml"),
    ("xml", "xml"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("zsh", "bash"),
];

fn alias(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > MAX_NAME {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let lower = lower.strip_suffix("-mode").unwrap_or(&lower);
    ALIASES
        .binary_search_by(|(known, _)| (*known).cmp(lower))
        .ok()
        .map(|at| ALIASES[at].1)
}

fn bounded(line: &str) -> &str {
    if line.len() <= MAX_LINE {
        return line;
    }
    let mut end = MAX_LINE;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

fn vim(line: &str) -> Option<&'static str> {
    if !line.contains(':') {
        return None;
    }
    let line = bounded(line);
    for marker in ["vim:", "vi:", "ex:"] {
        let mut from = 0;
        while let Some(found) = line[from..].find(marker) {
            let at = from + found;
            from = at + marker.len();
            let preceded = line[..at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            if !preceded {
                continue;
            }
            if let Some(name) = vim_options(&line[from..]) {
                return Some(name);
            }
        }
    }
    None
}

fn vim_options(options: &str) -> Option<&'static str> {
    options
        .split(|c: char| c.is_whitespace() || c == ':')
        .filter(|word| !word.is_empty() && *word != "set" && *word != "se")
        .find_map(|word| {
            let (key, value) = word.split_once('=')?;
            matches!(key, "ft" | "filetype" | "syntax" | "syn").then_some(())?;
            alias(value)
        })
}

fn emacs(line: &str) -> Option<&'static str> {
    let line = bounded(line);
    let start = line.find("-*-")? + 3;
    let end = start + line[start..].find("-*-")?;
    let inner = line[start..end].trim();
    if !inner.contains(':') {
        return alias(inner);
    }
    inner.split(';').find_map(|pair| {
        let (key, value) = pair.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case("mode")
            .then(|| alias(value.trim()))
            .flatten()
    })
}

pub(crate) fn detect(lines: &[&str]) -> Option<&'static str> {
    let head = lines.iter().take(VIM_LINES);
    let tail = lines
        .iter()
        .skip(lines.len().saturating_sub(VIM_LINES).max(VIM_LINES));
    lines
        .iter()
        .take(EMACS_LINES)
        .find_map(|line| emacs(line))
        .or_else(|| head.chain(tail).find_map(|line| vim(line)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alias_table_is_sorted_and_lowercase() {
        assert!(ALIASES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(
            ALIASES
                .iter()
                .all(|(name, _)| name.to_ascii_lowercase() == *name)
        );
    }

    #[test]
    fn vim_and_emacs_modelines_name_the_language() {
        for (lines, expected) in [
            (vec!["# vim: set ft=python ts=4:"], Some("python")),
            (vec!["// vim: ft=javascript"], Some("javascript")),
            (vec!["/* vi:set filetype=c: */"], Some("c")),
            (vec!["-- ex: syntax=sql"], Some("sql")),
            (vec!["# -*- mode: ruby; coding: utf-8 -*-"], Some("ruby")),
            (vec!["#!/bin/foo", ";; -*- emacs-lisp -*-"], Some("lisp")),
            (vec!["% -*- mode: LaTeX -*-"], Some("latex")),
            (vec!["(* -*- tuareg -*- *)"], Some("ocaml")),
            (
                vec!["x", "x", "x", "x", "x", "x", "x", "# vim: ft=sh"],
                Some("bash"),
            ),
            (vec!["navim: ft=sh"], None),
            (vec!["# vim: ft=unknownlang"], None),
            (vec!["# vim: ts=4 sw=4"], None),
            (vec!["a", "b", "# -*- mode: ruby -*-"], None),
            (vec!["-*- unterminated"], None),
        ] {
            assert_eq!(detect(&lines), expected, "{lines:?}");
        }
    }
}
