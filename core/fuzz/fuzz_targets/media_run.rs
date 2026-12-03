#![no_main]

use doxland_media::response::{parse_ascii, parse_probe, parse_strip, parse_transcode, status};
use doxland_media::{Op, Request, Role, Status};
use libfuzzer_sys::fuzz_target;

const INPUT_MAX: usize = 262_144;
const PIXELS_MAX: u32 = 4_000_000;

fn role(selector: u8) -> Role {
    match selector % 3 {
        0 => Role::ProtectedPhoto,
        1 => Role::PublicPhoto,
        _ => Role::MessagePhoto,
    }
}

fuzz_target!(|input: (u8, u8, u8, u8, Vec<u8>)| {
    let (op, selector, orientation, cols, data) = input;
    let _ = doxland_media::run(&data);
    if data.len() > INPUT_MAX {
        return;
    }
    let op = [Op::Probe, Op::Strip, Op::Transcode, Op::Ascii][usize::from(op % 4)];
    let role = (op == Op::Transcode).then(|| role(selector));
    let mut request = Request::new(op, role, &data);
    request.max_pixels = PIXELS_MAX;
    request.orientation = if role == Some(Role::PublicPhoto) {
        orientation % 9
    } else {
        0
    };
    request.cols = if op == Op::Ascii {
        40 + u16::from(cols % 121)
    } else {
        0
    };
    let Ok(frame) = request.encode() else {
        return;
    };
    let reply = doxland_media::run(&frame);
    let answered = status(&reply).expect("the worker always answers with a valid head");
    if answered != Status::Ok {
        return;
    }
    let parsed = match op {
        Op::Probe => parse_probe(&reply).map(drop),
        Op::Strip => parse_strip(&reply).map(drop),
        Op::Transcode => parse_transcode(&reply, role.expect("transcode has a role")).map(drop),
        Op::Ascii => parse_ascii(&reply, request.cols).map(drop),
    };
    assert!(parsed.is_ok(), "the worker's own answer must parse");
});
