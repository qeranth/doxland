use crate::types::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language {
    pub id: &'static str,
    pub name: &'static str,
    pub syntect: Option<&'static str>,
}

const fn lang(id: &'static str, name: &'static str, syntect: &'static str) -> Language {
    Language {
        id,
        name,
        syntect: Some(syntect),
    }
}

pub const TEXT: &str = "text";
pub(crate) const OBJC_OR_MATLAB: &str = "m";
const TITLE_BYTES_MAX: usize = 512;
const HINT_TOKEN_MAX: usize = 16;

pub(crate) const LANGUAGES: &[Language] = &[
    Language {
        id: TEXT,
        name: "Plain text",
        syntect: None,
    },
    lang("bash", "Bash", "Bourne Again Shell (bash)"),
    lang("batch", "Batch", "Batch File"),
    lang("c", "C", "C"),
    lang("clojure", "Clojure", "Clojure"),
    lang("cpp", "C++", "C++"),
    lang("csharp", "C#", "C#"),
    lang("css", "CSS", "CSS"),
    lang("d", "D", "D"),
    lang("diff", "Diff", "Diff"),
    lang("erlang", "Erlang", "Erlang"),
    lang("go", "Go", "Go"),
    lang("groovy", "Groovy", "Groovy"),
    lang("haskell", "Haskell", "Haskell"),
    lang("html", "HTML", "HTML"),
    lang("java", "Java", "Java"),
    lang("javascript", "JavaScript", "JavaScript"),
    lang("json", "JSON", "JSON"),
    lang("latex", "LaTeX", "LaTeX"),
    lang("lisp", "Lisp", "Lisp"),
    lang("lua", "Lua", "Lua"),
    lang("makefile", "Makefile", "Makefile"),
    lang("markdown", "Markdown", "Markdown"),
    lang("matlab", "MATLAB", "MATLAB"),
    lang("objc", "Objective-C", "Objective-C"),
    lang("ocaml", "OCaml", "OCaml"),
    lang("pascal", "Pascal", "Pascal"),
    lang("perl", "Perl", "Perl"),
    lang("php", "PHP", "PHP"),
    lang("python", "Python", "Python"),
    lang("r", "R", "R"),
    lang("regex", "Regular expression", "Regular Expression"),
    lang("ruby", "Ruby", "Ruby"),
    lang("rust", "Rust", "Rust"),
    lang("scala", "Scala", "Scala"),
    lang("sql", "SQL", "SQL"),
    lang("tcl", "Tcl", "Tcl"),
    lang("xml", "XML", "XML"),
    lang("yaml", "YAML", "YAML"),
];

const ALIASES: &[(&str, &str)] = &[
    ("bat", "batch"),
    ("c++", "cpp"),
    ("cc", "cpp"),
    ("cjs", "javascript"),
    ("clj", "clojure"),
    ("cljs", "clojure"),
    ("cmd", "batch"),
    ("console", "bash"),
    ("cs", "csharp"),
    ("cxx", "cpp"),
    ("el", "lisp"),
    ("erl", "erlang"),
    ("golang", "go"),
    ("h", "c"),
    ("hpp", "cpp"),
    ("hrl", "erlang"),
    ("hs", "haskell"),
    ("htm", "html"),
    ("js", "javascript"),
    ("jsonc", "json"),
    ("lsp", "lisp"),
    ("make", "makefile"),
    ("md", "markdown"),
    ("mjs", "javascript"),
    ("mk", "makefile"),
    ("ml", "ocaml"),
    ("mli", "ocaml"),
    ("node", "javascript"),
    ("pas", "pascal"),
    ("patch", "diff"),
    ("pl", "perl"),
    ("pm", "perl"),
    ("pp", "pascal"),
    ("psql", "sql"),
    ("py", "python"),
    ("python3", "python"),
    ("rb", "ruby"),
    ("re", "regex"),
    ("regexp", "regex"),
    ("rs", "rust"),
    ("scm", "lisp"),
    ("sh", "bash"),
    ("shell", "bash"),
    ("svg", "xml"),
    ("tex", "latex"),
    ("xhtml", "html"),
    ("yml", "yaml"),
    ("zsh", "bash"),
];

const FILE_NAMES: &[(&str, &str)] = &[
    ("gemfile", "ruby"),
    ("gnumakefile", "makefile"),
    ("makefile", "makefile"),
    ("rakefile", "ruby"),
];

const TEXT_HINTS: &[(&str, &str)] = &[
    ("csv", "csv"),
    ("log", "log"),
    ("text", TEXT),
    ("tsv", "tsv"),
    ("txt", TEXT),
];

pub fn languages() -> &'static [Language] {
    LANGUAGES
}

pub fn language(id: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.id == id)
}

pub(crate) fn static_id(id: &str) -> Option<&'static str> {
    language(id).map(|language| language.id)
}

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .binary_search_by(|(known, _)| (*known).cmp(key))
        .ok()
        .map(|at| table[at].1)
}

pub(crate) fn alias(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > 32 {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower == OBJC_OR_MATLAB {
        return Some(OBJC_OR_MATLAB);
    }
    static_id(&lower)
        .filter(|id| *id != TEXT)
        .or_else(|| lookup(ALIASES, &lower))
}

fn bounded(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub fn title_hint(title: &str) -> Option<&'static str> {
    let word = bounded(title, TITLE_BYTES_MAX)
        .split_whitespace()
        .next_back()?;
    let lower = word.to_ascii_lowercase();
    if let Some(found) = lookup(FILE_NAMES, &lower) {
        return Some(found);
    }
    let (_, extension) = lower.rsplit_once('.')?;
    let token = alias(extension).or_else(|| lookup(TEXT_HINTS, extension))?;
    (token.len() <= HINT_TOKEN_MAX
        && token
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
    .then_some(token)
}

pub fn search_config(lang: Lang) -> &'static str {
    match lang {
        Lang::Ar => "arabic",
        Lang::De => "german",
        Lang::En => "english",
        Lang::Es => "spanish",
        Lang::Fr => "french",
        Lang::Hi => "hindi",
        Lang::Id => "indonesian",
        Lang::It => "italian",
        Lang::Nl => "dutch",
        Lang::PtBr => "portuguese",
        Lang::Ro => "romanian",
        Lang::Ru => "russian",
        Lang::Tr => "turkish",
        _ => "simple",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_for_lookup() {
        assert!(ALIASES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(FILE_NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(TEXT_HINTS.windows(2).all(|w| w[0].0 < w[1].0));
        for (_, id) in ALIASES.iter().chain(FILE_NAMES) {
            assert!(language(id).is_some(), "{id}");
        }
    }

    #[test]
    fn the_language_table_is_the_site_list() {
        assert_eq!(LANGUAGES.len(), 39);
        assert_eq!(LANGUAGES[0].id, TEXT);
        assert!(LANGUAGES[1..].windows(2).all(|w| w[0].id < w[1].id));
        for language in LANGUAGES {
            assert!((1..=16).contains(&language.id.len()));
            assert!(
                language
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            );
            assert_eq!(language.syntect.is_none(), language.id == TEXT);
        }
        assert_eq!(language("rust").map(|l| l.name), Some("Rust"));
        assert_eq!(language("Rust"), None);
        assert_eq!(language(""), None);
    }

    #[test]
    fn titles_give_hint_tokens() {
        for (title, expected) in [
            ("main.rs", Some("rust")),
            ("my notes SCRIPT.SH", Some("bash")),
            ("Makefile", Some("makefile")),
            ("GNUmakefile", Some("makefile")),
            ("Rakefile", Some("ruby")),
            ("Gemfile", Some("ruby")),
            ("notes.txt", Some(TEXT)),
            ("readme.TEXT", Some(TEXT)),
            ("data.csv", Some("csv")),
            ("data.tsv", Some("tsv")),
            ("server.log", Some("log")),
            ("view.m", Some(OBJC_OR_MATLAB)),
            ("lib.c++", Some("cpp")),
            ("page.htm", Some("html")),
            ("config.yml", Some("yaml")),
            ("a.json", Some("json")),
            ("x.text.py", Some("python")),
            ("notes.py ", Some("python")),
            ("settings.toml", None),
            ("script.ps1", None),
            ("main.kt", None),
            ("x.", None),
            ("python", None),
            ("", None),
            ("   ", None),
            ("ünïcode.rs", Some("rust")),
        ] {
            assert_eq!(title_hint(title), expected, "{title}");
        }
        assert_eq!(title_hint(&format!("{}.rs", "a".repeat(600))), None);
    }

    #[test]
    fn aliases_resolve_fence_strings() {
        assert_eq!(alias("Python"), Some("python"));
        assert_eq!(alias("py"), Some("python"));
        assert_eq!(alias("console"), Some("bash"));
        assert_eq!(alias("text"), None);
        assert_eq!(alias("toml"), None);
        assert_eq!(alias(""), None);
        assert_eq!(alias(&"x".repeat(33)), None);
    }

    #[test]
    fn search_configurations_are_postgres_names() {
        let allowed = [
            "simple",
            "arabic",
            "dutch",
            "english",
            "french",
            "german",
            "hindi",
            "indonesian",
            "italian",
            "portuguese",
            "romanian",
            "russian",
            "spanish",
            "turkish",
        ];
        for lang in Lang::ALL {
            assert!(allowed.contains(&search_config(*lang)));
        }
        assert_eq!(search_config(Lang::PtBr), "portuguese");
        assert_eq!(search_config(Lang::Und), "simple");
        assert_eq!(search_config(Lang::Ja), "simple");
    }
}
