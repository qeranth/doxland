use doxland_intel::{Block, Document, Kind, Link, Span, View};

use crate::common::{href_ok, run};

fn links(document: &Document) -> Vec<Link> {
    let mut found = Vec::new();
    for block in &document.blocks {
        let lines: Vec<&Vec<Span>> = match block {
            Block::Paragraph(b) => b.lines.iter().collect(),
            Block::Pre(b) => b.lines.iter().collect(),
            Block::Heading(b) => vec![&b.spans],
            Block::List(b) => b.items.iter().flat_map(|i| i.lines.iter()).collect(),
            Block::Quote(b) => b.lines.iter().collect(),
            _ => Vec::new(),
        };
        for line in lines {
            for span in line {
                if let Span::Link(link) = span {
                    found.push((**link).clone());
                }
            }
        }
    }
    found
}

fn in_prose(url: &str) -> Vec<Link> {
    links(&run(
        &format!("Please read {url} before the meeting on Friday."),
        "",
        View::Auto,
    ))
}

fn only(url: &str) -> Option<Link> {
    let found = in_prose(url);
    assert!(found.len() <= 1, "{url}: {found:?}");
    found.into_iter().next()
}

#[test]
fn plain_http_and_https_urls_are_links() {
    let link = only("https://example.org/issues/12").unwrap();
    assert_eq!(link.href, "https://example.org/issues/12");
    assert_eq!(link.source, "https://example.org/issues/12");
    assert_eq!(link.display, link.source);
    assert_eq!(
        only("HTTP://Example.ORG/Path").unwrap().href,
        "http://example.org/Path"
    );
    assert_eq!(
        only("https://example.org:8443/a?b=1#c").unwrap().href,
        "https://example.org:8443/a?b=1#c"
    );
}

#[test]
fn dangerous_schemes_never_link() {
    for url in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "data:text/html,<script>x</script>",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
        "mailto:someone@example.org",
        "tel:+10000000000",
        "sms:+10000000000",
        "ftp://example.org/file",
        "//example.org/protocol-relative",
        "javascript://example.org/%0aalert(1)",
    ] {
        assert!(in_prose(url).is_empty(), "{url}");
    }
}

#[test]
fn user_information_and_unsafe_hosts_never_link() {
    for url in [
        "https://a@b.example",
        "https://user:pass@example.org/",
        "https://example.org@evil.example/",
        "https://127.0.0.1/",
        "http://192.0.2.10:8080/x",
        "https://[2001:db8::1]/",
        "https://localhost/",
        "https://printer.local/",
        "https://router.lan/",
        "https://box.home.arpa/",
        "https://db.internal/",
        "https://dev.localhost/",
        "https://intranet/",
        "https://example.c/",
        "https://example.123/",
        "https://-bad.example/",
        "https://bad-.example/",
        "https://example.org:0/",
        "https://example.org:65536/",
        "https://example.org:080/",
    ] {
        assert!(in_prose(url).is_empty(), "{url}");
    }
}

#[test]
fn idn_hosts_show_punycode_and_refuse_mixed_scripts() {
    let link = only("https://münchen.example/weg").unwrap();
    assert_eq!(link.href, "https://xn--mnchen-3ya.example/weg");
    assert_eq!(link.display, "https://xn--mnchen-3ya.example/weg");
    assert_eq!(link.source, "https://münchen.example/weg");
    for url in [
        "https://pаypal.example/",
        "https://gооgle.example/",
        "https://аpple.com/",
        "https://München.example/",
        "https://e\u{301}cole.example/",
    ] {
        assert!(in_prose(url).is_empty(), "{url}");
    }
    let long = format!("https://{}.example/", "ü".repeat(70));
    assert!(in_prose(&long).is_empty());
}

#[test]
fn bidi_and_invisible_characters_end_urls() {
    for (text, href) in [
        (
            "https://example.org/a\u{202e}gpj.exe",
            "https://example.org/a",
        ),
        ("https://example.org/a\u{200b}b", "https://example.org/a"),
        ("https://exa\u{200d}mple.org/", ""),
        ("https://example.org/\u{2066}x", "https://example.org/"),
    ] {
        let found = in_prose(text);
        if href.is_empty() {
            assert!(found.is_empty(), "{text:?}");
        } else {
            assert_eq!(found.len(), 1, "{text:?}");
            assert_eq!(found[0].href, href);
        }
    }
}

#[test]
fn quotes_brackets_and_trailing_punctuation_are_handled() {
    assert_eq!(
        only("https://example.org/a.").unwrap().href,
        "https://example.org/a"
    );
    assert_eq!(
        only("https://example.org/a,").unwrap().href,
        "https://example.org/a"
    );
    assert_eq!(
        only("(https://example.org/a)").unwrap().href,
        "https://example.org/a"
    );
    assert_eq!(
        only("(https://example.org/a_(b))").unwrap().href,
        "https://example.org/a_(b)"
    );
    assert_eq!(
        only("https://example.org/a?x='1'").unwrap().href,
        "https://example.org/a?x=%271"
    );
    assert_eq!(
        only("\"https://example.org/q\"").unwrap().href,
        "https://example.org/q"
    );
    assert_eq!(
        only("<https://example.org/q>").unwrap().href,
        "https://example.org/q"
    );
    assert_eq!(
        only("https://example.org/ü").unwrap().href,
        "https://example.org/%C3%BC"
    );
    assert_eq!(
        only("https://example.org/100%").unwrap().href,
        "https://example.org/100%25"
    );
    assert!(in_prose("xhttps://example.org/").is_empty());
    assert!(in_prose("a/https://example.org/").is_empty());
    for link in in_prose("https://example.org/<script>\"x\"`y`\\z") {
        assert!(href_ok(&link.href), "{}", link.href);
    }
}

#[test]
fn overlong_urls_and_link_caps_are_enforced() {
    let long = format!("https://example.org/{}", "a".repeat(3_000));
    assert!(in_prose(&long).is_empty());
    let many = "https://example.org/x ".repeat(100);
    let document = run(&many, "", View::Auto);
    assert_eq!(links(&document).len(), 64);
}

#[test]
fn markdown_labels_cannot_impersonate_addresses() {
    let markdown = "# Notes\n\n- see [the docs](https://example.org/docs)\n- and [https://bank.example](https://evil.example/login)\n- also [bank.example](https://evil.example/)\n- or [log in at bank.example now](https://evil.example/in)\n\n> quote with *emphasis* and `code`\n";
    let document = run(markdown, "", View::Auto);
    assert_eq!(document.kind, Kind::Markdown);
    let found = links(&document);
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(found[0].display, "the docs (example.org)");
    assert_eq!(found[0].source, "[the docs](https://example.org/docs)");
    assert_eq!(found[1].display, "https://evil.example/login");
    assert_eq!(found[2].display, "https://evil.example/");
    assert_eq!(found[3].display, "https://evil.example/in");
    let hidden = run(
        "# A\n\n- [x](javascript:alert(1))\n- ![img](https://example.org/a.png)\n- **b** `c`\n",
        "",
        View::Auto,
    );
    assert!(links(&hidden).is_empty());
}

#[test]
fn links_never_appear_in_code_logs_diffs_or_data() {
    let code = "#!/usr/bin/env python3\nimport urllib.request\nURL = \"https://example.org/api\"\nprint(urllib.request.urlopen(URL).read())\n";
    let log = "2026-11-02T09:14:01Z INFO GET https://example.org/a\n2026-11-02T09:14:02Z WARN slow https://example.org/b\n2026-11-02T09:14:03Z ERROR failed https://example.org/c\n";
    let json = "{\"url\": \"https://example.org/x\", \"n\": 1}\n";
    let diff =
        "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-https://example.org/old\n+https://example.org/new\n";
    for content in [code, log, json, diff] {
        for view in [View::Auto, View::Code] {
            let document = run(content, "", view);
            assert!(links(&document).is_empty(), "{content}");
        }
    }
}
