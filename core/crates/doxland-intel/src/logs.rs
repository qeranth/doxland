use crate::types::Level;

const LEVEL_WINDOW: usize = 48;
const CLF_WINDOW: usize = 96;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const LEVELS: &[(&str, Level)] = &[
    ("ALERT", Level::Fatal),
    ("CRIT", Level::Fatal),
    ("CRITICAL", Level::Fatal),
    ("DBG", Level::Debug),
    ("DEBUG", Level::Debug),
    ("EMERG", Level::Fatal),
    ("ERR", Level::Error),
    ("ERROR", Level::Error),
    ("FATAL", Level::Fatal),
    ("INF", Level::Info),
    ("INFO", Level::Info),
    ("NOTICE", Level::Notice),
    ("PANIC", Level::Fatal),
    ("SEVERE", Level::Fatal),
    ("TRACE", Level::Trace),
    ("WARN", Level::Warn),
    ("WARNING", Level::Warn),
    ("WRN", Level::Warn),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Parsed {
    pub(crate) ts: Option<(usize, usize)>,
    pub(crate) level: Option<(usize, usize, Level)>,
}

impl Parsed {
    pub(crate) fn is_log(&self) -> bool {
        self.ts.is_some() || self.level.is_some()
    }
}

fn digits(bytes: &[u8], at: usize, count: usize) -> bool {
    at.checked_add(count)
        .and_then(|end| bytes.get(at..end))
        .is_some_and(|run| run.iter().all(u8::is_ascii_digit))
}

fn clock(bytes: &[u8], at: usize) -> Option<usize> {
    if !(digits(bytes, at, 2)
        && bytes.get(at + 2) == Some(&b':')
        && digits(bytes, at + 3, 2)
        && bytes.get(at + 5) == Some(&b':')
        && digits(bytes, at + 6, 2))
    {
        return None;
    }
    let mut end = at + 8;
    if matches!(bytes.get(end), Some(b'.' | b',')) {
        let fraction = bytes[end + 1..]
            .iter()
            .take(10)
            .take_while(|b| b.is_ascii_digit())
            .count();
        if (1..=9).contains(&fraction) {
            end += 1 + fraction;
        }
    }
    Some(end)
}

fn zone(bytes: &[u8], at: usize) -> usize {
    match bytes.get(at) {
        Some(b'Z') => at + 1,
        Some(b'+' | b'-') if digits(bytes, at + 1, 2) => {
            if bytes.get(at + 3) == Some(&b':') && digits(bytes, at + 4, 2) {
                at + 6
            } else if digits(bytes, at + 3, 2) {
                at + 5
            } else {
                at + 3
            }
        }
        _ => at,
    }
}

fn iso(bytes: &[u8], at: usize) -> Option<usize> {
    let separator = *bytes.get(at + 4)?;
    if !(digits(bytes, at, 4)
        && matches!(separator, b'-' | b'/')
        && digits(bytes, at + 5, 2)
        && bytes.get(at + 7) == Some(&separator)
        && digits(bytes, at + 8, 2)
        && matches!(bytes.get(at + 10), Some(b'T' | b' ')))
    {
        return None;
    }
    if separator == b'/' && bytes[at + 10] != b' ' {
        return None;
    }
    let end = clock(bytes, at + 11)?;
    Some(if separator == b'-' {
        zone(bytes, end)
    } else {
        end
    })
}

fn syslog(bytes: &[u8], at: usize) -> Option<usize> {
    let month = bytes.get(at..at + 3)?;
    if !MONTHS.iter().any(|m| m.as_bytes() == month) || bytes.get(at + 3) != Some(&b' ') {
        return None;
    }
    let day = at + 4;
    let day_end =
        if (bytes.get(day) == Some(&b' ') && digits(bytes, day + 1, 1)) || digits(bytes, day, 2) {
            day + 2
        } else if digits(bytes, day, 1) {
            day + 1
        } else {
            return None;
        };
    if bytes.get(day_end) != Some(&b' ') {
        return None;
    }
    clock(bytes, day_end + 1)
}

fn clf(bytes: &[u8], at: usize) -> Option<usize> {
    if !(bytes.get(at) == Some(&b'[')
        && digits(bytes, at + 1, 2)
        && bytes.get(at + 3) == Some(&b'/')
        && MONTHS
            .iter()
            .any(|m| bytes.get(at + 4..at + 7) == Some(m.as_bytes()))
        && bytes.get(at + 7) == Some(&b'/')
        && digits(bytes, at + 8, 4)
        && bytes.get(at + 12) == Some(&b':'))
    {
        return None;
    }
    let end = clock(bytes, at + 13)?;
    if bytes.get(end) == Some(&b' ')
        && matches!(bytes.get(end + 1), Some(b'+' | b'-'))
        && digits(bytes, end + 2, 4)
        && bytes.get(end + 6) == Some(&b']')
    {
        return Some(end + 7);
    }
    None
}

fn timestamp(line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    if let Some(end) = clf(bytes, 0) {
        return Some((0, end));
    }
    let at = usize::from(bytes.first() == Some(&b'['));
    let end = iso(bytes, at)
        .or_else(|| syslog(bytes, at))
        .or_else(|| clock(bytes, at))?;
    if bytes.get(end).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    Some((at, end))
}

fn clf_anywhere(line: &str) -> Option<(usize, usize)> {
    let window = crate::text::cut(line, CLF_WINDOW);
    let bytes = window.as_bytes();
    window
        .match_indices('[')
        .find_map(|(at, _)| clf(bytes, at).map(|end| (at, end)))
}

fn lookup(word: &str) -> Option<Level> {
    if !(3..=8).contains(&word.len()) {
        return None;
    }
    LEVELS
        .binary_search_by(|(name, _)| {
            name.bytes()
                .cmp(word.bytes().map(|b| b.to_ascii_uppercase()))
        })
        .ok()
        .map(|at| LEVELS[at].1)
}

fn level(line: &str, from: usize) -> Option<(usize, usize, Level)> {
    let window = crate::text::cut(line, LEVEL_WINDOW.max(from));
    let bytes = window.as_bytes();
    let mut at = from;
    while at < bytes.len() {
        if !bytes[at].is_ascii_alphabetic() || (at > 0 && bytes[at - 1].is_ascii_alphanumeric()) {
            at += 1;
            continue;
        }
        let end = bytes[at..]
            .iter()
            .position(|b| !b.is_ascii_alphabetic())
            .map_or(bytes.len(), |n| at + n);
        let word = &window[at..end];
        let next = bytes.get(end).copied();
        if matches!(
            bytes[at].to_ascii_uppercase(),
            b'A' | b'C' | b'D' | b'E' | b'F' | b'I' | b'N' | b'P' | b'S' | b'T' | b'W'
        ) && !next.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
            && let Some(found) = lookup(word)
        {
            let before = at.checked_sub(1).map(|p| bytes[p]);
            let bracketed = matches!(
                (before, next),
                (Some(b'['), Some(b']')) | (Some(b'<'), Some(b'>'))
            );
            let keyed = window[..at].ends_with("level=") || window[..at].ends_with("level\":\"");
            let upper = word.bytes().all(|b| b.is_ascii_uppercase());
            let leading = at == from && next == Some(b':');
            if bracketed || keyed || upper || leading {
                return Some((at, end, found));
            }
        }
        at = end;
    }
    None
}

pub(crate) fn parse(line: &str) -> Parsed {
    let ts = timestamp(line).or_else(|| clf_anywhere(line));
    let from = match ts {
        Some((_, end)) if end <= LEVEL_WINDOW => end,
        Some(_) => return Parsed { ts, level: None },
        None => 0,
    };
    Parsed {
        ts,
        level: level(line, from),
    }
}

pub(crate) fn continuation(line: &str) -> bool {
    line.starts_with([' ', '\t'])
        || ["at ", "Caused by", "Traceback", "File \"", "..."]
            .iter()
            .any(|prefix| line.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digit_runs_are_read_only_inside_the_line() {
        assert!(digits(b"a12", 1, 2));
        assert!(!digits(b"a12", 1, 3));
        assert!(!digits(b"a1x", 1, 2));
        assert!(!digits(b"12", usize::MAX, 2));
        assert!(!digits(b"12", 1, usize::MAX));
        assert_eq!(zone(b"Z", 0), 1);
        assert_eq!(zone(b"+05:30", 0), 6);
        assert_eq!(zone(b"+0530", 0), 5);
        assert_eq!(zone(b"+05", 0), 3);
        assert_eq!(zone(b"+", 0), 0);
        assert_eq!(zone(b"x", 9), 9);
    }

    fn ts(line: &str) -> Option<&str> {
        parse(line).ts.map(|(a, b)| &line[a..b])
    }

    fn lv(line: &str) -> Option<(&str, Level)> {
        parse(line).level.map(|(a, b, level)| (&line[a..b], level))
    }

    #[test]
    fn levels_are_sorted() {
        assert!(LEVELS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn timestamps_are_recognised() {
        assert_eq!(
            ts("2026-11-02T09:14:01Z INFO x"),
            Some("2026-11-02T09:14:01Z")
        );
        assert_eq!(
            ts("2026-11-02 09:14:01,123 x"),
            Some("2026-11-02 09:14:01,123")
        );
        assert_eq!(
            ts("2026-11-02T09:14:01.123456789+02:00 x"),
            Some("2026-11-02T09:14:01.123456789+02:00")
        );
        assert_eq!(
            ts("[2026-11-02T09:14:01Z INFO app] x"),
            Some("2026-11-02T09:14:01Z")
        );
        assert_eq!(ts("2026/11/02 09:14:01 x"), Some("2026/11/02 09:14:01"));
        assert_eq!(
            ts("Nov  2 09:14:01 host sshd[1]: x"),
            Some("Nov  2 09:14:01")
        );
        assert_eq!(ts("Nov 12 09:14:01 host x"), Some("Nov 12 09:14:01"));
        assert_eq!(ts("09:14:01.250 started"), Some("09:14:01.250"));
        assert_eq!(
            ts("192.0.2.1 - - [10/Oct/2026:13:55:36 -0700] \"GET / HTTP/1.1\" 200"),
            Some("[10/Oct/2026:13:55:36 -0700]")
        );
        assert_eq!(ts("2026-11-02 meeting"), None);
        assert_eq!(ts("2026-11-02 09:14 meeting"), None);
        assert_eq!(ts("12:30:00abc"), None);
        assert_eq!(ts("no time here"), None);
    }

    #[test]
    fn levels_need_log_shape() {
        assert_eq!(
            lv("2026-11-02T09:14:01Z INFO  import"),
            Some(("INFO", Level::Info))
        );
        assert_eq!(lv("[warn] disk"), Some(("warn", Level::Warn)));
        assert_eq!(lv("<err> x"), Some(("err", Level::Error)));
        assert_eq!(lv("ts=1 level=debug msg=x"), Some(("debug", Level::Debug)));
        assert_eq!(lv("Error: file not found"), Some(("Error", Level::Error)));
        assert_eq!(lv("WARNING:root:message"), Some(("WARNING", Level::Warn)));
        assert_eq!(lv("x CRITICAL y"), Some(("CRITICAL", Level::Fatal)));
        assert_eq!(lv("there was an error in the report"), None);
        assert_eq!(lv("for more info see the page"), None);
        assert_eq!(lv("INFORMATION desk"), None);
        assert_eq!(lv(&format!("{} ERROR late", "x".repeat(60))), None);
    }

    #[test]
    fn continuation_lines_are_recognised() {
        assert!(continuation("    at com.example.Main.run(Main.java:12)"));
        assert!(continuation("Caused by: java.io.IOException"));
        assert!(continuation("Traceback (most recent call last):"));
        assert!(!continuation("2026-11-02 09:14:01 x"));
    }
}
