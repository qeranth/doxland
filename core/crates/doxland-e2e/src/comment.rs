use core::fmt;

use zeroize::Zeroizing;

use crate::encoding::is_zero;
use crate::error::{Error, InputError, Invalid};
use crate::format::{
    CommentEnvelope, CommentHeader, Id, Label, parse_comment, parse_paste, push_field, record_aad,
};
use crate::kdf::{ct_eq, hmac};
use crate::limits::{COMMENT_FIXED_LEN, KEY_LEN, NONCE_LEN, TAG_COMMIT, TAG_TEXT};
use crate::paste::{PasteKey, open_record, seal_record};
use crate::records::{comment_record, parse_comment_record};
use crate::text::normalize_comment;

pub struct OpenedComment {
    pub id: Id,
    pub paste_envelope_id: Id,
    pub text: Zeroizing<String>,
}

impl fmt::Debug for OpenedComment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedComment").finish_non_exhaustive()
    }
}

pub(crate) struct CommentKeys {
    pub commit: Zeroizing<[u8; KEY_LEN]>,
    pub text: Zeroizing<[u8; KEY_LEN]>,
}

impl PasteKey {
    pub(crate) fn comment_keys(&self) -> Result<CommentKeys, Error> {
        let context = self.context();
        Ok(CommentKeys {
            commit: self.subkey(Label::CommentCommit, &context)?,
            text: self.subkey(Label::Comment, &context)?,
        })
    }

    pub fn seal_comment(
        &self,
        paste_envelope: &[u8],
        text: &str,
        nonce: [u8; NONCE_LEN],
    ) -> Result<Vec<u8>, Error> {
        let paste = parse_paste(paste_envelope)?;
        self.authenticate(&paste)?;
        let text = normalize_comment(text)?;
        let record = comment_record(&text).ok_or(Error::Input(InputError::Comment))?;
        self.seal_comment_record(paste.id(), nonce, &record)
    }

    pub(crate) fn seal_comment_record(
        &self,
        paste_envelope_id: Id,
        nonce: [u8; NONCE_LEN],
        record: &[u8],
    ) -> Result<Vec<u8>, Error> {
        if is_zero(&nonce) {
            return Err(Invalid::Random.into());
        }
        let header = CommentHeader {
            paste_envelope_id,
            nonce,
            body_len: u32::try_from(record.len()).map_err(|_| Error::Input(InputError::Comment))?,
        }
        .encode();
        let keys = self.comment_keys()?;
        let commit = hmac(&keys.commit, &[Label::Commit.tag(), &header])?;
        let sealed = seal_record(
            &keys.text,
            &nonce,
            &record_aad(Label::Comment, &header),
            record,
        )?;
        let mut out = Vec::with_capacity(COMMENT_FIXED_LEN + record.len());
        out.extend_from_slice(&header);
        push_field(&mut out, TAG_COMMIT, &commit);
        push_field(&mut out, TAG_TEXT, &sealed);
        parse_comment(&out)?;
        Ok(out)
    }

    pub fn open_comment(&self, comment: &[u8]) -> Result<OpenedComment, Error> {
        let parsed = parse_comment(comment)?;
        let keys = self.comment_keys()?;
        let expected = hmac(&keys.commit, &[Label::Commit.tag(), parsed.header_bytes()])?;
        if !ct_eq(&expected, parsed.commitment()) {
            return Err(Error::Decrypt);
        }
        open_comment_with(&parsed, &keys.text)
    }
}

pub(crate) fn open_comment_with(
    parsed: &CommentEnvelope<'_>,
    key: &[u8; KEY_LEN],
) -> Result<OpenedComment, Error> {
    let record = open_record(
        key,
        &parsed.header.nonce,
        &record_aad(Label::Comment, parsed.header_bytes()),
        parsed.text_ciphertext(),
    )?;
    let text = parse_comment_record(&record).ok_or(Error::Decrypt)?;
    Ok(OpenedComment {
        id: parsed.id(),
        paste_envelope_id: parsed.header.paste_envelope_id,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kdf::MasterKey;
    use crate::paste::{EnvelopeRandom, PasteInput, Protection};

    fn setup(byte: u8) -> (PasteKey, Vec<u8>) {
        let master = MasterKey::new(Zeroizing::new([byte; 32]));
        let paste = PasteKey::create(&Protection::Key(&master), [byte; 32]).unwrap();
        let envelope = paste
            .seal(
                &PasteInput {
                    content: "body",
                    title: "",
                    syntax: "text",
                    expires_at: 0,
                    burn_after_read: false,
                },
                None,
                &EnvelopeRandom {
                    envelope_salt: [byte; 32],
                    nonce_prefix: [byte; 7],
                },
            )
            .unwrap();
        (paste, envelope)
    }

    #[test]
    fn comments_round_trip_and_bind_the_revision() {
        let (paste, envelope) = setup(1);
        let comment = paste.seal_comment(&envelope, "  hello  ", [7; 12]).unwrap();
        assert_eq!(comment.len(), COMMENT_FIXED_LEN + 256);
        let opened = paste.open_comment(&comment).unwrap();
        assert_eq!(opened.text.as_str(), "hello");
        assert_eq!(
            opened.paste_envelope_id,
            parse_paste(&envelope).unwrap().id()
        );
        for index in 0..comment.len() {
            let mut flipped = comment.clone();
            flipped[index] ^= 0x10;
            assert!(paste.open_comment(&flipped).is_err(), "byte {index}");
        }
    }

    #[test]
    fn comments_do_not_move_between_pastes() {
        let (paste, envelope) = setup(1);
        let (other, other_envelope) = setup(2);
        let comment = paste.seal_comment(&envelope, "mine", [7; 12]).unwrap();
        assert_eq!(other.open_comment(&comment).err(), Some(Error::Decrypt));
        assert_eq!(
            paste.seal_comment(&other_envelope, "x", [7; 12]).err(),
            Some(Error::Decrypt)
        );
    }

    #[test]
    fn comment_inputs_are_validated() {
        let (paste, envelope) = setup(1);
        assert_eq!(
            paste.seal_comment(&envelope, " \n ", [7; 12]).err(),
            Some(Error::Input(InputError::Comment))
        );
        assert_eq!(
            paste.seal_comment(&envelope, "ok", [0; 12]).err(),
            Some(Error::Invalid(Invalid::Random))
        );
        assert!(
            paste
                .seal_comment(&envelope, &"\u{1F600}".repeat(2000), [7; 12])
                .is_ok()
        );
    }
}
