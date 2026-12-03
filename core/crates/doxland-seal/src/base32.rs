use subtle::{ConditionallySelectable, ConstantTimeLess};
use zeroize::Zeroizing;

pub const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn symbol(value: u8) -> Option<u8> {
    let letter = value.wrapping_sub(b'A');
    let digit = value.wrapping_sub(b'2');
    let is_letter = letter.ct_lt(&26);
    let is_digit = digit.ct_lt(&6);
    let index = u8::conditional_select(&digit.wrapping_add(26), &letter, is_letter);
    bool::from(is_letter | is_digit).then_some(index)
}

pub(crate) fn symbol_byte(index: u32) -> u8 {
    let index = u8::try_from(index & 31).unwrap_or(0);
    let letter = index.ct_lt(&26);
    u8::conditional_select(
        &index.wrapping_add(b'2').wrapping_sub(26),
        &index.wrapping_add(b'A'),
        letter,
    )
}

pub fn encode(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(5) * 8));
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(symbol_byte(buffer >> bits)));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(symbol_byte(buffer << (5 - bits))));
    }
    out
}

pub fn decode(text: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() * 5 / 8));
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for c in text {
        buffer = (buffer << 5) | u32::from(symbol(*c)?);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
        }
        buffer &= (1 << bits) - 1;
    }
    if buffer != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_vectors() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(&*encode(plain.as_bytes()), encoded);
            assert_eq!(&**decode(encoded.as_bytes()).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn the_branch_free_mapping_equals_the_alphabet_for_every_byte() {
        for value in 0..=u8::MAX {
            let table = ALPHABET
                .iter()
                .position(|c| *c == value)
                .and_then(|p| u8::try_from(p).ok());
            assert_eq!(symbol(value), table, "{value}");
        }
        for index in 0..32u32 {
            let expected = ALPHABET[usize::try_from(index).unwrap()];
            assert_eq!(symbol_byte(index), expected);
            assert_eq!(symbol_byte(index + 32), expected);
        }
    }

    #[test]
    fn refuses_bad_symbols_and_trailing_bits() {
        assert!(decode(b"MZXW1").is_none());
        assert!(decode(b"mzxw6").is_none());
        assert!(decode(b"MZ").is_none());
    }
}
