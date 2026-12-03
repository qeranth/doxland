use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
pub fn diff_json(old: &str, new: &str, from: u32, to: u32) -> String {
    crate::diff::diff(old, new, &mut || false).to_json(from, to)
}
