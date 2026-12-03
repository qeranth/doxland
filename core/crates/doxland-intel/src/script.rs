use unicode_bidi::{BidiClass, bidi_class};
use unicode_script::{Script as Sc, UnicodeScript};

use crate::types::{Dir, Script};

pub(crate) fn strong(c: char) -> Option<Dir> {
    if c.is_ascii() {
        return c.is_ascii_alphabetic().then_some(Dir::Ltr);
    }
    match bidi_class(c) {
        BidiClass::L => Some(Dir::Ltr),
        BidiClass::R | BidiClass::AL => Some(Dir::Rtl),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FirstStrong {
    isolates: usize,
    found: Option<Dir>,
}

impl FirstStrong {
    pub(crate) fn push(&mut self, c: char) {
        if self.found.is_some() {
            return;
        }
        match c {
            '\u{2066}'..='\u{2068}' => self.isolates += 1,
            '\u{2069}' => self.isolates = self.isolates.saturating_sub(1),
            _ if self.isolates == 0 => self.found = strong(c),
            _ => {}
        }
    }

    pub(crate) fn push_str(&mut self, text: &str) {
        for c in text.chars() {
            if self.found.is_some() {
                return;
            }
            self.push(c);
        }
    }

    pub(crate) fn found(&self) -> Option<Dir> {
        self.found
    }
}

pub(crate) fn first_strong<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<Dir> {
    let mut first = FirstStrong::default();
    for line in lines {
        first.push_str(line);
        first.push('\n');
        if let Some(dir) = first.found() {
            return Some(dir);
        }
    }
    None
}

const SLOTS: usize = 26;
const MEMO_SLOTS: usize = 512;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Class {
    pub(crate) script: Sc,
    strong: Option<Dir>,
    alphabetic: bool,
    pub(crate) alphanumeric: bool,
    pub(crate) whitespace: bool,
}

#[derive(Debug)]
pub(crate) struct Memo {
    slots: Vec<(char, Class)>,
}

impl Memo {
    pub(crate) fn new() -> Memo {
        let empty = Class {
            script: Sc::Common,
            strong: None,
            alphabetic: false,
            alphanumeric: false,
            whitespace: false,
        };
        Memo {
            slots: vec![('\0', empty); MEMO_SLOTS],
        }
    }

    pub(crate) fn class(&mut self, c: char) -> Class {
        let slot = usize::try_from(u32::from(c)).unwrap_or(0) % MEMO_SLOTS;
        if let Some((key, class)) = self.slots.get(slot)
            && *key == c
        {
            return *class;
        }
        let class = Class {
            script: c.script(),
            strong: strong(c),
            alphabetic: c.is_alphabetic(),
            alphanumeric: c.is_alphanumeric(),
            whitespace: c.is_whitespace(),
        };
        if let Some(entry) = self.slots.get_mut(slot) {
            *entry = (c, class);
        }
        class
    }
}

fn slot(script: Script) -> usize {
    Script::ALL
        .iter()
        .position(|s| *s == script)
        .unwrap_or(SLOTS - 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Letter {
    Script(Script),
    Han,
    Kana,
}

fn letter(c: char, class: Class) -> Option<Letter> {
    if c.is_ascii() {
        return c
            .is_ascii_alphabetic()
            .then_some(Letter::Script(Script::Latn));
    }
    if !class.alphabetic {
        return None;
    }
    let script = match class.script {
        Sc::Latin => Script::Latn,
        Sc::Cyrillic => Script::Cyrl,
        Sc::Greek => Script::Grek,
        Sc::Armenian => Script::Armn,
        Sc::Hebrew => Script::Hebr,
        Sc::Arabic => Script::Arab,
        Sc::Devanagari => Script::Deva,
        Sc::Bengali => Script::Beng,
        Sc::Gurmukhi => Script::Guru,
        Sc::Gujarati => Script::Gujr,
        Sc::Tamil => Script::Taml,
        Sc::Telugu => Script::Telu,
        Sc::Kannada => Script::Knda,
        Sc::Malayalam => Script::Mlym,
        Sc::Sinhala => Script::Sinh,
        Sc::Thai => Script::Thai,
        Sc::Lao => Script::Laoo,
        Sc::Khmer => Script::Khmr,
        Sc::Myanmar => Script::Mymr,
        Sc::Georgian => Script::Geor,
        Sc::Ethiopic => Script::Ethi,
        Sc::Hangul => Script::Hang,
        Sc::Han => return Some(Letter::Han),
        Sc::Hiragana | Sc::Katakana => return Some(Letter::Kana),
        Sc::Common | Sc::Inherited => return None,
        _ => Script::Zzzz,
    };
    Some(Letter::Script(script))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Letters {
    counts: [u32; SLOTS],
    han: u32,
    kana: u32,
    ltr: u32,
    rtl: u32,
}

impl Letters {
    pub(crate) fn push(&mut self, c: char, memo: &mut Memo) {
        let class = if c.is_ascii() {
            Class {
                script: Sc::Latin,
                strong: strong(c),
                alphabetic: c.is_ascii_alphabetic(),
                alphanumeric: c.is_ascii_alphanumeric(),
                whitespace: c.is_ascii_whitespace(),
            }
        } else {
            memo.class(c)
        };
        let Some(found) = letter(c, class) else {
            return;
        };
        match found {
            Letter::Script(script) => {
                let at = slot(script);
                self.counts[at] = self.counts[at].saturating_add(1);
            }
            Letter::Han => self.han = self.han.saturating_add(1),
            Letter::Kana => self.kana = self.kana.saturating_add(1),
        }
        match class.strong {
            Some(Dir::Ltr) => self.ltr = self.ltr.saturating_add(1),
            Some(Dir::Rtl) => self.rtl = self.rtl.saturating_add(1),
            None => {}
        }
    }

    pub(crate) fn push_str(&mut self, text: &str, memo: &mut Memo) {
        if text.is_ascii() {
            let letters = text.bytes().filter(u8::is_ascii_alphabetic).count();
            let letters = u32::try_from(letters).unwrap_or(u32::MAX);
            let at = slot(Script::Latn);
            self.counts[at] = self.counts[at].saturating_add(letters);
            self.ltr = self.ltr.saturating_add(letters);
            return;
        }
        text.chars().for_each(|c| self.push(c, memo));
    }

    pub(crate) fn total(&self) -> u32 {
        self.counts
            .iter()
            .fold(self.han.saturating_add(self.kana), |sum, n| {
                sum.saturating_add(*n)
            })
    }

    pub(crate) fn count(&self, script: Script) -> u32 {
        match script {
            Script::Jpan | Script::Hani => self.han.saturating_add(self.kana),
            other => self.counts[slot(other)],
        }
    }

    pub(crate) fn dominant(&self) -> Script {
        let cjk = self.han.saturating_add(self.kana);
        let mut best = (0u32, Script::Zyyy);
        for script in Script::ALL {
            let count = match script {
                Script::Jpan | Script::Hani | Script::Zyyy => continue,
                other => self.counts[slot(*other)],
            };
            if count > best.0 {
                best = (count, *script);
            }
        }
        if cjk > best.0 {
            return if u64::from(self.kana) * 20 >= u64::from(cjk) {
                Script::Jpan
            } else {
                Script::Hani
            };
        }
        best.1
    }

    pub(crate) fn dir(&self) -> Dir {
        if self.rtl > self.ltr {
            Dir::Rtl
        } else {
            Dir::Ltr
        }
    }

    pub(crate) fn merge(&mut self, other: &Letters) {
        for (mine, theirs) in self.counts.iter_mut().zip(other.counts) {
            *mine = mine.saturating_add(theirs);
        }
        self.han = self.han.saturating_add(other.han);
        self.kana = self.kana.saturating_add(other.kana);
        self.ltr = self.ltr.saturating_add(other.ltr);
        self.rtl = self.rtl.saturating_add(other.rtl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_strong_skips_isolates() {
        assert_eq!(first_strong(["123 abc"]), Some(Dir::Ltr));
        assert_eq!(first_strong(["123 שלום abc"]), Some(Dir::Rtl));
        assert_eq!(first_strong(["مرحبا world"]), Some(Dir::Rtl));
        assert_eq!(first_strong(["\u{2067}abc\u{2069} שלום"]), Some(Dir::Rtl));
        assert_eq!(first_strong(["\u{2067}abc"]), None);
        assert_eq!(first_strong(["\u{200f}abc"]), Some(Dir::Rtl));
        assert_eq!(first_strong(["", "  ", "42", "x"]), Some(Dir::Ltr));
        assert_eq!(first_strong(["!!!", "..."]), None);
    }

    #[test]
    fn scripts_are_counted_by_letters() {
        let count = |text: &str| {
            let mut letters = Letters::default();
            letters.push_str(text, &mut Memo::new());
            letters
        };
        assert_eq!(count("hello мир world").dominant(), Script::Latn);
        assert_eq!(count("日本語のテキストです").dominant(), Script::Jpan);
        assert_eq!(count("简体中文文本测试内容很长").dominant(), Script::Hani);
        assert_eq!(count("안녕하세요 세계").dominant(), Script::Hang);
        assert_eq!(count("1234 !!").dominant(), Script::Zyyy);
        assert_eq!(count("ᚠᚢᚦ").dominant(), Script::Zzzz);
        assert_eq!(count("سلام دنیا hello").dir(), Dir::Rtl);
        assert_eq!(count("hello سلام").dir(), Dir::Ltr);
        assert_eq!(count("hello").total(), 5);
    }
}
