use doxland_intel::limits::{SHOWN_BYTES_MAX, SHOWN_LINES_MAX};
use doxland_intel::{
    Block, CodeSource, Degraded, Dir, Kind, Lang, Request, Role, Script, Span, View, analyze,
    plain, search_config, summarize, title_hint,
};

use crate::common::{check, run};

const PYTHON: &str = "import json\n\ndef load(path):\n    with open(path) as handle:\n        return json.load(handle)\n\nif __name__ == \"__main__\":\n    print(load(\"config.json\"))\n";

fn kinds(content: &str, title: &str) -> (Kind, Vec<&'static str>) {
    let document = run(content, title, View::Auto);
    (
        document.kind,
        document.blocks.iter().map(Block::type_name).collect(),
    )
}

#[test]
fn short_regions_never_become_structured_blocks() {
    for content in [
        "x = 1\nprint(x)\n",
        "We tried this:\n\nx = compute(1, 2)\n\nand it failed.\n",
        "2026-11-02 09:14:01 ERROR one\n2026-11-02 09:14:02 ERROR two\n",
        "a,b,c\n1,2,3\n",
        "+ added line\n- removed line\n",
        "SELECT * FROM t;\n",
    ] {
        let (kind, blocks) = kinds(content, "");
        assert_eq!(kind, Kind::Text, "{content}");
        assert!(
            blocks.iter().all(|b| matches!(*b, "paragraph" | "pre")),
            "{content}: {blocks:?}"
        );
    }
    assert_eq!(kinds("#!/bin/sh\necho hi\n", "").0, Kind::Code);
    assert_eq!(kinds("{\"a\": 1}", "").0, Kind::Data);
    assert_eq!(kinds("diff --git a/x b/x\n", "").0, Kind::Diff);
    assert_eq!(
        kinds("Look:\n\n```\nx = 1\n```\n", "").1,
        ["paragraph", "code"]
    );
}

#[test]
fn prose_that_looks_like_code_stays_text() {
    for content in [
        "Mix 2 cups of flour with 1 tsp salt; then rest for 10 minutes.\nBake at 180 degrees (350 F) for 25 minutes; let it cool.\nServe with jam = happiness.\n",
        "Section 4.2 (a): the tenant shall pay rent on or before the 1st; see § 7.\nSection 4.3 (b): late fees apply after 5 days; see § 8.\nSection 4.4 (c): notices must be written.\n",
        "f(x) = 2x + 3 and g(x) = x^2 - 1, so f(g(2)) = 2*3 + 3 = 9.\nTherefore x != y when x > 0 && y < 0.\nWe also know that a <= b implies b >= a.\n",
        "Remember to run the backup tonight and then check the logs tomorrow.\nIf it fails again, call the help desk before noon.\nThanks for handling this!\n",
    ] {
        let (kind, blocks) = kinds(content, "");
        assert_eq!(kind, Kind::Text, "{content}");
        assert!(!blocks.contains(&"code"), "{content}");
    }
}

#[test]
fn lists_and_recipes_that_parse_as_yaml_stay_text() {
    for content in [
        "alışveriş listesi\n-----------------\n- çay (siyah, 1 kg)\n- simit x4\n- beyaz peynir\n- domates, salatalık\n- zeytinyağı\n- şeftali reçeli\n\nnot: pazartesi pazara uğra, ıspanak ucuzmuş.\n",
        "groceries\n---------\n- milk\n- eggs (a dozen)\n- bread, the brown one\n- apples\n- coffee beans\n- olive oil\n\nremember: shop closes at six.\n",
        "Recipe: lentil soup\n\nIngredients:\n  - 200 g red lentils\n  - 1 onion\n  - 2 carrots\n  - 1 l stock\n\nSteps:\n  1. Fry the onion.\n  2. Add carrots and lentils.\n  3. Pour in the stock and simmer for 20 minutes.\n",
        "Recipe: lentil soup\n\nIngredients:\n  - 200 g red lentils\n  - 1 onion\n\nSteps:\n  - fry the onion\n  - add the lentils and stock\n",
    ] {
        let (kind, blocks) = kinds(content, "");
        assert_eq!(kind, Kind::Text, "{content}");
        assert!(
            blocks.iter().all(|b| matches!(*b, "paragraph" | "pre")),
            "{content}: {blocks:?}"
        );
    }
    let turkish = run(
        "alışveriş listesi\n-----------------\n- çay (siyah, 1 kg)\n- simit x4\n- beyaz peynir\n- domates, salatalık\n- zeytinyağı\n- şeftali reçeli\n\nnot: pazartesi pazara uğra, ıspanak ucuzmuş.\n",
        "",
        View::Auto,
    );
    assert_eq!(turkish.lang, Lang::Tr);
    assert_eq!(
        kinds(
            "services:\n  db:\n    image: postgres:18\n    ports:\n      - \"5432:5432\"\n    environment:\n      POSTGRES_DB: notes\n",
            ""
        )
        .0,
        Kind::Data
    );
    assert_eq!(
        kinds(
            "stages:\n  - test\n  - build\ntest:\n  stage: test\n  image: python:3.13\n  script:\n    - pip install -r requirements.txt\n    - pytest -q\nbuild:\n  stage: build\n  script:\n    - docker build -t app:$CI_COMMIT_SHA .\n    - ./deploy.sh staging && ./notify.sh done now\n",
            ""
        )
        .0,
        Kind::Data
    );
}

#[test]
fn title_hints_never_decide_against_the_content() {
    let prose = "Dear neighbours,\n\nthe garden party moves to Sunday because of the rain.\nPlease bring a chair if you can.\n\nThanks!\n";
    for title in [
        "notes.py",
        "main.rs",
        "data.json",
        "server.log",
        "change.diff",
        "table.csv",
        "README.md",
    ] {
        assert_eq!(kinds(prose, title).0, Kind::Text, "{title}");
    }
    assert_eq!(kinds(PYTHON, "notes.txt").0, Kind::Code);
    assert_eq!(kinds(PYTHON, "").0, Kind::Code);
    assert_eq!(title_hint("notes.py"), Some("python"));
    assert_eq!(title_hint("my Makefile"), Some("makefile"));
    assert_eq!(title_hint("view.M"), Some("m"));
    assert_eq!(title_hint("readme.txt"), Some("text"));
    assert_eq!(title_hint("table.CSV"), Some("csv"));
    assert_eq!(title_hint("build.log"), Some("log"));
    assert_eq!(title_hint("app.kt"), None);
    assert_eq!(title_hint(""), None);
    assert!(
        ["a.py", "b.tex", "c.yml", "d.htm", "e.h", "f.c++"]
            .iter()
            .all(|t| title_hint(t).is_some_and(|h| h.len() <= 16
                && h.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())))
    );
}

#[test]
fn every_alias_of_the_table_is_a_title_hint() {
    let table = [
        ("py", "python"),
        ("python3", "python"),
        ("sh", "bash"),
        ("shell", "bash"),
        ("zsh", "bash"),
        ("console", "bash"),
        ("js", "javascript"),
        ("mjs", "javascript"),
        ("cjs", "javascript"),
        ("node", "javascript"),
        ("c++", "cpp"),
        ("cc", "cpp"),
        ("cxx", "cpp"),
        ("hpp", "cpp"),
        ("h", "c"),
        ("cs", "csharp"),
        ("rb", "ruby"),
        ("yml", "yaml"),
        ("jsonc", "json"),
        ("htm", "html"),
        ("xhtml", "html"),
        ("svg", "xml"),
        ("golang", "go"),
        ("rs", "rust"),
        ("pl", "perl"),
        ("pm", "perl"),
        ("hs", "haskell"),
        ("ml", "ocaml"),
        ("mli", "ocaml"),
        ("erl", "erlang"),
        ("hrl", "erlang"),
        ("clj", "clojure"),
        ("cljs", "clojure"),
        ("el", "lisp"),
        ("lsp", "lisp"),
        ("scm", "lisp"),
        ("bat", "batch"),
        ("cmd", "batch"),
        ("mk", "makefile"),
        ("make", "makefile"),
        ("tex", "latex"),
        ("md", "markdown"),
        ("patch", "diff"),
        ("pas", "pascal"),
        ("pp", "pascal"),
        ("psql", "sql"),
        ("re", "regex"),
        ("regexp", "regex"),
        ("m", "m"),
    ];
    for (extension, id) in table {
        assert_eq!(
            title_hint(&format!("file.{extension}")),
            Some(id),
            "{extension}"
        );
    }
    for language in doxland_intel::languages() {
        let expected = if language.id == "text" {
            "text"
        } else {
            language.id
        };
        assert_eq!(
            title_hint(&format!("file.{}", language.id)),
            Some(expected),
            "{}",
            language.id
        );
    }
    for extension in ["kt", "ps1", "toml", "swift"] {
        assert_eq!(
            title_hint(&format!("file.{extension}")),
            None,
            "{extension}"
        );
    }
}

#[test]
fn fenced_code_is_never_downgraded() {
    let content = "Here is the thing I mentioned:\n\n```python\nx\n```\n\nThanks.\n";
    let document = run(content, "", View::Auto);
    let code = document.blocks.iter().find_map(|b| match b {
        Block::Code(code) => Some(code),
        _ => None,
    });
    let code = code.unwrap();
    assert_eq!(
        (code.source, code.fence.as_deref(), code.from, code.to),
        (CodeSource::Fence, Some("python"), 4, 4)
    );
    assert_eq!(code.lang, "python");
}

#[test]
fn whole_code_documents_are_one_code_block() {
    let document = run(PYTHON, "", View::Auto);
    assert_eq!((document.kind, document.code_lang), (Kind::Code, "python"));
    assert!(document.confidence >= 60);
    assert_eq!(document.blocks.len(), 1);
    let Block::Code(code) = &document.blocks[0] else {
        panic!("expected code");
    };
    assert!(code.outline.iter().any(|o| o.name == "load" && o.line == 3));
}

fn one_code_block(content: &str) -> (Kind, &'static str, Vec<(&'static str, u32, u32)>) {
    let document = run(content, "", View::Auto);
    let blocks = document
        .blocks
        .iter()
        .map(|b| (b.type_name(), b.from(), b.to()))
        .collect();
    (document.kind, document.code_lang, blocks)
}

#[test]
fn comment_blocks_and_docstrings_stay_with_their_code() {
    let java = "package org.example.shelf;\n\nimport java.util.List;\n\n/**\n * Hält die Bücher eines Regals in der Reihenfolge, in der sie eingestellt wurden.\n * Doppelte Titel sind erlaubt.\n */\npublic class Regal {\n    private final List<String> titel = new java.util.ArrayList<>();\n\n    public void einstellen(String buch) {\n        titel.add(buch);\n    }\n\n    public int anzahl() {\n        return titel.size();\n    }\n}\n";
    assert_eq!(
        one_code_block(java),
        (Kind::Code, "java", vec![("code", 1, 19)])
    );
    let python = "\"\"\"\nOutils pour ranger les photos par date de prise de vue.\nLes fichiers sans date sont laissés à leur place, rien n'est supprimé.\n\"\"\"\n\nimport os\nimport shutil\n\n\ndef ranger(dossier, cible):\n    for nom in sorted(os.listdir(dossier)):\n        chemin = os.path.join(dossier, nom)\n        if os.path.isfile(chemin):\n            shutil.move(chemin, os.path.join(cible, nom))\n";
    assert_eq!(
        one_code_block(python),
        (Kind::Code, "python", vec![("code", 1, 14)])
    );
    let script = "# Kopiert die Fotos der Woche auf die externe Platte\n# und löscht nichts, auch wenn die Platte voll ist.\n\nset -euo pipefail\nSRC=\"$HOME/Bilder\"\nDEST=\"/media/platte/fotos\"\nmkdir -p \"$DEST\"\nrsync -a --ignore-existing \"$SRC/\" \"$DEST/\"\necho \"fertig: $(date +%F)\"\n";
    assert_eq!(
        one_code_block(script),
        (Kind::Code, "bash", vec![("code", 1, 9)])
    );
    let make = "# Erzeugt das Handbuch\nPANDOC := pandoc\nQUELLEN := $(wildcard kapitel/*.md)\n\nhandbuch.pdf: $(QUELLEN)\n\t$(PANDOC) -o $@ $^\n\nalles: handbuch.pdf liesmich.pdf\n\nliesmich.pdf: liesmich.md\n\t$(PANDOC) -o $@ $<\n";
    assert_eq!(
        one_code_block(make),
        (Kind::Code, "makefile", vec![("code", 1, 11)])
    );
}

#[test]
fn comment_shaped_prose_never_becomes_code() {
    for content in [
        "Things to pack for the weekend:\n  * the blue tent and its poles\n  * two sleeping bags, the warm ones\n  * a stove; check the gas first!\n",
        "# Garden notes\n\nThe beans came up after nine days this year, which is late.\nNext spring we sow them in pots indoors first.\n",
        "-- a note from the night shift --\n\nThe printer on the second floor jams with thick paper.\nPlease use the one by the kitchen until Monday.\n",
    ] {
        let (kind, blocks) = kinds(content, "");
        assert_eq!(kind, Kind::Text, "{content}");
        assert!(!blocks.contains(&"code"), "{content}: {blocks:?}");
    }
}

#[test]
fn justified_prose_is_not_a_table() {
    let justified = "Our  library  will  close  early  on  Friday  because  the  heating  engineers  need\nthe  building  for  the  afternoon.  Returns  can  still  go  into  the  box  next  to\nthe  main  door,  and  the  children's  reading  hour  moves  to  Saturday  morning  as\nusual  for  the  winter  months.\n";
    assert_eq!(kinds(justified, "").1, ["paragraph"]);
    let table = "Day        Opens   Closes\nMonday     09:00   18:00\nTuesday    09:00   20:00\nSaturday   10:00   14:00\n";
    assert_eq!(kinds(table, "").1, ["pre"]);
}

#[test]
fn urls_and_invisible_characters_do_not_decide_the_language() {
    let lang = |content: &str| run(content, "", View::Auto).lang;
    let arabic = "يمكنكم قراءة التقرير الكامل عن مشروع الحديقة على https://garden.example.org/reports/2026/autumn-planting-summary ويوجد ملخص قصير على https://example.net/news/community-garden-update?lang=ar&page=2 لمن لا يملك الوقت.\n";
    assert_eq!(lang(arabic), Lang::Ar);
    let hidden: String = "The town council meets again on Thursday evening to discuss the new cycle lanes along the river."
        .chars()
        .flat_map(|c| [c, '\u{200b}'])
        .collect();
    assert_eq!(lang(&format!("{hidden}\n")), Lang::En);
    let russian = "После обновления сервер Grafana снова показывает пустые графики, а Prometheus пишет scrape timeout для node exporter. Я перезапустил оба сервиса, но это не помогло, поэтому завтра проверю настройки сети.\n";
    assert_eq!(lang(russian), Lang::Ru);
    let halves = "The workshop starts at ten in the main hall.\nتبدأ الورشة في الساعة العاشرة في القاعة الكبيرة.\n";
    assert_eq!(lang(halves), Lang::Und);
}

#[test]
fn the_three_views_share_the_top_level_values() {
    let content = "The importer stops at row two.\n\n```python\ndef load(path):\n    return open(path)\n```\n\nThanks!\n";
    let auto = run(content, "", View::Auto);
    let text = run(content, "", View::Text);
    let code = run(content, "", View::Code);
    assert_eq!(auto.summary(), text.summary());
    assert_eq!(auto.summary(), code.summary());
    assert!(
        text.blocks
            .iter()
            .all(|b| matches!(b, Block::Paragraph(_) | Block::Pre(_)))
    );
    assert!(
        matches!(&text.blocks[1], Block::Pre(p) if p.role == Role::Indent && p.from == 3 && p.to == 6)
    );
    assert_eq!(code.blocks.len(), 1);
    let syntax = analyze(
        &Request {
            content,
            title: "",
            view: View::Code,
            syntax: Some("rust"),
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || false,
    );
    assert!(matches!(&syntax.blocks[0], Block::Code(c) if c.lang == "rust" && c.confidence == 100));
    let unknown = analyze(
        &Request {
            content,
            title: "",
            view: View::Code,
            syntax: Some("klingon"),
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || false,
    );
    assert_eq!(unknown.to_json(), code.to_json());
}

#[test]
fn shown_bounds_truncate_without_changing_the_statistics() {
    let content = "word\n".repeat(50);
    let bounded = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: 10,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || false,
    );
    assert_eq!(
        (bounded.shown.lines, bounded.shown.bytes, bounded.truncated),
        (10, 50, true)
    );
    assert_eq!(bounded.stats.lines, 50);
    assert_eq!(check(&bounded, &content), Ok(()));
    let bytes = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: SHOWN_LINES_MAX,
            max_bytes: 12,
        },
        &mut || false,
    );
    assert_eq!((bytes.shown.lines, bytes.shown.bytes), (2, 10));
    let clamped = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: 0,
            max_bytes: 0,
        },
        &mut || false,
    );
    assert_eq!(clamped.shown.lines, 0);
    assert!(clamped.blocks.is_empty() && clamped.truncated);
    let wide = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: u32::MAX,
            max_bytes: u32::MAX,
        },
        &mut || false,
    );
    assert_eq!((wide.shown.lines, wide.truncated), (50, false));
}

#[test]
fn cancellation_degrades_to_continuation_blocks() {
    let content = format!("{PYTHON}\n").repeat(400);
    let mut polls = 0;
    let document = analyze(
        &Request {
            content: &content,
            title: "",
            view: View::Auto,
            syntax: None,
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        },
        &mut || {
            polls += 1;
            true
        },
    );
    assert!(polls > 0);
    assert_eq!(document.degraded, Some(Degraded::Time));
    assert_eq!(check(&document, &content), Ok(()));
    assert_eq!(document.shown.lines, document.stats.lines);
}

#[test]
fn oversized_windows_degrade_by_size() {
    let content = "We met on Friday and talked about the garden for a while.\n".repeat(6_000);
    let document = run(&content, "", View::Auto);
    assert_eq!(document.degraded, Some(Degraded::Size));
    assert_eq!(check(&document, &content), Ok(()));
    assert_eq!(document.kind, Kind::Text);
}

#[test]
fn plain_is_a_classification_free_fallback() {
    let content = "\u{feff}Line one https://example.org/x\nمرحبا\n\nthird \u{202e}x\n";
    for view in [View::Auto, View::Text, View::Code] {
        let document = plain(&Request {
            content,
            title: "",
            view,
            syntax: None,
            max_lines: SHOWN_LINES_MAX,
            max_bytes: SHOWN_BYTES_MAX,
        });
        assert_eq!(check(&document, content), Ok(()), "{view:?}");
        assert_eq!(
            (
                document.kind,
                document.confidence,
                document.lang,
                document.code_lang
            ),
            (Kind::Text, 0, Lang::Und, "text")
        );
        assert_eq!(document.degraded, Some(Degraded::Plain));
        assert_eq!(document.stats, run(content, "", View::Auto).stats);
        if view != View::Code {
            assert!(
                document
                    .blocks
                    .iter()
                    .all(|b| matches!(b, Block::Paragraph(p) if !p.reflow && p.lang.is_none()))
            );
            assert!(
                matches!(&document.blocks[0], Block::Paragraph(p) if p.lines[0].iter().any(|s| matches!(s, Span::Link(_))))
            );
        }
    }
    let code = plain(&Request {
        content,
        title: "",
        view: View::Code,
        syntax: Some("go"),
        max_lines: SHOWN_LINES_MAX,
        max_bytes: SHOWN_BYTES_MAX,
    });
    assert!(matches!(&code.blocks[0], Block::Code(c) if c.lang == "go"));
}

#[test]
fn summarize_matches_the_auto_document() {
    for content in [
        PYTHON,
        "",
        "hello world\n",
        "مرحبا بكم في الموقع وشكرا لكم\n",
        "日本語のテキストです。\n",
    ] {
        let summary = summarize(content, "x.py", &mut || false);
        assert_eq!(summary, run(content, "x.py", View::Auto).summary());
    }
}

#[test]
fn language_script_and_direction_are_detected() {
    let cases = [
        (
            "Dear neighbours, the garden party moves to Sunday because of the rain. Please bring a chair if you can and maybe something to share.",
            Lang::En,
            Script::Latn,
            Dir::Ltr,
        ),
        (
            "Sevgili komşular, yağmur yüzünden bahçe partisi pazar gününe kaydı. Lütfen gelirken bir sandalye ve paylaşacak bir şey getirin.",
            Lang::Tr,
            Script::Latn,
            Dir::Ltr,
        ),
        (
            "جيراننا الأعزاء، تم نقل حفلة الحديقة إلى يوم الأحد بسبب المطر. يرجى إحضار كرسي إذا استطعتم وشيء للمشاركة.",
            Lang::Ar,
            Script::Arab,
            Dir::Rtl,
        ),
        (
            "Дорогие соседи, из-за дождя праздник в саду переносится на воскресенье. Пожалуйста, принесите стул, если можете.",
            Lang::Ru,
            Script::Cyrl,
            Dir::Ltr,
        ),
        (
            "親愛なる皆さん、雨のため庭のパーティーは日曜日に変更になりました。椅子を持ってきてください。",
            Lang::Ja,
            Script::Jpan,
            Dir::Ltr,
        ),
    ];
    for (content, lang, script, dir) in cases {
        let document = run(content, "", View::Auto);
        assert_eq!(
            (document.lang, document.script, document.dir),
            (lang, script, dir),
            "{content}"
        );
        assert!(document.lang_confidence >= 50);
    }
    let short = run("hi there", "", View::Auto);
    assert_eq!((short.lang, short.script), (Lang::Und, Script::Latn));
    assert_eq!(run("12345 !!!", "", View::Auto).script, Script::Zyyy);
    assert_eq!(search_config(Lang::PtBr), "portuguese");
    assert_eq!(search_config(Lang::Ja), "simple");
    assert_eq!(search_config(Lang::Und), "simple");
}

#[test]
fn span_and_block_caps_degrade_gracefully() {
    let markers = format!("{}\n", "a\u{200b}".repeat(400));
    let document = run(&markers, "", View::Auto);
    assert_eq!(document.degraded, Some(Degraded::Spans));
    assert_eq!(check(&document, &markers), Ok(()));
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("expected a paragraph");
    };
    assert!((250..=256).contains(&paragraph.lines[0].len()));
    let Some(Span::Text(tail)) = paragraph.lines[0].last() else {
        panic!("expected a closing text span");
    };
    assert!(tail.contains('\u{fffd}') && !tail.contains('\u{200b}'));
    let many = "one short paragraph here\n\n".repeat(2_500);
    let document = run(&many, "", View::Auto);
    assert_eq!(document.blocks.len(), 2_000);
    assert_eq!(check(&document, &many), Ok(()));
    let Some(Block::Paragraph(last)) = document.blocks.last() else {
        panic!("expected a final paragraph");
    };
    assert!(!last.reflow && last.lang.is_none() && last.lines.iter().any(Vec::is_empty));
    assert_eq!((last.to, document.shown.lines), (4_999, 5_000));
}
