use crate::document::OutlineEntry;
use crate::limits::OUTLINE_MAX;
use crate::text::is_marker;
use crate::types::OutlineKind;

const NAME_MAX: usize = 64;
const MODIFIERS: &[&str] = &[
    "abstract",
    "async",
    "const",
    "export",
    "extern",
    "final",
    "inline",
    "internal",
    "override",
    "private",
    "protected",
    "pub",
    "pub(crate)",
    "pub(super)",
    "public",
    "sealed",
    "static",
    "unsafe",
    "virtual",
    "default",
    "open",
    "partial",
    "implicit",
    "lazy",
    "case",
    "data",
];
const NOT_METHODS: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "return",
    "new",
    "else",
    "catch",
    "do",
    "throw",
    "case",
    "sizeof",
    "foreach",
    "using",
    "lock",
    "synchronized",
    "when",
];

fn ident_len(text: &str, extra: &[char]) -> usize {
    text.char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || extra.contains(c)))
        .map_or(text.len(), |(at, _)| at)
}

fn name_at<'a>(text: &'a str, extra: &[char]) -> Option<&'a str> {
    let text = text.trim_start();
    let len = ident_len(text, extra);
    let name = &text[..len];
    (len > 0 && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

fn after<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    (rest.starts_with([' ', '\t']) || keyword.ends_with(['(', ' '])).then_some(rest)
}

fn strip_modifiers(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        let Some(word) = MODIFIERS
            .iter()
            .find(|m| trimmed.starts_with(**m) && trimmed[m.len()..].starts_with([' ', '\t']))
        else {
            return trimmed;
        };
        line = &trimmed[word.len()..];
    }
}

fn entry(kind: OutlineKind, name: &str, line: u32) -> Option<OutlineEntry> {
    let clean: String = name
        .chars()
        .filter(|c| !is_marker(*c) && !c.is_control())
        .take(NAME_MAX)
        .collect();
    (!clean.is_empty()).then_some(OutlineEntry {
        kind,
        name: clean,
        line,
    })
}

fn python(line: &str) -> Option<(OutlineKind, &str)> {
    let t = line.trim_start();
    let t = t.strip_prefix("async ").unwrap_or(t);
    if let Some(rest) = after(t, "def") {
        return name_at(rest, &[]).map(|n| (OutlineKind::Function, n));
    }
    after(t, "class")
        .and_then(|rest| name_at(rest, &[]))
        .map(|n| (OutlineKind::Class, n))
}

fn javascript(line: &str) -> Option<(OutlineKind, &str)> {
    let mut t = line.trim_start();
    for prefix in ["export ", "default ", "async "] {
        t = t.strip_prefix(prefix).unwrap_or(t);
    }
    if let Some(rest) = after(t, "function").or_else(|| t.strip_prefix("function*")) {
        return name_at(rest.trim_start_matches('*'), &['$']).map(|n| (OutlineKind::Function, n));
    }
    if let Some(rest) = after(t, "class") {
        return name_at(rest, &['$']).map(|n| (OutlineKind::Class, n));
    }
    for keyword in ["const", "let", "var"] {
        if let Some(rest) = after(t, keyword) {
            let name = name_at(rest, &['$'])?;
            let value = rest.trim_start()[name.len()..]
                .trim_start()
                .strip_prefix('=')?
                .trim_start();
            let value = value.strip_prefix("async").map_or(value, str::trim_start);
            if value.starts_with("function")
                || (value.starts_with('(') || name_at(value, &[]).is_some()) && value.contains("=>")
            {
                return Some((OutlineKind::Function, name));
            }
            return None;
        }
    }
    None
}

fn go(line: &str) -> Option<(OutlineKind, &str)> {
    if let Some(rest) = after(line, "func") {
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('(') {
            Some(receiver) => &receiver[receiver.find(')')? + 1..],
            None => rest,
        };
        return name_at(rest, &[]).map(|n| (OutlineKind::Function, n));
    }
    let rest = after(line, "type")?;
    let name = name_at(rest, &[])?;
    let tail = rest.trim_start()[name.len()..].trim_start();
    (tail.starts_with("struct") || tail.starts_with("interface"))
        .then_some((OutlineKind::Type, name))
}

fn rust(line: &str) -> Option<(OutlineKind, &str)> {
    let t = strip_modifiers(line);
    let t = t.strip_prefix("extern \"C\" ").unwrap_or(t);
    for (keyword, kind) in [
        ("fn", OutlineKind::Function),
        ("struct", OutlineKind::Type),
        ("enum", OutlineKind::Type),
        ("trait", OutlineKind::Type),
        ("union", OutlineKind::Type),
        ("mod", OutlineKind::Module),
    ] {
        if let Some(rest) = after(t, keyword) {
            return name_at(rest, &[]).map(|n| (kind, n));
        }
    }
    let rest = t
        .strip_prefix("impl")
        .filter(|r| r.starts_with([' ', '<']))?;
    let rest = rest.trim_start();
    let rest = if rest.starts_with('<') {
        &rest[rest.find('>')? + 1..]
    } else {
        rest
    };
    let target = match rest.find(" for ") {
        Some(at) => &rest[at + 5..],
        None => rest,
    };
    name_at(target, &[':']).map(|n| (OutlineKind::Class, n))
}

fn c_family<'a>(line: &'a str, lang: &str) -> Option<(OutlineKind, &'a str)> {
    let t = line.trim_start();
    if lang == "cpp" {
        if let Some(rest) = after(t, "namespace") {
            return name_at(rest, &[':']).map(|n| (OutlineKind::Module, n));
        }
        if let Some(rest) = after(t, "class") {
            return name_at(rest, &[]).map(|n| (OutlineKind::Class, n));
        }
    }
    if let Some(rest) = after(t, "struct") {
        let name = name_at(rest, &[])?;
        let tail = rest.trim_start()[name.len()..].trim();
        return (tail.is_empty() || tail.starts_with('{') || tail.starts_with(':'))
            .then_some((OutlineKind::Type, name));
    }
    if line.starts_with([' ', '\t', '#', '/', '*', '}']) || line.contains(';') || line.contains('=')
    {
        return None;
    }
    method(line)
}

fn method(line: &str) -> Option<(OutlineKind, &str)> {
    let open = line.find('(')?;
    let head = line[..open].trim_end();
    if head.contains(['=', '.', '"', '\'', ',']) || !head.contains([' ', '*', '&']) {
        return None;
    }
    let start = head
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '~' || *c == ':'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let name = &head[start..];
    let name = name.rsplit("::").next().unwrap_or(name);
    let first = head.split_whitespace().next().unwrap_or("");
    if name.is_empty() || NOT_METHODS.contains(&name) || NOT_METHODS.contains(&first) {
        return None;
    }
    let tail = line[open..].trim_end();
    (tail.ends_with('{') || tail.ends_with(')') || tail.ends_with("const"))
        .then_some((OutlineKind::Function, name))
}

fn jvm<'a>(line: &'a str, lang: &str) -> Option<(OutlineKind, &'a str)> {
    let t = strip_modifiers(line);
    for (keyword, kind) in [
        ("class", OutlineKind::Class),
        ("interface", OutlineKind::Type),
        ("enum", OutlineKind::Type),
        ("record", OutlineKind::Class),
        ("struct", OutlineKind::Type),
        ("object", OutlineKind::Class),
        ("trait", OutlineKind::Type),
        ("namespace", OutlineKind::Module),
    ] {
        if let Some(rest) = after(t, keyword) {
            return name_at(rest, &['.']).map(|n| (kind, n));
        }
    }
    if matches!(lang, "scala" | "groovy")
        && let Some(rest) = after(t, "def")
    {
        return name_at(rest, &[]).map(|n| (OutlineKind::Function, n));
    }
    if t.starts_with('@') || t.contains(';') || t.contains(" = ") {
        return None;
    }
    method(t)
}

fn keyword_name<'a>(
    line: &'a str,
    pairs: &[(&str, OutlineKind)],
    extra: &[char],
) -> Option<(OutlineKind, &'a str)> {
    let t = line.trim_start();
    pairs.iter().find_map(|(keyword, kind)| {
        let rest = after(t, keyword)?;
        name_at(rest, extra).map(|n| (*kind, n))
    })
}

fn sql(line: &str) -> Option<(OutlineKind, &str)> {
    let t = line.trim_start();
    let upper_head: String = t.chars().take(64).collect::<String>().to_ascii_uppercase();
    let rest_upper = upper_head.strip_prefix("CREATE ")?;
    let mut offset = "CREATE ".len();
    let mut rest = rest_upper;
    for skip in [
        "OR REPLACE ",
        "TEMPORARY ",
        "TEMP ",
        "UNIQUE ",
        "MATERIALIZED ",
    ] {
        if let Some(r) = rest.strip_prefix(skip) {
            offset += skip.len();
            rest = r;
        }
    }
    let (kind, word) = [
        (OutlineKind::Table, "TABLE "),
        (OutlineKind::Table, "VIEW "),
        (OutlineKind::Table, "INDEX "),
        (OutlineKind::Function, "FUNCTION "),
        (OutlineKind::Function, "PROCEDURE "),
    ]
    .into_iter()
    .find(|(_, word)| rest.starts_with(word))?;
    offset += word.len();
    let mut tail = t.get(offset..)?.trim_start();
    if tail.len() >= 14 && tail[..14].eq_ignore_ascii_case("IF NOT EXISTS ") {
        tail = &tail[14..];
    }
    let tail = tail.trim_start_matches(['"', '`', '[']);
    name_at(tail, &['.', '$']).map(|n| (kind, n))
}

fn bash(line: &str) -> Option<(OutlineKind, &str)> {
    let t = line.trim_start();
    if let Some(rest) = after(t, "function") {
        return name_at(rest, &['-', ':']).map(|n| (OutlineKind::Function, n));
    }
    let name = name_at(t, &['-', ':'])?;
    let tail = t[name.len()..].trim_start();
    (tail.starts_with("()") && tail[2..].trim_start().starts_with('{'))
        .then_some((OutlineKind::Function, name))
}

fn lisp(line: &str) -> Option<(OutlineKind, &str)> {
    let t = line.trim_start().strip_prefix('(')?;
    for (keyword, kind) in [
        ("defn-", OutlineKind::Function),
        ("defn", OutlineKind::Function),
        ("defun", OutlineKind::Function),
        ("defmacro", OutlineKind::Function),
        ("define", OutlineKind::Function),
        ("defclass", OutlineKind::Class),
        ("defstruct", OutlineKind::Type),
        ("defrecord", OutlineKind::Type),
        ("ns", OutlineKind::Module),
        ("defpackage", OutlineKind::Module),
    ] {
        if let Some(rest) = after(t, keyword) {
            let rest = rest.trim_start().trim_start_matches('(');
            return name_at(rest, &['-', '?', '!', '*', '.', '/', '>', '<']).map(|n| (kind, n));
        }
    }
    None
}

fn scripting<'a>(lang: &str, line: &'a str) -> Option<(OutlineKind, &'a str)> {
    use OutlineKind::{Class, Function, Module, Type};
    match lang {
        "perl" => keyword_name(line, &[("sub", Function), ("package", Module)], &[':']),
        "lua" => {
            let t = line.trim_start();
            let t = t.strip_prefix("local ").unwrap_or(t);
            keyword_name(t, &[("function", Function)], &['.', ':'])
        }
        "php" => {
            let t = strip_modifiers(line);
            keyword_name(
                t,
                &[
                    ("function", Function),
                    ("class", Class),
                    ("interface", Type),
                    ("trait", Type),
                ],
                &[],
            )
        }
        "ruby" => keyword_name(
            line,
            &[("def", Function), ("class", Class), ("module", Module)],
            &['.', '?', '!', ':'],
        ),
        "tcl" => keyword_name(line, &[("proc", Function)], &[':']),
        "pascal" => keyword_name(
            line,
            &[("procedure", Function), ("function", Function)],
            &['.'],
        ),
        _ => None,
    }
}

fn functional<'a>(lang: &str, line: &'a str) -> Option<(OutlineKind, &'a str)> {
    use OutlineKind::{Class, Function, Module, Type};
    match lang {
        "ocaml" if !line.starts_with([' ', '\t']) => {
            let t = line.strip_prefix("let rec ").map_or(line, |r| r);
            keyword_name(
                t,
                &[("let", Function), ("type", Type), ("module", Module)],
                &['\''],
            )
            .or_else(|| {
                (t != line)
                    .then(|| name_at(t, &['\'']))
                    .flatten()
                    .map(|n| (Function, n))
            })
        }
        "haskell" if !line.starts_with([' ', '\t']) => keyword_name(
            line,
            &[
                ("data", Type),
                ("newtype", Type),
                ("type", Type),
                ("class", Class),
                ("module", Module),
            ],
            &['.'],
        )
        .or_else(|| {
            let name = name_at(line, &['\''])?;
            line[name.len()..]
                .trim_start()
                .starts_with("::")
                .then_some((Function, name))
        }),
        "erlang" if !line.starts_with([' ', '\t', '%', '-']) => {
            let name = name_at(line, &[])?;
            line[name.len()..]
                .starts_with('(')
                .then_some((Function, name))
        }
        "r" => {
            let t = line.trim_start();
            let name = name_at(t, &['.'])?;
            let tail = t[name.len()..].trim_start();
            let tail = tail.strip_prefix("<-").or_else(|| tail.strip_prefix('='))?;
            tail.trim_start()
                .starts_with("function")
                .then_some((Function, name))
        }
        "matlab" => {
            let rest = after(line.trim_start(), "function")?;
            let rest = rest.find('=').map_or(rest, |at| &rest[at + 1..]);
            name_at(rest, &[]).map(|n| (Function, n))
        }
        _ => None,
    }
}

fn markup<'a>(lang: &str, line: &'a str) -> Option<(OutlineKind, &'a str)> {
    use OutlineKind::{Function, Module};
    match lang {
        "makefile" if !line.starts_with(['\t', ' ', '#', '.']) => {
            let (target, rest) = line.split_once(':')?;
            (!rest.starts_with(['=', ':']) && !target.contains(['=', '$', ' ']))
                .then(|| name_at(target, &['-', '.', '/']))
                .flatten()
                .map(|n| (Function, n))
        }
        "latex" => {
            let t = line.trim_start();
            ["\\chapter{", "\\section{", "\\subsection{"]
                .iter()
                .find_map(|cmd| {
                    let rest = t.strip_prefix(cmd)?;
                    let end = rest.find('}')?;
                    (end > 0).then(|| (Module, &rest[..end]))
                })
        }
        "batch" => {
            let rest = line.trim_start().strip_prefix(':')?;
            (!rest.starts_with(':'))
                .then(|| name_at(rest, &['-', '.']))
                .flatten()
                .map(|n| (Function, n))
        }
        "markdown" => {
            let t = line.trim_start_matches('#');
            (t.len() < line.len() && line.len() - t.len() <= 6 && t.starts_with(' '))
                .then(|| (Module, t.trim()))
                .filter(|(_, n)| !n.is_empty())
        }
        _ => None,
    }
}

fn other<'a>(lang: &str, line: &'a str) -> Option<(OutlineKind, &'a str)> {
    scripting(lang, line)
        .or_else(|| functional(lang, line))
        .or_else(|| markup(lang, line))
}

fn find(lang: &str, line: &str) -> Option<(OutlineKind, String)> {
    let found = match lang {
        "python" => python(line),
        "javascript" => javascript(line),
        "go" => go(line),
        "rust" => rust(line),
        "c" | "cpp" | "d" | "objc" => c_family(line, lang),
        "java" | "csharp" | "scala" | "groovy" => jvm(line, lang),
        "sql" => sql(line),
        "bash" => bash(line),
        "clojure" | "lisp" => lisp(line),
        _ => other(lang, line),
    };
    found.map(|(kind, name)| (kind, name.to_owned()))
}

pub(crate) fn extract<'a>(
    lang: &str,
    lines: impl IntoIterator<Item = (u32, &'a str)>,
) -> Vec<OutlineEntry> {
    let mut out = Vec::new();
    for (number, line) in lines {
        if out.len() >= OUTLINE_MAX {
            break;
        }
        if line.len() > 512 {
            continue;
        }
        if let Some((kind, name)) = find(lang, line)
            && let Some(item) = entry(kind, &name, number)
        {
            let repeated = out
                .last()
                .is_some_and(|last: &OutlineEntry| lang == "erlang" && last.name == item.name);
            if !repeated {
                out.push(item);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    fn names(lang: &str, source: &str) -> Vec<(OutlineKind, String)> {
        extract(
            lang,
            source
                .lines()
                .enumerate()
                .map(|(i, l)| (u32::try_from(i + 1).unwrap(), l)),
        )
        .into_iter()
        .map(|e| (e.kind, e.name))
        .collect()
    }

    fn only(lang: &str, source: &str) -> Vec<String> {
        names(lang, source).into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn languages_yield_their_definitions() {
        assert_eq!(
            only(
                "python",
                "def load(path):\n    pass\nclass Store:\n  async def run(self):"
            ),
            ["load", "Store", "run"]
        );
        assert_eq!(
            only(
                "javascript",
                "export function a() {}\nclass B {}\nconst c = (x) => x\nconst d = 5\nconst e = async () => 1"
            ),
            ["a", "B", "c", "e"]
        );
        assert_eq!(
            only(
                "go",
                "func main() {\nfunc (s *Server) Run() error {\ntype Config struct {\ntype ID int"
            ),
            ["main", "Run", "Config"]
        );
        assert_eq!(
            only(
                "rust",
                "pub fn run() {}\nstruct A;\nimpl<T> Display for Wrapper<T> {\nmod net;\npub(crate) async fn go() {}"
            ),
            ["run", "A", "Wrapper", "net", "go"]
        );
        assert_eq!(
            only(
                "sql",
                "CREATE TABLE IF NOT EXISTS users (\ncreate or replace function f()\nSELECT 1;"
            ),
            ["users", "f"]
        );
        assert_eq!(
            only("bash", "build() {\nfunction deploy {\necho x"),
            ["build", "deploy"]
        );
        assert_eq!(
            only(
                "java",
                "public class Main {\n    public static void main(String[] args) {\n        if (x) {\n        foo(bar);"
            ),
            ["Main", "main"]
        );
        assert_eq!(
            only(
                "c",
                "int main(int argc, char **argv) {\nstatic void helper(void)\nstruct point {\n  return f(x);"
            ),
            ["main", "helper", "point"]
        );
        assert_eq!(
            only("ruby", "module Net\n  class Client\n    def get(url)"),
            ["Net", "Client", "get"]
        );
        assert_eq!(
            only("clojure", "(ns app.core)\n(defn handler [req]"),
            ["app.core", "handler"]
        );
        assert_eq!(
            only("perl", "package Foo::Bar;\nsub new {"),
            ["Foo::Bar", "new"]
        );
        assert_eq!(
            only("lua", "local function helper(x)\nfunction M.run()"),
            ["helper", "M.run"]
        );
        assert_eq!(
            only(
                "haskell",
                "module Main where\nmain :: IO ()\ndata Tree = Leaf"
            ),
            ["Main", "main", "Tree"]
        );
        assert_eq!(
            only("erlang", "-module(x).\nstart(A) ->\nstart(B) ->\nstop() ->"),
            ["start", "stop"]
        );
        assert_eq!(
            only("makefile", "all: build\n\tgo build\nCC := gcc\n.PHONY: all"),
            ["all"]
        );
        assert_eq!(only("css", "body { color: red }"), Vec::<String>::new());
    }

    #[test]
    fn names_are_bounded_and_clean() {
        let long = format!("def {}():", "n".repeat(100));
        let found = names("python", &long);
        assert_eq!(found[0].1.chars().count(), NAME_MAX);
        let many: String = (0..300).fold(String::new(), |mut text, i| {
            let _ = writeln!(text, "def f{i}():");
            text
        });
        assert_eq!(names("python", &many).len(), OUTLINE_MAX);
        assert_eq!(names("python", "def a\u{200b}b():")[0].1, "a");
    }
}
