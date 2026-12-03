const SLASH_BLOCK: &[(&str, &str)] = &[("/*", "*/")];

struct Syntax {
    line: &'static [&'static str],
    blocks: &'static [(&'static str, &'static str)],
}

fn syntax(lang: &str) -> Option<Syntax> {
    let (line, blocks): (&[&str], &[(&str, &str)]) = match lang {
        "c" | "cpp" | "csharp" | "d" | "go" | "groovy" | "java" | "javascript" | "objc"
        | "rust" | "scala" => (&["//"], SLASH_BLOCK),
        "php" => (&["//", "#"], SLASH_BLOCK),
        "css" => (&[], SLASH_BLOCK),
        "sql" => (&["--"], SLASH_BLOCK),
        "python" => (&["#"], &[("\"\"\"", "\"\"\""), ("'''", "'''")]),
        "ruby" => (&["#"], &[("=begin", "=end")]),
        "bash" | "perl" | "r" | "tcl" | "makefile" | "yaml" => (&["#"], &[]),
        "lua" => (&["--"], &[("--[[", "]]")]),
        "haskell" => (&["--"], &[("{-", "-}")]),
        "lisp" | "clojure" => (&[";"], &[]),
        "erlang" | "latex" => (&["%"], &[]),
        "matlab" => (&["%"], &[("%{", "%}")]),
        "ocaml" => (&[], &[("(*", "*)")]),
        "pascal" => (&["//"], &[("(*", "*)"), ("{", "}")]),
        "batch" => (&["rem ", "@rem ", "::"], &[]),
        "html" | "xml" => (&[], &[("<!--", "-->")]),
        _ => return None,
    };
    Some(Syntax { line, blocks })
}

fn starts(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.is_char_boundary(prefix.len())
        && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn closes(rest: &str, closer: &str) -> Option<bool> {
    rest.find(closer)
        .map(|at| rest[at + closer.len()..].trim().is_empty())
}

pub(crate) fn hash_comments(lang: &str) -> bool {
    syntax(lang).is_some_and(|s| s.line.contains(&"#"))
}

pub(crate) fn block<'a>(lines: impl IntoIterator<Item = &'a str>, lang: &str) -> bool {
    let Some(syntax) = syntax(lang) else {
        return false;
    };
    let mut open: Option<&str> = None;
    let mut seen = false;
    for line in lines {
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        seen = true;
        if let Some(closer) = open {
            match closes(text, closer) {
                Some(true) => open = None,
                Some(false) => return false,
                None => {}
            }
            continue;
        }
        if let Some(&(opener, closer)) = syntax.blocks.iter().find(|(o, _)| starts(text, o)) {
            match closes(&text[opener.len()..], closer) {
                Some(true) => {}
                Some(false) => return false,
                None => open = Some(closer),
            }
            continue;
        }
        if !syntax.line.iter().any(|prefix| starts(text, prefix)) || text.starts_with("#!") {
            return false;
        }
    }
    seen && open.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_blocks_follow_the_language() {
        let javadoc = [
            "/**",
            " * Verwaltet den Bestand.",
            " * Alle Mengen in Stück.",
            " */",
        ];
        assert!(block(javadoc, "java"));
        assert!(!block(javadoc, "python"));
        let docstring = [
            "\"\"\"",
            "Liest die Messwerte aus.",
            "Fehlende Werte bleiben leer.",
            "\"\"\"",
        ];
        assert!(block(docstring, "python"));
        assert!(block(["\"\"\"One line.\"\"\""], "python"));
        assert!(block(["# header", "# second line"], "bash"));
        assert!(!block(["# header", "echo hi"], "bash"));
        assert!(block([";; Простая очередь", ";; задач"], "clojure"));
        assert!(block(["REM copy files", ":: second"], "batch"));
        assert!(block(["(* une file *)"], "ocaml"));
        assert!(block(["<!-- a", "b -->"], "html"));
    }

    #[test]
    fn prose_and_unclosed_blocks_are_not_comments() {
        assert!(!block(
            ["The meeting moved to Thursday.", "Bring the notes."],
            "java"
        ));
        assert!(!block(["/* opened", "never closed"], "c"));
        assert!(!block(["/* closed */ int x = 1;"], "c"));
        assert!(!block(["#!/bin/sh"], "bash"));
        assert!(!block(["", "  "], "c"));
        assert!(!block(["// x"], "json"));
        assert!(!block(["\"\"\"", "docstring"], "python"));
    }
}
