use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use zeroize::Zeroizing;

use crate::error::Invalid;
use crate::limits::{ARMOR_MAX_CHARS, PASTE_ENVELOPE_MAX};

pub fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn encode_secret(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(3) * 4));
    URL_SAFE_NO_PAD.encode_string(bytes, &mut out);
    out
}

pub fn decode_array<const N: usize>(text: &str) -> Option<Zeroizing<[u8; N]>> {
    if base64::encoded_len(N, false) != Some(text.len()) {
        return None;
    }
    let mut out = Zeroizing::new([0u8; N]);
    match URL_SAFE_NO_PAD.decode_slice(text, out.as_mut_slice()) {
        Ok(written) if written == N => Some(out),
        _ => None,
    }
}

pub fn decode_bounded(text: &str, max_chars: usize) -> Option<Zeroizing<Vec<u8>>> {
    if text.len() > max_chars {
        return None;
    }
    URL_SAFE_NO_PAD.decode(text).ok().map(Zeroizing::new)
}

pub fn armor(envelope: &[u8]) -> String {
    encode(envelope)
}

pub fn dearmor(text: &str) -> Result<Vec<u8>, Invalid> {
    if text.len() > ARMOR_MAX_CHARS {
        return Err(Invalid::TooLarge);
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| Invalid::Encoding)?;
    if bytes.len() > PASTE_ENVELOPE_MAX {
        return Err(Invalid::TooLarge);
    }
    Ok(bytes)
}

pub fn read_array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], Invalid> {
    at.checked_add(N)
        .and_then(|end| bytes.get(at..end))
        .and_then(|slice| <[u8; N]>::try_from(slice).ok())
        .ok_or(Invalid::Truncated)
}

pub fn read_u32(bytes: &[u8], at: usize) -> Result<u32, Invalid> {
    read_array(bytes, at).map(u32::from_be_bytes)
}

pub fn read_u16(bytes: &[u8], at: usize) -> Result<u16, Invalid> {
    read_array(bytes, at).map(u16::from_be_bytes)
}

pub fn read_u64(bytes: &[u8], at: usize) -> Result<u64, Invalid> {
    read_array(bytes, at).map(u64::from_be_bytes)
}

pub fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |acc, b| acc | b) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_are_total_at_their_limits() {
        let bytes = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        assert_eq!(read_u32(&bytes, 5), Ok(0x0607_0809));
        assert_eq!(read_u32(&bytes, 6), Err(Invalid::Truncated));
        assert_eq!(read_u16(&bytes, 7), Ok(0x0809));
        assert_eq!(read_u16(&bytes, 8), Err(Invalid::Truncated));
        assert_eq!(read_u64(&bytes, 1), Ok(0x0203_0405_0607_0809));
        assert_eq!(read_u64(&bytes, 2), Err(Invalid::Truncated));
        assert_eq!(read_array::<9>(&bytes, 0), Ok(bytes));
        assert_eq!(read_array::<10>(&bytes, 0), Err(Invalid::Truncated));
        assert_eq!(read_array::<1>(&bytes, usize::MAX), Err(Invalid::Truncated));
        assert_eq!(read_array::<0>(&bytes, 9), Ok([]));
        assert_eq!(read_u32(&[], 0), Err(Invalid::Truncated));
    }

    #[test]
    fn decoding_is_canonical() {
        assert!(decode_array::<1>("AA").is_some());
        assert!(decode_array::<1>("AB").is_none());
        assert!(decode_array::<1>("AA==").is_none());
        assert!(decode_array::<1>("A+").is_none());
        assert!(decode_array::<1>("A/").is_none());
        assert!(decode_array::<1>("A ").is_none());
        assert!(decode_array::<2>("AA").is_none());
        assert_eq!(dearmor("AAA="), Err(Invalid::Encoding));
        assert_eq!(dearmor("AAB"), Err(Invalid::Encoding));
        assert_eq!(dearmor("A"), Err(Invalid::Encoding));
        assert_eq!(dearmor("AA\n"), Err(Invalid::Encoding));
        assert_eq!(dearmor("AAA").map(|b| b.len()), Ok(2));
    }

    #[test]
    fn armor_size_is_bounded_before_decoding() {
        let huge = "A".repeat(ARMOR_MAX_CHARS + 1);
        assert_eq!(dearmor(&huge), Err(Invalid::TooLarge));
    }

    #[test]
    fn key_round_trip() {
        let key = [7u8; 32];
        let text = encode_secret(&key);
        assert_eq!(text.len(), 43);
        assert_eq!(decode_array::<32>(&text).map(|k| *k), Some(key));
    }
}
