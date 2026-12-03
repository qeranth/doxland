use unicode_script::Script as Sc;

use crate::links::url_end;
use crate::model::LangModel;
use crate::model::grams::{trigram_hash, word_hash};
use crate::script::{Letters, Memo};
use crate::text::{Marker, marker};
use crate::types::{Lang, Script};

pub(crate) const DOCUMENT_LETTERS_MAX: usize = 16_384;
pub(crate) const DOCUMENT_LETTERS_MIN: u32 = 40;
pub(crate) const PARAGRAPH_LETTERS_MAX: usize = 320;
pub(crate) const PARAGRAPH_LETTERS_MIN: u32 = 24;
const CONFIDENT: u8 = 50;
const WORD_BONUS: i64 = 96;
const LETTER_BONUS: i64 = 24;
const WORD_CHARS_MAX: usize = 24;

const LETTERS: &[(char, Lang)] = &[
    ('ß', Lang::De),
    ('ã', Lang::PtBr),
    ('ñ', Lang::Es),
    ('õ', Lang::PtBr),
    ('ă', Lang::Ro),
    ('ą', Lang::Pl),
    ('ć', Lang::Pl),
    ('đ', Lang::Vi),
    ('ę', Lang::Pl),
    ('ě', Lang::Cs),
    ('ğ', Lang::Tr),
    ('ı', Lang::Tr),
    ('ł', Lang::Pl),
    ('ń', Lang::Pl),
    ('œ', Lang::Fr),
    ('ř', Lang::Cs),
    ('ś', Lang::Pl),
    ('ş', Lang::Tr),
    ('ţ', Lang::Ro),
    ('ů', Lang::Cs),
    ('ź', Lang::Pl),
    ('ż', Lang::Pl),
    ('ơ', Lang::Vi),
    ('ư', Lang::Vi),
    ('ș', Lang::Ro),
    ('ț', Lang::Ro),
    ('ъ', Lang::Ru),
    ('ы', Lang::Ru),
    ('э', Lang::Ru),
    ('є', Lang::Uk),
    ('і', Lang::Uk),
    ('ї', Lang::Uk),
    ('ґ', Lang::Uk),
    ('ة', Lang::Ar),
    ('ى', Lang::Ar),
    ('ٹ', Lang::Ur),
    ('پ', Lang::Fa),
    ('چ', Lang::Fa),
    ('ڈ', Lang::Ur),
    ('ڑ', Lang::Ur),
    ('ژ', Lang::Fa),
    ('گ', Lang::Fa),
    ('ں', Lang::Ur),
    ('ھ', Lang::Ur),
    ('ہ', Lang::Ur),
    ('ی', Lang::Fa),
    ('ے', Lang::Ur),
];

const WORDS: &[(&str, Lang)] = &[
    ("ahad", Lang::Ms),
    ("awak", Lang::Ms),
    ("bahawa", Lang::Ms),
    ("bahwa", Lang::Id),
    ("bas", Lang::Ms),
    ("basikal", Lang::Ms),
    ("beritahu", Lang::Ms),
    ("bilang", Lang::Id),
    ("bisa", Lang::Id),
    ("cakap", Lang::Ms),
    ("dong", Lang::Id),
    ("faham", Lang::Ms),
    ("gak", Lang::Id),
    ("gratis", Lang::Id),
    ("harus", Lang::Id),
    ("iaitu", Lang::Ms),
    ("isnin", Lang::Ms),
    ("jendela", Lang::Id),
    ("jumaat", Lang::Ms),
    ("kakek", Lang::Id),
    ("kalian", Lang::Id),
    ("kamis", Lang::Id),
    ("kantor", Lang::Id),
    ("karena", Lang::Id),
    ("kek", Lang::Ms),
    ("kemarin", Lang::Id),
    ("kerana", Lang::Ms),
    ("khamis", Lang::Ms),
    ("kok", Lang::Id),
    ("kue", Lang::Id),
    ("kuih", Lang::Ms),
    ("mahu", Lang::Ms),
    ("mau", Lang::Id),
    ("mengerti", Lang::Id),
    ("menit", Lang::Id),
    ("minit", Lang::Ms),
    ("mobil", Lang::Id),
    ("nggak", Lang::Id),
    ("nombor", Lang::Ms),
    ("nomor", Lang::Id),
    ("ogos", Lang::Ms),
    ("pejabat", Lang::Ms),
    ("pemandu", Lang::Ms),
    ("percuma", Lang::Ms),
    ("polis", Lang::Ms),
    ("polisi", Lang::Id),
    ("sahaja", Lang::Ms),
    ("saja", Lang::Id),
    ("selepas", Lang::Ms),
    ("senin", Lang::Id),
    ("sepeda", Lang::Id),
    ("sesiapa", Lang::Ms),
    ("setelah", Lang::Id),
    ("sila", Lang::Ms),
    ("silakan", Lang::Id),
    ("sopir", Lang::Id),
    ("stasiun", Lang::Id),
    ("stesen", Lang::Ms),
    ("tingkap", Lang::Ms),
    ("toko", Lang::Id),
    ("uang", Lang::Id),
    ("universitas", Lang::Id),
    ("universiti", Lang::Ms),
    ("wang", Lang::Ms),
    ("yaitu", Lang::Id),
];

fn transparent(c: char) -> bool {
    matches!(marker(c), Some(Marker::Bidi | Marker::Invisible))
        && !matches!(c, '\u{200c}' | '\u{200d}' | '\u{2028}' | '\u{2029}')
}

fn vietnamese_tone(c: char) -> bool {
    matches!(c, '\u{1ea0}'..='\u{1ef9}')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Guess {
    pub(crate) lang: Lang,
    pub(crate) confidence: u8,
}

const UNKNOWN: Guess = Guess {
    lang: Lang::Und,
    confidence: 0,
};

fn group_script(c: char, memo: &mut Memo) -> Option<Script> {
    if c.is_ascii() {
        return c.is_ascii_alphabetic().then_some(Script::Latn);
    }
    match memo.class(c).script {
        Sc::Latin => Some(Script::Latn),
        Sc::Cyrillic => Some(Script::Cyrl),
        Sc::Arabic => Some(Script::Arab),
        _ => None,
    }
}

fn letter_owner(lower: char) -> Option<Lang> {
    if lower.is_ascii() {
        return None;
    }
    if vietnamese_tone(lower) {
        return Some(Lang::Vi);
    }
    LETTERS
        .binary_search_by(|(known, _)| known.cmp(&lower))
        .ok()
        .map(|at| LETTERS[at].1)
}

fn word_owner(word: &str) -> Option<Lang> {
    WORDS
        .binary_search_by(|(known, _)| (*known).cmp(word))
        .ok()
        .map(|at| WORDS[at].1)
}

#[derive(Debug, Clone, Default)]
struct GroupCosts {
    costs: Vec<i64>,
    trigrams: usize,
    found: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct Profile {
    letters: Letters,
    used: usize,
    groups: Vec<GroupCosts>,
}

struct Window {
    chars: [char; 3],
    slot: Option<usize>,
    word: String,
}

impl Profile {
    pub(crate) fn new(model: &LangModel) -> Profile {
        Profile {
            letters: Letters::default(),
            used: 0,
            groups: model
                .groups
                .iter()
                .map(|g| GroupCosts {
                    costs: vec![0; g.members.len()],
                    trigrams: 0,
                    found: 0,
                })
                .collect(),
        }
    }

    fn trigram(&mut self, model: &LangModel, window: &Window) {
        let Some(slot) = window.slot else {
            return;
        };
        if window.chars[1] == ' ' {
            return;
        }
        let group = &model.groups[slot];
        let target = &mut self.groups[slot];
        target.trigrams += 1;
        match group.row(trigram_hash(window.chars)) {
            Some(row) => {
                target.found += 1;
                for ((total, cost), floor) in target.costs.iter_mut().zip(row).zip(&group.floors) {
                    *total += i64::from(if *cost == 0 { *floor } else { u32::from(*cost) });
                }
            }
            None => {
                for (total, floor) in target.costs.iter_mut().zip(&group.floors) {
                    *total += i64::from(*floor);
                }
            }
        }
    }

    fn bonus(&mut self, model: &LangModel, slot: usize, owner: Lang, amount: i64) {
        for (index, member) in model.groups[slot].members.iter().enumerate() {
            if *member == owner || (owner == Lang::Fa && *member == Lang::Ur) {
                self.groups[slot].costs[index] -= amount;
            }
        }
    }

    fn word(&mut self, model: &LangModel, word: &str, slot: usize) {
        if word.is_empty() || word.chars().count() > WORD_CHARS_MAX {
            return;
        }
        if let Some(owner) = word_owner(word) {
            self.bonus(model, slot, owner, WORD_BONUS * 2);
        }
        let Ok(at) = model.word_keys.binary_search(&word_hash(word)) else {
            return;
        };
        let mask = model.word_masks[at];
        let group = &model.groups[slot];
        let owners = group
            .members
            .iter()
            .filter(|m| mask & lang_bit(**m) != 0)
            .count();
        if owners == 0 {
            return;
        }
        let share = WORD_BONUS / i64::try_from(owners).unwrap_or(1);
        for (index, member) in group.members.iter().enumerate() {
            if mask & lang_bit(*member) != 0 {
                self.groups[slot].costs[index] -= share;
            }
        }
    }

    fn push(&mut self, model: &LangModel, window: &mut Window, c: char) {
        window.chars = [window.chars[1], window.chars[2], c];
        self.trigram(model, window);
    }

    fn end_word(&mut self, model: &LangModel, window: &mut Window) {
        if window.chars[2] == ' ' {
            return;
        }
        self.push(model, window, ' ');
        if let Some(slot) = window.slot {
            let word = std::mem::take(&mut window.word);
            self.word(model, &word, slot);
            window.word = word;
        }
        window.word.clear();
    }

    pub(crate) fn add(
        &mut self,
        model: &LangModel,
        text: &str,
        letters_max: usize,
        memo: &mut Memo,
    ) {
        let mut window = Window {
            chars: [' '; 3],
            slot: None,
            word: String::new(),
        };
        let mut script = None;
        let mut skip_to = 0;
        for (at, c) in text.char_indices() {
            if self.used >= letters_max {
                break;
            }
            if at < skip_to || transparent(c) {
                continue;
            }
            if matches!(c, 'h' | 'H')
                && let Some(end) = url_end(text, at)
            {
                self.end_word(model, &mut window);
                skip_to = end;
                continue;
            }
            if !c.is_alphabetic() {
                self.end_word(model, &mut window);
                continue;
            }
            self.letters.push(c, memo);
            self.used += 1;
            let current = group_script(c, memo);
            if current != script {
                self.end_word(model, &mut window);
                window.chars = [' '; 3];
                script = current;
                window.slot = current.and_then(|s| model.groups.iter().position(|g| g.script == s));
            }
            for lower in c.to_lowercase() {
                if let (Some(slot), Some(owner)) = (window.slot, letter_owner(lower)) {
                    self.bonus(model, slot, owner, LETTER_BONUS);
                }
                self.push(model, &mut window, lower);
                if window.word.len() < WORD_CHARS_MAX * 4 {
                    window.word.push(lower);
                }
            }
        }
        self.end_word(model, &mut window);
    }

    pub(crate) fn merge(&mut self, other: &Profile) {
        self.letters.merge(&other.letters);
        self.used = self.used.saturating_add(other.used);
        for (mine, theirs) in self.groups.iter_mut().zip(&other.groups) {
            for (a, b) in mine.costs.iter_mut().zip(&theirs.costs) {
                *a += b;
            }
            mine.trigrams += theirs.trigrams;
            mine.found += theirs.found;
        }
    }

    pub(crate) fn used(&self) -> usize {
        self.used
    }

    pub(crate) fn decide(&self, model: &LangModel, letters_min: u32) -> Guess {
        let total = self.letters.total();
        if total < letters_min {
            return UNKNOWN;
        }
        let script = self.letters.dominant();
        if let Some(lang) = single(script, &self.letters, total) {
            return Guess {
                lang,
                confidence: 95,
            };
        }
        let Some(slot) = model.groups.iter().position(|g| g.script == script) else {
            return UNKNOWN;
        };
        if u64::from(self.letters.count(script)) * 5 < u64::from(total) * 3 {
            return UNKNOWN;
        }
        let group = &model.groups[slot];
        let costs = &self.groups[slot];
        let mut order: Vec<usize> = (0..group.members.len()).collect();
        order.sort_by_key(|&index| (costs.costs[index], index));
        let best = order[0];
        let trigrams = i64::try_from(costs.trigrams.max(1)).unwrap_or(1);
        let margin = order
            .get(1)
            .map_or(64, |&second| costs.costs[second] - costs.costs[best]);
        let per_trigram = margin * 8 / trigrams;
        let coverage = i64::try_from(costs.found * 100 / costs.trigrams.max(1)).unwrap_or(0);
        let length = i64::try_from(self.used.min(400)).unwrap_or(0) / 20;
        let raw = 30 + per_trigram * 2 + length + coverage / 5;
        let confidence = u8::try_from(raw.clamp(0, 99)).unwrap_or(0);
        if confidence < CONFIDENT {
            return Guess {
                lang: Lang::Und,
                confidence,
            };
        }
        Guess {
            lang: group.members[best],
            confidence,
        }
    }
}

fn single(script: Script, letters: &Letters, total: u32) -> Option<Lang> {
    let lang = match script {
        Script::Hang if u64::from(letters.count(Script::Hang)) * 2 >= u64::from(total) => Lang::Ko,
        Script::Jpan => Lang::Ja,
        Script::Hani => Lang::ZhCn,
        Script::Thai => Lang::Th,
        Script::Beng => Lang::Bn,
        Script::Deva => Lang::Hi,
        _ => return None,
    };
    Some(lang)
}

pub(crate) fn lang_bit(lang: Lang) -> u32 {
    Lang::ALL
        .iter()
        .position(|l| *l == lang)
        .map_or(0, |at| 1u32 << at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess<'a>(
        model: &LangModel,
        texts: impl Iterator<Item = &'a str>,
        letters_max: usize,
        letters_min: u32,
    ) -> Guess {
        let mut profile = Profile::new(model);
        for text in texts {
            if profile.used >= letters_max {
                break;
            }
            profile.add(model, text, letters_max, &mut Memo::new());
        }
        profile.decide(model, letters_min)
    }

    #[test]
    fn tables_are_sorted() {
        assert!(LETTERS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(WORDS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn short_samples_are_undetermined() {
        let model = crate::model::models().unwrap();
        assert_eq!(
            guess(&model.lang, ["hi"].into_iter(), 1_024, 24).lang,
            Lang::Und
        );
        assert_eq!(
            guess(&model.lang, ["12345 !!!"].into_iter(), 1_024, 24).lang,
            Lang::Und
        );
    }

    #[test]
    fn scripts_with_one_locale_decide_directly() {
        let model = crate::model::models().unwrap();
        let ko = guess(
            &model.lang,
            ["안녕하세요 오늘 회의는 세 시에 시작합니다 모두 참석해 주세요"].into_iter(),
            1_024,
            24,
        );
        assert_eq!(ko.lang, Lang::Ko);
        let ja = guess(
            &model.lang,
            ["今日はとても良い天気ですね。散歩に行きましょう。明日は雨が降るそうです。"]
                .into_iter(),
            1_024,
            24,
        );
        assert_eq!(ja.lang, Lang::Ja);
        let zh = guess(
            &model.lang,
            ["今天天气很好，我们一起去公园散步吧，然后吃午饭。下午我们还要去图书馆看书。"]
                .into_iter(),
            1_024,
            24,
        );
        assert_eq!(zh.lang, Lang::ZhCn);
    }

    #[test]
    fn urls_and_invisible_characters_are_not_part_of_the_sample() {
        let model = crate::model::models().unwrap();
        let mut profile = Profile::new(&model.lang);
        profile.add(
            &model.lang,
            "see https://example.org/abc?x=yz and w\u{200b}o\u{ad}r\u{2066}d xhttps://kept",
            1_024,
            &mut Memo::new(),
        );
        assert_eq!(profile.used(), "seeandwordxhttpskept".len());
    }

    #[test]
    fn merged_profiles_add_up() {
        let model = crate::model::models().unwrap();
        let mut a = Profile::new(&model.lang);
        a.add(
            &model.lang,
            "the garden needs water before the frost comes back",
            1_024,
            &mut Memo::new(),
        );
        let mut b = Profile::new(&model.lang);
        b.add(
            &model.lang,
            "bring the wheelbarrow if you still have it",
            1_024,
            &mut Memo::new(),
        );
        a.merge(&b);
        assert_eq!(a.decide(&model.lang, 40).lang, Lang::En);
    }
}
