use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use doxland_intel::{Block, Kind, View};
use serde_json::Value;

use crate::common::run;

const WINDOW: usize = 200;
const BASE: u64 = 0x0100_0000_01b3;
const LICENCES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "CC0-1.0",
    "CC-BY-4.0",
    "Unlicense",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn collapsed(path: &Path) -> Vec<u8> {
    let text = fs::read_to_string(path).unwrap();
    let mut out = Vec::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(b' ');
            space = false;
        }
        let mut buffer = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
    out
}

fn windows(bytes: &[u8]) -> Vec<(u64, usize)> {
    if bytes.len() < WINDOW {
        return Vec::new();
    }
    let top = (1..WINDOW).fold(1u64, |power, _| power.wrapping_mul(BASE));
    let mut hash = bytes[..WINDOW].iter().fold(0u64, |h, b| {
        h.wrapping_mul(BASE).wrapping_add(u64::from(*b))
    });
    let mut out = vec![(hash, 0)];
    for start in 1..=bytes.len() - WINDOW {
        hash = hash
            .wrapping_sub(u64::from(bytes[start - 1]).wrapping_mul(top))
            .wrapping_mul(BASE)
            .wrapping_add(u64::from(bytes[start + WINDOW - 1]));
        out.push((hash, start));
    }
    out
}

#[test]
fn no_training_file_shares_a_window_with_the_development_corpus() {
    let mut dev = Vec::new();
    files(&root().join("corpus/dev"), &mut dev);
    let dev: Vec<(PathBuf, Vec<u8>)> = dev
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .map(|p| {
            let bytes = collapsed(&p);
            (p, bytes)
        })
        .collect();
    let mut seen: HashMap<u64, (usize, usize)> = HashMap::new();
    for (index, (_, bytes)) in dev.iter().enumerate() {
        for (hash, start) in windows(bytes) {
            seen.entry(hash).or_insert((index, start));
        }
    }
    let mut train = Vec::new();
    files(&root().join("train"), &mut train);
    let mut shared = Vec::new();
    for path in train
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
    {
        let bytes = collapsed(path);
        for (hash, start) in windows(&bytes) {
            if let Some(&(index, other)) = seen.get(&hash)
                && bytes[start..start + WINDOW] == dev[index].1[other..other + WINDOW]
            {
                shared.push(format!(
                    "{} shares text with {}",
                    path.display(),
                    dev[index].0.display()
                ));
                break;
            }
        }
    }
    assert!(shared.is_empty(), "{}", shared.join("\n"));
}

#[test]
fn every_training_file_has_an_allowed_source() {
    let train = root().join("train");
    let sources: Value =
        serde_json::from_str(&fs::read_to_string(train.join("SOURCES.json")).unwrap()).unwrap();
    let listed: BTreeMap<String, Value> = sources["files"]
        .as_object()
        .unwrap()
        .clone()
        .into_iter()
        .collect();
    let mut found = Vec::new();
    files(&train, &mut found);
    let found: Vec<String> = found
        .iter()
        .map(|p| {
            p.strip_prefix(&train)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|p| p != "SOURCES.json")
        .collect();
    assert_eq!(found, listed.keys().cloned().collect::<Vec<_>>());
    for (file, source) in &listed {
        let ok = source == "agent"
            || source.as_object().is_some_and(|o| {
                o.len() == 2
                    && o.get("license")
                        .and_then(Value::as_str)
                        .is_some_and(|l| LICENCES.contains(&l))
                    && o.get("origin")
                        .and_then(Value::as_str)
                        .is_some_and(|u| u.starts_with("https://"))
            });
        assert!(ok, "{file}");
    }
}

#[test]
fn every_locale_has_enough_original_prose() {
    for lang in doxland_intel::Lang::ALL
        .iter()
        .filter(|l| **l != doxland_intel::Lang::Und)
    {
        let dir = root().join("train/text").join(lang.as_str());
        let mut texts = Vec::new();
        files(&dir, &mut texts);
        let bytes: usize = texts
            .iter()
            .map(|p| usize::try_from(fs::metadata(p).unwrap().len()).unwrap())
            .sum();
        assert!(bytes >= 8_192, "{} holds {bytes} bytes", lang.as_str());
        assert!(
            root()
                .join("train/lang-seed")
                .join(format!("{}.txt", lang.as_str()))
                .is_file()
        );
    }
    for language in doxland_intel::languages().iter().filter(|l| l.id != "text") {
        let mut samples = Vec::new();
        files(&root().join("train/code").join(language.id), &mut samples);
        assert!(samples.len() >= 5, "{}", language.id);
    }
}

#[test]
fn code_like_prose_from_the_negative_set_stays_text() {
    let mut negatives = Vec::new();
    files(&root().join("train/negative"), &mut negatives);
    assert!(!negatives.is_empty());
    for path in negatives {
        let content = fs::read_to_string(&path).unwrap();
        let document = run(&content, "", View::Auto);
        assert_eq!(document.kind, Kind::Text, "{}", path.display());
        assert!(
            !document.blocks.iter().any(|b| matches!(b, Block::Code(_))),
            "{}",
            path.display()
        );
    }
}
