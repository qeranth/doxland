#![no_main]

use doxland_seal::keyring;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(share) = keyring::parse_share(data) {
        assert!(share.k >= 1 && share.k <= share.n && share.n <= keyring::SHARES_MAX);
        assert!(share.index >= 1 && share.index <= share.n);
        let id = [0x41; keyring::ID_LEN];
        let text =
            keyring::format_share(&id, share.k, share.n, share.index, &share.secret).unwrap();
        let again = keyring::parse_share(text.as_bytes()).unwrap();
        assert!(again.verify(&id));
        assert_eq!(*again.secret, *share.secret);
    }
    if let Ok(normalised) = keyring::normalise_passphrase(data) {
        assert_eq!(normalised.len(), keyring::PASSPHRASE_LEN);
        let formatted = keyring::format_passphrase(&normalised);
        assert_eq!(
            keyring::normalise_passphrase(formatted.as_bytes()).unwrap(),
            normalised
        );
    }
});
