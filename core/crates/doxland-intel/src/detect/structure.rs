use crate::data::json::{self, Root};

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

pub(crate) fn hunk_header(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("@@ -") else {
        return false;
    };
    let range = |text: &str| -> Option<usize> {
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let first = digits(text);
        if first == 0 {
            return None;
        }
        let mut used = first;
        if text[first..].starts_with(',') {
            let second = digits(&text[first + 1..]);
            if second == 0 {
                return None;
            }
            used += 1 + second;
        }
        Some(used)
    };
    let Some(old) = range(rest) else {
        return false;
    };
    let Some(rest) = rest[old..].strip_prefix(" +") else {
        return false;
    };
    let Some(new) = range(rest) else {
        return false;
    };
    rest[new..].starts_with(" @@")
}

fn unified(lines: &[&str]) -> bool {
    lines.iter().any(|line| line.starts_with("diff --git "))
        || lines
            .windows(3)
            .any(|w| w[0].starts_with("--- ") && w[1].starts_with("+++ ") && hunk_header(w[2]))
}

pub(crate) fn detect(content: &str, lines: &[&str]) -> Option<(&'static str, u8)> {
    if matches!(
        json::check_lenient(content),
        Some(Root::Object | Root::Array)
    ) {
        return Some(("json", 99));
    }
    let head = content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .trim_start();
    if head.starts_with("<?xml") {
        return Some(("xml", 98));
    }
    if starts_with_ignore_case(head, "<!doctype html") || starts_with_ignore_case(head, "<html") {
        return Some(("html", 98));
    }
    if unified(lines) {
        return Some(("diff", 98));
    }
    if head.starts_with("<?php") {
        return Some(("php", 98));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(content: &str) -> Option<&'static str> {
        let lines: Vec<&str> = content.lines().collect();
        detect(content, &lines).map(|(id, _)| id)
    }

    #[test]
    fn structural_forms_are_recognised() {
        assert_eq!(run("{\"a\": [1, 2]}\n"), Some("json"));
        assert_eq!(run("[]"), Some("json"));
        assert_eq!(run("42"), None);
        assert_eq!(run("\u{feff}  <?xml version=\"1.0\"?><a/>"), Some("xml"));
        assert_eq!(run("<!DOCTYPE HTML>\n<p>x"), Some("html"));
        assert_eq!(run("<HTML><body>"), Some("html"));
        assert_eq!(run("diff --git a/x b/x\n"), Some("diff"));
        assert_eq!(run("--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n"), Some("diff"));
        assert_eq!(run("--- a/x\n+++ b/x\n@@ -1 +1 @@ fn\n"), Some("diff"));
        assert_eq!(run("--- a/x\n+++ b/x\n@@ -a +1 @@\n"), None);
        assert_eq!(run("<?php echo 1;"), Some("php"));
        assert_eq!(run("plain words"), None);
    }
}
