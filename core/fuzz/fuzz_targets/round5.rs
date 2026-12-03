#![no_main]

use doxland_core::service::channel::{network_tag, parse_paste_ids, parse_verdict};
use doxland_core::service::profile::bio_text;
use doxland_core::service::ranks::parse_push;
use doxland_store::{IpHash, PasteId, UserId};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (Vec<u8>, String, [u8; 16], i64)| {
    let (body, text, ip, seconds) = input;
    if let Ok(verdict) = parse_verdict(&body) {
        assert!((1..=100).contains(&verdict.revision));
        assert!((0..=1000).contains(&verdict.findings));
        assert!(verdict.families.len() <= 5);
        assert!(
            verdict
                .outcome
                .consistent(verdict.findings, &verdict.families)
        );
        assert!(PasteId::parse(verdict.paste_id.as_str()).is_ok());
    }
    if let Ok(push) = parse_push(UserId(uuid::Uuid::nil()), &body) {
        assert!((1..=1_i64 << 62).contains(&push.version));
    }
    for (min, max) in [(1, 100), (0, 5)] {
        if let Ok(ids) = parse_paste_ids(&body, min, max) {
            assert!((min..=max).contains(&ids.len()));
            assert!(
                ids.iter()
                    .enumerate()
                    .all(|(at, id)| !ids[..at].contains(id))
            );
        }
    }
    if let Ok(bio) = bio_text(&text) {
        assert!((1..=500).contains(&bio.chars().count()));
        assert_eq!(bio.trim(), bio);
        assert!(!bio.contains(['\0', '\r']));
    }
    let Ok(at) = time::OffsetDateTime::from_unix_timestamp(seconds.rem_euclid(253_402_300_799))
    else {
        return;
    };
    let tag = network_tag(at, &IpHash(ip));
    assert_eq!(tag.len(), 16);
    assert!(!IpHash(ip).to_hex().starts_with(&tag));
});
