use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub const NAME_MIN_CHARS: usize = 3;
pub const NAME_MAX_CHARS: usize = 40;
pub const NAME_RAW_MAX_BYTES: usize = 640;
pub const DESCRIPTION_MAX_CHARS: usize = 500;
pub const DESCRIPTION_RAW_MAX_BYTES: usize = 8_000;
pub const RESERVED: [&str; 19] = [
    "admin",
    "administrator",
    "mod",
    "moderator",
    "staff",
    "support",
    "official",
    "doxland",
    "dox",
    "team",
    "system",
    "root",
    "security",
    "rich",
    "elite",
    "vip",
    "bot",
    "null",
    "owner",
];

const fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
    )
}

fn homoglyph(c: char) -> char {
    match c {
        'а' | 'α' => 'a',
        'в' | 'β' => 'b',
        'с' | 'ϲ' => 'c',
        'ԁ' => 'd',
        'е' | 'ε' | 'ё' => 'e',
        'һ' => 'h',
        'і' | 'ι' | 'ї' => 'i',
        'ј' => 'j',
        'к' | 'κ' => 'k',
        'м' | 'μ' => 'm',
        'н' | 'η' => 'n',
        'о' | 'ο' | 'σ' => 'o',
        'р' | 'ρ' => 'p',
        'ԛ' => 'q',
        'г' => 'r',
        'ѕ' => 's',
        'т' | 'τ' => 't',
        'υ' => 'u',
        'ν' => 'v',
        'ш' | 'ω' => 'w',
        'х' | 'χ' => 'x',
        'у' | 'γ' => 'y',
        'ζ' => 'z',
        other => other,
    }
}

pub fn skeleton(text: &str) -> String {
    let folded: String = text
        .nfkd()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_combining_mark(*c))
        .map(homoglyph)
        .filter(|c| *c != '_')
        .collect();
    let joined = folded
        .replace("rn", "m")
        .replace("vv", "w")
        .replace("cl", "d");
    joined
        .chars()
        .map(|c| match c {
            '0' => 'o',
            '1' | 'l' => 'i',
            '2' => 'z',
            '3' => 'e',
            '4' => 'a',
            '5' => 's',
            '7' => 't',
            '8' => 'b',
            '9' => 'g',
            other => other,
        })
        .collect()
}

fn reserved_skeletons(extra: &[String]) -> Vec<String> {
    RESERVED
        .iter()
        .map(|word| skeleton(word))
        .chain(extra.iter().map(|word| skeleton(word)))
        .collect()
}

pub fn tag_reserved(tag: &str, extra: &[String]) -> bool {
    let wanted = skeleton(tag);
    reserved_skeletons(extra).contains(&wanted)
}

pub fn name_reserved(name: &str, extra: &[String]) -> bool {
    let words = reserved_skeletons(extra);
    let folded = skeleton(&name.replace('_', " "));
    let squashed: String = folded.chars().filter(|c| c.is_alphanumeric()).collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .any(|part| words.iter().any(|word| word == part))
        || words.contains(&squashed)
}

fn allowed_in_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '\'')
}

pub fn clean_name(raw: &str) -> Result<String, &'static str> {
    if raw.len() > NAME_RAW_MAX_BYTES {
        return Err("too_long");
    }
    let normal: String = raw.nfc().collect();
    let name = normal.trim_matches(|c: char| c.is_whitespace());
    let count = name.chars().count();
    if count < NAME_MIN_CHARS {
        return Err("too_short");
    }
    if count > NAME_MAX_CHARS {
        return Err("too_long");
    }
    let lower = name.to_lowercase();
    let linkish = lower.contains("://") || lower.contains("www.") || lower.contains(".com");
    if !name.chars().all(allowed_in_name) || name.contains("  ") || linkish {
        return Err("crew_name_invalid");
    }
    Ok(name.to_owned())
}

pub fn clean_description(raw: &str) -> Result<String, &'static str> {
    if raw.len() > DESCRIPTION_RAW_MAX_BYTES {
        return Err("too_long");
    }
    let normal: String = raw.nfc().collect::<String>().replace("\r\n", "\n");
    let text = normal.trim_matches(|c: char| c.is_whitespace());
    if text.chars().count() > DESCRIPTION_MAX_CHARS {
        return Err("too_long");
    }
    let clean = text
        .chars()
        .all(|c| (!c.is_control() || c == '\n') && !is_bidi_control(c));
    if !clean || text.contains("\n\n\n") {
        return Err("invalid");
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_rules() {
        assert_eq!(
            clean_name("  Ink Collective "),
            Ok("Ink Collective".to_owned())
        );
        assert_eq!(clean_name("Şiir Atölyesi"), Ok("Şiir Atölyesi".to_owned()));
        assert_eq!(
            clean_name("O'Brien-Club_2"),
            Ok("O'Brien-Club_2".to_owned())
        );
        assert_eq!(clean_name("ab"), Err("too_short"));
        assert_eq!(clean_name(&"a".repeat(41)), Err("too_long"));
        for bad in [
            "two  spaces",
            "line\nbreak",
            "at@sign",
            "see http://x",
            "visit www.x",
            "tab\there",
            "a\u{202E}b",
        ] {
            assert_eq!(clean_name(bad), Err("crew_name_invalid"), "{bad:?}");
        }
        assert_eq!(
            clean_name(&"x".repeat(NAME_RAW_MAX_BYTES + 1)),
            Err("too_long")
        );
    }

    #[test]
    fn descriptions_keep_line_breaks_only() {
        assert_eq!(clean_description("a\r\nb"), Ok("a\nb".to_owned()));
        assert_eq!(clean_description(""), Ok(String::new()));
        assert_eq!(clean_description(&"x".repeat(501)), Err("too_long"));
        assert_eq!(clean_description("a\u{0007}b"), Err("invalid"));
        assert_eq!(clean_description("a\u{2067}b"), Err("invalid"));
        assert_eq!(clean_description("a\n\n\n\nb"), Err("invalid"));
    }

    #[test]
    fn imitation_is_refused_after_folding() {
        for tag in ["mod", "m0d", "dox", "vip", "b0t", "r00t", "teAm", "nu11"] {
            assert!(tag_reserved(tag, &[]), "{tag}");
        }
        for tag in ["ink", "zz9", "moda", "docs"] {
            assert!(!tag_reserved(tag, &[]), "{tag}");
        }
        for name in [
            "The Doxland Team",
            "d0xland fans",
            "D.O.X.L.A.N.D",
            "official club",
            "Elite Writers",
            "Admіn Room",
            "staff_room",
            "R1CH kids",
            "Dóxland Fans",
            "the m\u{0301}od squad",
            "İnk Staff",
        ] {
            assert!(name_reserved(name, &[]), "{name}");
        }
        for name in [
            "Ink Collective",
            "Moderate Poets",
            "Teamwork Lovers",
            "Richter Scale",
        ] {
            assert!(!name_reserved(name, &[]), "{name}");
        }
        for text in ["i0nagi]p-1\u{309}\u{489}.v-", "Ǆ\u{301}x", "ﬁrn\u{0338}"] {
            let folded = skeleton(text);
            assert_eq!(skeleton(&folded), folded, "{text:?}");
        }
        let extra = vec!["inkers".to_owned()];
        assert!(tag_reserved("lnkers", &extra) || name_reserved("The 1nkers", &extra));
    }
}
