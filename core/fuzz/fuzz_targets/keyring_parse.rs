#![no_main]

use doxland_seal::keyring::{self, KeyringFile};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(file) = KeyringFile::parse(data) {
        assert_eq!(file.to_bytes().unwrap(), data);
        assert!(file.methods() & 0b11 != 0);
        let ring = keyring::ring_key(&[0x31; 32], &file.id).unwrap();
        let mut plain = vec![0u8; keyring::BODY_MAX];
        assert!(keyring::open_body(&file, &ring, &mut plain).is_err());
    }
    if let Ok(count) = keyring::validate_body(data) {
        let runs: Vec<keyring::ZeroRun> = keyring::zero_runs(data).collect();
        assert_eq!(keyring::entries(data).count() + runs.len(), count);
        assert!(runs.windows(2).all(|pair| pair[0] < pair[1]));
        for (chunk, run) in data
            .chunks_exact(keyring::ENTRY_LEN)
            .skip(count - runs.len())
            .zip(&runs)
        {
            let mut written = [0u8; keyring::ENTRY_LEN];
            keyring::write_zero_run(&mut written, run).unwrap();
            assert_eq!(chunk, written);
        }
        let mut active = 0;
        for entry in keyring::entries(data) {
            assert!(entry.key.iter().any(|b| *b != 0));
            if entry.kind == keyring::EntryKind::Kek && entry.state == keyring::EntryState::Active {
                active += 1;
            }
        }
        assert!(active <= 1);
    }
});
