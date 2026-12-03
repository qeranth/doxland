use core::fmt;

use zeroize::Zeroizing;

use crate::bytes::{Id, is_zero};
use crate::device::Session;
use crate::envelope::OlmType;
use crate::error::{Error, Result};
use crate::frank::{self, COMMITMENT_LEN};
use crate::group::message::GroupRecord;
use crate::group::report;
use crate::group::session::SenderSession;
use crate::record::{FK_LEN, Record, pad};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Direct,
    Group,
}

pub struct Outgoing {
    channel: Channel,
    fk: Zeroizing<[u8; FK_LEN]>,
    record: Zeroizing<Vec<u8>>,
    plaintext: Zeroizing<Vec<u8>>,
    c_f: [u8; COMMITMENT_LEN],
}

impl fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outgoing")
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

impl Outgoing {
    pub fn direct(record: &Record) -> Result<Outgoing> {
        Outgoing::direct_with(record, Zeroizing::new(crate::random::bytes()?))
    }

    pub fn group(record: &GroupRecord) -> Result<Outgoing> {
        Outgoing::group_with(record, Zeroizing::new(crate::random::bytes()?))
    }

    pub fn direct_with(record: &Record, fk: Zeroizing<[u8; FK_LEN]>) -> Result<Outgoing> {
        let bytes = record.encode()?;
        let c_f = frank::commitment(&fk, &bytes)?;
        Outgoing::assemble(Channel::Direct, fk, bytes, c_f)
    }

    pub fn group_with(record: &GroupRecord, fk: Zeroizing<[u8; FK_LEN]>) -> Result<Outgoing> {
        let bytes = record.encode()?;
        let c_f = report::commitment(&fk, &bytes)?;
        Outgoing::assemble(Channel::Group, fk, bytes, c_f)
    }

    fn assemble(
        channel: Channel,
        fk: Zeroizing<[u8; FK_LEN]>,
        record: Zeroizing<Vec<u8>>,
        c_f: [u8; COMMITMENT_LEN],
    ) -> Result<Outgoing> {
        if is_zero(fk.as_slice()) {
            return Err(Error::Random);
        }
        let plaintext = pad(&fk, &record)?;
        Ok(Outgoing {
            channel,
            fk,
            record,
            plaintext,
            c_f,
        })
    }

    pub fn channel(&self) -> Channel {
        self.channel
    }

    pub fn c_f(&self) -> [u8; COMMITMENT_LEN] {
        self.c_f
    }

    pub fn fk(&self) -> &[u8; FK_LEN] {
        &self.fk
    }

    pub fn record(&self) -> &[u8] {
        &self.record
    }

    pub fn plaintext(&self) -> &[u8] {
        &self.plaintext
    }

    pub fn encrypt_direct(&self, session: &mut Session) -> Result<(OlmType, Vec<u8>)> {
        if self.channel != Channel::Direct {
            return Err(Error::Header);
        }
        session.encrypt(&self.plaintext)
    }

    pub fn encrypt_group(
        &self,
        sender: &mut SenderSession,
        sender_device: &Id,
        recipients: &[Id],
        now_minute: u32,
    ) -> Result<Vec<u8>> {
        if self.channel != Channel::Group {
            return Err(Error::GroupHeader);
        }
        sender.encrypt(&self.plaintext, sender_device, recipients, now_minute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::Family;
    use crate::group::message::tests::text_record as group_text;
    use crate::group::session::InboundSession;
    use crate::record::tests::text_record;

    #[test]
    fn outgoing_messages_bind_their_channel_and_commitment() {
        let direct = Outgoing::direct(&text_record("hi")).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            frank::check_commitment(direct.fk(), direct.record(), &direct.c_f()),
            Ok(())
        );
        let mut sender = SenderSession::new(crate::group::tests::GROUP, Family::Group, 2, 5)
            .unwrap_or_else(|_| unreachable!());
        sender
            .mark_shared([0x22; 16])
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            direct
                .encrypt_group(&mut sender, &[0x21; 16], &[[0x22; 16]], 6)
                .err(),
            Some(Error::GroupHeader)
        );
        let group = Outgoing::group(&group_text("hi all")).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            report::check_commitment(group.fk(), group.record(), &group.c_f()),
            Ok(())
        );
        let share = sender.share([0x12; 16], [0x23; 16], None);
        let dxgm = group
            .encrypt_group(&mut sender, &[0x21; 16], &[[0x22; 16]], 6)
            .unwrap_or_else(|_| unreachable!());
        let mut inbound =
            InboundSession::from_share(&share, &[0x21; 16]).unwrap_or_else(|_| unreachable!());
        let opened = inbound
            .decrypt(&dxgm, &group.c_f())
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.record_bytes.as_slice(), group.record());
        assert_eq!(
            Outgoing::direct_with(&text_record("hi"), Zeroizing::new([0; 32])).err(),
            Some(Error::Frank)
        );
    }
}
