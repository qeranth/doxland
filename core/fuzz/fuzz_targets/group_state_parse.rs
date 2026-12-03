#![no_main]

use doxland_messages::group::state::{
    STATE_LEN, SignedState, StateContent, open_state, state_header, verify_state_content,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(header) = state_header(data) {
        assert_eq!(data.len(), STATE_LEN);
        assert!(open_state(&[3; 32], data, &header.group, header.epoch).is_err());
    }
    if let Ok(content) = StateContent::parse(data) {
        assert_eq!(
            content.encode().ok().as_deref().map(Vec::as_slice),
            Some(data)
        );
    }
    if data.len() > 64 {
        let (content, signature) = data.split_at(data.len() - 64);
        if let Ok(signature) = <[u8; 64]>::try_from(signature) {
            if let Ok(state) = SignedState::from_parts(content, &signature) {
                assert_eq!(state.content_bytes(), content);
            }
            let _ = verify_state_content(content, &signature, &[9; 32]);
        }
    }
});
