use crate::frame::{MediaResult, Status};
use crate::pixels::{Image, alloc, buffer_len};

pub const ONE: i64 = 1 << 16;
pub const WEIGHT_BITS: u32 = 14;
pub const WEIGHT_ONE: i64 = 1 << WEIGHT_BITS;

fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

pub fn box_factor(width: u32, height: u32, target_w: u32, target_h: u32) -> u32 {
    let mut factor = 1u32;
    while let Some(next) = factor.checked_mul(2) {
        let fits = u64::from(width / next) >= 2 * u64::from(target_w)
            && u64::from(height / next) >= 2 * u64::from(target_h);
        if !fits {
            break;
        }
        factor = next;
    }
    factor
}

fn box_reduce(image: &Image, factor: u32) -> MediaResult<Image> {
    let out_w = image.width / factor;
    let out_h = image.height / factor;
    let channels = usize::from(image.channels);
    let mut out = Image::new(out_w, out_h, image.channels)?;
    let f = index(factor);
    let area = u32::try_from(f * f).map_err(|_| Status::Memory)?;
    let half = area / 2;
    let mut sums = alloc(index(out_w) * channels, 0u32)?;
    for oy in 0..index(out_h) {
        sums.fill(0);
        for dy in 0..f {
            let row = image.row(u32::try_from(oy * f + dy).map_err(|_| Status::Memory)?);
            for (ox, acc) in sums.chunks_exact_mut(channels).enumerate() {
                let base = ox * f * channels;
                for px in row[base..base + f * channels].chunks_exact(channels) {
                    for (sum, value) in acc.iter_mut().zip(px) {
                        *sum += u32::from(*value);
                    }
                }
            }
        }
        let start = oy * index(out_w) * channels;
        for (dst, sum) in out.data[start..start + sums.len()].iter_mut().zip(&sums) {
            *dst = u8::try_from((sum + half) / area).unwrap_or(255);
        }
    }
    Ok(out)
}

pub fn kernel(t: i64) -> i64 {
    let a = t.abs();
    let a2 = (a * a) >> 16;
    let a3 = (a2 * a) >> 16;
    if a < ONE {
        ((3 * a3 - 5 * a2) >> 1) + ONE
    } else if a < 2 * ONE {
        ((-a3 + 5 * a2) >> 1) - 4 * a + 2 * ONE
    } else {
        0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taps {
    pub first: Vec<i64>,
    pub count: usize,
    pub weights: Vec<i32>,
}

pub fn weights(input: u32, output: u32) -> MediaResult<Taps> {
    if input == 0 || output == 0 {
        return Err(Status::Options);
    }
    let input_i = i64::from(input);
    let output_i = i64::from(output);
    let support = if output < input {
        2 * ONE * input_i / output_i
    } else {
        2 * ONE
    };
    let count = usize::try_from((2 * support + ONE - 1) / ONE + 1).map_err(|_| Status::Memory)?;
    let rows = index(output);
    let mut first = alloc(rows, 0i64)?;
    let mut table = alloc(rows.checked_mul(count).ok_or(Status::Memory)?, 0i32)?;
    let mut raw = alloc(count, 0i64)?;
    let mut normalised = alloc(count, 0i64)?;
    for (row, out_index) in (0..output_i).enumerate() {
        let center = ((2 * out_index + 1) * input_i * ONE) / (2 * output_i) - ONE / 2;
        let start = (center - support + ONE - 1).div_euclid(ONE);
        let mut total = 0i64;
        for (tap, slot) in raw.iter_mut().enumerate() {
            let position = start + i64::try_from(tap).map_err(|_| Status::Memory)?;
            let distance = position * ONE - center;
            let scaled = if output < input {
                distance * output_i / input_i
            } else {
                distance
            };
            *slot = kernel(scaled);
            total += *slot;
        }
        if total <= 0 {
            return Err(Status::Options);
        }
        let mut sum = 0i64;
        let mut best = 0usize;
        for (tap, value) in raw.iter().enumerate() {
            let weight = (2 * value * WEIGHT_ONE + total).div_euclid(2 * total);
            normalised[tap] = weight;
            sum += weight;
            if weight > normalised[best] {
                best = tap;
            }
        }
        normalised[best] += WEIGHT_ONE - sum;
        for (slot, weight) in table[row * count..(row + 1) * count]
            .iter_mut()
            .zip(&normalised)
        {
            *slot = i32::try_from(*weight).map_err(|_| Status::Memory)?;
        }
        first[row] = start;
    }
    Ok(Taps {
        first,
        count,
        weights: table,
    })
}

fn clamp_index(position: i64, len: u32) -> usize {
    usize::try_from(position.clamp(0, i64::from(len.max(1)) - 1)).unwrap_or(0)
}

fn finish(acc: i64) -> u8 {
    u8::try_from(((acc + (WEIGHT_ONE >> 1)) >> WEIGHT_BITS).clamp(0, 255)).unwrap_or(255)
}

fn horizontal(image: &Image, out_w: u32) -> MediaResult<Image> {
    let taps = weights(image.width, out_w)?;
    let channels = usize::from(image.channels);
    let mut out = Image::new(out_w, image.height, image.channels)?;
    let out_stride = index(out_w) * channels;
    let mut positions = alloc(index(out_w) * taps.count, 0usize)?;
    for (x, slots) in positions.chunks_exact_mut(taps.count).enumerate() {
        for (tap, slot) in slots.iter_mut().enumerate() {
            let offset = i64::try_from(tap).map_err(|_| Status::Memory)?;
            *slot = clamp_index(taps.first[x] + offset, image.width) * channels;
        }
    }
    for y in 0..image.height {
        let row = image.row(y);
        let start = index(y) * out_stride;
        let dst = &mut out.data[start..start + out_stride];
        for (x, (at, weights)) in positions
            .chunks_exact(taps.count)
            .zip(taps.weights.chunks_exact(taps.count))
            .enumerate()
        {
            for channel in 0..channels {
                let mut acc = 0i64;
                for (weight, position) in weights.iter().zip(at) {
                    acc += i64::from(*weight) * i64::from(row[position + channel]);
                }
                dst[x * channels + channel] = finish(acc);
            }
        }
    }
    Ok(out)
}

fn vertical(image: &Image, out_h: u32) -> MediaResult<Image> {
    let taps = weights(image.height, out_h)?;
    let stride = image.stride();
    let mut out = Image::new(image.width, out_h, image.channels)?;
    let mut acc = alloc(stride, 0i64)?;
    for (y, weights) in taps.weights.chunks_exact(taps.count).enumerate() {
        acc.fill(0);
        for (tap, weight) in weights.iter().enumerate() {
            if *weight == 0 {
                continue;
            }
            let offset = i64::try_from(tap).map_err(|_| Status::Memory)?;
            let source = clamp_index(taps.first[y] + offset, image.height);
            let row = &image.data[source * stride..(source + 1) * stride];
            for (sum, value) in acc.iter_mut().zip(row) {
                *sum += i64::from(*weight) * i64::from(*value);
            }
        }
        for (dst, sum) in out.data[y * stride..(y + 1) * stride].iter_mut().zip(&acc) {
            *dst = finish(*sum);
        }
    }
    Ok(out)
}

pub fn resize(image: &Image, out_w: u32, out_h: u32) -> MediaResult<Image> {
    if out_w == 0 || out_h == 0 {
        return Err(Status::Options);
    }
    buffer_len(out_w, out_h, image.channels)?;
    if out_w == image.width && out_h == image.height {
        return image.try_clone();
    }
    let factor = box_factor(image.width, image.height, out_w, out_h);
    let reduced = if factor > 1 {
        Some(box_reduce(image, factor)?)
    } else {
        None
    };
    let source = reduced.as_ref().unwrap_or(image);
    let wide = if source.width == out_w {
        None
    } else {
        Some(horizontal(source, out_w)?)
    };
    let stage = wide.as_ref().unwrap_or(source);
    if stage.height != out_h {
        return vertical(stage, out_h);
    }
    match (wide, reduced) {
        (Some(done), _) | (None, Some(done)) => Ok(done),
        (None, None) => image.try_clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_indices_stay_inside_even_an_empty_side() {
        assert_eq!(clamp_index(-5, 10), 0);
        assert_eq!(clamp_index(15, 10), 9);
        assert_eq!(clamp_index(3, 10), 3);
        assert_eq!(clamp_index(5, 0), 0);
        assert_eq!(clamp_index(i64::MIN, 1), 0);
        assert_eq!(
            clamp_index(i64::MAX, u32::MAX),
            usize::try_from(u32::MAX - 1).unwrap()
        );
    }

    #[test]
    fn box_factor_keeps_twice_the_target() {
        assert_eq!(box_factor(7746, 5164, 320, 213), 8);
        assert_eq!(box_factor(7746, 5164, 4096, 2731), 1);
        assert_eq!(box_factor(1000, 1000, 64, 64), 4);
        assert_eq!(box_factor(100, 100, 400, 400), 1);
    }

    #[test]
    fn weights_sum_to_exactly_one() {
        for (input, output) in [
            (10, 3),
            (1000, 320),
            (37, 37),
            (64, 384),
            (7, 200),
            (3, 1),
            (1, 5),
            (16_384, 1),
        ] {
            let taps = weights(input, output).unwrap();
            for chunk in taps.weights.chunks(taps.count) {
                assert_eq!(chunk.iter().map(|w| i64::from(*w)).sum::<i64>(), WEIGHT_ONE);
            }
        }
        assert_eq!(weights(0, 3).err(), Some(Status::Options));
    }

    #[test]
    fn flat_images_stay_flat() {
        for channels in [1u8, 3, 4] {
            let source =
                Image::from_data(97, 53, channels, vec![77; 97 * 53 * usize::from(channels)])
                    .unwrap();
            for (w, h) in [(20, 11), (300, 160), (97, 1), (1, 53), (96, 53), (24, 13)] {
                let out = resize(&source, w, h).unwrap();
                assert_eq!((out.width, out.height), (w, h));
                assert!(out.data.iter().all(|v| *v == 77), "{w}x{h}");
            }
        }
    }

    #[test]
    fn kernel_matches_catmull_rom_at_known_points() {
        assert_eq!(kernel(0), ONE);
        assert_eq!(kernel(ONE), 0);
        assert_eq!(kernel(2 * ONE), 0);
        assert_eq!(kernel(ONE / 2), 36_864);
        assert_eq!(kernel(-ONE / 2), 36_864);
        assert_eq!(kernel(3 * ONE / 2), -4_096);
    }

    #[test]
    fn box_only_reductions_return_the_reduced_image() {
        let source = Image::from_data(8, 8, 1, (0..64).collect()).unwrap();
        let out = resize(&source, 2, 2).unwrap();
        assert_eq!((out.width, out.height), (2, 2));
        assert!(resize(&source, 0, 2).is_err());
    }
}
