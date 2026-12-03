use std::collections::HashMap;

#[derive(Debug)]
pub(crate) struct Lines<'a> {
    text: &'a str,
    ends: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str) -> Lines<'a> {
        let mut ends: Vec<usize> = text
            .bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n')
            .map(|(at, _)| at + 1)
            .collect();
        if ends.last().copied().unwrap_or(0) < text.len() {
            ends.push(text.len());
        }
        Lines { text, ends }
    }

    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn get(&self, index: usize) -> &'a str {
        let start = match index {
            0 => 0,
            _ => self.ends.get(index - 1).copied().unwrap_or(self.text.len()),
        };
        let end = self.ends.get(index).copied().unwrap_or(self.text.len());
        self.text.get(start..end).unwrap_or_default()
    }

    pub(crate) fn display(&self, index: usize) -> &'a str {
        let line = self.get(index);
        let line = line.strip_suffix('\n').unwrap_or(line);
        line.strip_suffix('\r').unwrap_or(line)
    }

    pub(crate) fn same(&self, i: usize, j: usize) -> bool {
        self.get(i) == self.get(j)
    }

    pub(crate) fn blank(&self, index: usize) -> bool {
        self.get(index)
            .bytes()
            .all(|byte| byte.is_ascii_whitespace())
    }
}

pub(crate) fn common_prefix(a: &Lines<'_>, b: &Lines<'_>) -> usize {
    (0..a.len().min(b.len()))
        .take_while(|&i| a.get(i) == b.get(i))
        .count()
}

pub(crate) fn common_suffix(a: &Lines<'_>, b: &Lines<'_>, prefix: usize) -> usize {
    let room = a.len().min(b.len()) - prefix;
    (0..room)
        .take_while(|&i| a.get(a.len() - 1 - i) == b.get(b.len() - 1 - i))
        .count()
}

pub(crate) fn intern<'a>(
    a: &Lines<'a>,
    a_range: core::ops::Range<usize>,
    b: &Lines<'a>,
    b_range: core::ops::Range<usize>,
) -> (Vec<u32>, Vec<u32>) {
    let mut ids: HashMap<&'a str, u32> = HashMap::new();
    let mut id_of = |line: &'a str| {
        let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        *ids.entry(line).or_insert(next)
    };
    let left = a_range.map(|i| id_of(a.get(i))).collect();
    let right = b_range.map(|i| id_of(b.get(i))).collect();
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_final_newline_belongs_to_the_last_line() {
        let lines = Lines::new("a\nb\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines.get(1), "b\n");
        let open = Lines::new("a\nb");
        assert_eq!(open.len(), 2);
        assert_eq!(open.get(1), "b");
        assert_ne!(lines.get(1), open.get(1));
        assert_eq!(Lines::new("").len(), 0);
        assert_eq!(Lines::new("\n").len(), 1);
        assert_eq!(Lines::new("x\r\n").display(0), "x");
        assert_eq!(Lines::new("x\r\r\n").display(0), "x\r");
    }

    #[test]
    fn prefix_and_suffix_never_overlap() {
        let a = Lines::new("x\nx\nx\n");
        let b = Lines::new("x\nx\n");
        let prefix = common_prefix(&a, &b);
        assert_eq!(prefix, 2);
        assert_eq!(common_suffix(&a, &b, prefix), 0);
    }
}
