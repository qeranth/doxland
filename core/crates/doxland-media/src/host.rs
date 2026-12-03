use std::cell::RefCell;

use crate::frame::{REQUEST_MAX_LEN, Status, refusal};

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn address(buffer: &[u8]) -> u32 {
    u32::try_from(buffer.as_ptr().addr()).unwrap_or(0)
}

pub fn alloc(len: u32) -> u32 {
    let Ok(len) = usize::try_from(len) else {
        return 0;
    };
    if len == 0 || len > REQUEST_MAX_LEN {
        return 0;
    }
    INPUT.with(|cell| *cell.borrow_mut() = Vec::new());
    OUTPUT.with(|cell| *cell.borrow_mut() = Vec::new());
    let mut buffer = Vec::new();
    if buffer.try_reserve_exact(len).is_err() {
        return 0;
    }
    buffer.resize(len, 0);
    let at = address(&buffer);
    INPUT.with(|cell| *cell.borrow_mut() = buffer);
    at
}

pub fn run(at: u32, len: u32) -> u32 {
    let response = INPUT.with(|cell| {
        let input = cell.borrow();
        match usize::try_from(len) {
            Ok(len) if at != 0 && address(&input) == at && len == input.len() => {
                crate::run(&input[..len])
            }
            _ => refusal(Status::Options),
        }
    });
    INPUT.with(|cell| *cell.borrow_mut() = Vec::new());
    let len = u32::try_from(response.len()).unwrap_or(0);
    OUTPUT.with(|cell| *cell.borrow_mut() = response);
    len
}

pub fn output() -> u32 {
    OUTPUT.with(|cell| address(&cell.borrow()))
}

pub fn reset() {
    INPUT.with(|cell| *cell.borrow_mut() = Vec::new());
    OUTPUT.with(|cell| *cell.borrow_mut() = Vec::new());
}
