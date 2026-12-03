use super::table::{K, LANGS};

pub fn keyword_sets() -> Vec<Vec<String>> {
    LANGS
        .iter()
        .map(|lang| {
            let mut words: Vec<String> = lang
                .features
                .iter()
                .filter(|f| {
                    f.weight > 0
                        && matches!(f.kind, K::W | K::Wi)
                        && !f.pat.is_empty()
                        && f.pat
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .map(|f| f.pat.to_ascii_lowercase())
                .collect();
            words.sort();
            words.dedup();
            words
        })
        .collect()
}
