#![no_main]

use doxland_seal::dxs1::{self, Binding};
use doxland_seal::registry::{Keying, Purpose};
use doxland_seal::{DataKey, EpochKey};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, record)) = data.split_first() else {
        return;
    };
    let purpose = Purpose::ALL[usize::from(selector) % Purpose::ALL.len()];
    let binding = Binding::new("core.pastes", "title", "AbCdEfGh1234", 3);
    let opened = match purpose.keying {
        Keying::Data(_) => {
            let key = DataKey::from_bytes([0x11; 32]).unwrap();
            dxs1::open(&key, purpose, &binding, record).map(|plain| plain.to_vec())
        }
        Keying::Epoch(_) => {
            let key = EpochKey::from_bytes([0x12; 32]).unwrap();
            dxs1::open_epoch(&key, purpose, &binding, record).map(|plain| plain.to_vec())
        }
    };
    if let Ok(plain) = opened {
        assert!(plain.len() <= purpose.max_len);
        assert_eq!(
            record.len(),
            dxs1::sealed_len(&purpose, plain.len()).unwrap()
        );
    }
    let sealable =
        record.len() <= purpose.max_len && (!purpose.text || std::str::from_utf8(record).is_ok());
    if sealable && let Keying::Data(_) = purpose.keying {
        let key = DataKey::from_bytes([0x13; 32]).unwrap();
        let sealed = dxs1::seal(&key, purpose, &binding, record).unwrap();
        assert_eq!(
            &*dxs1::open(&key, purpose, &binding, &sealed).unwrap(),
            record
        );
        let other = Binding::new("core.pastes", "title", "AbCdEfGh1234", 4);
        assert!(dxs1::open(&key, purpose, &other, &sealed).is_err());
    }
});
