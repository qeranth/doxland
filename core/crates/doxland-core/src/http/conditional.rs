use std::io::Write as _;

use flate2::Compression;
use flate2::write::GzEncoder;
use http::{HeaderMap, HeaderName, header};
use time::{Month, OffsetDateTime, UtcOffset, Weekday};
use tokio::sync::Semaphore;

use crate::crypto::{b64url, sha256};

pub const ETAG_VERSION: &str = "doxland-etag-v1";
pub const IF_NONE_MATCH_MAX_BYTES: usize = 1024;
pub const IF_NONE_MATCH_MAX_TAGS: usize = 16;
pub const RANGE_MAX_BYTES: usize = 128;
pub const RANGE_MAX_DIGITS: usize = 15;
pub const ACCEPT_ENCODING_MAX_BYTES: usize = 1024;
pub const ACCEPT_ENCODING_MAX_ITEMS: usize = 32;
pub const GZIP_MIN_BYTES: usize = 1024;
pub const GZIP_LEVEL: u32 = 6;
pub const ZSTD_WINDOW_MAX: u64 = 8 * 1024 * 1024;
pub const INLINE_GZIP_MAX: usize = 64 * 1024;
pub const GZIP_WORKERS: usize = 4;
static GZIP_PERMITS: Semaphore = Semaphore::const_new(GZIP_WORKERS);
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    Zstd,
}

impl Coding {
    pub fn as_str(self) -> &'static str {
        match self {
            Coding::Identity => "identity",
            Coding::Gzip => "gzip",
            Coding::Zstd => "zstd",
        }
    }
}

pub fn tag_value(input: &[&[u8]]) -> String {
    let joined: Vec<u8> = input.concat();
    let digest = sha256(&joined);
    b64url(&digest[..16])
}

pub fn quoted(tag: &str) -> String {
    format!("\"{tag}\"")
}

pub fn raw_tag(paste_id: &str, blob_hex: &str, coding: Coding) -> String {
    tag_value(&[
        ETAG_VERSION.as_bytes(),
        b"|raw|",
        paste_id.as_bytes(),
        b"|",
        blob_hex.as_bytes(),
        b"|",
        coding.as_str().as_bytes(),
    ])
}

pub fn raw_revision_tag(paste_id: &str, revision: i32, blob_hex: &str, coding: Coding) -> String {
    tag_value(&[
        ETAG_VERSION.as_bytes(),
        b"|rawrev|",
        paste_id.as_bytes(),
        b"|",
        revision.to_string().as_bytes(),
        b"|",
        blob_hex.as_bytes(),
        b"|",
        coding.as_str().as_bytes(),
    ])
}

pub fn download_tag(paste_id: &str, blob_hex: &str) -> String {
    tag_value(&[
        ETAG_VERSION.as_bytes(),
        b"|download|",
        paste_id.as_bytes(),
        b"|",
        blob_hex.as_bytes(),
    ])
}

pub fn api_tag(body: &[u8]) -> String {
    tag_value(&[ETAG_VERSION.as_bytes(), b"|api|", body])
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn http_date(at: OffsetDateTime) -> String {
    let t = at.to_offset(UtcOffset::UTC);
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        WEEKDAYS[usize::from(t.weekday().number_days_from_monday())],
        t.day(),
        MONTHS[usize::from(u8::from(t.month()) - 1)],
        t.year(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

fn digits<T: std::str::FromStr>(text: &str, len: usize) -> Option<T> {
    (text.len() == len && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<T>().ok())
        .flatten()
}

pub fn parse_http_date(value: &str) -> Option<OffsetDateTime> {
    if value.len() != 29 {
        return None;
    }
    let (weekday, rest) = value.split_once(", ")?;
    let mut parts = rest.split(' ');
    let (Some(day), Some(month), Some(year), Some(clock), Some("GMT"), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let weekday_index = WEEKDAYS.iter().position(|name| *name == weekday)?;
    let month_index = MONTHS.iter().position(|name| *name == month)?;
    let month = Month::try_from(u8::try_from(month_index + 1).ok()?).ok()?;
    let day: u8 = digits(day, 2)?;
    let year: i32 = digits(year, 4)?;
    let mut clock = clock.split(':');
    let (Some(hour), Some(minute), Some(second), None) =
        (clock.next(), clock.next(), clock.next(), clock.next())
    else {
        return None;
    };
    let date = time::Date::from_calendar_date(year, month, day).ok()?;
    let time =
        time::Time::from_hms(digits(hour, 2)?, digits(minute, 2)?, digits(second, 2)?).ok()?;
    let weekday_expected: Weekday = date.weekday();
    if usize::from(weekday_expected.number_days_from_monday()) != weekday_index {
        return None;
    }
    Some(date.with_time(time).assume_utc())
}

fn joined(headers: &HeaderMap, name: &HeaderName, cap: usize) -> Option<String> {
    let mut out = String::new();
    for value in &headers.get_all(name) {
        let text = value.to_str().ok()?;
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(text);
        if out.len() > cap {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Matcher {
    Any,
    Tags(Vec<String>),
}

fn etagc(byte: u8) -> bool {
    byte == 0x21 || (0x23..=0x7e).contains(&byte) || byte >= 0x80
}

pub fn parse_if_none_match(headers: &HeaderMap) -> Option<Matcher> {
    let text = joined(headers, &header::IF_NONE_MATCH, IF_NONE_MATCH_MAX_BYTES)?;
    if text.trim() == "*" {
        return Some(Matcher::Any);
    }
    let mut tags = Vec::new();
    for item in text.split(',') {
        let item = item.trim_matches([' ', '\t']);
        if item.is_empty() {
            continue;
        }
        let opaque = item.strip_prefix("W/").unwrap_or(item);
        let inner = opaque.strip_prefix('"')?.strip_suffix('"')?;
        if !inner.bytes().all(etagc) {
            return None;
        }
        tags.push(inner.to_owned());
        if tags.len() > IF_NONE_MATCH_MAX_TAGS {
            return None;
        }
    }
    (!tags.is_empty()).then_some(Matcher::Tags(tags))
}

pub fn none_match(matcher: Option<&Matcher>, current: &str) -> bool {
    match matcher {
        None => false,
        Some(Matcher::Any) => true,
        Some(Matcher::Tags(tags)) => tags.iter().any(|tag| tag == current),
    }
}

pub fn not_modified_since(headers: &HeaderMap, modified: OffsetDateTime, edited: bool) -> bool {
    let mut values = headers.get_all(header::IF_MODIFIED_SINCE).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return false;
    };
    let Some(since) = value.to_str().ok().and_then(parse_http_date) else {
        return false;
    };
    modified.replace_nanosecond(0).is_ok_and(|modified| {
        if edited {
            modified < since
        } else {
            modified <= since
        }
    })
}

pub fn if_range_allows(headers: &HeaderMap, identity_tag: &str) -> bool {
    let mut values = headers.get_all(header::IF_RANGE).iter();
    match (values.next(), values.next()) {
        (None, _) => true,
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|text| text.strip_prefix('"'))
            .and_then(|text| text.strip_suffix('"'))
            .is_some_and(|inner| inner == identity_tag),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSpec {
    From(u64, Option<u64>),
    Suffix(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeOutcome {
    Satisfiable { start: u64, end: u64 },
    Unsatisfiable,
}

fn range_number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.len() <= RANGE_MAX_DIGITS && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<u64>().ok())
        .flatten()
}

pub fn parse_range(headers: &HeaderMap) -> Option<RangeSpec> {
    let mut values = headers.get_all(header::RANGE).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return None;
    };
    let text = value.to_str().ok()?;
    if text.len() > RANGE_MAX_BYTES {
        return None;
    }
    let (unit, set) = text.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") || set.contains(',') {
        return None;
    }
    let (first, last) = set.trim_matches([' ', '\t']).split_once('-')?;
    match (first.is_empty(), last.is_empty()) {
        (true, false) => range_number(last).map(RangeSpec::Suffix),
        (false, true) => range_number(first).map(|start| RangeSpec::From(start, None)),
        (false, false) => {
            let (start, end) = (range_number(first)?, range_number(last)?);
            (end >= start).then_some(RangeSpec::From(start, Some(end)))
        }
        (true, true) => None,
    }
}

pub fn resolve_range(spec: RangeSpec, size: u64) -> RangeOutcome {
    match spec {
        _ if size == 0 => RangeOutcome::Unsatisfiable,
        RangeSpec::From(start, _) if start >= size => RangeOutcome::Unsatisfiable,
        RangeSpec::From(start, end) => RangeOutcome::Satisfiable {
            start,
            end: end.map_or(size - 1, |end| end.min(size - 1)),
        },
        RangeSpec::Suffix(0) => RangeOutcome::Unsatisfiable,
        RangeSpec::Suffix(length) => RangeOutcome::Satisfiable {
            start: size.saturating_sub(length),
            end: size - 1,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Accepted {
    pub gzip: bool,
    pub zstd: bool,
}

fn qvalue(text: &str) -> Option<u16> {
    let text = text.trim();
    let value = text
        .strip_prefix("q=")
        .or_else(|| text.strip_prefix("Q="))?;
    match value.split_once('.') {
        None => match value {
            "0" => Some(0),
            "1" => Some(1000),
            _ => None,
        },
        Some((whole, fraction)) => {
            if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let padded = format!("{fraction:0<3}");
            match whole {
                "0" => padded.parse::<u16>().ok(),
                "1" if padded.bytes().all(|b| b == b'0') => Some(1000),
                _ => None,
            }
        }
    }
}

pub fn accepted(headers: &HeaderMap) -> Accepted {
    let Some(text) = joined(headers, &header::ACCEPT_ENCODING, ACCEPT_ENCODING_MAX_BYTES) else {
        return Accepted::default();
    };
    let mut gzip = None;
    let mut zstd = None;
    let mut wildcard = None;
    for (index, item) in text.split(',').enumerate() {
        if index >= ACCEPT_ENCODING_MAX_ITEMS {
            return Accepted::default();
        }
        let mut params = item.split(';');
        let coding = params.next().unwrap_or_default().trim();
        if coding.is_empty() {
            continue;
        }
        let mut weight = 1000;
        for param in params {
            match qvalue(param) {
                Some(q) => weight = q,
                None => return Accepted::default(),
            }
        }
        let slot = if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
            &mut gzip
        } else if coding.eq_ignore_ascii_case("zstd") {
            &mut zstd
        } else if coding == "*" {
            &mut wildcard
        } else {
            continue;
        };
        *slot = Some(slot.map_or(weight, |current: u16| current.max(weight)));
    }
    Accepted {
        gzip: gzip.or(wildcard).is_some_and(|q| q > 0),
        zstd: zstd.or(wildcard).is_some_and(|q| q > 0),
    }
}

pub fn gzip(body: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(
        Vec::with_capacity(body.len() / 3 + 64),
        Compression::new(GZIP_LEVEL),
    );
    encoder.write_all(body).ok()?;
    encoder.finish().ok()
}

fn compression_result(result: &'static str) {
    metrics::counter!("doxland_core_compression_total", "coding" => "gzip", "result" => result)
        .increment(1);
}

pub async fn gzip_bounded(body: bytes::Bytes) -> Option<Vec<u8>> {
    let packed = if body.len() <= INLINE_GZIP_MAX {
        gzip(&body)
    } else {
        let Ok(permit) = GZIP_PERMITS.try_acquire() else {
            compression_result("busy");
            return None;
        };
        let packed = tokio::task::spawn_blocking(move || gzip(&body))
            .await
            .ok()
            .flatten();
        drop(permit);
        packed
    };
    compression_result(if packed.is_some() { "ok" } else { "failed" });
    packed
}

pub fn zstd_window(frame: &[u8]) -> Option<u64> {
    let (magic, rest) = frame.split_first_chunk::<4>()?;
    if *magic != ZSTD_MAGIC {
        return None;
    }
    let (&descriptor, rest) = rest.split_first()?;
    let single_segment = descriptor & 0x20 != 0;
    let content_size_flag = descriptor >> 6;
    let dictionary_flag = descriptor & 0x03;
    if descriptor & 0x08 != 0 {
        return None;
    }
    if !single_segment {
        let &window = rest.first()?;
        let exponent = u32::from(window >> 3);
        let mantissa = u64::from(window & 0x07);
        let base = 1u64.checked_shl(10 + exponent)?;
        return base.checked_add(base / 8 * mantissa);
    }
    let dictionary_len = match dictionary_flag {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 4,
    };
    let size_field = rest.get(dictionary_len..)?;
    let size = match content_size_flag {
        0 => u64::from(*size_field.first()?),
        1 => u64::from(u16::from_le_bytes(*size_field.first_chunk::<2>()?)) + 256,
        2 => u64::from(u32::from_le_bytes(*size_field.first_chunk::<4>()?)),
        _ => u64::from_le_bytes(*size_field.first_chunk::<8>()?),
    };
    Some(size)
}

pub fn zstd_passthrough_safe(frame: &[u8]) -> bool {
    zstd_window(frame).is_some_and(|window| window <= ZSTD_WINDOW_MAX)
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;
    use time::macros::datetime;

    use super::*;

    fn headers(name: HeaderName, value: &str) -> HeaderMap {
        let mut map = HeaderMap::new();
        map.insert(name, HeaderValue::from_str(value).unwrap());
        map
    }

    #[test]
    fn tags_bind_paste_blob_and_coding() {
        let blob = "ab".repeat(32);
        let identity = raw_tag("Ab3dE5gH9jK1", &blob, Coding::Identity);
        assert_eq!(identity.len(), 22);
        assert_ne!(identity, raw_tag("Ab3dE5gH9jK2", &blob, Coding::Identity));
        assert_ne!(identity, raw_tag("Ab3dE5gH9jK1", &blob, Coding::Zstd));
        assert_ne!(identity, download_tag("Ab3dE5gH9jK1", &blob));
        assert_eq!(api_tag(b"{}"), api_tag(b"{}"));
        assert_ne!(api_tag(b"{}"), api_tag(b"{ }"));
        let expected = b64url(
            &sha256(format!("doxland-etag-v1|raw|Ab3dE5gH9jK1|{blob}|identity").as_bytes())[..16],
        );
        assert_eq!(identity, expected);
        let revision = raw_revision_tag("Ab3dE5gH9jK1", 2, &blob, Coding::Identity);
        assert_ne!(revision, identity);
        assert_ne!(
            revision,
            raw_revision_tag("Ab3dE5gH9jK1", 3, &blob, Coding::Identity)
        );
        assert_eq!(
            revision,
            b64url(
                &sha256(
                    format!("doxland-etag-v1|rawrev|Ab3dE5gH9jK1|2|{blob}|identity").as_bytes()
                )[..16]
            )
        );
    }

    #[test]
    fn http_dates_round_trip_in_imf_fixdate_only() {
        let at = datetime!(1994-11-06 08:49:37 UTC);
        assert_eq!(http_date(at), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(at));
        assert_eq!(
            http_date(datetime!(2026-10-31 23:59:59.999 +02:00)),
            "Sat, 31 Oct 2026 21:59:59 GMT"
        );
        for bad in [
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun Nov  6 08:49:37 1994",
            "Mon, 06 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Sun, 6 Nov 1994 08:49:37 GMT",
            "Sun, 31 Feb 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 24:49:37 GMT",
            "",
        ] {
            assert_eq!(parse_http_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn if_none_match_uses_weak_comparison_within_limits() {
        let parsed =
            parse_if_none_match(&headers(header::IF_NONE_MATCH, "W/\"abc\", \"def\"")).unwrap();
        assert!(none_match(Some(&parsed), "abc"));
        assert!(none_match(Some(&parsed), "def"));
        assert!(!none_match(Some(&parsed), "ghi"));
        assert_eq!(
            parse_if_none_match(&headers(header::IF_NONE_MATCH, "*")),
            Some(Matcher::Any)
        );
        assert!(none_match(Some(&Matcher::Any), "x"));
        assert!(!none_match(None, "x"));
        for bad in ["abc", "\"a\"b\"", "W/abc", "\"a b\"", "\"a\", junk"] {
            assert_eq!(
                parse_if_none_match(&headers(header::IF_NONE_MATCH, bad)),
                None,
                "{bad}"
            );
        }
        let many = (0..17)
            .map(|i| format!("\"t{i}\""))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(
            parse_if_none_match(&headers(header::IF_NONE_MATCH, &many)),
            None
        );
        let long = format!("\"{}\"", "a".repeat(1100));
        assert_eq!(
            parse_if_none_match(&headers(header::IF_NONE_MATCH, &long)),
            None
        );
        let mut split = HeaderMap::new();
        split.append(header::IF_NONE_MATCH, HeaderValue::from_static("\"a\""));
        split.append(header::IF_NONE_MATCH, HeaderValue::from_static("\"b\""));
        assert!(none_match(parse_if_none_match(&split).as_ref(), "b"));
    }

    #[test]
    fn if_modified_since_compares_whole_seconds() {
        let created = datetime!(2026-10-31 09:00:00.750 UTC);
        let same = headers(header::IF_MODIFIED_SINCE, "Sat, 31 Oct 2026 09:00:00 GMT");
        assert!(not_modified_since(&same, created, false));
        let before = headers(header::IF_MODIFIED_SINCE, "Sat, 31 Oct 2026 08:59:59 GMT");
        assert!(!not_modified_since(&before, created, false));
        let obsolete = headers(
            header::IF_MODIFIED_SINCE,
            "Saturday, 31-Oct-26 09:00:00 GMT",
        );
        assert!(!not_modified_since(&obsolete, created, false));
        assert!(!not_modified_since(&HeaderMap::new(), created, false));
    }

    #[test]
    fn an_edit_in_the_same_second_is_never_answered_from_a_date() {
        let edited = datetime!(2026-10-31 09:00:00.900 UTC);
        let same = headers(header::IF_MODIFIED_SINCE, "Sat, 31 Oct 2026 09:00:00 GMT");
        assert!(!not_modified_since(&same, edited, true));
        let later = headers(header::IF_MODIFIED_SINCE, "Sat, 31 Oct 2026 09:00:01 GMT");
        assert!(not_modified_since(&later, edited, true));
    }

    #[test]
    fn if_range_needs_the_exact_strong_tag() {
        assert!(if_range_allows(&HeaderMap::new(), "abc"));
        assert!(if_range_allows(
            &headers(header::IF_RANGE, "\"abc\""),
            "abc"
        ));
        assert!(!if_range_allows(
            &headers(header::IF_RANGE, "W/\"abc\""),
            "abc"
        ));
        assert!(!if_range_allows(
            &headers(header::IF_RANGE, "\"abd\""),
            "abc"
        ));
        assert!(!if_range_allows(
            &headers(header::IF_RANGE, "Sat, 31 Oct 2026 09:00:00 GMT"),
            "abc"
        ));
    }

    #[test]
    fn ranges_are_single_bounded_and_resolved() {
        let range = |value: &str| parse_range(&headers(header::RANGE, value));
        assert_eq!(range("bytes=0-9"), Some(RangeSpec::From(0, Some(9))));
        assert_eq!(range("BYTES=5-"), Some(RangeSpec::From(5, None)));
        assert_eq!(range("bytes=-4"), Some(RangeSpec::Suffix(4)));
        assert_eq!(range("bytes= 1-2 "), Some(RangeSpec::From(1, Some(2))));
        for bad in [
            "bytes=0-1,4-5",
            "items=0-1",
            "bytes=5-1",
            "bytes=-",
            "bytes=a-b",
            "bytes=1234567890123456-",
            "bytes=+1-2",
            "bytes 0-1",
        ] {
            assert_eq!(range(bad), None, "{bad}");
        }
        assert_eq!(range(&format!("bytes=0-{}", "9".repeat(200))), None);
        assert_eq!(
            resolve_range(RangeSpec::From(2, Some(100)), 10),
            RangeOutcome::Satisfiable { start: 2, end: 9 }
        );
        assert_eq!(
            resolve_range(RangeSpec::From(10, None), 10),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(
            resolve_range(RangeSpec::Suffix(30), 10),
            RangeOutcome::Satisfiable { start: 0, end: 9 }
        );
        assert_eq!(
            resolve_range(RangeSpec::Suffix(0), 10),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(
            resolve_range(RangeSpec::From(0, None), 0),
            RangeOutcome::Unsatisfiable
        );
        assert_eq!(
            resolve_range(RangeSpec::Suffix(3), 10),
            RangeOutcome::Satisfiable { start: 7, end: 9 }
        );
    }

    #[test]
    fn accept_encoding_honours_q_values_and_wildcards() {
        let accept = |value: &str| accepted(&headers(header::ACCEPT_ENCODING, value));
        assert_eq!(
            accept("gzip"),
            Accepted {
                gzip: true,
                zstd: false
            }
        );
        assert_eq!(
            accept("zstd, gzip"),
            Accepted {
                gzip: true,
                zstd: true
            }
        );
        assert_eq!(
            accept("zstd;q=0, gzip;q=0.5"),
            Accepted {
                gzip: true,
                zstd: false
            }
        );
        assert_eq!(
            accept("*"),
            Accepted {
                gzip: true,
                zstd: true
            }
        );
        assert_eq!(
            accept("*;q=0.1, zstd;q=0"),
            Accepted {
                gzip: true,
                zstd: false
            }
        );
        assert_eq!(
            accept("GZIP;Q=1.000"),
            Accepted {
                gzip: true,
                zstd: false
            }
        );
        assert_eq!(accept("br, deflate"), Accepted::default());
        assert_eq!(accept("gzip;q=2"), Accepted::default());
        assert_eq!(accept("gzip;q=0.0001"), Accepted::default());
        assert_eq!(accept("identity;q=0, *;q=0"), Accepted::default());
        assert_eq!(accepted(&HeaderMap::new()), Accepted::default());
        let many = vec!["br"; 40].join(", ") + ", gzip";
        assert_eq!(accept(&many), Accepted::default());
    }

    #[test]
    fn gzip_round_trips() {
        let body = "hello hello hello ".repeat(200);
        let packed = gzip(body.as_bytes()).unwrap();
        assert!(packed.len() < body.len());
        let mut decoder = flate2::read::GzDecoder::new(packed.as_slice());
        let mut out = String::new();
        std::io::Read::read_to_string(&mut decoder, &mut out).unwrap();
        assert_eq!(out, body);
    }

    #[tokio::test]
    async fn large_gzip_jobs_are_bounded() {
        let small = bytes::Bytes::from(vec![b'a'; 2000]);
        assert!(gzip_bounded(small).await.is_some());
        let held: Vec<_> = (0..GZIP_WORKERS)
            .map(|_| GZIP_PERMITS.try_acquire().unwrap())
            .collect();
        let large = bytes::Bytes::from(vec![b'b'; INLINE_GZIP_MAX + 1]);
        assert!(gzip_bounded(large.clone()).await.is_none());
        drop(held);
        let packed = gzip_bounded(large).await.unwrap();
        assert!(packed.len() < INLINE_GZIP_MAX);
    }

    #[test]
    fn zstd_windows_are_read_from_the_frame_header() {
        for size in [1usize, 300, 70_000, 2 * 1024 * 1024] {
            let content = vec![b'x'; size];
            let frame = zstd::bulk::compress(&content, 3).unwrap();
            let window = zstd_window(&frame).unwrap();
            assert!(window <= ZSTD_WINDOW_MAX, "{size} {window}");
            assert!(zstd_passthrough_safe(&frame));
        }
        assert_eq!(zstd_window(b"not a frame"), None);
        assert_eq!(zstd_window(&[]), None);
        let huge_window = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 0xf8];
        assert!(zstd_window(&huge_window).unwrap() > ZSTD_WINDOW_MAX);
        assert!(!zstd_passthrough_safe(&huge_window));
        let reserved = [0x28, 0xb5, 0x2f, 0xfd, 0x08, 0x00];
        assert_eq!(zstd_window(&reserved), None);
    }
}
