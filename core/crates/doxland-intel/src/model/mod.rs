pub(crate) mod codec;
pub(crate) mod grams;
pub(crate) mod tokens;

use std::sync::OnceLock;

use codec::{KIND_CODE, KIND_LANG, Reader, unwrap};

use crate::detect::table::LANGS;
use crate::types::{Lang, Script};

static LANG_BIN: &[u8] = include_bytes!("data/lang.bin");
static CODE_BIN: &[u8] = include_bytes!("data/code.bin");

#[derive(Debug)]
pub(crate) struct Lookup {
    slots: Vec<u32>,
}

impl Lookup {
    fn slot(key: u32, mask: usize) -> usize {
        usize::try_from(key.wrapping_mul(0x9e37_79b1).rotate_left(16)).unwrap_or(0) & mask
    }

    fn new(keys: &[u32]) -> Lookup {
        let size = (keys.len() * 2).next_power_of_two().max(16);
        let mask = size - 1;
        let mut slots = vec![0u32; size];
        for (row, key) in keys.iter().enumerate() {
            let mut at = Lookup::slot(*key, mask);
            while slots[at] != 0 {
                at = (at + 1) & mask;
            }
            slots[at] = u32::try_from(row + 1).unwrap_or(u32::MAX);
        }
        Lookup { slots }
    }

    pub(crate) fn find(&self, keys: &[u32], key: u32) -> Option<usize> {
        let mask = self.slots.len() - 1;
        let mut at = Lookup::slot(key, mask);
        loop {
            let row = usize::try_from(self.slots[at]).ok()?.checked_sub(1)?;
            if keys.get(row) == Some(&key) {
                return Some(row);
            }
            at = (at + 1) & mask;
        }
    }
}

#[derive(Debug)]
pub(crate) struct Group {
    pub(crate) script: Script,
    pub(crate) members: Vec<Lang>,
    pub(crate) floors: Vec<u32>,
    pub(crate) keys: Vec<u32>,
    pub(crate) costs: Vec<u8>,
    lookup: Lookup,
}

impl Group {
    pub(crate) fn row(&self, key: u32) -> Option<&[u8]> {
        let row = self.lookup.find(&self.keys, key)?;
        let width = self.members.len();
        self.costs.get(row * width..(row + 1) * width)
    }
}

#[derive(Debug)]
pub(crate) struct LangModel {
    pub(crate) groups: Vec<Group>,
    pub(crate) word_keys: Vec<u32>,
    pub(crate) word_masks: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct CodeLang {
    pub(crate) floor: u32,
    keys: Vec<u32>,
    costs: Vec<u8>,
    lookup: Lookup,
}

impl CodeLang {
    pub(crate) fn cost(&self, key: u32) -> u32 {
        self.lookup
            .find(&self.keys, key)
            .and_then(|row| self.costs.get(row))
            .map_or(self.floor, |cost| u32::from(*cost))
    }
}

#[derive(Debug)]
struct Keywords {
    seed: u32,
    longest: usize,
    words: Vec<String>,
    masks: Vec<u64>,
    keys: Vec<u32>,
    lookup: Lookup,
}

fn keyword_hash(seed: u32, word: &str) -> u32 {
    word.bytes().fold(0x811c_9dc5 ^ seed, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    })
}

impl Keywords {
    fn new() -> Keywords {
        let mut masks: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
        for (lang, words) in crate::detect::keywords::keyword_sets()
            .into_iter()
            .enumerate()
        {
            for word in words {
                *masks.entry(word).or_default() |= 1 << lang;
            }
        }
        let (words, masks): (Vec<String>, Vec<u64>) = masks.into_iter().unzip();
        let (seed, keys) = (0..u32::MAX)
            .map(|seed| {
                (
                    seed,
                    words
                        .iter()
                        .map(|w| keyword_hash(seed, w))
                        .collect::<Vec<u32>>(),
                )
            })
            .find(|(_, keys)| {
                let mut sorted = keys.clone();
                sorted.sort_unstable();
                sorted.windows(2).all(|w| w[0] != w[1])
            })
            .unwrap_or_default();
        Keywords {
            seed,
            longest: words.iter().map(String::len).max().unwrap_or(0),
            lookup: Lookup::new(&keys),
            words,
            masks,
            keys,
        }
    }

    fn mask(&self, word: &str) -> u64 {
        if word.len() > self.longest {
            return 0;
        }
        self.lookup
            .find(&self.keys, keyword_hash(self.seed, word))
            .filter(|&row| self.words[row].eq_ignore_ascii_case(word))
            .map_or(0, |row| self.masks[row])
    }
}

#[derive(Debug)]
pub(crate) struct CodeModel {
    pub(crate) langs: Vec<CodeLang>,
    keywords: Keywords,
}

impl CodeModel {
    pub(crate) fn keyword_mask(&self, word: &str) -> u64 {
        self.keywords.mask(word)
    }
}

#[derive(Debug)]
pub(crate) struct Models {
    pub(crate) lang: LangModel,
    pub(crate) code: CodeModel,
}

fn ascending(keys: &[u32]) -> bool {
    keys.windows(2).all(|w| w[0] < w[1])
}

fn read_keys(reader: &mut Reader<'_>, count: usize) -> Option<Vec<u32>> {
    (0..count).map(|_| reader.u32()).collect()
}

fn parse_group(reader: &mut Reader<'_>) -> Option<Group> {
    let script = *Script::ALL.get(usize::from(reader.u8()?))?;
    let count = usize::from(reader.u8()?);
    if count == 0 {
        return None;
    }
    let members: Vec<Lang> = (0..count)
        .map(|_| {
            reader
                .u8()
                .and_then(|i| Lang::ALL.get(usize::from(i)).copied())
        })
        .collect::<Option<_>>()?;
    let floors: Vec<u32> = (0..count)
        .map(|_| reader.u8().map(u32::from))
        .collect::<Option<_>>()?;
    let trigrams = usize::try_from(reader.u32()?).ok()?;
    let keys = read_keys(reader, trigrams)?;
    let costs = reader.take(trigrams.checked_mul(count)?)?.to_vec();
    (ascending(&keys) && members.iter().all(|m| *m != Lang::Und)).then(|| Group {
        script,
        members,
        floors,
        lookup: Lookup::new(&keys),
        keys,
        costs,
    })
}

pub(crate) fn parse_lang(bytes: &[u8]) -> Option<LangModel> {
    let mut reader = Reader::new(unwrap(bytes, KIND_LANG)?);
    let groups = usize::from(reader.u8()?);
    let groups: Vec<Group> = (0..groups)
        .map(|_| parse_group(&mut reader))
        .collect::<Option<_>>()?;
    let words = usize::try_from(reader.u32()?).ok()?;
    let word_keys = read_keys(&mut reader, words)?;
    let word_masks = read_keys(&mut reader, words)?;
    (reader.done() && ascending(&word_keys) && !groups.is_empty()).then_some(LangModel {
        groups,
        word_keys,
        word_masks,
    })
}

fn parse_table(reader: &mut Reader<'_>) -> Option<CodeLang> {
    let floor = u32::from(reader.u8()?);
    let count = usize::try_from(reader.u32()?).ok()?;
    let keys = read_keys(reader, count)?;
    let costs = reader.take(count)?.to_vec();
    (floor > 0
        && ascending(&keys)
        && keys.iter().all(|k| *k < 1 << 18)
        && costs.iter().all(|c| *c > 0))
    .then(|| CodeLang {
        floor,
        lookup: Lookup::new(&keys),
        keys,
        costs,
    })
}

pub(crate) fn parse_code(bytes: &[u8]) -> Option<CodeModel> {
    let mut reader = Reader::new(unwrap(bytes, KIND_CODE)?);
    if reader.u8()? != tokens::CLASSES
        || usize::from(reader.u8()?) != LANGS.len()
        || LANGS.len() > 64
    {
        return None;
    }
    let langs = (0..LANGS.len())
        .map(|_| parse_table(&mut reader))
        .collect::<Option<Vec<_>>>()?;
    reader.done().then(|| CodeModel {
        langs,
        keywords: Keywords::new(),
    })
}

pub(crate) fn models() -> Option<&'static Models> {
    static MODELS: OnceLock<Option<Models>> = OnceLock::new();
    MODELS
        .get_or_init(|| {
            Some(Models {
                lang: parse_lang(LANG_BIN)?,
                code: parse_code(CODE_BIN)?,
            })
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_models_parse() {
        assert!(models().is_some());
        let models = models().unwrap();
        assert_eq!(models.code.langs.len(), LANGS.len());
        assert!(
            models
                .lang
                .groups
                .iter()
                .any(|g| g.script == Script::Latn && g.members.len() == 16)
        );
    }

    #[test]
    fn every_keyword_has_its_language_mask() {
        let keywords = Keywords::new();
        let sets = crate::detect::keywords::keyword_sets();
        for (lang, words) in sets.iter().enumerate() {
            for word in words {
                assert_ne!(keywords.mask(word) & (1 << lang), 0, "{word}");
                assert_eq!(
                    keywords.mask(&word.to_ascii_uppercase()),
                    keywords.mask(word)
                );
            }
        }
        assert_eq!(keywords.mask("notakeyword"), 0);
        assert_eq!(keywords.mask(""), 0);
        assert_eq!(keywords.mask(&"x".repeat(100)), 0);
    }

    #[test]
    fn corrupt_models_are_refused() {
        assert!(parse_lang(&[]).is_none());
        let mut flipped = LANG_BIN.to_vec();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(parse_lang(&flipped).is_none());
        let mut truncated = CODE_BIN.to_vec();
        truncated.truncate(truncated.len() - 1);
        assert!(parse_code(&truncated).is_none());
        assert!(parse_code(LANG_BIN).is_none());
    }
}
