use doxland_e2e::{dearmor, parse_paste, v1};
use doxland_store::PasteMeta;

use super::{
    E2eObject, ENVELOPE_CHAIN, ENVELOPE_VERSION, EnvelopeInfo, FieldErrors, INVALID,
    INVALID_ENVELOPE, MAX_HEADER_REVISION, check_envelope, stored,
};

pub fn check_revision(
    base: &PasteMeta,
    base_envelope: &str,
    envelope: &EnvelopeInfo,
    raw: &str,
    e2e: Option<&E2eObject>,
) -> Result<Option<E2eObject>, FieldErrors> {
    let chained = Base {
        encrypted: base.encrypted,
        revision: base.revision,
        stored: base.revision_e2e.as_ref(),
        envelope: base_envelope,
    }
    .follows(envelope, raw);
    let mut errors = FieldErrors::new();
    if e2e.is_some() {
        errors.push(("e2e", INVALID));
    }
    if let Err(code) = chained {
        errors.push(("content", code));
    }
    if errors.is_empty() {
        Ok(Some(envelope.object()))
    } else {
        Err(errors)
    }
}

#[derive(Debug, Clone, Copy)]
struct Base<'a> {
    encrypted: bool,
    revision: i32,
    stored: Option<&'a E2eObject>,
    envelope: &'a str,
}

impl Base<'_> {
    fn follows(&self, next: &EnvelopeInfo, raw: &str) -> Result<(), &'static str> {
        if !self.encrypted || v1::is_v1(self.envelope) {
            return Err(ENVELOPE_VERSION);
        }
        let recorded = stored(self.stored.ok_or(ENVELOPE_VERSION)?).ok_or(ENVELOPE_CHAIN)?;
        let bytes = dearmor(self.envelope).map_err(|_| ENVELOPE_VERSION)?;
        let previous = parse_paste(&bytes).map_err(|_| ENVELOPE_VERSION)?;
        let previous_id = previous.id();
        if previous_id != recorded.id || previous.header.mode != recorded.mode {
            return Err(ENVELOPE_CHAIN);
        }
        let expected = previous
            .header
            .revision
            .checked_add(1)
            .ok_or(ENVELOPE_CHAIN)?;
        if u32::try_from(self.revision) != Ok(expected) {
            return Err(ENVELOPE_CHAIN);
        }
        if check_envelope(raw).ok().as_ref() != Some(next) {
            return Err(INVALID_ENVELOPE);
        }
        let linked = next.context == previous.header.context()
            && next.revision == expected
            && next.revision <= MAX_HEADER_REVISION
            && next.parent == previous_id
            && next.envelope_salt != previous.header.envelope_salt;
        if linked { Ok(()) } else { Err(ENVELOPE_CHAIN) }
    }
}

#[cfg(test)]
mod tests {
    use doxland_e2e::{PasteKey, Protection, armor, envelope_id};
    use serde_json::Value;

    use super::super::fixtures::{armored, key, passphrase_key, random, seal};
    use super::super::{E2eObject, EnvelopeInfo, check_create, stored};
    use super::*;

    struct Chain {
        key: PasteKey,
        envelopes: Vec<Vec<u8>>,
        objects: Vec<E2eObject>,
    }

    impl Chain {
        fn new(key: PasteKey) -> Self {
            let first = seal(&key, "revision one", None, 1);
            let info = info_of(&armor(&first));
            let object = check_create(&info, None)
                .unwrap_or_default()
                .unwrap_or_default();
            Self {
                key,
                envelopes: vec![first],
                objects: vec![object],
            }
        }

        fn base(&self) -> (String, Base<'_>) {
            let last = self.envelopes.len() - 1;
            (
                armor(&self.envelopes[last]),
                Base {
                    encrypted: true,
                    revision: i32::try_from(self.envelopes.len()).unwrap_or(i32::MAX),
                    stored: Some(&self.objects[last]),
                    envelope: "",
                },
            )
        }

        fn next(&self, seed: u8) -> Vec<u8> {
            let last = &self.envelopes[self.envelopes.len() - 1];
            seal(&self.key, "next", Some(last), seed)
        }

        fn check(&self, next: &[u8]) -> Result<(), &'static str> {
            let (text, base) = self.base();
            let raw = armor(next);
            let info = info_of(&raw);
            Base {
                envelope: &text,
                ..base
            }
            .follows(&info, &raw)
        }

        fn push(&mut self, next: Vec<u8>) {
            let info = info_of(&armor(&next));
            self.objects.push(info.object());
            self.envelopes.push(next);
        }
    }

    fn info_of(raw: &str) -> EnvelopeInfo {
        check_envelope(raw).unwrap_or_else(|_| unreachable!())
    }

    #[test]
    fn honest_edits_extend_the_chain() {
        let mut chain = Chain::new(key(1));
        for seed in 2..8 {
            let next = chain.next(seed);
            assert_eq!(chain.check(&next), Ok(()), "edit {seed}");
            chain.push(next);
        }
        let mut protected = Chain::new(passphrase_key(3));
        let next = protected.next(9);
        assert_eq!(protected.check(&next), Ok(()));
        protected.push(next);
        assert_eq!(protected.envelopes.len(), 2);
    }

    #[test]
    fn foreign_stale_replayed_or_forked_envelopes_are_refused() {
        let mut chain = Chain::new(key(1));
        let second = chain.next(2);
        chain.push(second.clone());
        assert_eq!(chain.check(&second), Err(ENVELOPE_CHAIN), "replay");
        let first = chain.envelopes[0].clone();
        let stale = seal(&chain.key, "stale", Some(&first), 3);
        assert_eq!(chain.check(&stale), Err(ENVELOPE_CHAIN), "stale base");
        let root = seal(&chain.key, "root again", None, 4);
        assert_eq!(chain.check(&root), Err(ENVELOPE_CHAIN), "new root");
        let other = Chain::new(key(9));
        let foreign = other.next(5);
        assert_eq!(chain.check(&foreign), Err(ENVELOPE_CHAIN), "other paste");
        let same_salt = chain
            .key
            .seal(
                &doxland_e2e::PasteInput {
                    content: "same salt",
                    title: "",
                    syntax: "text",
                    expires_at: 0,
                    burn_after_read: false,
                },
                Some(&chain.envelopes[1]),
                &random(2),
            )
            .unwrap_or_default();
        assert_eq!(chain.check(&same_salt), Err(ENVELOPE_CHAIN), "salt reuse");
        let master = doxland_e2e::MasterKey::new(zeroize::Zeroizing::new([1; 32]));
        let Ok(rekeyed) = PasteKey::create(&Protection::Key(&master), [0x24; 32]) else {
            unreachable!()
        };
        let foreign_context = seal(&rekeyed, "x", None, 6);
        assert_eq!(chain.check(&foreign_context), Err(ENVELOPE_CHAIN));
    }

    #[test]
    fn the_stored_base_must_be_a_consistent_v2_revision() {
        let chain = Chain::new(key(1));
        let next = chain.next(2);
        let raw = armor(&next);
        let info = info_of(&raw);
        let (text, base) = chain.base();
        let base = Base {
            envelope: &text,
            ..base
        };
        assert_eq!(
            Base {
                encrypted: false,
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_VERSION)
        );
        assert_eq!(
            Base {
                stored: None,
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_VERSION)
        );
        let v1 = r#"{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}"#;
        assert_eq!(
            Base {
                envelope: v1,
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_VERSION)
        );
        assert_eq!(
            Base {
                envelope: "garbage",
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_VERSION)
        );
        let mut wrong_id = chain.objects[0].clone();
        wrong_id.insert(
            "id".to_owned(),
            Value::String(crate::crypto::b64url(&[1; 32])),
        );
        assert_eq!(
            Base {
                stored: Some(&wrong_id),
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_CHAIN)
        );
        let mut wrong_mode = chain.objects[0].clone();
        wrong_mode.insert(
            "mode".to_owned(),
            Value::String("key_passphrase".to_owned()),
        );
        assert_eq!(
            Base {
                stored: Some(&wrong_mode),
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_CHAIN)
        );
        let mut malformed = chain.objects[0].clone();
        malformed.insert("v".to_owned(), Value::from(1));
        assert_eq!(
            Base {
                stored: Some(&malformed),
                ..base
            }
            .follows(&info, &raw),
            Err(ENVELOPE_CHAIN)
        );
        for revision in [0, 2, -1] {
            assert_eq!(
                Base { revision, ..base }.follows(&info, &raw),
                Err(ENVELOPE_CHAIN),
                "paste revision {revision}"
            );
        }
        assert_eq!(
            stored(&chain.objects[0]).map(|s| s.id),
            Some(envelope_id(&chain.envelopes[0]))
        );
    }

    #[test]
    fn the_info_must_describe_the_uploaded_text() {
        let chain = Chain::new(key(1));
        let next = chain.next(2);
        let raw = armor(&next);
        let other = armored(&chain.key, "different", Some(&chain.envelopes[0]), 3);
        let (text, base) = chain.base();
        let base = Base {
            envelope: &text,
            ..base
        };
        assert_eq!(base.follows(&info_of(&other), &raw), Err(INVALID_ENVELOPE));
        assert_eq!(
            base.follows(&info_of(&raw), "not armor"),
            Err(INVALID_ENVELOPE)
        );
        assert_eq!(base.follows(&info_of(&raw), &raw), Ok(()));
    }

    #[test]
    fn the_hundredth_revision_is_the_last() {
        let mut chain = Chain::new(key(4));
        for seed in 0..99u8 {
            let next = chain.next(seed.wrapping_mul(3).wrapping_add(11));
            assert_eq!(chain.check(&next), Ok(()), "edit to revision {}", seed + 2);
            chain.push(next);
        }
        assert_eq!(chain.envelopes.len(), 100);
        let beyond = chain.next(250);
        assert_eq!(chain.check(&beyond), Err(ENVELOPE_CHAIN));
    }
}
