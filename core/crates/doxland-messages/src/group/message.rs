use core::fmt;

use vodozemac::megolm::MegolmMessage;
use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, SIGNATURE_LEN, is_zero};
use crate::error::{Error, Result};
use crate::group::{Family, GROUP_VERSION};
use crate::identity::verify;
use crate::record::{PhotoSet, encode_body, parse_body};

pub const MESSAGE_MAGIC: [u8; 4] = *b"DXGM";
pub const MESSAGE_HEADER_LEN: usize = 4 + 1 + ID_LEN + 1 + 4 + ID_LEN + KEY_LEN + 4;
pub const MEGOLM_MAX: usize = 22_016;
pub const MESSAGE_MAX: usize = MESSAGE_HEADER_LEN + MEGOLM_MAX;
pub const MEGOLM_MIN: usize = 1 + 2 + 8 + SIGNATURE_LEN;
pub const RECORD_HEADER_LEN: usize = 1 + 3 * ID_LEN + 4 + 8;
const MEGOLM_TRUNCATED_VERSION: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupRecordKind {
    Text,
    Photos,
}

impl GroupRecordKind {
    pub const fn byte(self) -> u8 {
        match self {
            GroupRecordKind::Text => 0x21,
            GroupRecordKind::Photos => 0x22,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<GroupRecordKind> {
        match byte {
            0x21 => Some(GroupRecordKind::Text),
            0x22 => Some(GroupRecordKind::Photos),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct GroupRecord {
    pub kind: GroupRecordKind,
    pub message_id: Id,
    pub from_user: Id,
    pub group: Id,
    pub epoch: u32,
    pub sent_at: u64,
    pub text: Zeroizing<String>,
    pub photos: Option<PhotoSet>,
}

impl fmt::Debug for GroupRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupRecord")
            .field("kind", &self.kind)
            .field("epoch", &self.epoch)
            .field("photos", &self.photos)
            .finish_non_exhaustive()
    }
}

impl GroupRecord {
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let shape_ok = match self.kind {
            GroupRecordKind::Text => self.photos.is_none(),
            GroupRecordKind::Photos => self.photos.is_some(),
        };
        if !shape_ok
            || self.epoch == 0
            || is_zero(&self.message_id)
            || is_zero(&self.from_user)
            || is_zero(&self.group)
        {
            return Err(Error::Text);
        }
        let mut out = Zeroizing::new(Vec::with_capacity(RECORD_HEADER_LEN + 2 + self.text.len()));
        out.push(self.kind.byte());
        out.extend_from_slice(&self.message_id);
        out.extend_from_slice(&self.from_user);
        out.extend_from_slice(&self.group);
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.sent_at.to_be_bytes());
        encode_body(&self.text, self.photos.as_ref(), &mut out)?;
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<GroupRecord> {
        let mut reader = Reader::new(bytes, Error::Decrypt);
        let kind = GroupRecordKind::from_byte(reader.u8()?).ok_or(Error::GroupHeader)?;
        let message_id: Id = reader.array()?;
        let from_user: Id = reader.array()?;
        let group: Id = reader.array()?;
        let epoch = reader.u32()?;
        let sent_at = reader.u64()?;
        let (text, photos) = parse_body(&mut reader, kind == GroupRecordKind::Photos)?;
        if epoch == 0 || is_zero(&message_id) || is_zero(&from_user) || is_zero(&group) {
            return Err(Error::Decrypt);
        }
        Ok(GroupRecord {
            kind,
            message_id,
            from_user,
            group,
            epoch,
            sent_at,
            text,
            photos,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageEnvelope<'a> {
    pub group: Id,
    pub family: Family,
    pub epoch: u32,
    pub sender_device: Id,
    pub session_id: [u8; KEY_LEN],
    pub megolm: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MessageHeader {
    pub group: Id,
    pub family: Family,
    pub epoch: u32,
    pub sender_device: Id,
    pub session_id: [u8; KEY_LEN],
    pub index: u32,
}

impl MessageEnvelope<'_> {
    fn fields_ok(&self) -> bool {
        self.epoch >= 1
            && (MEGOLM_MIN..=MEGOLM_MAX).contains(&self.megolm.len())
            && !is_zero(&self.group)
            && !is_zero(&self.sender_device)
            && !is_zero(&self.session_id)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if !self.fields_ok() {
            return Err(Error::GroupHeader);
        }
        let len = u32::try_from(self.megolm.len()).map_err(|_| Error::GroupHeader)?;
        let mut out = Vec::with_capacity(MESSAGE_HEADER_LEN + self.megolm.len());
        out.extend_from_slice(&MESSAGE_MAGIC);
        out.push(GROUP_VERSION);
        out.extend_from_slice(&self.group);
        out.push(self.family.byte());
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.sender_device);
        out.extend_from_slice(&self.session_id);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(self.megolm);
        Ok(out)
    }

    pub fn megolm_message(&self) -> Result<MegolmMessage> {
        let message = MegolmMessage::from_bytes(self.megolm).map_err(|_| Error::GroupHeader)?;
        if self.megolm.first() != Some(&MEGOLM_TRUNCATED_VERSION)
            || message.to_bytes().as_slice() != self.megolm
        {
            return Err(Error::GroupHeader);
        }
        Ok(message)
    }

    pub fn verify_signature(&self) -> Result<u32> {
        let message = self.megolm_message()?;
        let signed = self.megolm.len() - SIGNATURE_LEN;
        let signature: [u8; SIGNATURE_LEN] = self.megolm[signed..]
            .try_into()
            .map_err(|_| Error::GroupHeader)?;
        verify(
            &self.session_id,
            &[],
            &self.megolm[..signed],
            &signature,
            Error::GroupHeader,
        )?;
        Ok(message.message_index())
    }
}

pub fn parse_message(bytes: &[u8]) -> Result<MessageEnvelope<'_>> {
    if bytes.len() < MESSAGE_HEADER_LEN + MEGOLM_MIN || bytes.len() > MESSAGE_MAX {
        return Err(Error::GroupHeader);
    }
    let mut reader = Reader::new(bytes, Error::GroupHeader);
    reader.magic(MESSAGE_MAGIC, GROUP_VERSION)?;
    let group: Id = reader.array()?;
    let family = Family::from_byte(reader.u8()?).ok_or(Error::GroupHeader)?;
    let epoch = reader.u32()?;
    let sender_device: Id = reader.array()?;
    let session_id: [u8; KEY_LEN] = reader.array()?;
    let len = usize::try_from(reader.u32()?).map_err(|_| Error::GroupHeader)?;
    if !(MEGOLM_MIN..=MEGOLM_MAX).contains(&len) {
        return Err(Error::GroupHeader);
    }
    let megolm = reader.take(len)?;
    reader.finish()?;
    let envelope = MessageEnvelope {
        group,
        family,
        epoch,
        sender_device,
        session_id,
        megolm,
    };
    if envelope.fields_ok() {
        Ok(envelope)
    } else {
        Err(Error::GroupHeader)
    }
}

pub fn message_header(bytes: &[u8]) -> Result<MessageHeader> {
    let envelope = parse_message(bytes)?;
    let index = envelope.verify_signature()?;
    Ok(MessageHeader {
        group: envelope.group,
        family: envelope.family,
        epoch: envelope.epoch,
        sender_device: envelope.sender_device,
        session_id: envelope.session_id,
        index,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::group::tests::GROUP;
    use crate::record::tests::photo_set;
    use vodozemac::megolm::{GroupSession, SessionConfig};

    pub(crate) fn text_record(text: &str) -> GroupRecord {
        GroupRecord {
            kind: GroupRecordKind::Text,
            message_id: [0x11; 16],
            from_user: [0x12; 16],
            group: GROUP,
            epoch: 2,
            sent_at: 1_800_000_000_000,
            text: Zeroizing::new(text.to_owned()),
            photos: None,
        }
    }

    pub(crate) fn sealed(session: &mut GroupSession, plaintext: &[u8]) -> Vec<u8> {
        let megolm = session.encrypt(plaintext).to_bytes();
        let session_id: [u8; 32] = session.session_key().to_bytes()[133..165]
            .try_into()
            .unwrap_or([0; 32]);
        MessageEnvelope {
            group: GROUP,
            family: Family::Group,
            epoch: 2,
            sender_device: [0x13; 16],
            session_id,
            megolm: &megolm,
        }
        .encode()
        .unwrap_or_default()
    }

    #[test]
    fn group_records_round_trip_and_refuse_dm_kinds() {
        let record = text_record("hello group");
        let bytes = record.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(bytes.len(), RECORD_HEADER_LEN + 2 + 11);
        assert_eq!(GroupRecord::parse(&bytes), Ok(record.clone()));
        let photos = GroupRecord {
            kind: GroupRecordKind::Photos,
            text: Zeroizing::new(String::new()),
            photos: Some(photo_set(4)),
            ..record.clone()
        };
        let encoded = photos.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(GroupRecord::parse(&encoded), Ok(photos));
        let mut dm_kind = bytes.to_vec();
        dm_kind[0] = 0x01;
        assert_eq!(GroupRecord::parse(&dm_kind), Err(Error::GroupHeader));
        let mut zero_epoch = bytes.to_vec();
        zero_epoch[49..53].fill(0);
        assert_eq!(GroupRecord::parse(&zero_epoch), Err(Error::Decrypt));
        assert_eq!(
            GroupRecord {
                epoch: 0,
                ..record.clone()
            }
            .encode(),
            Err(Error::Text)
        );
        assert_eq!(text_record(" untrimmed").encode(), Err(Error::Text));
        let mut extended = bytes.to_vec();
        extended.push(0);
        assert_eq!(GroupRecord::parse(&extended), Err(Error::Decrypt));
        assert_eq!(
            crate::record::Record::parse(&bytes).err(),
            Some(Error::Header)
        );
    }

    #[test]
    fn message_headers_verify_the_session_signature() {
        let mut session = GroupSession::new(SessionConfig::version_1());
        let first = sealed(&mut session, &[7u8; 256]);
        let second = sealed(&mut session, &[8u8; 256]);
        let header = message_header(&first).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            (header.group, header.family, header.epoch, header.index),
            (GROUP, Family::Group, 2, 0)
        );
        assert_eq!(message_header(&second).map(|h| h.index), Ok(1));
        for index in [
            MESSAGE_HEADER_LEN,
            MESSAGE_HEADER_LEN + 3,
            first.len() - 70,
            first.len() - 1,
        ] {
            let mut bad = first.clone();
            bad[index] ^= 0x01;
            assert_eq!(
                message_header(&bad).err(),
                Some(Error::GroupHeader),
                "{index}"
            );
        }
        let other = GroupSession::new(SessionConfig::version_1());
        let mut foreign = first.clone();
        foreign[42..74].copy_from_slice(&other.session_key().to_bytes()[133..165]);
        assert_eq!(message_header(&foreign).err(), Some(Error::GroupHeader));
        for (index, value) in [(0usize, b'X'), (4, 2), (21, 3), (25, 0)] {
            let mut bad = first.clone();
            bad[index] = value;
            assert_eq!(
                parse_message(&bad).err(),
                Some(Error::GroupHeader),
                "{index}"
            );
        }
        let mut longer = first.clone();
        longer.push(0);
        assert_eq!(parse_message(&longer).err(), Some(Error::GroupHeader));
        assert_eq!(
            parse_message(&first[..first.len() - 1]).err(),
            Some(Error::GroupHeader)
        );
        let mut zero_session = first.clone();
        zero_session[42..74].fill(0);
        assert_eq!(parse_message(&zero_session).err(), Some(Error::GroupHeader));
    }
}
