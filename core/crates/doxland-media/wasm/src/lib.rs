#![cfg(target_arch = "wasm32")]

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn dx_alloc(len: u32) -> u32 {
    doxland_media::host::alloc(len)
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn dx_run(at: u32, len: u32) -> u32 {
    doxland_media::host::run(at, len)
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn dx_out() -> u32 {
    doxland_media::host::output()
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn dx_reset() {
    doxland_media::host::reset();
}
