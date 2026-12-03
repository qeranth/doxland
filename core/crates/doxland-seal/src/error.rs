use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SealError {
    AuthFailed,
    Format,
    TooLong,
    Binding,
    Reference,
    Random,
    WrongPurpose,
}

impl SealError {
    pub const fn code(self) -> &'static str {
        match self {
            SealError::AuthFailed => "auth_failed",
            SealError::Format => "format",
            SealError::TooLong => "too_long",
            SealError::Binding => "binding",
            SealError::Reference => "reference",
            SealError::Random => "random",
            SealError::WrongPurpose => "wrong_purpose",
        }
    }
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for SealError {}
