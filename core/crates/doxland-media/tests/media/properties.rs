use doxland_media::fixtures;
use doxland_media::frame::Status;
use doxland_media::{Op, Role, response};
use proptest::prelude::*;

use super::common::corpus;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn arbitrary_inputs_never_panic_and_answer_one_well_formed_response(input in proptest::collection::vec(any::<u8>(), 0..2048)) {
        for op in [Op::Probe, Op::Strip, Op::Transcode, Op::Ascii] {
            let role = (op == Op::Transcode).then_some(Role::PublicPhoto);
            let out = doxland_media::run(&fixtures::request(op, role, &input));
            prop_assert!(response::status(&out).is_ok());
        }
    }

    #[test]
    fn arbitrary_frames_never_panic(frame in proptest::collection::vec(any::<u8>(), 0..512)) {
        let out = doxland_media::run(&frame);
        prop_assert!(response::status(&out).is_ok());
    }

    #[test]
    fn flipping_any_byte_of_a_valid_file_never_panics(at in any::<prop::sample::Index>(), bit in 0u8..8) {
        let inputs = corpus();
        let (_, input) = &inputs[at.index(inputs.len())];
        let mut bent = input.clone();
        let position = at.index(bent.len());
        bent[position] ^= 1 << bit;
        let out = doxland_media::run(&fixtures::request(Op::Transcode, Some(Role::PublicPhoto), &bent));
        let status = response::status(&out).unwrap();
        if status == Status::Ok {
            prop_assert!(response::parse_transcode(&out, Role::PublicPhoto).is_ok());
        }
    }
}
