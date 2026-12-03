use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Error {
    Identity,
    Roster,
    Prekey,
    Header,
    Session,
    Frank,
    StateReused,
    CrewLog,
    CrewEpoch,
    CrewKey,
    Decrypt,
    Text,
    Random,
    GroupLog,
    GroupEpoch,
    GroupState,
    GroupKey,
    GroupHeader,
    GroupFrank,
}

impl Error {
    pub const ALL: [Error; 19] = [
        Error::Identity,
        Error::Roster,
        Error::Prekey,
        Error::Header,
        Error::Session,
        Error::Frank,
        Error::StateReused,
        Error::CrewLog,
        Error::CrewEpoch,
        Error::CrewKey,
        Error::Decrypt,
        Error::Text,
        Error::Random,
        Error::GroupLog,
        Error::GroupEpoch,
        Error::GroupState,
        Error::GroupKey,
        Error::GroupHeader,
        Error::GroupFrank,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Error::Identity => "dm_identity",
            Error::Roster => "dm_roster",
            Error::Prekey => "dm_prekey",
            Error::Header => "dm_header",
            Error::Session => "dm_session",
            Error::Frank => "dm_frank",
            Error::StateReused => "dm_state_reused",
            Error::CrewLog => "crew_log",
            Error::CrewEpoch => "crew_epoch",
            Error::CrewKey => "crew_key",
            Error::Decrypt => "decrypt",
            Error::Text => "dm_text",
            Error::Random => "random",
            Error::GroupLog => "group_log",
            Error::GroupEpoch => "group_epoch",
            Error::GroupState => "group_state",
            Error::GroupKey => "group_key",
            Error::GroupHeader => "group_header",
            Error::GroupFrank => "group_frank",
        }
    }

    pub fn from_code(code: &str) -> Option<Error> {
        Error::ALL.into_iter().find(|error| error.code() == code)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_round_trip() {
        let mut codes: Vec<&str> = Error::ALL.iter().map(|error| error.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Error::ALL.len());
        for error in Error::ALL {
            assert_eq!(Error::from_code(error.code()), Some(error));
            assert_eq!(error.to_string(), error.code());
        }
        assert_eq!(Error::from_code("group_unknown"), None);
    }
}
