use std::io::Cursor;
use std::num::NonZeroU64;

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::frame::{MediaResult, Status};
use crate::limits::{DECODE_BUDGET_BYTES, Format, MEDIA_MAX_DIM, MEDIA_MAX_JPEG_SCANS};
use crate::pixels::{Image, alloc, buffer_len};
use crate::probe::Probe;

fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

pub fn first_frame(input: &[u8], probe: &Probe) -> MediaResult<Image> {
    let image = match probe.format {
        Format::Jpeg => jpeg(input.get(..probe.primary_len).ok_or(Status::Decode)?)?,
        Format::Png => png(input, probe)?,
        Format::Webp => webp(input, probe)?,
        Format::Gif => gif(input, probe)?,
    };
    if image.width != probe.width || image.height != probe.height {
        return Err(Status::Decode);
    }
    image.into_opaque_if_possible()
}

fn jpeg(input: &[u8]) -> MediaResult<Image> {
    let max_dim = index(MEDIA_MAX_DIM);
    let options = DecoderOptions::default()
        .set_use_unsafe(false)
        .set_max_width(max_dim)
        .set_max_height(max_dim)
        .jpeg_set_max_scans(index(MEDIA_MAX_JPEG_SCANS))
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_strict_mode(true);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(input), options);
    decoder.decode_headers().map_err(|_| Status::Decode)?;
    let info = decoder.info().ok_or(Status::Decode)?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let len = decoder.output_buffer_size().ok_or(Status::Decode)?;
    if len != buffer_len(width, height, 3)? {
        return Err(Status::Decode);
    }
    let mut data = alloc(len, 0u8)?;
    decoder.decode_into(&mut data).map_err(|_| Status::Decode)?;
    Image::from_data(width, height, 3, data)
}

fn widen16(high: u8, low: u8) -> u8 {
    let value = u32::from(u16::from_be_bytes([high, low]));
    u8::try_from((value * 255 + 32_767) / 65_535).unwrap_or(255)
}

const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

struct PngLayout {
    width: usize,
    height: usize,
    in_channels: usize,
    out_channels: u8,
    sixteen: bool,
}

impl PngLayout {
    fn pixel_len(&self) -> usize {
        self.in_channels * if self.sixteen { 2 } else { 1 }
    }

    fn place(
        &self,
        image: &mut Image,
        row: &[u8],
        y: usize,
        x0: usize,
        dx: usize,
    ) -> MediaResult<()> {
        let pixel_len = self.pixel_len();
        if !row.len().is_multiple_of(pixel_len) || y >= self.height {
            return Err(Status::Decode);
        }
        let out_channels = usize::from(self.out_channels);
        for (i, px) in row.chunks_exact(pixel_len).enumerate() {
            let x = x0 + i * dx;
            if x >= self.width {
                return Err(Status::Decode);
            }
            let sample = |n: usize| -> u8 {
                if self.sixteen {
                    widen16(px[2 * n], px[2 * n + 1])
                } else {
                    px[n]
                }
            };
            let out = (y * self.width + x) * out_channels;
            let dst = &mut image.data[out..out + out_channels];
            match self.in_channels {
                1 => dst.copy_from_slice(&[sample(0); 3]),
                2 => dst.copy_from_slice(&[sample(0), sample(0), sample(0), sample(1)]),
                3 => dst.copy_from_slice(&[sample(0), sample(1), sample(2)]),
                _ => dst.copy_from_slice(&[sample(0), sample(1), sample(2), sample(3)]),
            }
        }
        Ok(())
    }
}

fn png(input: &[u8], probe: &Probe) -> MediaResult<Image> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(input),
        png::Limits {
            bytes: DECODE_BUDGET_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|error| match error {
        png::DecodingError::LimitsExceeded => Status::Pixels,
        _ => Status::Decode,
    })?;
    let info = reader.info();
    if info.width != probe.width || info.height != probe.height {
        return Err(Status::Decode);
    }
    let interlaced = info.interlaced;
    let (colour, depth) = reader.output_color_type();
    let in_channels = match colour {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(Status::Decode),
    };
    let sixteen = match depth {
        png::BitDepth::Eight => false,
        png::BitDepth::Sixteen => true,
        _ => return Err(Status::Decode),
    };
    let layout = PngLayout {
        width: index(probe.width),
        height: index(probe.height),
        in_channels,
        out_channels: if in_channels % 2 == 0 { 4 } else { 3 },
        sixteen,
    };
    let mut image = Image::new(probe.width, probe.height, layout.out_channels)?;
    if interlaced {
        for &(x0, y0, dx, dy) in &ADAM7 {
            let samples = layout.width.saturating_sub(x0).div_ceil(dx);
            let lines = layout.height.saturating_sub(y0).div_ceil(dy);
            if samples == 0 || lines == 0 {
                continue;
            }
            for line in 0..lines {
                let row = reader
                    .next_interlaced_row()
                    .map_err(|_| Status::Decode)?
                    .ok_or(Status::Decode)?;
                if row.data().len() != samples * layout.pixel_len() {
                    return Err(Status::Decode);
                }
                layout.place(&mut image, row.data(), y0 + line * dy, x0, dx)?;
            }
        }
    } else {
        for y in 0..layout.height {
            let row = reader
                .next_row()
                .map_err(|_| Status::Decode)?
                .ok_or(Status::Decode)?;
            if row.data().len() != layout.width * layout.pixel_len() {
                return Err(Status::Decode);
            }
            layout.place(&mut image, row.data(), y, 0, 1)?;
        }
    }
    Ok(image)
}

fn webp(input: &[u8], probe: &Probe) -> MediaResult<Image> {
    let mut decoder =
        image_webp::WebPDecoder::new(Cursor::new(input)).map_err(|_| Status::Decode)?;
    decoder.set_memory_limit(DECODE_BUDGET_BYTES);
    if decoder.is_animated() {
        return Err(Status::Format);
    }
    let (width, height) = decoder.dimensions();
    if (width, height) != (probe.width, probe.height) {
        return Err(Status::Decode);
    }
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let len = decoder.output_buffer_size().ok_or(Status::Memory)?;
    if len != buffer_len(width, height, channels)? {
        return Err(Status::Decode);
    }
    let mut data = alloc(len, 0u8)?;
    decoder.read_image(&mut data).map_err(|_| Status::Decode)?;
    Image::from_data(width, height, channels, data)
}

fn gif(input: &[u8], probe: &Probe) -> MediaResult<Image> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let budget = u64::try_from(DECODE_BUDGET_BYTES).map_err(|_| Status::Memory)?;
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        NonZeroU64::new(budget).ok_or(Status::Memory)?,
    ));
    options.check_frame_consistency(true);
    let mut decoder = options
        .read_info(Cursor::new(input))
        .map_err(|_| Status::Decode)?;
    if (u32::from(decoder.width()), u32::from(decoder.height())) != (probe.width, probe.height) {
        return Err(Status::Decode);
    }
    let mut canvas = Image::new(probe.width, probe.height, 4)?;
    let frame = decoder
        .read_next_frame()
        .map_err(|_| Status::Decode)?
        .ok_or(Status::Decode)?;
    let (left, top) = (u32::from(frame.left), u32::from(frame.top));
    let (width, height) = (u32::from(frame.width), u32::from(frame.height));
    if left + width > canvas.width
        || top + height > canvas.height
        || frame.buffer.len() != buffer_len(width, height, 4)?
    {
        return Err(Status::Decode);
    }
    let canvas_w = index(canvas.width);
    let row_len = index(width) * 4;
    for (y, row) in frame.buffer.chunks_exact(row_len).enumerate() {
        let to = ((index(top) + y) * canvas_w + index(left)) * 4;
        canvas.data[to..to + row_len].copy_from_slice(row);
    }
    Ok(canvas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_longer_than_its_input_is_a_decode_failure() {
        let probe = Probe {
            format: Format::Jpeg,
            width: 1,
            height: 1,
            frames: 1,
            alpha: false,
            orientation: 1,
            container_len: 64,
            primary_len: 64,
            lossless: false,
        };
        assert_eq!(
            first_frame(&[0xFF, 0xD8, 0xFF], &probe).err(),
            Some(Status::Decode)
        );
    }

    #[test]
    fn sixteen_bit_samples_round_to_eight_bits() {
        assert_eq!(widen16(0, 0), 0);
        assert_eq!(widen16(0xFF, 0xFF), 255);
        assert_eq!(widen16(0x80, 0x00), 128);
        assert_eq!(widen16(0x00, 0x80), 0);
        assert_eq!(widen16(0x00, 0x81), 1);
    }
}
