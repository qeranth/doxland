use doxland_e2e::{COMMENT_ARMOR_MAX_CHARS, COMMENT_ARMOR_MIN_CHARS, dearmor, parse_comment};
use doxland_store::PasteMeta;

use super::{
    E2eObject, ENCRYPTED_COMMENT_REQUIRED, ENVELOPE_REVISION, FieldErrors, INVALID_ENVELOPE,
    refuse, stored,
};
use crate::crypto::is_b64url;

pub const COMMENTS_MAX: i64 = 10_000;

const ARMOR_PREFIX: &str = "RFhFMg";

pub fn comments_sealed(paste: &PasteMeta) -> bool {
    paste.encrypted && paste.revision_e2e.is_some()
}

pub fn check_comment(paste: &PasteMeta, body: &str) -> Result<(), FieldErrors> {
    if super::protected(paste) && !comments_sealed(paste) {
        return Err(refuse("body", ENCRYPTED_COMMENT_REQUIRED));
    }
    Target {
        encrypted: paste.encrypted,
        stored: paste.revision_e2e.as_ref(),
    }
    .check(body)
}

#[derive(Debug, Clone, Copy)]
struct Target<'a> {
    encrypted: bool,
    stored: Option<&'a E2eObject>,
}

impl Target<'_> {
    fn check(&self, body: &str) -> Result<(), FieldErrors> {
        let Some(object) = self.stored.filter(|_| self.encrypted) else {
            return Ok(());
        };
        let current = stored(object).ok_or_else(|| refuse("body", INVALID_ENVELOPE))?;
        if !body.starts_with(ARMOR_PREFIX) || !is_b64url(body) {
            return Err(refuse("body", ENCRYPTED_COMMENT_REQUIRED));
        }
        if !(COMMENT_ARMOR_MIN_CHARS..=COMMENT_ARMOR_MAX_CHARS).contains(&body.len()) {
            return Err(refuse("body", INVALID_ENVELOPE));
        }
        let bytes = dearmor(body).map_err(|_| refuse("body", INVALID_ENVELOPE))?;
        let comment = parse_comment(&bytes).map_err(|_| refuse("body", INVALID_ENVELOPE))?;
        if comment.header.paste_envelope_id == current.id {
            Ok(())
        } else {
            Err(refuse("body", ENVELOPE_REVISION))
        }
    }
}

#[cfg(test)]
mod tests {
    use doxland_e2e::{COMMENT_MAX_CHARS, armor};
    use serde_json::Value;

    use super::super::fixtures::{key, non_canonical, seal};
    use super::super::{E2eObject, check_envelope};
    use super::*;

    fn object_for(envelope: &[u8]) -> E2eObject {
        check_envelope(&armor(envelope))
            .unwrap_or_else(|_| unreachable!())
            .object()
    }

    fn target(object: &E2eObject) -> Target<'_> {
        Target {
            encrypted: true,
            stored: Some(object),
        }
    }

    #[test]
    fn sealed_comments_bound_to_the_current_revision_pass() {
        let paste = key(1);
        let envelope = seal(&paste, "body", None, 2);
        let object = object_for(&envelope);
        for text in ["x", "a longer comment\nwith two lines"] {
            let comment = paste
                .seal_comment(&envelope, text, [7; 12])
                .unwrap_or_default();
            assert_eq!(target(&object).check(&armor(&comment)), Ok(()));
        }
        let longest = paste
            .seal_comment(&envelope, &"\u{1F600}".repeat(COMMENT_MAX_CHARS), [8; 12])
            .unwrap_or_default();
        let text = armor(&longest);
        assert_eq!(text.len(), COMMENT_ARMOR_MAX_CHARS);
        assert_eq!(target(&object).check(&text), Ok(()));
    }

    #[test]
    fn comments_on_another_revision_ask_for_a_reload() {
        let paste = key(1);
        let first = seal(&paste, "v0", None, 2);
        let second = seal(&paste, "v1", Some(&first), 3);
        let comment = paste
            .seal_comment(&first, "old", [7; 12])
            .unwrap_or_default();
        assert_eq!(
            target(&object_for(&second)).check(&armor(&comment)),
            Err(vec![("body", ENVELOPE_REVISION)])
        );
    }

    #[test]
    fn plaintext_comments_on_sealed_pastes_are_refused() {
        let object = object_for(&seal(&key(1), "body", None, 2));
        for body in [
            "",
            "nice paste",
            "RFhFMg but with spaces",
            "abc\n",
            "RFhFMg==",
        ] {
            assert_eq!(
                target(&object).check(body),
                Err(vec![("body", ENCRYPTED_COMMENT_REQUIRED)]),
                "{body}"
            );
        }
    }

    #[test]
    fn malformed_envelopes_are_invalid() {
        let paste = key(1);
        let envelope = seal(&paste, "body", None, 2);
        let object = object_for(&envelope);
        let comment = armor(
            &paste
                .seal_comment(&envelope, "hello", [7; 12])
                .unwrap_or_default(),
        );
        let cases = [
            armor(&envelope),
            comment[..COMMENT_ARMOR_MIN_CHARS - 1].to_owned(),
            format!("{comment}AAAA"),
            non_canonical(&comment),
            "RFhFMgIC".repeat(1385),
        ];
        for case in cases {
            assert_eq!(
                target(&object).check(&case),
                Err(vec![("body", INVALID_ENVELOPE)]),
                "{}",
                &case[..case.len().min(24)]
            );
        }
        let mut broken = object.clone();
        broken.insert("v".to_owned(), Value::from(3));
        assert_eq!(
            target(&broken).check(&comment),
            Err(vec![("body", INVALID_ENVELOPE)])
        );
    }

    #[test]
    fn plain_and_v1_pastes_keep_plaintext_comments() {
        let plain = Target {
            encrypted: false,
            stored: None,
        };
        assert_eq!(plain.check("hello"), Ok(()));
        let v1 = Target {
            encrypted: true,
            stored: None,
        };
        assert_eq!(v1.check("hello"), Ok(()));
        let object = object_for(&seal(&key(1), "body", None, 2));
        let inconsistent = Target {
            encrypted: false,
            stored: Some(&object),
        };
        assert_eq!(inconsistent.check("hello"), Ok(()));
    }
}
