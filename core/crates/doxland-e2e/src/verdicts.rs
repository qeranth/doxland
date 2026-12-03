use std::path::Path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::encoding::{armor, dearmor, encode};
use crate::error::Error;
use crate::format::{Envelope, validate_envelope};
use crate::fragment::{LinkSecret, parse_fragment};
use crate::kdf::{ArgonParams, MasterKey, Mode, Passphrase};
use crate::limits::{
    COMMENT_HEADER_LEN, KIND_COMMENT, KIND_PASTE, PASTE_FIXED_LEN, PASTE_HEADER_LEN, REVIEW_MAGIC,
};
use crate::paste::{EnvelopeRandom, PasteInput, PasteKey, Protection};
use crate::review::ReviewToken;
use crate::v1;

const ENVELOPE_CASES: usize = 1200;
const ARMOR_CASES: usize = 240;
const FRAGMENT_CASES: usize = 400;
const TOKEN_CASES: usize = 240;
const V1_CASES: usize = 240;
const V1_BASE: &str = r#"{"v":1,"kdf":"pbkdf2-sha256-600000","salt":"wMHCw8TFxsfIycrLzM3Ozw","iv":"4OHi4-Tl5ufo6err","ct":"MbPWQGAVigR4jp_8qEQ_m_0YPOfWWMUhuVeynfb6FZbkRLXrnBGv8Q"}"#;

struct Stream {
    label: &'static str,
    counter: u64,
    pool: Vec<u8>,
}

impl Stream {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            counter: 0,
            pool: Vec::new(),
        }
    }

    fn byte(&mut self) -> u8 {
        if self.pool.is_empty() {
            let mut hasher = Sha256::new();
            hasher.update(b"doxland-e2e-v2 verdicts\0");
            hasher.update(self.label.as_bytes());
            hasher.update(self.counter.to_be_bytes());
            self.counter += 1;
            self.pool = hasher.finalize().to_vec();
        }
        self.pool.pop().unwrap_or(0)
    }

    fn below(&mut self, n: usize) -> usize {
        let value = u32::from_be_bytes([self.byte(), self.byte(), self.byte(), self.byte()]);
        usize::try_from(value).unwrap_or(0) % n.max(1)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

struct Bases {
    names: [&'static str; 3],
    envelopes: [Vec<u8>; 3],
    token_texts: [String; 2],
}

fn bases() -> Result<Bases, Error> {
    let master = MasterKey::new(Zeroizing::new([0x11; 32]));
    let key = PasteKey::create(&Protection::Key(&master), [0x22; 32])?;
    let input = PasteInput {
        content: "verdict corpus",
        title: "base",
        syntax: "text",
        expires_at: 0,
        burn_after_read: false,
    };
    let random = EnvelopeRandom {
        envelope_salt: [0x33; 32],
        nonce_prefix: [0x44; 7],
    };
    let paste = key.seal(&input, None, &random)?;
    let passphrase = Passphrase::new("verdict corpus passphrase")?;
    let params = ArgonParams::new(Mode::KeyPassphrase, 32_768, 2)?;
    let protected_key = PasteKey::create(
        &Protection::KeyPassphrase(&master, &passphrase, params),
        [0x55; 32],
    )?;
    let protected = protected_key.seal(&input, None, &random)?;
    let comment = key.seal_comment(&paste, "verdict comment", [0x66; 12])?;
    let paste_token = key.review_token(&paste)?.encode().to_string();
    let comment_token = key.comment_review_token(&comment)?.encode().to_string();
    Ok(Bases {
        names: ["paste", "protected", "comment"],
        envelopes: [paste, protected, comment],
        token_texts: [paste_token, comment_token],
    })
}

fn envelope_verdict(bytes: &[u8]) -> String {
    match validate_envelope(bytes) {
        Ok(Envelope::Paste(_)) => "paste".to_owned(),
        Ok(Envelope::Comment(_)) => "comment".to_owned(),
        Err(invalid) => invalid.code().to_owned(),
    }
}

enum Op {
    Flip {
        at: usize,
        bit: usize,
    },
    Splice {
        at: usize,
        delete: usize,
        insert: Vec<u8>,
    },
}

impl Op {
    fn apply(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        match self {
            Self::Flip { at, bit } => out[*at] ^= 1 << bit,
            Self::Splice { at, delete, insert } => {
                out.splice(*at..*at + *delete, insert.iter().copied());
            }
        }
        out
    }

    fn json(&self) -> Value {
        match self {
            Self::Flip { at, bit } => json!({"op": "flip", "at": at, "bit": bit}),
            Self::Splice { at, delete, insert } => {
                json!({"op": "splice", "at": at, "delete": delete, "insert_hex": hex(insert)})
            }
        }
    }
}

fn mutation(stream: &mut Stream, len: usize) -> Op {
    let hot = [
        0usize, 4, 5, 6, 7, 11, 12, 13, 45, 49, 81, 113, 120, 124, 125, 129, 161, 166, 694, 699,
        779, 784, 6, 38, 50, 54, 59, 91, 96,
    ];
    let zero_fills: [(usize, usize); 6] =
        [(13, 32), (81, 32), (113, 7), (6, 32), (38, 12), (49, 32)];
    let at = if stream.below(3) == 0 {
        stream.below(len)
    } else {
        (*stream.pick(&hot)).min(len.saturating_sub(1))
    };
    match stream.below(7) {
        0 | 1 => Op::Flip {
            at,
            bit: stream.below(8),
        },
        2 => Op::Splice {
            at,
            delete: stream.below(len - at + 1).min(64),
            insert: Vec::new(),
        },
        3 => {
            let words: [[u8; 4]; 8] = [
                [0, 0, 0, 0],
                [0xff, 0xff, 0xff, 0xff],
                [0, 0, 0x10, 0],
                [0, 0, 0x11, 0],
                [0, 0, 0x01, 0],
                [0, 0, 0, 0x20],
                [0, 0x20, 0, 0],
                [0, 0, 0x80, 0],
            ];
            Op::Splice {
                at,
                delete: 4.min(len - at),
                insert: stream.pick(&words).to_vec(),
            }
        }
        4 => {
            let count = stream.below(9);
            Op::Splice {
                at,
                delete: 0,
                insert: stream.bytes(count),
            }
        }
        5 => {
            let value = *stream.pick(&[0u8, 1, 2, 3, 4, 5, 0xff]);
            Op::Splice {
                at,
                delete: 1.min(len - at),
                insert: vec![value],
            }
        }
        _ => {
            let (start, width) = *stream.pick(&zero_fills);
            let start = start.min(len.saturating_sub(1));
            let delete = width.min(len - start);
            Op::Splice {
                at: start,
                delete,
                insert: vec![0; delete],
            }
        }
    }
}

fn envelope_cases(bases: &Bases) -> Vec<Value> {
    let mut stream = Stream::new("envelopes");
    let mut cases = Vec::with_capacity(ENVELOPE_CASES);
    for _ in 0..ENVELOPE_CASES {
        let which = stream.below(3);
        let mut bytes = bases.envelopes[which].clone();
        let count = 1 + stream.below(3);
        let mut ops = Vec::with_capacity(count);
        for _ in 0..count {
            if bytes.is_empty() {
                break;
            }
            let op = mutation(&mut stream, bytes.len());
            bytes = op.apply(&bytes);
            ops.push(op.json());
        }
        cases.push(json!({
            "base": bases.names[which],
            "ops": ops,
            "verdict": envelope_verdict(&bytes),
        }));
    }
    cases
}

fn text_op(stream: &mut Stream, text: &str, alphabet: &[&str]) -> (usize, usize, String) {
    let mut at = stream.below(text.len() + 1);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let mut delete = stream.below(4).min(text.len() - at);
    while !text.is_char_boundary(at + delete) {
        delete += 1;
    }
    (at, delete, (*stream.pick(alphabet)).to_owned())
}

fn text_splice(stream: &mut Stream, text: &str, alphabet: &[&str]) -> String {
    let (at, delete, insert) = text_op(stream, text, alphabet);
    format!("{}{}{}", &text[..at], insert, &text[at + delete..])
}

fn armor_cases(bases: &Bases) -> Vec<Value> {
    let mut stream = Stream::new("armor");
    let base = armor(&bases.envelopes[2]);
    let alphabet = [
        "", "=", "==", "+", "/", " ", "\n", "\r\n", "A", "B", "AA", "-", "_", "\u{00e9}", "%",
    ];
    (0..ARMOR_CASES)
        .map(|_| {
            let mut text = base.clone();
            let mut ops = Vec::new();
            for _ in 0..=stream.below(2) {
                let (at, delete, insert) = text_op(&mut stream, &text, &alphabet);
                text = format!("{}{}{}", &text[..at], insert, &text[at + delete..]);
                ops.push(json!({"at": at, "delete": delete, "insert": insert}));
            }
            let verdict = match dearmor(&text) {
                Ok(bytes) => format!("ok:{}", envelope_verdict(&bytes)),
                Err(invalid) => invalid.code().to_owned(),
            };
            json!({"ops": ops, "verdict": verdict})
        })
        .collect()
}

fn fragment_verdict(text: &str) -> String {
    match parse_fragment(text) {
        Ok(fragment) => {
            let kind = match fragment.secret {
                None => "none",
                Some(LinkSecret::V1(_)) => "v1",
                Some(LinkSecret::Key(_)) => "key",
                Some(LinkSecret::Passphrase(_)) => "passphrase",
            };
            match fragment.pin {
                Some(pin) => format!("{kind}+{}", encode(&pin)),
                None => kind.to_owned(),
            }
        }
        Err(error) => error.code().to_owned(),
    }
}

fn fragment_cases() -> Vec<Value> {
    let mut stream = Stream::new("fragments");
    let key = encode(&[0x5a; 32]);
    let anchor = encode(&[0xa5; 16]);
    let pin = encode(&[0x3c; 32]);
    let items = [
        format!("k2={key}"),
        format!("k={key}"),
        format!("p2={anchor}"),
        format!("h2={pin}"),
        format!("k2={}", &key[..42]),
        format!("k2={key}A"),
        format!("p2={}", &anchor[..21]),
        format!("h2={}=", &pin[..42]),
        format!("k2=+{}", &key[1..]),
        "k2".to_owned(),
        "k2=".to_owned(),
        "p2".to_owned(),
        "h2".to_owned(),
        "L12".to_owned(),
        "L12-L20".to_owned(),
        String::new(),
        "x=1".to_owned(),
        "K2=abc".to_owned(),
        "k3=1".to_owned(),
        "=".to_owned(),
    ];
    (0..FRAGMENT_CASES)
        .map(|_| {
            let count = 1 + stream.below(4);
            let parts: Vec<&str> = (0..count)
                .map(|_| {
                    if stream.below(3) == 0 {
                        stream.pick(&items).as_str()
                    } else {
                        stream.pick(&items[..4]).as_str()
                    }
                })
                .collect();
            let mut text = parts.join("&");
            if stream.below(4) == 0 {
                text.insert(0, '#');
            }
            json!({"text": text, "verdict": fragment_verdict(&text)})
        })
        .collect()
}

fn token_cases(bases: &Bases) -> Vec<Value> {
    let mut stream = Stream::new("tokens");
    let mut magic = REVIEW_MAGIC.to_vec();
    magic.push(KIND_PASTE);
    let mut wrong_kind = REVIEW_MAGIC.to_vec();
    wrong_kind.push(3);
    let mut short_comment = REVIEW_MAGIC.to_vec();
    short_comment.push(KIND_COMMENT);
    let alphabet = ["", "A", "=", "+", "/", " ", "-", "_", "AA", "\n"];
    let extra = [
        encode(&magic),
        encode(&wrong_kind),
        encode(&short_comment),
        encode(&[0; 133]),
    ];
    (0..TOKEN_CASES)
        .map(|_| {
            let mut text = match stream.below(5) {
                0 => stream.pick(&extra).clone(),
                1 | 2 => bases.token_texts[0].clone(),
                _ => bases.token_texts[1].clone(),
            };
            if stream.below(5) != 0 {
                text = text_splice(&mut stream, &text, &alphabet);
            }
            let verdict = match ReviewToken::parse(&text) {
                Ok(token) if token.is_paste() => "paste".to_owned(),
                Ok(_) => "comment".to_owned(),
                Err(error) => error.code().to_owned(),
            };
            json!({"text": text, "verdict": verdict})
        })
        .collect()
}

fn v1_cases() -> Vec<Value> {
    let mut stream = Stream::new("v1");
    let alphabet = [
        "", " ", "\"", ",", "{", "}", "=", "A", "B", "+", "none", "\\n", "\u{00e9}", ":1", "x",
    ];
    (0..V1_CASES)
        .map(|_| {
            let mut text = V1_BASE.to_owned();
            if stream.below(6) == 0 {
                text = text.replacen("pbkdf2-sha256-600000", "none", 1);
            }
            for _ in 0..=stream.below(2) {
                text = text_splice(&mut stream, &text, &alphabet);
            }
            let verdict = match v1::validate(&text) {
                Ok(()) => "ok".to_owned(),
                Err(invalid) => invalid.code().to_owned(),
            };
            json!({"text": text, "verdict": verdict})
        })
        .collect()
}

pub fn generate() -> Result<Value, Error> {
    let bases = bases()?;
    Ok(json!({
        "description": "Verdicts of the Rust reference (core/crates/doxland-e2e) on deterministic mutations, for the parsers of every other implementation. envelopes: apply ops (flip xors byte at with 1 << bit; splice replaces delete bytes at at with insert_hex) in order to the base envelope, then validate_envelope gives paste, comment or the error code. armor: apply the text ops (replace delete bytes at at with insert) in order to the armored comment base, then dearmor gives ok:<validate verdict> or the error code. fragments: parse_fragment gives the secret kind (none, v1, key, passphrase) with +<pin> when pinned, or link. tokens: ReviewToken::parse gives paste, comment or link. v1: v1::validate gives ok or the error code. Generated by cargo run --release --features vectors --example verdicts.",
        "bases": {
            "paste": armor(&bases.envelopes[0]),
            "protected": armor(&bases.envelopes[1]),
            "comment": armor(&bases.envelopes[2]),
        },
        "layout": {
            "paste_header_len": PASTE_HEADER_LEN,
            "paste_fixed_len": PASTE_FIXED_LEN,
            "comment_header_len": COMMENT_HEADER_LEN,
        },
        "envelopes": envelope_cases(&bases),
        "armor": armor_cases(&bases),
        "fragments": fragment_cases(),
        "tokens": token_cases(&bases),
        "v1": v1_cases(),
    }))
}

pub fn render() -> Result<String, Box<dyn std::error::Error>> {
    let value = generate()?;
    let mut out = String::from("{\n");
    let keys = [
        "description",
        "bases",
        "layout",
        "envelopes",
        "armor",
        "fragments",
        "tokens",
        "v1",
    ];
    for (index, key) in keys.iter().enumerate() {
        out.push_str("  ");
        out.push_str(&serde_json::to_string(key)?);
        out.push_str(": ");
        match &value[key] {
            Value::Array(items) => {
                out.push_str("[\n");
                for (position, item) in items.iter().enumerate() {
                    out.push_str("    ");
                    out.push_str(&serde_json::to_string(item)?);
                    out.push_str(if position + 1 == items.len() {
                        "\n"
                    } else {
                        ",\n"
                    });
                }
                out.push_str("  ]");
            }
            other => out.push_str(&serde_json::to_string(other)?),
        }
        out.push_str(if index + 1 == keys.len() { "\n" } else { ",\n" });
    }
    out.push_str("}\n");
    Ok(out)
}

pub fn write(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::write(path, render()?)?;
    Ok(())
}
