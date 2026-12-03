use doxland_e2e::{SITE_ARMOR_MAX_CHARS, dearmor, parse_paste, v1};

use super::{
    E2eObject, ENVELOPE_CHAIN, ENVELOPE_VERSION, EnvelopeInfo, FieldErrors, INVALID,
    INVALID_ENVELOPE, VERSION,
};

pub fn check_envelope(raw: &str) -> Result<EnvelopeInfo, &'static str> {
    if v1::is_v1(raw) {
        return Err(ENVELOPE_VERSION);
    }
    if raw.len() > SITE_ARMOR_MAX_CHARS {
        return Err(INVALID_ENVELOPE);
    }
    let bytes = dearmor(raw).map_err(|_| INVALID_ENVELOPE)?;
    let envelope = parse_paste(&bytes).map_err(|_| INVALID_ENVELOPE)?;
    let header = envelope.header;
    Ok(EnvelopeInfo {
        version: VERSION,
        mode: header.mode,
        revision: header.revision,
        envelope_id: envelope.id(),
        parent: header.parent,
        context: header.context(),
        envelope_salt: header.envelope_salt,
        body_len: header.body_len,
    })
}

pub fn check_create(
    envelope: &EnvelopeInfo,
    e2e: Option<&E2eObject>,
) -> Result<Option<E2eObject>, FieldErrors> {
    let mut errors = FieldErrors::new();
    if e2e.is_some() {
        errors.push(("e2e", INVALID));
    }
    if envelope.version != VERSION {
        errors.push(("content", ENVELOPE_VERSION));
    } else if envelope.revision != 0 {
        errors.push(("content", ENVELOPE_CHAIN));
    }
    if errors.is_empty() {
        Ok(Some(envelope.object()))
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use doxland_e2e::{
        Mode, SITE_CONTENT_MAX_BYTES, armor, body_len, envelope_id, padme, parse_paste,
    };
    use serde_json::Value;

    use super::super::fixtures::{armored, key, non_canonical, passphrase_key, seal};
    use super::super::{E2eObject, stored};
    use super::*;

    #[test]
    fn a_new_envelope_yields_its_public_header() {
        let paste = key(1);
        let bytes = seal(&paste, "hello", None, 3);
        let info = check_envelope(&armor(&bytes));
        assert!(info.is_ok());
        let Ok(info) = info else { unreachable!() };
        assert_eq!(info.version, 2);
        assert_eq!(info.mode, Mode::Key);
        assert_eq!(info.revision, 0);
        assert_eq!(info.parent, [0; 32]);
        assert_eq!(info.envelope_id, envelope_id(&bytes));
        assert_eq!(info.body_len, 4096);
        assert_eq!(info.context, paste.context());
        let protected = check_envelope(&armored(&passphrase_key(2), "x", None, 4));
        assert_eq!(protected.map(|i| i.mode), Ok(Mode::KeyPassphrase));
    }

    #[test]
    fn v1_envelopes_are_refused_with_their_own_code() {
        let v1 = r#"{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}"#;
        assert_eq!(check_envelope(v1), Err(ENVELOPE_VERSION));
        assert_eq!(check_envelope("{"), Err(ENVELOPE_VERSION));
    }

    #[test]
    fn anything_but_one_canonical_paste_envelope_is_invalid() {
        let paste = key(1);
        let good = armored(&paste, "hello", None, 3);
        let comment = armor(
            &paste
                .seal_comment(&seal(&paste, "hello", None, 3), "hi", [9; 12])
                .unwrap_or_default(),
        );
        let padded = armored(&paste, &"x".repeat(4097), None, 4);
        assert!(check_envelope(&padded).is_ok());
        let mut foreign_alphabet = good.clone();
        foreign_alphabet.replace_range(10..11, "+");
        let cases = [
            String::new(),
            "plain text".to_owned(),
            format!("{good}="),
            format!("{good}\n"),
            format!(" {good}"),
            foreign_alphabet,
            good[..good.len() - 1].to_owned(),
            format!("{good}AAAA"),
            non_canonical(&padded),
            comment,
            "A".repeat(SITE_ARMOR_MAX_CHARS + 1),
        ];
        for case in cases {
            assert_eq!(
                check_envelope(&case),
                Err(INVALID_ENVELOPE),
                "{}",
                &case[..case.len().min(40)]
            );
        }
    }

    #[test]
    fn the_padded_size_limit_is_the_site_limit() {
        let paste = key(5);
        let largest = "a".repeat(SITE_CONTENT_MAX_BYTES);
        let fits = check_envelope(&armored(&paste, &largest, None, 6));
        assert_eq!(
            fits.map(|i| i.body_len),
            Ok(u32::try_from(SITE_CONTENT_MAX_BYTES).unwrap_or(u32::MAX))
        );
        let over = "a".repeat(SITE_CONTENT_MAX_BYTES + 1);
        let next = body_len(over.len());
        assert_eq!(padme(next), next);
        assert!(next > SITE_CONTENT_MAX_BYTES);
        let bytes = seal(&paste, &over, None, 7);
        assert!(parse_paste(&bytes).is_ok());
        assert_eq!(check_envelope(&armor(&bytes)), Err(INVALID_ENVELOPE));
    }

    #[test]
    fn creation_needs_a_root_envelope_and_no_client_object() {
        let paste = key(1);
        let first = seal(&paste, "v0", None, 3);
        let Ok(info) = check_envelope(&armor(&first)) else {
            unreachable!()
        };
        let stored_object = check_create(&info, None);
        assert!(stored_object.is_ok());
        let object = stored_object.unwrap_or_default().unwrap_or_default();
        assert_eq!(stored(&object).map(|s| s.id), Some(envelope_id(&first)));
        let mut client = E2eObject::new();
        client.insert("v".to_owned(), Value::from(2));
        assert_eq!(
            check_create(&info, Some(&client)),
            Err(vec![("e2e", INVALID)])
        );
        let second = seal(&paste, "v1", Some(&first), 4);
        let Ok(next) = check_envelope(&armor(&second)) else {
            unreachable!()
        };
        assert_eq!(
            check_create(&next, Some(&E2eObject::new())),
            Err(vec![("e2e", INVALID), ("content", ENVELOPE_CHAIN)])
        );
        let mut foreign = info;
        foreign.version = 1;
        assert_eq!(
            check_create(&foreign, None),
            Err(vec![("content", ENVELOPE_VERSION)])
        );
    }
}
