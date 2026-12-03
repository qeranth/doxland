#![allow(dead_code, clippy::print_stdout, clippy::print_stderr)]

#[path = "../src/model/codec.rs"]
mod codec;
#[path = "../src/model/grams.rs"]
mod grams;
#[path = "../src/model/tokens.rs"]
mod tokens;

#[path = "../src/detect/keywords.rs"]
mod keywords;
#[path = "../src/detect/table.rs"]
mod table;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use doxland_intel::{Lang, Script};

const TRIGRAMS_PER_LOCALE: usize = 1_500;
const WORDS_PER_LOCALE: usize = 150;
const CODE_TOKENS_MAX: usize = 1_000_000;
const WORD_CHARS_MAX: usize = 24;
const GROUPS: &[(Script, &[Lang])] = &[
    (
        Script::Latn,
        &[
            Lang::Cs,
            Lang::De,
            Lang::En,
            Lang::Es,
            Lang::Fil,
            Lang::Fr,
            Lang::Id,
            Lang::It,
            Lang::Ms,
            Lang::Nl,
            Lang::Pl,
            Lang::PtBr,
            Lang::Ro,
            Lang::Sw,
            Lang::Tr,
            Lang::Vi,
        ],
    ),
    (Script::Cyrl, &[Lang::Ru, Lang::Uk]),
    (Script::Arab, &[Lang::Ar, Lang::Fa, Lang::Ur]),
];

type Result<T> = std::result::Result<T, String>;

fn log2_q3(value: u64) -> u32 {
    if value == 0 {
        return 0;
    }
    let whole = value.ilog2();
    let mut y: u128 = if whole <= 61 {
        u128::from(value) << (61 - whole)
    } else {
        u128::from(value) >> (whole - 61)
    };
    let mut result = whole << 3;
    for bit in (0..3).rev() {
        y = (y * y) >> 61;
        if y >= 1 << 62 {
            y >>= 1;
            result |= 1 << bit;
        }
    }
    result
}

fn wrap(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(codec::HEADER_LEN + body.len());
    out.extend_from_slice(codec::MAGIC);
    out.extend_from_slice(&codec::VERSION.to_le_bytes());
    out.push(kind);
    out.push(0);
    out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&codec::fnv1a(body).to_le_bytes());
    out.extend_from_slice(body);
    out
}

#[derive(Debug, Default)]
struct Sample {
    trigrams: Vec<u32>,
    words: Vec<u32>,
}

fn push_trigram(c: char, window: &mut [char; 3], trigrams: &mut Vec<u32>) {
    *window = [window[1], window[2], c];
    if window[1] != ' ' {
        trigrams.push(grams::trigram_hash(*window));
    }
}

fn end_word(word: &mut String, window: &mut [char; 3], sample: &mut Sample) {
    push_trigram(' ', window, &mut sample.trigrams);
    if word.chars().count() <= WORD_CHARS_MAX {
        sample.words.push(grams::word_hash(word));
    }
    word.clear();
}

fn sample(text: &str) -> Sample {
    let mut sample = Sample::default();
    let mut window = [' ', ' ', ' '];
    let mut word = String::new();
    let mut previous_letter = false;
    for c in text.chars() {
        if c.is_alphabetic() {
            for lower in c.to_lowercase() {
                push_trigram(lower, &mut window, &mut sample.trigrams);
                word.push(lower);
            }
            previous_letter = true;
        } else if previous_letter {
            end_word(&mut word, &mut window, &mut sample);
            previous_letter = false;
        }
    }
    if previous_letter {
        end_word(&mut word, &mut window, &mut sample);
    }
    sample
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn sorted_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(files);
    };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn index_of<T: PartialEq>(all: &[T], value: &T) -> Result<u8> {
    all.iter()
        .position(|v| v == value)
        .and_then(|at| u8::try_from(at).ok())
        .ok_or_else(|| "value outside its closed list".to_owned())
}

fn cost(total: u64, distinct: u64, count: u64) -> u8 {
    let top = log2_q3(total + distinct);
    let here = log2_q3(count + 1);
    u8::try_from(top.saturating_sub(here).clamp(1, 255)).unwrap_or(255)
}

fn floor(total: u64, distinct: u64) -> u8 {
    u8::try_from(log2_q3(total + distinct).clamp(1, 255)).unwrap_or(255)
}

struct LocaleCounts {
    trigrams: BTreeMap<u32, u64>,
    words: BTreeMap<u32, u64>,
}

fn locale_text(train: &Path, lang: Lang) -> Result<String> {
    let mut text = read(
        &train
            .join("lang-seed")
            .join(format!("{}.txt", lang.as_str())),
    )?;
    for file in sorted_files(&train.join("text").join(lang.as_str()))? {
        text.push('\n');
        text.push_str(&read(&file)?);
    }
    Ok(text)
}

fn count_locale(text: &str) -> LocaleCounts {
    let sample = sample(text);
    let mut trigrams = BTreeMap::new();
    for key in sample.trigrams {
        *trigrams.entry(key).or_insert(0u64) += 1;
    }
    let mut words = BTreeMap::new();
    for key in sample.words {
        *words.entry(key).or_insert(0u64) += 1;
    }
    LocaleCounts { trigrams, words }
}

fn top_keys(counts: &BTreeMap<u32, u64>, limit: usize) -> Vec<u32> {
    let mut ranked: Vec<(u64, u32)> = counts.iter().map(|(k, c)| (*c, *k)).collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.into_iter().take(limit).map(|(_, k)| k).collect()
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn lang_model(train: &Path) -> Result<Vec<u8>> {
    let mut counts: BTreeMap<u8, LocaleCounts> = BTreeMap::new();
    for lang in Lang::ALL.iter().filter(|l| **l != Lang::Und) {
        counts.insert(
            index_of(Lang::ALL, lang)?,
            count_locale(&locale_text(train, *lang)?),
        );
    }
    let mut body = Vec::new();
    body.push(u8::try_from(GROUPS.len()).map_err(|e| e.to_string())?);
    for (script, members) in GROUPS {
        body.push(index_of(Script::ALL, script)?);
        body.push(u8::try_from(members.len()).map_err(|e| e.to_string())?);
        let mut indexes = Vec::new();
        for member in *members {
            indexes.push(index_of(Lang::ALL, member)?);
        }
        body.extend_from_slice(&indexes);
        let mut union: Vec<u32> = Vec::new();
        let mut totals = Vec::new();
        for index in &indexes {
            let locale = &counts[index];
            let total: u64 = locale.trigrams.values().sum();
            let distinct = u64::try_from(locale.trigrams.len()).map_err(|e| e.to_string())?;
            totals.push((total, distinct));
            body.push(floor(total, distinct));
            union.extend(top_keys(&locale.trigrams, TRIGRAMS_PER_LOCALE));
        }
        union.sort_unstable();
        union.dedup();
        push_u32(
            &mut body,
            u32::try_from(union.len()).map_err(|e| e.to_string())?,
        );
        for key in &union {
            push_u32(&mut body, *key);
        }
        for key in &union {
            for (slot, index) in indexes.iter().enumerate() {
                let (total, distinct) = totals[slot];
                let value = counts[index].trigrams.get(key).copied().unwrap_or(0);
                body.push(if value == 0 {
                    0
                } else {
                    cost(total, distinct, value)
                });
            }
        }
    }
    let mut masks: BTreeMap<u32, u32> = BTreeMap::new();
    for (index, locale) in &counts {
        for key in top_keys(&locale.words, WORDS_PER_LOCALE) {
            *masks.entry(key).or_insert(0) |= 1 << index;
        }
    }
    push_u32(
        &mut body,
        u32::try_from(masks.len()).map_err(|e| e.to_string())?,
    );
    for key in masks.keys() {
        push_u32(&mut body, *key);
    }
    for mask in masks.values() {
        push_u32(&mut body, *mask);
    }
    Ok(wrap(codec::KIND_LANG, &body))
}

fn is_keyword(keywords: &[String], word: &str) -> bool {
    keywords
        .binary_search_by(|known| {
            known
                .bytes()
                .cmp(word.bytes().map(|b| b.to_ascii_lowercase()))
        })
        .is_ok()
}

fn token_table(texts: &[String], keywords: &[String]) -> (u8, Vec<(u32, u8)>) {
    let mut counts: BTreeMap<u32, u64> = BTreeMap::new();
    for text in texts {
        let mut tokens = tokens::Tokens::new(CODE_TOKENS_MAX);
        tokens.run(text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)));
        let mut words = tokens.words.iter();
        let classes: Vec<u8> = tokens
            .classes
            .iter()
            .map(|class| {
                if *class == tokens::IDENT
                    && words.next().is_some_and(|word| is_keyword(keywords, word))
                {
                    tokens::KEYWORD
                } else {
                    *class
                }
            })
            .collect();
        for window in classes.windows(3) {
            *counts
                .entry(tokens::key([window[0], window[1], window[2]]))
                .or_insert(0) += 1;
        }
    }
    let total: u64 = counts.values().sum();
    let distinct = u64::try_from(counts.len()).unwrap_or(0);
    let entries = counts
        .iter()
        .map(|(key, count)| (*key, cost(total, distinct, *count)))
        .collect();
    (floor(total, distinct), entries)
}

fn push_table(body: &mut Vec<u8>, table: &(u8, Vec<(u32, u8)>)) -> Result<()> {
    body.push(table.0);
    push_u32(
        body,
        u32::try_from(table.1.len()).map_err(|e| e.to_string())?,
    );
    for (key, _) in &table.1 {
        push_u32(body, *key);
    }
    for (_, cost) in &table.1 {
        body.push(*cost);
    }
    Ok(())
}

fn code_model(train: &Path) -> Result<Vec<u8>> {
    let keyword_sets = keywords::keyword_sets();
    let mut body = vec![tokens::CLASSES];
    body.push(u8::try_from(table::LANGS.len()).map_err(|e| e.to_string())?);
    for (at, lang) in table::LANGS.iter().enumerate() {
        let files = sorted_files(&train.join("code").join(lang.id))?;
        if files.len() < 5 {
            return Err(format!(
                "train/code/{} needs at least 5 samples, found {}",
                lang.id,
                files.len()
            ));
        }
        let texts: Vec<String> = files.iter().map(|f| read(f)).collect::<Result<_>>()?;
        push_table(&mut body, &token_table(&texts, &keyword_sets[at]))?;
    }
    Ok(wrap(codec::KIND_CODE, &body))
}

fn php_strings(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut at = 0;
    while let Some(found) = source[at..].find("=>") {
        at += found + 2;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let Some(&quote) = bytes.get(at) else {
            break;
        };
        if quote != b'\'' && quote != b'"' {
            continue;
        }
        at += 1;
        let mut value = String::new();
        let mut chars = source[at..].char_indices();
        let mut end = None;
        while let Some((offset, c)) = chars.next() {
            if c == '\\' {
                if let Some((_, next)) = chars.next() {
                    value.push(if quote == b'"' && next == 'n' {
                        ' '
                    } else {
                        next
                    });
                }
                continue;
            }
            if c == char::from(quote) {
                end = Some(at + offset + 1);
                break;
            }
            value.push(c);
        }
        let Some(end) = end else {
            break;
        };
        at = end;
        out.push(value);
    }
    out
}

fn technical(word: &str) -> bool {
    let core = word.trim_matches(|c: char| !c.is_alphanumeric());
    word.contains([
        '_', '/', '\\', '{', '}', '<', '>', '=', '@', '$', '#', '`', '|',
    ]) || core.contains('.')
        || core.starts_with(':')
        || word.starts_with(':')
        || (core.chars().any(|c| c.is_ascii_digit()) && core.chars().any(char::is_alphabetic))
}

fn clean_value(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in value.split('|') {
        let part = part.trim_start_matches(|c: char| {
            c == '{'
                || c == '['
                || c.is_ascii_digit()
                || c == ','
                || c == '*'
                || c == '}'
                || c == ']'
        });
        let mut kept = Vec::new();
        let mut in_label = false;
        for word in part.split_whitespace() {
            if word.starts_with('[') {
                in_label = true;
            }
            let skip = in_label || technical(word);
            if word.ends_with(']') {
                in_label = false;
            }
            if !skip {
                kept.push(word);
            }
        }
        let line = kept.join(" ");
        let letters = line.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= 4 && (kept.len() >= 2 || letters >= 6) {
            out.push(line);
        }
    }
    out
}

fn extract_lang_seed(repo: &Path, train: &Path) -> Result<()> {
    let out_dir = train.join("lang-seed");
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    for lang in Lang::ALL.iter().filter(|l| **l != Lang::Und) {
        let dir = repo.join("web/lang").join(lang.as_str());
        let mut lines: Vec<String> = Vec::new();
        for file in sorted_files(&dir)? {
            if file.extension().and_then(|e| e.to_str()) != Some("php") {
                continue;
            }
            for value in php_strings(&read(&file)?) {
                lines.extend(clean_value(&value));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        lines.retain(|line| seen.insert(line.clone()));
        let mut text = lines.join("\n");
        text.push('\n');
        fs::write(out_dir.join(format!("{}.txt", lang.as_str())), text)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = crate_dir();
    let train = root.join("train");
    if args.first().map(String::as_str) == Some("--extract-lang-seed") {
        let repo = root.join("../../..");
        return extract_lang_seed(&repo, &train);
    }
    let out = match args.as_slice() {
        [] => root.join("src/model/data"),
        [flag, dir] if flag == "--out" => PathBuf::from(dir),
        _ => return Err("usage: train [--out DIR] | --extract-lang-seed".to_owned()),
    };
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let lang = lang_model(&train)?;
    let code = code_model(&train)?;
    fs::write(out.join("lang.bin"), lang).map_err(|e| e.to_string())?;
    fs::write(out.join("code.bin"), code).map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("train: {message}");
            ExitCode::FAILURE
        }
    }
}
