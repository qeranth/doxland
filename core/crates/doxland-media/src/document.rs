use crate::frame::MediaResult;
use crate::limits::DOC_SCORE_MAX;
use crate::pixels::{Image, alloc};

pub const RECTANGLE_SCORE: u16 = 400;
pub const MRZ_LINE_SCORE: u16 = 300;

const EDGE_THRESHOLD: i32 = 160;
const CANDIDATES: usize = 12;
const SUPPRESS: usize = 4;
const BAND: usize = 2;
const COVERAGE_PER_MILLE: usize = 750;
const ASPECTS: [u64; 2] = [1586, 1420];
const ASPECT_TOLERANCE_PER_MILLE: u64 = 60;
const MRZ_COUNTS: [usize; 3] = [30, 36, 44];
const MRZ_COUNT_SLACK: usize = 2;
const INK_RADIUS: usize = 16;
const TEXT_RUNS: usize = 12;
const INK_CONTRAST: u64 = 32;
const MIN_SIDE: u32 = 16;

pub fn score(luma: &Image) -> MediaResult<u16> {
    if luma.channels != 1 || luma.width < MIN_SIDE || luma.height < MIN_SIDE {
        return Ok(0);
    }
    let rectangle = if card_rectangle(luma)? {
        RECTANGLE_SCORE
    } else {
        0
    };
    let lines = u16::try_from(mrz_lines(luma)?.min(2)).unwrap_or(2);
    Ok((rectangle + MRZ_LINE_SCORE * lines).min(DOC_SCORE_MAX))
}

struct Edges {
    width: usize,
    height: usize,
    horizontal: Vec<bool>,
    vertical: Vec<bool>,
}

fn dims(luma: &Image) -> (usize, usize) {
    (
        usize::try_from(luma.width).unwrap_or(0),
        usize::try_from(luma.height).unwrap_or(0),
    )
}

fn edges(luma: &Image) -> MediaResult<Edges> {
    let (width, height) = dims(luma);
    let mut horizontal = alloc(width * height, false)?;
    let mut vertical = alloc(width * height, false)?;
    let p = |x: usize, y: usize| i32::from(luma.data[y * width + x]);
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let gx = (p(x + 1, y - 1) + 2 * p(x + 1, y) + p(x + 1, y + 1))
                - (p(x - 1, y - 1) + 2 * p(x - 1, y) + p(x - 1, y + 1));
            let gy = (p(x - 1, y + 1) + 2 * p(x, y + 1) + p(x + 1, y + 1))
                - (p(x - 1, y - 1) + 2 * p(x, y - 1) + p(x + 1, y - 1));
            let (ax, ay) = (gx.abs(), gy.abs());
            horizontal[y * width + x] = ay >= EDGE_THRESHOLD && ay >= 2 * ax;
            vertical[y * width + x] = ax >= EDGE_THRESHOLD && ax >= 2 * ay;
        }
    }
    Ok(Edges {
        width,
        height,
        horizontal,
        vertical,
    })
}

fn peaks(profile: &[usize], minimum: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..profile.len())
        .filter(|&i| profile[i] >= minimum)
        .collect();
    order.sort_unstable_by_key(|&i| (core::cmp::Reverse(profile[i]), i));
    let mut chosen: Vec<usize> = Vec::with_capacity(CANDIDATES);
    for at in order {
        if chosen.iter().all(|&c| c.abs_diff(at) > SUPPRESS) {
            chosen.push(at);
            if chosen.len() == CANDIDATES {
                break;
            }
        }
    }
    chosen.sort_unstable();
    chosen
}

struct Line {
    at: usize,
    from: usize,
    to: usize,
    rows: bool,
}

fn covered(edges: &Edges, line: &Line) -> bool {
    let (mask, limit) = if line.rows {
        (&edges.horizontal, edges.height - 1)
    } else {
        (&edges.vertical, edges.width - 1)
    };
    let low = line.at.saturating_sub(BAND);
    let high = (line.at + BAND).min(limit);
    let mut hits = 0usize;
    for along in line.from..=line.to {
        let hit = (low..=high).any(|across| {
            if line.rows {
                mask[across * edges.width + along]
            } else {
                mask[along * edges.width + across]
            }
        });
        hits += usize::from(hit);
    }
    hits * 1000 >= COVERAGE_PER_MILLE * (line.to - line.from + 1)
}

pub fn aspect_matches(long: u64, short: u64) -> bool {
    ASPECTS.iter().any(|target| {
        let ratio = long * 1000;
        let low = short * target * (1000 - ASPECT_TOLERANCE_PER_MILLE) / 1000;
        let high = short * target * (1000 + ASPECT_TOLERANCE_PER_MILLE) / 1000;
        (low..=high).contains(&ratio)
    })
}

pub fn card_rectangle(luma: &Image) -> MediaResult<bool> {
    let edges = edges(luma)?;
    let (width, height) = (edges.width, edges.height);
    let mut rows = alloc(height, 0usize)?;
    let mut cols = alloc(width, 0usize)?;
    for (y, row_count) in rows.iter_mut().enumerate() {
        for (x, col_count) in cols.iter_mut().enumerate() {
            *row_count += usize::from(edges.horizontal[y * width + x]);
            *col_count += usize::from(edges.vertical[y * width + x]);
        }
    }
    let row_peaks = peaks(&rows, width / 8);
    let col_peaks = peaks(&cols, height / 8);
    let min_area = u64::try_from(width * height).unwrap_or(u64::MAX) / 5;
    for (i, &top) in row_peaks.iter().enumerate() {
        for &bottom in &row_peaks[i + 1..] {
            for (j, &left) in col_peaks.iter().enumerate() {
                for &right in &col_peaks[j + 1..] {
                    let w = u64::try_from(right - left).unwrap_or(0);
                    let h = u64::try_from(bottom - top).unwrap_or(0);
                    if w * h < min_area || !aspect_matches(w.max(h), w.min(h)) {
                        continue;
                    }
                    let sides = [
                        Line {
                            at: top,
                            from: left,
                            to: right,
                            rows: true,
                        },
                        Line {
                            at: bottom,
                            from: left,
                            to: right,
                            rows: true,
                        },
                        Line {
                            at: left,
                            from: top,
                            to: bottom,
                            rows: false,
                        },
                        Line {
                            at: right,
                            from: top,
                            to: bottom,
                            rows: false,
                        },
                    ];
                    if sides.iter().all(|side| covered(&edges, side)) {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

fn ink(luma: &Image) -> MediaResult<Vec<bool>> {
    let (width, height) = dims(luma);
    let stride = width + 1;
    let mut integral = alloc(stride * (height + 1), 0u64)?;
    for y in 0..height {
        let mut row = 0u64;
        for x in 0..width {
            row += u64::from(luma.data[y * width + x]);
            integral[(y + 1) * stride + x + 1] = integral[y * stride + x + 1] + row;
        }
    }
    let mut out = alloc(width * height, false)?;
    for y in 0..height {
        let (top, bottom) = (
            y.saturating_sub(INK_RADIUS),
            (y + INK_RADIUS + 1).min(height),
        );
        for x in 0..width {
            let (left, right) = (
                x.saturating_sub(INK_RADIUS),
                (x + INK_RADIUS + 1).min(width),
            );
            let sum = integral[bottom * stride + right] + integral[top * stride + left]
                - integral[top * stride + right]
                - integral[bottom * stride + left];
            let count = u64::try_from((bottom - top) * (right - left)).unwrap_or(u64::MAX);
            let value = u64::from(luma.data[y * width + x]);
            out[y * width + x] = (value + INK_CONTRAST) * count < sum;
        }
    }
    Ok(out)
}

pub fn longest_regular_run(centres: &[usize]) -> Option<(usize, usize)> {
    let gaps: Vec<usize> = centres.windows(2).map(|w| w[1] - w[0]).collect();
    if gaps.is_empty() {
        return None;
    }
    let mut ordered = gaps.clone();
    ordered.sort_unstable();
    let median = ordered[ordered.len() / 2];
    if median < 8 {
        return None;
    }
    let regular = |gap: usize| gap.abs_diff(median) * 4 <= median;
    let (mut best, mut best_start) = (0usize, 0usize);
    let (mut current, mut current_start) = (0usize, 0usize);
    for (at, gap) in gaps.iter().enumerate() {
        if regular(*gap) {
            if current == 0 {
                current_start = at;
            }
            current += 1;
            if current > best {
                best = current;
                best_start = current_start;
            }
        } else {
            current = 0;
        }
    }
    (best > 0).then(|| (best + 1, centres[best_start + best] - centres[best_start]))
}

fn line_qualifies(dark: &[bool], width: usize, band: (usize, usize)) -> bool {
    let mut centres: Vec<usize> = Vec::new();
    let mut start = None;
    for x in 0..=width {
        let ink = x < width && (band.0..band.1).any(|y| dark[y * width + x]);
        match (ink, start) {
            (true, None) => start = Some(x),
            (false, Some(s)) => {
                centres.push(s + x);
                start = None;
            }
            _ => {}
        }
    }
    let Some((count, span)) = longest_regular_run(&centres) else {
        return false;
    };
    span >= width / 2
        && MRZ_COUNTS
            .iter()
            .any(|target| count + MRZ_COUNT_SLACK >= *target && count <= target + MRZ_COUNT_SLACK)
}

pub fn runs(row: &[bool]) -> usize {
    row.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(row.first() == Some(&true))
}

pub fn mrz_lines(luma: &Image) -> MediaResult<usize> {
    let (width, height) = dims(luma);
    let dark = ink(luma)?;
    let mut lines = 0usize;
    let mut start = None;
    for y in 0..=height {
        let text = y < height && runs(&dark[y * width..(y + 1) * width]) >= TEXT_RUNS;
        match (text, start) {
            (true, None) => start = Some(y),
            (false, Some(s)) => {
                let tall = y - s;
                if (5..=height / 6).contains(&tall) && line_qualifies(&dark, width, (s, y)) {
                    lines += 1;
                }
                start = None;
            }
            _ => {}
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_tolerance_is_six_percent() {
        assert!(aspect_matches(1586, 1000));
        assert!(aspect_matches(1680, 1000));
        assert!(!aspect_matches(1700, 1000));
        assert!(aspect_matches(1420, 1000));
        assert!(!aspect_matches(1000, 1000));
        assert!(!aspect_matches(2000, 1000));
    }

    #[test]
    fn regular_runs_ignore_outliers_at_the_ends() {
        let mut centres = vec![3];
        centres.extend((0..30).map(|i| 100 + i * 48));
        centres.push(2_000);
        assert_eq!(longest_regular_run(&centres), Some((30, 29 * 48)));
        assert_eq!(longest_regular_run(&[10]), None);
        assert_eq!(longest_regular_run(&[1, 2, 3, 4]), None);
        assert_eq!(runs(&[true, true, false, true, false]), 2);
    }

    #[test]
    fn flat_and_tiny_images_score_zero() {
        let flat = Image::from_data(64, 64, 1, vec![128; 64 * 64]).unwrap();
        assert_eq!(score(&flat).unwrap(), 0);
        let tiny = Image::from_data(8, 8, 1, vec![0; 64]).unwrap();
        assert_eq!(score(&tiny).unwrap(), 0);
        let rgb = Image::from_data(64, 64, 3, vec![0; 64 * 64 * 3]).unwrap();
        assert_eq!(score(&rgb).unwrap(), 0);
    }
}
