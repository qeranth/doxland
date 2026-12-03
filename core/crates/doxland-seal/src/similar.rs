use std::collections::BTreeSet;

use unicode_normalization::UnicodeNormalization;

use crate::error::SealError;
use crate::keys::{PurposeKey, hkdf_into};
use crate::registry::PurposeKeyId;
use crate::search::is_unspaced_script;
use crate::tags::Subkey;

pub const PERMUTATIONS: usize = 64;
pub const BANDS: usize = 16;
pub const ROWS: usize = PERMUTATIONS / BANDS;
pub const SIGNATURE_LEN: usize = PERMUTATIONS * 4;
pub const SHINGLES_MIN: usize = 8;
pub const WINDOW_BYTES: usize = 65_536;
pub const SHOW_MIN_EQUAL: usize = 16;
pub const PRIME: u64 = (1 << 61) - 1;
const WORD_SHINGLE: usize = 3;
const CHAR_SHINGLE: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature(pub [u32; PERMUTATIONS]);

impl Signature {
    pub fn to_bytes(&self) -> [u8; SIGNATURE_LEN] {
        let mut out = [0u8; SIGNATURE_LEN];
        for (chunk, value) in out.chunks_exact_mut(4).zip(self.0) {
            chunk.copy_from_slice(&value.to_be_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Signature, SealError> {
        if bytes.len() != SIGNATURE_LEN {
            return Err(SealError::Format);
        }
        let mut out = [0u32; PERMUTATIONS];
        for (value, chunk) in out.iter_mut().zip(bytes.chunks_exact(4)) {
            *value = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        Ok(Signature(out))
    }

    pub fn equal_values(&self, other: &Signature) -> usize {
        self.0
            .iter()
            .zip(other.0)
            .filter(|(a, b)| **a == *b)
            .count()
    }
}

#[derive(Debug, Clone)]
pub struct SimilarKey {
    version: u32,
    shingle: Subkey,
    band: Subkey,
    permutations: [(u64, u64); PERMUTATIONS],
}

impl SimilarKey {
    pub fn new(key: &PurposeKey, version: u32) -> Result<SimilarKey, SealError> {
        let mut permutations = [(0u64, 0u64); PERMUTATIONS];
        for (index, slot) in permutations.iter_mut().enumerate() {
            let mut raw = [0u8; 16];
            let position = u8::try_from(index).map_err(|_| SealError::Format)?;
            hkdf_into(
                key.expose(),
                &[],
                &[b"doxland-similar-v1 perm\0", &[position]],
                &mut raw,
            )?;
            let a = u64::from_be_bytes([
                raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
            ]) % PRIME;
            let b = u64::from_be_bytes([
                raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
            ]) % PRIME;
            *slot = (if a == 0 { 1 } else { a }, b);
        }
        Ok(SimilarKey {
            version,
            shingle: Subkey::derive(key, PurposeKeyId::CoreSimilar, "shingle")?,
            band: Subkey::derive(key, PurposeKeyId::CoreSimilar, "band")?,
            permutations,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn permutations(&self) -> &[(u64, u64); PERMUTATIONS] {
        &self.permutations
    }

    pub fn shingle_hash(&self, shingle: &str) -> u64 {
        let hash = blake3::keyed_hash(self.shingle.expose(), shingle.as_bytes());
        let bytes = hash.as_bytes();
        u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])
    }

    pub fn signature(&self, text: &str) -> Option<Signature> {
        let shingles = shingles(&normalise(text));
        if shingles.len() < SHINGLES_MIN {
            return None;
        }
        let mut minima = [u64::MAX; PERMUTATIONS];
        for shingle in &shingles {
            let x = u128::from(self.shingle_hash(shingle) % PRIME);
            for (minimum, (a, b)) in minima.iter_mut().zip(self.permutations) {
                let value = (u128::from(a) * x + u128::from(b)) % u128::from(PRIME);
                let value = u64::try_from(value).unwrap_or(u64::MAX);
                if value < *minimum {
                    *minimum = value;
                }
            }
        }
        let mut out = [0u32; PERMUTATIONS];
        for (slot, minimum) in out.iter_mut().zip(minima) {
            *slot = u32::try_from(minimum & u64::from(u32::MAX)).unwrap_or(u32::MAX);
        }
        Some(Signature(out))
    }

    pub fn bands(&self, signature: &Signature) -> [i64; BANDS] {
        let mut out = [0i64; BANDS];
        for (index, slot) in out.iter_mut().enumerate() {
            let mut hasher = blake3::Hasher::new_keyed(self.band.expose());
            hasher.update(&[u8::try_from(index).unwrap_or(u8::MAX)]);
            for value in &signature.0[index * ROWS..(index + 1) * ROWS] {
                hasher.update(&value.to_be_bytes());
            }
            let hash = hasher.finalize();
            let bytes = hash.as_bytes();
            *slot = i64::from_be_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]);
        }
        out
    }
}

pub fn normalise(text: &str) -> String {
    let mut end = text.len().min(WINDOW_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end);
    let mut space = false;
    for c in text[..end].nfkc().flat_map(char::to_lowercase) {
        if c.is_whitespace() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

fn unspaced(text: &str) -> bool {
    let mut letters = 0usize;
    let mut unspaced = 0usize;
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        if is_unspaced_script(c) {
            unspaced += 1;
        }
    }
    letters > 0 && unspaced * 2 > letters
}

pub fn shingles(normalised: &str) -> BTreeSet<String> {
    if unspaced(normalised) {
        let chars: Vec<char> = normalised.chars().filter(|c| !c.is_whitespace()).collect();
        chars
            .windows(CHAR_SHINGLE)
            .map(|window| window.iter().collect())
            .collect()
    } else {
        let words: Vec<&str> = normalised.split(' ').filter(|w| !w.is_empty()).collect();
        words
            .windows(WORD_SHINGLE)
            .map(|window| window.join(" "))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SimilarKey {
        SimilarKey::new(&PurposeKey::from_bytes([4; 32]).unwrap(), 1).unwrap()
    }

    const TEXT: &str = "the quick brown fox jumps over the lazy dog while the cat sleeps on the warm mat near the door";

    #[test]
    fn normalisation() {
        assert_eq!(normalise("  Hello\t\nWORLD  "), "hello world");
        assert_eq!(normalise("ｆｕｌｌ ﬁ"), "full fi");
        let long = "a".repeat(70_000);
        assert_eq!(normalise(&long).len(), WINDOW_BYTES);
    }

    #[test]
    fn short_texts_have_no_signature() {
        assert!(key().signature("one two three four five").is_none());
        assert!(key().signature(TEXT).is_some());
    }

    #[test]
    fn similar_texts_share_values_and_bands() {
        let k = key();
        let a = k.signature(TEXT).unwrap();
        let b = k.signature(&TEXT.replace("warm mat", "warm rug")).unwrap();
        let c = k
            .signature("completely different words about databases and indexes and query planners and caches and more")
            .unwrap();
        assert!(a.equal_values(&b) >= SHOW_MIN_EQUAL);
        assert!(a.equal_values(&c) < SHOW_MIN_EQUAL);
        assert_eq!(a.equal_values(&a), PERMUTATIONS);
        let bands_a = k.bands(&a);
        let bands_b = k.bands(&b);
        assert!(bands_a.iter().any(|band| bands_b.contains(band)));
        assert_eq!(Signature::from_bytes(&a.to_bytes()).unwrap(), a);
        assert!(Signature::from_bytes(&[0; 10]).is_err());
    }

    #[test]
    fn keys_change_everything() {
        let other = SimilarKey::new(&PurposeKey::from_bytes([5; 32]).unwrap(), 2).unwrap();
        let a = key().signature(TEXT).unwrap();
        let b = other.signature(TEXT).unwrap();
        assert!(a.equal_values(&b) < 8);
        assert_ne!(key().bands(&a), other.bands(&b));
    }

    #[test]
    fn permutations_are_valid() {
        for (a, b) in key().permutations() {
            assert!(*a > 0 && *a < PRIME);
            assert!(*b < PRIME);
        }
    }

    #[test]
    fn unspaced_text_uses_characters() {
        let text = "東京タワーは東京都港区芝公園にある総合電波塔である";
        let found = shingles(&normalise(text));
        assert!(found.iter().all(|s| s.chars().count() == 5));
        assert!(key().signature(text).is_some());
    }
}
