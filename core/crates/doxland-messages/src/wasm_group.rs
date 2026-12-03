use core::fmt;

use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, SIGNATURE_LEN};
use crate::crew::{Action, LogEntry, LogKind, MEMBERS_MAX, PinnedKeys, Role};
use crate::device::{GroupChannel as DeviceChannel, GroupInbound as DeviceGroupInbound};
use crate::envelope::{OlmType, checked_header, parse_olm_within};
use crate::error::Error;
use crate::group::copy::{
    self, COPY_OLM_MAX, Invitation, KeyShare, ShareContext, StateKey, VerifiedEpoch, pad_control,
    unpad_control,
};
use crate::group::epoch::EpochRecord;
use crate::group::history::GroupHistory;
use crate::group::message::{GroupRecord, GroupRecordKind, parse_message};
use crate::group::report;
use crate::group::session::{InboundSession, OpenedGroupMessage, SenderSession};
use crate::group::state::{
    SignedState, StateContent, StateHeader, open_state, seal_state, state_header,
};
use crate::group::{self, Family};
use crate::identity;
use crate::outgoing::Outgoing as OutgoingMessage;
use crate::photos::{PhotoDraft, SealedVariant};
use crate::record::{FK_LEN, PhotoSet, Record, RecordKind, encode_photo_set, parse_photo_set};
use crate::roster::DEVICES_MAX;
use crate::text::{clean_group_name, clean_group_topic, clean_text};
use crate::wasm::{Device, Identity, Session, array, fail, id, secret};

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
    GroupLog,
    GroupEpochView,
    SignedStateView,
    StateHeaderView,
    GroupChannel,
    GroupInbound,
    CopyView,
    KeyShareView,
    InvitationView,
    GroupSender,
    GroupInboundSession,
    OpenedGroupView,
    MessageHeaderView,
    GroupRecordView,
    Composer,
    SealedView,
    PaddingSlots,
    Outgoing
);

fn family(byte: u8) -> Result<Family, JsError> {
    Family::from_byte(byte).ok_or_else(|| fail(Error::GroupHeader))
}

const RECIPIENTS_MAX: usize = MEMBERS_MAX * DEVICES_MAX;

fn ids(bytes: &[u8], max: usize, error: Error) -> Result<Vec<Id>, JsError> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(ID_LEN) || bytes.len() / ID_LEN > max {
        return Err(fail(error));
    }
    bytes
        .chunks_exact(ID_LEN)
        .map(|chunk| id(chunk, error))
        .collect()
}

fn optional_key(
    bytes: Option<Vec<u8>>,
    error: Error,
) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, JsError> {
    bytes.map(|value| secret(value, error)).transpose()
}

fn tagged(kind: OlmType, olm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + olm.len());
    out.push(kind.byte());
    out.extend_from_slice(olm);
    out
}

fn set_bytes(set: Option<&PhotoSet>) -> Result<Vec<u8>, JsError> {
    match set {
        Some(set) => encode_photo_set(set)
            .map(|bytes| bytes.to_vec())
            .map_err(fail),
        None => Ok(Vec::new()),
    }
}

#[wasm_bindgen]
pub fn group_kid(gsk: Vec<u8>, group_id: &[u8], epoch: u32) -> Result<Vec<u8>, JsError> {
    let gsk = secret(gsk, Error::GroupEpoch)?;
    group::key_id(&gsk, &id(group_id, Error::GroupEpoch)?, epoch)
        .map(|kid| kid.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_new_state_key() -> Result<Vec<u8>, JsError> {
    crate::random::bytes::<KEY_LEN>()
        .map(|key| key.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_members(members: &[u8]) -> Result<Vec<u8>, JsError> {
    group::encode_members(&ids(members, MEMBERS_MAX, Error::GroupEpoch)?).map_err(fail)
}

#[wasm_bindgen]
pub fn group_members_parse(list: &[u8]) -> Result<Vec<u8>, JsError> {
    group::parse_members(list)
        .map(|members| members.concat())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_members_digest(
    group_id: &[u8],
    epoch: u32,
    members: &[u8],
) -> Result<Vec<u8>, JsError> {
    group::members_digest(
        &id(group_id, Error::GroupEpoch)?,
        epoch,
        &ids(members, MEMBERS_MAX, Error::GroupEpoch)?,
    )
    .map(|digest| digest.to_vec())
    .map_err(fail)
}

#[wasm_bindgen]
pub fn group_clean_name(raw: &str) -> Result<String, JsError> {
    clean_group_name(raw)
        .map(|name| name.to_string())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_clean_topic(raw: &str) -> Result<String, JsError> {
    clean_group_topic(raw)
        .map(|topic| topic.to_string())
        .map_err(fail)
}

#[wasm_bindgen]
impl Identity {
    #[allow(clippy::too_many_arguments)]
    pub fn group_log_entry(
        &self,
        group_id: &[u8],
        seq: u64,
        prev: &[u8],
        minute: u32,
        action: u8,
        subject: &[u8],
        subject_dxid: Option<Vec<u8>>,
        role: u8,
    ) -> Result<Vec<u8>, JsError> {
        let action = Action::from_byte(action).ok_or_else(|| fail(Error::GroupLog))?;
        let subject = id(subject, Error::GroupLog)?;
        let keys = match (action, subject_dxid) {
            (Action::Create | Action::Add | Action::Reaffirm, Some(statement)) => {
                let keys =
                    identity::parse_identity(&statement).map_err(|_| fail(Error::GroupLog))?;
                if keys.user != subject {
                    return Err(fail(Error::GroupLog));
                }
                Some(PinnedKeys {
                    aik: keys.aik,
                    aek: keys.aek,
                    aik_version: keys.aik_version,
                })
            }
            (Action::Create | Action::Add | Action::Reaffirm, None) => {
                return Err(fail(Error::GroupLog));
            }
            _ => None,
        };
        if action == Action::Create
            && (subject != self.keys.user
                || keys.is_none_or(|pinned| {
                    pinned.aik != self.keys.aik || pinned.aek != self.keys.aek
                }))
        {
            return Err(fail(Error::GroupLog));
        }
        LogEntry {
            crew: id(group_id, Error::GroupLog)?,
            seq,
            prev: array(prev, Error::GroupLog)?,
            minute,
            actor: self.keys.user,
            action,
            subject,
            keys,
            role: Role::from_byte(role).ok_or_else(|| fail(Error::GroupLog))?,
        }
        .sign_as(LogKind::Group, &self.secrets)
        .map(|entry| entry.to_vec())
        .map_err(fail)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn group_epoch(
        &self,
        group_id: &[u8],
        family_byte: u8,
        epoch: u32,
        gsk: Option<Vec<u8>>,
        log_seq: u64,
        members: &[u8],
        minute: u32,
    ) -> Result<Vec<u8>, JsError> {
        let group_id = id(group_id, Error::GroupEpoch)?;
        let family = family(family_byte)?;
        let kid = match (family, optional_key(gsk, Error::GroupEpoch)?) {
            (Family::Group, Some(gsk)) => group::key_id(&gsk, &group_id, epoch).map_err(fail)?,
            (Family::Crew, None) => [0; group::KID_LEN],
            _ => return Err(fail(Error::GroupEpoch)),
        };
        let members = ids(members, MEMBERS_MAX, Error::GroupEpoch)?;
        EpochRecord {
            group: group_id,
            family,
            epoch,
            kid,
            log_seq,
            members_digest: group::members_digest(&group_id, epoch, &members).map_err(fail)?,
            rotator: self.keys.user,
            minute,
        }
        .sign(&self.secrets)
        .map(|record| record.to_vec())
        .map_err(fail)
    }

    pub fn sign_group_state(
        &self,
        group_id: &[u8],
        state_version: u32,
        log_seq: u64,
        name: &str,
        topic: &str,
        avatar: Option<Vec<u8>>,
    ) -> Result<SignedStateView, JsError> {
        let avatar = match avatar {
            Some(bytes) => {
                let bytes = Zeroizing::new(bytes);
                Some(parse_photo_set(&bytes).map_err(|_| fail(Error::GroupState))?)
            }
            None => None,
        };
        let content = StateContent {
            group: id(group_id, Error::GroupState)?,
            state_version,
            log_seq,
            editor: self.keys.user,
            name: clean_group_name(name).map_err(fail)?,
            topic: clean_group_topic(topic).map_err(fail)?,
            avatar,
        };
        SignedState::sign(content, &self.secrets)
            .map(|state| SignedStateView { state })
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct GroupEpochView {
    epoch: VerifiedEpoch,
}

#[wasm_bindgen]
impl GroupEpochView {
    pub fn epoch(&self) -> u32 {
        self.epoch.record.epoch
    }

    pub fn family(&self) -> u8 {
        self.epoch.record.family.byte()
    }

    pub fn kid(&self) -> Vec<u8> {
        self.epoch.record.kid.to_vec()
    }

    pub fn log_seq(&self) -> u64 {
        self.epoch.record.log_seq
    }

    pub fn rotator(&self) -> Vec<u8> {
        self.epoch.record.rotator.to_vec()
    }

    pub fn minute(&self) -> u32 {
        self.epoch.record.minute
    }

    pub fn members(&self) -> Vec<u8> {
        self.epoch.members.concat()
    }

    pub fn lists(&self, user: &[u8]) -> bool {
        <[u8; ID_LEN]>::try_from(user).is_ok_and(|user| self.epoch.members.contains(&user))
    }
}

#[wasm_bindgen]
pub struct GroupLog {
    history: GroupHistory,
}

#[wasm_bindgen]
impl GroupLog {
    #[wasm_bindgen(constructor)]
    pub fn new(family_byte: u8, group_id: &[u8], log_id: &[u8]) -> Result<GroupLog, JsError> {
        GroupHistory::new(
            family(family_byte)?,
            id(group_id, Error::GroupLog)?,
            id(log_id, Error::GroupLog)?,
        )
        .map(|history| GroupLog { history })
        .map_err(fail)
    }

    pub fn resume(checkpoint: &[u8]) -> Result<GroupLog, JsError> {
        GroupHistory::resume(checkpoint)
            .map(|history| GroupLog { history })
            .map_err(fail)
    }

    pub fn push(&mut self, entry: &[u8], subject_dxid: Option<Vec<u8>>) -> Result<(), JsError> {
        let pushed = match subject_dxid {
            Some(statement) => self.history.push_entry(entry, Some(&statement)),
            None => self.history.push_entry(entry, None),
        };
        pushed.map(|_| ()).map_err(fail)
    }

    pub fn push_epoch(&mut self, record: &[u8], members: &[u8]) -> Result<GroupEpochView, JsError> {
        self.history
            .push_epoch(record, &ids(members, MEMBERS_MAX, Error::GroupEpoch)?)
            .map(|epoch| GroupEpochView { epoch })
            .map_err(fail)
    }

    pub fn adopt_epoch(
        &mut self,
        record: &[u8],
        members: &[u8],
    ) -> Result<GroupEpochView, JsError> {
        self.history
            .adopt_epoch(record, &ids(members, MEMBERS_MAX, Error::GroupEpoch)?)
            .map(|epoch| GroupEpochView { epoch })
            .map_err(fail)
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>, JsError> {
        self.history.checkpoint().map_err(fail)
    }

    pub fn family(&self) -> u8 {
        self.history.family().byte()
    }

    pub fn epoch(&self) -> u32 {
        self.history.epoch()
    }

    pub fn current(&self) -> Option<GroupEpochView> {
        self.history
            .current()
            .cloned()
            .map(|epoch| GroupEpochView { epoch })
    }

    pub fn seq(&self) -> Result<u64, JsError> {
        self.history.log().head_seq().map_err(fail)
    }

    pub fn head(&self) -> Vec<u8> {
        self.history.log().state().head.to_vec()
    }

    pub fn role(&self, user: &[u8]) -> Result<u8, JsError> {
        Ok(self.history.log().role(&id(user, Error::GroupLog)?).byte())
    }

    pub fn member_aik(&self, user: &[u8]) -> Result<Vec<u8>, JsError> {
        self.history
            .log()
            .member(&id(user, Error::GroupLog)?)
            .map(|member| member.keys.aik.to_vec())
            .map_err(fail)
    }

    pub fn member_aek(&self, user: &[u8]) -> Result<Vec<u8>, JsError> {
        self.history
            .log()
            .member(&id(user, Error::GroupLog)?)
            .map(|member| member.keys.aek.to_vec())
            .map_err(fail)
    }

    pub fn member_version(&self, user: &[u8]) -> Result<u32, JsError> {
        self.history
            .log()
            .member(&id(user, Error::GroupLog)?)
            .map(|member| member.keys.aik_version)
            .map_err(fail)
    }

    pub fn members(&self) -> Vec<u8> {
        self.history.log().members().concat()
    }

    pub fn successor(&self) -> Option<Vec<u8>> {
        self.history
            .log()
            .state()
            .successor()
            .map(|user| user.to_vec())
    }

    pub fn deleted(&self) -> bool {
        self.history.log().state().deleted
    }

    pub fn check_state(&self, state: &SignedStateView, highest_seen: u32) -> Result<(), JsError> {
        state
            .state
            .check(self.history.log(), highest_seen)
            .map_err(fail)
    }

    pub fn accept_share(
        &self,
        share: &KeyShareView,
        me: &[u8],
        sender_listed: bool,
        now_minute: u32,
    ) -> Result<(), JsError> {
        let epochs = self.history.epochs();
        share
            .share
            .accept(&ShareContext {
                group: self.history.group(),
                family: self.history.family(),
                me: id(me, Error::GroupKey)?,
                sender_listed,
                epochs: &epochs,
                now_minute,
            })
            .map_err(fail)
    }

    pub fn accept_invitation(
        &self,
        invitation: &InvitationView,
        me: &[u8],
        my_aik: &[u8],
    ) -> Result<(), JsError> {
        let me = id(me, Error::GroupKey)?;
        let my_aik: [u8; KEY_LEN] = array(my_aik, Error::GroupKey)?;
        let log = self.history.log();
        let inviter_ok = log
            .member(&invitation.invitation.inviter)
            .is_ok_and(|member| member.role >= Role::Admin);
        let pinned_ok = log
            .member(&me)
            .is_ok_and(|member| member.keys.aik == my_aik);
        if invitation.invitation.to_user != me
            || invitation.invitation.group != self.history.group()
            || !inviter_ok
            || !pinned_ok
        {
            return Err(fail(Error::GroupKey));
        }
        invitation.invitation.state.check(log, 0).map_err(fail)
    }
}

#[wasm_bindgen]
pub struct SignedStateView {
    state: SignedState,
}

#[wasm_bindgen]
impl SignedStateView {
    pub fn from_parts(content: &[u8], signature: &[u8]) -> Result<SignedStateView, JsError> {
        let signature: [u8; SIGNATURE_LEN] = array(signature, Error::GroupState)?;
        SignedState::from_parts(content, &signature)
            .map(|state| SignedStateView { state })
            .map_err(fail)
    }

    pub fn group(&self) -> Vec<u8> {
        self.state.content.group.to_vec()
    }

    pub fn state_version(&self) -> u32 {
        self.state.content.state_version
    }

    pub fn log_seq(&self) -> u64 {
        self.state.content.log_seq
    }

    pub fn editor(&self) -> Vec<u8> {
        self.state.content.editor.to_vec()
    }

    pub fn name(&self) -> String {
        self.state.content.name.to_string()
    }

    pub fn topic(&self) -> String {
        self.state.content.topic.to_string()
    }

    pub fn avatar(&self) -> Result<Vec<u8>, JsError> {
        set_bytes(self.state.content.avatar.as_ref())
    }

    pub fn content(&self) -> Vec<u8> {
        self.state.content_bytes().to_vec()
    }

    pub fn signature(&self) -> Vec<u8> {
        self.state.signature.to_vec()
    }
}

#[wasm_bindgen]
pub fn group_state_seal(
    gsk: Vec<u8>,
    epoch: u32,
    state: &SignedStateView,
) -> Result<Vec<u8>, JsError> {
    let gsk = secret(gsk, Error::GroupState)?;
    seal_state(&gsk, epoch, &state.state)
        .map(|sealed| sealed.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_state_open(
    gsk: Vec<u8>,
    bytes: &[u8],
    group_id: &[u8],
    epoch: u32,
) -> Result<SignedStateView, JsError> {
    let gsk = secret(gsk, Error::GroupState)?;
    open_state(&gsk, bytes, &id(group_id, Error::GroupState)?, epoch)
        .map(|state| SignedStateView { state })
        .map_err(fail)
}

#[wasm_bindgen]
pub struct StateHeaderView {
    header: StateHeader,
}

#[wasm_bindgen]
impl StateHeaderView {
    pub fn group(&self) -> Vec<u8> {
        self.header.group.to_vec()
    }

    pub fn epoch(&self) -> u32 {
        self.header.epoch
    }

    pub fn state_version(&self) -> u32 {
        self.header.state_version
    }
}

#[wasm_bindgen]
pub fn group_state_header(bytes: &[u8]) -> Result<StateHeaderView, JsError> {
    state_header(bytes)
        .map(|header| StateHeaderView { header })
        .map_err(fail)
}

#[wasm_bindgen]
pub struct GroupChannel {
    inner: DeviceChannel,
}

#[wasm_bindgen]
impl GroupChannel {
    pub fn restore(pickle: Vec<u8>) -> Result<GroupChannel, JsError> {
        let pickle = Zeroizing::new(pickle);
        DeviceChannel::restore(&pickle)
            .map(|inner| GroupChannel { inner })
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
        Ok(tagged(kind, &olm))
    }

    pub fn decrypt(&mut self, olm_type: u8, olm: &[u8]) -> Result<Vec<u8>, JsError> {
        let kind = OlmType::from_byte(olm_type).ok_or_else(|| fail(Error::GroupHeader))?;
        self.inner
            .decrypt(kind, olm)
            .map(|plaintext| plaintext.to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct GroupInbound {
    channel: Option<DeviceChannel>,
    plaintext: Zeroizing<Vec<u8>>,
}

#[wasm_bindgen]
impl GroupInbound {
    pub fn channel(&mut self) -> Result<GroupChannel, JsError> {
        self.channel
            .take()
            .map(|inner| GroupChannel { inner })
            .ok_or_else(|| fail(Error::Session))
    }

    pub fn plaintext(&self) -> Vec<u8> {
        self.plaintext.to_vec()
    }
}

#[wasm_bindgen]
impl Device {
    pub fn outbound_group(&self, peer_ik: &[u8], prekey: &[u8]) -> Result<GroupChannel, JsError> {
        self.inner
            .outbound_group(
                &array(peer_ik, Error::Prekey)?,
                &array(prekey, Error::Prekey)?,
            )
            .map(|inner| GroupChannel { inner })
            .map_err(fail)
    }

    pub fn inbound_group(&mut self, peer_ik: &[u8], olm: &[u8]) -> Result<GroupInbound, JsError> {
        self.inner
            .inbound_group(&array(peer_ik, Error::Header)?, olm)
            .map(|inbound: DeviceGroupInbound| GroupInbound {
                channel: Some(inbound.channel),
                plaintext: inbound.plaintext,
            })
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub fn dxgk_build(
    olm_type: u8,
    sender_device: &[u8],
    group_id: &[u8],
    olm: &[u8],
) -> Result<Vec<u8>, JsError> {
    let kind = OlmType::from_byte(olm_type).ok_or_else(|| fail(Error::GroupHeader))?;
    let message =
        parse_olm_within(kind, olm, COPY_OLM_MAX).map_err(|_| fail(Error::GroupHeader))?;
    checked_header(kind, &message).map_err(|_| fail(Error::GroupHeader))?;
    copy::build_copy(
        kind,
        &id(sender_device, Error::GroupHeader)?,
        &id(group_id, Error::GroupHeader)?,
        olm,
    )
    .map_err(fail)
}

#[wasm_bindgen]
pub struct CopyView {
    olm_type: u8,
    sender_device: Id,
    group: Id,
    olm: Vec<u8>,
    identity: Option<[u8; KEY_LEN]>,
    session_id: String,
}

#[wasm_bindgen]
impl CopyView {
    pub fn olm_type(&self) -> u8 {
        self.olm_type
    }

    pub fn sender_device(&self) -> Vec<u8> {
        self.sender_device.to_vec()
    }

    pub fn group(&self) -> Vec<u8> {
        self.group.to_vec()
    }

    pub fn olm(&self) -> Vec<u8> {
        self.olm.clone()
    }

    pub fn prekey_identity(&self) -> Result<Vec<u8>, JsError> {
        self.identity
            .map(|key| key.to_vec())
            .ok_or_else(|| fail(Error::GroupHeader))
    }

    pub fn prekey_session_id(&self) -> Result<String, JsError> {
        if self.identity.is_some() {
            Ok(self.session_id.clone())
        } else {
            Err(fail(Error::GroupHeader))
        }
    }
}

#[wasm_bindgen]
pub fn dxgk_parse(bytes: &[u8]) -> Result<CopyView, JsError> {
    let parsed = copy::parse_copy(bytes).map_err(fail)?;
    let message = parse_olm_within(parsed.olm_type, parsed.olm, COPY_OLM_MAX)
        .map_err(|_| fail(Error::GroupHeader))?;
    let header = checked_header(parsed.olm_type, &message).map_err(|_| fail(Error::GroupHeader))?;
    let session_id = match &message {
        vodozemac::olm::OlmMessage::PreKey(pre_key) => pre_key.session_id(),
        vodozemac::olm::OlmMessage::Normal(_) => String::new(),
    };
    Ok(CopyView {
        olm_type: parsed.olm_type.byte(),
        sender_device: parsed.sender_device,
        group: parsed.group,
        olm: parsed.olm.to_vec(),
        identity: header.sender_identity,
        session_id,
    })
}

#[wasm_bindgen]
pub fn group_state_key_share(
    group_id: &[u8],
    epoch: u32,
    from_user: &[u8],
    to_user: &[u8],
    gsk: Vec<u8>,
) -> Result<Vec<u8>, JsError> {
    let group_id = id(group_id, Error::GroupKey)?;
    let gsk = secret(gsk, Error::GroupKey)?;
    let kid = group::key_id(&gsk, &group_id, epoch).map_err(|_| fail(Error::GroupKey))?;
    let record = KeyShare {
        group: group_id,
        family: Family::Group,
        epoch,
        from_user: id(from_user, Error::GroupKey)?,
        to_user: id(to_user, Error::GroupKey)?,
        state_key: Some(StateKey { gsk, kid }),
        session_key: None,
    }
    .encode()
    .map_err(fail)?;
    pad_control(&record)
        .map(|plain| plain.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub struct KeyShareView {
    share: KeyShare,
    sender_device: Id,
}

#[wasm_bindgen]
impl KeyShareView {
    pub fn group(&self) -> Vec<u8> {
        self.share.group.to_vec()
    }

    pub fn family(&self) -> u8 {
        self.share.family.byte()
    }

    pub fn epoch(&self) -> u32 {
        self.share.epoch
    }

    #[wasm_bindgen(js_name = from_user)]
    pub fn sender_user(&self) -> Vec<u8> {
        self.share.from_user.to_vec()
    }

    pub fn to_user(&self) -> Vec<u8> {
        self.share.to_user.to_vec()
    }

    pub fn parts(&self) -> u8 {
        self.share.parts()
    }

    pub fn state_key(&self) -> Option<Vec<u8>> {
        self.share
            .state_key
            .as_ref()
            .map(|state| state.gsk.to_vec())
    }

    pub fn kid(&self) -> Option<Vec<u8>> {
        self.share
            .state_key
            .as_ref()
            .map(|state| state.kid.to_vec())
    }

    pub fn inbound(&self) -> Result<GroupInboundSession, JsError> {
        InboundSession::from_share(&self.share, &self.sender_device)
            .map(|inner| GroupInboundSession { inner })
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub fn group_key_share_open(
    plaintext: &[u8],
    sender_device: &[u8],
) -> Result<KeyShareView, JsError> {
    let record = unpad_control(plaintext).map_err(fail)?;
    Ok(KeyShareView {
        share: KeyShare::parse(record).map_err(fail)?,
        sender_device: id(sender_device, Error::GroupKey)?,
    })
}

#[wasm_bindgen]
pub fn group_invitation(
    inviter: &[u8],
    to_user: &[u8],
    state: &SignedStateView,
) -> Result<Vec<u8>, JsError> {
    let record = Invitation {
        group: state.state.content.group,
        inviter: id(inviter, Error::GroupKey)?,
        to_user: id(to_user, Error::GroupKey)?,
        state: state.state.clone(),
    }
    .encode()
    .map_err(fail)?;
    pad_control(&record)
        .map(|plain| plain.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub struct InvitationView {
    invitation: Invitation,
}

#[wasm_bindgen]
impl InvitationView {
    pub fn group(&self) -> Vec<u8> {
        self.invitation.group.to_vec()
    }

    pub fn inviter(&self) -> Vec<u8> {
        self.invitation.inviter.to_vec()
    }

    pub fn to_user(&self) -> Vec<u8> {
        self.invitation.to_user.to_vec()
    }

    pub fn state(&self) -> SignedStateView {
        SignedStateView {
            state: self.invitation.state.clone(),
        }
    }
}

#[wasm_bindgen]
pub fn group_invitation_open(plaintext: &[u8]) -> Result<InvitationView, JsError> {
    let record = unpad_control(plaintext).map_err(fail)?;
    Invitation::parse(record)
        .map(|invitation| InvitationView { invitation })
        .map_err(fail)
}

#[wasm_bindgen]
pub struct GroupSender {
    inner: SenderSession,
}

#[wasm_bindgen]
impl GroupSender {
    #[wasm_bindgen(constructor)]
    pub fn new(
        group_id: &[u8],
        family_byte: u8,
        epoch: u32,
        created_minute: u32,
    ) -> Result<GroupSender, JsError> {
        SenderSession::new(
            id(group_id, Error::GroupKey)?,
            family(family_byte)?,
            epoch,
            created_minute,
        )
        .map(|inner| GroupSender { inner })
        .map_err(fail)
    }

    pub fn restore(pickle: Vec<u8>) -> Result<GroupSender, JsError> {
        let pickle = Zeroizing::new(pickle);
        SenderSession::restore(&pickle)
            .map(|inner| GroupSender { inner })
            .map_err(fail)
    }

    pub fn pickle(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .pickle()
            .map(|pickle| pickle.to_vec())
            .map_err(fail)
    }

    pub fn session_id(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .session_id()
            .map(|session| session.to_vec())
            .map_err(fail)
    }

    pub fn epoch(&self) -> u32 {
        self.inner.epoch()
    }

    pub fn index(&self) -> u32 {
        self.inner.index()
    }

    pub fn expired(&self, now_minute: u32) -> bool {
        self.inner.expired(now_minute)
    }

    pub fn shared(&self) -> Vec<u8> {
        self.inner.shared().concat()
    }

    pub fn held_outside(&self, recipients: &[u8]) -> Result<bool, JsError> {
        Ok(self
            .inner
            .held_outside(&ids(recipients, RECIPIENTS_MAX, Error::GroupKey)?))
    }

    pub fn missing(&self, recipients: &[u8]) -> Result<Vec<u8>, JsError> {
        Ok(self
            .inner
            .missing(&ids(recipients, RECIPIENTS_MAX, Error::GroupKey)?)
            .concat())
    }

    pub fn mark_shared(&mut self, device: &[u8]) -> Result<(), JsError> {
        self.inner
            .mark_shared(id(device, Error::GroupKey)?)
            .map_err(fail)
    }

    pub fn share(
        &self,
        from_user: &[u8],
        to_user: &[u8],
        gsk: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, JsError> {
        let state_key = match optional_key(gsk, Error::GroupKey)? {
            Some(gsk) => Some(StateKey {
                kid: group::key_id(&gsk, &self.inner.group(), self.inner.epoch())
                    .map_err(|_| fail(Error::GroupKey))?,
                gsk,
            }),
            None => None,
        };
        let record = self
            .inner
            .share(
                id(from_user, Error::GroupKey)?,
                id(to_user, Error::GroupKey)?,
                state_key,
            )
            .encode()
            .map_err(fail)?;
        pad_control(&record)
            .map(|plain| plain.to_vec())
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct GroupInboundSession {
    inner: InboundSession,
}

#[wasm_bindgen]
impl GroupInboundSession {
    pub fn restore(pickle: Vec<u8>) -> Result<GroupInboundSession, JsError> {
        let pickle = Zeroizing::new(pickle);
        InboundSession::restore(&pickle)
            .map(|inner| GroupInboundSession { inner })
            .map_err(fail)
    }

    pub fn pickle(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .pickle()
            .map(|pickle| pickle.to_vec())
            .map_err(fail)
    }

    pub fn session_id(&self) -> Vec<u8> {
        self.inner.session_id().to_vec()
    }

    pub fn epoch(&self) -> u32 {
        self.inner.epoch()
    }

    pub fn first_known_index(&self) -> u32 {
        self.inner.first_known_index()
    }

    pub fn claims(&self) -> Vec<u8> {
        self.inner
            .claims()
            .iter()
            .flat_map(|(user, device)| user.iter().chain(device.iter()).copied())
            .collect()
    }

    pub fn absorb(&mut self, other: GroupInboundSession) -> Result<(), JsError> {
        self.inner.absorb(other.inner).map_err(fail)
    }

    pub fn advance_to(&mut self, index: u32) -> bool {
        self.inner.advance_to(index)
    }

    pub fn decrypt(&mut self, dxgm: &[u8], c_f: &[u8]) -> Result<OpenedGroupView, JsError> {
        let c_f: [u8; 32] = array(c_f, Error::GroupFrank)?;
        self.inner
            .decrypt(dxgm, &c_f)
            .map(|opened| OpenedGroupView { opened })
            .map_err(fail)
    }
}

#[wasm_bindgen]
pub struct OpenedGroupView {
    opened: OpenedGroupMessage,
}

#[wasm_bindgen]
impl OpenedGroupView {
    pub fn kind(&self) -> u8 {
        self.opened.record.kind.byte()
    }

    pub fn message_id(&self) -> Vec<u8> {
        self.opened.record.message_id.to_vec()
    }

    #[wasm_bindgen(js_name = from_user)]
    pub fn sender_user(&self) -> Vec<u8> {
        self.opened.record.from_user.to_vec()
    }

    pub fn sender_device(&self) -> Vec<u8> {
        self.opened.sender_device.to_vec()
    }

    pub fn epoch(&self) -> u32 {
        self.opened.record.epoch
    }

    pub fn sent_at(&self) -> u64 {
        self.opened.record.sent_at
    }

    pub fn index(&self) -> u32 {
        self.opened.index
    }

    pub fn text(&self) -> String {
        self.opened.record.text.to_string()
    }

    pub fn photo_set(&self) -> Result<Vec<u8>, JsError> {
        set_bytes(self.opened.record.photos.as_ref())
    }

    pub fn record(&self) -> Vec<u8> {
        self.opened.record_bytes.to_vec()
    }

    pub fn fk(&self) -> Vec<u8> {
        self.opened.fk.to_vec()
    }
}

#[wasm_bindgen]
pub struct MessageHeaderView {
    group: Id,
    family: u8,
    epoch: u32,
    sender_device: Id,
    session_id: [u8; KEY_LEN],
    index: u32,
}

#[wasm_bindgen]
impl MessageHeaderView {
    pub fn group(&self) -> Vec<u8> {
        self.group.to_vec()
    }

    pub fn family(&self) -> u8 {
        self.family
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn sender_device(&self) -> Vec<u8> {
        self.sender_device.to_vec()
    }

    pub fn session_id(&self) -> Vec<u8> {
        self.session_id.to_vec()
    }

    pub fn index(&self) -> u32 {
        self.index
    }
}

#[wasm_bindgen]
pub fn dxgm_parse(bytes: &[u8]) -> Result<MessageHeaderView, JsError> {
    let envelope = parse_message(bytes).map_err(fail)?;
    let index = envelope.verify_signature().map_err(fail)?;
    Ok(MessageHeaderView {
        group: envelope.group,
        family: envelope.family.byte(),
        epoch: envelope.epoch,
        sender_device: envelope.sender_device,
        session_id: envelope.session_id,
        index,
    })
}

#[wasm_bindgen]
pub struct GroupRecordView {
    record: GroupRecord,
}

#[wasm_bindgen]
impl GroupRecordView {
    pub fn kind(&self) -> u8 {
        self.record.kind.byte()
    }

    pub fn message_id(&self) -> Vec<u8> {
        self.record.message_id.to_vec()
    }

    #[wasm_bindgen(js_name = from_user)]
    pub fn sender_user(&self) -> Vec<u8> {
        self.record.from_user.to_vec()
    }

    pub fn group(&self) -> Vec<u8> {
        self.record.group.to_vec()
    }

    pub fn epoch(&self) -> u32 {
        self.record.epoch
    }

    pub fn sent_at(&self) -> u64 {
        self.record.sent_at
    }

    pub fn text(&self) -> String {
        self.record.text.to_string()
    }

    pub fn photo_set(&self) -> Result<Vec<u8>, JsError> {
        set_bytes(self.record.photos.as_ref())
    }
}

#[wasm_bindgen]
pub fn group_record_parse(record: &[u8]) -> Result<GroupRecordView, JsError> {
    GroupRecord::parse(record)
        .map(|record| GroupRecordView { record })
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_frank(fk: &[u8], record: &[u8]) -> Result<Vec<u8>, JsError> {
    let fk: Zeroizing<[u8; FK_LEN]> = Zeroizing::new(array(fk, Error::GroupFrank)?);
    report::commitment(&fk, record)
        .map(|commitment| commitment.to_vec())
        .map_err(fail)
}

#[wasm_bindgen]
pub fn group_frank_check(fk: &[u8], record: &[u8], c_f: &[u8]) -> bool {
    let (Ok(fk), Ok(c_f)) = (<[u8; FK_LEN]>::try_from(fk), <[u8; 32]>::try_from(c_f)) else {
        return false;
    };
    let fk = Zeroizing::new(fk);
    report::check_commitment(&fk, record, &c_f).is_ok()
}

#[wasm_bindgen]
pub struct SealedView {
    sealed: SealedVariant,
}

#[wasm_bindgen]
impl SealedView {
    pub fn att_id(&self) -> Vec<u8> {
        self.sealed.att_id.to_vec()
    }

    pub fn variant(&self) -> u8 {
        self.sealed.variant
    }

    pub fn envelope(&self) -> Vec<u8> {
        self.sealed.envelope.clone()
    }

    pub fn envelope_id(&self) -> Vec<u8> {
        self.sealed.envelope_id.to_vec()
    }
}

#[wasm_bindgen]
pub struct PaddingSlots {
    slots: Vec<SealedVariant>,
}

#[wasm_bindgen]
impl PaddingSlots {
    pub fn count(&self) -> u32 {
        u32::try_from(self.slots.len()).unwrap_or(0)
    }

    pub fn slot(&self, index: u32) -> Result<SealedView, JsError> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.slots.get(index))
            .cloned()
            .map(|sealed| SealedView { sealed })
            .ok_or_else(|| fail(Error::Text))
    }
}

#[wasm_bindgen]
pub struct Composer {
    draft: PhotoDraft,
}

#[wasm_bindgen]
impl Composer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<Composer, JsError> {
        PhotoDraft::new()
            .map(|draft| Composer { draft })
            .map_err(fail)
    }

    pub fn photos(&self) -> u32 {
        u32::try_from(self.draft.len()).unwrap_or(0)
    }

    pub fn slots(&self) -> Result<u32, JsError> {
        let slots = self.draft.slots().map_err(fail)?;
        u32::try_from(slots).map_err(|_| fail(Error::Text))
    }

    pub fn add_photo(
        &mut self,
        content_type: u8,
        width: u16,
        height: u16,
        alt: &str,
    ) -> Result<Vec<u8>, JsError> {
        self.draft
            .add_photo(content_type, width, height, alt)
            .map(|att_id| att_id.to_vec())
            .map_err(fail)
    }

    pub fn seal_variant(
        &mut self,
        att_id: &[u8],
        variant: u8,
        width: u16,
        height: u16,
        image: Vec<u8>,
    ) -> Result<SealedView, JsError> {
        let image = Zeroizing::new(image);
        let att_id: [u8; 16] = array(att_id, Error::Text)?;
        self.draft
            .seal_variant(&att_id, variant, width, height, &image)
            .map(|sealed| SealedView { sealed })
            .map_err(fail)
    }

    pub fn padding(&mut self) -> Result<PaddingSlots, JsError> {
        self.draft
            .padding()
            .map(|slots| PaddingSlots { slots })
            .map_err(fail)
    }

    pub fn avatar(&self) -> Result<Vec<u8>, JsError> {
        set_bytes(Some(&self.draft.avatar().map_err(fail)?))
    }

    pub fn direct(
        &self,
        message_id: &[u8],
        from_user: &[u8],
        to_user: &[u8],
        sent_at_ms: u64,
        text: &str,
    ) -> Result<Outgoing, JsError> {
        direct_outgoing(
            RecordKind::Photos,
            [message_id, from_user, to_user],
            sent_at_ms,
            text,
            Some(self.draft.photo_set().map_err(fail)?),
        )
    }

    pub fn group(
        &self,
        message_id: &[u8],
        from_user: &[u8],
        group_id: &[u8],
        epoch: u32,
        sent_at_ms: u64,
        text: &str,
    ) -> Result<Outgoing, JsError> {
        group_outgoing(
            GroupRecordKind::Photos,
            [message_id, from_user, group_id],
            epoch,
            sent_at_ms,
            text,
            Some(self.draft.photo_set().map_err(fail)?),
        )
    }
}

fn direct_outgoing(
    kind: RecordKind,
    ids: [&[u8]; 3],
    sent_at_ms: u64,
    text: &str,
    photos: Option<PhotoSet>,
) -> Result<Outgoing, JsError> {
    let record = Record {
        kind,
        message_id: id(ids[0], Error::Header)?,
        from_user: id(ids[1], Error::Header)?,
        to_user: id(ids[2], Error::Header)?,
        sent_at: sent_at_ms,
        text: clean_text(text, kind == RecordKind::Photos).map_err(fail)?,
        photos,
    };
    OutgoingMessage::direct(&record)
        .map(|inner| Outgoing { inner })
        .map_err(fail)
}

fn group_outgoing(
    kind: GroupRecordKind,
    ids: [&[u8]; 3],
    epoch: u32,
    sent_at_ms: u64,
    text: &str,
    photos: Option<PhotoSet>,
) -> Result<Outgoing, JsError> {
    let record = GroupRecord {
        kind,
        message_id: id(ids[0], Error::GroupHeader)?,
        from_user: id(ids[1], Error::GroupHeader)?,
        group: id(ids[2], Error::GroupHeader)?,
        epoch,
        sent_at: sent_at_ms,
        text: clean_text(text, kind == GroupRecordKind::Photos).map_err(fail)?,
        photos,
    };
    OutgoingMessage::group(&record)
        .map(|inner| Outgoing { inner })
        .map_err(fail)
}

#[wasm_bindgen]
pub fn outgoing_direct_text(
    message_id: &[u8],
    from_user: &[u8],
    to_user: &[u8],
    sent_at_ms: u64,
    text: &str,
) -> Result<Outgoing, JsError> {
    direct_outgoing(
        RecordKind::Text,
        [message_id, from_user, to_user],
        sent_at_ms,
        text,
        None,
    )
}

#[wasm_bindgen]
pub fn outgoing_group_text(
    message_id: &[u8],
    from_user: &[u8],
    group_id: &[u8],
    epoch: u32,
    sent_at_ms: u64,
    text: &str,
) -> Result<Outgoing, JsError> {
    group_outgoing(
        GroupRecordKind::Text,
        [message_id, from_user, group_id],
        epoch,
        sent_at_ms,
        text,
        None,
    )
}

#[wasm_bindgen]
pub struct Outgoing {
    inner: OutgoingMessage,
}

#[wasm_bindgen]
impl Outgoing {
    pub fn c_f(&self) -> Vec<u8> {
        self.inner.c_f().to_vec()
    }

    pub fn fk(&self) -> Vec<u8> {
        self.inner.fk().to_vec()
    }

    pub fn record(&self) -> Vec<u8> {
        self.inner.record().to_vec()
    }

    pub fn encrypt_direct(&self, session: &mut Session) -> Result<Vec<u8>, JsError> {
        let (kind, olm) = self
            .inner
            .encrypt_direct(&mut session.inner)
            .map_err(fail)?;
        Ok(tagged(kind, &olm))
    }

    pub fn encrypt_group(
        &self,
        sender: &mut GroupSender,
        sender_device: &[u8],
        recipients: &[u8],
        now_minute: u32,
    ) -> Result<Vec<u8>, JsError> {
        let recipients = ids(recipients, RECIPIENTS_MAX, Error::GroupKey)?;
        self.inner
            .encrypt_group(
                &mut sender.inner,
                &id(sender_device, Error::GroupHeader)?,
                &recipients,
                now_minute,
            )
            .map_err(fail)
    }
}
