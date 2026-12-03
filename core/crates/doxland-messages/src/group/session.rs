use core::fmt;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use vodozemac::megolm::{
    GroupSession, GroupSessionPickle, InboundGroupSession, InboundGroupSessionPickle,
    SessionConfig, SessionKey,
};
use zeroize::Zeroizing;

use crate::bytes::{Id, KEY_LEN, is_zero};
use crate::error::{Error, Result};
use crate::group::copy::{KeyShare, SESSION_KEY_LEN, StateKey};
use crate::group::message::{GroupRecord, MessageEnvelope, parse_message};
use crate::group::report::check_commitment;
use crate::group::{Family, SESSION_MESSAGES_MAX, SESSION_MINUTES_MAX};
use crate::record::{FK_LEN, unpad};

pub const SESSION_PICKLE_MAX: usize = 65_536;
const PICKLE_VERSION: u8 = 1;
const SESSION_ID_OFFSET: usize = 1 + 4 + 128;
const EXPORTED_KEY_LEN: usize = SESSION_ID_OFFSET + KEY_LEN;

fn key_at(bytes: &[u8], len: usize) -> Result<[u8; KEY_LEN]> {
    if bytes.len() != len {
        return Err(Error::GroupKey);
    }
    bytes[SESSION_ID_OFFSET..SESSION_ID_OFFSET + KEY_LEN]
        .try_into()
        .map_err(|_| Error::GroupKey)
}

fn session_id_of(key: &SessionKey) -> Result<[u8; KEY_LEN]> {
    key_at(&Zeroizing::new(key.to_bytes()), SESSION_KEY_LEN)
}

fn inbound_id(inner: &InboundGroupSession) -> Result<[u8; KEY_LEN]> {
    let exported = Zeroizing::new(inner.export_at_first_known_index().to_bytes());
    key_at(&exported, EXPORTED_KEY_LEN)
}

fn bounded(pickle: &[u8]) -> Result<&[u8]> {
    if pickle.is_empty() || pickle.len() > SESSION_PICKLE_MAX {
        Err(Error::Session)
    } else {
        Ok(pickle)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SenderPickle {
    v: u8,
    group: Id,
    family: u8,
    epoch: u32,
    created: u32,
    shared: Vec<Id>,
    session: GroupSessionPickle,
}

pub struct SenderSession {
    inner: GroupSession,
    group: Id,
    family: Family,
    epoch: u32,
    created: u32,
    shared: BTreeSet<Id>,
}

impl fmt::Debug for SenderSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderSession")
            .field("epoch", &self.epoch)
            .field("index", &self.inner.message_index())
            .finish_non_exhaustive()
    }
}

impl SenderSession {
    pub fn new(group: Id, family: Family, epoch: u32, created: u32) -> Result<SenderSession> {
        SenderSession::from_parts(
            GroupSession::new(SessionConfig::version_1()),
            group,
            family,
            epoch,
            created,
        )
    }

    pub(crate) fn from_parts(
        inner: GroupSession,
        group: Id,
        family: Family,
        epoch: u32,
        created: u32,
    ) -> Result<SenderSession> {
        if is_zero(&group) || epoch == 0 || inner.session_config() != SessionConfig::version_1() {
            return Err(Error::GroupKey);
        }
        Ok(SenderSession {
            inner,
            group,
            family,
            epoch,
            created,
            shared: BTreeSet::new(),
        })
    }

    pub fn restore(pickle: &[u8]) -> Result<SenderSession> {
        let parsed: SenderPickle =
            serde_json::from_slice(bounded(pickle)?).map_err(|_| Error::Session)?;
        let family = Family::from_byte(parsed.family).ok_or(Error::Session)?;
        if parsed.v != PICKLE_VERSION || parsed.shared.iter().any(|id| is_zero(id)) {
            return Err(Error::Session);
        }
        let mut session = SenderSession::from_parts(
            GroupSession::from_pickle(parsed.session),
            parsed.group,
            family,
            parsed.epoch,
            parsed.created,
        )
        .map_err(|_| Error::Session)?;
        session.shared = parsed.shared.into_iter().collect();
        Ok(session)
    }

    pub fn pickle(&self) -> Result<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(&SenderPickle {
            v: PICKLE_VERSION,
            group: self.group,
            family: self.family.byte(),
            epoch: self.epoch,
            created: self.created,
            shared: self.shared.iter().copied().collect(),
            session: self.inner.pickle(),
        })
        .map(Zeroizing::new)
        .map_err(|_| Error::Session)
    }

    pub fn group(&self) -> Id {
        self.group
    }

    pub fn family(&self) -> Family {
        self.family
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn index(&self) -> u32 {
        self.inner.message_index()
    }

    pub fn session_id(&self) -> Result<[u8; KEY_LEN]> {
        session_id_of(&self.inner.session_key())
    }

    pub fn session_key(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.inner.session_key().to_bytes())
    }

    pub fn expired(&self, now_minute: u32) -> bool {
        self.inner.message_index() >= SESSION_MESSAGES_MAX
            || now_minute >= self.created.saturating_add(SESSION_MINUTES_MAX)
    }

    pub fn shared(&self) -> Vec<Id> {
        self.shared.iter().copied().collect()
    }

    pub fn held_outside(&self, recipients: &[Id]) -> bool {
        self.shared
            .iter()
            .any(|device| !recipients.contains(device))
    }

    pub fn missing(&self, recipients: &[Id]) -> Vec<Id> {
        recipients
            .iter()
            .filter(|device| !self.shared.contains(*device))
            .copied()
            .collect()
    }

    pub fn mark_shared(&mut self, device: Id) -> Result<()> {
        if is_zero(&device) {
            return Err(Error::GroupKey);
        }
        self.shared.insert(device);
        Ok(())
    }

    pub fn share(&self, from_user: Id, to_user: Id, state_key: Option<StateKey>) -> KeyShare {
        KeyShare {
            group: self.group,
            family: self.family,
            epoch: self.epoch,
            from_user,
            to_user,
            state_key,
            session_key: Some(self.session_key()),
        }
    }

    pub fn encrypt(
        &mut self,
        plaintext: &[u8],
        sender_device: &Id,
        recipients: &[Id],
        now_minute: u32,
    ) -> Result<Vec<u8>> {
        let (_, record) = unpad(plaintext).map_err(|_| Error::Text)?;
        let parsed = GroupRecord::parse(record).map_err(|_| Error::Text)?;
        if parsed.group != self.group || parsed.epoch != self.epoch {
            return Err(Error::GroupHeader);
        }
        if self.expired(now_minute)
            || self.held_outside(recipients)
            || !self.missing(recipients).is_empty()
            || recipients.contains(sender_device)
        {
            return Err(Error::GroupKey);
        }
        let session_id = self.session_id()?;
        let megolm = self.inner.encrypt(plaintext).to_bytes();
        MessageEnvelope {
            group: self.group,
            family: self.family,
            epoch: self.epoch,
            sender_device: *sender_device,
            session_id,
            megolm: &megolm,
        }
        .encode()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InboundPickle {
    v: u8,
    group: Id,
    family: u8,
    epoch: u32,
    session_id: [u8; KEY_LEN],
    claims: Vec<(Id, Id)>,
    session: InboundGroupSessionPickle,
}

pub struct InboundSession {
    inner: InboundGroupSession,
    group: Id,
    family: Family,
    epoch: u32,
    session_id: [u8; KEY_LEN],
    claims: BTreeSet<(Id, Id)>,
}

impl fmt::Debug for InboundSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboundSession")
            .field("epoch", &self.epoch)
            .field("first_known_index", &self.inner.first_known_index())
            .finish_non_exhaustive()
    }
}

pub struct OpenedGroupMessage {
    pub record: GroupRecord,
    pub record_bytes: Zeroizing<Vec<u8>>,
    pub fk: Zeroizing<[u8; FK_LEN]>,
    pub index: u32,
    pub sender_device: Id,
}

impl fmt::Debug for OpenedGroupMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedGroupMessage")
            .field("record", &self.record)
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl InboundSession {
    pub fn from_share(share: &KeyShare, sender_device: &Id) -> Result<InboundSession> {
        let bytes = share.session_key.as_ref().ok_or(Error::GroupKey)?;
        let key = SessionKey::from_bytes(bytes).map_err(|_| Error::GroupKey)?;
        if is_zero(sender_device) || is_zero(&share.from_user) || share.epoch == 0 {
            return Err(Error::GroupKey);
        }
        let session_id = session_id_of(&key)?;
        let mut claims = BTreeSet::new();
        claims.insert((share.from_user, *sender_device));
        Ok(InboundSession {
            inner: InboundGroupSession::new(&key, SessionConfig::version_1()),
            group: share.group,
            family: share.family,
            epoch: share.epoch,
            session_id,
            claims,
        })
    }

    pub fn restore(pickle: &[u8]) -> Result<InboundSession> {
        let parsed: InboundPickle =
            serde_json::from_slice(bounded(pickle)?).map_err(|_| Error::Session)?;
        let family = Family::from_byte(parsed.family).ok_or(Error::Session)?;
        let inner = InboundGroupSession::from_pickle(parsed.session);
        let claims: BTreeSet<(Id, Id)> = parsed.claims.into_iter().collect();
        let known_id = inbound_id(&inner).is_ok_and(|id| id == parsed.session_id);
        if parsed.v != PICKLE_VERSION
            || !known_id
            || is_zero(&parsed.group)
            || parsed.epoch == 0
            || claims.is_empty()
            || claims
                .iter()
                .any(|(user, device)| is_zero(user) || is_zero(device))
        {
            return Err(Error::Session);
        }
        Ok(InboundSession {
            inner,
            group: parsed.group,
            family,
            epoch: parsed.epoch,
            session_id: parsed.session_id,
            claims,
        })
    }

    pub fn pickle(&self) -> Result<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(&InboundPickle {
            v: PICKLE_VERSION,
            group: self.group,
            family: self.family.byte(),
            epoch: self.epoch,
            session_id: self.session_id,
            claims: self.claims.iter().copied().collect(),
            session: self.inner.pickle(),
        })
        .map(Zeroizing::new)
        .map_err(|_| Error::Session)
    }

    pub fn group(&self) -> Id {
        self.group
    }

    pub fn family(&self) -> Family {
        self.family
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn session_id(&self) -> [u8; KEY_LEN] {
        self.session_id
    }

    pub fn first_known_index(&self) -> u32 {
        self.inner.first_known_index()
    }

    pub fn claims(&self) -> Vec<(Id, Id)> {
        self.claims.iter().copied().collect()
    }

    pub fn absorb(&mut self, mut other: InboundSession) -> Result<()> {
        if other.session_id != self.session_id
            || other.group != self.group
            || other.family != self.family
            || other.epoch != self.epoch
        {
            return Err(Error::GroupKey);
        }
        let merged = self.inner.merge(&mut other.inner).ok_or(Error::GroupKey)?;
        self.inner = merged;
        self.claims.append(&mut other.claims);
        Ok(())
    }

    pub fn advance_to(&mut self, index: u32) -> bool {
        self.inner.advance_to(index)
    }

    pub fn decrypt(&mut self, dxgm: &[u8], c_f: &[u8; 32]) -> Result<OpenedGroupMessage> {
        let envelope = parse_message(dxgm)?;
        if envelope.group != self.group
            || envelope.family != self.family
            || envelope.epoch != self.epoch
            || envelope.session_id != self.session_id
        {
            return Err(Error::GroupHeader);
        }
        let message = envelope.megolm_message()?;
        let decrypted = self.inner.decrypt(&message).map_err(|_| Error::Decrypt)?;
        let plaintext = Zeroizing::new(decrypted.plaintext);
        let (fk, record_bytes) = unpad(&plaintext)?;
        let record = GroupRecord::parse(record_bytes)?;
        if record.group != envelope.group || record.epoch != envelope.epoch {
            return Err(Error::GroupHeader);
        }
        if !self
            .claims
            .contains(&(record.from_user, envelope.sender_device))
        {
            return Err(Error::GroupKey);
        }
        check_commitment(&fk, record_bytes, c_f)?;
        Ok(OpenedGroupMessage {
            record,
            record_bytes: Zeroizing::new(record_bytes.to_vec()),
            fk,
            index: decrypted.message_index,
            sender_device: envelope.sender_device,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::message::GroupRecordKind;
    use crate::group::report::commitment;
    use crate::group::tests::GROUP;
    use crate::record::pad;

    const ANA: Id = [0xA1; 16];
    const ANA_PHONE: Id = [0xA2; 16];
    const BO: Id = [0xB1; 16];
    const BO_LAPTOP: Id = [0xB2; 16];
    const CY: Id = [0xC1; 16];
    const CY_TABLET: Id = [0xC2; 16];

    fn plaintext(from: Id, epoch: u32, text: &str) -> (Zeroizing<Vec<u8>>, [u8; 32]) {
        let record = GroupRecord {
            kind: GroupRecordKind::Text,
            message_id: [0x0E; 16],
            from_user: from,
            group: GROUP,
            epoch,
            sent_at: 1_800_000_000_000,
            text: Zeroizing::new(text.to_owned()),
            photos: None,
        }
        .encode()
        .unwrap_or_else(|_| unreachable!());
        let fk = [0x5F; 32];
        let c_f = commitment(&fk, &record).unwrap_or_else(|_| unreachable!());
        (pad(&fk, &record).unwrap_or_else(|_| unreachable!()), c_f)
    }

    fn sender(recipients: &[Id]) -> SenderSession {
        let mut session =
            SenderSession::new(GROUP, Family::Group, 1, 1_000).unwrap_or_else(|_| unreachable!());
        for device in recipients {
            session
                .mark_shared(*device)
                .unwrap_or_else(|_| unreachable!());
        }
        session
    }

    #[test]
    fn messages_open_only_for_their_claimed_sender() {
        let mut outbound = sender(&[BO_LAPTOP]);
        let share = outbound.share(ANA, BO, None);
        let passed_on = outbound.share(BO, CY, None);
        let mut inbound =
            InboundSession::from_share(&share, &ANA_PHONE).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            inbound.session_id(),
            outbound.session_id().unwrap_or([0; 32])
        );
        let (plain, c_f) = plaintext(ANA, 1, "hello all");
        let dxgm = outbound
            .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
            .unwrap_or_else(|_| unreachable!());
        let opened = inbound
            .decrypt(&dxgm, &c_f)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.record.text.as_str(), "hello all");
        assert_eq!(opened.index, 0);
        assert_eq!(
            inbound.decrypt(&dxgm, &[0; 32]).err(),
            Some(Error::GroupFrank)
        );
        let mut relayed =
            InboundSession::from_share(&passed_on, &BO_LAPTOP).unwrap_or_else(|_| unreachable!());
        assert_eq!(relayed.decrypt(&dxgm, &c_f).err(), Some(Error::GroupKey));
        let (impersonated, impersonated_c_f) = plaintext(BO, 1, "it was me");
        let forged = outbound
            .encrypt(&impersonated, &ANA_PHONE, &[BO_LAPTOP], 1_001)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            inbound.decrypt(&forged, &impersonated_c_f).err(),
            Some(Error::GroupKey)
        );
        let (other_epoch, _) = plaintext(ANA, 2, "later");
        assert_eq!(
            outbound
                .encrypt(&other_epoch, &ANA_PHONE, &[BO_LAPTOP], 1_001)
                .err(),
            Some(Error::GroupHeader)
        );
    }

    #[test]
    fn senders_refuse_sessions_held_outside_the_recipients() {
        let mut outbound = sender(&[BO_LAPTOP, CY_TABLET]);
        let (plain, _) = plaintext(ANA, 1, "after the removal");
        assert_eq!(
            outbound
                .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
                .err(),
            Some(Error::GroupKey)
        );
        assert!(outbound.held_outside(&[BO_LAPTOP]));
        assert_eq!(
            outbound
                .encrypt(
                    &plain,
                    &ANA_PHONE,
                    &[BO_LAPTOP, CY_TABLET, [0xD2; 16]],
                    1_001
                )
                .err(),
            Some(Error::GroupKey)
        );
        assert_eq!(outbound.missing(&[BO_LAPTOP, [0xD2; 16]]), vec![[0xD2; 16]]);
        assert!(
            outbound
                .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP, CY_TABLET], 1_001)
                .is_ok()
        );
        assert_eq!(
            outbound
                .encrypt(
                    &plain,
                    &ANA_PHONE,
                    &[BO_LAPTOP, CY_TABLET],
                    1_000 + SESSION_MINUTES_MAX
                )
                .err(),
            Some(Error::GroupKey)
        );
    }

    #[test]
    fn sessions_end_after_one_hundred_messages() {
        let mut outbound = sender(&[BO_LAPTOP]);
        let (plain, _) = plaintext(ANA, 1, "count");
        for _ in 0..SESSION_MESSAGES_MAX {
            assert!(
                outbound
                    .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
                    .is_ok()
            );
        }
        assert!(outbound.expired(1_001));
        assert_eq!(
            outbound
                .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
                .err(),
            Some(Error::GroupKey)
        );
    }

    #[test]
    fn advanced_sessions_cannot_open_processed_messages() {
        let mut outbound = sender(&[BO_LAPTOP]);
        let share = outbound.share(ANA, BO, None);
        let mut inbound =
            InboundSession::from_share(&share, &ANA_PHONE).unwrap_or_else(|_| unreachable!());
        let (plain, c_f) = plaintext(ANA, 1, "once");
        let first = outbound
            .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
            .unwrap_or_else(|_| unreachable!());
        let second = outbound
            .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
            .unwrap_or_else(|_| unreachable!());
        assert!(inbound.decrypt(&first, &c_f).is_ok());
        assert!(inbound.advance_to(1));
        assert_eq!(inbound.first_known_index(), 1);
        assert_eq!(inbound.decrypt(&first, &c_f).err(), Some(Error::Decrypt));
        assert!(inbound.decrypt(&second, &c_f).is_ok());
        let pickle = inbound.pickle().unwrap_or_else(|_| unreachable!());
        let mut restored = InboundSession::restore(&pickle).unwrap_or_else(|_| unreachable!());
        assert_eq!(restored.decrypt(&first, &c_f).err(), Some(Error::Decrypt));
        assert!(restored.decrypt(&second, &c_f).is_ok());
    }

    #[test]
    fn duplicate_shares_merge_to_the_earliest_index_and_union_claims() {
        let mut outbound = sender(&[BO_LAPTOP]);
        let early = outbound.share(ANA, BO, None);
        let (plain, _) = plaintext(ANA, 1, "tick");
        assert!(
            outbound
                .encrypt(&plain, &ANA_PHONE, &[BO_LAPTOP], 1_001)
                .is_ok()
        );
        let late = outbound.share(ANA, BO, None);
        let mut first =
            InboundSession::from_share(&late, &ANA_PHONE).unwrap_or_else(|_| unreachable!());
        let second =
            InboundSession::from_share(&early, &[0xA3; 16]).unwrap_or_else(|_| unreachable!());
        assert_eq!(first.first_known_index(), 1);
        assert_eq!(first.absorb(second), Ok(()));
        assert_eq!(first.first_known_index(), 0);
        assert_eq!(first.claims().len(), 2);
        let foreign = sender(&[BO_LAPTOP]).share(ANA, BO, None);
        let other =
            InboundSession::from_share(&foreign, &ANA_PHONE).unwrap_or_else(|_| unreachable!());
        assert_eq!(first.absorb(other).err(), Some(Error::GroupKey));
    }

    #[test]
    fn pickles_keep_their_context_and_bounds() {
        let outbound = sender(&[BO_LAPTOP]);
        let pickle = outbound.pickle().unwrap_or_else(|_| unreachable!());
        let restored = SenderSession::restore(&pickle).unwrap_or_else(|_| unreachable!());
        assert_eq!(restored.shared(), vec![BO_LAPTOP]);
        assert_eq!(restored.session_id(), outbound.session_id());
        assert!(InboundSession::restore(&pickle).is_err());
        assert!(SenderSession::restore(b"{}").is_err());
        assert!(SenderSession::restore(&vec![b' '; SESSION_PICKLE_MAX + 1]).is_err());
        let inbound = InboundSession::from_share(&outbound.share(ANA, BO, None), &ANA_PHONE)
            .unwrap_or_else(|_| unreachable!());
        let inbound_pickle = inbound.pickle().unwrap_or_else(|_| unreachable!());
        assert!(SenderSession::restore(&inbound_pickle).is_err());
        assert!(crate::device::Session::restore(&inbound_pickle).is_err());
        let mut text = String::from_utf8(inbound_pickle.to_vec()).unwrap_or_default();
        text = text.replacen("\"epoch\":1", "\"epoch\":0", 1);
        assert!(InboundSession::restore(text.as_bytes()).is_err());
    }
}
