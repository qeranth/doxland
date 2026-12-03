#[path = "../../src/testkeyd.rs"]
mod shared;

pub async fn store_keys() -> doxland_store::Keys {
    doxland_store::Keys::new(shared::keyd().await)
}
