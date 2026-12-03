#![no_main]

use std::sync::LazyLock;

use doxland_e2e::{
    EnvelopeRandom, Error, MasterKey, Opened, PasteInput, PasteKey, Protection, armor, envelope_id,
    key_fragment, open_text, parse_fragment, review_comment, review_paste,
};
use libfuzzer_sys::fuzz_target;
use zeroize::Zeroizing;

static MASTER: LazyLock<MasterKey> = LazyLock::new(|| MasterKey::new(Zeroizing::new([0x3c; 32])));
static KEY: LazyLock<PasteKey> =
    LazyLock::new(|| PasteKey::create(&Protection::Key(&MASTER), [0xc3; 32]).expect("fixed key"));

const RANDOM: EnvelopeRandom = EnvelopeRandom {
    envelope_salt: [7; 32],
    nonce_prefix: [9; 7],
};

fuzz_target!(|input: (&str, &str, &str, u64, bool, &str)| {
    let (content, title, syntax, expires_at, burn_after_read, comment) = input;
    let first = PasteInput {
        content,
        title,
        syntax,
        expires_at,
        burn_after_read,
    };
    let sealed = match KEY.seal(&first, None, &RANDOM) {
        Ok(sealed) => sealed,
        Err(error) => {
            assert!(matches!(error, Error::Input(_)), "{error}");
            return;
        }
    };
    let opened = KEY
        .open(&sealed, 0)
        .expect("an envelope opens under its own key");
    assert_eq!(opened.content.as_str(), content);
    assert_eq!(opened.syntax.as_str(), syntax);
    assert_eq!(opened.expires_at, expires_at);
    assert_eq!(opened.burn_after_read, burn_after_read);
    assert_eq!(opened.id, envelope_id(&sealed));
    let resealed = KEY
        .seal(
            &PasteInput {
                content: &opened.content,
                title: &opened.title,
                syntax: &opened.syntax,
                expires_at: opened.expires_at,
                burn_after_read: opened.burn_after_read,
            },
            None,
            &RANDOM,
        )
        .expect("opened values seal again");
    assert_eq!(
        resealed, sealed,
        "normalization is idempotent and records are canonical"
    );
    let fragment =
        parse_fragment(&key_fragment(&MASTER, Some(&opened.id))).expect("own link parses");
    let Ok(Opened::V2(linked)) = open_text(&armor(&sealed), &fragment, None, 0) else {
        panic!("the pinned link opens the envelope");
    };
    assert_eq!(linked.title.as_str(), opened.title.as_str());
    let token = KEY
        .review_token(&sealed)
        .expect("an opened envelope yields a review token");
    let reviewed = review_paste(&token, &sealed).expect("the token opens its target");
    assert_eq!(reviewed.content.as_str(), content);
    match KEY.seal_comment(&sealed, comment, [5; 12]) {
        Ok(sealed_comment) => {
            let read = KEY
                .open_comment(&sealed_comment)
                .expect("a comment opens under its paste key");
            assert_eq!(read.paste_envelope_id, opened.id);
            let again = KEY
                .seal_comment(&sealed, &read.text, [5; 12])
                .expect("opened comment text seals again");
            assert_eq!(again, sealed_comment);
            let comment_token = KEY
                .comment_review_token(&sealed_comment)
                .expect("an opened comment yields a review token");
            let reviewed_comment =
                review_comment(&comment_token, &sealed_comment).expect("the comment token opens");
            assert_eq!(reviewed_comment.text.as_str(), read.text.as_str());
        }
        Err(error) => assert!(matches!(error, Error::Input(_)), "{error}"),
    }
});
