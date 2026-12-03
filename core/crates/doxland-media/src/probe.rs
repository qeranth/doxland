use crate::exif;
use crate::frame::{MediaResult, Status};
use crate::limits::{Format, MEDIA_MAX_DIM, MEDIA_MAX_FRAMES, MEDIA_MAX_JPEG_SCANS};

pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const MPF_ID: &[u8] = b"MPF\0";
const SECONDARY_IMAGES_MAX: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub alpha: bool,
    pub orientation: u8,
    pub container_len: usize,
    pub primary_len: usize,
    pub lossless: bool,
}

impl Probe {
    pub fn oriented_size(&self, orientation: u8) -> (u32, u32) {
        if orientation >= 5 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

pub fn sniff(input: &[u8]) -> Option<Format> {
    if input.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if input.starts_with(&PNG_SIGNATURE) {
        Some(Format::Png)
    } else if input.len() >= 12 && &input[..4] == b"RIFF" && &input[8..12] == b"WEBP" {
        Some(Format::Webp)
    } else if input.starts_with(b"GIF87a") || input.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else {
        None
    }
}

pub fn probe(input: &[u8], max_pixels: u32) -> MediaResult<Probe> {
    let format = sniff(input).ok_or(Status::Format)?;
    let probe = match format {
        Format::Jpeg => jpeg(input, max_pixels)?,
        Format::Png => png(input, max_pixels)?,
        Format::Webp => webp(input, max_pixels)?,
        Format::Gif => gif(input, max_pixels)?,
    };
    if probe.container_len != input.len() {
        return Err(Status::Trailing);
    }
    Ok(probe)
}

fn check_size(width: u32, height: u32, max_pixels: u32) -> MediaResult<()> {
    if width == 0 || height == 0 {
        return Err(Status::Decode);
    }
    if width > MEDIA_MAX_DIM
        || height > MEDIA_MAX_DIM
        || u64::from(width) * u64::from(height) > u64::from(max_pixels)
    {
        return Err(Status::Pixels);
    }
    Ok(())
}

fn slice(input: &[u8], at: usize, len: usize) -> MediaResult<&[u8]> {
    let end = at.checked_add(len).ok_or(Status::Decode)?;
    input.get(at..end).ok_or(Status::Decode)
}

fn byte(input: &[u8], at: usize) -> MediaResult<u8> {
    input.get(at).copied().ok_or(Status::Decode)
}

fn be16(input: &[u8], at: usize) -> MediaResult<u16> {
    let b = slice(input, at, 2)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn le16(input: &[u8], at: usize) -> MediaResult<u16> {
    let b = slice(input, at, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn be32(input: &[u8], at: usize) -> MediaResult<u32> {
    let b = slice(input, at, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn le32(input: &[u8], at: usize) -> MediaResult<u32> {
    let b = slice(input, at, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn le24(input: &[u8], at: usize) -> MediaResult<u32> {
    let b = slice(input, at, 3)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

fn to_usize(value: u32) -> MediaResult<usize> {
    usize::try_from(value).map_err(|_| Status::Decode)
}

pub fn jpeg_entropy_end(input: &[u8], mut pos: usize) -> MediaResult<usize> {
    loop {
        let found = input
            .get(pos..)
            .ok_or(Status::Decode)?
            .iter()
            .position(|&value| value == 0xFF)
            .ok_or(Status::Decode)?;
        pos += found;
        let next = byte(input, pos + 1)?;
        if next == 0x00 || (0xD0..=0xD7).contains(&next) {
            pos += 2;
            continue;
        }
        return Ok(pos);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegSegment {
    pub marker: u8,
    pub start: usize,
    pub body: usize,
    pub end: usize,
}

pub fn jpeg_segment(input: &[u8], pos: usize) -> MediaResult<JpegSegment> {
    if byte(input, pos)? != 0xFF {
        return Err(Status::Decode);
    }
    let mut at = pos;
    while input.get(at) == Some(&0xFF) {
        at += 1;
    }
    let marker = byte(input, at)?;
    at += 1;
    if matches!(marker, 0xD9 | 0x01) {
        return Ok(JpegSegment {
            marker,
            start: pos,
            body: at,
            end: at,
        });
    }
    if matches!(marker, 0x00 | 0xD0..=0xD8) {
        return Err(Status::Decode);
    }
    let length = usize::from(be16(input, at)?);
    if length < 2 {
        return Err(Status::Decode);
    }
    let end = at.checked_add(length).ok_or(Status::Decode)?;
    if end > input.len() {
        return Err(Status::Decode);
    }
    Ok(JpegSegment {
        marker,
        start: pos,
        body: at + 2,
        end,
    })
}

fn sof_size(body: &[u8]) -> MediaResult<(u32, u32)> {
    if body.len() < 6 {
        return Err(Status::Decode);
    }
    if body[0] != 8 {
        return Err(Status::Format);
    }
    let height = u32::from(u16::from_be_bytes([body[1], body[2]]));
    let width = u32::from(u16::from_be_bytes([body[3], body[4]]));
    let components = body[5];
    if !matches!(components, 1 | 3 | 4) || body.len() != 6 + 3 * usize::from(components) {
        return Err(Status::Decode);
    }
    for component in body[6..].chunks_exact(3) {
        let (h, v) = (component[1] >> 4, component[1] & 0x0F);
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || component[2] > 3 {
            return Err(Status::Decode);
        }
    }
    Ok((width, height))
}

struct JpegWalk {
    size: Option<(u32, u32)>,
    orientation: Option<u8>,
    scans: u32,
    mpf: bool,
    end: usize,
}

fn jpeg_walk(input: &[u8], start: usize, max_pixels: u32, primary: bool) -> MediaResult<JpegWalk> {
    if slice(input, start, 2)? != [0xFF, 0xD8] {
        return Err(Status::Decode);
    }
    let mut walk = JpegWalk {
        size: None,
        orientation: None,
        scans: 0,
        mpf: false,
        end: 0,
    };
    let mut pos = start + 2;
    loop {
        let segment = jpeg_segment(input, pos)?;
        let body = &input[segment.body..segment.end];
        match segment.marker {
            0xD9 => {
                if walk.size.is_none() || walk.scans == 0 {
                    return Err(Status::Decode);
                }
                walk.end = segment.end;
                return Ok(walk);
            }
            0xC0..=0xC2 => {
                if walk.size.is_some() {
                    return Err(Status::Decode);
                }
                let (width, height) = sof_size(body)?;
                if primary {
                    check_size(width, height, max_pixels)?;
                } else if width == 0 || height == 0 {
                    return Err(Status::Decode);
                }
                walk.size = Some((width, height));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xF7 | 0xCC => {
                return Err(Status::Format);
            }
            0xDA => {
                if walk.size.is_none() {
                    return Err(Status::Decode);
                }
                let count = usize::from(*body.first().ok_or(Status::Decode)?);
                if !(1..=4).contains(&count) || body.len() != 4 + 2 * count {
                    return Err(Status::Decode);
                }
                walk.scans += 1;
                if walk.scans > MEDIA_MAX_JPEG_SCANS {
                    return Err(Status::Pixels);
                }
                pos = jpeg_entropy_end(input, segment.end)?;
                continue;
            }
            0xE1 => {
                if primary && walk.orientation.is_none() && body.starts_with(b"Exif\0\0") {
                    walk.orientation = Some(exif::orientation(body));
                }
            }
            0xE2 => {
                walk.mpf |= primary && body.starts_with(MPF_ID);
            }
            0x01 | 0xC4 | 0xDB | 0xDD | 0xE0 | 0xE3..=0xEF | 0xFE => {}
            _ => return Err(Status::Decode),
        }
        pos = segment.end;
    }
}

fn jpeg(input: &[u8], max_pixels: u32) -> MediaResult<Probe> {
    let primary = jpeg_walk(input, 0, max_pixels, true)?;
    let (width, height) = primary.size.ok_or(Status::Decode)?;
    let mut end = primary.end;
    if primary.mpf {
        let mut secondary = 0usize;
        while secondary < SECONDARY_IMAGES_MAX
            && input.get(end..end + 3) == Some(&[0xFF, 0xD8, 0xFF])
        {
            end = jpeg_walk(input, end, 0, false)?.end;
            secondary += 1;
        }
    }
    Ok(Probe {
        format: Format::Jpeg,
        width,
        height,
        frames: 1,
        alpha: false,
        orientation: primary.orientation.unwrap_or(1),
        container_len: end,
        primary_len: primary.end,
        lossless: false,
    })
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut slot = 0usize;
    let mut n = 0u32;
    while slot < 256 {
        let mut c = n;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[slot] = c;
        slot += 1;
        n += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for part in parts {
        for &value in *part {
            crc = CRC_TABLE[usize::from(crc.to_le_bytes()[0] ^ value)] ^ (crc >> 8);
        }
    }
    crc ^ 0xFFFF_FFFF
}

#[derive(Debug)]
pub struct PngChunk<'a> {
    pub kind: [u8; 4],
    pub data: &'a [u8],
    pub start: usize,
    pub end: usize,
}

pub fn png_chunk(input: &[u8], pos: usize) -> MediaResult<PngChunk<'_>> {
    let length = be32(input, pos)?;
    if length > 0x7FFF_FFFF {
        return Err(Status::Decode);
    }
    let length = to_usize(length)?;
    let kind: [u8; 4] = slice(input, pos + 4, 4)?
        .try_into()
        .map_err(|_| Status::Decode)?;
    if !kind.iter().all(u8::is_ascii_alphabetic) {
        return Err(Status::Decode);
    }
    let data = slice(input, pos + 8, length)?;
    let stored = be32(input, pos + 8 + length)?;
    if crc32(&[&kind, data]) != stored {
        return Err(Status::Decode);
    }
    Ok(PngChunk {
        kind,
        data,
        start: pos,
        end: pos + 12 + length,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ImageData {
    Before,
    Inside,
    After,
}

struct PngWalk {
    colour: u8,
    depth: u8,
    palette: bool,
    transparency: bool,
    data: ImageData,
    orientation: Option<u8>,
    animation: bool,
    frames: u32,
}

impl PngWalk {
    fn new(colour: u8, depth: u8) -> PngWalk {
        PngWalk {
            colour,
            depth,
            palette: false,
            transparency: false,
            data: ImageData::Before,
            orientation: None,
            animation: false,
            frames: 0,
        }
    }

    fn step(&mut self, chunk: &PngChunk<'_>) -> MediaResult<bool> {
        if &chunk.kind != b"IDAT" && self.data == ImageData::Inside {
            self.data = ImageData::After;
        }
        let before = self.data == ImageData::Before;
        match &chunk.kind {
            b"PLTE" => {
                let entries = chunk.data.len() / 3;
                if self.palette
                    || !before
                    || !chunk.data.len().is_multiple_of(3)
                    || !(1..=256).contains(&entries)
                    || matches!(self.colour, 0 | 4)
                    || (self.colour == 3 && entries > 1usize << self.depth)
                {
                    return Err(Status::Decode);
                }
                self.palette = true;
            }
            b"tRNS" => {
                if self.transparency
                    || !before
                    || matches!(self.colour, 4 | 6)
                    || (self.colour == 3 && !self.palette)
                {
                    return Err(Status::Decode);
                }
                self.transparency = true;
            }
            b"IDAT" => {
                if self.data == ImageData::After || (self.colour == 3 && !self.palette) {
                    return Err(Status::Decode);
                }
                self.data = ImageData::Inside;
            }
            b"acTL" => {
                if self.animation || !before || chunk.data.len() != 8 {
                    return Err(Status::Decode);
                }
                self.animation = true;
            }
            b"fcTL" => {
                if !self.animation {
                    return Err(Status::Decode);
                }
                self.frames += 1;
                if self.frames > MEDIA_MAX_FRAMES {
                    return Err(Status::Pixels);
                }
            }
            b"eXIf" => {
                if self.orientation.is_none() && before {
                    self.orientation = Some(exif::orientation(chunk.data));
                }
            }
            b"IEND" => {
                if !chunk.data.is_empty() || before {
                    return Err(Status::Decode);
                }
                return Ok(true);
            }
            kind if kind[0].is_ascii_uppercase() => return Err(Status::Decode),
            _ => {}
        }
        Ok(false)
    }
}

fn png(input: &[u8], max_pixels: u32) -> MediaResult<Probe> {
    let header = png_chunk(input, PNG_SIGNATURE.len())?;
    if &header.kind != b"IHDR" || header.data.len() != 13 {
        return Err(Status::Decode);
    }
    let width = be32(header.data, 0)?;
    let height = be32(header.data, 4)?;
    let depth = header.data[8];
    let colour = header.data[9];
    let valid = match colour {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !valid || header.data[10] != 0 || header.data[11] != 0 || header.data[12] > 1 {
        return Err(Status::Decode);
    }
    if width > 0x7FFF_FFFF || height > 0x7FFF_FFFF {
        return Err(Status::Decode);
    }
    check_size(width, height, max_pixels)?;
    let mut walk = PngWalk::new(colour, depth);
    let mut pos = header.end;
    loop {
        let chunk = png_chunk(input, pos)?;
        pos = chunk.end;
        if walk.step(&chunk)? {
            break;
        }
    }
    Ok(Probe {
        format: Format::Png,
        width,
        height,
        frames: walk.frames.max(1),
        alpha: matches!(colour, 4 | 6) || walk.transparency,
        orientation: walk.orientation.unwrap_or(1),
        container_len: pos,
        primary_len: pos,
        lossless: true,
    })
}

#[derive(Debug)]
pub struct RiffChunk<'a> {
    pub fourcc: [u8; 4],
    pub data: &'a [u8],
    pub start: usize,
    pub end: usize,
}

pub fn riff_chunk(input: &[u8], pos: usize, limit: usize) -> MediaResult<RiffChunk<'_>> {
    let fourcc: [u8; 4] = slice(input, pos, 4)?
        .try_into()
        .map_err(|_| Status::Decode)?;
    let size = to_usize(le32(input, pos + 4)?)?;
    let padded = size.checked_add(size & 1).ok_or(Status::Decode)?;
    let end = (pos + 8).checked_add(padded).ok_or(Status::Decode)?;
    if end > limit {
        return Err(Status::Decode);
    }
    Ok(RiffChunk {
        fourcc,
        data: slice(input, pos + 8, size)?,
        start: pos,
        end,
    })
}

fn vp8_size(data: &[u8]) -> MediaResult<(u32, u32)> {
    if data.len() < 10
        || data[0] & 1 != 0
        || (data[0] >> 1) & 7 > 3
        || data[3..6] != [0x9D, 0x01, 0x2A]
    {
        return Err(Status::Decode);
    }
    let width = u32::from(u16::from_le_bytes([data[6], data[7]]) & 0x3FFF);
    let height = u32::from(u16::from_le_bytes([data[8], data[9]]) & 0x3FFF);
    Ok((width, height))
}

fn vp8l_size(data: &[u8]) -> MediaResult<(u32, u32, bool)> {
    if data.len() < 5 || data[0] != 0x2F {
        return Err(Status::Decode);
    }
    let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
    if bits >> 29 != 0 {
        return Err(Status::Decode);
    }
    Ok((
        (bits & 0x3FFF) + 1,
        ((bits >> 14) & 0x3FFF) + 1,
        (bits >> 28) & 1 == 1,
    ))
}

struct WebpImage {
    width: u32,
    height: u32,
    lossless: bool,
    alpha: bool,
}

fn webp_image(input: &[u8], mut pos: usize, end: usize) -> MediaResult<(WebpImage, usize)> {
    let mut alph = false;
    loop {
        let chunk = riff_chunk(input, pos, end)?;
        pos = chunk.end;
        match &chunk.fourcc {
            b"ALPH" => {
                if alph || chunk.data.is_empty() {
                    return Err(Status::Decode);
                }
                alph = true;
            }
            b"VP8 " => {
                let (width, height) = vp8_size(chunk.data)?;
                let image = WebpImage {
                    width,
                    height,
                    lossless: false,
                    alpha: alph,
                };
                return Ok((image, pos));
            }
            b"VP8L" => {
                if alph {
                    return Err(Status::Decode);
                }
                let (width, height, alpha) = vp8l_size(chunk.data)?;
                let image = WebpImage {
                    width,
                    height,
                    lossless: true,
                    alpha,
                };
                return Ok((image, pos));
            }
            _ => return Err(Status::Decode),
        }
    }
}

fn webp(input: &[u8], max_pixels: u32) -> MediaResult<Probe> {
    let riff_size = to_usize(le32(input, 4)?)?;
    if riff_size < 4 || riff_size % 2 == 1 {
        return Err(Status::Decode);
    }
    let end = riff_size.checked_add(8).ok_or(Status::Decode)?;
    if end > input.len() {
        return Err(Status::Decode);
    }
    let first = riff_chunk(input, 12, end)?;
    match &first.fourcc {
        b"VP8 " | b"VP8L" => {
            let (image, after) = webp_image(input, 12, end)?;
            if after != end {
                return Err(Status::Decode);
            }
            check_size(image.width, image.height, max_pixels)?;
            Ok(Probe {
                format: Format::Webp,
                width: image.width,
                height: image.height,
                frames: 1,
                alpha: image.alpha && image.lossless,
                orientation: 1,
                container_len: end,
                primary_len: end,
                lossless: image.lossless,
            })
        }
        b"VP8X" => webp_extended(input, &first, end, max_pixels),
        _ => Err(Status::Decode),
    }
}

fn webp_extended(
    input: &[u8],
    first: &RiffChunk<'_>,
    end: usize,
    max_pixels: u32,
) -> MediaResult<Probe> {
    if first.data.len() != 10 {
        return Err(Status::Decode);
    }
    let flags = first.data[0];
    if flags & 0x02 != 0 {
        return Err(Status::Format);
    }
    let width = le24(first.data, 4)? + 1;
    let height = le24(first.data, 7)? + 1;
    check_size(width, height, max_pixels)?;
    let mut pos = first.end;
    let mut orientation = None;
    let mut image: Option<WebpImage> = None;
    while pos < end {
        let chunk = riff_chunk(input, pos, end)?;
        match &chunk.fourcc {
            b"ALPH" | b"VP8 " | b"VP8L" if image.is_none() => {
                let (found, after) = webp_image(input, pos, end)?;
                if found.width != width || found.height != height {
                    return Err(Status::Decode);
                }
                image = Some(found);
                pos = after;
            }
            b"EXIF" => {
                if orientation.is_none() {
                    orientation = Some(exif::orientation(chunk.data));
                }
                pos = chunk.end;
            }
            b"ANIM" | b"ANMF" => return Err(Status::Format),
            b"ALPH" | b"VP8 " | b"VP8L" | b"VP8X" => return Err(Status::Decode),
            _ => pos = chunk.end,
        }
    }
    let image = image.ok_or(Status::Decode)?;
    Ok(Probe {
        format: Format::Webp,
        width,
        height,
        frames: 1,
        alpha: flags & 0x10 != 0 && image.alpha,
        orientation: orientation.unwrap_or(1),
        container_len: end,
        primary_len: end,
        lossless: image.lossless,
    })
}

pub fn gif_sub_blocks(input: &[u8], mut pos: usize) -> MediaResult<usize> {
    loop {
        let size = usize::from(byte(input, pos)?);
        pos += 1;
        if size == 0 {
            return Ok(pos);
        }
        pos = pos.checked_add(size).ok_or(Status::Decode)?;
        if pos > input.len() {
            return Err(Status::Decode);
        }
    }
}

pub fn gif_palette_len(flags: u8) -> usize {
    if flags & 0x80 == 0 {
        0
    } else {
        3usize << ((flags & 0x07) + 1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GifBlock {
    pub kind: u8,
    pub label: u8,
    pub start: usize,
    pub end: usize,
}

pub fn gif_block(input: &[u8], pos: usize, width: u32, height: u32) -> MediaResult<GifBlock> {
    let kind = byte(input, pos)?;
    match kind {
        0x21 => {
            let label = byte(input, pos + 1)?;
            let end = if label == 0xF9 {
                let block = slice(input, pos + 2, 6)?;
                if block[0] != 4 || block[5] != 0 {
                    return Err(Status::Decode);
                }
                pos + 8
            } else {
                gif_sub_blocks(input, pos + 2)?
            };
            Ok(GifBlock {
                kind,
                label,
                start: pos,
                end,
            })
        }
        0x2C => {
            let left = u32::from(le16(input, pos + 1)?);
            let top = u32::from(le16(input, pos + 3)?);
            let fw = u32::from(le16(input, pos + 5)?);
            let fh = u32::from(le16(input, pos + 7)?);
            let flags = byte(input, pos + 9)?;
            if fw == 0 || fh == 0 || left + fw > width || top + fh > height {
                return Err(Status::Decode);
            }
            let code_at = pos + 10 + gif_palette_len(flags);
            let code_size = byte(input, code_at)?;
            if !(2..=8).contains(&code_size) {
                return Err(Status::Decode);
            }
            Ok(GifBlock {
                kind,
                label: flags,
                start: pos,
                end: gif_sub_blocks(input, code_at + 1)?,
            })
        }
        0x3B => Ok(GifBlock {
            kind,
            label: 0,
            start: pos,
            end: pos + 1,
        }),
        _ => Err(Status::Decode),
    }
}

pub fn gif_screen_end(input: &[u8]) -> MediaResult<usize> {
    let packed = byte(input, 10)?;
    let end = 13 + gif_palette_len(packed);
    if end > input.len() {
        return Err(Status::Decode);
    }
    Ok(end)
}

fn gif(input: &[u8], max_pixels: u32) -> MediaResult<Probe> {
    let width = u32::from(le16(input, 6)?);
    let height = u32::from(le16(input, 8)?);
    check_size(width, height, max_pixels)?;
    let global = byte(input, 10)? & 0x80 != 0;
    let mut pos = gif_screen_end(input)?;
    let mut frames = 0u32;
    let mut alpha = false;
    let mut transparent_next = false;
    loop {
        let block = gif_block(input, pos, width, height)?;
        pos = block.end;
        match block.kind {
            0x21 if block.label == 0xF9 => {
                transparent_next = input[block.start + 3] & 0x01 != 0;
            }
            0x2C => {
                if block.label & 0x80 == 0 && !global {
                    return Err(Status::Decode);
                }
                frames += 1;
                if frames > MEDIA_MAX_FRAMES {
                    return Err(Status::Pixels);
                }
                if frames == 1 {
                    alpha = transparent_next;
                }
                transparent_next = false;
            }
            0x3B => break,
            _ => {}
        }
    }
    if frames == 0 {
        return Err(Status::Decode);
    }
    Ok(Probe {
        format: Format::Gif,
        width,
        height,
        frames,
        alpha,
        orientation: 1,
        container_len: pos,
        primary_len: pos,
        lossless: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffing_uses_magic_bytes_only() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(Format::Jpeg));
        assert_eq!(sniff(&PNG_SIGNATURE), Some(Format::Png));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBP"), Some(Format::Webp));
        assert_eq!(sniff(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff(b"GIF89a"), Some(Format::Gif));
        for refused in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"<?xml version='1.0'?><svg/>",
            b"\0\0\0\x18ftypheic",
            b"\0\0\0\x1cftypavif",
            b"BM\x36\0\0\0",
            b"II*\0",
            b"MM\0*",
            b"%PDF-1.7",
            b"\0\0\x01\0",
            b"8BPS",
            b"\xff\x4f\xff\x51",
            b"\xff\x0a",
            b"",
        ] {
            assert_eq!(sniff(refused), None);
            assert_eq!(probe(refused, 1000).err(), Some(Status::Format));
        }
    }

    #[test]
    fn crc_matches_the_png_reference() {
        assert_eq!(crc32(&[b"IEND"]), 0xAE42_6082);
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
    }

    #[test]
    fn jpeg_entropy_scan_skips_stuffing_and_restarts() {
        let data = [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD3, 0x56, 0xFF, 0xD9];
        assert_eq!(jpeg_entropy_end(&data, 0), Ok(7));
        assert_eq!(jpeg_entropy_end(&data[..5], 0), Err(Status::Decode));
    }

    #[test]
    fn byte_readers_refuse_every_read_past_the_end() {
        let data = [1, 2, 3, 4];
        assert_eq!(be16(&data, 2), Ok(0x0304));
        assert_eq!(le16(&data, 2), Ok(0x0403));
        assert_eq!(be32(&data, 0), Ok(0x0102_0304));
        assert_eq!(le32(&data, 0), Ok(0x0403_0201));
        assert_eq!(le24(&data, 1), Ok(0x0004_0302));
        assert_eq!(byte(&data, 3), Ok(4));
        assert_eq!(slice(&data, 4, 0), Ok(&[][..]));
        for (at, len) in [
            (3, 2),
            (4, 1),
            (1, 4),
            (0, 5),
            (usize::MAX, 2),
            (2, usize::MAX),
        ] {
            assert_eq!(slice(&data, at, len), Err(Status::Decode), "{at} {len}");
        }
        assert_eq!(be16(&data, 3), Err(Status::Decode));
        assert_eq!(le16(&data, usize::MAX), Err(Status::Decode));
        assert_eq!(be32(&data, 1), Err(Status::Decode));
        assert_eq!(le32(&data, 1), Err(Status::Decode));
        assert_eq!(le24(&data, 2), Err(Status::Decode));
        assert_eq!(byte(&data, 4), Err(Status::Decode));
        assert_eq!(to_usize(u32::MAX), Ok(4_294_967_295));
    }

    #[test]
    fn sizes_are_checked_at_their_exact_limits() {
        assert_eq!(check_size(MEDIA_MAX_DIM, 1, u32::MAX), Ok(()));
        assert_eq!(check_size(1, MEDIA_MAX_DIM, u32::MAX), Ok(()));
        assert_eq!(
            check_size(MEDIA_MAX_DIM + 1, 1, u32::MAX),
            Err(Status::Pixels)
        );
        assert_eq!(
            check_size(1, MEDIA_MAX_DIM + 1, u32::MAX),
            Err(Status::Pixels)
        );
        assert_eq!(check_size(0, 1, u32::MAX), Err(Status::Decode));
        assert_eq!(check_size(1, 0, u32::MAX), Err(Status::Decode));
        assert_eq!(check_size(100, 100, 10_000), Ok(()));
        assert_eq!(check_size(100, 101, 10_000), Err(Status::Pixels));
    }

    #[test]
    fn vp8_frame_headers_are_read_only_at_their_exact_length() {
        let frame = [0x00, 0, 0, 0x9D, 0x01, 0x2A, 0x40, 0xC1, 0x20, 0x00];
        assert_eq!(vp8_size(&frame), Ok((320, 32)));
        assert_eq!(vp8_size(&frame[..9]), Err(Status::Decode));
        let mut inter = frame;
        inter[0] = 0x01;
        assert_eq!(vp8_size(&inter), Err(Status::Decode));
        let mut version = frame;
        version[0] = 0x08;
        assert_eq!(vp8_size(&version), Err(Status::Decode));
        let mut start = frame;
        start[5] = 0x2B;
        assert_eq!(vp8_size(&start), Err(Status::Decode));
    }

    #[test]
    fn vp8l_headers_are_read_only_at_their_exact_length() {
        let header = |bits: u32| {
            let mut out = vec![0x2F];
            out.extend_from_slice(&bits.to_le_bytes());
            out
        };
        let alpha = header(0x13F | (0x1F << 14) | (1 << 28));
        assert_eq!(vp8l_size(&alpha), Ok((320, 32, true)));
        assert_eq!(vp8l_size(&header(0x0FFF_FFFF)), Ok((16_384, 16_384, false)));
        assert_eq!(vp8l_size(&alpha[..4]), Err(Status::Decode));
        assert_eq!(vp8l_size(&header(1 << 29)), Err(Status::Decode));
        let mut signature = alpha.clone();
        signature[0] = 0x2E;
        assert_eq!(vp8l_size(&signature), Err(Status::Decode));
    }

    #[test]
    fn gif_sub_blocks_and_the_screen_end_stay_inside_the_input() {
        assert_eq!(gif_sub_blocks(&[0], 0), Ok(1));
        assert_eq!(gif_sub_blocks(&[3, 7, 7, 7, 1, 9, 0], 0), Ok(7));
        assert_eq!(gif_sub_blocks(&[3, 7, 7, 7, 1, 9], 0), Err(Status::Decode));
        assert_eq!(gif_sub_blocks(&[3, 7, 7], 0), Err(Status::Decode));
        assert_eq!(gif_sub_blocks(&[], 0), Err(Status::Decode));
        assert_eq!(gif_sub_blocks(&[0], usize::MAX), Err(Status::Decode));
        let mut screen = vec![0u8; 19];
        screen[10] = 0x80;
        assert_eq!(gif_screen_end(&screen), Ok(19));
        assert_eq!(gif_screen_end(&screen[..18]), Err(Status::Decode));
        assert_eq!(gif_screen_end(&screen[..10]), Err(Status::Decode));
        screen[10] = 0;
        assert_eq!(gif_screen_end(&screen[..13]), Ok(13));
    }

    #[test]
    fn gif_palette_lengths_follow_the_packed_field() {
        assert_eq!(gif_palette_len(0x00), 0);
        assert_eq!(gif_palette_len(0x80), 6);
        assert_eq!(gif_palette_len(0x87), 768);
    }
}
