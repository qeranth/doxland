#![no_main]

use doxland_core::pow::{self, Failure, Scope};
use doxland_core::secret::Secret32;
use libfuzzer_sys::fuzz_target;

const SCOPES: [Scope; 3] = [Scope::Paste, Scope::Report, Scope::Register];

fuzz_target!(|input: (String, String, String, i64, u8, u8)| {
    let (challenge, nonce, ip_tag, now, bits, scope) = input;
    let secret = Secret32::from_hex(&"3c".repeat(32)).expect("fixed key");
    for scope in SCOPES {
        if let Ok(verified) = pow::verify(&secret, scope, &challenge, &nonce, &ip_tag, now) {
            assert!(verified.exp > now && verified.exp <= now + pow::TTL_SECS);
            assert_eq!(verified.challenge_hash.len(), 64);
        }
    }
    let now = now.rem_euclid(9_000_000_000);
    let scope = SCOPES[usize::from(scope) % SCOPES.len()];
    let bits = pow::MIN_BITS + bits % (pow::MAX_BITS - pow::MIN_BITS + 1);
    let issued = pow::issue(&secret, scope, bits, now, &ip_tag);
    assert_eq!(issued.bits, bits);
    assert_eq!(issued.exp, now + pow::TTL_SECS);
    let nonce = (u64::from(bits) * 7919).to_string();
    match pow::verify(&secret, scope, &issued.text, &nonce, &ip_tag, now) {
        Ok(_) | Err(Failure::Work) => {}
        Err(other) => panic!("a fresh challenge failed with {}", other.as_str()),
    }
    let other_ip = format!("{ip_tag}x");
    assert!(matches!(
        pow::verify(&secret, scope, &issued.text, &nonce, &other_ip, now),
        Err(Failure::Mac)
    ));
    assert!(matches!(
        pow::verify(
            &secret,
            scope,
            &issued.text,
            &nonce,
            &ip_tag,
            now + pow::TTL_SECS
        ),
        Err(Failure::Expired)
    ));
    let wrong = SCOPES[(SCOPES.iter().position(|s| *s == scope).unwrap_or(0) + 1) % SCOPES.len()];
    assert!(matches!(
        pow::verify(&secret, wrong, &issued.text, &nonce, &ip_tag, now),
        Err(Failure::Scope)
    ));
});
