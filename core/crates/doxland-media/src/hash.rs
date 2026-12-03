use crate::frame::{MediaResult, Status};
use crate::pixels::{Image, alloc};
use crate::resample::resize;

pub const PIXEL_DIGEST_LABEL: &[u8] = b"doxland-media-pixels-v1\0";
pub const PHASH_SIDE: u32 = 32;

pub const DCT: [[i64; 32]; 8] = [
    [
        16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
        16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
        16384, 16384, 16384, 16384, 16384, 16384,
    ],
    [
        16364, 16207, 15893, 15426, 14811, 14053, 13160, 12140, 11003, 9760, 8423, 7005, 5520,
        3981, 2404, 804, -804, -2404, -3981, -5520, -7005, -8423, -9760, -11003, -12140, -13160,
        -14053, -14811, -15426, -15893, -16207, -16364,
    ],
    [
        16305, 15679, 14449, 12665, 10394, 7723, 4756, 1606, -1606, -4756, -7723, -10394, -12665,
        -14449, -15679, -16305, -16305, -15679, -14449, -12665, -10394, -7723, -4756, -1606, 1606,
        4756, 7723, 10394, 12665, 14449, 15679, 16305,
    ],
    [
        16207, 14811, 12140, 8423, 3981, -804, -5520, -9760, -13160, -15426, -16364, -15893,
        -14053, -11003, -7005, -2404, 2404, 7005, 11003, 14053, 15893, 16364, 15426, 13160, 9760,
        5520, 804, -3981, -8423, -12140, -14811, -16207,
    ],
    [
        16069, 13623, 9102, 3196, -3196, -9102, -13623, -16069, -16069, -13623, -9102, -3196, 3196,
        9102, 13623, 16069, 16069, 13623, 9102, 3196, -3196, -9102, -13623, -16069, -16069, -13623,
        -9102, -3196, 3196, 9102, 13623, 16069,
    ],
    [
        15893, 12140, 5520, -2404, -9760, -14811, -16364, -14053, -8423, -804, 7005, 13160, 16207,
        15426, 11003, 3981, -3981, -11003, -15426, -16207, -13160, -7005, 804, 8423, 14053, 16364,
        14811, 9760, 2404, -5520, -12140, -15893,
    ],
    [
        15679, 10394, 1606, -7723, -14449, -16305, -12665, -4756, 4756, 12665, 16305, 14449, 7723,
        -1606, -10394, -15679, -15679, -10394, -1606, 7723, 14449, 16305, 12665, 4756, -4756,
        -12665, -16305, -14449, -7723, 1606, 10394, 15679,
    ],
    [
        15426, 8423, -2404, -12140, -16364, -13160, -3981, 7005, 14811, 15893, 9760, -804, -11003,
        -16207, -14053, -5520, 5520, 14053, 16207, 11003, 804, -9760, -15893, -14811, -7005, 3981,
        13160, 16364, 12140, 2404, -8423, -15426,
    ],
];

pub fn pixel_digest(image: &Image) -> MediaResult<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(PIXEL_DIGEST_LABEL);
    hasher.update(&image.width.to_be_bytes());
    hasher.update(&image.height.to_be_bytes());
    if image.channels == 4 {
        hasher.update(&image.data);
        return Ok(*hasher.finalize().as_bytes());
    }
    let channels = usize::from(image.channels);
    let mut row = alloc(
        usize::try_from(image.width).map_err(|_| Status::Memory)? * 4,
        0u8,
    )?;
    for y in 0..image.height {
        for (dst, px) in row
            .chunks_exact_mut(4)
            .zip(image.row(y).chunks_exact(channels))
        {
            if channels == 1 {
                dst.copy_from_slice(&[px[0], px[0], px[0], 255]);
            } else {
                dst.copy_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        hasher.update(&row);
    }
    Ok(*hasher.finalize().as_bytes())
}

pub fn phash(straight: &Image) -> MediaResult<u64> {
    let luma = straight.composited_luma()?;
    let small = resize(&luma, PHASH_SIDE, PHASH_SIDE)?;
    drop(luma);
    let mut rows = [[0i64; 8]; 32];
    for (y, row) in rows.iter_mut().enumerate() {
        let line = &small.data[y * 32..(y + 1) * 32];
        for (v, value) in row.iter_mut().enumerate() {
            *value = line
                .iter()
                .zip(DCT[v])
                .map(|(sample, weight)| weight * (i64::from(*sample) - 128))
                .sum();
        }
    }
    let mut coefficients = [0i64; 64];
    for u in 0..8 {
        for v in 0..8 {
            coefficients[u * 8 + v] = (0..32).map(|y| DCT[u][y] * rows[y][v]).sum();
        }
    }
    let mut sorted = coefficients;
    sorted.sort_unstable();
    let median = (sorted[31] + sorted[32]).div_euclid(2);
    Ok(coefficients
        .iter()
        .enumerate()
        .filter(|(_, value)| **value > median)
        .fold(0u64, |hash, (bit, _)| hash | (1u64 << (63 - bit))))
}

pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

#[cfg(test)]
#[allow(
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]
mod tests {
    use super::*;

    #[test]
    fn dct_table_matches_an_exact_computation() {
        for (k, row) in DCT.iter().enumerate() {
            for (n, value) in row.iter().enumerate() {
                let angle = ((2 * n + 1) * k) as f64 * core::f64::consts::PI / 64.0;
                let expected = (16_384.0 * angle.cos()).round() as i64;
                assert_eq!(*value, expected, "{k} {n}");
            }
        }
    }

    fn pattern(width: u32, height: u32, shift: u32) -> Image {
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let v =
                    u8::try_from(((x * 7 + y * 3 + shift) % 256) ^ ((x / 16 + y / 16) % 2 * 255))
                        .unwrap();
                data.extend_from_slice(&[v, v / 2, 255 - v]);
            }
        }
        Image::from_data(width, height, 3, data).unwrap()
    }

    #[test]
    fn perceptual_hash_is_stable_under_resizing_and_differs_between_pictures() {
        let original = pattern(256, 192, 0);
        let smaller = resize(&original, 128, 96).unwrap();
        let a = phash(&original).unwrap();
        let b = phash(&smaller).unwrap();
        assert!(hamming(a, b) <= 6, "{}", hamming(a, b));
        let other = phash(&pattern(256, 192, 97)).unwrap();
        assert!(hamming(a, other) > 10, "{}", hamming(a, other));
        assert_eq!(a, phash(&original).unwrap());
    }

    #[test]
    fn digest_treats_rgb_as_opaque_rgba_and_binds_the_geometry() {
        let rgb = Image::from_data(2, 1, 3, vec![1, 2, 3, 4, 5, 6]).unwrap();
        let rgba = Image::from_data(2, 1, 4, vec![1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        assert_eq!(pixel_digest(&rgb).unwrap(), pixel_digest(&rgba).unwrap());
        let other = Image::from_data(1, 2, 3, vec![1, 2, 3, 4, 5, 6]).unwrap();
        assert_ne!(pixel_digest(&rgb).unwrap(), pixel_digest(&other).unwrap());
        let grey = Image::from_data(1, 1, 1, vec![9]).unwrap();
        let wide = Image::from_data(1, 1, 3, vec![9, 9, 9]).unwrap();
        assert_eq!(pixel_digest(&grey).unwrap(), pixel_digest(&wide).unwrap());
    }

    #[test]
    fn hamming_counts_differing_bits() {
        assert_eq!(hamming(0, u64::MAX), 64);
        assert_eq!(hamming(0b1011, 0b0001), 2);
    }
}
