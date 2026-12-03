use crate::frame::{
    MediaResult, RESPONSE_HEAD_LEN, RESPONSE_MAGIC, Role, Status, VERSION, response_head,
};
use crate::limits::{
    ASCII_MAX_COLS, ASCII_MIN_COLS, ContentType, DOC_SCORE_MAX, Format, MEDIA_MAX_ASCII_ROWS,
    MEDIA_MAX_DIM, MEDIA_MAX_FRAMES, MEDIA_MAX_INPUT, Variant, plan,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeInfo {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub alpha: bool,
    pub orientation: u8,
    pub container_len: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Stripped {
    pub format: Format,
    pub orientation: u8,
    pub bytes: Vec<u8>,
}

impl core::fmt::Debug for Stripped {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Stripped")
            .field("format", &self.format)
            .field("orientation", &self.orientation)
            .field("len", &self.bytes.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsciiArt {
    pub cols: u16,
    pub rows: u16,
    pub text: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Encoded {
    pub variant: Variant,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl core::fmt::Debug for Encoded {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Encoded")
            .field("variant", &self.variant)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("len", &self.bytes.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Transcoded {
    pub content_type: ContentType,
    pub width: u32,
    pub height: u32,
    pub pixel_digest: [u8; 32],
    pub phash: u64,
    pub doc_score: u16,
    pub variants: Vec<Encoded>,
}

impl core::fmt::Debug for Transcoded {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Transcoded")
            .field("content_type", &self.content_type)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("doc_score", &self.doc_score)
            .field("variants", &self.variants)
            .finish_non_exhaustive()
    }
}

impl Transcoded {
    pub fn variant(&self, wanted: Variant) -> Option<&Encoded> {
        self.variants.iter().find(|item| item.variant == wanted)
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn new(capacity: usize) -> MediaResult<Writer> {
        let mut out = Vec::new();
        out.try_reserve_exact(RESPONSE_HEAD_LEN + capacity)
            .map_err(|_| Status::Memory)?;
        out.extend_from_slice(&response_head(Status::Ok));
        Ok(Writer(out))
    }

    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u16(&mut self, value: u32) -> MediaResult<()> {
        let value = u16::try_from(value).map_err(|_| Status::Output)?;
        self.0.extend_from_slice(&value.to_be_bytes());
        Ok(())
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn sized(&mut self, bytes: &[u8]) -> MediaResult<()> {
        self.u32(u32::try_from(bytes.len()).map_err(|_| Status::Output)?);
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

pub fn encode_probe(info: &ProbeInfo) -> MediaResult<Vec<u8>> {
    let mut out = Writer::new(13)?;
    out.u8(info.format.code());
    out.u16(info.width)?;
    out.u16(info.height)?;
    out.u16(info.frames)?;
    out.u8(u8::from(info.alpha));
    out.u8(info.orientation);
    out.u32(info.container_len);
    Ok(out.0)
}

pub fn encode_strip(stripped: &Stripped) -> MediaResult<Vec<u8>> {
    let mut out = Writer::new(6 + stripped.bytes.len())?;
    out.u8(stripped.format.code());
    out.u8(stripped.orientation);
    out.sized(&stripped.bytes)?;
    Ok(out.0)
}

pub fn encode_ascii(art: &AsciiArt) -> MediaResult<Vec<u8>> {
    let mut out = Writer::new(8 + art.text.len())?;
    out.u16(u32::from(art.cols))?;
    out.u16(u32::from(art.rows))?;
    out.sized(art.text.as_bytes())?;
    Ok(out.0)
}

pub fn encode_transcode(result: &Transcoded) -> MediaResult<Vec<u8>> {
    let payload: usize = result
        .variants
        .iter()
        .map(|item| 9 + item.bytes.len())
        .sum();
    let mut out = Writer::new(48 + payload)?;
    out.u8(result.content_type.code());
    out.u16(result.width)?;
    out.u16(result.height)?;
    out.0.extend_from_slice(&result.pixel_digest);
    out.0.extend_from_slice(&result.phash.to_be_bytes());
    out.u16(u32::from(result.doc_score))?;
    out.u8(u8::try_from(result.variants.len()).map_err(|_| Status::Output)?);
    for item in &result.variants {
        out.u8(item.variant.wire_code());
        out.u16(item.width)?;
        out.u16(item.height)?;
        out.sized(&item.bytes)?;
    }
    Ok(out.0)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> MediaResult<&'a [u8]> {
        let end = self.at.checked_add(len).ok_or(Status::Options)?;
        let out = self.bytes.get(self.at..end).ok_or(Status::Options)?;
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> MediaResult<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> MediaResult<u32> {
        let b = self.take(2)?;
        Ok(u32::from(u16::from_be_bytes([b[0], b[1]])))
    }

    fn u32(&mut self) -> MediaResult<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn sized(&mut self, cap: usize) -> MediaResult<&'a [u8]> {
        let len = usize::try_from(self.u32()?).map_err(|_| Status::Options)?;
        if len == 0 || len > cap {
            return Err(Status::Options);
        }
        self.take(len)
    }

    fn end(&self) -> MediaResult<()> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(Status::Options)
        }
    }
}

pub fn status(bytes: &[u8]) -> MediaResult<Status> {
    if bytes.len() < RESPONSE_HEAD_LEN || bytes[..4] != RESPONSE_MAGIC || bytes[4] != VERSION {
        return Err(Status::Options);
    }
    let status = Status::from_code(bytes[5]).ok_or(Status::Options)?;
    if status != Status::Ok && bytes.len() != RESPONSE_HEAD_LEN {
        return Err(Status::Options);
    }
    Ok(status)
}

fn open(bytes: &[u8]) -> MediaResult<Reader<'_>> {
    match status(bytes)? {
        Status::Ok => Ok(Reader {
            bytes,
            at: RESPONSE_HEAD_LEN,
        }),
        refused => Err(refused),
    }
}

fn dimension(value: u32) -> MediaResult<u32> {
    if (1..=MEDIA_MAX_DIM).contains(&value) {
        Ok(value)
    } else {
        Err(Status::Options)
    }
}

pub fn parse_probe(bytes: &[u8]) -> MediaResult<ProbeInfo> {
    let mut reader = open(bytes)?;
    let format = Format::from_code(reader.u8()?).ok_or(Status::Options)?;
    let width = dimension(reader.u16()?)?;
    let height = dimension(reader.u16()?)?;
    let frames = reader.u16()?;
    let alpha = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(Status::Options),
    };
    let orientation = reader.u8()?;
    let container_len = reader.u32()?;
    reader.end()?;
    let valid = (1..=MEDIA_MAX_FRAMES).contains(&frames)
        && (1..=8).contains(&orientation)
        && (1..=MEDIA_MAX_INPUT).contains(&container_len)
        && (frames == 1 || matches!(format, Format::Gif | Format::Png));
    if !valid {
        return Err(Status::Options);
    }
    Ok(ProbeInfo {
        format,
        width,
        height,
        frames,
        alpha,
        orientation,
        container_len,
    })
}

pub fn parse_strip(bytes: &[u8]) -> MediaResult<Stripped> {
    let mut reader = open(bytes)?;
    let format = Format::from_code(reader.u8()?).ok_or(Status::Options)?;
    let orientation = reader.u8()?;
    let data = reader.sized(MEDIA_MAX_INPUT as usize)?;
    reader.end()?;
    if !(1..=8).contains(&orientation) {
        return Err(Status::Options);
    }
    let mut copy = Vec::new();
    copy.try_reserve_exact(data.len())
        .map_err(|_| Status::Memory)?;
    copy.extend_from_slice(data);
    Ok(Stripped {
        format,
        orientation,
        bytes: copy,
    })
}

pub fn parse_ascii(bytes: &[u8], cols: u16) -> MediaResult<AsciiArt> {
    let mut reader = open(bytes)?;
    let got_cols = u16::try_from(reader.u16()?).map_err(|_| Status::Options)?;
    let rows = u16::try_from(reader.u16()?).map_err(|_| Status::Options)?;
    if got_cols != cols
        || !(ASCII_MIN_COLS..=ASCII_MAX_COLS).contains(&cols)
        || !(1..=MEDIA_MAX_ASCII_ROWS).contains(&rows)
    {
        return Err(Status::Options);
    }
    let expected = usize::from(rows) * (usize::from(cols) + 1) - 1;
    let data = reader.sized(expected)?;
    reader.end()?;
    if data.len() != expected {
        return Err(Status::Options);
    }
    let lines_ok = data.split(|byte| *byte == b'\n').all(|line| {
        line.len() == usize::from(cols) && line.iter().all(|b| (0x20..0x7F).contains(b))
    });
    if !lines_ok {
        return Err(Status::Options);
    }
    let text = String::from_utf8(data.to_vec()).map_err(|_| Status::Options)?;
    Ok(AsciiArt {
        cols: got_cols,
        rows,
        text,
    })
}

pub fn parse_transcode(bytes: &[u8], role: Role) -> MediaResult<Transcoded> {
    let mut reader = open(bytes)?;
    let content_type = ContentType::from_code(reader.u8()?).ok_or(Status::Options)?;
    let width = dimension(reader.u16()?)?;
    let height = dimension(reader.u16()?)?;
    if u64::from(width) * u64::from(height) > u64::from(crate::limits::MEDIA_MAX_PIXELS) {
        return Err(Status::Options);
    }
    let pixel_digest: [u8; 32] = reader.take(32)?.try_into().map_err(|_| Status::Options)?;
    let phash = u64::from_be_bytes(reader.take(8)?.try_into().map_err(|_| Status::Options)?);
    let doc_score = u16::try_from(reader.u16()?).map_err(|_| Status::Options)?;
    let analysis_ok = if role.is_public() {
        pixel_digest != [0; 32] && doc_score <= DOC_SCORE_MAX
    } else {
        pixel_digest == [0; 32] && phash == 0 && doc_score == 0
    };
    if !analysis_ok {
        return Err(Status::Options);
    }
    let expected = plan(width, height);
    if usize::from(reader.u8()?) != expected.len() {
        return Err(Status::Options);
    }
    let mut variants = Vec::new();
    variants
        .try_reserve_exact(expected.len())
        .map_err(|_| Status::Memory)?;
    for (variant, w, h) in expected {
        if Variant::from_wire_code(reader.u8()?) != Some(variant)
            || reader.u16()? != w
            || reader.u16()? != h
        {
            return Err(Status::Options);
        }
        let data = reader.sized(variant.byte_cap())?;
        if !content_type.starts(data) {
            return Err(Status::Options);
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(data.len())
            .map_err(|_| Status::Memory)?;
        copy.extend_from_slice(data);
        variants.push(Encoded {
            variant,
            width: w,
            height: h,
            bytes: copy,
        });
    }
    reader.end()?;
    Ok(Transcoded {
        content_type,
        width,
        height,
        pixel_digest,
        phash,
        doc_score,
        variants,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_bytes(len: usize) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF];
        out.resize(len, 0x11);
        out
    }

    fn transcoded(role: Role) -> Transcoded {
        let public = role.is_public();
        Transcoded {
            content_type: ContentType::Jpeg,
            width: 3000,
            height: 2000,
            pixel_digest: if public { [7; 32] } else { [0; 32] },
            phash: if public { 0xDEAD_BEEF } else { 0 },
            doc_score: if public { 400 } else { 0 },
            variants: plan(3000, 2000)
                .into_iter()
                .map(|(variant, width, height)| Encoded {
                    variant,
                    width,
                    height,
                    bytes: jpeg_bytes(64),
                })
                .collect(),
        }
    }

    #[test]
    fn transcode_responses_round_trip_for_every_role() {
        for role in [Role::ProtectedPhoto, Role::PublicPhoto, Role::MessagePhoto] {
            let original = transcoded(role);
            let bytes = encode_transcode(&original).unwrap();
            assert_eq!(parse_transcode(&bytes, role).unwrap(), original);
        }
    }

    #[test]
    fn the_validator_refuses_every_deviation() {
        let good = encode_transcode(&transcoded(Role::PublicPhoto)).unwrap();
        assert!(parse_transcode(&good, Role::ProtectedPhoto).is_err());
        let mut protected = transcoded(Role::ProtectedPhoto);
        protected.doc_score = 1;
        let bytes = encode_transcode(&protected).unwrap();
        assert_eq!(
            parse_transcode(&bytes, Role::ProtectedPhoto).err(),
            Some(Status::Options)
        );
        for cut in [0, 5, 6, 7, 20, 60, good.len() - 1] {
            assert_eq!(
                parse_transcode(&good[..cut], Role::PublicPhoto).err(),
                Some(Status::Options),
                "{cut}"
            );
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(parse_transcode(&longer, Role::PublicPhoto).is_err());
        for at in [0, 4, 5, 6, 7, 8, 9, 10, 53, 54, 55, 59, 60] {
            let mut bent = good.clone();
            bent[at] ^= 0x40;
            assert!(parse_transcode(&bent, Role::PublicPhoto).is_err(), "{at}");
        }
        let mut wrong_type = transcoded(Role::PublicPhoto);
        wrong_type.content_type = ContentType::Webp;
        let bytes = encode_transcode(&wrong_type).unwrap();
        assert!(parse_transcode(&bytes, Role::PublicPhoto).is_err());
        let mut missing = transcoded(Role::PublicPhoto);
        missing.variants.pop();
        let bytes = encode_transcode(&missing).unwrap();
        assert!(parse_transcode(&bytes, Role::PublicPhoto).is_err());
        let mut oversized = transcoded(Role::PublicPhoto);
        oversized.variants[0].bytes = jpeg_bytes(Variant::Thumb.byte_cap() + 1);
        let bytes = encode_transcode(&oversized).unwrap();
        assert!(parse_transcode(&bytes, Role::PublicPhoto).is_err());
        let mut zero = transcoded(Role::PublicPhoto);
        zero.pixel_digest = [0; 32];
        let bytes = encode_transcode(&zero).unwrap();
        assert!(parse_transcode(&bytes, Role::PublicPhoto).is_err());
    }

    #[test]
    fn refusals_carry_only_their_status() {
        for status in Status::ALL.into_iter().skip(1) {
            let bytes = crate::frame::refusal(status);
            assert_eq!(
                parse_transcode(&bytes, Role::PublicPhoto).err(),
                Some(status)
            );
            assert_eq!(parse_probe(&bytes).err(), Some(status));
            let mut longer = bytes.clone();
            longer.push(0);
            assert_eq!(parse_probe(&longer).err(), Some(Status::Options));
        }
        assert_eq!(parse_probe(b"DXMR\x01\x09").err(), Some(Status::Options));
        assert_eq!(parse_probe(b"DXMR\x02\x00").err(), Some(Status::Options));
    }

    #[test]
    fn probe_strip_and_ascii_round_trip() {
        let info = ProbeInfo {
            format: Format::Gif,
            width: 640,
            height: 480,
            frames: 12,
            alpha: true,
            orientation: 1,
            container_len: 9000,
        };
        assert_eq!(parse_probe(&encode_probe(&info).unwrap()).unwrap(), info);
        let mut animated_jpeg = info;
        animated_jpeg.format = Format::Jpeg;
        assert!(parse_probe(&encode_probe(&animated_jpeg).unwrap()).is_err());
        let stripped = Stripped {
            format: Format::Png,
            orientation: 6,
            bytes: vec![1, 2, 3],
        };
        assert_eq!(
            parse_strip(&encode_strip(&stripped).unwrap()).unwrap(),
            stripped
        );
        let art = AsciiArt {
            cols: 40,
            rows: 2,
            text: format!("{}\n{}", "@".repeat(40), " ".repeat(40)),
        };
        assert_eq!(parse_ascii(&encode_ascii(&art).unwrap(), 40).unwrap(), art);
        assert!(parse_ascii(&encode_ascii(&art).unwrap(), 41).is_err());
        let ragged = AsciiArt {
            cols: 40,
            rows: 2,
            text: format!("{}\n{}", "@".repeat(41), " ".repeat(39)),
        };
        assert!(parse_ascii(&encode_ascii(&ragged).unwrap(), 40).is_err());
    }
}
