pub const MEDIA_MAX_INPUT: u32 = 20_971_520;
pub const MEDIA_MAX_DIM: u32 = 16_384;
pub const MEDIA_MAX_PIXELS: u32 = 50_000_000;
pub const MEDIA_MAX_FRAMES: u32 = 10_000;
pub const MEDIA_MAX_JPEG_SCANS: u32 = 64;
pub const MEDIA_MAX_ASCII_ROWS: u16 = 400;
pub const ASCII_MIN_COLS: u16 = 40;
pub const ASCII_MAX_COLS: u16 = 160;
pub const DECODE_BUDGET_BYTES: usize = 268_435_456;

pub const GRAPHIC_MAX_COLOURS: usize = 4_096;
pub const JPEG_QUALITY_FLOOR: u8 = 50;
pub const JPEG_QUALITY_STEP: u8 = 8;
pub const VARIANT_LENGTH_PREFIX: usize = 4;
pub const DOC_SCORE_MAX: u16 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Variant {
    Thumb,
    Display,
    Full,
    Medium,
}

impl Variant {
    pub const ALL: [Variant; 4] = [
        Variant::Thumb,
        Variant::Display,
        Variant::Full,
        Variant::Medium,
    ];

    pub const fn wire_code(self) -> u8 {
        match self {
            Variant::Thumb => 0,
            Variant::Display => 1,
            Variant::Full => 2,
            Variant::Medium => 3,
        }
    }

    pub const fn from_wire_code(code: u8) -> Option<Variant> {
        Some(match code {
            0 => Variant::Thumb,
            1 => Variant::Display,
            2 => Variant::Full,
            3 => Variant::Medium,
            _ => return None,
        })
    }

    pub const fn db_code(self) -> i16 {
        match self {
            Variant::Thumb => 1,
            Variant::Medium => 2,
            Variant::Display => 3,
            Variant::Full => 4,
        }
    }

    pub const fn from_db_code(code: i16) -> Option<Variant> {
        Some(match code {
            1 => Variant::Thumb,
            2 => Variant::Medium,
            3 => Variant::Display,
            4 => Variant::Full,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Variant::Thumb => "thumb",
            Variant::Display => "display",
            Variant::Full => "full",
            Variant::Medium => "medium",
        }
    }

    pub fn parse(name: &str) -> Option<Variant> {
        Variant::ALL
            .into_iter()
            .find(|variant| variant.name() == name)
    }

    pub const fn edge(self) -> u32 {
        match self {
            Variant::Thumb => 320,
            Variant::Medium => 800,
            Variant::Display => 1_600,
            Variant::Full => 4_096,
        }
    }

    pub const fn padded_max(self) -> usize {
        match self {
            Variant::Thumb => 262_144,
            Variant::Medium => 1_048_576,
            Variant::Display => 4_194_304,
            Variant::Full => 12_582_912,
        }
    }

    pub const fn byte_cap(self) -> usize {
        self.padded_max() - VARIANT_LENGTH_PREFIX
    }

    pub const fn quality(self) -> u8 {
        match self {
            Variant::Thumb => 76,
            Variant::Medium => 80,
            Variant::Display => 82,
            Variant::Full => 86,
        }
    }

    pub const fn progressive(self) -> bool {
        !matches!(self, Variant::Thumb)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentType {
    Jpeg,
    Webp,
}

impl ContentType {
    pub const fn code(self) -> u8 {
        match self {
            ContentType::Jpeg => 1,
            ContentType::Webp => 2,
        }
    }

    pub const fn from_code(code: u8) -> Option<ContentType> {
        match code {
            1 => Some(ContentType::Jpeg),
            2 => Some(ContentType::Webp),
            _ => None,
        }
    }

    pub const fn mime(self) -> &'static str {
        match self {
            ContentType::Jpeg => "image/jpeg",
            ContentType::Webp => "image/webp",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            ContentType::Jpeg => "jpg",
            ContentType::Webp => "webp",
        }
    }

    pub fn starts(self, bytes: &[u8]) -> bool {
        match self {
            ContentType::Jpeg => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
            ContentType::Webp => {
                bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    Gif,
}

impl Format {
    pub const fn code(self) -> u8 {
        match self {
            Format::Jpeg => 1,
            Format::Png => 2,
            Format::Webp => 3,
            Format::Gif => 4,
        }
    }

    pub const fn from_code(code: u8) -> Option<Format> {
        Some(match code {
            1 => Format::Jpeg,
            2 => Format::Png,
            3 => Format::Webp,
            4 => Format::Gif,
            _ => return None,
        })
    }
}

pub fn target_size(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= edge || longest == 0 {
        return (width, height);
    }
    let scale = |side: u32| -> u32 {
        let value =
            (u64::from(side) * u64::from(edge) * 2 + u64::from(longest)) / (2 * u64::from(longest));
        u32::try_from(value).unwrap_or(u32::MAX).max(1)
    };
    if width >= height {
        (edge, scale(height))
    } else {
        (scale(width), edge)
    }
}

pub fn plan(width: u32, height: u32) -> Vec<(Variant, u32, u32)> {
    let longest = width.max(height);
    let mut out: Vec<(Variant, u32, u32)> = Variant::ALL
        .into_iter()
        .filter(|variant| match variant {
            Variant::Display => true,
            Variant::Full => longest > Variant::Display.edge(),
            other => longest > other.edge(),
        })
        .map(|variant| {
            let (w, h) = target_size(width, height, variant.edge());
            (variant, w, h)
        })
        .collect();
    out.sort_by_key(|&(variant, _, _)| variant.wire_code());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_codes_round_trip_in_both_numberings() {
        for variant in Variant::ALL {
            assert_eq!(Variant::from_wire_code(variant.wire_code()), Some(variant));
            assert_eq!(Variant::from_db_code(variant.db_code()), Some(variant));
            assert_eq!(Variant::parse(variant.name()), Some(variant));
        }
        assert_eq!(Variant::from_wire_code(4), None);
        assert_eq!(Variant::from_db_code(0), None);
        assert_eq!(Variant::from_db_code(5), None);
        assert_eq!(Variant::parse("huge"), None);
        assert_eq!(Variant::Display.db_code(), 3);
        assert_eq!(Variant::Display.wire_code(), 1);
    }

    #[test]
    fn byte_caps_leave_room_for_the_length_prefix() {
        assert_eq!(Variant::Thumb.byte_cap(), 262_140);
        assert_eq!(Variant::Medium.byte_cap(), 1_048_572);
        assert_eq!(Variant::Display.byte_cap(), 4_194_300);
        assert_eq!(Variant::Full.byte_cap(), 12_582_908);
    }

    #[test]
    fn target_sizes_round_half_up_and_never_reach_zero() {
        assert_eq!(target_size(4000, 3000, 1600), (1600, 1200));
        assert_eq!(target_size(3000, 4000, 320), (240, 320));
        assert_eq!(target_size(1000, 333, 320), (320, 107));
        assert_eq!(target_size(16_384, 1, 320), (320, 1));
        assert_eq!(target_size(500, 400, 1600), (500, 400));
        assert_eq!(target_size(5, 2, 4), (4, 2));
        assert_eq!(target_size(1000, 999, 2), (2, 2));
    }

    #[test]
    fn variants_exist_only_below_the_source_and_display_always() {
        let names = |w, h| -> Vec<(&str, u32, u32)> {
            plan(w, h)
                .into_iter()
                .map(|(v, w, h)| (v.name(), w, h))
                .collect()
        };
        assert_eq!(names(1, 1), vec![("display", 1, 1)]);
        assert_eq!(names(200, 100), vec![("display", 200, 100)]);
        assert_eq!(
            names(500, 400),
            vec![("thumb", 320, 256), ("display", 500, 400)]
        );
        assert_eq!(
            names(1600, 900),
            vec![
                ("thumb", 320, 180),
                ("display", 1600, 900),
                ("medium", 800, 450)
            ]
        );
        assert_eq!(
            names(3000, 2000),
            vec![
                ("thumb", 320, 213),
                ("display", 1600, 1067),
                ("full", 3000, 2000),
                ("medium", 800, 533)
            ]
        );
        assert_eq!(names(16_384, 100)[2], ("full", 4096, 25));
    }

    #[test]
    fn content_types_and_formats_have_fixed_codes() {
        assert_eq!(ContentType::from_code(1), Some(ContentType::Jpeg));
        assert_eq!(ContentType::from_code(2), Some(ContentType::Webp));
        assert_eq!(ContentType::from_code(3), None);
        assert_eq!(ContentType::Jpeg.mime(), "image/jpeg");
        assert_eq!(ContentType::Webp.mime(), "image/webp");
        assert!(ContentType::Jpeg.starts(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(!ContentType::Webp.starts(b"RIFF\0\0\0\0WAVE"));
        for code in 1..=4 {
            assert_eq!(Format::from_code(code).map(Format::code), Some(code));
        }
        assert_eq!(Format::from_code(5), None);
    }
}
