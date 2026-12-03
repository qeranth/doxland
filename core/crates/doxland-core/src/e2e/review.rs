use doxland_e2e::{
    REVIEW_COMMENT_LEN, REVIEW_PASTE_LEN, ReviewToken, armored_len, dearmor, envelope_id,
};

use super::{E2eObject, FieldErrors, INVALID, refuse, stored};

#[derive(Debug, Clone, Copy)]
pub enum ReviewTarget<'a> {
    Paste(&'a [&'a E2eObject]),
    Comment(Option<&'a str>),
}

pub fn check_review_token(raw: &str, target: ReviewTarget<'_>) -> Result<ReviewToken, FieldErrors> {
    let invalid = || refuse("review_token", INVALID);
    if raw.len() != armored_len(REVIEW_PASTE_LEN) && raw.len() != armored_len(REVIEW_COMMENT_LEN) {
        return Err(invalid());
    }
    let token = ReviewToken::parse(raw).map_err(|_| invalid())?;
    let target_id = token.target();
    let bound = match target {
        ReviewTarget::Paste(revisions) => {
            token.is_paste()
                && revisions
                    .iter()
                    .filter_map(|object| stored(object))
                    .any(|revision| revision.id == target_id)
        }
        ReviewTarget::Comment(envelope) => {
            !token.is_paste()
                && envelope
                    .and_then(|text| dearmor(text).ok())
                    .is_some_and(|bytes| envelope_id(&bytes) == target_id)
        }
    };
    if bound { Ok(token) } else { Err(invalid()) }
}

#[cfg(test)]
mod tests {
    use doxland_e2e::armor;

    use super::super::fixtures::{key, non_canonical, seal};
    use super::super::{check_create, check_envelope};
    use super::*;

    fn object_for(envelope: &[u8]) -> E2eObject {
        let info = check_envelope(&armor(envelope)).unwrap_or_else(|_| unreachable!());
        check_create(&info, None)
            .unwrap_or_default()
            .unwrap_or_default()
    }

    #[test]
    fn paste_tokens_must_name_a_live_revision_of_the_reported_paste() {
        let paste = key(1);
        let first = seal(&paste, "v0", None, 2);
        let second = seal(&paste, "v1", Some(&first), 3);
        let first_object = object_for(&first);
        let second_object = object_for(&second);
        let token = paste
            .review_token(&first)
            .unwrap_or_else(|_| unreachable!());
        let text = token.encode();
        assert!(
            check_review_token(&text, ReviewTarget::Paste(&[&second_object, &first_object]))
                .is_ok()
        );
        assert_eq!(
            check_review_token(&text, ReviewTarget::Paste(&[&second_object])).err(),
            Some(vec![("review_token", INVALID)])
        );
        assert!(check_review_token(&text, ReviewTarget::Paste(&[])).is_err());
        assert!(check_review_token(&text, ReviewTarget::Comment(Some(&armor(&first)))).is_err());
        let other = key(9);
        let foreign = seal(&other, "other", None, 4);
        let foreign_token = other
            .review_token(&foreign)
            .unwrap_or_else(|_| unreachable!());
        assert!(
            check_review_token(
                &foreign_token.encode(),
                ReviewTarget::Paste(&[&first_object])
            )
            .is_err()
        );
    }

    #[test]
    fn comment_tokens_must_name_the_reported_comment() {
        let paste = key(1);
        let envelope = seal(&paste, "body", None, 2);
        let comment = paste
            .seal_comment(&envelope, "reported", [5; 12])
            .unwrap_or_default();
        let other_comment = paste
            .seal_comment(&envelope, "another", [6; 12])
            .unwrap_or_default();
        let token = paste
            .comment_review_token(&comment)
            .unwrap_or_else(|_| unreachable!());
        let text = token.encode();
        assert!(check_review_token(&text, ReviewTarget::Comment(Some(&armor(&comment)))).is_ok());
        for target in [
            ReviewTarget::Comment(Some(&armor(&other_comment))),
            ReviewTarget::Comment(None),
            ReviewTarget::Comment(Some("plaintext comment")),
            ReviewTarget::Paste(&[&object_for(&envelope)]),
        ] {
            assert_eq!(
                check_review_token(&text, target).err(),
                Some(vec![("review_token", INVALID)])
            );
        }
    }

    #[test]
    fn malformed_tokens_are_invalid() {
        let paste = key(1);
        let envelope = seal(&paste, "body", None, 2);
        let object = object_for(&envelope);
        let encoded = paste
            .review_token(&envelope)
            .unwrap_or_else(|_| unreachable!())
            .encode();
        let text = encoded.as_str();
        let mut foreign_alphabet = text.to_owned();
        foreign_alphabet.replace_range(10..11, "/");
        for bad in [
            String::new(),
            format!("{}=", &text[..177]),
            format!("{text}A"),
            text[..177].to_owned(),
            foreign_alphabet,
            non_canonical(text),
            "A".repeat(178),
            "A".repeat(92),
        ] {
            assert!(
                check_review_token(&bad, ReviewTarget::Paste(&[&object])).is_err(),
                "{bad}"
            );
        }
    }
}
