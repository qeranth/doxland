use crate::frame::{MediaResult, Status};

pub fn alloc<T: Clone>(len: usize, value: T) -> MediaResult<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| Status::Memory)?;
    out.resize(len, value);
    Ok(out)
}

pub fn buffer_len(width: u32, height: u32, channels: u8) -> MediaResult<usize> {
    usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(usize::try_from(height).ok()?))
        .and_then(|px| px.checked_mul(usize::from(channels)))
        .ok_or(Status::Memory)
}

fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub data: Vec<u8>,
}

impl core::fmt::Debug for Image {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl Image {
    pub fn new(width: u32, height: u32, channels: u8) -> MediaResult<Image> {
        if width == 0 || height == 0 || !matches!(channels, 1 | 3 | 4) {
            return Err(Status::Options);
        }
        Ok(Image {
            width,
            height,
            channels,
            data: alloc(buffer_len(width, height, channels)?, 0)?,
        })
    }

    pub fn from_data(width: u32, height: u32, channels: u8, data: Vec<u8>) -> MediaResult<Image> {
        if !matches!(channels, 1 | 3 | 4)
            || width == 0
            || height == 0
            || data.len() != buffer_len(width, height, channels)?
        {
            return Err(Status::Decode);
        }
        Ok(Image {
            width,
            height,
            channels,
            data,
        })
    }

    pub fn try_clone(&self) -> MediaResult<Image> {
        let mut data = alloc(self.data.len(), 0)?;
        data.copy_from_slice(&self.data);
        Ok(Image {
            width: self.width,
            height: self.height,
            channels: self.channels,
            data,
        })
    }

    pub fn stride(&self) -> usize {
        index(self.width) * usize::from(self.channels)
    }

    pub fn row(&self, y: u32) -> &[u8] {
        let stride = self.stride();
        let at = index(y) * stride;
        &self.data[at..at + stride]
    }

    pub fn has_transparency(&self) -> bool {
        self.channels == 4 && self.data.chunks_exact(4).any(|px| px[3] < 255)
    }

    pub fn into_rgb(self) -> MediaResult<Image> {
        match self.channels {
            3 => Ok(self),
            4 => {
                let mut data = self.data;
                let pixels = data.len() / 4;
                for at in 0..pixels {
                    data.copy_within(at * 4..at * 4 + 3, at * 3);
                }
                data.truncate(pixels * 3);
                Ok(Image {
                    width: self.width,
                    height: self.height,
                    channels: 3,
                    data,
                })
            }
            _ => Err(Status::Decode),
        }
    }

    pub fn into_opaque_if_possible(self) -> MediaResult<Image> {
        if self.channels == 4 && !self.has_transparency() {
            self.into_rgb()
        } else {
            Ok(self)
        }
    }

    pub fn premultiply(&mut self) {
        if self.channels != 4 {
            return;
        }
        for px in self.data.chunks_exact_mut(4) {
            let alpha = u32::from(px[3]);
            for channel in &mut px[..3] {
                *channel = u8::try_from((u32::from(*channel) * alpha + 127) / 255).unwrap_or(255);
            }
        }
    }

    pub fn unpremultiply(&mut self) {
        if self.channels != 4 {
            return;
        }
        for px in self.data.chunks_exact_mut(4) {
            let alpha = u32::from(px[3]);
            for channel in &mut px[..3] {
                *channel = (u32::from(*channel) * 255 + alpha / 2)
                    .checked_div(alpha)
                    .map_or(0, |value| u8::try_from(value.min(255)).unwrap_or(255));
            }
        }
    }

    fn flip_rows(&mut self) {
        let stride = self.stride();
        let height = index(self.height);
        for y in 0..height / 2 {
            let (top, bottom) = self.data.split_at_mut((height - 1 - y) * stride);
            top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
        }
    }

    fn flip_columns(&mut self) {
        let channels = usize::from(self.channels);
        let width = index(self.width);
        let stride = self.stride();
        for row in self.data.chunks_exact_mut(stride) {
            for x in 0..width / 2 {
                let mirror = width - 1 - x;
                for c in 0..channels {
                    row.swap(x * channels + c, mirror * channels + c);
                }
            }
        }
    }

    fn transpose(self, orientation: u8) -> MediaResult<Image> {
        let (w, h) = (index(self.width), index(self.height));
        let channels = usize::from(self.channels);
        let mut out = alloc(self.data.len(), 0)?;
        let out_w = h;
        for y in 0..w {
            for x in 0..out_w {
                let (sx, sy) = match orientation {
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let from = (sy * w + sx) * channels;
                let to = (y * out_w + x) * channels;
                out[to..to + channels].copy_from_slice(&self.data[from..from + channels]);
            }
        }
        drop(self.data);
        Ok(Image {
            width: self.height,
            height: self.width,
            channels: self.channels,
            data: out,
        })
    }

    pub fn orient(mut self, orientation: u8) -> MediaResult<Image> {
        match orientation {
            0 | 1 => Ok(self),
            2 => {
                self.flip_columns();
                Ok(self)
            }
            3 => {
                self.flip_rows();
                self.flip_columns();
                Ok(self)
            }
            4 => {
                self.flip_rows();
                Ok(self)
            }
            5..=8 => self.transpose(orientation),
            _ => Err(Status::Options),
        }
    }

    pub fn distinct_colours_at_most(&self, limit: usize) -> MediaResult<bool> {
        let slots = (limit + 1).next_power_of_two() * 2;
        let mut table = alloc(slots, 0u32)?;
        let mut used = alloc(slots, false)?;
        let mut count = 0usize;
        let channels = usize::from(self.channels);
        for px in self.data.chunks_exact(channels) {
            let colour = match channels {
                4 => u32::from_be_bytes([px[0], px[1], px[2], px[3]]),
                3 => u32::from_be_bytes([px[0], px[1], px[2], 255]),
                _ => u32::from_be_bytes([px[0], px[0], px[0], 255]),
            };
            let mut slot = index(colour.wrapping_mul(0x9E37_79B1) >> 7) & (slots - 1);
            loop {
                if !used[slot] {
                    used[slot] = true;
                    table[slot] = colour;
                    count += 1;
                    if count > limit {
                        return Ok(false);
                    }
                    break;
                }
                if table[slot] == colour {
                    break;
                }
                slot = (slot + 1) & (slots - 1);
            }
        }
        Ok(true)
    }

    pub fn luma(&self) -> MediaResult<Image> {
        let channels = usize::from(self.channels);
        let mut out = Image::new(self.width, self.height, 1)?;
        for (dst, px) in out.data.iter_mut().zip(self.data.chunks_exact(channels)) {
            *dst = if channels == 1 {
                px[0]
            } else {
                luma_of(px[0], px[1], px[2])
            };
        }
        Ok(out)
    }

    pub fn composited_luma(&self) -> MediaResult<Image> {
        if self.channels != 4 {
            return self.luma();
        }
        let mut out = Image::new(self.width, self.height, 1)?;
        for (dst, px) in out.data.iter_mut().zip(self.data.chunks_exact(4)) {
            let alpha = u32::from(px[3]);
            let over =
                |value: u8| u8::try_from((u32::from(value) * alpha + 127) / 255).unwrap_or(255);
            *dst = luma_of(over(px[0]), over(px[1]), over(px[2]));
        }
        Ok(out)
    }
}

pub fn luma_of(red: u8, green: u8, blue: u8) -> u8 {
    let sum = 299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
    u8::try_from((sum + 500) / 1000).unwrap_or(255)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(width: u32, height: u32) -> Image {
        let data = (0..width * height)
            .map(|i| u8::try_from(i).unwrap())
            .collect();
        Image::from_data(width, height, 1, data).unwrap()
    }

    fn at(image: &Image, x: u32, y: u32) -> u8 {
        image.data[(y * image.width + x) as usize]
    }

    type Case = (u8, [[u8; 3]; 3], (u32, u32));

    #[test]
    fn orientations_follow_exif() {
        let source = numbered(3, 2);
        let expect: [Case; 8] = [
            (1, [[0, 1, 2], [3, 4, 5], [0, 0, 0]], (3, 2)),
            (2, [[2, 1, 0], [5, 4, 3], [0, 0, 0]], (3, 2)),
            (3, [[5, 4, 3], [2, 1, 0], [0, 0, 0]], (3, 2)),
            (4, [[3, 4, 5], [0, 1, 2], [0, 0, 0]], (3, 2)),
            (5, [[0, 3, 0], [1, 4, 0], [2, 5, 0]], (2, 3)),
            (6, [[3, 0, 0], [4, 1, 0], [5, 2, 0]], (2, 3)),
            (7, [[5, 2, 0], [4, 1, 0], [3, 0, 0]], (2, 3)),
            (8, [[2, 5, 0], [1, 4, 0], [0, 3, 0]], (2, 3)),
        ];
        for (orientation, rows, (w, h)) in expect {
            let out = source.clone().orient(orientation).unwrap();
            assert_eq!((out.width, out.height), (w, h), "{orientation}");
            for y in 0..h {
                for x in 0..w {
                    assert_eq!(
                        at(&out, x, y),
                        rows[y as usize][x as usize],
                        "{orientation} {x} {y}"
                    );
                }
            }
        }
        assert_eq!(source.clone().orient(9).err(), Some(Status::Options));
    }

    #[test]
    fn flips_keep_whole_pixels_together() {
        let rgb = Image::from_data(3, 3, 3, (0..27).collect()).unwrap();
        let flipped = rgb.clone().orient(2).unwrap();
        assert_eq!(&flipped.data[..9], &[6, 7, 8, 3, 4, 5, 0, 1, 2]);
        let upside = rgb.orient(4).unwrap();
        assert_eq!(&upside.data[..9], &[18, 19, 20, 21, 22, 23, 24, 25, 26]);
        assert_eq!(&upside.data[9..18], &[9, 10, 11, 12, 13, 14, 15, 16, 17]);
    }

    #[test]
    fn premultiplication_round_trips_opaque_and_zeroes_clear() {
        let mut image = Image::from_data(
            3,
            1,
            4,
            vec![200, 100, 50, 255, 200, 100, 50, 0, 255, 255, 255, 128],
        )
        .unwrap();
        image.premultiply();
        assert_eq!(&image.data[..4], &[200, 100, 50, 255]);
        assert_eq!(&image.data[4..8], &[0, 0, 0, 0]);
        assert_eq!(&image.data[8..], &[128, 128, 128, 128]);
        image.unpremultiply();
        assert_eq!(&image.data[..4], &[200, 100, 50, 255]);
        assert_eq!(&image.data[8..], &[255, 255, 255, 128]);
    }

    #[test]
    fn colour_counting_stops_past_the_limit() {
        let image = numbered(16, 16);
        assert!(image.distinct_colours_at_most(256).unwrap());
        assert!(!image.distinct_colours_at_most(255).unwrap());
        let rgb = Image::from_data(2, 1, 3, vec![1, 2, 3, 1, 2, 3]).unwrap();
        assert!(rgb.distinct_colours_at_most(1).unwrap());
    }

    #[test]
    fn alpha_is_dropped_only_when_opaque() {
        let opaque = Image::from_data(1, 1, 4, vec![1, 2, 3, 255]).unwrap();
        assert_eq!(
            opaque.into_opaque_if_possible().unwrap().data,
            vec![1, 2, 3]
        );
        let clear = Image::from_data(1, 1, 4, vec![1, 2, 3, 254]).unwrap();
        assert_eq!(clear.into_opaque_if_possible().unwrap().channels, 4);
    }

    #[test]
    fn composited_luma_lays_transparency_on_black() {
        let image = Image::from_data(2, 1, 4, vec![255, 255, 255, 0, 255, 255, 255, 255]).unwrap();
        assert_eq!(image.composited_luma().unwrap().data, vec![0, 255]);
        assert_eq!(luma_of(255, 0, 0), 76);
        assert_eq!(luma_of(0, 255, 0), 150);
        assert_eq!(luma_of(0, 0, 255), 29);
    }

    #[test]
    fn geometry_is_checked() {
        assert_eq!(Image::new(0, 1, 3).err(), Some(Status::Options));
        assert_eq!(Image::new(1, 1, 2).err(), Some(Status::Options));
        assert_eq!(
            Image::from_data(2, 2, 3, vec![0; 11]).err(),
            Some(Status::Decode)
        );
        assert_eq!(buffer_len(u32::MAX, u32::MAX, 4), Err(Status::Memory));
        assert_eq!(buffer_len(3, 2, 4), Ok(24));
    }
}
