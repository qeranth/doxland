use core::fmt;

use zeroize::Zeroizing;

use crate::comment::{OpenedComment, open_comment_with};
use crate::encoding::{decode_bounded, encode_secret, read_array};
use crate::error::Error;
use crate::format::{Id, parse_comment, parse_paste};
use crate::kdf::ct_eq;
use crate::limits::{
    ID_LEN, KEY_LEN, KIND_COMMENT, KIND_PASTE, REVIEW_COMMENT_LEN, REVIEW_MAGIC, REVIEW_PASTE_LEN,
    armored_len,
};
use crate::paste::{OpenedPaste, PasteKey, ReadKeys, open_with};

const KEYS_AT: usize = 5 + ID_LEN;

pub struct ReviewToken {
    bytes: Zeroizing<Vec<u8>>,
    kind: u8,
    target: Id,
    keys: Vec<Zeroizing<[u8; KEY_LEN]>>,
}

impl fmt::Debug for ReviewToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReviewToken(..)")
    }
}

impl ReviewToken {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let bytes = decode_bounded(text, armored_len(REVIEW_PASTE_LEN)).ok_or(Error::Link)?;
        Self::from_bytes(bytes)
    }

    pub(crate) fn from_bytes(bytes: Zeroizing<Vec<u8>>) -> Result<Self, Error> {
        let expected = match bytes.get(4) {
            Some(&KIND_PASTE) => REVIEW_PASTE_LEN,
            Some(&KIND_COMMENT) => REVIEW_COMMENT_LEN,
            Some(&crate::photo::KIND_PHOTO_REVIEW) => crate::photo::REVIEW_PHOTO_LEN,
            _ => return Err(Error::Link),
        };
        if bytes.len() != expected || bytes.get(..4) != Some(REVIEW_MAGIC.as_slice()) {
            return Err(Error::Link);
        }
        Self::split(bytes).ok_or(Error::Link)
    }

    fn split(bytes: Zeroizing<Vec<u8>>) -> Option<Self> {
        let kind = *bytes.get(4)?;
        let target = read_array(&bytes, 5).ok()?;
        let count = bytes.len().checked_sub(KEYS_AT)? / KEY_LEN;
        if KEYS_AT + count * KEY_LEN != bytes.len() || count == 0 {
            return None;
        }
        let keys = (0..count)
            .map(|index| read_array(&bytes, KEYS_AT + index * KEY_LEN).map(Zeroizing::new))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        Some(Self {
            bytes,
            kind,
            target,
            keys,
        })
    }

    pub fn encode(&self) -> Zeroizing<String> {
        encode_secret(&self.bytes)
    }

    pub fn is_paste(&self) -> bool {
        self.kind == KIND_PASTE
    }

    pub fn kind(&self) -> u8 {
        self.kind
    }

    pub fn target(&self) -> Id {
        self.target
    }

    pub(crate) fn key(&self, index: usize) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
        self.keys.get(index).cloned().ok_or(Error::Link)
    }

    pub(crate) fn build(kind: u8, target: &Id, keys: &[&[u8; KEY_LEN]]) -> Self {
        let mut bytes = Zeroizing::new(Vec::with_capacity(REVIEW_PASTE_LEN));
        bytes.extend_from_slice(&REVIEW_MAGIC);
        bytes.push(kind);
        bytes.extend_from_slice(target);
        for key in keys {
            bytes.extend_from_slice(key.as_slice());
        }
        Self {
            bytes,
            kind,
            target: *target,
            keys: keys.iter().map(|key| Zeroizing::new(**key)).collect(),
        }
    }
}

impl PasteKey {
    pub fn review_token(&self, envelope: &[u8]) -> Result<ReviewToken, Error> {
        let parsed = parse_paste(envelope)?;
        let keys = self.authenticate(&parsed)?;
        open_with(&parsed, &keys.read)?;
        Ok(ReviewToken::build(
            KIND_PASTE,
            &parsed.id(),
            &[&keys.read.title, &keys.read.meta, &keys.read.content],
        ))
    }

    pub fn comment_review_token(&self, comment: &[u8]) -> Result<ReviewToken, Error> {
        let opened = self.open_comment(comment)?;
        let keys = self.comment_keys()?;
        Ok(ReviewToken::build(KIND_COMMENT, &opened.id, &[&keys.text]))
    }
}

pub fn review_paste(token: &ReviewToken, envelope: &[u8]) -> Result<OpenedPaste, Error> {
    if !token.is_paste() {
        return Err(Error::Link);
    }
    let parsed = parse_paste(envelope)?;
    if !ct_eq(&parsed.id(), &token.target()) {
        return Err(Error::Decrypt);
    }
    let keys = ReadKeys {
        title: token.key(0)?,
        meta: token.key(1)?,
        content: token.key(2)?,
    };
    open_with(&parsed, &keys)
}

pub fn review_comment(token: &ReviewToken, comment: &[u8]) -> Result<OpenedComment, Error> {
    if token.kind() != KIND_COMMENT {
        return Err(Error::Link);
    }
    let parsed = parse_comment(comment)?;
    if !ct_eq(&parsed.id(), &token.target()) {
        return Err(Error::Decrypt);
    }
    open_comment_with(&parsed, &*token.key(0)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kdf::{ArgonParams, MasterKey, Mode, Passphrase};
    use crate::paste::{EnvelopeRandom, PasteInput, Protection};

    fn input() -> PasteInput<'static> {
        PasteInput {
            content: "reported text",
            title: "t",
            syntax: "text",
            expires_at: 1,
            burn_after_read: false,
        }
    }

    fn random(byte: u8) -> EnvelopeRandom {
        EnvelopeRandom {
            envelope_salt: [byte; 32],
            nonce_prefix: [byte; 7],
        }
    }

    #[test]
    fn review_tokens_hold_exactly_their_keys() {
        let comment = ReviewToken::build(KIND_COMMENT, &[7; 32], &[&[8; 32]]);
        assert_eq!(comment.target(), [7; 32]);
        assert_eq!(comment.key(0).map(|key| *key), Ok([8; 32]));
        assert_eq!(comment.key(1).err(), Some(Error::Link));
        let reparsed = ReviewToken::parse(&comment.encode()).unwrap();
        assert_eq!(reparsed.kind(), KIND_COMMENT);
        assert_eq!(reparsed.key(0).map(|key| *key), Ok([8; 32]));
        assert!(ReviewToken::parse("AAAA").is_err());
        let paste = ReviewToken::build(KIND_PASTE, &[1; 32], &[&[2; 32], &[3; 32], &[4; 32]]);
        assert!(paste.is_paste());
        assert_eq!(paste.key(2).map(|key| *key), Ok([4; 32]));
        assert_eq!(paste.key(3).err(), Some(Error::Link));
    }

    #[test]
    fn review_tokens_open_only_their_target_and_never_carry_the_passphrase() {
        let master = MasterKey::new(Zeroizing::new([1; 32]));
        let pass = Passphrase::new("second factor").unwrap();
        let params = ArgonParams::new(Mode::KeyPassphrase, 32_768, 2).unwrap();
        let paste =
            PasteKey::create(&Protection::KeyPassphrase(&master, &pass, params), [2; 32]).unwrap();
        let first = paste.seal(&input(), None, &random(3)).unwrap();
        let second = paste.seal(&input(), Some(&first), &random(4)).unwrap();
        let token = paste.review_token(&first).unwrap();
        let text = token.encode();
        assert_eq!(text.len(), 178);
        assert!(!text.contains("second"));
        let parsed = ReviewToken::parse(&text).unwrap();
        let opened = review_paste(&parsed, &first).unwrap();
        assert_eq!(opened.content.as_str(), "reported text");
        assert_eq!(review_paste(&parsed, &second).err(), Some(Error::Decrypt));
        let mut tampered = first.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert_eq!(review_paste(&parsed, &tampered).err(), Some(Error::Decrypt));

        let comment = paste.seal_comment(&second, "look", [9; 12]).unwrap();
        let comment_token = paste.comment_review_token(&comment).unwrap();
        let comment_text = comment_token.encode();
        assert_eq!(comment_text.len(), 92);
        let parsed_comment = ReviewToken::parse(&comment_text).unwrap();
        assert_eq!(
            review_comment(&parsed_comment, &comment).map(|c| c.text.to_string()),
            Ok("look".to_owned())
        );
        assert_eq!(review_comment(&parsed, &comment).err(), Some(Error::Link));
        assert_eq!(
            review_paste(&parsed_comment, &first).err(),
            Some(Error::Link)
        );
    }

    #[test]
    fn review_token_parsing_is_strict() {
        assert!(ReviewToken::parse("").is_err());
        assert!(ReviewToken::parse("RFhSMgM").is_err());
        let mut bytes = REVIEW_MAGIC.to_vec();
        bytes.push(KIND_PASTE);
        bytes.extend_from_slice(&[0; REVIEW_PASTE_LEN - 5]);
        let good = crate::encoding::encode(&bytes);
        assert!(ReviewToken::parse(&good).is_ok());
        bytes.push(0);
        assert!(ReviewToken::parse(&crate::encoding::encode(&bytes)).is_err());
        assert!(ReviewToken::parse(&format!("{good}=")).is_err());
        assert_eq!(
            format!("{:?}", ReviewToken::parse(&good).unwrap()),
            "ReviewToken(..)"
        );
    }
}
