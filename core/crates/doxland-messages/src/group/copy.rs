use core::fmt;

use vodozemac::megolm::SessionKey;
use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, SIGNATURE_LEN, is_zero};
use crate::envelope::{OlmType, checked_header, parse_olm_within};
use crate::error::{Error, Result};
use crate::group::epoch::EpochRecord;
use crate::group::state::{CONTENT_MAX, SignedState};
use crate::group::{Family, GROUP_VERSION, KEY_WAIT_MINUTES, KID_LEN, key_id};

pub const COPY_MAGIC: [u8; 4] = *b"DXGK";
pub const COPY_HEADER_LEN: usize = 4 + 1 + 1 + ID_LEN + ID_LEN + 4;
pub const COPY_OLM_MAX: usize = 2_560;
pub const COPY_MAX: usize = COPY_HEADER_LEN + COPY_OLM_MAX;
pub const SHARE_OLM_MAX: usize = 1_023;
pub const SHARE_PLAIN_LEN: usize = 512;
pub const INVITATION_PLAIN_LEN: usize = 2_048;
pub const KIND_KEY_SHARE: u8 = 0x10;
pub const KIND_INVITATION: u8 = 0x13;
pub const SESSION_KEY_LEN: usize = 229;
pub const PART_STATE_KEY: u8 = 0b01;
pub const PART_SESSION: u8 = 0b10;
pub const SHARE_FIXED_LEN: usize = 1 + ID_LEN + 1 + 4 + 2 * ID_LEN + 1;
pub const INVITATION_FIXED_LEN: usize = 1 + ID_LEN + 1 + 2 * ID_LEN + 2 + SIGNATURE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyEnvelope<'a> {
    pub olm_type: OlmType,
    pub sender_device: Id,
    pub group: Id,
    pub olm: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CopyHeader {
    pub olm_type: OlmType,
    pub sender_device: Id,
    pub group: Id,
    pub olm_len: usize,
}

pub fn build_copy(
    olm_type: OlmType,
    sender_device: &Id,
    group: &Id,
    olm: &[u8],
) -> Result<Vec<u8>> {
    if olm.is_empty() || olm.len() > COPY_OLM_MAX || is_zero(sender_device) || is_zero(group) {
        return Err(Error::GroupHeader);
    }
    let len = u32::try_from(olm.len()).map_err(|_| Error::GroupHeader)?;
    let mut out = Vec::with_capacity(COPY_HEADER_LEN + olm.len());
    out.extend_from_slice(&COPY_MAGIC);
    out.push(GROUP_VERSION);
    out.push(olm_type.byte());
    out.extend_from_slice(sender_device);
    out.extend_from_slice(group);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(olm);
    Ok(out)
}

pub fn parse_copy(bytes: &[u8]) -> Result<CopyEnvelope<'_>> {
    if bytes.len() <= COPY_HEADER_LEN || bytes.len() > COPY_MAX {
        return Err(Error::GroupHeader);
    }
    let mut reader = Reader::new(bytes, Error::GroupHeader);
    reader.magic(COPY_MAGIC, GROUP_VERSION)?;
    let olm_type = OlmType::from_byte(reader.u8()?).ok_or(Error::GroupHeader)?;
    let sender_device: Id = reader.array()?;
    let group: Id = reader.array()?;
    let len = usize::try_from(reader.u32()?).map_err(|_| Error::GroupHeader)?;
    if len == 0 || len > COPY_OLM_MAX || is_zero(&sender_device) || is_zero(&group) {
        return Err(Error::GroupHeader);
    }
    let olm = reader.take(len)?;
    reader.finish()?;
    Ok(CopyEnvelope {
        olm_type,
        sender_device,
        group,
        olm,
    })
}

pub fn copy_header(bytes: &[u8]) -> Result<CopyHeader> {
    let copy = parse_copy(bytes)?;
    let message =
        parse_olm_within(copy.olm_type, copy.olm, COPY_OLM_MAX).map_err(|_| Error::GroupHeader)?;
    checked_header(copy.olm_type, &message).map_err(|_| Error::GroupHeader)?;
    Ok(CopyHeader {
        olm_type: copy.olm_type,
        sender_device: copy.sender_device,
        group: copy.group,
        olm_len: copy.olm.len(),
    })
}

pub struct StateKey {
    pub gsk: Zeroizing<[u8; KEY_LEN]>,
    pub kid: [u8; KID_LEN],
}

impl fmt::Debug for StateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateKey")
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

pub struct KeyShare {
    pub group: Id,
    pub family: Family,
    pub epoch: u32,
    pub from_user: Id,
    pub to_user: Id,
    pub state_key: Option<StateKey>,
    pub session_key: Option<Zeroizing<Vec<u8>>>,
}

impl fmt::Debug for KeyShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyShare")
            .field("family", &self.family)
            .field("epoch", &self.epoch)
            .field("state_key", &self.state_key.is_some())
            .field("session_key", &self.session_key.is_some())
            .finish_non_exhaustive()
    }
}

fn session_key_ok(bytes: &[u8]) -> bool {
    bytes.len() == SESSION_KEY_LEN && SessionKey::from_bytes(bytes).is_ok()
}

impl KeyShare {
    pub fn parts(&self) -> u8 {
        let state = if self.state_key.is_some() {
            PART_STATE_KEY
        } else {
            0
        };
        let session = if self.session_key.is_some() {
            PART_SESSION
        } else {
            0
        };
        state | session
    }

    fn check_shape(&self) -> Result<()> {
        let state_ok = match (&self.state_key, self.family) {
            (Some(state), Family::Group) => {
                key_id(&state.gsk, &self.group, self.epoch).is_ok_and(|kid| kid == state.kid)
            }
            (Some(_), Family::Crew) => false,
            (None, _) => true,
        };
        let session_ok = self
            .session_key
            .as_ref()
            .is_none_or(|bytes| session_key_ok(bytes));
        if self.parts() != 0
            && state_ok
            && session_ok
            && self.epoch >= 1
            && !is_zero(&self.group)
            && !is_zero(&self.from_user)
            && !is_zero(&self.to_user)
        {
            Ok(())
        } else {
            Err(Error::GroupKey)
        }
    }

    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.check_shape()?;
        let mut out = Zeroizing::new(Vec::with_capacity(
            SHARE_FIXED_LEN + KEY_LEN + KID_LEN + SESSION_KEY_LEN,
        ));
        out.push(KIND_KEY_SHARE);
        out.extend_from_slice(&self.group);
        out.push(self.family.byte());
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.from_user);
        out.extend_from_slice(&self.to_user);
        out.push(self.parts());
        if let Some(state) = &self.state_key {
            out.extend_from_slice(state.gsk.as_slice());
            out.extend_from_slice(&state.kid);
        }
        if let Some(session) = &self.session_key {
            out.extend_from_slice(session);
        }
        Ok(out)
    }

    pub fn parse(record: &[u8]) -> Result<KeyShare> {
        let mut reader = Reader::new(record, Error::GroupKey);
        if reader.u8()? != KIND_KEY_SHARE {
            return Err(Error::GroupKey);
        }
        let group: Id = reader.array()?;
        let family = Family::from_byte(reader.u8()?).ok_or(Error::GroupKey)?;
        let epoch = reader.u32()?;
        let from_user: Id = reader.array()?;
        let to_user: Id = reader.array()?;
        let parts = reader.u8()?;
        if parts & !(PART_STATE_KEY | PART_SESSION) != 0 {
            return Err(Error::GroupKey);
        }
        let state_key = if parts & PART_STATE_KEY == 0 {
            None
        } else {
            Some(StateKey {
                gsk: Zeroizing::new(reader.array()?),
                kid: reader.array()?,
            })
        };
        let session_key = if parts & PART_SESSION == 0 {
            None
        } else {
            Some(Zeroizing::new(reader.take(SESSION_KEY_LEN)?.to_vec()))
        };
        reader.finish()?;
        let share = KeyShare {
            group,
            family,
            epoch,
            from_user,
            to_user,
            state_key,
            session_key,
        };
        share.check_shape()?;
        Ok(share)
    }

    pub fn accept(&self, context: &ShareContext<'_>) -> Result<()> {
        let epoch = context
            .epochs
            .iter()
            .find(|epoch| epoch.record.epoch == self.epoch)
            .ok_or(Error::GroupKey)?;
        let current = context
            .epochs
            .iter()
            .map(|epoch| epoch.record.epoch)
            .max()
            .ok_or(Error::GroupKey)?;
        let fresh = self.epoch == current
            || (self.epoch.checked_add(1) == Some(current)
                && context.epochs.iter().any(|newer| {
                    newer.record.epoch == current
                        && context.now_minute
                            <= newer.record.minute.saturating_add(KEY_WAIT_MINUTES)
                }));
        let state_ok = self
            .state_key
            .as_ref()
            .is_none_or(|state| state.kid == epoch.record.kid);
        if self.group != context.group
            || self.family != context.family
            || epoch.record.group != context.group
            || epoch.record.family != context.family
            || self.to_user != context.me
            || !context.sender_listed
            || epoch.members.binary_search(&self.from_user).is_err()
            || !fresh
            || !state_ok
        {
            return Err(Error::GroupKey);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedEpoch {
    pub record: EpochRecord,
    pub members: Vec<Id>,
}

#[derive(Debug, Clone, Copy)]
pub struct ShareContext<'a> {
    pub group: Id,
    pub family: Family,
    pub me: Id,
    pub sender_listed: bool,
    pub epochs: &'a [VerifiedEpoch],
    pub now_minute: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    pub group: Id,
    pub inviter: Id,
    pub to_user: Id,
    pub state: SignedState,
}

impl fmt::Debug for Invitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invitation")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Invitation {
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let content = self.state.content_bytes();
        if is_zero(&self.group)
            || is_zero(&self.inviter)
            || is_zero(&self.to_user)
            || self.state.content.group != self.group
            || content.len() > CONTENT_MAX
        {
            return Err(Error::GroupKey);
        }
        let len = u16::try_from(content.len()).map_err(|_| Error::GroupKey)?;
        let mut out = Zeroizing::new(Vec::with_capacity(INVITATION_FIXED_LEN + content.len()));
        out.push(KIND_INVITATION);
        out.extend_from_slice(&self.group);
        out.push(Family::Group.byte());
        out.extend_from_slice(&self.inviter);
        out.extend_from_slice(&self.to_user);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(&self.state.signature);
        Ok(out)
    }

    pub fn parse(record: &[u8]) -> Result<Invitation> {
        let mut reader = Reader::new(record, Error::GroupKey);
        if reader.u8()? != KIND_INVITATION {
            return Err(Error::GroupKey);
        }
        let group: Id = reader.array()?;
        if Family::from_byte(reader.u8()?) != Some(Family::Group) {
            return Err(Error::GroupKey);
        }
        let inviter: Id = reader.array()?;
        let to_user: Id = reader.array()?;
        let len = usize::from(reader.u16()?);
        if len > CONTENT_MAX {
            return Err(Error::GroupKey);
        }
        let content = reader.take(len)?;
        let signature: [u8; SIGNATURE_LEN] = reader.array()?;
        reader.finish()?;
        let state = SignedState::from_parts(content, &signature).map_err(|_| Error::GroupKey)?;
        let invitation = Invitation {
            group,
            inviter,
            to_user,
            state,
        };
        if invitation.encode()?.as_slice() == record {
            Ok(invitation)
        } else {
            Err(Error::GroupKey)
        }
    }
}

pub fn pad_control(record: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let total = match record.first() {
        Some(&KIND_KEY_SHARE) => SHARE_PLAIN_LEN,
        Some(&KIND_INVITATION) => INVITATION_PLAIN_LEN,
        _ => return Err(Error::GroupKey),
    };
    if record.len() + 4 > total {
        return Err(Error::GroupKey);
    }
    let len = u32::try_from(record.len()).map_err(|_| Error::GroupKey)?;
    let mut out = Zeroizing::new(Vec::with_capacity(total));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(record);
    out.resize(total, 0);
    Ok(out)
}

pub fn unpad_control(plaintext: &[u8]) -> Result<&[u8]> {
    let mut reader = Reader::new(plaintext, Error::GroupKey);
    let len = usize::try_from(reader.u32()?).map_err(|_| Error::GroupKey)?;
    let record = reader.take(len)?;
    let expected = match record.first() {
        Some(&KIND_KEY_SHARE) => SHARE_PLAIN_LEN,
        Some(&KIND_INVITATION) => INVITATION_PLAIN_LEN,
        _ => return Err(Error::GroupKey),
    };
    if plaintext.len() != expected || !is_zero(&plaintext[4 + len..]) {
        return Err(Error::GroupKey);
    }
    Ok(record)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::group::tests::GROUP;

    pub(crate) fn session_key() -> Zeroizing<Vec<u8>> {
        let session =
            vodozemac::megolm::GroupSession::new(vodozemac::megolm::SessionConfig::version_1());
        Zeroizing::new(session.session_key().to_bytes())
    }

    fn share(parts: u8) -> KeyShare {
        let gsk = [0x21u8; 32];
        KeyShare {
            group: GROUP,
            family: Family::Group,
            epoch: 3,
            from_user: [1; 16],
            to_user: [2; 16],
            state_key: (parts & PART_STATE_KEY != 0).then(|| StateKey {
                gsk: Zeroizing::new(gsk),
                kid: key_id(&gsk, &GROUP, 3).unwrap_or_default(),
            }),
            session_key: (parts & PART_SESSION != 0).then(session_key),
        }
    }

    #[test]
    fn key_shares_round_trip_for_every_part_set() {
        for parts in [PART_STATE_KEY, PART_SESSION, PART_STATE_KEY | PART_SESSION] {
            let record = share(parts).encode().unwrap_or_else(|_| unreachable!());
            let parsed = KeyShare::parse(&record).unwrap_or_else(|_| unreachable!());
            assert_eq!(parsed.parts(), parts);
            assert_eq!(
                parsed.encode().map(|bytes| bytes.to_vec()),
                Ok(record.to_vec())
            );
            let padded = pad_control(&record).unwrap_or_else(|_| unreachable!());
            assert_eq!(padded.len(), SHARE_PLAIN_LEN);
            assert_eq!(unpad_control(&padded), Ok(record.as_slice()));
            let mut extended = record.to_vec();
            extended.push(0);
            assert_eq!(KeyShare::parse(&extended).err(), Some(Error::GroupKey));
            assert_eq!(
                KeyShare::parse(&record[..record.len() - 1]).err(),
                Some(Error::GroupKey)
            );
        }
        assert_eq!(share(0).encode().err(), Some(Error::GroupKey));
        let mut crew = share(PART_STATE_KEY | PART_SESSION);
        crew.family = Family::Crew;
        assert_eq!(crew.encode().err(), Some(Error::GroupKey));
        crew.state_key = None;
        assert!(crew.encode().is_ok());
        let mut wrong_kid = share(PART_STATE_KEY);
        if let Some(state) = &mut wrong_kid.state_key {
            state.kid[0] ^= 1;
        }
        assert_eq!(wrong_kid.encode().err(), Some(Error::GroupKey));
        let mut bad_key = share(PART_SESSION);
        if let Some(key) = &mut bad_key.session_key {
            key[200] ^= 1;
        }
        assert_eq!(bad_key.encode().err(), Some(Error::GroupKey));
        let mut stray = share(PART_SESSION)
            .encode()
            .unwrap_or_else(|_| unreachable!())
            .to_vec();
        stray[SHARE_FIXED_LEN - 1] |= 0x04;
        assert_eq!(KeyShare::parse(&stray).err(), Some(Error::GroupKey));
    }

    #[test]
    fn control_padding_is_exact() {
        let record = share(PART_SESSION)
            .encode()
            .unwrap_or_else(|_| unreachable!());
        let padded = pad_control(&record).unwrap_or_else(|_| unreachable!());
        let mut dirty = padded.to_vec();
        dirty[SHARE_PLAIN_LEN - 1] = 1;
        assert_eq!(unpad_control(&dirty), Err(Error::GroupKey));
        let mut longer = padded.to_vec();
        longer.push(0);
        assert_eq!(unpad_control(&longer), Err(Error::GroupKey));
        assert_eq!(
            unpad_control(&padded[..SHARE_PLAIN_LEN - 1]),
            Err(Error::GroupKey)
        );
        let mut wrong_kind = record.to_vec();
        wrong_kind[0] = 0x01;
        assert_eq!(pad_control(&wrong_kind).err(), Some(Error::GroupKey));
        assert_eq!(
            pad_control(&vec![KIND_KEY_SHARE; SHARE_PLAIN_LEN - 3]).err(),
            Some(Error::GroupKey)
        );
        assert!(pad_control(&vec![KIND_KEY_SHARE; SHARE_PLAIN_LEN - 4]).is_ok());
    }

    #[test]
    fn copy_framing_is_bounded() {
        let olm = vec![3u8; 64];
        let copy = build_copy(OlmType::Normal, &[4; 16], &GROUP, &olm).unwrap_or_default();
        assert_eq!(copy.len(), COPY_HEADER_LEN + 64);
        let parsed = parse_copy(&copy).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            (parsed.sender_device, parsed.group, parsed.olm),
            ([4; 16], GROUP, olm.as_slice())
        );
        assert_eq!(copy_header(&copy), Err(Error::GroupHeader));
        assert_eq!(
            build_copy(OlmType::Normal, &[0; 16], &GROUP, &olm),
            Err(Error::GroupHeader)
        );
        assert_eq!(
            build_copy(OlmType::Normal, &[4; 16], &[0; 16], &olm),
            Err(Error::GroupHeader)
        );
        assert_eq!(
            build_copy(OlmType::Normal, &[4; 16], &GROUP, &[]),
            Err(Error::GroupHeader)
        );
        assert!(build_copy(OlmType::PreKey, &[4; 16], &GROUP, &vec![1; COPY_OLM_MAX]).is_ok());
        assert_eq!(
            build_copy(
                OlmType::PreKey,
                &[4; 16],
                &GROUP,
                &vec![1; COPY_OLM_MAX + 1]
            ),
            Err(Error::GroupHeader)
        );
        let mut longer = copy.clone();
        longer.push(0);
        assert_eq!(parse_copy(&longer).err(), Some(Error::GroupHeader));
        assert_eq!(
            parse_copy(&copy[..copy.len() - 1]).err(),
            Some(Error::GroupHeader)
        );
        for (index, value) in [(0usize, b'X'), (4, 2), (5, 2)] {
            let mut bad = copy.clone();
            bad[index] = value;
            assert_eq!(parse_copy(&bad).err(), Some(Error::GroupHeader), "{index}");
        }
        let mut dxdm = copy.clone();
        dxdm[..4].copy_from_slice(b"DXDM");
        assert_eq!(parse_copy(&dxdm).err(), Some(Error::GroupHeader));
    }
}
