use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const REVIEWED: [&str; 21] = [
    "Curve25519PublicKey",
    "Curve25519PublicKey::from_bytes",
    "megolm::GroupSession",
    "megolm::GroupSession::new",
    "megolm::GroupSessionPickle",
    "megolm::InboundGroupSession",
    "megolm::InboundGroupSessionPickle",
    "megolm::MegolmMessage",
    "megolm::SessionConfig",
    "megolm::SessionConfig::version_1",
    "megolm::SessionKey",
    "megolm::SessionKey::from_bytes",
    "olm::Account",
    "olm::AccountPickle",
    "olm::OlmMessage",
    "olm::OlmMessage::Normal",
    "olm::OlmMessage::PreKey",
    "olm::Session",
    "olm::Session::from_pickle",
    "olm::SessionConfig",
    "olm::SessionPickle",
];
const UNREACHABLE: [&str; 6] = [
    "ecies",
    "hpke",
    "sas",
    "hazmat",
    "pk_encryption",
    "PkDecryption",
];
const MANIFEST_LINE: &str = "vodozemac = { version = \"=0.11.2\", default-features = false }";
const WASM_FEATURE: &str =
    "wasm = [\"client\", \"dep:wasm-bindgen\", \"getrandom/wasm_js\", \"vodozemac/wasm_js\"]";

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && path
                .file_name()
                .is_some_and(|name| name != "vodozemac_scope.rs")
        {
            out.push(path);
        }
    }
}

fn segment(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .unwrap_or(text.len());
    &text[..end]
}

fn paths(text: &str, found: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(at) = rest.find("vodozemac::") {
        rest = &rest[at + "vodozemac::".len()..];
        let prefix = segment(rest);
        let after = &rest[prefix.len()..];
        if let Some(group) = after.strip_prefix('{') {
            let close = group.find('}').unwrap_or(group.len());
            for item in group[..close].split(',') {
                let item = item.trim();
                if !item.is_empty() {
                    found.insert(format!("{prefix}{item}"));
                }
            }
        } else {
            found.insert(prefix.trim_end_matches(':').to_owned());
        }
    }
}

#[test]
fn every_vodozemac_path_is_in_the_reviewed_scope() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in ["src", "examples", "tests"] {
        sources(&root.join(dir), &mut files);
    }
    assert!(files.len() > 20);
    let mut found = BTreeSet::new();
    for file in &files {
        paths(
            &std::fs::read_to_string(file).unwrap_or_default(),
            &mut found,
        );
    }
    let reviewed: BTreeSet<String> = REVIEWED.iter().map(|path| (*path).to_owned()).collect();
    assert_eq!(
        found, reviewed,
        "the vodozemac paths changed; review them first"
    );
    for path in &found {
        assert!(
            UNREACHABLE
                .iter()
                .all(|module| !path.split("::").any(|part| part == *module)),
            "{path}"
        );
    }
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    assert!(manifest.lines().any(|line| line.trim() == MANIFEST_LINE));
    assert!(manifest.lines().any(|line| line.trim() == WASM_FEATURE));
    assert_eq!(manifest.matches("vodozemac").count(), 2);
}
