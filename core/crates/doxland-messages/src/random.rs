use crate::bytes::is_zero;
use crate::error::{Error, Result};

pub fn bytes<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| Error::Random)?;
    if is_zero(&out) {
        return Err(Error::Random);
    }
    Ok(out)
}
