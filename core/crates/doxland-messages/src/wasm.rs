use core::fmt;

use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use crate::bytes::{Id, KEY_LEN, NONCE_LEN, is_zero};
use crate::crew::{
    self, Action, EpochRecord, GrantTarget, KID_LEN, LogEntry, PasteEntry, PinnedKeys, ROOT_ID_LEN,
    Role,
};
use crate::device::{self, Inbound as DeviceInbound};
use crate::envelope::{self, OlmType};
use crate::error::Error;
use crate::frank;
use crate::history::CrewHistory;
use crate::identity::{self, IdentityKeys, IdentitySecrets};
use crate::prekey;
use crate::record::{self, FK_LEN, Record, RecordKind};
use crate::roster::{self, DEVICE_ENTRY_LEN, DEVICES_MAX, Roster};
use crate::store;
use crate::text::{TITLE_RECORD_LEN, clean_text, parse_title_record};

macro_rules! redacted_debug {
    ($($name:ident),+) => {
        $(impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        })+
    };
}

redacted_debug!(
    IdentityDraft,
    Aki1View,
    DxidView,
    Identity,
    RosterView,
    Device,
    PrekeyView,
    Session,
    Inbound,
    DxdmView,
    Opened,
    RecordView,
    CrewLog,
    EpochView,
    Akc1View,
    Cpe1View,
    Cpe1Record
);

pub(crate) fn fail(error: Error) -> JsError {
    JsError::new(error.code())
}

pub(crate) fn array<const N: usize>(bytes: &[u8], error: Error) -> Result<[u8; N], JsError> {
    bytes.try_into().map_err(|_| fail(error))
}

pub(crate) fn id(bytes: &[u8], error: Error) -> Result<Id, JsError> {
    let out: Id = array(bytes, error)?;
    if is_zero(&out) {
        return Err(fail(error));
    }
    Ok(out)
}

pub(crate) fn secret(bytes: Vec<u8>, error: Error) -> Result<Zeroizing<[u8; KEY_LEN]>, JsError> {
    let bytes = Zeroizing::new(bytes);
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    if bytes.len() != KEY_LEN {
        return Err(fail(error));
    }
    out.copy_from_slice(&bytes);
    if is_zero(out.as_slice()) {
        return Err(fail(error));
    }
    Ok(out)
}

#[wasm_bindgen]
pub fn store_info(user: &[u8], store: &str, record_id: &str) -> Result<Vec<u8>, JsError> {
    store::store_info(&id(user, Error::Header)?, store, record_id).map_err(fail)
}

#[wasm_bindgen]
pub fn store_aad(
    user: &[u8],
    device: &[u8],
    store: &str,
    record_id: &str,
    version: u64,
) -> Result<Vec<u8>, JsError> {
    let device: Id = array(device, Error::Header)?;
    store::store_aad(
        &id(user, Error::Header)?,
        &device,
        store,
        record_id,
        version,
    )
    .map_err(fail)
}

#[wasm_bindgen]
pub struct IdentityDraft {
    keys: IdentityKeys,
    secrets: IdentitySecrets,
}

#[wasm_bindgen]
impl IdentityDraft {
    #[wasm_bindgen(constructor)]
    pub fn new(
        user: &[u8],
        aik_version: u32,
        aik_seed: Vec<u8>,
        aek_secret: Vec<u8>,
    ) -> Result<IdentityDraft, JsError> {
        let user = id(user, Error::Identity)?;
        let seed = secret(aik_seed, Error::Random)?;
        let aek = secret(aek_secret, Error::Random)?;
        let secrets = IdentitySecrets::new(*seed, *aek).map_err(fail)?;
        if aik_version == 0 {
            return Err(fail(Error::Identity));
        }
        Ok(IdentityDraft {
            keys: secrets.keys(user, aik_version),
            secrets,
        })
    }

    pub fn aik_pub(&self) -> Vec<u8> {
        self.keys.aik.to_vec()
    }

    pub fn aek_pub(&self) -> Vec<u8> {
        self.keys.aek.to_vec()
    }

    pub fn dxid(&self) -> Result<Vec<u8>, JsError> {
        self.secrets
            .identity(self.keys.user, self.keys.aik_version)
            .map(|statement| statement.to_vec())
            .map_err(fail)
    }

    pub fn aki1_info(&self) -> Vec<u8> {
        identity::identity_info(self.keys.aik_version)
    }

    pub fn aki1_aad(&self) -> Vec<u8> {
        identity::identity_aad(&self.keys)
    }

    pub fn aki1_plaintext(&self) -> Vec<u8> {
        self.secrets.plaintext().to_vec()
    }

    pub fn aki1_assemble(&self, nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
        let nonce: [u8; NONCE_LEN] = array(nonce, Error::Identity)?;
        identity::assemble_identity_secrets(self.keys.aik_version, &nonce, ciphertext)
            .map(|sealed| sealed.to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct Aki1View {
    parts: identity::SealedIdentity,
}

#[wasm_bindgen]
impl Aki1View {
    pub fn aik_version(&self) -> u32 {
        self.parts.aik_version
    }

    pub fn nonce(&self) -> Vec<u8> {
        self.parts.nonce.to_vec()
    }

    pub fn ciphertext(&self) -> Vec<u8> {
        self.parts.sealed.to_vec()
    }
}

#[wasm_bindgen]
pub fn aki1_parse(bytes: &[u8]) -> Result<Aki1View, JsError> {
    identity::parse_identity_secrets(bytes)
        .map(|parts| Aki1View { parts })
        .map_err(fail)
}

#[wasm_bindgen]
pub struct DxidView {
    keys: IdentityKeys,
}

#[wasm_bindgen]
impl DxidView {
    pub fn user(&self) -> Vec<u8> {
        self.keys.user.to_vec()
    }

    pub fn aik_version(&self) -> u32 {
        self.keys.aik_version
    }

    pub fn aik_pub(&self) -> Vec<u8> {
        self.keys.aik.to_vec()
    }

    pub fn aek_pub(&self) -> Vec<u8> {
        self.keys.aek.to_vec()
    }

    pub fn aki1_info(&self) -> Vec<u8> {
        identity::identity_info(self.keys.aik_version)
    }

    pub fn aki1_aad(&self) -> Vec<u8> {
        identity::identity_aad(&self.keys)
    }
}

#[wasm_bindgen]
pub fn dxid_parse(bytes: &[u8], user: &[u8]) -> Result<DxidView, JsError> {
    let user = id(user, Error::Identity)?;
    let keys = identity::parse_identity(bytes).map_err(fail)?;
    if keys.user != user {
        return Err(fail(Error::Identity));
    }
    Ok(DxidView { keys })
}

fn pinned_from(statement: &[u8], subject: &Id) -> Result<PinnedKeys, JsError> {
    let keys = identity::parse_identity(statement).map_err(|_| fail(Error::CrewLog))?;
    if keys.user != *subject {
        return Err(fail(Error::CrewLog));
    }
    Ok(PinnedKeys {
        aik: keys.aik,
        aek: keys.aek,
        aik_version: keys.aik_version,
    })
}

#[wasm_bindgen]
pub struct Identity {
    pub(crate) keys: IdentityKeys,
    pub(crate) secrets: IdentitySecrets,
}

#[wasm_bindgen]
impl Identity {
    pub fn open(dxid: &DxidView, secrets: Vec<u8>) -> Result<Identity, JsError> {
        let plaintext = Zeroizing::new(secrets);
        let secrets = IdentitySecrets::from_plaintext(&plaintext).map_err(fail)?;
        if secrets.aik() != dxid.keys.aik || secrets.aek() != dxid.keys.aek {
            return Err(fail(Error::Identity));
        }
        Ok(Identity {
            keys: dxid.keys,
            secrets,
        })
    }

    pub fn sign_roster(&self, roster: &[u8]) -> Result<Vec<u8>, JsError> {
        let parsed = roster::parse_roster_body(roster).map_err(fail)?;
        if parsed.user != self.keys.user || parsed.aik_version != self.keys.aik_version {
            return Err(fail(Error::Roster));
        }
        parsed.sign(&self.secrets).map_err(fail)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn log_entry(
        &self,
        crew_id: &[u8],
        seq: u64,
        prev: &[u8],
        minute: u32,
        action: u8,
        subject: &[u8],
        subject_dxid: Option<Vec<u8>>,
        role: u8,
    ) -> Result<Vec<u8>, JsError> {
        let action = Action::from_byte(action).ok_or_else(|| fail(Error::CrewLog))?;
        let subject = id(subject, Error::CrewLog)?;
        let keys = match (action, subject_dxid) {
            (Action::Create | Action::Add | Action::Reaffirm, Some(statement)) => {
                Some(pinned_from(&statement, &subject)?)
            }
            (Action::Create | Action::Add | Action::Reaffirm, None) => {
                return Err(fail(Error::CrewLog));
            }
            _ => None,
        };
        if action == Action::Create
            && (subject != self.keys.user
                || keys.is_none_or(|pinned| {
                    pinned.aik != self.keys.aik || pinned.aek != self.keys.aek
                }))
        {
            return Err(fail(Error::CrewLog));
        }
        LogEntry {
            crew: id(crew_id, Error::CrewLog)?,
            seq,
            prev: array(prev, Error::CrewLog)?,
            minute,
            actor: self.keys.user,
            action,
            subject,
            keys,
            role: Role::from_byte(role).ok_or_else(|| fail(Error::CrewLog))?,
        }
        .sign(&self.secrets)
        .map(|entry| entry.to_vec())
        .map_err(fail)
    }

    pub fn epoch_record(
        &self,
        crew_id: &[u8],
        epoch: u32,
        kid: &[u8],
        log_seq: u64,
        linked: bool,
    ) -> Result<Vec<u8>, JsError> {
        EpochRecord {
            crew: id(crew_id, Error::CrewEpoch)?,
            epoch,
            kid: array(kid, Error::CrewEpoch)?,
            log_seq,
            linked,
            rotator: self.keys.user,
        }
        .sign(&self.secrets)
        .map(|record| record.to_vec())
        .map_err(fail)
    }

    pub fn open_grant(
        &self,
        grant: &[u8],
        crew_id: &[u8],
        epoch: u32,
        kid: &[u8],
    ) -> Result<Vec<u8>, JsError> {
        let target = GrantTarget {
            crew: id(crew_id, Error::CrewKey)?,
            epoch,
            recipient: self.keys.user,
            recipient_aik_version: self.keys.aik_version,
            kid: array(kid, Error::CrewKey)?,
        };
        crew::open_grant(&self.secrets, grant, &target)
            .map(|key| key.to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub fn roster_build(
    user: &[u8],
    aik_version: u32,
    roster_version: u64,
    devices: &[u8],
) -> Result<Vec<u8>, JsError> {
    if devices.is_empty()
        || !devices.len().is_multiple_of(DEVICE_ENTRY_LEN)
        || devices.len() > DEVICES_MAX * DEVICE_ENTRY_LEN
    {
        return Err(fail(Error::Roster));
    }
    let mut list = Vec::with_capacity(devices.len() / DEVICE_ENTRY_LEN);
    for chunk in devices.chunks_exact(DEVICE_ENTRY_LEN) {
        list.push(roster::Device {
            id: array(&chunk[..16], Error::Roster)?,
            ik: array(&chunk[16..48], Error::Roster)?,
            sk: array(&chunk[48..80], Error::Roster)?,
            added_day: u32::from_be_bytes(array(&chunk[80..], Error::Roster)?),
        });
    }
    list.sort_by_key(|device| device.id);
    Roster {
        user: id(user, Error::Roster)?,
        aik_version,
        version: roster_version,
        devices: list,
    }
    .body()
    .map_err(fail)
}

#[wasm_bindgen]
pub struct RosterView {
    roster: Roster,
}

impl RosterView {
    fn device(&self, index: u32) -> Result<&roster::Device, JsError> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.roster.devices.get(index))
            .ok_or_else(|| fail(Error::Roster))
    }
}

#[wasm_bindgen]
impl RosterView {
    pub fn version(&self) -> u64 {
        self.roster.version
    }

    pub fn count(&self) -> u32 {
        u32::try_from(self.roster.devices.len()).unwrap_or(0)
    }

    pub fn device_id(&self, index: u32) -> Result<Vec<u8>, JsError> {
        self.device(index).map(|device| device.id.to_vec())
    }

    pub fn ik(&self, index: u32) -> Result<Vec<u8>, JsError> {
        self.device(index).map(|device| device.ik.to_vec())
    }

    pub fn sk(&self, index: u32) -> Result<Vec<u8>, JsError> {
        self.device(index).map(|device| device.sk.to_vec())
    }

    pub fn added_day(&self, index: u32) -> Result<u32, JsError> {
        self.device(index).map(|device| device.added_day)
    }
}

#[wasm_bindgen]
pub fn roster_verify(
    signed: &[u8],
    user: &[u8],
    aik_pub: &[u8],
    aik_version: u32,
    min_version: u64,
) -> Result<RosterView, JsError> {
    let aik: [u8; KEY_LEN] = array(aik_pub, Error::Roster)?;
    roster::verify_roster(
        signed,
        &aik,
        &id(user, Error::Roster)?,
        aik_version,
        min_version,
    )
    .map(|roster| RosterView { roster })
    .map_err(fail)
}

#[wasm_bindgen]
pub struct Device {
    pub(crate) inner: device::Device,
}

#[wasm_bindgen]
impl Device {
    pub fn create(user: &[u8], device_id: &[u8]) -> Result<Device, JsError> {
        device::Device::create(id(user, Error::Identity)?, id(device_id, Error::Identity)?)
            .map(|inner| Device { inner })
            .map_err(fail)
    }

    pub fn restore(user: &[u8], device_id: &[u8], pickle: Vec<u8>) -> Result<Device, JsError> {
        let pickle = Zeroizing::new(pickle);
        device::Device::restore(
            id(user, Error::Identity)?,
            id(device_id, Error::Identity)?,
            &pickle,
        )
        .map(|inner| Device { inner })
        .map_err(fail)
    }

    pub fn ik(&self) -> Vec<u8> {
        self.inner.identity_key().to_vec()
    }

    pub fn sk(&self) -> Vec<u8> {
        self.inner.signing_key().to_vec()
    }

    pub fn pickle(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .pickle()
            .map(|pickle| pickle.to_vec())
            .map_err(fail)
    }

    pub fn one_time_keys(&mut self, count: u32) -> Result<Vec<u8>, JsError> {
        let count = usize::try_from(count).map_err(|_| fail(Error::Prekey))?;
        self.inner.one_time_keys(count).map_err(fail)
    }

    pub fn fallback_key(&mut self) -> Result<Vec<u8>, JsError> {
        self.inner
            .fallback_key()
            .map(|key| key.to_vec())
            .map_err(fail)
    }

    pub fn mark_published(&mut self) {
        self.inner.mark_published();
    }

    pub fn unpublished_one_time_keys(&self) -> Result<Vec<u8>, JsError> {
        self.inner.unpublished_one_time_keys().map_err(fail)
    }

    pub fn unpublished_fallback_key(&self) -> Result<Option<Vec<u8>>, JsError> {
        self.inner
            .unpublished_fallback_key()
            .map(|key| key.map(|bytes| bytes.to_vec()))
            .map_err(fail)
    }

    pub fn stored_one_time_keys(&self) -> u32 {
        u32::try_from(self.inner.stored_one_time_keys()).unwrap_or(u32::MAX)
    }

    pub fn outbound(&self, peer_ik: &[u8], prekey: &[u8]) -> Result<Session, JsError> {
        self.inner
            .outbound(
                &array(peer_ik, Error::Prekey)?,
                &array(prekey, Error::Prekey)?,
            )
            .map(|inner| Session { inner })
            .map_err(fail)
    }

    pub fn inbound(&mut self, peer_ik: &[u8], olm: &[u8]) -> Result<Inbound, JsError> {
        self.inner
            .inbound(&array(peer_ik, Error::Header)?, olm)
            .map(|inbound: DeviceInbound| Inbound {
                session: Some(inbound.session),
                plaintext: inbound.plaintext,
            })
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct PrekeyView {
    kind: u8,
    key: [u8; KEY_LEN],
}

#[wasm_bindgen]
impl PrekeyView {
    pub fn kind(&self) -> u8 {
        self.kind
    }

    pub fn key(&self) -> Vec<u8> {
        self.key.to_vec()
    }
}

#[wasm_bindgen]
pub fn prekey_verify(
    dxok: &[u8],
    user: &[u8],
    device_id: &[u8],
    sk: &[u8],
) -> Result<PrekeyView, JsError> {
    let sk: [u8; KEY_LEN] = array(sk, Error::Prekey)?;
    prekey::verify_prekey(
        dxok,
        &id(user, Error::Prekey)?,
        &id(device_id, Error::Prekey)?,
        &sk,
    )
    .map(|prekey| PrekeyView {
        kind: prekey.kind.byte(),
        key: prekey.key,
    })
    .map_err(fail)
}

#[wasm_bindgen]
pub struct Session {
    pub(crate) inner: device::Session,
}

#[wasm_bindgen]
impl Session {
    pub fn restore(pickle: Vec<u8>) -> Result<Session, JsError> {
        let pickle = Zeroizing::new(pickle);
        device::Session::restore(&pickle)
            .map(|inner| Session { inner })
            .map_err(fail)
    }

    pub fn pickle(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .pickle()
            .map(|pickle| pickle.to_vec())
            .map_err(fail)
    }

    pub fn session_id(&self) -> String {
        self.inner.id()
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, JsError> {
        let (kind, olm) = self.inner.encrypt(plaintext).map_err(fail)?;
        let mut out = Vec::with_capacity(1 + olm.len());
        out.push(kind.byte());
        out.extend_from_slice(&olm);
        Ok(out)
    }

    pub fn decrypt(&mut self, olm_type: u8, olm: &[u8]) -> Result<Vec<u8>, JsError> {
        let kind = OlmType::from_byte(olm_type).ok_or_else(|| fail(Error::Header))?;
        self.inner
            .decrypt(kind, olm)
            .map(|plaintext| plaintext.to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct Inbound {
    session: Option<device::Session>,
    plaintext: Zeroizing<Vec<u8>>,
}

#[wasm_bindgen]
impl Inbound {
    pub fn session(&mut self) -> Result<Session, JsError> {
        self.session
            .take()
            .map(|inner| Session { inner })
            .ok_or_else(|| fail(Error::Session))
    }

    pub fn plaintext(&self) -> Vec<u8> {
        self.plaintext.to_vec()
    }
}

#[wasm_bindgen]
pub fn dxdm_build(olm_type: u8, sender_device: &[u8], olm: &[u8]) -> Result<Vec<u8>, JsError> {
    let kind = OlmType::from_byte(olm_type).ok_or_else(|| fail(Error::Header))?;
    let message = envelope::parse_olm(kind, olm).map_err(fail)?;
    envelope::checked_header(kind, &message).map_err(fail)?;
    envelope::build_envelope(kind, &id(sender_device, Error::Header)?, olm).map_err(fail)
}

#[wasm_bindgen]
pub struct DxdmView {
    olm_type: u8,
    sender_device: Id,
    olm: Vec<u8>,
    identity: Option<[u8; KEY_LEN]>,
    session_id: String,
}

#[wasm_bindgen]
impl DxdmView {
    pub fn olm_type(&self) -> u8 {
        self.olm_type
    }

    pub fn sender_device(&self) -> Vec<u8> {
        self.sender_device.to_vec()
    }

    pub fn olm(&self) -> Vec<u8> {
        self.olm.clone()
    }

    pub fn prekey_identity(&self) -> Result<Vec<u8>, JsError> {
        self.identity
            .map(|key| key.to_vec())
            .ok_or_else(|| fail(Error::Header))
    }

    pub fn prekey_session_id(&self) -> Result<String, JsError> {
        if self.identity.is_some() {
            Ok(self.session_id.clone())
        } else {
            Err(fail(Error::Header))
        }
    }
}

#[wasm_bindgen]
pub fn dxdm_parse(bytes: &[u8]) -> Result<DxdmView, JsError> {
    let parsed = envelope::parse_envelope(bytes).map_err(fail)?;
    let message = envelope::olm_message(&parsed).map_err(fail)?;
    let header = envelope::checked_header(parsed.olm_type, &message).map_err(fail)?;
    let session_id = match &message {
        vodozemac::olm::OlmMessage::PreKey(pre_key) => pre_key.session_id(),
        vodozemac::olm::OlmMessage::Normal(_) => String::new(),
    };
    Ok(DxdmView {
        olm_type: parsed.olm_type.byte(),
        sender_device: parsed.sender_device,
        olm: parsed.olm.to_vec(),
        identity: header.sender_identity,
        session_id,
    })
}

fn text_record(
    kind: RecordKind,
    ids: [&[u8]; 3],
    sent_at_ms: u64,
    text: &str,
    photos: Option<record::PhotoSet>,
) -> Result<Vec<u8>, JsError> {
    let text = clean_text(text, kind == RecordKind::Photos).map_err(fail)?;
    Record {
        kind,
        message_id: id(ids[0], Error::Header)?,
        from_user: id(ids[1], Error::Header)?,
        to_user: id(ids[2], Error::Header)?,
        sent_at: sent_at_ms,
        text,
        photos,
    }
    .encode()
    .map(|bytes| bytes.to_vec())
    .map_err(fail)
}

#[wasm_bindgen]
pub fn record_text(
    message_id: &[u8],
    from_user: &[u8],
    to_user: &[u8],
    sent_at_ms: u64,
    text: &str,
) -> Result<Vec<u8>, JsError> {
    text_record(
        RecordKind::Text,
        [message_id, from_user, to_user],
        sent_at_ms,
        text,
        None,
    )
}

#[wasm_bindgen]
pub fn record_photos(
    message_id: &[u8],
    from_user: &[u8],
    to_user: &[u8],
    sent_at_ms: u64,
    text: &str,
    photo_set: &[u8],
) -> Result<Vec<u8>, JsError> {
    let set = record::parse_photo_set(photo_set).map_err(|_| fail(Error::Text))?;
    text_record(
        RecordKind::Photos,
        [message_id, from_user, to_user],
        sent_at_ms,
        text,
        Some(set),
    )
}

#[wasm_bindgen]
pub fn plaintext_seal(fk: &[u8], record: &[u8]) -> Result<Vec<u8>, JsError> {
    let fk: Zeroizing<[u8; FK_LEN]> = Zeroizing::new(array(fk, Error::Random)?);
    Record::parse(record).map_err(|_| fail(Error::Text))?;
    record::pad(&fk, record)
        .map(|plaintext| plaintext.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub struct Opened {
    fk: Zeroizing<[u8; FK_LEN]>,
    record: Zeroizing<Vec<u8>>,
}

#[wasm_bindgen]
impl Opened {
    pub fn fk(&self) -> Vec<u8> {
        self.fk.to_vec()
    }

    pub fn record(&self) -> Vec<u8> {
        self.record.to_vec()
    }
}

#[wasm_bindgen]
pub fn plaintext_open(bytes: &[u8]) -> Result<Opened, JsError> {
    let (fk, record) = record::unpad(bytes).map_err(fail)?;
    Ok(Opened {
        fk,
        record: Zeroizing::new(record.to_vec()),
    })
}

#[wasm_bindgen]
pub struct RecordView {
    record: Record,
}

#[wasm_bindgen]
impl RecordView {
    pub fn kind(&self) -> u8 {
        self.record.kind.byte()
    }

    pub fn sent_at(&self) -> u64 {
        self.record.sent_at
    }

    pub fn message_id(&self) -> Vec<u8> {
        self.record.message_id.to_vec()
    }

    #[wasm_bindgen(js_name = from_user)]
    pub fn sender_user(&self) -> Vec<u8> {
        self.record.from_user.to_vec()
    }

    pub fn to_user(&self) -> Vec<u8> {
        self.record.to_user.to_vec()
    }

    pub fn text(&self) -> String {
        self.record.text.to_string()
    }

    pub fn photo_set(&self) -> Result<Vec<u8>, JsError> {
        match &self.record.photos {
            Some(set) => record::encode_photo_set(set)
                .map(|bytes| bytes.to_vec())
                .map_err(fail),
            None => Ok(Vec::new()),
        }
    }
}

#[wasm_bindgen]
pub fn record_parse(record: &[u8]) -> Result<RecordView, JsError> {
    Record::parse(record)
        .map(|record| RecordView { record })
        .map_err(|_| fail(Error::Header))
}

#[wasm_bindgen]
pub fn frank(fk: &[u8], record: &[u8]) -> Result<Vec<u8>, JsError> {
    let fk: Zeroizing<[u8; FK_LEN]> = Zeroizing::new(array(fk, Error::Frank)?);
    frank::commitment(&fk, record)
        .map(|commitment| commitment.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn frank_check(fk: &[u8], record: &[u8], c_f: &[u8]) -> bool {
    let (Ok(fk), Ok(c_f)) = (
        <[u8; FK_LEN]>::try_from(fk),
        <[u8; frank::COMMITMENT_LEN]>::try_from(c_f),
    ) else {
        return false;
    };
    let fk = Zeroizing::new(fk);
    frank::check_commitment(&fk, record, &c_f).is_ok()
}

#[wasm_bindgen]
pub fn safety_number(
    user_a: &[u8],
    aik_a: &[u8],
    user_b: &[u8],
    aik_b: &[u8],
) -> Result<String, JsError> {
    let a = (id(user_a, Error::Identity)?, array(aik_a, Error::Identity)?);
    let b = (id(user_b, Error::Identity)?, array(aik_b, Error::Identity)?);
    if a.0 == b.0 {
        return Err(fail(Error::Identity));
    }
    Ok(identity::safety_number((&a.0, &a.1), (&b.0, &b.1)))
}

#[wasm_bindgen]
pub struct CrewLog {
    pub(crate) history: CrewHistory,
}

#[wasm_bindgen]
impl CrewLog {
    #[wasm_bindgen(constructor)]
    pub fn new(crew_id: &[u8]) -> Result<CrewLog, JsError> {
        CrewHistory::new(id(crew_id, Error::CrewLog)?)
            .map(|history| CrewLog { history })
            .map_err(fail)
    }

    pub fn resume(checkpoint: &[u8]) -> Result<CrewLog, JsError> {
        CrewHistory::resume(checkpoint)
            .map(|history| CrewLog { history })
            .map_err(fail)
    }

    pub fn push(&mut self, entry: &[u8], subject_dxid: Option<Vec<u8>>) -> Result<(), JsError> {
        let pushed = match subject_dxid {
            Some(statement) => self.history.push(entry, Some(&statement)),
            None => self.history.push(entry, None),
        };
        pushed.map(|_| ()).map_err(fail)
    }

    pub fn seq(&self) -> Result<u64, JsError> {
        self.history.head_seq().map_err(fail)
    }

    pub fn head(&self) -> Vec<u8> {
        self.history.state().head.to_vec()
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>, JsError> {
        self.history.checkpoint().map_err(fail)
    }

    pub fn role(&self, user: &[u8]) -> Result<u8, JsError> {
        Ok(self.history.role(&id(user, Error::CrewLog)?).byte())
    }

    pub fn member_aek(&self, user: &[u8]) -> Result<Vec<u8>, JsError> {
        self.history
            .member(&id(user, Error::CrewLog)?)
            .map(|member| member.keys.aek.to_vec())
            .map_err(fail)
    }

    pub fn member_aik(&self, user: &[u8]) -> Result<Vec<u8>, JsError> {
        self.history
            .member(&id(user, Error::CrewLog)?)
            .map(|member| member.keys.aik.to_vec())
            .map_err(fail)
    }

    pub fn member_version(&self, user: &[u8]) -> Result<u32, JsError> {
        self.history
            .member(&id(user, Error::CrewLog)?)
            .map(|member| member.keys.aik_version)
            .map_err(fail)
    }

    pub fn members(&self) -> Vec<u8> {
        self.history.members().concat()
    }

    pub fn deleted(&self) -> bool {
        self.history.state().deleted
    }

    pub fn successor(&self) -> Option<Vec<u8>> {
        self.history.state().successor().map(|user| user.to_vec())
    }
}

#[wasm_bindgen]
pub struct EpochView {
    record: EpochRecord,
}

#[wasm_bindgen]
impl EpochView {
    pub fn epoch(&self) -> u32 {
        self.record.epoch
    }

    pub fn log_seq(&self) -> u64 {
        self.record.log_seq
    }

    pub fn linked(&self) -> bool {
        self.record.linked
    }

    pub fn kid(&self) -> Vec<u8> {
        self.record.kid.to_vec()
    }

    pub fn rotator(&self) -> Vec<u8> {
        self.record.rotator.to_vec()
    }
}

#[wasm_bindgen]
pub fn epoch_verify(record: &[u8], log: &CrewLog) -> Result<EpochView, JsError> {
    log.history
        .verify_epoch(record)
        .map(|record| EpochView { record })
        .map_err(fail)
}

#[wasm_bindgen]
pub fn epoch_kid(cck: &[u8], crew_id: &[u8], epoch: u32) -> Result<Vec<u8>, JsError> {
    let cck: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(array(cck, Error::CrewKey)?);
    if epoch == 0 {
        return Err(fail(Error::CrewEpoch));
    }
    crew::key_id(&cck, &id(crew_id, Error::CrewKey)?, epoch)
        .map(|kid| kid.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn link_seal(
    crew_id: &[u8],
    epoch: u32,
    cck: &[u8],
    previous: &[u8],
    nonce: &[u8],
) -> Result<Vec<u8>, JsError> {
    let cck: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(array(cck, Error::CrewEpoch)?);
    let previous: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(array(previous, Error::CrewEpoch)?);
    crew::seal_link(
        &cck,
        &previous,
        &id(crew_id, Error::CrewEpoch)?,
        epoch,
        array(nonce, Error::CrewEpoch)?,
    )
    .map(|link| link.to_vec())
    .map_err(fail)
}

#[wasm_bindgen]
pub fn link_open(
    link: &[u8],
    crew_id: &[u8],
    epoch: u32,
    cck: &[u8],
    previous_kid: &[u8],
) -> Result<Vec<u8>, JsError> {
    let cck: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(array(cck, Error::CrewEpoch)?);
    let kid: [u8; KID_LEN] = array(previous_kid, Error::CrewEpoch)?;
    crew::open_link(&cck, link, &id(crew_id, Error::CrewEpoch)?, epoch, &kid)
        .map(|key| key.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn grant_seal(
    recipient_aek: &[u8],
    crew_id: &[u8],
    epoch: u32,
    recipient: &[u8],
    recipient_aik_version: u32,
    kid: &[u8],
    cck: Vec<u8>,
) -> Result<Vec<u8>, JsError> {
    let cck = secret(cck, Error::CrewKey)?;
    let target = GrantTarget {
        crew: id(crew_id, Error::CrewKey)?,
        epoch,
        recipient: id(recipient, Error::CrewKey)?,
        recipient_aik_version,
        kid: array(kid, Error::CrewKey)?,
    };
    if recipient_aik_version == 0 {
        return Err(fail(Error::CrewKey));
    }
    crew::seal_grant(&cck, &array(recipient_aek, Error::CrewKey)?, &target)
        .map(|grant| grant.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn akc1_info(crew_id: &[u8], epoch: u32) -> Result<Vec<u8>, JsError> {
    if epoch == 0 {
        return Err(fail(Error::CrewKey));
    }
    Ok(crew::crew_key_info(&id(crew_id, Error::CrewKey)?, epoch))
}

#[wasm_bindgen]
pub fn akc1_aad(user: &[u8], crew_id: &[u8], epoch: u32, kid: &[u8]) -> Result<Vec<u8>, JsError> {
    if epoch == 0 {
        return Err(fail(Error::CrewKey));
    }
    Ok(crew::crew_key_aad(
        &id(user, Error::CrewKey)?,
        &id(crew_id, Error::CrewKey)?,
        epoch,
        &array(kid, Error::CrewKey)?,
    ))
}

#[wasm_bindgen]
pub struct Akc1View {
    parts: crew::SealedParts<{ crew::CREW_KEY_SEALED_LEN }>,
}

#[wasm_bindgen]
impl Akc1View {
    pub fn epoch(&self) -> u32 {
        self.parts.epoch
    }

    pub fn nonce(&self) -> Vec<u8> {
        self.parts.nonce.to_vec()
    }

    pub fn ciphertext(&self) -> Vec<u8> {
        self.parts.sealed.to_vec()
    }
}

#[wasm_bindgen]
pub fn akc1_parse(bytes: &[u8]) -> Result<Akc1View, JsError> {
    crew::parse_crew_key(bytes)
        .map(|parts| Akc1View { parts })
        .map_err(fail)
}

#[wasm_bindgen]
pub fn akc1_assemble(epoch: u32, nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
    crew::assemble_crew_key(epoch, &array(nonce, Error::CrewKey)?, ciphertext)
        .map(|entry| entry.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn cpe1_info(root_id: &[u8], epoch: u32) -> Result<Vec<u8>, JsError> {
    let root: [u8; ROOT_ID_LEN] = array(root_id, Error::CrewKey)?;
    if epoch == 0 || is_zero(&root) {
        return Err(fail(Error::CrewKey));
    }
    Ok(crew::paste_entry_info(&root, epoch))
}

#[wasm_bindgen]
pub fn cpe1_aad(crew_id: &[u8], root_id: &[u8], epoch: u32) -> Result<Vec<u8>, JsError> {
    let root: [u8; ROOT_ID_LEN] = array(root_id, Error::CrewKey)?;
    if epoch == 0 || is_zero(&root) {
        return Err(fail(Error::CrewKey));
    }
    Ok(crew::paste_entry_aad(
        &id(crew_id, Error::CrewKey)?,
        &root,
        epoch,
    ))
}

#[wasm_bindgen]
pub fn cpe1_record(key: Vec<u8>, revision: u32, title_record: &[u8]) -> Result<Vec<u8>, JsError> {
    let key = secret(key, Error::CrewKey)?;
    if title_record.len() != TITLE_RECORD_LEN {
        return Err(fail(Error::CrewKey));
    }
    let title = parse_title_record(title_record).map_err(|_| fail(Error::CrewKey))?;
    crew::encode_paste_record(&PasteEntry {
        key,
        revision,
        title,
    })
    .map(|record| record.to_vec())
    .map_err(fail)
}

#[wasm_bindgen]
pub struct Cpe1View {
    parts: crew::SealedParts<{ crew::PASTE_ENTRY_SEALED_LEN }>,
}

#[wasm_bindgen]
impl Cpe1View {
    pub fn epoch(&self) -> u32 {
        self.parts.epoch
    }

    pub fn nonce(&self) -> Vec<u8> {
        self.parts.nonce.to_vec()
    }

    pub fn ciphertext(&self) -> Vec<u8> {
        self.parts.sealed.to_vec()
    }
}

#[wasm_bindgen]
pub fn cpe1_parse(bytes: &[u8]) -> Result<Cpe1View, JsError> {
    crew::parse_paste_entry(bytes)
        .map(|parts| Cpe1View { parts })
        .map_err(fail)
}

#[wasm_bindgen]
pub struct Cpe1Record {
    entry: PasteEntry,
    title_record: Zeroizing<[u8; TITLE_RECORD_LEN]>,
}

#[wasm_bindgen]
impl Cpe1Record {
    pub fn key(&self) -> Vec<u8> {
        self.entry.key.to_vec()
    }

    pub fn revision(&self) -> u32 {
        self.entry.revision
    }

    pub fn title_record(&self) -> Vec<u8> {
        self.title_record.to_vec()
    }

    pub fn title(&self) -> String {
        self.entry.title.to_string()
    }
}

#[wasm_bindgen]
pub fn cpe1_open_record(record: &[u8]) -> Result<Cpe1Record, JsError> {
    let entry = crew::decode_paste_record(record).map_err(fail)?;
    let mut title_record = Zeroizing::new([0u8; TITLE_RECORD_LEN]);
    title_record.copy_from_slice(&record[record.len() - TITLE_RECORD_LEN..]);
    Ok(Cpe1Record {
        entry,
        title_record,
    })
}

#[wasm_bindgen]
pub fn cpe1_assemble(epoch: u32, nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsError> {
    crew::assemble_paste_entry(epoch, &array(nonce, Error::CrewKey)?, ciphertext)
        .map(|entry| entry.to_vec())
        .map_err(fail)
}
