use unicode_normalization::is_nfc;
use unicode_script::{Script as Sc, UnicodeScript};

use crate::limits::URL_BYTES_MAX;
use crate::text::is_marker;

const HOST_BYTES_MAX: usize = 253;
const LABEL_MAX: usize = 63;
const LOCAL_SUFFIXES: &[&str] = &[
    ".localhost",
    ".local",
    ".localdomain",
    ".internal",
    ".lan",
    ".home.arpa",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Checked {
    pub(crate) href: String,
    pub(crate) display: String,
    pub(crate) ascii_host: String,
}

fn url_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)
    } else {
        c.is_alphanumeric() && !is_marker(c)
    }
}

fn blocks_start(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '@' | '-' | '_')
}

fn scheme_len(text: &str) -> Option<usize> {
    let head = text.as_bytes();
    if head.len() >= 7 && head[..7].eq_ignore_ascii_case(b"http://") {
        Some(7)
    } else if head.len() >= 8 && head[..8].eq_ignore_ascii_case(b"https://") {
        Some(8)
    } else {
        None
    }
}

fn trim(candidate: &str, markdown: bool) -> &str {
    let mut text = candidate;
    let mut parens: i64 = 0;
    let mut brackets: i64 = 0;
    for c in text.chars() {
        match c {
            '(' => parens += 1,
            ')' => parens -= 1,
            '[' => brackets += 1,
            ']' => brackets -= 1,
            _ => {}
        }
    }
    while let Some(last) = text.chars().next_back() {
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' if parens < 0 => {
                parens += 1;
                true
            }
            ']' if brackets < 0 => {
                brackets += 1;
                true
            }
            '*' | '_' => markdown,
            _ => false,
        };
        if !drop {
            break;
        }
        text = &text[..text.len() - last.len_utf8()];
    }
    text
}

fn candidate(line: &str, at: usize) -> Option<(usize, usize)> {
    let scheme = scheme_len(line.get(at..)?)?;
    if line[..at].chars().next_back().is_some_and(blocks_start) {
        return None;
    }
    let extent = line[at..]
        .char_indices()
        .find(|(_, c)| !url_char(*c))
        .map_or(line.len(), |(offset, _)| at + offset);
    Some((scheme, extent))
}

pub(crate) fn url_end(text: &str, at: usize) -> Option<usize> {
    candidate(text, at).map(|(_, extent)| extent)
}

pub(crate) fn link_at(line: &str, at: usize, markdown: bool) -> Option<(usize, Option<Checked>)> {
    let (scheme, extent) = candidate(line, at)?;
    let candidate = trim(&line[at..extent], markdown);
    if candidate.len() > scheme
        && let Some(checked) = check(candidate)
    {
        return Some((at + candidate.len(), Some(checked)));
    }
    Some((extent, None))
}

pub(crate) fn next_link(
    line: &str,
    from: usize,
    markdown: bool,
) -> Option<(usize, usize, Option<Checked>)> {
    let mut at = from;
    while at < line.len() {
        at += line[at..].find(['h', 'H'])?;
        if let Some((end, checked)) = link_at(line, at, markdown) {
            return Some((at, end, checked));
        }
        at += scheme_len(&line[at..]).unwrap_or(1);
    }
    None
}

fn canonical_port(port: &str) -> bool {
    !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && !port.starts_with('0')
        && port.parse::<u32>().is_ok_and(|n| (1..=65_535).contains(&n))
}

fn ascii_label(label: &str) -> Option<String> {
    let lower = label.to_ascii_lowercase();
    let ok = (1..=LABEL_MAX).contains(&lower.len())
        && lower
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !lower.starts_with('-')
        && !lower.ends_with('-');
    ok.then_some(lower)
}

fn single_script(label: &str) -> bool {
    let mut script = None;
    for c in label.chars() {
        let sc = c.script();
        if matches!(sc, Sc::Common | Sc::Inherited) {
            if c == '-' || c.is_numeric() {
                continue;
            }
            return false;
        }
        if !c.is_alphanumeric() || sc == Sc::Unknown {
            return false;
        }
        match script {
            None => script = Some(sc),
            Some(seen) if seen != sc => return false,
            Some(_) => {}
        }
    }
    script.is_some()
}

fn unicode_label(label: &str) -> Option<String> {
    if label.chars().nth(LABEL_MAX).is_some()
        || !is_nfc(label)
        || label.to_lowercase() != label
        || !single_script(label)
    {
        return None;
    }
    let encoded = punycode(label)?;
    let ascii = format!("xn--{encoded}");
    ascii_label(&ascii)
}

const BASE: u32 = 36;
const T_MIN: u32 = 1;
const T_MAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const INITIAL_BIAS: u32 = 72;
const INITIAL_N: u32 = 128;

fn digit(value: u32) -> char {
    let byte = if value < 26 {
        b'a' + u8::try_from(value).unwrap_or(0)
    } else {
        b'0' + u8::try_from(value - 26).unwrap_or(0)
    };
    char::from(byte)
}

fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    let mut delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) / 2 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + (BASE - T_MIN + 1) * delta / (delta + SKEW)
}

pub(crate) fn punycode(label: &str) -> Option<String> {
    let points: Vec<u32> = label.chars().map(u32::from).collect();
    let mut output: String = label.chars().filter(char::is_ascii).collect();
    let basic = u32::try_from(output.len()).ok()?;
    if basic > 0 {
        output.push('-');
    }
    let total = u32::try_from(points.len()).ok()?;
    let (mut current, mut delta, mut bias, mut handled) = (INITIAL_N, 0u32, INITIAL_BIAS, basic);
    while handled < total {
        let next = points.iter().copied().filter(|p| *p >= current).min()?;
        delta = delta.checked_add((next - current).checked_mul(handled + 1)?)?;
        current = next;
        for &point in &points {
            if point < current {
                delta = delta.checked_add(1)?;
            }
            if point == current {
                let mut rest = delta;
                let mut step = BASE;
                loop {
                    let threshold = if step <= bias {
                        T_MIN
                    } else if step >= bias + T_MAX {
                        T_MAX
                    } else {
                        step - bias
                    };
                    if rest < threshold {
                        break;
                    }
                    output.push(digit(threshold + (rest - threshold) % (BASE - threshold)));
                    rest = (rest - threshold) / (BASE - threshold);
                    step += BASE;
                }
                output.push(digit(rest));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        current = current.checked_add(1)?;
    }
    Some(output)
}

fn host(raw: &str) -> Option<(String, bool)> {
    if raw.is_empty() || raw.contains(['[', ']']) {
        return None;
    }
    let labels: Vec<&str> = raw.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    if labels.len() == 4
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut converted = Vec::with_capacity(labels.len());
    let mut unicode = false;
    for label in &labels {
        let ascii = if label.is_ascii() {
            ascii_label(label)?
        } else {
            unicode = true;
            unicode_label(label)?
        };
        converted.push(ascii);
    }
    let top = converted.last()?;
    let top_ok = (2..=LABEL_MAX).contains(&top.len())
        && top.bytes().all(|b| b.is_ascii_lowercase())
        || top.starts_with("xn--");
    if !top_ok {
        return None;
    }
    let joined = converted.join(".");
    if joined.len() > HOST_BYTES_MAX
        || joined == "localhost"
        || LOCAL_SUFFIXES.iter().any(|suffix| joined.ends_with(suffix))
    {
        return None;
    }
    Some((joined, unicode))
}

fn href_byte_ok(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&()*+,;=%".contains(&byte)
}

fn encode_rest(rest: &str, out: &mut String) {
    let bytes = rest.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        if byte == b'%' {
            let escape = bytes
                .get(at + 1..at + 3)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit));
            out.push_str(if escape { "%" } else { "%25" });
        } else if href_byte_ok(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[usize::from(byte >> 4)]));
            out.push(char::from(b"0123456789ABCDEF"[usize::from(byte & 15)]));
        }
    }
}

pub(crate) fn check(source: &str) -> Option<Checked> {
    if source.len() > URL_BYTES_MAX || source.contains(|c: char| c.is_whitespace() || is_marker(c))
    {
        return None;
    }
    let scheme = scheme_len(source)?;
    let after = &source[scheme..];
    let authority_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let authority = &after[..authority_end];
    if authority.contains('@') {
        return None;
    }
    let (raw_host, port) = match authority.split_once(':') {
        Some((raw_host, port)) => {
            if !canonical_port(port) {
                return None;
            }
            (raw_host, Some(port))
        }
        None => (authority, None),
    };
    let (ascii_host, unicode) = host(raw_host)?;
    let rest = &after[authority_end..];
    let mut href = String::with_capacity(source.len() + 16);
    href.push_str(&source[..scheme].to_ascii_lowercase());
    href.push_str(&ascii_host);
    if let Some(port) = port {
        href.push(':');
        href.push_str(port);
    }
    encode_rest(rest, &mut href);
    if href.len() > URL_BYTES_MAX || !href_ok(&href) {
        return None;
    }
    let display = if unicode {
        let host_start = scheme;
        let host_end = scheme + raw_host.len();
        format!(
            "{}{}{}",
            &source[..host_start],
            ascii_host,
            &source[host_end..]
        )
    } else {
        source.to_owned()
    };
    Some(Checked {
        href,
        display,
        ascii_host,
    })
}

pub(crate) fn href_ok(href: &str) -> bool {
    let Some(rest) = href
        .strip_prefix("https://")
        .or_else(|| href.strip_prefix("http://"))
    else {
        return false;
    };
    if href.len() > URL_BYTES_MAX {
        return false;
    }
    let host_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        .count();
    if host_len == 0 {
        return false;
    }
    let mut tail = &rest[host_len..];
    if let Some(port) = tail.strip_prefix(':') {
        let digits = port.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=5).contains(&digits) {
            return false;
        }
        tail = &port[digits..];
    }
    if tail.is_empty() {
        return true;
    }
    tail.starts_with(['/', '?', '#'])
        && tail
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b) && !b"\"'<>\\`".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Found {
        start: usize,
        end: usize,
        checked: Checked,
    }

    fn find(line: &str, markdown: bool, limit: usize) -> Vec<Found> {
        let mut found = Vec::new();
        let mut at = 0;
        while found.len() < limit {
            let Some((start, end, checked)) = next_link(line, at, markdown) else {
                break;
            };
            if let Some(checked) = checked {
                found.push(Found {
                    start,
                    end,
                    checked,
                });
            }
            at = end.max(start + 1);
        }
        found
    }

    fn links(line: &str) -> Vec<(String, String, String)> {
        find(line, false, 64)
            .into_iter()
            .map(|f| {
                (
                    line[f.start..f.end].to_owned(),
                    f.checked.href,
                    f.checked.display,
                )
            })
            .collect()
    }

    fn one(line: &str) -> Option<String> {
        links(line).first().map(|(_, href, _)| href.clone())
    }

    #[test]
    fn punycode_matches_rfc_3492() {
        assert_eq!(punycode("münchen").as_deref(), Some("mnchen-3ya"));
        assert_eq!(punycode("bücher").as_deref(), Some("bcher-kva"));
        assert_eq!(punycode("пример").as_deref(), Some("e1afmkfd"));
        assert_eq!(punycode("例え").as_deref(), Some("r8jz45g"));
        assert_eq!(
            punycode("ドメイン名例").as_deref(),
            Some("eckwd4c7cu47r2wf")
        );
        assert_eq!(punycode("abc").as_deref(), Some("abc-"));
    }

    #[test]
    fn plain_urls_become_links() {
        assert_eq!(
            links("see https://example.org/issues/12, thanks"),
            [(
                "https://example.org/issues/12".to_owned(),
                "https://example.org/issues/12".to_owned(),
                "https://example.org/issues/12".to_owned()
            )]
        );
        assert_eq!(
            one("(http://example.org/a_(b))").as_deref(),
            Some("http://example.org/a_(b)")
        );
        assert_eq!(
            one("[https://example.org/x]").as_deref(),
            Some("https://example.org/x")
        );
        assert_eq!(
            one("HTTPS://Example.ORG/Path").as_deref(),
            Some("https://example.org/Path")
        );
        assert_eq!(
            one("https://example.org:8443/x?a=1#f").as_deref(),
            Some("https://example.org:8443/x?a=1#f")
        );
        assert_eq!(
            one("https://example.org/ü?q=a'b").as_deref(),
            Some("https://example.org/%C3%BC?q=a%27b")
        );
        assert_eq!(
            one("https://example.org/100%").as_deref(),
            Some("https://example.org/100%25")
        );
        assert_eq!(
            one("https://example.org/%41").as_deref(),
            Some("https://example.org/%41")
        );
        assert_eq!(
            one("https://example.org.").as_deref(),
            Some("https://example.org")
        );
        assert_eq!(
            one("x https://example.org?").as_deref(),
            Some("https://example.org")
        );
    }

    #[test]
    fn dangerous_or_deceptive_urls_stay_text() {
        for line in [
            "javascript:alert(1)",
            "data:text/html,<b>",
            "vbscript:x",
            "file:///etc/passwd",
            "mailto:someone@example.org",
            "tel:+10000000000",
            "//example.org/x",
            "https://a@b.org",
            "https://user:pass@example.org/",
            "https://127.0.0.1/",
            "https://[2001:db8::1]/",
            "https://localhost/",
            "https://printer.local/",
            "https://x.internal/",
            "https://router.lan/",
            "https://nas.home.arpa/",
            "https://intranet/",
            "https://example.123/",
            "https://exa_mple.org/",
            "https://-example.org/",
            "https://example.org:0/",
            "https://example.org:080/",
            "https://example.org:70000/",
            "https://exam\u{200b}ple.org/",
            "https://pаypal.com/",
            "https://Мир.рф/",
            "xhttps://example.org/",
            "/https://example.org/",
            "a.https://example.org/",
            "_https://example.org/",
            "https://",
        ] {
            assert_eq!(one(line), None, "{line}");
        }
        let long = format!("https://example.org/{}", "a".repeat(URL_BYTES_MAX));
        assert_eq!(one(&long), None);
    }

    #[test]
    fn idn_hosts_are_shown_in_punycode() {
        let found = links("https://münchen.example/stadt");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, "https://xn--mnchen-3ya.example/stadt");
        assert_eq!(found[0].2, "https://xn--mnchen-3ya.example/stadt");
        assert_eq!(found[0].0, "https://münchen.example/stadt");
        let cyrillic = links("http://пример.рф");
        assert_eq!(cyrillic[0].1, "http://xn--e1afmkfd.xn--p1ai");
    }

    #[test]
    fn markup_characters_end_a_candidate() {
        assert_eq!(
            one("<https://example.org/a>").as_deref(),
            Some("https://example.org/a")
        );
        assert_eq!(
            one("\"https://example.org/a\"").as_deref(),
            Some("https://example.org/a")
        );
        assert_eq!(
            one("https://example.org/a<script>").as_deref(),
            Some("https://example.org/a")
        );
        assert_eq!(
            one("https://example.org/a\u{202e}b").as_deref(),
            Some("https://example.org/a")
        );
        assert_eq!(
            one("https://example.org/a\\b").as_deref(),
            Some("https://example.org/a")
        );
    }

    #[test]
    fn markdown_trims_emphasis_delimiters() {
        let found = find("**https://example.org/x**", true, 8);
        assert_eq!(found[0].checked.href, "https://example.org/x");
        let plain = find("https://example.org/x_", false, 8);
        assert_eq!(plain[0].checked.href, "https://example.org/x_");
    }

    #[test]
    fn the_recheck_accepts_only_safe_hrefs() {
        assert!(href_ok("https://example.org"));
        assert!(href_ok("http://a.b:80/x?y#z"));
        for bad in [
            "javascript:alert(1)",
            "https://",
            "https://exa mple.org",
            "https://example.org/\"",
            "https://example.org/'",
            "https://example.org/<",
            "https://example.org/`",
            "https://example.org/\\",
            "https://example.org:123456/",
            "https://example.org:/",
            "https://example.orgx y",
            "HTTPS://example.org",
            "https://example.org/é",
        ] {
            assert!(!href_ok(bad), "{bad}");
        }
    }

    #[test]
    fn limits_stop_link_detection() {
        let line = "https://a.example ".repeat(80);
        assert_eq!(find(&line, false, 64).len(), 64);
    }
}
