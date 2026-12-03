#![no_main]

use doxland_seal::DataKey;
use doxland_seal::media::MediaObject;
use doxland_seal::registry::Purpose;
use libfuzzer_sys::fuzz_target;

const LEN_MAX: usize = 300_000;

fuzz_target!(|input: (bool, u16, u32, Vec<u8>)| {
    let (staged, cut, len, file) = input;
    let dek = DataKey::from_bytes([0x41; 32]).unwrap();
    let object = MediaObject {
        purpose: if staged {
            Purpose::STAGED_CHUNK
        } else {
            Purpose::PHOTO_VARIANT
        },
        table: if staged {
            "staged_variants"
        } else {
            "photo_variants"
        },
        column: "file",
        binding: "AbCdEfGh1234/AAAAAAAAAAAAAAAAAAAAAA/3",
        len: usize::try_from(len).unwrap_or(usize::MAX) % LEN_MAX,
    };
    if let Ok(plain) = object.open(&dek, &file) {
        assert_eq!(plain.len(), object.len);
        assert_eq!(file.len(), object.file_len().unwrap());
    }
    let data: Vec<u8> = file.iter().copied().take(object.len).collect();
    let fitted = MediaObject {
        len: data.len(),
        ..object
    };
    let Ok(sealed) = fitted.seal(&dek, &data) else {
        return;
    };
    assert_eq!(sealed.len(), fitted.file_len().unwrap());
    assert_eq!(
        fitted.open(&dek, &sealed).unwrap().as_slice(),
        data.as_slice()
    );
    let mut tampered = sealed.clone();
    let at = usize::from(cut) % tampered.len();
    tampered[at] ^= 0x80;
    assert!(fitted.open(&dek, &tampered).is_err());
    let elsewhere = MediaObject {
        binding: "AbCdEfGh1234/AAAAAAAAAAAAAAAAAAAAAA/4",
        ..fitted
    };
    assert!(elsewhere.open(&dek, &sealed).is_err());
});
