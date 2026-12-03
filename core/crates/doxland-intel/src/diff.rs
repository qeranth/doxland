use crate::types::Op;

const META_PREFIXES: &[&str] = &[
    "diff ",
    "index ",
    "--- ",
    "+++ ",
    "new file mode",
    "deleted file mode",
    "similarity index",
    "rename from",
    "rename to",
    "old mode",
    "new mode",
    "Binary files",
];

fn range(text: &str) -> Option<(u32, usize)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let first = digits(text);
    if first == 0 || first > 9 {
        return None;
    }
    let mut used = first;
    let mut count = 1u32;
    if let Some(rest) = text[first..].strip_prefix(',') {
        let second = digits(rest);
        if second == 0 || second > 9 {
            return None;
        }
        count = rest[..second].parse().ok()?;
        used += 1 + second;
    }
    Some((count, used))
}

pub(crate) fn hunk(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, used) = range(rest)?;
    let rest = rest[used..].strip_prefix(" +")?;
    let (new, used) = range(rest)?;
    rest[used..].starts_with(" @@").then_some((old, new))
}

pub(crate) fn starts_at(lines: &[&str], at: usize) -> bool {
    let line = lines.get(at).copied().unwrap_or("");
    line.starts_with("diff --git ")
        || (line.starts_with("--- ")
            && lines.get(at + 1).is_some_and(|l| l.starts_with("+++ "))
            && lines.get(at + 2).is_some_and(|l| hunk(l).is_some()))
}

fn meta(line: &str) -> bool {
    META_PREFIXES.iter().any(|prefix| line.starts_with(prefix))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    pub(crate) ops: Vec<Op>,
    pub(crate) files: u32,
    pub(crate) hunks: u32,
    pub(crate) added: u32,
    pub(crate) removed: u32,
    pub(crate) valid: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Walker {
    old: u32,
    new: u32,
    in_hunk: bool,
    broken: bool,
    git_files: u32,
    plain_files: u32,
}

impl Walker {
    pub(crate) fn step(&mut self, line: &str) -> Option<Op> {
        let active = self.in_hunk && (self.old > 0 || self.new > 0);
        if active {
            let op = match line.as_bytes().first() {
                None | Some(b' ') => {
                    self.old = self.old.saturating_sub(1);
                    self.new = self.new.saturating_sub(1);
                    Op::Ctx
                }
                Some(b'-') => {
                    if self.old == 0 {
                        self.broken = true;
                    }
                    self.old = self.old.saturating_sub(1);
                    Op::Del
                }
                Some(b'+') => {
                    if self.new == 0 {
                        self.broken = true;
                    }
                    self.new = self.new.saturating_sub(1);
                    Op::Add
                }
                Some(b'\\') => Op::Note,
                Some(_) => {
                    self.broken = true;
                    self.in_hunk = false;
                    return self.step(line);
                }
            };
            return Some(op);
        }
        if line.starts_with('\\') {
            return Some(Op::Note);
        }
        if let Some((old, new)) = hunk(line) {
            self.in_hunk = true;
            self.old = old;
            self.new = new;
            return Some(Op::Hunk);
        }
        if line.starts_with("diff --git ") {
            self.git_files += 1;
            self.in_hunk = false;
            return Some(Op::Meta);
        }
        if meta(line) {
            if line.starts_with("--- ") {
                self.plain_files += 1;
            }
            self.in_hunk = false;
            return Some(Op::Meta);
        }
        match line.as_bytes().first() {
            Some(b'+') => Some(Op::Add),
            Some(b'-') => Some(Op::Del),
            Some(b' ') => Some(Op::Ctx),
            _ => None,
        }
    }

    pub(crate) fn complete(&self) -> bool {
        !self.broken && (!self.in_hunk || (self.old == 0 && self.new == 0))
    }

    pub(crate) fn in_open_hunk(&self) -> bool {
        self.in_hunk && (self.old > 0 || self.new > 0)
    }
}

pub(crate) fn extent(lines: &[&str], start: usize) -> usize {
    let mut walker = Walker::default();
    let mut end = start;
    for (at, line) in lines.iter().enumerate().skip(start) {
        let open = walker.in_open_hunk();
        if line.is_empty() && !open {
            break;
        }
        let looks = line.is_empty()
            || line.starts_with([' ', '+', '-', '\\'])
            || line.starts_with("@@")
            || meta(line);
        if !looks || walker.step(line).is_none() {
            break;
        }
        end = at + 1;
    }
    end
}

pub(crate) fn scan<'a>(lines: impl IntoIterator<Item = &'a str>) -> Scan {
    let mut walker = Walker::default();
    let mut scan = Scan::default();
    for line in lines {
        let op = walker.step(line).unwrap_or(Op::Ctx);
        match op {
            Op::Add => scan.added += 1,
            Op::Del => scan.removed += 1,
            Op::Hunk => scan.hunks += 1,
            Op::Meta | Op::Ctx | Op::Note => {}
        }
        scan.ops.push(op);
    }
    scan.files = if walker.git_files > 0 {
        walker.git_files
    } else {
        walker.plain_files
    };
    scan.valid = walker.complete() && scan.hunks > 0;
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "diff --git a/x.txt b/x.txt\nindex 1..2 100644\n--- a/x.txt\n+++ b/x.txt\n@@ -1,3 +1,3 @@\n keep\n-old\n+new\n\n\\ No newline at end of file";

    #[test]
    fn hunk_headers_parse() {
        assert_eq!(hunk("@@ -1,3 +1,4 @@ fn x"), Some((3, 4)));
        assert_eq!(hunk("@@ -1 +1 @@"), Some((1, 1)));
        assert_eq!(hunk("@@ -a +1 @@"), None);
        assert_eq!(hunk("@@ -1,3 +1,4"), None);
    }

    #[test]
    fn unified_diffs_are_scanned() {
        let lines: Vec<&str> = SAMPLE.lines().collect();
        assert!(starts_at(&lines, 0));
        assert_eq!(extent(&lines, 0), lines.len());
        let scan = scan(lines.iter().copied());
        assert_eq!(
            scan.ops,
            [
                Op::Meta,
                Op::Meta,
                Op::Meta,
                Op::Meta,
                Op::Hunk,
                Op::Ctx,
                Op::Del,
                Op::Add,
                Op::Ctx,
                Op::Note
            ]
        );
        assert_eq!(
            (scan.files, scan.hunks, scan.added, scan.removed),
            (1, 1, 1, 1)
        );
        assert!(scan.valid);
    }

    #[test]
    fn plain_unified_diffs_start_with_three_lines() {
        let lines = ["--- a", "+++ b", "@@ -1 +1 @@", "-x", "+y", "", "after"];
        assert!(starts_at(&lines, 0));
        assert_eq!(extent(&lines, 0), 5);
        assert!(!starts_at(&["--- a", "+++ b", "no hunk"], 0));
    }

    #[test]
    fn miscounted_hunks_are_invalid() {
        let scan = scan(["--- a", "+++ b", "@@ -1,2 +1,2 @@", "-x", "+y"]);
        assert!(!scan.valid);
        let deleted_dashes = scan_ok(["--- a", "+++ b", "@@ -1 +1 @@", "--- old", "+++ new"]);
        assert!(deleted_dashes);
    }

    fn scan_ok<const N: usize>(lines: [&str; N]) -> bool {
        let scan = scan(lines);
        scan.valid && scan.ops[3] == Op::Del && scan.ops[4] == Op::Add
    }
}
