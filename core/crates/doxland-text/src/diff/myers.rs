use super::budget::{Budget, Exhausted};

fn signed(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

fn unsigned(value: isize) -> usize {
    usize::try_from(value).unwrap_or(0)
}

fn common_prefix(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn common_suffix(a: &[u32], b: &[u32]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

struct Frontier {
    forward: Vec<isize>,
    reverse: Vec<isize>,
}

impl Frontier {
    fn reset(&mut self, len: usize, offset: usize) {
        for v in [&mut self.forward, &mut self.reverse] {
            v.clear();
            v.resize(len, -1);
            if let Some(slot) = v.get_mut(offset + 1) {
                *slot = 0;
            }
        }
    }
}

fn at(v: &[isize], index: isize) -> isize {
    usize::try_from(index)
        .ok()
        .and_then(|i| v.get(i).copied())
        .unwrap_or(-1)
}

fn set(v: &mut [isize], index: isize, value: isize) {
    if let Some(slot) = usize::try_from(index).ok().and_then(|i| v.get_mut(i)) {
        *slot = value;
    }
}

struct Probe<'a> {
    a: &'a [u32],
    b: &'a [u32],
    n: isize,
    m: isize,
}

impl Probe<'_> {
    fn forward_run(&self, mut x: isize, mut y: isize) -> (isize, isize) {
        while x < self.n && y < self.m && self.a.get(unsigned(x)) == self.b.get(unsigned(y)) {
            x += 1;
            y += 1;
        }
        (x, y)
    }

    fn reverse_run(&self, mut x: isize, mut y: isize) -> (isize, isize) {
        while x < self.n
            && y < self.m
            && self.a.get(unsigned(self.n - x - 1)) == self.b.get(unsigned(self.m - y - 1))
        {
            x += 1;
            y += 1;
        }
        (x, y)
    }
}

fn next_x(v: &[isize], offset: isize, k: isize, d: isize) -> isize {
    if k == -d || (k != d && at(v, offset + k - 1) < at(v, offset + k + 1)) {
        at(v, offset + k + 1)
    } else {
        at(v, offset + k - 1) + 1
    }
}

fn bisect(
    a: &[u32],
    b: &[u32],
    d_limit: usize,
    frontier: &mut Frontier,
    budget: &mut Budget<'_>,
) -> Result<Option<(usize, usize)>, Exhausted> {
    let probe = Probe {
        a,
        b,
        n: signed(a.len()),
        m: signed(b.len()),
    };
    let (n, m) = (probe.n, probe.m);
    let max_d = (n + m + 1) / 2;
    let offset = max_d;
    let len = 2 * max_d + 2;
    frontier.reset(unsigned(len), unsigned(offset));
    let delta = n - m;
    let front = delta % 2 != 0;
    let (mut k1start, mut k1end, mut k2start, mut k2end) = (0, 0, 0, 0);
    for d in 0..max_d {
        if unsigned(d) > d_limit {
            return Err(Exhausted);
        }
        let mut k1 = -d + k1start;
        while k1 <= d - k1end {
            let x_from = next_x(&frontier.forward, offset, k1, d);
            let (x1, y1) = probe.forward_run(x_from, x_from - k1);
            budget.spend(1 + unsigned(x1 - x_from))?;
            set(&mut frontier.forward, offset + k1, x1);
            if x1 > n {
                k1end += 2;
            } else if y1 > m {
                k1start += 2;
            } else if front {
                let k2 = offset + delta - k1;
                let reached = at(&frontier.reverse, k2);
                if (0..len).contains(&k2) && reached != -1 && x1 >= n - reached {
                    return Ok(split(x1, y1, n, m));
                }
            }
            k1 += 2;
        }
        let mut k2 = -d + k2start;
        while k2 <= d - k2end {
            let x_from = next_x(&frontier.reverse, offset, k2, d);
            let (x2, y2) = probe.reverse_run(x_from, x_from - k2);
            budget.spend(1 + unsigned(x2 - x_from))?;
            set(&mut frontier.reverse, offset + k2, x2);
            if x2 > n {
                k2end += 2;
            } else if y2 > m {
                k2start += 2;
            } else if !front {
                let k1 = offset + delta - k2;
                let x1 = at(&frontier.forward, k1);
                if (0..len).contains(&k1) && x1 != -1 && x1 >= n - x2 {
                    return Ok(split(x1, offset + x1 - k1, n, m));
                }
            }
            k2 += 2;
        }
    }
    Ok(None)
}

fn split(x: isize, y: isize, n: isize, m: isize) -> Option<(usize, usize)> {
    let inside = (0..=n).contains(&x) && (0..=m).contains(&y);
    let progress = (x, y) != (0, 0) && (x, y) != (n, m);
    (inside && progress).then(|| (unsigned(x), unsigned(y)))
}

fn mark(flags: &mut [bool]) {
    flags.fill(true);
}

pub(crate) fn diff(
    a: &[u32],
    b: &[u32],
    del: &mut [bool],
    ins: &mut [bool],
    d_limit: usize,
    budget: &mut Budget<'_>,
) -> Result<(), Exhausted> {
    let mut frontier = Frontier {
        forward: Vec::new(),
        reverse: Vec::new(),
    };
    let mut work = vec![(0, a.len(), 0, b.len())];
    while let Some((mut a_lo, mut a_hi, mut b_lo, mut b_hi)) = work.pop() {
        let head = common_prefix(&a[a_lo..a_hi], &b[b_lo..b_hi]);
        a_lo += head;
        b_lo += head;
        let tail = common_suffix(&a[a_lo..a_hi], &b[b_lo..b_hi]);
        a_hi -= tail;
        b_hi -= tail;
        budget.spend(1 + head + tail)?;
        if a_lo == a_hi {
            mark(&mut ins[b_lo..b_hi]);
            continue;
        }
        if b_lo == b_hi {
            mark(&mut del[a_lo..a_hi]);
            continue;
        }
        if let Some((x, y)) = bisect(
            &a[a_lo..a_hi],
            &b[b_lo..b_hi],
            d_limit,
            &mut frontier,
            budget,
        )? {
            work.push((a_lo + x, a_hi, b_lo + y, b_hi));
            work.push((a_lo, a_lo + x, b_lo, b_lo + y));
        } else {
            mark(&mut del[a_lo..a_hi]);
            mark(&mut ins[b_lo..b_hi]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &[u32], b: &[u32]) -> (Vec<bool>, Vec<bool>) {
        let mut never = || false;
        let mut budget = Budget::new(u64::MAX, &mut never);
        let mut del = vec![false; a.len()];
        let mut ins = vec![false; b.len()];
        diff(a, b, &mut del, &mut ins, usize::MAX, &mut budget).unwrap();
        (del, ins)
    }

    fn lcs(a: &[u32], b: &[u32]) -> usize {
        let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i][j] = if a[i] == b[j] {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        table[0][0]
    }

    fn check(a: &[u32], b: &[u32]) {
        let (del, ins) = run(a, b);
        let kept_a: Vec<u32> = a
            .iter()
            .zip(&del)
            .filter(|(_, d)| !**d)
            .map(|(x, _)| *x)
            .collect();
        let kept_b: Vec<u32> = b
            .iter()
            .zip(&ins)
            .filter(|(_, d)| !**d)
            .map(|(x, _)| *x)
            .collect();
        assert_eq!(kept_a, kept_b, "{a:?} {b:?}");
        assert_eq!(kept_a.len(), lcs(a, b), "{a:?} {b:?}");
    }

    #[test]
    fn edit_scripts_are_minimal() {
        check(&[], &[]);
        check(&[1], &[]);
        check(&[], &[1]);
        check(&[1, 2, 3], &[1, 2, 3]);
        check(&[1, 2, 3, 4, 5, 6], &[1, 3, 4, 7, 6]);
        check(&[1, 1, 1, 2], &[2, 1, 1, 1]);
        check(&[1, 2, 1, 2, 1, 2], &[2, 1, 2, 1]);
        check(&[5, 4, 3, 2, 1], &[1, 2, 3, 4, 5]);
        let mut state = 7u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) % 4
        };
        for _ in 0..300 {
            let a: Vec<u32> = (0..(next() * 3)).map(|_| next()).collect();
            let b: Vec<u32> = (0..(next() * 3)).map(|_| next()).collect();
            check(&a, &b);
        }
    }

    #[test]
    fn the_distance_limit_and_the_budget_stop_the_search() {
        let a: Vec<u32> = (0..200).collect();
        let b: Vec<u32> = (1000..1200).collect();
        let mut never = || false;
        let mut budget = Budget::new(u64::MAX, &mut never);
        let mut del = vec![false; a.len()];
        let mut ins = vec![false; b.len()];
        assert!(diff(&a, &b, &mut del, &mut ins, 10, &mut budget).is_err());
        let mut tight = Budget::new(50, &mut never);
        assert!(diff(&a, &b, &mut del, &mut ins, usize::MAX, &mut tight).is_err());
        let mut late = || true;
        let mut timed = Budget::new(u64::MAX, &mut late);
        assert!(diff(&a, &b, &mut del, &mut ins, usize::MAX, &mut timed).is_err());
        assert!(timed.timed_out());
    }
}
