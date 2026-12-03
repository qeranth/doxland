use super::lines::Lines;

#[derive(Debug, Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
}

impl Group {
    fn first(flags: &[bool]) -> Group {
        let end = flags.iter().take_while(|flag| **flag).count();
        Group { start: 0, end }
    }

    fn empty(self) -> bool {
        self.start == self.end
    }

    fn next(&mut self, flags: &[bool]) -> bool {
        if self.end >= flags.len() {
            return false;
        }
        self.start = self.end + 1;
        self.end = self.start
            + flags[self.start.min(flags.len())..]
                .iter()
                .take_while(|flag| **flag)
                .count();
        true
    }

    fn previous(&mut self, flags: &[bool]) -> bool {
        if self.start == 0 {
            return false;
        }
        self.end = self.start - 1;
        self.start = self.end
            - flags[..self.end]
                .iter()
                .rev()
                .take_while(|flag| **flag)
                .count();
        true
    }
}

struct Side<'s, 'a> {
    lines: &'s Lines<'a>,
    flags: &'s mut [bool],
    work: &'s mut usize,
}

impl Side<'_, '_> {
    fn afford(&mut self) -> bool {
        if *self.work == 0 {
            return false;
        }
        *self.work -= 1;
        true
    }

    fn slide_down(&mut self, g: &mut Group) -> bool {
        if g.end >= self.flags.len() || !self.afford() || !self.lines.same(g.start, g.end) {
            return false;
        }
        self.flags[g.start] = false;
        self.flags[g.end] = true;
        g.start += 1;
        g.end += 1;
        g.end += self.flags[g.end..].iter().take_while(|flag| **flag).count();
        true
    }

    fn slide_up(&mut self, g: &mut Group) -> bool {
        if g.start == 0 || g.empty() || !self.afford() || !self.lines.same(g.start - 1, g.end - 1) {
            return false;
        }
        g.start -= 1;
        g.end -= 1;
        self.flags[g.start] = true;
        self.flags[g.end] = false;
        g.start -= self.flags[..g.start]
            .iter()
            .rev()
            .take_while(|flag| **flag)
            .count();
        true
    }

    fn blank_reachable(&self, earliest_end: usize, end: usize) -> bool {
        (earliest_end.max(1) - 1..end).any(|i| self.lines.blank(i))
    }
}

pub(crate) fn compact(lines: &Lines<'_>, flags: &mut [bool], other: &[bool], work: &mut usize) {
    let mut side = Side { lines, flags, work };
    let mut g = Group::first(side.flags);
    let mut go = Group::first(other);
    loop {
        if !g.empty() && !settle(&mut side, other, &mut g, &mut go) {
            return;
        }
        if !g.next(side.flags) {
            return;
        }
        if !go.next(other) {
            return;
        }
    }
}

fn settle(side: &mut Side<'_, '_>, other: &[bool], g: &mut Group, go: &mut Group) -> bool {
    let mut earliest_end;
    let mut end_matching_other;
    loop {
        let width = g.end - g.start;
        end_matching_other = None;
        while side.slide_up(g) {
            if !go.previous(other) {
                return false;
            }
        }
        earliest_end = g.end;
        if !go.empty() {
            end_matching_other = Some(g.end);
        }
        while side.slide_down(g) {
            if !go.next(other) {
                return false;
            }
            if !go.empty() {
                end_matching_other = Some(g.end);
            }
        }
        if width == g.end - g.start {
            break;
        }
    }
    if g.end == earliest_end {
        return true;
    }
    if end_matching_other.is_some() {
        while go.empty() {
            if !side.slide_up(g) || !go.previous(other) {
                return false;
            }
        }
    } else if side.blank_reachable(earliest_end, g.end) {
        while g.end > earliest_end && !side.lines.blank(g.end - 1) {
            if !side.slide_up(g) || !go.previous(other) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(old: &str, del: &[bool], ins: &[bool]) -> Vec<bool> {
        let lines = Lines::new(old);
        let mut flags = del.to_vec();
        let mut work = 1_000;
        compact(&lines, &mut flags, ins, &mut work);
        flags
    }

    #[test]
    fn groups_slide_down_then_back_to_a_blank_line() {
        let old = "a\n\nb\nc\n\nb\nc\n\nd\n";
        let del = [false, true, true, true, false, false, false, false, false];
        let ins = [false; 6];
        assert_eq!(
            run(old, &del, &ins),
            [false, false, false, false, false, true, true, true, false]
        );
        let old = "x\n\na\n\na\nz\n";
        let del = [false, true, true, false, false, false];
        assert_eq!(
            run(old, &del, &[false; 4]),
            [false, false, true, true, false, false]
        );
    }

    #[test]
    fn groups_slide_as_far_down_as_they_can() {
        let old = "x\na\na\na\ny\n";
        let del = [false, true, false, false, false];
        let ins = [false, false, false, false];
        assert_eq!(run(old, &del, &ins), [false, false, false, true, false]);
    }

    #[test]
    fn an_exhausted_budget_leaves_the_flags_valid() {
        let lines = Lines::new("x\na\na\na\ny\n");
        let mut flags = vec![false, true, false, false, false];
        let mut work = 0;
        compact(&lines, &mut flags, &[false; 4], &mut work);
        assert_eq!(flags, [false, true, false, false, false]);
    }
}
