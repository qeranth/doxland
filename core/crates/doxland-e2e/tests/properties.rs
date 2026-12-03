#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::LazyLock;

use doxland_e2e::{
    BODY_MIN_LEN, COMMENT_MAX_CHARS, CONTENT_MAX_BYTES, Envelope, EnvelopeRandom, Error,
    LinkSecret, MasterKey, Opened, PasteInput, PasteKey, Protection, ReviewToken, Secret, armor,
    body_len, chunk_count, comment_body_len, dearmor, envelope_id, key_fragment, open_text, padme,
    parse_comment, parse_fragment, parse_paste, passphrase_fragment, review_comment, review_paste,
    validate_envelope,
};
use proptest::prelude::*;
use zeroize::Zeroizing;

const NOW: u64 = 1_800_000_000;

static KEY: LazyLock<PasteKey> = LazyLock::new(|| {
    let master = MasterKey::new(Zeroizing::new([0x42; 32]));
    PasteKey::create(&Protection::Key(&master), [0x24; 32]).unwrap()
});

fn random(seed: u8) -> EnvelopeRandom {
    EnvelopeRandom {
        envelope_salt: [seed | 1; 32],
        nonce_prefix: [seed | 2; 7],
    }
}

fn seal(content: &str, title: &str, seed: u8) -> Vec<u8> {
    KEY.seal(
        &PasteInput {
            content,
            title,
            syntax: "text",
            expires_at: 0,
            burn_after_read: false,
        },
        None,
        &random(seed),
    )
    .unwrap()
}

fn text_without_nul() -> impl Strategy<Value = String> {
    "[^\u{0}]{0,300}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn parsers_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = validate_envelope(&bytes);
        let _ = parse_paste(&bytes);
        let text = String::from_utf8_lossy(&bytes);
        let _ = dearmor(&text);
        let _ = parse_fragment(&text);
        let _ = ReviewToken::parse(&text);
        let _ = doxland_e2e::v1::validate(&text);
    }

    #[test]
    fn prefixed_garbage_never_validates(tail in proptest::collection::vec(any::<u8>(), 0..1024), kind in 1u8..=2) {
        let mut bytes = b"DXE2\x02".to_vec();
        bytes.push(kind);
        bytes.extend_from_slice(&tail);
        prop_assert!(validate_envelope(&bytes).is_err());
    }

    #[test]
    fn seal_open_round_trip(content in text_without_nul(), title in "[a-z ]{0,40}", seed in any::<u8>()) {
        let envelope = seal(&content, &title, seed);
        let opened = KEY.open(&envelope, NOW).unwrap();
        prop_assert_eq!(opened.content.as_str(), content.as_str());
        prop_assert_eq!(opened.title.as_str(), title.trim());
        prop_assert!(validate_envelope(&envelope).is_ok());
        prop_assert_eq!(
            envelope.len(),
            784 + body_len(content.len()) + 16 * chunk_count(body_len(content.len()))
        );
    }

    #[test]
    fn any_single_bit_flip_is_rejected(content in text_without_nul(), at in any::<prop::sample::Index>(), bit in 0u8..8) {
        let mut envelope = seal(&content, "t", 7);
        let index = at.index(envelope.len());
        envelope[index] ^= 1 << bit;
        prop_assert!(KEY.open(&envelope, NOW).is_err());
    }

    #[test]
    fn length_changes_are_rejected(content in text_without_nul(), cut in 1usize..64) {
        let envelope = seal(&content, "", 9);
        let shorter = &envelope[..envelope.len() - cut];
        prop_assert!(KEY.open(shorter, NOW).is_err());
        let mut longer = envelope.clone();
        longer.extend(std::iter::repeat_n(0u8, cut));
        prop_assert!(KEY.open(&longer, NOW).is_err());
    }

    #[test]
    fn padme_is_monotonic_and_idempotent(len in BODY_MIN_LEN..=CONTENT_MAX_BYTES) {
        let padded = body_len(len);
        prop_assert!(padded >= len);
        prop_assert_eq!(padme(padded), padded);
        prop_assert!(body_len(len + 1) >= padded || len == CONTENT_MAX_BYTES);
        prop_assert!(padded - len <= len / 16 + 1);
    }

    #[test]
    fn wrong_keys_fail_uniformly(byte in any::<u8>()) {
        prop_assume!(byte != 0x42);
        let envelope = seal("secret", "", 3);
        let parsed = parse_paste(&envelope).unwrap();
        let other = MasterKey::new(Zeroizing::new([byte; 32]));
        let key = PasteKey::derive(&parsed.header, &doxland_e2e::Secret::Key(&other)).unwrap();
        prop_assert_eq!(key.open(&envelope, NOW).err(), Some(Error::Decrypt));
    }
}

fn comment_text() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9 \u{e7}\u{11f}\u{131}\u{15f}\u{3b1}-\u{3c9}\u{4e00}-\u{4e20}\u{1f600}-\u{1f610}\n\t]{1,400}"
}

fn seal_with(seed: u8, content: &str, previous: Option<&[u8]>) -> Vec<u8> {
    KEY.seal(
        &PasteInput {
            content,
            title: "chain",
            syntax: "text",
            expires_at: 0,
            burn_after_read: false,
        },
        previous,
        &random(seed),
    )
    .unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn validation_agrees_with_the_kind_parsers(bytes in proptest::collection::vec(any::<u8>(), 0..1500), kind in 0u8..4, prefix in any::<bool>()) {
        let mut input = if prefix { vec![b'D', b'X', b'E', b'2', 2, kind] } else { Vec::new() };
        input.extend_from_slice(&bytes);
        match validate_envelope(&input) {
            Ok(Envelope::Paste(paste)) => {
                prop_assert_eq!(parse_paste(&input), Ok(paste));
                prop_assert!(parse_comment(&input).is_err());
            }
            Ok(Envelope::Comment(comment)) => {
                prop_assert_eq!(parse_comment(&input), Ok(comment));
                prop_assert!(parse_paste(&input).is_err());
            }
            Err(invalid) => {
                prop_assert!(parse_paste(&input).is_err());
                prop_assert!(parse_comment(&input).is_err());
                prop_assert_eq!(Error::Invalid(invalid).public().code(), "failed");
            }
        }
    }

    #[test]
    fn armor_is_a_canonical_bijection(bytes in proptest::collection::vec(any::<u8>(), 0..600), noise in "[^A-Za-z0-9_-]", at in any::<prop::sample::Index>()) {
        let text = armor(&bytes);
        prop_assert_eq!(dearmor(&text).unwrap(), bytes);
        let mut chars: Vec<char> = text.chars().collect();
        let index = at.index(chars.len() + 1);
        chars.insert(index, noise.chars().next().unwrap());
        let dirty: String = chars.into_iter().collect();
        prop_assert!(dearmor(&dirty).is_err());
    }

    #[test]
    fn titles_are_normalised_once_and_stably(title in "[ \t\u{a0}\u{2028}a-z\u{e9}\u{301}\u{202e}\u{200f}\u{7}]{0,60}") {
        let first = KEY.open(&seal("x", &title, 3), NOW).unwrap();
        let again = KEY.open(&seal("x", &first.title, 4), NOW).unwrap();
        prop_assert_eq!(first.title.as_str(), again.title.as_str());
        let forbidden = first.title.chars().any(|c| matches!(c, '\u{202e}' | '\u{200f}' | '\u{7}'));
        prop_assert!(!forbidden);
        prop_assert_eq!(first.title.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\u{a0}' || c == '\u{2028}'), first.title.as_str());
    }

    #[test]
    fn comments_round_trip_and_reject_every_flip(text in comment_text(), nonce in any::<[u8; 12]>(), at in any::<prop::sample::Index>()) {
        prop_assume!(nonce != [0; 12]);
        let paste = seal("commented", "", 5);
        let Ok(comment) = KEY.seal_comment(&paste, &text, nonce) else {
            prop_assert!(text.trim_matches(|c: char| c.is_whitespace()).is_empty());
            return Ok(());
        };
        let opened = KEY.open_comment(&comment).unwrap();
        prop_assert_eq!(opened.paste_envelope_id, envelope_id(&paste));
        prop_assert!(opened.text.chars().count() <= COMMENT_MAX_CHARS);
        prop_assert_eq!(comment.len(), 112 + comment_body_len(opened.text.len()));
        let again = KEY.seal_comment(&paste, &opened.text, nonce).unwrap();
        prop_assert_eq!(&again, &comment);
        let mut flipped = comment.clone();
        let index = at.index(flipped.len());
        flipped[index] ^= 0x20;
        prop_assert!(KEY.open_comment(&flipped).is_err());
    }

    #[test]
    fn histories_attest_removed_revisions(length in 1usize..7, removed in proptest::collection::vec(any::<bool>(), 7)) {
        let mut envelopes: Vec<Vec<u8>> = Vec::with_capacity(length);
        for index in 0..length {
            let previous = envelopes.last().map(Vec::as_slice);
            let seed = u8::try_from(index).unwrap() * 2 + 1;
            let next = seal_with(seed, &format!("revision {index}"), previous);
            envelopes.push(next);
        }
        let list: Vec<Option<&[u8]>> = envelopes
            .iter()
            .enumerate()
            .map(|(index, bytes)| (index + 1 == length || !removed[index]).then_some(bytes.as_slice()))
            .collect();
        let ids = KEY.verify_history(&list).unwrap();
        for (index, entry) in list.iter().enumerate() {
            let attested = list.get(index + 1).is_some_and(Option::is_some);
            let expected = (entry.is_some() || attested).then(|| envelope_id(&envelopes[index]));
            prop_assert_eq!(ids[index], expected, "index {}", index);
        }
        if length > 1 {
            let mut reordered = list.clone();
            reordered.swap(0, length - 1);
            if reordered.last().is_some_and(Option::is_some) {
                prop_assert!(KEY.verify_history(&reordered).is_err());
            }
        }
    }

    #[test]
    fn review_tokens_open_exactly_their_target(content in text_without_nul(), seed in 1u8..120) {
        let first = seal(&content, "reported", seed);
        let second = seal_with(seed + 120, "edited", Some(&first));
        let token = KEY.review_token(&first).unwrap();
        let parsed = ReviewToken::parse(&token.encode()).unwrap();
        prop_assert_eq!(parsed.target(), envelope_id(&first));
        let reviewed = review_paste(&parsed, &first).unwrap();
        prop_assert_eq!(reviewed.content.as_str(), content.as_str());
        prop_assert_eq!(review_paste(&parsed, &second).err(), Some(Error::Decrypt));
        let comment = KEY.seal_comment(&second, "about this", [seed; 12]).unwrap();
        let comment_token = KEY.comment_review_token(&comment).unwrap();
        let reviewed_comment = review_comment(&comment_token, &comment).unwrap();
        prop_assert_eq!(reviewed_comment.text.as_str(), "about this");
        prop_assert_eq!(review_paste(&comment_token, &first).err(), Some(Error::Link));
    }

    #[test]
    fn links_round_trip(key in any::<[u8; 32]>(), anchor in any::<[u8; 16]>(), pin in proptest::option::of(any::<[u8; 32]>()), lines in "(L[1-9][0-9]{0,3}(-L[1-9][0-9]{0,3})?)?") {
        let master = MasterKey::new(Zeroizing::new(key));
        let mut text = key_fragment(&master, pin.as_ref()).to_string();
        if !lines.is_empty() {
            text = format!("{lines}&{text}");
        }
        let parsed = parse_fragment(&text).unwrap();
        prop_assert!(matches!(&parsed.secret, Some(LinkSecret::Key(k)) if k.encode().as_str() == master.encode().as_str()));
        prop_assert_eq!(parsed.pin, pin);
        let parsed = parse_fragment(&passphrase_fragment(&anchor, pin.as_ref())).unwrap();
        prop_assert!(matches!(parsed.secret, Some(LinkSecret::Passphrase(a)) if a == anchor));
        let doubled = format!("{text}&{}", key_fragment(&master, None).as_str());
        prop_assert_eq!(parse_fragment(&doubled).err(), Some(Error::Link));
    }

    #[test]
    fn sealing_is_deterministic_and_randomness_separates_envelopes(content in text_without_nul(), a in 1u8..120, b in 1u8..120) {
        prop_assume!(a != b);
        let first = seal(&content, "t", a);
        prop_assert_eq!(&seal(&content, "t", a), &first);
        let other = seal(&content, "t", b);
        prop_assert_ne!(envelope_id(&first), envelope_id(&other));
        prop_assert_ne!(&first[124..161], &other[124..161]);
        prop_assert_ne!(&first[784..800], &other[784..800]);
    }

    #[test]
    fn the_open_dispatch_never_crosses_secrets(content in text_without_nul(), wrong in any::<[u8; 32]>()) {
        prop_assume!(wrong != [0x42; 32]);
        let envelope = armor(&seal(&content, "", 6));
        let master = MasterKey::new(Zeroizing::new([0x42; 32]));
        let fragment = parse_fragment(&key_fragment(&master, None)).unwrap();
        let Opened::V2(opened) = open_text(&envelope, &fragment, None, NOW).unwrap() else {
            panic!("v2 expected")
        };
        prop_assert_eq!(opened.content.as_str(), content.as_str());
        let other = MasterKey::new(Zeroizing::new(wrong));
        let wrong_fragment = parse_fragment(&key_fragment(&other, None)).unwrap();
        prop_assert_eq!(open_text(&envelope, &wrong_fragment, None, NOW).err(), Some(Error::Decrypt));
        let v1_fragment = parse_fragment(&format!("k={}", other.encode().as_str())).unwrap();
        prop_assert_eq!(open_text(&envelope, &v1_fragment, None, NOW).err(), Some(Error::Decrypt));
        let bytes = dearmor(&envelope).unwrap();
        let parsed = parse_paste(&bytes).unwrap();
        let derived = PasteKey::derive(&parsed.header, &Secret::Key(&other)).unwrap();
        prop_assert_eq!(derived.open(&bytes, NOW).err(), Some(Error::Decrypt));
    }
}
