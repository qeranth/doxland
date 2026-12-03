#![no_main]

use doxland_store::BlobHash;
use doxland_store::fuzzing::{decode_blob, encode_blob, frame_window};
use libfuzzer_sys::fuzz_target;

const FRAME_WINDOW_MAX: u64 = 8 * 1024 * 1024;
const CONTENT_MAX: usize = 2 * 1024 * 1024;

fuzz_target!(|input: (Vec<u8>, Vec<u8>, u32, u16, u8)| {
    let (content, stored, declared, position, flip) = input;
    let declared = usize::try_from(declared).unwrap_or(usize::MAX) % (CONTENT_MAX + 2);
    let _ = frame_window(&stored);
    if let Ok(text) = decode_blob(&stored, declared, &BlobHash::of(&content)) {
        assert_eq!(text.as_bytes(), content.as_slice());
    }
    let Ok(text) = std::str::from_utf8(&content) else {
        return;
    };
    let Ok(frame) = encode_blob(text.as_bytes()) else {
        assert!(text.is_empty() || text.len() > CONTENT_MAX);
        return;
    };
    let hash = BlobHash::of(text.as_bytes());
    let (window, size, dictionary) = frame_window(&frame).expect("encoded frames have a header");
    assert!(window <= FRAME_WINDOW_MAX && !dictionary);
    assert_eq!(size, u64::try_from(text.len()).ok());
    assert_eq!(
        decode_blob(&frame, text.len(), &hash).ok().as_deref(),
        Some(text)
    );
    if flip != 0 && !frame.is_empty() {
        let mut tampered = frame.clone();
        let at = usize::from(position) % tampered.len();
        tampered[at] ^= flip;
        if let Ok(decoded) = decode_blob(&tampered, text.len(), &hash) {
            assert_eq!(decoded, text);
        }
    }
    assert!(decode_blob(&frame, text.len() + 1, &hash).is_err());
    assert!(
        decode_blob(&frame, text.len(), &BlobHash::of(b"another content")).is_err()
            || text == "another content"
    );
});
