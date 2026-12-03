use core::fmt;

use crate::error::SealError;

pub const REF_MAX: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ref<'a>(&'a str);

impl<'a> Ref<'a> {
    pub fn new(value: &'a str) -> Result<Self, SealError> {
        if Self::valid(value.as_bytes()) {
            Ok(Self(value))
        } else {
            Err(SealError::Reference)
        }
    }

    pub fn from_bytes(value: &'a [u8]) -> Result<Self, SealError> {
        if !Self::valid(value) {
            return Err(SealError::Reference);
        }
        core::str::from_utf8(value)
            .map(Self)
            .map_err(|_| SealError::Reference)
    }

    pub fn valid(value: &[u8]) -> bool {
        (1..=REF_MAX).contains(&value.len())
            && value.iter().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b':' | b'-')
            })
    }

    pub fn as_str(&self) -> &'a str {
        self.0
    }

    pub fn as_bytes(&self) -> &'a [u8] {
        self.0.as_bytes()
    }

    pub fn len_byte(&self) -> u8 {
        u8::try_from(self.0.len()).unwrap_or(u8::MAX)
    }
}

impl fmt::Debug for Ref<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ref({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alphabet_and_length() {
        assert!(Ref::new("AbC123xyz789").is_ok());
        assert!(Ref::new("2026-11").is_ok());
        assert!(Ref::new("core.pastes/AbC:1_2").is_ok());
        assert!(Ref::new(&"a".repeat(64)).is_ok());
        assert!(Ref::new(&"a".repeat(65)).is_err());
        assert!(Ref::new("").is_err());
        assert!(Ref::new("a b").is_err());
        assert!(Ref::new("é").is_err());
        assert!(Ref::new("a\0").is_err());
        assert!(Ref::from_bytes(&[0xff]).is_err());
    }

    #[test]
    fn debug_hides_the_value() {
        assert_eq!(format!("{:?}", Ref::new("secret").unwrap()), "Ref(6 bytes)");
    }
}
