use zeroize::Zeroizing;

use crate::encoding::dearmor;
use crate::error::Error;
use crate::format::parse_paste;
use crate::fragment::{Fragment, LinkSecret};
use crate::kdf::{Mode, Passphrase};
use crate::paste::{OpenedPaste, PasteKey, Secret};
use crate::v1;

#[derive(Debug)]
pub enum Opened {
    V1(Zeroizing<String>),
    V2(OpenedPaste),
}

pub fn open_text(
    text: &str,
    fragment: &Fragment,
    passphrase: Option<&Passphrase>,
    now: u64,
) -> Result<Opened, Error> {
    if v1::is_v1(text) {
        return match &fragment.secret {
            None => Err(Error::KeyMissing),
            Some(LinkSecret::V1(key)) => v1::open(text, key, passphrase).map(Opened::V1),
            Some(_) => Err(Error::Decrypt),
        };
    }
    let bytes = dearmor(text)?;
    let envelope = parse_paste(&bytes)?;
    check_link(
        LinkKind::of(fragment),
        envelope.header.mode,
        passphrase.is_some(),
    )?;
    if fragment.pin.is_some_and(|pin| pin != envelope.id()) {
        return Err(Error::History);
    }
    let secret = match (&fragment.secret, passphrase) {
        (Some(LinkSecret::Key(key)), Some(pass)) if envelope.header.mode == Mode::KeyPassphrase => {
            Secret::KeyPassphrase(key, pass)
        }
        (Some(LinkSecret::Key(key)), _) => Secret::Key(key),
        (Some(LinkSecret::Passphrase(anchor)), Some(pass)) => Secret::Passphrase(pass, *anchor),
        _ => return Err(Error::Decrypt),
    };
    PasteKey::derive(&envelope.header, &secret)?
        .open(&bytes, now)
        .map(Opened::V2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkKind {
    None,
    V1,
    Key,
    Passphrase,
}

impl LinkKind {
    pub(crate) fn of(fragment: &Fragment) -> Self {
        match fragment.secret {
            None => Self::None,
            Some(LinkSecret::V1(_)) => Self::V1,
            Some(LinkSecret::Key(_)) => Self::Key,
            Some(LinkSecret::Passphrase(_)) => Self::Passphrase,
        }
    }
}

pub(crate) fn check_link(kind: LinkKind, mode: Mode, has_passphrase: bool) -> Result<(), Error> {
    match (kind, mode, has_passphrase) {
        (LinkKind::None, _, _) => Err(Error::KeyMissing),
        (LinkKind::Key, Mode::Key, _)
        | (LinkKind::Key, Mode::KeyPassphrase, true)
        | (LinkKind::Passphrase, Mode::Passphrase, true) => Ok(()),
        (LinkKind::Key, Mode::KeyPassphrase, false)
        | (LinkKind::Passphrase, Mode::Passphrase, false) => Err(Error::PassphraseRequired),
        _ => Err(Error::Decrypt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_decision_table() {
        use LinkKind as L;
        use Mode as M;
        let table = [
            (L::None, M::Key, false, Err(Error::KeyMissing)),
            (L::None, M::Passphrase, true, Err(Error::KeyMissing)),
            (L::V1, M::Key, false, Err(Error::Decrypt)),
            (L::Key, M::Key, false, Ok(())),
            (L::Key, M::Key, true, Ok(())),
            (
                L::Key,
                M::KeyPassphrase,
                false,
                Err(Error::PassphraseRequired),
            ),
            (L::Key, M::KeyPassphrase, true, Ok(())),
            (L::Key, M::Passphrase, true, Err(Error::Decrypt)),
            (
                L::Passphrase,
                M::Passphrase,
                false,
                Err(Error::PassphraseRequired),
            ),
            (L::Passphrase, M::Passphrase, true, Ok(())),
            (L::Passphrase, M::Key, true, Err(Error::Decrypt)),
            (L::Passphrase, M::KeyPassphrase, true, Err(Error::Decrypt)),
        ];
        for (kind, mode, pass, expected) in table {
            assert_eq!(
                check_link(kind, mode, pass),
                expected,
                "{kind:?} {mode:?} {pass}"
            );
        }
    }
}
