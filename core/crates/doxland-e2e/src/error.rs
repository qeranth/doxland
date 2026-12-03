use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Invalid {
    TooLarge,
    Truncated,
    Magic,
    Version,
    Kind,
    Mode,
    Kdf,
    Chain,
    Random,
    Size,
    Field,
    Trailing,
    Encoding,
    Variant,
}

impl Invalid {
    pub const fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Truncated => "truncated",
            Self::Magic => "magic",
            Self::Version => "version",
            Self::Kind => "kind",
            Self::Mode => "mode",
            Self::Kdf => "kdf",
            Self::Chain => "chain",
            Self::Random => "random",
            Self::Size => "size",
            Self::Field => "field",
            Self::Trailing => "trailing",
            Self::Encoding => "encoding",
            Self::Variant => "variant",
        }
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for Invalid {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputError {
    Content,
    Title,
    Syntax,
    Expiry,
    Comment,
    Passphrase,
    PassphraseShort,
    Params,
    Username,
    Password,
    Photo,
    Manifest,
}

impl InputError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Title => "title",
            Self::Syntax => "syntax",
            Self::Expiry => "expiry",
            Self::Comment => "comment",
            Self::Passphrase => "passphrase",
            Self::PassphraseShort => "passphrase_short",
            Self::Params => "params",
            Self::Username => "username",
            Self::Password => "password",
            Self::Photo => "photo",
            Self::Manifest => "manifest",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Public {
    Failed,
    NoKey,
    BadLink,
    NeedPassphrase,
    BadInput,
    NoMemory,
    Expired,
    Unavailable,
}

impl Public {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::NoKey => "no_key",
            Self::BadLink => "bad_link",
            Self::NeedPassphrase => "need_passphrase",
            Self::BadInput => "bad_input",
            Self::NoMemory => "no_memory",
            Self::Expired => "expired",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Error {
    Invalid(Invalid),
    Input(InputError),
    Link,
    KeyMissing,
    PassphraseRequired,
    Memory,
    Decrypt,
    History,
    Expired,
    #[cfg(feature = "rng")]
    Entropy,
}

impl Error {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Invalid(invalid) => invalid.code(),
            Self::Input(input) => input.code(),
            Self::Link => "link",
            Self::KeyMissing => "key_missing",
            Self::PassphraseRequired => "passphrase_required",
            Self::Memory => "memory",
            Self::Decrypt => "decrypt",
            Self::History => "history",
            Self::Expired => "expired",
            #[cfg(feature = "rng")]
            Self::Entropy => "entropy",
        }
    }

    pub const fn public(self) -> Public {
        match self {
            Self::Invalid(_) | Self::Decrypt | Self::History => Public::Failed,
            Self::Input(_) => Public::BadInput,
            Self::Link => Public::BadLink,
            Self::KeyMissing => Public::NoKey,
            Self::PassphraseRequired => Public::NeedPassphrase,
            Self::Memory => Public::NoMemory,
            Self::Expired => Public::Expired,
            #[cfg(feature = "rng")]
            Self::Entropy => Public::Unavailable,
        }
    }
}

impl From<Invalid> for Error {
    fn from(invalid: Invalid) -> Self {
        Self::Invalid(invalid)
    }
}

impl From<InputError> for Error {
    fn from(input: InputError) -> Self {
        Self::Input(input)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_key_and_tampering_share_one_public_message() {
        let failures = [
            Error::Decrypt,
            Error::History,
            Error::Invalid(Invalid::Field),
            Error::Invalid(Invalid::Kdf),
            Error::Invalid(Invalid::Version),
        ];
        for failure in failures {
            assert_eq!(failure.public(), Public::Failed);
            assert_eq!(failure.public().code(), "failed");
        }
    }

    #[test]
    fn codes_never_carry_data() {
        let all = [
            Error::Link,
            Error::KeyMissing,
            Error::PassphraseRequired,
            Error::Memory,
            Error::Decrypt,
            Error::History,
            Error::Expired,
            Error::Input(InputError::Title),
        ];
        for error in all {
            assert!(
                error
                    .to_string()
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_')
            );
        }
    }
}
