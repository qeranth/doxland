use jpeg_encoder::{ChromaSubsamplingMethod, Encoder, SamplingFactor};

use crate::frame::{MediaResult, Status};
use crate::pixels::Image;

fn dimension(value: u32) -> MediaResult<u16> {
    u16::try_from(value).map_err(|_| Status::Output)
}

pub fn jpeg(composited: &Image, quality: u8, progressive: bool) -> MediaResult<Vec<u8>> {
    let colour = match composited.channels {
        3 => jpeg_encoder::ColorType::Rgb,
        4 => jpeg_encoder::ColorType::Rgba,
        _ => return Err(Status::Output),
    };
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    encoder.set_progressive(progressive);
    encoder.set_optimized_huffman_tables(true);
    encoder
        .encode(
            &composited.data,
            dimension(composited.width)?,
            dimension(composited.height)?,
            colour,
        )
        .map_err(|_| Status::Output)?;
    Ok(out)
}

pub fn webp(straight: &Image) -> MediaResult<Vec<u8>> {
    let colour = match straight.channels {
        3 => image_webp::ColorType::Rgb8,
        4 => image_webp::ColorType::Rgba8,
        _ => return Err(Status::Output),
    };
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(&straight.data, straight.width, straight.height, colour)
        .map_err(|_| Status::Output)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_output_carries_only_jfif() {
        let image = Image::from_data(16, 16, 3, vec![120; 16 * 16 * 3]).unwrap();
        for progressive in [false, true] {
            let out = jpeg(&image, 82, progressive).unwrap();
            assert_eq!(&out[..4], &[0xFF, 0xD8, 0xFF, 0xE0]);
            assert_eq!(&out[6..11], b"JFIF\0");
            assert!(!out.windows(2).any(|w| w == [0xFF, 0xE1]));
            assert!(!out.windows(2).any(|w| w == [0xFF, 0xE2]));
            assert_eq!(&out[out.len() - 2..], &[0xFF, 0xD9]);
        }
    }

    #[test]
    fn webp_output_is_simple_lossless() {
        let image = Image::from_data(4, 4, 4, vec![10; 64]).unwrap();
        let out = webp(&image).unwrap();
        assert_eq!(&out[..4], b"RIFF");
        assert_eq!(&out[8..16], b"WEBPVP8L");
    }
}
