const INTERPRETERS: &[(&str, &str)] = &[
    ("Rscript", "r"),
    ("ash", "bash"),
    ("bash", "bash"),
    ("bb", "clojure"),
    ("bun", "javascript"),
    ("clisp", "lisp"),
    ("clojure", "clojure"),
    ("dash", "bash"),
    ("deno", "javascript"),
    ("escript", "erlang"),
    ("expect", "tcl"),
    ("groovy", "groovy"),
    ("jruby", "ruby"),
    ("ksh", "bash"),
    ("lua", "lua"),
    ("luajit", "lua"),
    ("make", "makefile"),
    ("node", "javascript"),
    ("nodejs", "javascript"),
    ("ocaml", "ocaml"),
    ("ocamlrun", "ocaml"),
    ("perl", "perl"),
    ("php", "php"),
    ("pypy", "python"),
    ("python", "python"),
    ("ruby", "ruby"),
    ("runghc", "haskell"),
    ("runhaskell", "haskell"),
    ("sbcl", "lisp"),
    ("scala", "scala"),
    ("sh", "bash"),
    ("tclsh", "tcl"),
    ("wish", "tcl"),
    ("zsh", "bash"),
];

const MAX_WORDS: usize = 16;

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn unversioned(name: &str) -> &str {
    let trimmed = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if trimmed.is_empty() { name } else { trimmed }
}

fn interpreter(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("#!")?;
    let mut words = rest.split_ascii_whitespace().take(MAX_WORDS);
    let program = base(words.next()?);
    if program != "env" {
        return Some(program);
    }
    while let Some(word) = words.next() {
        match word {
            "-S" | "-i" | "-" | "--ignore-environment" | "--split-string" => {}
            "-u" | "--unset" => {
                words.next()?;
            }
            option if option.starts_with('-') => {}
            assignment if assignment.contains('=') => {}
            name => return Some(base(name)),
        }
    }
    None
}

pub(crate) fn detect(first_line: &str) -> Option<&'static str> {
    let name = unversioned(interpreter(first_line)?);
    INTERPRETERS
        .binary_search_by(|(known, _)| known.cmp(&name))
        .ok()
        .map(|at| INTERPRETERS[at].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_for_lookup() {
        assert!(INTERPRETERS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn interpreters_are_found_through_env_and_versions() {
        for (line, expected) in [
            ("#!/bin/sh", Some("bash")),
            ("#! /usr/bin/zsh -f", Some("bash")),
            ("#!/usr/bin/env python3", Some("python")),
            ("#!/usr/bin/env python3.12", Some("python")),
            ("#!/usr/bin/env -S python3 -u", Some("python")),
            ("#!/usr/bin/env -i PATH=/bin node", Some("javascript")),
            ("#!/usr/bin/env -u HOME ruby", Some("ruby")),
            ("#!/usr/local/bin/lua5.4", Some("lua")),
            ("#!/usr/bin/tclsh8.6", Some("tcl")),
            ("#!/usr/bin/env Rscript", Some("r")),
            ("#!/usr/bin/make -f", Some("makefile")),
            ("#!/usr/bin/env escript", Some("erlang")),
            ("#!/usr/bin/env pypy3", Some("python")),
            ("#!/usr/bin/runghc", Some("haskell")),
            ("#!/usr/bin/env bb", Some("clojure")),
            ("#!/usr/bin/env", None),
            ("#!/usr/bin/env -u", None),
            ("#!/usr/bin/fish", None),
            ("# not a shebang", None),
            ("#!", None),
        ] {
            assert_eq!(detect(line), expected, "{line}");
        }
    }
}
