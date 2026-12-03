use crate::frame::{MediaResult, Status};
use crate::limits::Format;
use crate::probe::{
    PNG_SIGNATURE, Probe, gif_block, gif_screen_end, jpeg_entropy_end, jpeg_segment, png_chunk,
    probe, riff_chunk,
};

const JFIF_ID: &[u8] = b"JFIF\0";
const ADOBE_ID: &[u8] = b"Adobe";
const VP8X_CLEARED: u8 = 0x20 | 0x08 | 0x04 | 0x02;

pub fn strip(input: &[u8], probed: &Probe, max_pixels: u32) -> MediaResult<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(input.len())
        .map_err(|_| Status::Memory)?;
    match probed.format {
        Format::Jpeg => jpeg(&input[..probed.primary_len], &mut out)?,
        Format::Png => png(input, &mut out)?,
        Format::Webp => webp(input, probed, &mut out)?,
        Format::Gif => gif(input, probed, &mut out)?,
    }
    let again = probe(&out, max_pixels)?;
    if (again.width, again.height, again.format) != (probed.width, probed.height, probed.format) {
        return Err(Status::Decode);
    }
    Ok(out)
}

fn jpeg(input: &[u8], out: &mut Vec<u8>) -> MediaResult<()> {
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut pos = 2;
    loop {
        let segment = jpeg_segment(input, pos)?;
        let body = &input[segment.body..segment.end];
        match segment.marker {
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                return Ok(());
            }
            0xE0 if body.starts_with(JFIF_ID) && body.len() >= 12 => {
                out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
                out.extend_from_slice(&body[..12]);
                out.extend_from_slice(&[0, 0]);
            }
            0xEE if body.starts_with(ADOBE_ID) => {
                out.extend_from_slice(&[0xFF, 0xEE]);
                out.extend_from_slice(&input[segment.body - 2..segment.end]);
            }
            0xC0..=0xC2 | 0xC4 | 0xDB | 0xDD => {
                out.push(0xFF);
                out.push(segment.marker);
                out.extend_from_slice(&input[segment.body - 2..segment.end]);
            }
            0xDA => {
                let data_end = jpeg_entropy_end(input, segment.end)?;
                out.extend_from_slice(&[0xFF, 0xDA]);
                out.extend_from_slice(&input[segment.body - 2..data_end]);
                pos = data_end;
                continue;
            }
            _ => {}
        }
        pos = segment.end;
    }
}

const PNG_KEEP: [&[u8; 4]; 5] = [b"IHDR", b"PLTE", b"tRNS", b"IDAT", b"IEND"];

fn png(input: &[u8], out: &mut Vec<u8>) -> MediaResult<()> {
    out.extend_from_slice(&PNG_SIGNATURE);
    let mut pos = PNG_SIGNATURE.len();
    loop {
        let chunk = png_chunk(input, pos)?;
        if PNG_KEEP.contains(&&chunk.kind) {
            out.extend_from_slice(&input[chunk.start..chunk.end]);
        }
        pos = chunk.end;
        if &chunk.kind == b"IEND" {
            return Ok(());
        }
    }
}

fn push_riff_chunk(out: &mut Vec<u8>, fourcc: [u8; 4], data: &[u8]) -> MediaResult<()> {
    out.extend_from_slice(&fourcc);
    out.extend_from_slice(
        &u32::try_from(data.len())
            .map_err(|_| Status::Decode)?
            .to_le_bytes(),
    );
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    Ok(())
}

fn webp(input: &[u8], probed: &Probe, out: &mut Vec<u8>) -> MediaResult<()> {
    let end = probed.container_len;
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    let mut pos = 12;
    while pos < end {
        let chunk = riff_chunk(input, pos, end)?;
        match &chunk.fourcc {
            b"VP8X" => {
                let mut header = [0u8; 10];
                header.copy_from_slice(chunk.data.get(..10).ok_or(Status::Decode)?);
                header[0] &= !VP8X_CLEARED;
                push_riff_chunk(out, *b"VP8X", &header)?;
            }
            b"VP8 " | b"VP8L" | b"ALPH" => {
                out.extend_from_slice(&input[chunk.start..chunk.end]);
            }
            _ => {}
        }
        pos = chunk.end;
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| Status::Decode)?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(())
}

fn gif(input: &[u8], probed: &Probe, out: &mut Vec<u8>) -> MediaResult<()> {
    let mut pos = gif_screen_end(input)?;
    out.extend_from_slice(&input[..pos]);
    let mut control: Option<(usize, usize)> = None;
    loop {
        let block = gif_block(input, pos, probed.width, probed.height)?;
        pos = block.end;
        match block.kind {
            0x21 if block.label == 0xF9 => control = Some((block.start, block.end)),
            0x2C => {
                if let Some((start, end)) = control {
                    out.extend_from_slice(&input[start..end]);
                }
                out.extend_from_slice(&input[block.start..block.end]);
                out.push(0x3B);
                return Ok(());
            }
            0x3B => return Err(Status::Decode),
            _ => {}
        }
    }
}
