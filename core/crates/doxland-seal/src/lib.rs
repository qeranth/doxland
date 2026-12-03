#![forbid(unsafe_code)]

mod aead;
pub mod base32;
pub mod capabilities;
#[cfg(feature = "client")]
pub mod client;
pub mod dxs1;
pub mod dxw1;
mod error;
pub mod ip;
pub mod keyring;
mod keys;
pub mod media;
mod padme;
pub mod proto;
mod reference;
pub mod registry;
pub mod search;
pub mod similar;
pub mod tags;
#[cfg(feature = "vectors")]
pub mod vectors;

pub use aead::{NONCE_LEN, TAG_LEN, random_array};
pub use dxs1::{Binding, open, open_text, seal, sealed_len};
pub use dxw1::{WRAPPED_LEN, WrapKey, Wrapped};
pub use error::SealError;
pub use keys::{DataKey, EpochKey, KEY_LEN, Kek, PurposeKey, RootKey, SecretBytes};
pub use padme::padme;
pub use reference::Ref;
pub use registry::{Domain, Pad, Principal, Purpose, PurposeKeyId};
