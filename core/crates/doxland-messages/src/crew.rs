use std::collections::BTreeMap;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, OpModeR};
#[cfg(feature = "client")]
use hpke::{OpModeS, Serializable};
use zeroize::{Zeroize, Zeroizing};

use crate::bytes::{
    ID_LEN, Id, KEY_LEN, NONCE_LEN, Reader, SIGNATURE_LEN, TAG_LEN, hkdf, is_zero, sha256, t_a,
    t_c, t_g,
};
use crate::error::{Error, Result};
use crate::identity::{IdentitySecrets, verify, verifying_key};
use crate::text::{TITLE_RECORD_LEN, parse_title_record};

pub const LOG_MAGIC: [u8; 4] = *b"DXCL";
pub const GROUP_LOG_MAGIC: [u8; 4] = *b"DXGL";
pub const EPOCH_MAGIC: [u8; 4] = *b"DXCE";
pub const GRANT_MAGIC: [u8; 4] = *b"CKG1";
pub const CREW_KEY_MAGIC: [u8; 4] = *b"AKC1";
pub const PASTE_ENTRY_MAGIC: [u8; 4] = *b"CPE1";
pub const LINK_MAGIC: [u8; 4] = *b"CKL1";
pub const CREW_VERSION: u8 = 0x01;
pub const ENTRY_SIGNED_LEN: usize = 167;
pub const ENTRY_LEN: usize = ENTRY_SIGNED_LEN + SIGNATURE_LEN;
pub const LOG_MAX: u64 = 20_000;
pub const MEMBERS_MAX: usize = 100;
pub const ADMINS_MAX: usize = 5;
pub const GROUP_ADMINS_MAX: usize = 10;
pub const KID_LEN: usize = 16;
pub const EPOCH_SIGNED_LEN: usize = 66;
pub const EPOCH_LEN: usize = EPOCH_SIGNED_LEN + SIGNATURE_LEN;
pub const LINK_LEN: usize = NONCE_LEN + KEY_LEN + TAG_LEN;
pub const GRANT_ENC_LEN: usize = 32;
pub const GRANT_CT_LEN: usize = KEY_LEN + TAG_LEN;
pub const GRANT_LEN: usize = 4 + 1 + 4 + GRANT_ENC_LEN + GRANT_CT_LEN;
pub const CREW_KEY_LEN: usize = 4 + 1 + 4 + NONCE_LEN + KEY_LEN + TAG_LEN;
pub const PASTE_RECORD_LEN: usize = 1 + KEY_LEN + 4 + TITLE_RECORD_LEN;
pub const PASTE_ENTRY_LEN: usize = 4 + 1 + 4 + NONCE_LEN + PASTE_RECORD_LEN + TAG_LEN;
pub const ROOT_ID_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    None,
    Member,
    Admin,
    Owner,
}

impl Role {
    pub const fn byte(self) -> u8 {
        match self {
            Role::None => 0,
            Role::Member => 1,
            Role::Admin => 2,
            Role::Owner => 3,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Role> {
        match byte {
            0 => Some(Role::None),
            1 => Some(Role::Member),
            2 => Some(Role::Admin),
            3 => Some(Role::Owner),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogKind {
    Crew,
    Group,
}

impl LogKind {
    pub const fn magic(self) -> [u8; 4] {
        match self {
            LogKind::Crew => LOG_MAGIC,
            LogKind::Group => GROUP_LOG_MAGIC,
        }
    }

    pub fn label(self) -> Vec<u8> {
        match self {
            LogKind::Crew => t_c("log"),
            LogKind::Group => t_g("log"),
        }
    }

    pub const fn admins_max(self) -> usize {
        match self {
            LogKind::Crew => ADMINS_MAX,
            LogKind::Group => GROUP_ADMINS_MAX,
        }
    }

    pub const fn error(self) -> Error {
        match self {
            LogKind::Crew => Error::CrewLog,
            LogKind::Group => Error::GroupLog,
        }
    }

    pub fn hash(self, entry: &[u8]) -> [u8; 32] {
        sha256(&[&self.label(), entry])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Create,
    Add,
    Remove,
    Role,
    Transfer,
    Reaffirm,
    Delete,
    Succeed,
}

impl Action {
    pub const fn byte(self) -> u8 {
        match self {
            Action::Create => 0x01,
            Action::Add => 0x02,
            Action::Remove => 0x03,
            Action::Role => 0x04,
            Action::Transfer => 0x05,
            Action::Reaffirm => 0x06,
            Action::Delete => 0x07,
            Action::Succeed => 0x08,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Action> {
        match byte {
            0x01 => Some(Action::Create),
            0x02 => Some(Action::Add),
            0x03 => Some(Action::Remove),
            0x04 => Some(Action::Role),
            0x05 => Some(Action::Transfer),
            0x06 => Some(Action::Reaffirm),
            0x07 => Some(Action::Delete),
            0x08 => Some(Action::Succeed),
            _ => None,
        }
    }

    const fn pins_keys(self) -> bool {
        matches!(self, Action::Create | Action::Add | Action::Reaffirm)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PinnedKeys {
    pub aik: [u8; KEY_LEN],
    pub aek: [u8; KEY_LEN],
    pub aik_version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogEntry {
    pub crew: Id,
    pub seq: u64,
    pub prev: [u8; 32],
    pub minute: u32,
    pub actor: Id,
    pub action: Action,
    pub subject: Id,
    pub keys: Option<PinnedKeys>,
    pub role: Role,
}

impl LogEntry {
    fn body(&self, kind: LogKind) -> [u8; ENTRY_SIGNED_LEN] {
        let mut out = [0u8; ENTRY_SIGNED_LEN];
        out[..4].copy_from_slice(&kind.magic());
        out[4] = CREW_VERSION;
        out[5..21].copy_from_slice(&self.crew);
        out[21..29].copy_from_slice(&self.seq.to_be_bytes());
        out[29..61].copy_from_slice(&self.prev);
        out[61..65].copy_from_slice(&self.minute.to_be_bytes());
        out[65..81].copy_from_slice(&self.actor);
        out[81] = self.action.byte();
        out[82..98].copy_from_slice(&self.subject);
        if let Some(keys) = &self.keys {
            out[98..130].copy_from_slice(&keys.aik);
            out[130..162].copy_from_slice(&keys.aek);
            out[162..166].copy_from_slice(&keys.aik_version.to_be_bytes());
        }
        out[166] = self.role.byte();
        out
    }

    pub fn sign(&self, secrets: &IdentitySecrets) -> Result<[u8; ENTRY_LEN]> {
        self.sign_as(LogKind::Crew, secrets)
    }

    pub fn sign_as(&self, kind: LogKind, secrets: &IdentitySecrets) -> Result<[u8; ENTRY_LEN]> {
        self.check_shape(kind)?;
        let body = self.body(kind);
        let mut out = [0u8; ENTRY_LEN];
        out[..ENTRY_SIGNED_LEN].copy_from_slice(&body);
        out[ENTRY_SIGNED_LEN..].copy_from_slice(&secrets.sign(&kind.label(), &body));
        Ok(out)
    }

    fn check_shape(&self, kind: LogKind) -> Result<()> {
        let keys_ok = match (self.action.pins_keys(), &self.keys) {
            (true, Some(keys)) => {
                keys.aik_version >= 1
                    && !is_zero(&keys.aek)
                    && verifying_key(&keys.aik, kind.error()).is_ok()
            }
            (false, None) => true,
            _ => false,
        };
        let role_ok = match self.action {
            Action::Create | Action::Transfer | Action::Succeed => self.role == Role::Owner,
            Action::Add => self.role == Role::Member,
            Action::Role => matches!(self.role, Role::Member | Role::Admin),
            Action::Remove | Action::Reaffirm | Action::Delete => self.role == Role::None,
        };
        let chain_ok = (self.seq == 0) == is_zero(&self.prev)
            && (self.seq == 0) == (self.action == Action::Create);
        let parties_ok = match self.action {
            Action::Create | Action::Delete => self.actor == self.subject,
            Action::Transfer | Action::Succeed => self.actor != self.subject,
            Action::Add | Action::Remove | Action::Role | Action::Reaffirm => true,
        };
        if keys_ok
            && role_ok
            && chain_ok
            && parties_ok
            && self.seq < LOG_MAX
            && !is_zero(&self.crew)
            && !is_zero(&self.actor)
            && !is_zero(&self.subject)
        {
            Ok(())
        } else {
            Err(kind.error())
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<(LogEntry, [u8; SIGNATURE_LEN])> {
        LogEntry::parse_as(LogKind::Crew, bytes)
    }

    pub fn parse_as(kind: LogKind, bytes: &[u8]) -> Result<(LogEntry, [u8; SIGNATURE_LEN])> {
        let error = kind.error();
        if bytes.len() != ENTRY_LEN {
            return Err(error);
        }
        let mut reader = Reader::new(bytes, error);
        reader.magic(kind.magic(), CREW_VERSION)?;
        let crew = reader.array()?;
        let seq = reader.u64()?;
        let prev = reader.array()?;
        let minute = reader.u32()?;
        let actor = reader.array()?;
        let action = Action::from_byte(reader.u8()?).ok_or(error)?;
        let subject = reader.array()?;
        let aik: [u8; KEY_LEN] = reader.array()?;
        let aek: [u8; KEY_LEN] = reader.array()?;
        let aik_version = reader.u32()?;
        let role = Role::from_byte(reader.u8()?).ok_or(error)?;
        let signature = reader.array()?;
        reader.finish()?;
        let keys = if action.pins_keys() {
            Some(PinnedKeys {
                aik,
                aek,
                aik_version,
            })
        } else if is_zero(&aik) && is_zero(&aek) && aik_version == 0 {
            None
        } else {
            return Err(error);
        };
        let entry = LogEntry {
            crew,
            seq,
            prev,
            minute,
            actor,
            action,
            subject,
            keys,
            role,
        };
        entry.check_shape(kind)?;
        Ok((entry, signature))
    }
}

pub fn entry_hash(entry: &[u8]) -> [u8; 32] {
    LogKind::Crew.hash(entry)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Member {
    pub role: Role,
    pub keys: PinnedKeys,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogState {
    pub kind: LogKind,
    pub crew: Id,
    pub next_seq: u64,
    pub head: [u8; 32],
    pub minute: u32,
    pub members: BTreeMap<Id, Member>,
    pub joined: BTreeMap<Id, u64>,
    pub deleted: bool,
}

impl LogState {
    pub fn new(crew: Id) -> LogState {
        LogState::with_kind(LogKind::Crew, crew)
    }

    pub fn with_kind(kind: LogKind, id: Id) -> LogState {
        LogState {
            kind,
            crew: id,
            next_seq: 0,
            head: [0; 32],
            minute: 0,
            members: BTreeMap::new(),
            joined: BTreeMap::new(),
            deleted: false,
        }
    }

    pub fn replay<'a>(crew: Id, entries: impl IntoIterator<Item = &'a [u8]>) -> Result<LogState> {
        LogState::replay_as(LogKind::Crew, crew, entries)
    }

    pub fn replay_as<'a>(
        kind: LogKind,
        id: Id,
        entries: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<LogState> {
        let mut state = LogState::with_kind(kind, id);
        for entry in entries {
            state.apply(entry)?;
        }
        Ok(state)
    }

    pub fn successor(&self) -> Option<Id> {
        let owner = self.owner();
        let earliest = |role: Role| {
            self.members
                .iter()
                .filter(|(id, member)| Some(**id) != owner && member.role == role)
                .min_by_key(|(id, _)| (self.joined.get(*id).copied().unwrap_or(u64::MAX), **id))
                .map(|(id, _)| *id)
        };
        earliest(Role::Admin).or_else(|| earliest(Role::Member))
    }

    pub fn owner(&self) -> Option<Id> {
        self.members
            .iter()
            .find(|(_, member)| member.role == Role::Owner)
            .map(|(id, _)| *id)
    }

    pub fn admins(&self) -> usize {
        self.members
            .values()
            .filter(|member| member.role == Role::Admin)
            .count()
    }

    pub fn head_seq(&self) -> Option<u64> {
        self.next_seq.checked_sub(1)
    }

    fn role_of(&self, user: &Id) -> Role {
        self.members
            .get(user)
            .map_or(Role::None, |member| member.role)
    }

    fn allowed(&self, entry: &LogEntry) -> bool {
        let actor = self.role_of(&entry.actor);
        let subject = self.role_of(&entry.subject);
        match entry.action {
            Action::Create => entry.actor == entry.subject,
            Action::Add => actor >= Role::Admin && subject == Role::None,
            Action::Remove => {
                subject != Role::None
                    && subject != Role::Owner
                    && (entry.actor == entry.subject || actor > subject)
            }
            Action::Role => actor == Role::Owner && subject != Role::None && subject != Role::Owner,
            Action::Transfer => {
                actor == Role::Owner && subject != Role::None && entry.actor != entry.subject
            }
            Action::Reaffirm => {
                let pinned = self.members.get(&entry.subject);
                let newer = matches!(
                    (pinned, &entry.keys),
                    (Some(member), Some(keys)) if keys.aik_version > member.keys.aik_version
                );
                let other_admin = self
                    .members
                    .iter()
                    .any(|(id, member)| *id != entry.subject && member.role >= Role::Admin);
                let by_admin = entry.actor != entry.subject && actor >= Role::Admin;
                let by_self = entry.actor == entry.subject && !other_admin;
                newer && (by_admin || by_self)
            }
            Action::Delete => actor == Role::Owner && entry.actor == entry.subject,
            Action::Succeed => {
                subject == Role::Owner
                    && entry.actor != entry.subject
                    && self.successor() == Some(entry.actor)
            }
        }
    }

    fn signer(&self, entry: &LogEntry) -> Option<[u8; KEY_LEN]> {
        match (entry.action, &entry.keys) {
            (Action::Create, Some(keys)) => Some(keys.aik),
            _ => self.members.get(&entry.actor).map(|member| member.keys.aik),
        }
    }

    fn effect(&mut self, entry: &LogEntry) -> Result<()> {
        match (entry.action, entry.keys) {
            (Action::Create | Action::Add, Some(keys)) => {
                self.members.insert(
                    entry.subject,
                    Member {
                        role: entry.role,
                        keys,
                    },
                );
                self.joined.insert(entry.subject, entry.seq);
            }
            (Action::Remove, _) => {
                self.members.remove(&entry.subject);
                self.joined.remove(&entry.subject);
            }
            (Action::Succeed, _) => {
                self.members.remove(&entry.subject);
                self.joined.remove(&entry.subject);
                if let Some(member) = self.members.get_mut(&entry.actor) {
                    member.role = Role::Owner;
                }
            }
            (Action::Role, _) => {
                if let Some(member) = self.members.get_mut(&entry.subject) {
                    member.role = entry.role;
                }
            }
            (Action::Transfer, _) => {
                if let Some(member) = self.members.get_mut(&entry.subject) {
                    member.role = Role::Owner;
                }
                if let Some(member) = self.members.get_mut(&entry.actor) {
                    member.role = Role::Admin;
                }
            }
            (Action::Reaffirm, Some(keys)) => {
                if let Some(member) = self.members.get_mut(&entry.subject) {
                    member.keys = keys;
                }
            }
            (Action::Delete, _) => self.deleted = true,
            _ => return Err(self.kind.error()),
        }
        if self.members.len() > MEMBERS_MAX
            || self.admins() > self.kind.admins_max()
            || self.owner().is_none()
        {
            return Err(self.kind.error());
        }
        Ok(())
    }

    pub fn apply(&mut self, bytes: &[u8]) -> Result<LogEntry> {
        let error = self.kind.error();
        let (entry, signature) = LogEntry::parse_as(self.kind, bytes)?;
        let chained = if entry.seq == 0 {
            is_zero(&entry.prev)
        } else {
            entry.prev == self.head
        };
        if self.deleted
            || entry.crew != self.crew
            || entry.seq != self.next_seq
            || !chained
            || entry.minute < self.minute
            || !self.allowed(&entry)
        {
            return Err(error);
        }
        let signer = self.signer(&entry).ok_or(error)?;
        verify(
            &signer,
            &self.kind.label(),
            &bytes[..ENTRY_SIGNED_LEN],
            &signature,
            error,
        )?;
        let mut next = self.clone();
        next.effect(&entry)?;
        next.head = self.kind.hash(bytes);
        next.next_seq += 1;
        next.minute = entry.minute;
        *self = next;
        Ok(entry)
    }
}

pub fn key_id(cck: &[u8; KEY_LEN], crew: &Id, epoch: u32) -> Result<[u8; KID_LEN]> {
    Ok(*hkdf::<KID_LEN>(
        cck,
        crew,
        &[&t_c("kid"), &epoch.to_be_bytes()],
    )?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EpochRecord {
    pub crew: Id,
    pub epoch: u32,
    pub kid: [u8; KID_LEN],
    pub log_seq: u64,
    pub linked: bool,
    pub rotator: Id,
}

impl EpochRecord {
    fn body(&self) -> [u8; EPOCH_SIGNED_LEN] {
        let mut out = [0u8; EPOCH_SIGNED_LEN];
        out[..4].copy_from_slice(&EPOCH_MAGIC);
        out[4] = CREW_VERSION;
        out[5..21].copy_from_slice(&self.crew);
        out[21..25].copy_from_slice(&self.epoch.to_be_bytes());
        out[25..41].copy_from_slice(&self.kid);
        out[41..49].copy_from_slice(&self.log_seq.to_be_bytes());
        out[49] = u8::from(self.linked);
        out[50..66].copy_from_slice(&self.rotator);
        out
    }

    fn check_shape(&self) -> Result<()> {
        let first_ok = self.epoch != 1 || (!self.linked && self.log_seq == 0);
        if self.epoch >= 1
            && first_ok
            && self.log_seq < LOG_MAX
            && !is_zero(&self.crew)
            && !is_zero(&self.kid)
            && !is_zero(&self.rotator)
        {
            Ok(())
        } else {
            Err(Error::CrewEpoch)
        }
    }

    pub fn sign(&self, secrets: &IdentitySecrets) -> Result<[u8; EPOCH_LEN]> {
        self.check_shape()?;
        let body = self.body();
        let mut out = [0u8; EPOCH_LEN];
        out[..EPOCH_SIGNED_LEN].copy_from_slice(&body);
        out[EPOCH_SIGNED_LEN..].copy_from_slice(&secrets.sign(&t_c("epoch"), &body));
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<(EpochRecord, [u8; SIGNATURE_LEN])> {
        if bytes.len() != EPOCH_LEN {
            return Err(Error::CrewEpoch);
        }
        let mut reader = Reader::new(bytes, Error::CrewEpoch);
        reader.magic(EPOCH_MAGIC, CREW_VERSION)?;
        let crew = reader.array()?;
        let epoch = reader.u32()?;
        let kid = reader.array()?;
        let log_seq = reader.u64()?;
        let linked = match reader.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::CrewEpoch),
        };
        let rotator = reader.array()?;
        let signature = reader.array()?;
        reader.finish()?;
        let record = EpochRecord {
            crew,
            epoch,
            kid,
            log_seq,
            linked,
            rotator,
        };
        record.check_shape()?;
        Ok((record, signature))
    }

    pub fn verify(bytes: &[u8], at_log_seq: &LogState, head_seq: u64) -> Result<EpochRecord> {
        let (record, signature) = EpochRecord::parse(bytes)?;
        let member = at_log_seq
            .members
            .get(&record.rotator)
            .ok_or(Error::CrewEpoch)?;
        let unlinked_ok = record.linked || record.epoch == 1 || member.role == Role::Owner;
        if at_log_seq.kind != LogKind::Crew
            || record.crew != at_log_seq.crew
            || at_log_seq.head_seq() != Some(record.log_seq)
            || record.log_seq > head_seq
            || at_log_seq.deleted
            || !unlinked_ok
            || (record.epoch == 1 && member.role != Role::Owner)
        {
            return Err(Error::CrewEpoch);
        }
        verify(
            &member.keys.aik,
            &t_c("epoch"),
            &bytes[..EPOCH_SIGNED_LEN],
            &signature,
            Error::CrewEpoch,
        )?;
        Ok(record)
    }
}

fn link_key(cck: &[u8; KEY_LEN], crew: &Id, epoch: u32) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    hkdf::<KEY_LEN>(cck, crew, &[&t_c("link"), &epoch.to_be_bytes()])
}

fn link_aad(crew: &Id, epoch: u32) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[..4].copy_from_slice(&LINK_MAGIC);
    out[4..20].copy_from_slice(crew);
    out[20..].copy_from_slice(&epoch.to_be_bytes());
    out
}

pub fn seal_link(
    cck: &[u8; KEY_LEN],
    previous: &[u8; KEY_LEN],
    crew: &Id,
    epoch: u32,
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; LINK_LEN]> {
    if epoch < 2 || is_zero(&nonce) || is_zero(previous) {
        return Err(Error::CrewEpoch);
    }
    let key = link_key(cck, crew, epoch)?;
    let mut out = [0u8; LINK_LEN];
    out[..NONCE_LEN].copy_from_slice(&nonce);
    let body = &mut out[NONCE_LEN..NONCE_LEN + KEY_LEN];
    body.copy_from_slice(previous);
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached((&nonce).into(), &link_aad(crew, epoch), body.into())
        .map_err(|_| Error::CrewEpoch)?;
    out[NONCE_LEN + KEY_LEN..].copy_from_slice(&tag);
    Ok(out)
}

pub fn open_link(
    cck: &[u8; KEY_LEN],
    link: &[u8],
    crew: &Id,
    epoch: u32,
    previous_kid: &[u8; KID_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    if link.len() != LINK_LEN || epoch < 2 {
        return Err(Error::CrewEpoch);
    }
    let nonce: [u8; NONCE_LEN] = link[..NONCE_LEN].try_into().map_err(|_| Error::CrewEpoch)?;
    let tag: [u8; TAG_LEN] = link[NONCE_LEN + KEY_LEN..]
        .try_into()
        .map_err(|_| Error::CrewEpoch)?;
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    out.copy_from_slice(&link[NONCE_LEN..NONCE_LEN + KEY_LEN]);
    let key = link_key(cck, crew, epoch)?;
    let opened = Aes256Gcm::new((&*key).into()).decrypt_inout_detached(
        (&nonce).into(),
        &link_aad(crew, epoch),
        out.as_mut_slice().into(),
        (&tag).into(),
    );
    if opened.is_err() || key_id(&out, crew, epoch - 1)? != *previous_kid {
        out.zeroize();
        return Err(Error::CrewEpoch);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GrantTarget {
    pub crew: Id,
    pub epoch: u32,
    pub recipient: Id,
    pub recipient_aik_version: u32,
    pub kid: [u8; KID_LEN],
}

impl GrantTarget {
    fn info(&self) -> Vec<u8> {
        let label = t_c("grant");
        let mut out = Vec::with_capacity(label.len() + 2 * ID_LEN + 8);
        out.extend_from_slice(&label);
        out.extend_from_slice(&self.crew);
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.recipient);
        out.extend_from_slice(&self.recipient_aik_version.to_be_bytes());
        out
    }

    fn aad(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(5 + 2 * ID_LEN + 4 + KID_LEN);
        out.extend_from_slice(&GRANT_MAGIC);
        out.push(CREW_VERSION);
        out.extend_from_slice(&self.crew);
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.recipient);
        out.extend_from_slice(&self.kid);
        out
    }
}

#[cfg(feature = "client")]
pub(crate) fn seal_grant_with(
    cck: &[u8; KEY_LEN],
    recipient_aek: &[u8; KEY_LEN],
    target: &GrantTarget,
    rng: &mut impl hpke::rand_core::CryptoRng,
) -> Result<[u8; GRANT_LEN]> {
    if target.epoch == 0
        || is_zero(recipient_aek)
        || key_id(cck, &target.crew, target.epoch)? != target.kid
    {
        return Err(Error::CrewKey);
    }
    let public = <X25519HkdfSha256 as hpke::Kem>::PublicKey::from_bytes(recipient_aek)
        .map_err(|_| Error::CrewKey)?;
    let (enc, ct) =
        hpke::single_shot_seal_with_rng::<ChaCha20Poly1305, HkdfSha256, X25519HkdfSha256>(
            &OpModeS::Base,
            &public,
            &target.info(),
            cck,
            &target.aad(),
            rng,
        )
        .map_err(|_| Error::CrewKey)?;
    if ct.len() != GRANT_CT_LEN {
        return Err(Error::CrewKey);
    }
    let mut out = [0u8; GRANT_LEN];
    out[..4].copy_from_slice(&GRANT_MAGIC);
    out[4] = CREW_VERSION;
    out[5..9].copy_from_slice(&target.epoch.to_be_bytes());
    out[9..9 + GRANT_ENC_LEN].copy_from_slice(&enc.to_bytes());
    out[9 + GRANT_ENC_LEN..].copy_from_slice(&ct);
    Ok(out)
}

#[cfg(feature = "client")]
pub fn seal_grant(
    cck: &[u8; KEY_LEN],
    recipient_aek: &[u8; KEY_LEN],
    target: &GrantTarget,
) -> Result<[u8; GRANT_LEN]> {
    let mut rng = rand_core::UnwrapErr(getrandom::SysRng);
    seal_grant_with(cck, recipient_aek, target, &mut rng)
}

pub fn grant_epoch(grant: &[u8]) -> Result<u32> {
    if grant.len() != GRANT_LEN {
        return Err(Error::CrewKey);
    }
    let mut reader = Reader::new(grant, Error::CrewKey);
    reader.magic(GRANT_MAGIC, CREW_VERSION)?;
    let epoch = reader.u32()?;
    let enc: [u8; GRANT_ENC_LEN] = reader.array()?;
    if epoch == 0 || is_zero(&enc) {
        return Err(Error::CrewKey);
    }
    Ok(epoch)
}

pub fn open_grant(
    secrets: &IdentitySecrets,
    grant: &[u8],
    target: &GrantTarget,
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    if grant_epoch(grant)? != target.epoch {
        return Err(Error::CrewKey);
    }
    let private = <X25519HkdfSha256 as hpke::Kem>::PrivateKey::from_bytes(secrets.aek_secret())
        .map_err(|_| Error::CrewKey)?;
    let enc =
        <X25519HkdfSha256 as hpke::Kem>::EncappedKey::from_bytes(&grant[9..9 + GRANT_ENC_LEN])
            .map_err(|_| Error::CrewKey)?;
    let mut opened = hpke::single_shot_open::<ChaCha20Poly1305, HkdfSha256, X25519HkdfSha256>(
        &OpModeR::Base,
        &private,
        &enc,
        &target.info(),
        &grant[9 + GRANT_ENC_LEN..],
        &target.aad(),
    )
    .map_err(|_| Error::CrewKey)?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    let fits = opened.len() == KEY_LEN;
    if fits {
        key.copy_from_slice(&opened);
    }
    opened.zeroize();
    if !fits || is_zero(key.as_slice()) || key_id(&key, &target.crew, target.epoch)? != target.kid {
        return Err(Error::CrewKey);
    }
    Ok(key)
}

pub const CREW_KEY_SEALED_LEN: usize = KEY_LEN + TAG_LEN;
pub const PASTE_ENTRY_SEALED_LEN: usize = PASTE_RECORD_LEN + TAG_LEN;

fn epoch_label(label: Vec<u8>, id: &[u8], epoch: u32) -> Vec<u8> {
    let mut out = label;
    out.extend_from_slice(id);
    out.extend_from_slice(&epoch.to_be_bytes());
    out
}

pub fn crew_key_info(crew: &Id, epoch: u32) -> Vec<u8> {
    epoch_label(t_a("crew"), crew, epoch)
}

pub fn crew_key_key(
    vk: &[u8; KEY_LEN],
    user: &Id,
    crew: &Id,
    epoch: u32,
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    hkdf::<KEY_LEN>(vk, user, &[&crew_key_info(crew, epoch)])
}

pub fn crew_key_aad(user: &Id, crew: &Id, epoch: u32, kid: &[u8; KID_LEN]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + 2 * ID_LEN + 4 + KID_LEN);
    out.extend_from_slice(&CREW_KEY_MAGIC);
    out.push(CREW_VERSION);
    out.extend_from_slice(user);
    out.extend_from_slice(crew);
    out.extend_from_slice(&epoch.to_be_bytes());
    out.extend_from_slice(kid);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealedParts<const N: usize> {
    pub epoch: u32,
    pub nonce: [u8; NONCE_LEN],
    pub sealed: [u8; N],
}

fn assemble_sealed<const N: usize, const M: usize>(
    magic: [u8; 4],
    epoch: u32,
    nonce: &[u8; NONCE_LEN],
    sealed: &[u8],
) -> Result<[u8; M]> {
    if M != 9 + NONCE_LEN + N || sealed.len() != N || epoch == 0 || is_zero(nonce) {
        return Err(Error::CrewKey);
    }
    let mut out = [0u8; M];
    out[..4].copy_from_slice(&magic);
    out[4] = CREW_VERSION;
    out[5..9].copy_from_slice(&epoch.to_be_bytes());
    out[9..9 + NONCE_LEN].copy_from_slice(nonce);
    out[9 + NONCE_LEN..].copy_from_slice(sealed);
    Ok(out)
}

fn parse_sealed<const N: usize>(magic: [u8; 4], bytes: &[u8]) -> Result<SealedParts<N>> {
    if bytes.len() != 9 + NONCE_LEN + N {
        return Err(Error::CrewKey);
    }
    let mut reader = Reader::new(bytes, Error::CrewKey);
    reader.magic(magic, CREW_VERSION)?;
    let epoch = reader.u32()?;
    let nonce: [u8; NONCE_LEN] = reader.array()?;
    let sealed: [u8; N] = reader.array()?;
    reader.finish()?;
    if epoch == 0 || is_zero(&nonce) {
        return Err(Error::CrewKey);
    }
    Ok(SealedParts {
        epoch,
        nonce,
        sealed,
    })
}

pub fn assemble_crew_key(
    epoch: u32,
    nonce: &[u8; NONCE_LEN],
    sealed: &[u8],
) -> Result<[u8; CREW_KEY_LEN]> {
    assemble_sealed::<CREW_KEY_SEALED_LEN, CREW_KEY_LEN>(CREW_KEY_MAGIC, epoch, nonce, sealed)
}

pub fn parse_crew_key(entry: &[u8]) -> Result<SealedParts<CREW_KEY_SEALED_LEN>> {
    parse_sealed(CREW_KEY_MAGIC, entry)
}

pub fn seal_crew_key(
    vk: &[u8; KEY_LEN],
    user: &Id,
    crew: &Id,
    epoch: u32,
    cck: &[u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; CREW_KEY_LEN]> {
    if epoch == 0 || is_zero(&nonce) || is_zero(cck) {
        return Err(Error::CrewKey);
    }
    let kid = key_id(cck, crew, epoch)?;
    let key = crew_key_key(vk, user, crew, epoch)?;
    let mut sealed = Zeroizing::new([0u8; CREW_KEY_SEALED_LEN]);
    sealed[..KEY_LEN].copy_from_slice(cck);
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached(
            (&nonce).into(),
            &crew_key_aad(user, crew, epoch, &kid),
            (&mut sealed[..KEY_LEN]).into(),
        )
        .map_err(|_| Error::CrewKey)?;
    sealed[KEY_LEN..].copy_from_slice(&tag);
    assemble_crew_key(epoch, &nonce, sealed.as_slice())
}

pub fn crew_key_epoch(entry: &[u8]) -> Result<u32> {
    parse_crew_key(entry).map(|parts| parts.epoch)
}

pub fn open_crew_key(
    vk: &[u8; KEY_LEN],
    user: &Id,
    crew: &Id,
    entry: &[u8],
    kid: &[u8; KID_LEN],
) -> Result<(u32, Zeroizing<[u8; KEY_LEN]>)> {
    let parts = parse_crew_key(entry)?;
    let epoch = parts.epoch;
    let tag: [u8; TAG_LEN] = parts.sealed[KEY_LEN..]
        .try_into()
        .map_err(|_| Error::CrewKey)?;
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    out.copy_from_slice(&parts.sealed[..KEY_LEN]);
    let key = crew_key_key(vk, user, crew, epoch)?;
    let opened = Aes256Gcm::new((&*key).into()).decrypt_inout_detached(
        (&parts.nonce).into(),
        &crew_key_aad(user, crew, epoch, kid),
        out.as_mut_slice().into(),
        (&tag).into(),
    );
    if opened.is_err() || key_id(&out, crew, epoch)? != *kid {
        out.zeroize();
        return Err(Error::CrewKey);
    }
    Ok((epoch, out))
}

#[derive(Clone, PartialEq, Eq)]
pub struct PasteEntry {
    pub key: Zeroizing<[u8; KEY_LEN]>,
    pub revision: u32,
    pub title: Zeroizing<String>,
}

impl core::fmt::Debug for PasteEntry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PasteEntry")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

pub fn paste_entry_info(root: &[u8; ROOT_ID_LEN], epoch: u32) -> Vec<u8> {
    epoch_label(t_c("paste"), root, epoch)
}

fn paste_entry_key(
    cck: &[u8; KEY_LEN],
    crew: &Id,
    root: &[u8; ROOT_ID_LEN],
    epoch: u32,
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    hkdf::<KEY_LEN>(cck, crew, &[&paste_entry_info(root, epoch)])
}

pub fn paste_entry_aad(crew: &Id, root: &[u8; ROOT_ID_LEN], epoch: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + ID_LEN + ROOT_ID_LEN + 4);
    out.extend_from_slice(&PASTE_ENTRY_MAGIC);
    out.push(CREW_VERSION);
    out.extend_from_slice(crew);
    out.extend_from_slice(root);
    out.extend_from_slice(&epoch.to_be_bytes());
    out
}

pub fn encode_paste_record(entry: &PasteEntry) -> Result<Zeroizing<[u8; PASTE_RECORD_LEN]>> {
    if is_zero(entry.key.as_slice()) {
        return Err(Error::CrewKey);
    }
    let title = crate::text::title_record(&entry.title)?;
    let mut out = Zeroizing::new([0u8; PASTE_RECORD_LEN]);
    out[0] = CREW_VERSION;
    out[1..=KEY_LEN].copy_from_slice(entry.key.as_slice());
    out[1 + KEY_LEN..5 + KEY_LEN].copy_from_slice(&entry.revision.to_be_bytes());
    out[5 + KEY_LEN..].copy_from_slice(title.as_slice());
    Ok(out)
}

pub fn decode_paste_record(record: &[u8]) -> Result<PasteEntry> {
    if record.len() != PASTE_RECORD_LEN || record[0] != CREW_VERSION {
        return Err(Error::Decrypt);
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&record[1..=KEY_LEN]);
    let revision = u32::from_be_bytes(
        record[1 + KEY_LEN..5 + KEY_LEN]
            .try_into()
            .map_err(|_| Error::Decrypt)?,
    );
    let title = parse_title_record(&record[5 + KEY_LEN..])?;
    if is_zero(key.as_slice()) {
        return Err(Error::Decrypt);
    }
    Ok(PasteEntry {
        key,
        revision,
        title,
    })
}

pub fn assemble_paste_entry(
    epoch: u32,
    nonce: &[u8; NONCE_LEN],
    sealed: &[u8],
) -> Result<[u8; PASTE_ENTRY_LEN]> {
    assemble_sealed::<PASTE_ENTRY_SEALED_LEN, PASTE_ENTRY_LEN>(
        PASTE_ENTRY_MAGIC,
        epoch,
        nonce,
        sealed,
    )
}

pub fn parse_paste_entry(entry: &[u8]) -> Result<SealedParts<PASTE_ENTRY_SEALED_LEN>> {
    parse_sealed(PASTE_ENTRY_MAGIC, entry)
}

pub fn seal_paste_entry(
    cck: &[u8; KEY_LEN],
    crew: &Id,
    root: &[u8; ROOT_ID_LEN],
    epoch: u32,
    entry: &PasteEntry,
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; PASTE_ENTRY_LEN]> {
    if epoch == 0 || is_zero(&nonce) || is_zero(root) {
        return Err(Error::CrewKey);
    }
    let record = encode_paste_record(entry)?;
    let key = paste_entry_key(cck, crew, root, epoch)?;
    let mut sealed = Zeroizing::new([0u8; PASTE_ENTRY_SEALED_LEN]);
    sealed[..PASTE_RECORD_LEN].copy_from_slice(record.as_slice());
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached(
            (&nonce).into(),
            &paste_entry_aad(crew, root, epoch),
            (&mut sealed[..PASTE_RECORD_LEN]).into(),
        )
        .map_err(|_| Error::CrewKey)?;
    sealed[PASTE_RECORD_LEN..].copy_from_slice(&tag);
    assemble_paste_entry(epoch, &nonce, sealed.as_slice())
}

pub fn paste_entry_epoch(entry: &[u8]) -> Result<u32> {
    parse_paste_entry(entry).map(|parts| parts.epoch)
}

pub fn open_paste_entry(
    cck: &[u8; KEY_LEN],
    crew: &Id,
    root: &[u8; ROOT_ID_LEN],
    entry: &[u8],
) -> Result<PasteEntry> {
    let parts = parse_paste_entry(entry)?;
    let tag: [u8; TAG_LEN] = parts.sealed[PASTE_RECORD_LEN..]
        .try_into()
        .map_err(|_| Error::CrewKey)?;
    let mut body = Zeroizing::new([0u8; PASTE_RECORD_LEN]);
    body.copy_from_slice(&parts.sealed[..PASTE_RECORD_LEN]);
    let key = paste_entry_key(cck, crew, root, parts.epoch)?;
    Aes256Gcm::new((&*key).into())
        .decrypt_inout_detached(
            (&parts.nonce).into(),
            &paste_entry_aad(crew, root, parts.epoch),
            body.as_mut_slice().into(),
            (&tag).into(),
        )
        .map_err(|_| Error::Decrypt)?;
    decode_paste_record(body.as_slice())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn person(seed: u8) -> (Id, IdentitySecrets) {
        (
            [seed; 16],
            IdentitySecrets::new([seed; 32], [seed.wrapping_add(100); 32])
                .unwrap_or_else(|_| unreachable!()),
        )
    }

    pub(crate) const CREW: Id = [0xC0; 16];

    pub(crate) struct Log {
        pub entries: Vec<[u8; ENTRY_LEN]>,
        pub state: LogState,
    }

    impl Log {
        pub(crate) fn new() -> Log {
            Log {
                entries: Vec::new(),
                state: LogState::new(CREW),
            }
        }

        pub(crate) fn entry(
            &self,
            actor: Id,
            action: Action,
            subject: (Id, Option<&IdentitySecrets>, u32),
            role: Role,
        ) -> LogEntry {
            LogEntry {
                crew: CREW,
                seq: self.state.next_seq,
                prev: if self.state.next_seq == 0 {
                    [0; 32]
                } else {
                    self.state.head
                },
                minute: 29_000_000 + u32::try_from(self.state.next_seq).unwrap_or(0),
                actor,
                action,
                subject: subject.0,
                keys: subject.1.map(|secrets| PinnedKeys {
                    aik: secrets.aik(),
                    aek: secrets.aek(),
                    aik_version: subject.2,
                }),
                role,
            }
        }

        pub(crate) fn push(
            &mut self,
            entry: &LogEntry,
            signer: &IdentitySecrets,
        ) -> Result<LogEntry> {
            let bytes = entry.sign(signer)?;
            let applied = self.state.apply(&bytes)?;
            self.entries.push(bytes);
            Ok(applied)
        }
    }

    #[test]
    fn a_scripted_log_replays() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let (bo, bo_keys) = person(3);
        let (cy, cy_keys) = person(4);
        let mut log = Log::new();
        let create = log.entry(
            owner,
            Action::Create,
            (owner, Some(&owner_keys), 1),
            Role::Owner,
        );
        assert!(log.push(&create, &owner_keys).is_ok());
        for (id, keys) in [(ana, &ana_keys), (bo, &bo_keys), (cy, &cy_keys)] {
            let add = log.entry(owner, Action::Add, (id, Some(keys), 1), Role::Member);
            assert!(log.push(&add, &owner_keys).is_ok());
        }
        let promote = log.entry(owner, Action::Role, (ana, None, 0), Role::Admin);
        assert!(log.push(&promote, &owner_keys).is_ok());
        let remove = log.entry(ana, Action::Remove, (bo, None, 0), Role::None);
        assert!(log.push(&remove, &ana_keys).is_ok());
        let leave = log.entry(cy, Action::Remove, (cy, None, 0), Role::None);
        assert!(log.push(&leave, &cy_keys).is_ok());
        let transfer = log.entry(owner, Action::Transfer, (ana, None, 0), Role::Owner);
        assert!(log.push(&transfer, &owner_keys).is_ok());
        let (_, owner_new) = person(9);
        let reaffirm = log.entry(
            ana,
            Action::Reaffirm,
            (owner, Some(&owner_new), 2),
            Role::None,
        );
        assert!(log.push(&reaffirm, &ana_keys).is_ok());
        assert_eq!(log.state.owner(), Some(ana));
        assert_eq!(log.state.members.len(), 2);
        assert_eq!(
            log.state
                .members
                .get(&owner)
                .map(|m| (m.role, m.keys.aik_version)),
            Some((Role::Admin, 2))
        );
        let replayed = LogState::replay(CREW, log.entries.iter().map(<[u8; ENTRY_LEN]>::as_slice))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(replayed, log.state);
        let delete = log.entry(ana, Action::Delete, (ana, None, 0), Role::None);
        assert!(log.push(&delete, &ana_keys).is_ok());
        let after = log.entry(ana, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        assert_eq!(log.push(&after, &ana_keys).err(), Some(Error::CrewLog));
    }

    #[test]
    fn entries_outside_the_rules_are_refused() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let (bo, bo_keys) = person(3);
        let mut log = Log::new();
        let create = log.entry(
            owner,
            Action::Create,
            (owner, Some(&owner_keys), 1),
            Role::Owner,
        );
        let mut forged_create = create;
        forged_create.actor = ana;
        assert!(log.push(&forged_create, &ana_keys).is_err());
        assert!(log.push(&create, &owner_keys).is_ok());
        let add = log.entry(owner, Action::Add, (ana, Some(&ana_keys), 1), Role::Member);
        assert!(log.push(&add, &owner_keys).is_ok());
        let by_member = log.entry(ana, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        assert_eq!(log.push(&by_member, &ana_keys).err(), Some(Error::CrewLog));
        let wrong_signer = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        assert_eq!(
            log.push(&wrong_signer, &bo_keys).err(),
            Some(Error::CrewLog)
        );
        let remove_owner = log.entry(ana, Action::Remove, (owner, None, 0), Role::None);
        assert_eq!(
            log.push(&remove_owner, &ana_keys).err(),
            Some(Error::CrewLog)
        );
        let mut gap = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        gap.seq += 1;
        assert_eq!(log.push(&gap, &owner_keys).err(), Some(Error::CrewLog));
        let mut broken = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        broken.prev[0] ^= 1;
        assert_eq!(log.push(&broken, &owner_keys).err(), Some(Error::CrewLog));
        let mut early = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        early.minute = 1;
        assert_eq!(log.push(&early, &owner_keys).err(), Some(Error::CrewLog));
        let mut other_crew = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        other_crew.crew = [1; 16];
        assert_eq!(
            log.push(&other_crew, &owner_keys).err(),
            Some(Error::CrewLog)
        );
        let stale = log.entry(
            owner,
            Action::Reaffirm,
            (ana, Some(&ana_keys), 1),
            Role::None,
        );
        assert_eq!(log.push(&stale, &owner_keys).err(), Some(Error::CrewLog));
        let self_reaffirm = log.entry(ana, Action::Reaffirm, (ana, Some(&bo_keys), 2), Role::None);
        assert_eq!(
            log.push(&self_reaffirm, &ana_keys).err(),
            Some(Error::CrewLog)
        );
        let readd = log.entry(owner, Action::Add, (ana, Some(&ana_keys), 1), Role::Member);
        assert_eq!(log.push(&readd, &owner_keys).err(), Some(Error::CrewLog));
        assert_eq!(log.state.next_seq, 2);
        let good = log.entry(owner, Action::Add, (bo, Some(&bo_keys), 1), Role::Member);
        let signed = good.sign(&owner_keys).unwrap_or_else(|_| unreachable!());
        for index in 0..ENTRY_LEN {
            let mut bad = signed;
            bad[index] ^= 0x01;
            assert!(log.state.clone().apply(&bad).is_err(), "{index}");
        }
    }

    #[test]
    fn admin_and_member_caps_hold() {
        let (owner, owner_keys) = person(1);
        let mut log = Log::new();
        let create = log.entry(
            owner,
            Action::Create,
            (owner, Some(&owner_keys), 1),
            Role::Owner,
        );
        assert!(log.push(&create, &owner_keys).is_ok());
        let people: Vec<(Id, IdentitySecrets)> = (2..=7).map(person).collect();
        for (id, keys) in &people {
            let add = log.entry(owner, Action::Add, (*id, Some(keys), 1), Role::Member);
            assert!(log.push(&add, &owner_keys).is_ok());
        }
        for (index, (id, _)) in people.iter().enumerate() {
            let promote = log.entry(owner, Action::Role, (*id, None, 0), Role::Admin);
            let outcome = log.push(&promote, &owner_keys);
            assert_eq!(outcome.is_ok(), index < ADMINS_MAX, "{index}");
        }
    }

    #[test]
    fn epochs_and_links_follow_the_log() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let mut log = Log::new();
        let create = log.entry(
            owner,
            Action::Create,
            (owner, Some(&owner_keys), 1),
            Role::Owner,
        );
        assert!(log.push(&create, &owner_keys).is_ok());
        let at_create = log.state.clone();
        let add = log.entry(owner, Action::Add, (ana, Some(&ana_keys), 1), Role::Member);
        assert!(log.push(&add, &owner_keys).is_ok());
        let first = [0x11u8; 32];
        let second = [0x22u8; 32];
        let record = EpochRecord {
            crew: CREW,
            epoch: 1,
            kid: key_id(&first, &CREW, 1).unwrap_or_else(|_| unreachable!()),
            log_seq: 0,
            linked: false,
            rotator: owner,
        };
        let signed = record.sign(&owner_keys).unwrap_or_else(|_| unreachable!());
        assert_eq!(EpochRecord::verify(&signed, &at_create, 1), Ok(record));
        assert!(EpochRecord::verify(&signed, &log.state, 1).is_err());
        let rotation = EpochRecord {
            crew: CREW,
            epoch: 2,
            kid: key_id(&second, &CREW, 2).unwrap_or_else(|_| unreachable!()),
            log_seq: 1,
            linked: true,
            rotator: ana,
        };
        let rotated = rotation.sign(&ana_keys).unwrap_or_else(|_| unreachable!());
        assert_eq!(EpochRecord::verify(&rotated, &log.state, 1), Ok(rotation));
        let forged = rotation
            .sign(&owner_keys)
            .unwrap_or_else(|_| unreachable!());
        assert!(EpochRecord::verify(&forged, &log.state, 1).is_err());
        let unlinked = EpochRecord {
            linked: false,
            ..rotation
        }
        .sign(&ana_keys)
        .unwrap_or_else(|_| unreachable!());
        assert!(EpochRecord::verify(&unlinked, &log.state, 1).is_err());
        let link = seal_link(&second, &first, &CREW, 2, [3; 12]).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            open_link(&second, &link, &CREW, 2, &record.kid).map(|k| *k),
            Ok(first)
        );
        assert!(open_link(&second, &link, &CREW, 2, &rotation.kid).is_err());
        assert!(open_link(&first, &link, &CREW, 2, &record.kid).is_err());
        assert!(open_link(&second, &link, &[1; 16], 2, &record.kid).is_err());
    }

    #[test]
    #[cfg(feature = "client")]
    fn grants_open_only_for_their_target() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let first = [0x11u8; 32];
        let second = [0x22u8; 32];
        let old_kid = key_id(&first, &CREW, 1).unwrap_or_else(|_| unreachable!());
        let kid = key_id(&second, &CREW, 2).unwrap_or_else(|_| unreachable!());
        let target = GrantTarget {
            crew: CREW,
            epoch: 2,
            recipient: ana,
            recipient_aik_version: 1,
            kid,
        };
        let grant =
            seal_grant(&second, &ana_keys.aek(), &target).unwrap_or_else(|_| unreachable!());
        assert_eq!(grant_epoch(&grant), Ok(2));
        assert_eq!(
            open_grant(&ana_keys, &grant, &target).map(|k| *k),
            Ok(second)
        );
        assert!(open_grant(&owner_keys, &grant, &target).is_err());
        assert!(
            open_grant(
                &ana_keys,
                &grant,
                &GrantTarget {
                    recipient: owner,
                    ..target
                }
            )
            .is_err()
        );
        assert!(
            open_grant(
                &ana_keys,
                &grant,
                &GrantTarget {
                    recipient_aik_version: 2,
                    ..target
                }
            )
            .is_err()
        );
        assert!(
            open_grant(
                &ana_keys,
                &grant,
                &GrantTarget {
                    kid: old_kid,
                    ..target
                }
            )
            .is_err()
        );
        assert!(seal_grant(&first, &ana_keys.aek(), &target).is_err());
    }

    #[test]
    fn stored_keys_and_paste_entries_bind_their_context() {
        let (owner, _) = person(1);
        let (ana, _) = person(2);
        let first = [0x11u8; 32];
        let second = [0x22u8; 32];
        let kid = key_id(&second, &CREW, 2).unwrap_or_else(|_| unreachable!());
        let vk = [0x77u8; 32];
        let stored =
            seal_crew_key(&vk, &ana, &CREW, 2, &second, [5; 12]).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            open_crew_key(&vk, &ana, &CREW, &stored, &kid).map(|(e, k)| (e, *k)),
            Ok((2, second))
        );
        assert!(open_crew_key(&vk, &owner, &CREW, &stored, &kid).is_err());
        assert!(open_crew_key(&vk, &ana, &[2; 16], &stored, &kid).is_err());
        let root = [0x5A; 32];
        let entry = PasteEntry {
            key: Zeroizing::new([0x66; 32]),
            revision: 3,
            title: Zeroizing::new("members only notes".to_owned()),
        };
        let sealed = seal_paste_entry(&second, &CREW, &root, 2, &entry, [6; 12])
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(sealed.len(), PASTE_ENTRY_LEN);
        assert_eq!(paste_entry_epoch(&sealed), Ok(2));
        assert_eq!(open_paste_entry(&second, &CREW, &root, &sealed), Ok(entry));
        assert!(open_paste_entry(&second, &CREW, &[0x5B; 32], &sealed).is_err());
        assert!(open_paste_entry(&first, &CREW, &root, &sealed).is_err());
        let mut moved = sealed;
        moved[8] = 1;
        assert!(open_paste_entry(&second, &CREW, &root, &moved).is_err());
    }
}
