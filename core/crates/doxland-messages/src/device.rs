use core::fmt;

use serde::{Deserialize, Serialize};
use vodozemac::Curve25519PublicKey;
use vodozemac::olm::{Account, AccountPickle, OlmMessage, SessionConfig, SessionPickle};
use zeroize::Zeroizing;

use crate::bytes::{Id, KEY_LEN, is_zero};
use crate::envelope::{OLM_MAX, OlmType, checked_header, parse_olm, parse_olm_within};
use crate::error::{Error, Result};
use crate::group::copy::{COPY_OLM_MAX, KIND_KEY_SHARE, SHARE_OLM_MAX, unpad_control};
use crate::prekey::{PREKEY_LEN, PrekeyKind, assemble_prekey, prekey_message};
use crate::record::unpad;

pub const ONE_TIME_BATCH_MAX: usize = 50;
pub const ACCOUNT_PICKLE_MAX: usize = 262_144;
pub const SESSION_PICKLE_MAX: usize = 1_048_576;

pub struct Device {
    account: Account,
    user: Id,
    id: Id,
}

impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Device(..)")
    }
}

pub struct Session {
    inner: vodozemac::olm::Session,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(..)")
    }
}

pub struct Inbound {
    pub session: Session,
    pub plaintext: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for Inbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Inbound(..)")
    }
}

pub struct GroupChannel {
    inner: vodozemac::olm::Session,
}

impl fmt::Debug for GroupChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GroupChannel(..)")
    }
}

pub struct GroupInbound {
    pub channel: GroupChannel,
    pub plaintext: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for GroupInbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GroupInbound(..)")
    }
}

const GROUP_CONTEXT: &str = "group";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelPickle {
    context: String,
    session: SessionPickle,
}

fn public_key(bytes: &[u8; KEY_LEN], error: Error) -> Result<Curve25519PublicKey> {
    if is_zero(bytes) {
        return Err(error);
    }
    Ok(Curve25519PublicKey::from_bytes(*bytes))
}

fn olm_type(code: usize) -> Result<OlmType> {
    match code {
        0 => Ok(OlmType::PreKey),
        1 => Ok(OlmType::Normal),
        _ => Err(Error::Session),
    }
}

impl Device {
    pub fn create(user: Id, id: Id) -> Result<Device> {
        if is_zero(&user) || is_zero(&id) {
            return Err(Error::Identity);
        }
        Ok(Device {
            account: Account::new(),
            user,
            id,
        })
    }

    pub fn restore(user: Id, id: Id, pickle: &[u8]) -> Result<Device> {
        if is_zero(&user) || is_zero(&id) || pickle.is_empty() || pickle.len() > ACCOUNT_PICKLE_MAX
        {
            return Err(Error::Identity);
        }
        let pickle: AccountPickle = serde_json::from_slice(pickle).map_err(|_| Error::Identity)?;
        Ok(Device {
            account: Account::from_pickle(pickle),
            user,
            id,
        })
    }

    pub fn pickle(&self) -> Result<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(&self.account.pickle())
            .map(Zeroizing::new)
            .map_err(|_| Error::Identity)
    }

    pub fn identity_key(&self) -> [u8; KEY_LEN] {
        self.account.curve25519_key().to_bytes()
    }

    pub fn signing_key(&self) -> [u8; KEY_LEN] {
        *self.account.ed25519_key().as_bytes()
    }

    pub(crate) fn signed(
        &self,
        kind: PrekeyKind,
        key: &Curve25519PublicKey,
    ) -> Result<[u8; PREKEY_LEN]> {
        let key = key.to_bytes();
        let signature = self
            .account
            .sign(prekey_message(&self.user, &self.id, kind, &key))
            .to_bytes();
        assemble_prekey(kind, &key, &signature)
    }

    pub fn one_time_keys(&mut self, count: usize) -> Result<Vec<u8>> {
        if !(1..=ONE_TIME_BATCH_MAX).contains(&count) {
            return Err(Error::Prekey);
        }
        let created = self.account.generate_one_time_keys(count).created;
        if created.len() != count {
            return Err(Error::Prekey);
        }
        let mut out = Vec::with_capacity(count * PREKEY_LEN);
        for key in &created {
            out.extend_from_slice(&self.signed(PrekeyKind::OneTime, key)?);
        }
        Ok(out)
    }

    pub fn fallback_key(&mut self) -> Result<[u8; PREKEY_LEN]> {
        self.account.generate_fallback_key();
        let keys = self.account.fallback_key();
        let mut values = keys.values();
        match (values.next(), values.next()) {
            (Some(key), None) => self.signed(PrekeyKind::Fallback, key),
            _ => Err(Error::Prekey),
        }
    }

    pub fn mark_published(&mut self) {
        self.account.mark_keys_as_published();
    }

    pub fn unpublished_one_time_keys(&self) -> Result<Vec<u8>> {
        let mut keys: Vec<_> = self.account.one_time_keys().into_iter().collect();
        if keys.len() > self.account.max_number_of_one_time_keys() {
            return Err(Error::Prekey);
        }
        keys.sort_unstable_by_key(|(id, _)| *id);
        let mut out = Vec::with_capacity(keys.len() * PREKEY_LEN);
        for (_, key) in &keys {
            out.extend_from_slice(&self.signed(PrekeyKind::OneTime, key)?);
        }
        Ok(out)
    }

    pub fn unpublished_fallback_key(&self) -> Result<Option<[u8; PREKEY_LEN]>> {
        let keys = self.account.fallback_key();
        let mut values = keys.values();
        match (values.next(), values.next()) {
            (None, _) => Ok(None),
            (Some(key), None) => self.signed(PrekeyKind::Fallback, key).map(Some),
            (Some(_), Some(_)) => Err(Error::Prekey),
        }
    }

    pub fn stored_one_time_keys(&self) -> usize {
        self.account.stored_one_time_key_count()
    }

    fn outbound_session(
        &self,
        peer_ik: &[u8; KEY_LEN],
        prekey: &[u8; KEY_LEN],
    ) -> Result<vodozemac::olm::Session> {
        let identity = public_key(peer_ik, Error::Prekey)?;
        let key = public_key(prekey, Error::Prekey)?;
        if identity == self.account.curve25519_key() {
            return Err(Error::Prekey);
        }
        self.account
            .create_outbound_session(SessionConfig::version_1(), identity, key)
            .map_err(|_| Error::Prekey)
    }

    fn inbound_session(
        &mut self,
        peer_ik: &[u8; KEY_LEN],
        olm: &[u8],
        max: usize,
    ) -> Result<(vodozemac::olm::Session, Zeroizing<Vec<u8>>)> {
        let identity = public_key(peer_ik, Error::Header)?;
        let message = parse_olm_within(OlmType::PreKey, olm, max)?;
        checked_header(OlmType::PreKey, &message)?;
        let OlmMessage::PreKey(pre_key) = message else {
            return Err(Error::Header);
        };
        if pre_key.identity_key() != identity {
            return Err(Error::Header);
        }
        let created = self
            .account
            .create_inbound_session(SessionConfig::version_1(), identity, &pre_key)
            .map_err(|_| Error::Session)?;
        Ok((created.session, Zeroizing::new(created.plaintext)))
    }

    pub fn outbound(&self, peer_ik: &[u8; KEY_LEN], prekey: &[u8; KEY_LEN]) -> Result<Session> {
        self.outbound_session(peer_ik, prekey)
            .map(|inner| Session { inner })
    }

    pub fn inbound(&mut self, peer_ik: &[u8; KEY_LEN], olm: &[u8]) -> Result<Inbound> {
        let (inner, plaintext) = self.inbound_session(peer_ik, olm, OLM_MAX)?;
        Ok(Inbound {
            session: Session { inner },
            plaintext,
        })
    }

    pub fn outbound_group(
        &self,
        peer_ik: &[u8; KEY_LEN],
        prekey: &[u8; KEY_LEN],
    ) -> Result<GroupChannel> {
        self.outbound_session(peer_ik, prekey)
            .map(|inner| GroupChannel { inner })
    }

    pub fn inbound_group(&mut self, peer_ik: &[u8; KEY_LEN], olm: &[u8]) -> Result<GroupInbound> {
        let (inner, plaintext) = self.inbound_session(peer_ik, olm, COPY_OLM_MAX)?;
        unpad_control(&plaintext).map_err(|_| Error::GroupKey)?;
        Ok(GroupInbound {
            channel: GroupChannel { inner },
            plaintext,
        })
    }
}

impl GroupChannel {
    pub fn restore(pickle: &[u8]) -> Result<GroupChannel> {
        if pickle.is_empty() || pickle.len() > SESSION_PICKLE_MAX {
            return Err(Error::Session);
        }
        let pickle: ChannelPickle = serde_json::from_slice(pickle).map_err(|_| Error::Session)?;
        if pickle.context != GROUP_CONTEXT {
            return Err(Error::Session);
        }
        let inner = vodozemac::olm::Session::from_pickle(pickle.session);
        if inner.session_config() == SessionConfig::version_1() {
            Ok(GroupChannel { inner })
        } else {
            Err(Error::Session)
        }
    }

    pub fn pickle(&self) -> Result<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(&ChannelPickle {
            context: GROUP_CONTEXT.to_owned(),
            session: self.inner.pickle(),
        })
        .map(Zeroizing::new)
        .map_err(|_| Error::Session)
    }

    pub fn id(&self) -> String {
        self.inner.session_id()
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<(OlmType, Vec<u8>)> {
        let record = unpad_control(plaintext).map_err(|_| Error::GroupKey)?;
        let limit = if record.first() == Some(&KIND_KEY_SHARE) {
            SHARE_OLM_MAX
        } else {
            COPY_OLM_MAX
        };
        let message = self.inner.encrypt(plaintext).map_err(|_| Error::Session)?;
        let (code, bytes) = message.to_parts();
        let kind = olm_type(code)?;
        if bytes.is_empty() || bytes.len() > limit {
            return Err(Error::GroupKey);
        }
        checked_header(kind, &message)?;
        Ok((kind, bytes))
    }

    pub fn decrypt(&mut self, kind: OlmType, olm: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let message = parse_olm_within(kind, olm, COPY_OLM_MAX)?;
        checked_header(kind, &message)?;
        let plaintext = self
            .inner
            .decrypt(&message)
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt)?;
        unpad_control(&plaintext).map_err(|_| Error::GroupKey)?;
        Ok(plaintext)
    }
}

impl Session {
    pub fn restore(pickle: &[u8]) -> Result<Session> {
        if pickle.is_empty() || pickle.len() > SESSION_PICKLE_MAX {
            return Err(Error::Session);
        }
        let pickle: SessionPickle = serde_json::from_slice(pickle).map_err(|_| Error::Session)?;
        let inner = vodozemac::olm::Session::from_pickle(pickle);
        if inner.session_config() == SessionConfig::version_1() {
            Ok(Session { inner })
        } else {
            Err(Error::Session)
        }
    }

    pub fn pickle(&self) -> Result<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(&self.inner.pickle())
            .map(Zeroizing::new)
            .map_err(|_| Error::Session)
    }

    pub fn id(&self) -> String {
        self.inner.session_id()
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<(OlmType, Vec<u8>)> {
        unpad(plaintext).map_err(|_| Error::Decrypt)?;
        let message = self.inner.encrypt(plaintext).map_err(|_| Error::Session)?;
        let (code, bytes) = message.to_parts();
        let kind = olm_type(code)?;
        if bytes.is_empty() || bytes.len() > OLM_MAX {
            return Err(Error::Session);
        }
        checked_header(kind, &message)?;
        Ok((kind, bytes))
    }

    pub fn decrypt(&mut self, kind: OlmType, olm: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let message = parse_olm(kind, olm)?;
        checked_header(kind, &message)?;
        self.inner
            .decrypt(&message)
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prekey::verify_prekey;
    use crate::record::pad;

    const ALICE: Id = [0xA1; 16];
    const BOB: Id = [0xB0; 16];

    fn padded(text: &[u8]) -> Zeroizing<Vec<u8>> {
        pad(&[7; 32], text).unwrap_or_else(|_| unreachable!())
    }

    fn device(user: Id, id: u8) -> Device {
        Device::create(user, [id; 16]).unwrap_or_else(|_| unreachable!())
    }

    #[test]
    fn signed_prekeys_verify_under_the_device_signing_key() {
        let mut bob = device(BOB, 2);
        let keys = bob.one_time_keys(3).unwrap_or_else(|_| unreachable!());
        assert_eq!(keys.len(), 3 * PREKEY_LEN);
        for chunk in keys.chunks_exact(PREKEY_LEN) {
            let prekey = verify_prekey(chunk, &BOB, &[2; 16], &bob.signing_key())
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(prekey.kind, PrekeyKind::OneTime);
            assert!(verify_prekey(chunk, &ALICE, &[2; 16], &bob.signing_key()).is_err());
        }
        let fallback = bob.fallback_key().unwrap_or_else(|_| unreachable!());
        let prekey = verify_prekey(&fallback, &BOB, &[2; 16], &bob.signing_key())
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(prekey.kind, PrekeyKind::Fallback);
        assert_eq!(bob.one_time_keys(0).err(), Some(Error::Prekey));
        assert_eq!(
            bob.one_time_keys(ONE_TIME_BATCH_MAX + 1).err(),
            Some(Error::Prekey)
        );
        assert!(Device::create([0; 16], [1; 16]).is_err());
    }

    #[test]
    fn sessions_round_trip_and_survive_pickling() {
        let alice = device(ALICE, 1);
        let mut bob = device(BOB, 2);
        let keys = bob.one_time_keys(1).unwrap_or_else(|_| unreachable!());
        bob.mark_published();
        let prekey = verify_prekey(&keys, &BOB, &[2; 16], &bob.signing_key())
            .unwrap_or_else(|_| unreachable!());
        let mut outbound = alice
            .outbound(&bob.identity_key(), &prekey.key)
            .unwrap_or_else(|_| unreachable!());
        let (kind, olm) = outbound
            .encrypt(&padded(b"first"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(kind, OlmType::PreKey);
        assert!(outbound.encrypt(b"not padded").is_err());
        let restored_bob = bob.pickle().unwrap_or_else(|_| unreachable!());
        let mut bob =
            Device::restore(BOB, [2; 16], &restored_bob).unwrap_or_else(|_| unreachable!());
        assert!(bob.inbound(&[9; 32], &olm).is_err());
        let inbound = bob
            .inbound(&alice.identity_key(), &olm)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(inbound.plaintext.as_slice(), padded(b"first").as_slice());
        assert_eq!(inbound.session.id(), outbound.id());
        assert!(bob.inbound(&alice.identity_key(), &olm).is_err());
        let pickled = inbound.session.pickle().unwrap_or_else(|_| unreachable!());
        let mut bob_session = Session::restore(&pickled).unwrap_or_else(|_| unreachable!());
        let (kind, reply) = bob_session
            .encrypt(&padded(b"reply"))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(kind, OlmType::Normal);
        let opened = outbound
            .decrypt(kind, &reply)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.as_slice(), padded(b"reply").as_slice());
        assert!(outbound.decrypt(kind, &reply).is_err());
        assert!(outbound.decrypt(OlmType::PreKey, &reply).is_err());
        assert!(Session::restore(b"{}").is_err());
        assert!(Device::restore(BOB, [2; 16], b"[]").is_err());
    }
}
