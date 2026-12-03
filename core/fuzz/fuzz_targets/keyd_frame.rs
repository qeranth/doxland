#![no_main]

use std::cell::RefCell;
use std::path::PathBuf;

use doxland_keyd::cli;
use doxland_keyd::engine::{Caller, Engine};
use doxland_keyd::files;
use doxland_keyd::sys::Arena;
use doxland_seal::Principal;
use doxland_seal::proto::{self, FRAME_MAX, LENGTH_LEN, Op, RekeyMethods, Status, Writer};
use libfuzzer_sys::fuzz_target;

fn engine() -> Engine {
    let dir = std::env::temp_dir().join(format!("doxland-keyd-fuzz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut printed = Vec::new();
    cli::create(
        &dir,
        RekeyMethods {
            passphrase: false,
            shares: Some((1, 1)),
        },
        (65_536, 2),
        &mut printed,
    )
    .unwrap();
    let share = String::from_utf8(printed).unwrap().trim().to_owned();
    let path: PathBuf = files::keyring_path(&dir);
    let file = files::read_keyring(&path).unwrap();
    let mut engine = Engine::new(
        Arena::new(2, false).unwrap(),
        path,
        file,
        Box::new(|| 1_793_750_400),
        false,
    );
    let mut buf = vec![0u8; LENGTH_LEN + FRAME_MAX];
    let mut writer = Writer::request(&mut buf, Op::UnsealShare, 1);
    writer.u8(u8::try_from(share.len()).unwrap());
    writer.bytes(share.as_bytes());
    let len = writer.finish().unwrap();
    let mut out = vec![0u8; LENGTH_LEN + FRAME_MAX];
    engine.handle(Caller::Operator, &buf[LENGTH_LEN..len], &mut out);
    assert!(engine.unsealed());
    engine
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(engine());
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, frame)) = data.split_first() else {
        return;
    };
    let caller = match selector % 5 {
        0 => Caller::Service(Principal::Core),
        1 => Caller::Service(Principal::Web),
        2 => Caller::Service(Principal::Tgbot),
        3 => Caller::Service(Principal::Pay),
        _ => Caller::Operator,
    };
    let op = frame.get(4).copied().and_then(Op::from_byte);
    if caller == Caller::Operator
        && !matches!(
            op,
            Some(Op::Hello | Op::Status | Op::UnsealPassphrase | Op::UnsealShare)
        )
    {
        return;
    }
    ENGINE.with(|cell| {
        let mut engine = cell.borrow_mut();
        let mut out = vec![0u8; LENGTH_LEN + FRAME_MAX];
        let outcome = engine.handle(caller, frame, &mut out);
        assert!(outcome.len >= LENGTH_LEN + proto::HEADER_LEN);
        let (status, id, _) = proto::parse_response(&out[LENGTH_LEN..outcome.len]).unwrap();
        if let Ok((request_id, _)) = proto::parse_request(frame) {
            assert_eq!(id, request_id);
        } else {
            assert_eq!(status, Status::Malformed);
            assert!(outcome.close);
        }
        if status == Status::Denied {
            assert!(outcome.close);
        }
        assert!(engine.unsealed());
    });
});
