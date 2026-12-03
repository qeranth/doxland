use std::io::Write as _;

use crate::frame::{Op, Request, Role};
use crate::pixels::Image;
use crate::probe::{PNG_SIGNATURE, crc32};

#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(label: &str) -> Rng {
        let mut state = 0xCBF2_9CE4_8422_2325u64;
        for value in label.bytes() {
            state = (state ^ u64::from(value)).wrapping_mul(0x0100_0000_01B3);
        }
        Rng(state)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn byte(&mut self) -> u8 {
        self.draw().to_le_bytes()[0]
    }

    pub fn marker(&mut self) -> String {
        let mut text = String::from("DXMARK");
        for _ in 0..12 {
            let digit = self.byte() % 36;
            text.push(char::from(if digit < 10 {
                b'0' + digit
            } else {
                b'A' + digit - 10
            }));
        }
        text
    }
}

fn clamp8(value: i64) -> u8 {
    u8::try_from(value.clamp(0, 255)).unwrap_or(255)
}

fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

fn paint(
    width: u32,
    height: u32,
    channels: u8,
    mut colour: impl FnMut(u32, u32) -> [u8; 4],
) -> Image {
    let mut data = Vec::with_capacity(index(width) * index(height) * usize::from(channels));
    for y in 0..height {
        for x in 0..width {
            let px = colour(x, y);
            data.extend_from_slice(&px[..usize::from(channels)]);
        }
    }
    Image {
        width,
        height,
        channels,
        data,
    }
}

pub fn gradient(width: u32, height: u32) -> Image {
    paint(width, height, 3, |x, y| {
        let r = i64::from(x) * 255 / i64::from(width.max(2) - 1);
        let g = i64::from(y) * 255 / i64::from(height.max(2) - 1);
        let b = 255 - r.midpoint(g);
        [clamp8(r), clamp8(g), clamp8(b), 255]
    })
}

pub fn noise(width: u32, height: u32, label: &str) -> Image {
    let cell = 16u32;
    let lattice_w = width / cell + 2;
    let lattice_h = height / cell + 2;
    let mut rng = Rng::new(label);
    let lattice: Vec<[u8; 3]> = (0..lattice_w * lattice_h)
        .map(|_| [rng.byte(), rng.byte(), rng.byte()])
        .collect();
    paint(width, height, 3, |x, y| {
        let (cx, cy) = (x / cell, y / cell);
        let (fx, fy) = (i64::from(x % cell), i64::from(y % cell));
        let at = |gx: u32, gy: u32| lattice[index(gy * lattice_w + gx)];
        let mut out = [255u8; 4];
        for (channel, slot) in out.iter_mut().take(3).enumerate() {
            let corner = |gx: u32, gy: u32| i64::from(at(gx, gy)[channel]);
            let top = corner(cx, cy) * (16 - fx) + corner(cx + 1, cy) * fx;
            let bottom = corner(cx, cy + 1) * (16 - fx) + corner(cx + 1, cy + 1) * fx;
            *slot = clamp8((top * (16 - fy) + bottom * fy) / 256);
        }
        out
    })
}

pub fn bars(width: u32, height: u32) -> Image {
    const COLOURS: [[u8; 3]; 8] = [
        [255, 255, 255],
        [255, 255, 0],
        [0, 255, 255],
        [0, 255, 0],
        [255, 0, 255],
        [255, 0, 0],
        [0, 0, 255],
        [0, 0, 0],
    ];
    paint(width, height, 3, |x, _| {
        let [r, g, b] = COLOURS[index(x * 8 / width.max(1)) % 8];
        [r, g, b, 255]
    })
}

pub fn shapes(width: u32, height: u32, transparent: bool) -> Image {
    let channels = if transparent { 4 } else { 3 };
    let (w, h) = (i64::from(width), i64::from(height));
    paint(width, height, channels, |x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        let circle = (x - w / 3).pow(2) + (y - h / 2).pow(2) <= (h / 4).pow(2);
        let triangle = y > h / 5 && y < h * 4 / 5 && (x - w * 2 / 3).abs() * 2 < (y - h / 5);
        if circle {
            [220, 40, 40, 255]
        } else if triangle {
            [40, 90, 220, 200]
        } else if transparent {
            [0, 0, 0, 0]
        } else {
            [245, 240, 225, 255]
        }
    })
}

const GLYPHS: [(u8, [u8; 7]); 37] = [
    (
        b'<',
        [
            0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
        ],
    ),
    (
        b'0',
        [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
    ),
    (
        b'1',
        [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
    ),
    (
        b'2',
        [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
    ),
    (
        b'3',
        [
            0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
        ],
    ),
    (
        b'4',
        [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
    ),
    (
        b'5',
        [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
    ),
    (
        b'6',
        [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'7',
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
    ),
    (
        b'8',
        [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'9',
        [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
    ),
    (
        b'A',
        [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'B',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
    ),
    (
        b'C',
        [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
    ),
    (
        b'D',
        [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
    ),
    (
        b'E',
        [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        b'F',
        [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
    ),
    (
        b'G',
        [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
    ),
    (
        b'H',
        [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'I',
        [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
    ),
    (
        b'J',
        [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
    ),
    (
        b'K',
        [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
    ),
    (
        b'L',
        [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        b'M',
        [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'N',
        [
            0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001,
        ],
    ),
    (
        b'O',
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'P',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
    ),
    (
        b'Q',
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
    ),
    (
        b'R',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
    ),
    (
        b'S',
        [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
    ),
    (
        b'T',
        [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
    ),
    (
        b'U',
        [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'V',
        [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
    ),
    (
        b'W',
        [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010,
        ],
    ),
    (
        b'X',
        [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
    ),
    (
        b'Y',
        [
            0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100,
        ],
    ),
    (
        b'Z',
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
    ),
];

fn glyph(character: u8) -> [u8; 7] {
    GLYPHS
        .iter()
        .find(|(c, _)| *c == character)
        .map_or([0; 7], |(_, rows)| *rows)
}

pub fn draw_text(target: &mut Image, text: &str, left: u32, top: u32, scale: u32, colour: [u8; 3]) {
    let channels = usize::from(target.channels);
    for (at, character) in text.bytes().enumerate() {
        let rows = glyph(character);
        let origin = left + u32::try_from(at).unwrap_or(0) * 6 * scale;
        for (row, bits) in rows.iter().enumerate() {
            for column in 0..5u32 {
                if bits & (0b10000 >> column) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = origin + column * scale + dx;
                        let y = top + u32::try_from(row).unwrap_or(0) * scale + dy;
                        if x < target.width && y < target.height {
                            let at = (index(y) * index(target.width) + index(x)) * channels;
                            target.data[at..at + 3].copy_from_slice(&colour);
                        }
                    }
                }
            }
        }
    }
}

pub fn filled(width: u32, height: u32, colour: [u8; 3]) -> Image {
    paint(width, height, 3, |_, _| {
        [colour[0], colour[1], colour[2], 255]
    })
}

fn fill_rect(target: &mut Image, rect: (u32, u32, u32, u32), colour: [u8; 3]) {
    let (left, top, w, h) = rect;
    for y in top..top + h {
        for x in left..left + w {
            let at = (index(y) * index(target.width) + index(x)) * 3;
            target.data[at..at + 3].copy_from_slice(&colour);
        }
    }
}

pub const TD1_LINES: [&str; 3] = [
    "I<UTOD231458907<<<<<<<<<<<<<<<",
    "7408122F1204159UTO<<<<<<<<<<<6",
    "SPECIMEN<<SAMPLE<DOXLAND<<<<<<",
];

pub const TD3_LINES: [&str; 2] = [
    "P<UTODOXLAND<<SPECIMEN<SAMPLE<<<<<<<<<<<<<<<",
    "D231458907UTO7408122F1204159<<<<<<<<<<<<<<04",
];

pub fn card_specimen() -> Image {
    let mut out = filled(1600, 1000, [96, 104, 112]);
    fill_rect(&mut out, (372, 230, 856, 540), [236, 232, 220]);
    fill_rect(&mut out, (420, 290, 180, 220), [150, 160, 170]);
    draw_text(&mut out, "SPECIMEN", 640, 300, 4, [40, 40, 60]);
    for (at, line) in TD1_LINES.iter().enumerate() {
        let top = 560 + u32::try_from(at).unwrap_or(0) * 60;
        draw_text(&mut out, line, 400, top, 4, [16, 16, 16]);
    }
    out
}

pub fn passport_specimen() -> Image {
    let mut out = filled(1600, 1100, [70, 60, 90]);
    fill_rect(&mut out, (100, 110, 1400, 986), [240, 238, 230]);
    draw_text(&mut out, "UTOPIA", 500, 200, 6, [60, 60, 90]);
    for (at, line) in TD3_LINES.iter().enumerate() {
        let top = 880 + u32::try_from(at).unwrap_or(0) * 70;
        draw_text(&mut out, line, 140, top, 5, [12, 12, 12]);
    }
    out
}

pub fn mrz_slip() -> Image {
    let mut out = filled(1200, 500, [255, 255, 255]);
    for (at, line) in TD3_LINES.iter().enumerate() {
        let top = 160 + u32::try_from(at).unwrap_or(0) * 70;
        draw_text(&mut out, line, 20, top, 4, [0, 0, 0]);
    }
    out
}

pub fn label_image() -> Image {
    let mut out = filled(900, 600, [250, 250, 245]);
    draw_text(&mut out, "DOXLAND", 120, 120, 12, [30, 30, 30]);
    draw_text(&mut out, "PLAIN TEXT FIRST", 120, 300, 6, [80, 20, 20]);
    out
}

pub fn specimens() -> Vec<(&'static str, Image)> {
    vec![
        ("card", card_specimen()),
        ("passport", passport_specimen()),
        ("mrz", mrz_slip()),
    ]
}

pub fn non_documents() -> Vec<(&'static str, Image)> {
    vec![
        ("gradient", gradient(1200, 800)),
        ("noise", noise(1000, 750, "non-document noise")),
        ("bars", bars(1280, 720)),
        ("shapes", shapes(1100, 900, false)),
        ("label", label_image()),
    ]
}

#[derive(Debug, Clone)]
pub struct Planted {
    pub markers: Vec<String>,
}

impl Planted {
    pub fn new(label: &str) -> Planted {
        let mut rng = Rng::new(label);
        Planted {
            markers: (0..8).map(|_| rng.marker()).collect(),
        }
    }

    fn marker(&self, index: usize) -> &str {
        &self.markers[index % self.markers.len()]
    }

    pub fn exif(&self, orientation: u16) -> Vec<u8> {
        let description = format!("{}\0", self.marker(0));
        let maker = self.marker(1).as_bytes().to_vec();
        let method = format!("ASCII\0\0\0{}", self.marker(2));
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        let ifd0_len = 2 + 4 * 12 + 4;
        let exif_at = 8 + ifd0_len;
        let exif_len = 2 + 12 + 4;
        let gps_at = exif_at + exif_len;
        let gps_len = 2 + 3 * 12 + 4;
        let data_at = gps_at + gps_len;
        let description_at = data_at;
        let maker_at = description_at + description.len();
        let method_at = maker_at + maker.len();
        let latitude_at = method_at + method.len();
        let entry = |out: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: u32| {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&u32::try_from(count).unwrap_or(0).to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        };
        let at = |value: usize| u32::try_from(value).unwrap_or(0);
        out.extend_from_slice(&4u16.to_le_bytes());
        entry(&mut out, 0x010E, 2, description.len(), at(description_at));
        entry(&mut out, 0x0112, 3, 1, u32::from(orientation));
        entry(&mut out, 0x8769, 4, 1, at(exif_at));
        entry(&mut out, 0x8825, 4, 1, at(gps_at));
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        entry(&mut out, 0x927C, 7, maker.len(), at(maker_at));
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        entry(&mut out, 0x0001, 2, 2, u32::from_le_bytes(*b"N\0\0\0"));
        entry(&mut out, 0x0002, 5, 3, at(latitude_at));
        entry(&mut out, 0x001B, 7, method.len(), at(method_at));
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(description.as_bytes());
        out.extend_from_slice(&maker);
        out.extend_from_slice(method.as_bytes());
        for value in [41u32, 1, 0, 1, 1234, 100] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    pub fn xmp(&self) -> Vec<u8> {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description photoshop:City=\"{}\" exif:GPSLatitude=\"41,1N\"/></rdf:RDF></x:xmpmeta>",
            self.marker(3)
        )
        .into_bytes()
    }

    pub fn iptc(&self) -> Vec<u8> {
        let mut out = b"Photoshop 3.0\0".to_vec();
        out.extend_from_slice(b"8BIM\x04\x04\0\0");
        let record = {
            let mut r = vec![0x1C, 0x02, 0x50];
            let byline = self.marker(4).as_bytes();
            r.extend_from_slice(&u16::try_from(byline.len()).unwrap_or(0).to_be_bytes());
            r.extend_from_slice(byline);
            r
        };
        out.extend_from_slice(&u32::try_from(record.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&record);
        if record.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    pub fn icc(&self) -> Vec<u8> {
        let mut profile = vec![0u8; 128];
        profile[36..40].copy_from_slice(b"acsp");
        profile.extend_from_slice(&1u32.to_be_bytes());
        profile.extend_from_slice(b"desc");
        profile.extend_from_slice(&144u32.to_be_bytes());
        let text = self.marker(5).as_bytes().to_vec();
        profile.extend_from_slice(&u32::try_from(text.len()).unwrap_or(0).to_be_bytes());
        profile.extend_from_slice(&text);
        let size = u32::try_from(profile.len()).unwrap_or(0);
        profile[..4].copy_from_slice(&size.to_be_bytes());
        profile
    }

    pub fn comment(&self) -> Vec<u8> {
        self.marker(6).as_bytes().to_vec()
    }

    pub fn thumbnail(&self) -> Vec<u8> {
        let mut out = b"JFXX\0\x13".to_vec();
        out.extend_from_slice(&[2, 1]);
        let marker = self.marker(7).as_bytes();
        out.extend_from_slice(&marker[..6]);
        out
    }

    pub fn found_in(&self, bytes: &[u8]) -> Vec<String> {
        self.markers
            .iter()
            .filter(|marker| bytes.windows(marker.len()).any(|w| w == marker.as_bytes()))
            .cloned()
            .collect()
    }
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    encoder.write_all(data).unwrap_or_default();
    encoder.finish().unwrap_or_default()
}

pub fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngColour {
    Grey,
    GreyAlpha,
    Rgb,
    Rgba,
    Palette,
}

#[derive(Debug, Clone, Copy)]
pub struct PngOptions<'a> {
    pub colour: PngColour,
    pub sixteen: bool,
    pub interlaced: bool,
    pub planted: Option<&'a Planted>,
    pub orientation: u16,
}

impl Default for PngOptions<'_> {
    fn default() -> Self {
        PngOptions {
            colour: PngColour::Rgb,
            sixteen: false,
            interlaced: false,
            planted: None,
            orientation: 1,
        }
    }
}
fn pixel_rgba(source: &Image, x: u32, y: u32) -> [u8; 4] {
    let channels = usize::from(source.channels);
    let at = (y as usize * source.width as usize + x as usize) * channels;
    let px = &source.data[at..at + channels];
    match channels {
        1 => [px[0], px[0], px[0], 255],
        3 => [px[0], px[1], px[2], 255],
        _ => [px[0], px[1], px[2], px[3]],
    }
}

fn png_metadata(out: &mut Vec<u8>, planted: Option<&Planted>, orientation: u16) {
    if let Some(planted) = planted {
        png_chunk(out, b"eXIf", &planted.exif(orientation));
        let mut itxt = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
        itxt.extend_from_slice(&planted.xmp());
        png_chunk(out, b"iTXt", &itxt);
        let mut text = b"Comment\0".to_vec();
        text.extend_from_slice(&planted.comment());
        png_chunk(out, b"tEXt", &text);
        let mut icc = b"profile\0\0".to_vec();
        icc.extend_from_slice(&zlib(&planted.icc()));
        png_chunk(out, b"iCCP", &icc);
        let mut ztxt = b"Author\0\0".to_vec();
        ztxt.extend_from_slice(&zlib(planted.iptc().as_slice()));
        png_chunk(out, b"zTXt", &ztxt);
    } else if orientation != 1 {
        png_chunk(
            out,
            b"eXIf",
            &Planted::new("orientation only").exif(orientation),
        );
    }
}

pub fn png(source: &Image, options: PngOptions<'_>) -> Vec<u8> {
    let colour_type = match options.colour {
        PngColour::Grey => 0u8,
        PngColour::GreyAlpha => 4,
        PngColour::Rgb => 2,
        PngColour::Rgba => 6,
        PngColour::Palette => 3,
    };
    let sixteen = options.sixteen && options.colour != PngColour::Palette;
    let mut palette: Vec<[u8; 4]> = Vec::new();
    let mut sample = |x: u32, y: u32, out: &mut Vec<u8>| {
        let [r, g, b, a] = pixel_rgba(source, x, y);
        let grey = u8::try_from(
            (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) + 500) / 1000,
        )
        .unwrap_or(255);
        let values: Vec<u8> = match options.colour {
            PngColour::Grey => vec![grey],
            PngColour::GreyAlpha => vec![grey, a],
            PngColour::Rgb => vec![r, g, b],
            PngColour::Rgba => vec![r, g, b, a],
            PngColour::Palette => {
                let index = palette
                    .iter()
                    .position(|c| *c == [r, g, b, a])
                    .unwrap_or_else(|| {
                        palette.push([r, g, b, a]);
                        palette.len() - 1
                    });
                vec![u8::try_from(index).unwrap_or(255)]
            }
        };
        for value in values {
            if sixteen {
                out.extend_from_slice(&(u16::from(value) * 257).to_be_bytes());
            } else {
                out.push(value);
            }
        }
    };
    let passes: Vec<(u32, u32, u32, u32)> = if options.interlaced {
        vec![
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    } else {
        vec![(0, 0, 1, 1)]
    };
    let mut raw = Vec::new();
    for (x0, y0, dx, dy) in passes {
        if x0 >= source.width || y0 >= source.height {
            continue;
        }
        let mut y = y0;
        while y < source.height {
            raw.push(0);
            let mut x = x0;
            while x < source.width {
                sample(x, y, &mut raw);
                x += dx;
            }
            y += dy;
        }
    }
    let mut out = PNG_SIGNATURE.to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&source.width.to_be_bytes());
    header.extend_from_slice(&source.height.to_be_bytes());
    header.extend_from_slice(&[
        if sixteen { 16 } else { 8 },
        colour_type,
        0,
        0,
        u8::from(options.interlaced),
    ]);
    png_chunk(&mut out, b"IHDR", &header);
    png_metadata(&mut out, options.planted, options.orientation);
    if options.colour == PngColour::Palette {
        let plte: Vec<u8> = palette.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        png_chunk(&mut out, b"PLTE", &plte);
        if palette.iter().any(|c| c[3] < 255) {
            let trns: Vec<u8> = palette.iter().map(|c| c[3]).collect();
            png_chunk(&mut out, b"tRNS", &trns);
        }
    }
    let compressed = zlib(&raw);
    for piece in compressed.chunks(8192) {
        png_chunk(&mut out, b"IDAT", piece);
    }
    if options.planted.is_some() {
        png_chunk(&mut out, b"tIME", &[0x07, 0xEA, 11, 7, 12, 0, 0]);
    }
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&u16::try_from(body.len() + 2).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(body);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JpegColour {
    Rgb,
    Grey,
    Cmyk,
}

pub fn jpeg(
    source: &Image,
    quality: u8,
    progressive: bool,
    colour: JpegColour,
    planted: Option<&Planted>,
    orientation: u16,
) -> Vec<u8> {
    let rgb: Vec<u8> = (0..source.height)
        .flat_map(|y| (0..source.width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b, _] = pixel_rgba(source, x, y);
            [r, g, b]
        })
        .collect();
    let (data, kind): (Vec<u8>, jpeg_encoder::ColorType) = match colour {
        JpegColour::Rgb => (rgb, jpeg_encoder::ColorType::Rgb),
        JpegColour::Grey => (
            rgb.chunks_exact(3)
                .map(|p| {
                    u8::try_from((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3)
                        .unwrap_or(0)
                })
                .collect(),
            jpeg_encoder::ColorType::Luma,
        ),
        JpegColour::Cmyk => (
            rgb.chunks_exact(3)
                .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 0])
                .collect(),
            jpeg_encoder::ColorType::Cmyk,
        ),
    };
    let mut stream = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut stream, quality);
    encoder.set_progressive(progressive);
    let width = u16::try_from(source.width).unwrap_or(1);
    let height = u16::try_from(source.height).unwrap_or(1);
    encoder
        .encode(&data, width, height, kind)
        .unwrap_or_default();
    let mut extra = Vec::new();
    if let Some(planted) = planted {
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&planted.exif(orientation));
        extra.extend(segment(0xE1, &exif));
        let mut xmp = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        xmp.extend_from_slice(&planted.xmp());
        extra.extend(segment(0xE1, &xmp));
        let mut icc = b"ICC_PROFILE\0\x01\x01".to_vec();
        icc.extend_from_slice(&planted.icc());
        extra.extend(segment(0xE2, &icc));
        extra.extend(segment(0xED, &planted.iptc()));
        extra.extend(segment(0xFE, &planted.comment()));
        extra.extend(segment(0xE0, &planted.thumbnail()));
    } else if orientation != 1 {
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&Planted::new("orientation only").exif(orientation));
        extra.extend(segment(0xE1, &exif));
    }
    let insert_at = if stream.get(2..4) == Some(&[0xFF, 0xE0]) {
        4 + usize::from(u16::from_be_bytes([stream[4], stream[5]]))
    } else {
        2
    };
    let mut out = stream[..insert_at].to_vec();
    out.extend_from_slice(&extra);
    out.extend_from_slice(&stream[insert_at..]);
    out
}

pub fn webp_lossless(source: &Image) -> Vec<u8> {
    let colour = if source.channels == 4 {
        image_webp::ColorType::Rgba8
    } else {
        image_webp::ColorType::Rgb8
    };
    let data: Vec<u8> = if source.channels == 1 {
        source.data.iter().flat_map(|v| [*v, *v, *v]).collect()
    } else {
        source.data.clone()
    };
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(&data, source.width, source.height, colour)
        .unwrap_or_default();
    out
}

fn riff(fourcc: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = fourcc.to_vec();
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn vp8l_chunk(source: &Image) -> Vec<u8> {
    webp_lossless(source)[12..].to_vec()
}

fn le24(value: u32) -> [u8; 3] {
    let b = value.to_le_bytes();
    [b[0], b[1], b[2]]
}

fn wrap_webp(chunks: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&u32::try_from(chunks.len() + 4).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(chunks);
    out
}

pub fn webp_extended(source: &Image, planted: Option<&Planted>, orientation: u16) -> Vec<u8> {
    let mut flags = 0u8;
    if source.channels == 4 {
        flags |= 0x10;
    }
    if planted.is_some() {
        flags |= 0x20 | 0x08 | 0x04;
    } else if orientation != 1 {
        flags |= 0x08;
    }
    let mut header = vec![flags, 0, 0, 0];
    header.extend_from_slice(&le24(source.width - 1));
    header.extend_from_slice(&le24(source.height - 1));
    let mut chunks = riff(*b"VP8X", &header);
    if let Some(planted) = planted {
        chunks.extend(riff(*b"ICCP", &planted.icc()));
    }
    chunks.extend(vp8l_chunk(source));
    if let Some(planted) = planted {
        chunks.extend(riff(*b"EXIF", &planted.exif(orientation)));
        chunks.extend(riff(*b"XMP ", &planted.xmp()));
        chunks.extend(riff(*b"meta", &planted.comment()));
    } else if orientation != 1 {
        chunks.extend(riff(
            *b"EXIF",
            &Planted::new("orientation only").exif(orientation),
        ));
    }
    wrap_webp(&chunks)
}

pub fn webp_animated(frames: &[Image], durations_ms: &[u32]) -> Vec<u8> {
    let first = &frames[0];
    let alpha = frames.iter().any(|f| f.channels == 4);
    let mut header = vec![0x02 | if alpha { 0x10 } else { 0 }, 0, 0, 0];
    header.extend_from_slice(&le24(first.width - 1));
    header.extend_from_slice(&le24(first.height - 1));
    let mut chunks = riff(*b"VP8X", &header);
    chunks.extend(riff(*b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for (frame, duration) in frames.iter().zip(durations_ms) {
        let mut body = Vec::new();
        body.extend_from_slice(&le24(0));
        body.extend_from_slice(&le24(0));
        body.extend_from_slice(&le24(frame.width - 1));
        body.extend_from_slice(&le24(frame.height - 1));
        body.extend_from_slice(&le24(*duration));
        body.push(0x02);
        body.extend(vp8l_chunk(frame));
        chunks.extend(riff(*b"ANMF", &body));
    }
    wrap_webp(&chunks)
}

struct Palette {
    colours: Vec<[u8; 3]>,
    indices: Vec<u8>,
    transparent: Option<u8>,
}

fn palette(frame: &Image) -> Palette {
    let mut colours: Vec<[u8; 3]> = Vec::new();
    let mut exact = true;
    let mut transparent = None;
    let pixels: Vec<[u8; 4]> = (0..frame.height)
        .flat_map(|y| (0..frame.width).map(move |x| (x, y)))
        .map(|(x, y)| pixel_rgba(frame, x, y))
        .collect();
    for px in &pixels {
        if px[3] < 128 {
            transparent = Some(255);
            continue;
        }
        let colour = [px[0], px[1], px[2]];
        if !colours.contains(&colour) {
            if colours.len() == 255 {
                exact = false;
                break;
            }
            colours.push(colour);
        }
    }
    if !exact {
        colours = (0..216u32)
            .map(|n| {
                let level = |v: u32| u8::try_from(v * 51).unwrap_or(255);
                [level(n / 36), level(n / 6 % 6), level(n % 6)]
            })
            .collect();
    }
    let indices = pixels
        .iter()
        .map(|px| {
            if px[3] < 128 {
                return 255;
            }
            if exact {
                let colour = [px[0], px[1], px[2]];
                let found = colours.iter().position(|c| *c == colour).unwrap_or(0);
                return u8::try_from(found).unwrap_or(0);
            }
            let level = |v: u8| u32::from((u16::from(v) + 25) / 51);
            u8::try_from(level(px[0]) * 36 + level(px[1]) * 6 + level(px[2])).unwrap_or(0)
        })
        .collect();
    colours.resize(256, [0, 0, 0]);
    Palette {
        colours,
        indices,
        transparent,
    }
}

pub fn gif(frames: &[Image], delays_cs: &[u16], planted: Option<&Planted>) -> Vec<u8> {
    let first = &frames[0];
    let width = u16::try_from(first.width).unwrap_or(1);
    let height = u16::try_from(first.height).unwrap_or(1);
    let Ok(mut encoder) = gif::Encoder::new(Vec::new(), width, height, &[]) else {
        return Vec::new();
    };
    if frames.len() > 1 {
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .unwrap_or_default();
    }
    for (frame, delay) in frames.iter().zip(delays_cs) {
        let built = palette(frame);
        let flat: Vec<u8> = built.colours.iter().flatten().copied().collect();
        let mut out =
            gif::Frame::from_palette_pixels(width, height, built.indices, flat, built.transparent);
        out.delay = *delay;
        encoder.write_frame(&out).unwrap_or_default();
    }
    let mut bytes = encoder.into_inner().unwrap_or_default();
    if let Some(planted) = planted {
        let trailer = bytes.pop();
        let blocks = |data: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            for piece in data.chunks(255) {
                out.push(u8::try_from(piece.len()).unwrap_or(0));
                out.extend_from_slice(piece);
            }
            out.push(0);
            out
        };
        bytes.extend_from_slice(&[0x21, 0xFE]);
        bytes.extend(blocks(&planted.comment()));
        bytes.extend_from_slice(&[0x21, 0xFF, 11]);
        bytes.extend_from_slice(b"XMP DataXMP");
        bytes.extend(blocks(&planted.xmp()));
        bytes.extend(trailer);
    }
    bytes
}

fn mpf_index() -> Vec<u8> {
    let mut out = b"MPF\0II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0xB000u16.to_le_bytes());
    out.extend_from_slice(&7u16.to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(b"0100");
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

pub fn with_secondary_image(source: &Image, secondary: &Image) -> Vec<u8> {
    let primary = jpeg(source, 85, false, JpegColour::Rgb, None, 1);
    let mut out = primary[..2].to_vec();
    out.extend(segment(0xE2, &mpf_index()));
    out.extend_from_slice(&primary[2..]);
    out.extend(jpeg(secondary, 70, false, JpegColour::Grey, None, 1));
    out
}

fn png_header(width: u32, height: u32, colour: u8) -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, colour, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &header);
    out
}

pub fn over_dimension_limit() -> Vec<u8> {
    let mut out = png_header(16_385, 1, 2);
    png_chunk(&mut out, b"IDAT", &zlib(&[0; 4]));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

pub fn over_pixel_limit() -> Vec<u8> {
    let mut out = png_header(8_000, 7_000, 0);
    png_chunk(&mut out, b"IDAT", &zlib(&[0; 8_001]));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

pub fn too_many_frames() -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&[0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    for _ in 0..10_001 {
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0]);
    }
    out.push(0x3B);
    out
}

pub fn too_many_scans() -> Vec<u8> {
    let base = jpeg(&gradient(16, 16), 80, true, JpegColour::Rgb, None, 1);
    let sos = base.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap_or(2);
    let mut out = base[..sos].to_vec();
    let scan = [
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x12,
    ];
    for _ in 0..65 {
        out.extend_from_slice(&scan);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

pub fn oversized() -> Vec<u8> {
    let mut out = jpeg(&gradient(8, 8), 80, false, JpegColour::Rgb, None, 1);
    let comment = vec![b'x'; 65_000];
    let mut padding = Vec::new();
    while padding.len() + out.len() <= index(crate::limits::MEDIA_MAX_INPUT) + 70_000 {
        padding.extend(segment(0xFE, &comment));
    }
    let tail = out.split_off(2);
    out.extend(padding);
    out.extend(tail);
    out
}

pub fn truncated(valid: &[u8]) -> Vec<u8> {
    valid[..valid.len() * 2 / 3].to_vec()
}

pub fn malformed(valid: &[u8]) -> Vec<u8> {
    let mut out = valid.to_vec();
    let start = out.len() / 3;
    let end = start + 64.min(out.len() / 3);
    for (offset, value) in out[start..end].iter_mut().enumerate() {
        *value = u8::try_from(offset * 37 % 251).unwrap_or(0) ^ 0xA5;
    }
    out
}

pub fn magic_mismatch() -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    out.extend_from_slice(&jpeg(&gradient(8, 8), 80, false, JpegColour::Rgb, None, 1));
    out
}

pub fn with_trailing(valid: &[u8]) -> Vec<u8> {
    let mut out = valid.to_vec();
    out.extend_from_slice(b"PK\x03\x04trailing archive bytes");
    out
}

pub fn svg() -> Vec<u8> {
    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\"/></svg>".to_vec()
}

pub fn bmp() -> Vec<u8> {
    let mut out = b"BM".to_vec();
    out.extend_from_slice(&58u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&1i32.to_le_bytes());
    out.extend_from_slice(&1i32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&[0, 0, 255, 0]);
    out
}

pub fn heic() -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0x18];
    out.extend_from_slice(b"ftypheic\0\0\0\0mif1heic");
    out.extend_from_slice(&[0; 32]);
    out
}

pub fn avif() -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0x1C];
    out.extend_from_slice(b"ftypavif\0\0\0\0avifmif1miaf");
    out.extend_from_slice(&[0; 32]);
    out
}

pub fn request(op: Op, role: Option<Role>, input: &[u8]) -> Vec<u8> {
    let mut request = Request::new(op, role, input);
    if op == Op::Ascii {
        request.cols = 80;
    }
    request.encode().unwrap_or_default()
}

pub fn public_request(input: &[u8], orientation: u8) -> Vec<u8> {
    let mut request = Request::new(Op::Transcode, Some(Role::PublicPhoto), input);
    request.orientation = orientation;
    request.encode().unwrap_or_default()
}
