use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, is_zero, padme};
use crate::error::{Error, Result};
use crate::text::{TEXT_MAX_BYTES, is_valid_alt, is_valid_photo_text, is_valid_text};

pub const RECORD_HEADER_LEN: usize = 1 + 3 * ID_LEN + 8;
pub const FK_LEN: usize = 32;
pub const PLAINTEXT_MIN: usize = 256;
pub const PLAINTEXT_MAX: usize = 21_504;
pub const PHOTOS_MAX: usize = 4;
pub const ATT_ID_LEN: usize = 16;
pub const ORIGINAL_EDGE_MAX: u16 = 16_384;
pub const VARIANT_EDGE_MAX: u16 = 4_096;
pub const PHOTO_BODY_MIN: u32 = 4_096;
const VARIANT_EDGES: [u16; 4] = [320, 1_600, 4_096, 800];
const VARIANT_BODY_MAX: [u32; 4] = [262_144, 4_194_304, 12_582_912, 1_048_576];
const DISPLAY_BIT: u8 = 1 << 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordKind {
    Text,
    Photos,
}

impl RecordKind {
    pub const fn byte(self) -> u8 {
        match self {
            RecordKind::Text => 0x01,
            RecordKind::Photos => 0x02,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<RecordKind> {
        match byte {
            0x01 => Some(RecordKind::Text),
            0x02 => Some(RecordKind::Photos),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantEntry {
    pub variant: u8,
    pub width: u16,
    pub height: u16,
    pub body_len: u32,
    pub envelope_id: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoEntry {
    pub att_id: [u8; ATT_ID_LEN],
    pub content_type: u8,
    pub width: u16,
    pub height: u16,
    pub variants: Vec<VariantEntry>,
    pub alt: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PhotoSet {
    pub root: Zeroizing<[u8; KEY_LEN]>,
    pub entries: Vec<PhotoEntry>,
}

impl core::fmt::Debug for PhotoSet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PhotoSet")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    pub kind: RecordKind,
    pub message_id: Id,
    pub from_user: Id,
    pub to_user: Id,
    pub sent_at: u64,
    pub text: Zeroizing<String>,
    pub photos: Option<PhotoSet>,
}

impl core::fmt::Debug for Record {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Record")
            .field("kind", &self.kind)
            .field("photos", &self.photos)
            .finish_non_exhaustive()
    }
}

pub(crate) fn variant_ok(variant: u8, entry: &VariantEntry) -> bool {
    let index = usize::from(variant);
    let (Some(edge), Some(body)) = (VARIANT_EDGES.get(index), VARIANT_BODY_MAX.get(index)) else {
        return false;
    };
    entry.variant == variant
        && (1..=VARIANT_EDGE_MAX).contains(&entry.width)
        && (1..=VARIANT_EDGE_MAX).contains(&entry.height)
        && entry.width.max(entry.height) <= *edge
        && entry.body_len >= PHOTO_BODY_MIN
        && entry.body_len <= *body
        && usize::try_from(entry.body_len).is_ok_and(|len| padme(len) == len)
        && !is_zero(&entry.envelope_id)
}

fn variant_mask(entry: &PhotoEntry) -> u8 {
    entry.variants.iter().fold(0u8, |mask, variant| {
        mask | 1u8.checked_shl(u32::from(variant.variant)).unwrap_or(0)
    })
}

fn entry_ok(entry: &PhotoEntry) -> bool {
    let mask = variant_mask(entry);
    let ordered = entry
        .variants
        .windows(2)
        .all(|pair| pair[0].variant < pair[1].variant);
    !is_zero(&entry.att_id)
        && matches!(entry.content_type, 0x01 | 0x02)
        && (1..=ORIGINAL_EDGE_MAX).contains(&entry.width)
        && (1..=ORIGINAL_EDGE_MAX).contains(&entry.height)
        && ordered
        && mask & DISPLAY_BIT != 0
        && entry
            .variants
            .iter()
            .all(|variant| variant_ok(variant.variant, variant))
        && is_valid_alt(&entry.alt)
}

fn set_ok(set: &PhotoSet) -> bool {
    let mut ids: Vec<&[u8; ATT_ID_LEN]> = set.entries.iter().map(|entry| &entry.att_id).collect();
    ids.sort_unstable();
    ids.dedup();
    !is_zero(set.root.as_slice())
        && (1..=PHOTOS_MAX).contains(&set.entries.len())
        && ids.len() == set.entries.len()
        && set.entries.iter().all(entry_ok)
}

fn encode_set(set: &PhotoSet, out: &mut Vec<u8>) -> Result<()> {
    if !set_ok(set) {
        return Err(Error::Text);
    }
    out.extend_from_slice(set.root.as_slice());
    out.push(u8::try_from(set.entries.len()).map_err(|_| Error::Text)?);
    for entry in &set.entries {
        let mask = variant_mask(entry);
        out.extend_from_slice(&entry.att_id);
        out.push(entry.content_type);
        out.extend_from_slice(&entry.width.to_be_bytes());
        out.extend_from_slice(&entry.height.to_be_bytes());
        out.push(mask);
        for variant in &entry.variants {
            out.extend_from_slice(&variant.width.to_be_bytes());
            out.extend_from_slice(&variant.height.to_be_bytes());
            out.extend_from_slice(&variant.body_len.to_be_bytes());
            out.extend_from_slice(&variant.envelope_id);
        }
        let alt = u16::try_from(entry.alt.len()).map_err(|_| Error::Text)?;
        out.extend_from_slice(&alt.to_be_bytes());
        out.extend_from_slice(entry.alt.as_bytes());
    }
    Ok(())
}

fn parse_set(reader: &mut Reader<'_>) -> Result<PhotoSet> {
    let root = Zeroizing::new(reader.array::<KEY_LEN>()?);
    let count = usize::from(reader.u8()?);
    if !(1..=PHOTOS_MAX).contains(&count) {
        return Err(Error::Decrypt);
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let att_id = reader.array()?;
        let content_type = reader.u8()?;
        let width = reader.u16()?;
        let height = reader.u16()?;
        let mask = reader.u8()?;
        if mask & 0xF0 != 0 {
            return Err(Error::Decrypt);
        }
        let mut variants = Vec::with_capacity(4);
        for variant in 0..4u8 {
            if mask & (1 << variant) == 0 {
                continue;
            }
            variants.push(VariantEntry {
                variant,
                width: reader.u16()?,
                height: reader.u16()?,
                body_len: reader.u32()?,
                envelope_id: reader.array()?,
            });
        }
        let alt_len = usize::from(reader.u16()?);
        let alt = core::str::from_utf8(reader.take(alt_len)?)
            .map_err(|_| Error::Decrypt)?
            .to_owned();
        entries.push(PhotoEntry {
            att_id,
            content_type,
            width,
            height,
            variants,
            alt,
        });
    }
    let set = PhotoSet { root, entries };
    if set_ok(&set) {
        Ok(set)
    } else {
        Err(Error::Decrypt)
    }
}

pub fn parse_photo_set(bytes: &[u8]) -> Result<PhotoSet> {
    let mut reader = Reader::new(bytes, Error::Decrypt);
    let set = parse_set(&mut reader)?;
    reader.finish()?;
    Ok(set)
}

pub fn encode_photo_set(set: &PhotoSet) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::new());
    encode_set(set, &mut out)?;
    Ok(out)
}

pub(crate) fn body_ok(photos: Option<&PhotoSet>, text: &str) -> bool {
    match photos {
        None => is_valid_text(text),
        Some(_) => is_valid_photo_text(text),
    }
}

pub(crate) fn encode_body(
    text: &str,
    photos: Option<&PhotoSet>,
    out: &mut Zeroizing<Vec<u8>>,
) -> Result<()> {
    if !body_ok(photos, text) {
        return Err(Error::Text);
    }
    let text_len = u16::try_from(text.len()).map_err(|_| Error::Text)?;
    out.extend_from_slice(&text_len.to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    if let Some(set) = photos {
        encode_set(set, out)?;
    }
    if out.len() + FK_LEN + 4 > PLAINTEXT_MAX {
        return Err(Error::Text);
    }
    Ok(())
}

pub(crate) fn parse_body(
    reader: &mut Reader<'_>,
    with_photos: bool,
) -> Result<(Zeroizing<String>, Option<PhotoSet>)> {
    let text_len = usize::from(reader.u16()?);
    if text_len > TEXT_MAX_BYTES {
        return Err(Error::Decrypt);
    }
    let text = Zeroizing::new(
        core::str::from_utf8(reader.take(text_len)?)
            .map_err(|_| Error::Decrypt)?
            .to_owned(),
    );
    let photos = if with_photos {
        Some(parse_set(reader)?)
    } else {
        None
    };
    reader.finish()?;
    if body_ok(photos.as_ref(), &text) {
        Ok((text, photos))
    } else {
        Err(Error::Decrypt)
    }
}

impl Record {
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let shape_ok = match self.kind {
            RecordKind::Text => self.photos.is_none(),
            RecordKind::Photos => self.photos.is_some(),
        };
        if !shape_ok
            || is_zero(&self.message_id)
            || is_zero(&self.from_user)
            || is_zero(&self.to_user)
        {
            return Err(Error::Text);
        }
        let mut out = Zeroizing::new(Vec::with_capacity(RECORD_HEADER_LEN + 2 + self.text.len()));
        out.push(self.kind.byte());
        out.extend_from_slice(&self.message_id);
        out.extend_from_slice(&self.from_user);
        out.extend_from_slice(&self.to_user);
        out.extend_from_slice(&self.sent_at.to_be_bytes());
        encode_body(&self.text, self.photos.as_ref(), &mut out)?;
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<Record> {
        let mut reader = Reader::new(bytes, Error::Decrypt);
        let kind = RecordKind::from_byte(reader.u8()?).ok_or(Error::Header)?;
        let message_id: Id = reader.array()?;
        let from_user: Id = reader.array()?;
        let to_user: Id = reader.array()?;
        let sent_at = reader.u64()?;
        let (text, photos) = parse_body(&mut reader, kind == RecordKind::Photos)?;
        if is_zero(&message_id) || is_zero(&from_user) || is_zero(&to_user) {
            return Err(Error::Decrypt);
        }
        Ok(Record {
            kind,
            message_id,
            from_user,
            to_user,
            sent_at,
            text,
            photos,
        })
    }
}

pub fn plaintext_len(inner_len: usize) -> usize {
    padme((inner_len + 4).max(PLAINTEXT_MIN))
}

pub fn pad(fk: &[u8; FK_LEN], record: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if is_zero(fk) {
        return Err(Error::Random);
    }
    let inner_len = FK_LEN + record.len();
    let total = plaintext_len(inner_len);
    if total > PLAINTEXT_MAX {
        return Err(Error::Text);
    }
    let mut out = Zeroizing::new(Vec::with_capacity(total));
    out.extend_from_slice(
        &u32::try_from(inner_len)
            .map_err(|_| Error::Text)?
            .to_be_bytes(),
    );
    out.extend_from_slice(fk);
    out.extend_from_slice(record);
    out.resize(total, 0);
    Ok(out)
}

pub fn unpad(plaintext: &[u8]) -> Result<(Zeroizing<[u8; FK_LEN]>, &[u8])> {
    if plaintext.len() < PLAINTEXT_MIN || plaintext.len() > PLAINTEXT_MAX {
        return Err(Error::Decrypt);
    }
    let mut reader = Reader::new(plaintext, Error::Decrypt);
    let inner_len = usize::try_from(reader.u32()?).map_err(|_| Error::Decrypt)?;
    if inner_len <= FK_LEN || plaintext_len(inner_len) != plaintext.len() {
        return Err(Error::Decrypt);
    }
    let fk = Zeroizing::new(reader.array::<FK_LEN>()?);
    let record = reader.take(inner_len - FK_LEN)?;
    let consumed = reader.consumed();
    if !is_zero(&plaintext[consumed..]) || is_zero(fk.as_slice()) {
        return Err(Error::Decrypt);
    }
    Ok((fk, record))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn text_record(text: &str) -> Record {
        Record {
            kind: RecordKind::Text,
            message_id: [1; 16],
            from_user: [2; 16],
            to_user: [3; 16],
            sent_at: 1_700_000_000_000,
            text: Zeroizing::new(text.to_owned()),
            photos: None,
        }
    }

    pub(crate) fn photo_set(count: usize) -> PhotoSet {
        PhotoSet {
            root: Zeroizing::new([9; 32]),
            entries: (0..count)
                .map(|index| PhotoEntry {
                    att_id: [u8::try_from(index + 1).unwrap_or(1); 16],
                    content_type: 1,
                    width: 3_000,
                    height: 2_000,
                    variants: vec![
                        VariantEntry {
                            variant: 0,
                            width: 320,
                            height: 213,
                            body_len: 16_384,
                            envelope_id: [4; 32],
                        },
                        VariantEntry {
                            variant: 1,
                            width: 1_600,
                            height: 1_066,
                            body_len: 262_144,
                            envelope_id: [5; 32],
                        },
                    ],
                    alt: "a cat".to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn records_round_trip() {
        let record = text_record("hello there");
        let bytes = record.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(bytes.len(), RECORD_HEADER_LEN + 2 + 11);
        assert_eq!(Record::parse(&bytes), Ok(record));
        let photos = Record {
            kind: RecordKind::Photos,
            text: Zeroizing::new(String::new()),
            photos: Some(photo_set(4)),
            ..text_record("x")
        };
        let bytes = photos.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(Record::parse(&bytes), Ok(photos));
    }

    #[test]
    fn records_refuse_bad_fields() {
        let good = text_record("hello")
            .encode()
            .unwrap_or_else(|_| unreachable!());
        let mut kind = good.to_vec();
        kind[0] = 3;
        assert_eq!(Record::parse(&kind), Err(Error::Header));
        let mut trailing = good.to_vec();
        trailing.push(0);
        assert_eq!(Record::parse(&trailing), Err(Error::Decrypt));
        assert_eq!(Record::parse(&good[..good.len() - 1]), Err(Error::Decrypt));
        let mut zero_from = good.to_vec();
        zero_from[17..33].fill(0);
        assert_eq!(Record::parse(&zero_from), Err(Error::Decrypt));
        assert_eq!(text_record("").encode(), Err(Error::Text));
        assert_eq!(text_record(" padded").encode(), Err(Error::Text));
        let mut many = Record {
            kind: RecordKind::Photos,
            photos: Some(photo_set(5)),
            ..text_record("x")
        };
        assert_eq!(many.encode(), Err(Error::Text));
        many.photos = Some(photo_set(1));
        if let Some(set) = &mut many.photos {
            set.entries[0].variants.remove(1);
        }
        assert_eq!(many.encode(), Err(Error::Text));
        let mut duplicate = Record {
            kind: RecordKind::Photos,
            photos: Some(photo_set(2)),
            ..text_record("x")
        };
        if let Some(set) = &mut duplicate.photos {
            set.entries[1].att_id = set.entries[0].att_id;
        }
        assert_eq!(duplicate.encode(), Err(Error::Text));
        let mut oversized = Record {
            kind: RecordKind::Photos,
            photos: Some(photo_set(1)),
            ..text_record("x")
        };
        if let Some(set) = &mut oversized.photos {
            set.entries[0].variants[0].width = 321;
        }
        assert_eq!(oversized.encode(), Err(Error::Text));
        for variant in [4u8, 8, u8::MAX] {
            let mut unknown = Record {
                kind: RecordKind::Photos,
                photos: Some(photo_set(1)),
                ..text_record("x")
            };
            if let Some(set) = &mut unknown.photos {
                set.entries[0].variants[1].variant = variant;
                assert!(!variant_ok(variant, &set.entries[0].variants[1]));
                assert_eq!(encode_photo_set(set).err(), Some(Error::Text));
            }
            assert_eq!(unknown.encode(), Err(Error::Text));
        }
    }

    #[test]
    fn padding_hides_lengths_below_the_bucket() {
        let fk = [7u8; 32];
        for (record_len, expected) in [(1, 256), (220, 256), (221, 272), (20_000, 20_480)] {
            let record = vec![1u8; record_len];
            let padded = pad(&fk, &record).unwrap_or_else(|_| unreachable!());
            assert_eq!(padded.len(), expected, "{record_len}");
            let (opened_fk, opened) = unpad(&padded).unwrap_or_else(|_| unreachable!());
            assert_eq!(*opened_fk, fk);
            assert_eq!(opened, record.as_slice());
        }
        let padded = pad(&fk, &[1u8; 10]).unwrap_or_else(|_| unreachable!());
        let mut dirty = padded.to_vec();
        dirty[255] = 1;
        assert!(unpad(&dirty).is_err());
        let mut wrong_len = padded.to_vec();
        wrong_len[2] = 1;
        assert!(unpad(&wrong_len).is_err());
        assert!(unpad(&padded[..255]).is_err());
        assert_eq!(pad(&[0; 32], &[1]).err(), Some(Error::Random));
        assert_eq!(pad(&fk, &vec![1; PLAINTEXT_MAX]).err(), Some(Error::Text));
    }
}
