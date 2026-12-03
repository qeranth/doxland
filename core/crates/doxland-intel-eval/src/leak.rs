use std::fs;
use std::path::Path;

use crate::Failure;

pub const WINDOW: usize = 200;
pub const REFERENCE_FILE_BYTES_MAX: u64 = 16 * 1_048_576;
pub const REFERENCE_FILES_MAX: usize = 100_000;
const BASE: u64 = 0x0100_0000_01b3;

pub fn collapse(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(b' ');
            pending_space = false;
        }
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }
    out
}

fn power() -> u64 {
    let mut p = 1u64;
    for _ in 0..WINDOW {
        p = p.wrapping_mul(BASE);
    }
    p
}

pub fn window_hashes(data: &[u8], out: &mut Vec<u64>) {
    if data.len() < WINDOW {
        return;
    }
    let top = power();
    let mut h = 0u64;
    for (i, &b) in data.iter().enumerate() {
        h = h.wrapping_mul(BASE).wrapping_add(u64::from(b) + 1);
        if i >= WINDOW {
            h = h.wrapping_sub(top.wrapping_mul(u64::from(data[i - WINDOW]) + 1));
        }
        if i + 1 >= WINDOW {
            out.push(h);
        }
    }
}

#[derive(Debug, Default)]
pub struct Reference {
    texts: Vec<Vec<u8>>,
    hashes: Vec<u64>,
    pub files: usize,
}

impl Reference {
    pub fn add_text(&mut self, text: &str) {
        let data = collapse(text);
        window_hashes(&data, &mut self.hashes);
        self.texts.push(data);
        self.files += 1;
    }

    pub fn add_dir(&mut self, dir: &Path) -> Result<(), Failure> {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let mut entries: Vec<_> = fs::read_dir(&d)
                .map_err(|e| Failure::new(format!("{}: {e}", d.display())))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .collect();
            entries.sort();
            for path in entries {
                let meta = fs::symlink_metadata(&path)
                    .map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file() && meta.len() <= REFERENCE_FILE_BYTES_MAX {
                    if self.files >= REFERENCE_FILES_MAX {
                        return Err(Failure::new("too many reference files for the leak check"));
                    }
                    let bytes = fs::read(&path)
                        .map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
                    self.add_text(&String::from_utf8_lossy(&bytes));
                }
            }
        }
        Ok(())
    }

    pub fn finish(&mut self) {
        self.hashes.sort_unstable();
        self.hashes.dedup();
    }

    pub fn shares_window(&self, text: &str) -> bool {
        let data = collapse(text);
        let mut hashes = Vec::new();
        window_hashes(&data, &mut hashes);
        hashes.iter().enumerate().any(|(i, h)| {
            self.hashes.binary_search(h).is_ok() && self.contains(&data[i..i + WINDOW])
        })
    }

    fn contains(&self, needle: &[u8]) -> bool {
        self.texts
            .iter()
            .any(|t| t.windows(needle.len()).any(|w| w == needle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(stem: &str, n: usize) -> String {
        let mut out = String::new();
        for i in 0..n {
            out.push_str(stem);
            out.push_str(&i.to_string());
            out.push(' ');
        }
        out
    }

    #[test]
    fn collapses_whitespace() {
        assert_eq!(collapse("  a \t b\n\n c  "), b"a b c".to_vec());
        assert_eq!(collapse("x\u{3000}y"), b"x y".to_vec());
        assert!(collapse(" \n ").is_empty());
    }

    #[test]
    fn rolling_hash_matches_direct_hash() {
        let data: Vec<u8> = (0..450u32)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let mut rolled = Vec::new();
        window_hashes(&data, &mut rolled);
        assert_eq!(rolled.len(), data.len() - WINDOW + 1);
        for (i, h) in rolled.iter().enumerate() {
            let mut direct = Vec::new();
            window_hashes(&data[i..i + WINDOW], &mut direct);
            assert_eq!(direct, vec![*h]);
        }
    }

    #[test]
    fn finds_a_shared_window_across_whitespace_changes() {
        let base = words("word", 60);
        let mut r = Reference::default();
        r.add_text(&format!("intro line\n{base}\noutro"));
        r.finish();
        let reflowed = base.replace(' ', "\n   ");
        assert!(r.shares_window(&format!("other start {reflowed} other end")));
        assert!(!r.shares_window(&base[..150]));
        assert!(!r.shares_window(&"unrelated text ".repeat(40)));
    }
}
