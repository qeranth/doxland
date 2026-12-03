use super::codec::fnv1a;

pub fn word_hash(word: &str) -> u32 {
    fnv1a(word.as_bytes())
}

pub fn trigram_hash(window: [char; 3]) -> u32 {
    let mut buffer = [0u8; 12];
    let mut length = 0;
    for c in window {
        length += c.encode_utf8(&mut buffer[length..]).len();
    }
    fnv1a(&buffer[..length])
}
