use std::collections::BTreeMap;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, is_zero};
use crate::crew::{
    Action, EpochRecord, LOG_MAX, LogEntry, LogKind, LogState, MEMBERS_MAX, Member, PinnedKeys,
    Role,
};
use crate::error::{Error, Result};
use crate::identity::verify_identity;

pub const CHECKPOINT_MAGIC: [u8; 4] = *b"DXCK";
pub const CHECKPOINT_VERSION: u8 = 0x01;
pub const CHANGES_MAX: usize = 40_000;
pub(crate) const STATE_LEN: usize = 4 + 1 + ID_LEN + 8 + 32 + 4 + 8 + 1;
const MEMBER_LEN: usize = ID_LEN + 1 + 2 * KEY_LEN + 4;
const CHANGE_LEN: usize = 8 + MEMBER_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Change {
    seq: u64,
    user: Id,
    member: Option<Member>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewHistory {
    state: LogState,
    changes: Vec<Change>,
    deleted_at: Option<u64>,
}

fn write_member(out: &mut Vec<u8>, user: &Id, member: Option<&Member>) {
    out.extend_from_slice(user);
    match member {
        Some(member) => {
            out.push(member.role.byte());
            out.extend_from_slice(&member.keys.aik);
            out.extend_from_slice(&member.keys.aek);
            out.extend_from_slice(&member.keys.aik_version.to_be_bytes());
        }
        None => out.extend_from_slice(&[0u8; 1 + 2 * KEY_LEN + 4]),
    }
}

fn read_member(reader: &mut Reader<'_>, error: Error) -> Result<(Id, Option<Member>)> {
    let user: Id = reader.array()?;
    let role = Role::from_byte(reader.u8()?).ok_or(error)?;
    let keys = PinnedKeys {
        aik: reader.array()?,
        aek: reader.array()?,
        aik_version: reader.u32()?,
    };
    if is_zero(&user) {
        return Err(error);
    }
    if role == Role::None {
        let blank = is_zero(&keys.aik) && is_zero(&keys.aek) && keys.aik_version == 0;
        return if blank { Ok((user, None)) } else { Err(error) };
    }
    if is_zero(&keys.aik) || is_zero(&keys.aek) || keys.aik_version == 0 {
        return Err(error);
    }
    Ok((user, Some(Member { role, keys })))
}

impl CrewHistory {
    pub fn new(crew: Id) -> Result<CrewHistory> {
        CrewHistory::with_kind(LogKind::Crew, crew)
    }

    pub fn with_kind(kind: LogKind, id: Id) -> Result<CrewHistory> {
        if is_zero(&id) {
            return Err(kind.error());
        }
        Ok(CrewHistory {
            state: LogState::with_kind(kind, id),
            changes: Vec::new(),
            deleted_at: None,
        })
    }

    pub fn state(&self) -> &LogState {
        &self.state
    }

    pub fn kind(&self) -> LogKind {
        self.state.kind
    }

    pub fn push(&mut self, bytes: &[u8], subject_identity: Option<&[u8]>) -> Result<LogEntry> {
        let error = self.state.kind.error();
        let (parsed, _) = LogEntry::parse_as(self.state.kind, bytes)?;
        if let (Some(identity), Some(keys)) = (subject_identity, parsed.keys) {
            let statement =
                verify_identity(identity, &parsed.subject, keys.aik_version).map_err(|_| error)?;
            if statement.aik != keys.aik || statement.aek != keys.aek {
                return Err(error);
            }
        }
        if self.changes.len() + 2 > CHANGES_MAX {
            return Err(error);
        }
        let before = self.state.clone();
        let entry = self.state.apply(bytes)?;
        for user in [entry.actor, entry.subject] {
            let now = self.state.members.get(&user).copied();
            let was = before.members.get(&user).copied();
            let recorded = self
                .changes
                .iter()
                .any(|change| change.seq == entry.seq && change.user == user);
            if now != was && !recorded {
                self.changes.push(Change {
                    seq: entry.seq,
                    user,
                    member: now,
                });
            }
        }
        if entry.action == Action::Delete {
            self.deleted_at = Some(entry.seq);
        }
        Ok(entry)
    }

    pub fn head_seq(&self) -> Result<u64> {
        self.state.head_seq().ok_or(self.state.kind.error())
    }

    pub fn member(&self, user: &Id) -> Result<Member> {
        self.state
            .members
            .get(user)
            .copied()
            .ok_or(self.state.kind.error())
    }

    pub fn role(&self, user: &Id) -> Role {
        self.state
            .members
            .get(user)
            .map_or(Role::None, |member| member.role)
    }

    pub fn members(&self) -> Vec<Id> {
        self.state.members.keys().copied().collect()
    }

    pub fn member_at(&self, seq: u64, user: &Id) -> Option<Member> {
        self.changes
            .iter()
            .rev()
            .find(|change| change.seq <= seq && change.user == *user)
            .and_then(|change| change.member)
    }

    pub fn snapshot(&self, seq: u64) -> Result<LogState> {
        let head = self.head_seq()?;
        if seq > head {
            return Err(self.state.kind.error());
        }
        let mut members = BTreeMap::new();
        let mut joined = BTreeMap::new();
        for change in self.changes.iter().take_while(|change| change.seq <= seq) {
            if let Some(member) = change.member {
                if members.insert(change.user, member).is_none() {
                    joined.insert(change.user, change.seq);
                }
            } else {
                members.remove(&change.user);
                joined.remove(&change.user);
            }
        }
        Ok(LogState {
            kind: self.state.kind,
            crew: self.state.crew,
            next_seq: seq + 1,
            head: self.state.head,
            minute: self.state.minute,
            members,
            joined,
            deleted: self.deleted_at.is_some_and(|at| at <= seq),
        })
    }

    pub fn verify_epoch(&self, bytes: &[u8]) -> Result<EpochRecord> {
        let (record, _) = EpochRecord::parse(bytes)?;
        let head = self.state.head_seq().ok_or(Error::CrewEpoch)?;
        if record.log_seq > head
            || record.crew != self.state.crew
            || self.state.kind != LogKind::Crew
        {
            return Err(Error::CrewEpoch);
        }
        let snapshot = self
            .snapshot(record.log_seq)
            .map_err(|_| Error::CrewEpoch)?;
        EpochRecord::verify(bytes, &snapshot, head)
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>> {
        if self.state.kind != LogKind::Crew {
            return Err(self.state.kind.error());
        }
        let mut out = Vec::with_capacity(self.body_len() + 5);
        out.extend_from_slice(&CHECKPOINT_MAGIC);
        out.push(CHECKPOINT_VERSION);
        self.write_body(&mut out)?;
        Ok(out)
    }

    pub(crate) fn body_len(&self) -> usize {
        STATE_LEN - 5 + 4 + self.state.members.len() * MEMBER_LEN + self.changes.len() * CHANGE_LEN
    }

    pub(crate) fn write_body(&self, out: &mut Vec<u8>) -> Result<()> {
        let error = self.state.kind.error();
        if self.state.next_seq == 0 {
            return Err(error);
        }
        let members = u8::try_from(self.state.members.len()).map_err(|_| error)?;
        let changes = u32::try_from(self.changes.len()).map_err(|_| error)?;
        out.extend_from_slice(&self.state.crew);
        out.extend_from_slice(&self.state.next_seq.to_be_bytes());
        out.extend_from_slice(&self.state.head);
        out.extend_from_slice(&self.state.minute.to_be_bytes());
        out.extend_from_slice(&self.deleted_at.map_or(0, |seq| seq + 1).to_be_bytes());
        out.push(members);
        for (user, member) in &self.state.members {
            write_member(out, user, Some(member));
        }
        out.extend_from_slice(&changes.to_be_bytes());
        for change in &self.changes {
            out.extend_from_slice(&change.seq.to_be_bytes());
            write_member(out, &change.user, change.member.as_ref());
        }
        Ok(())
    }

    pub fn resume(bytes: &[u8]) -> Result<CrewHistory> {
        let mut reader = Reader::new(bytes, Error::CrewLog);
        reader.magic(CHECKPOINT_MAGIC, CHECKPOINT_VERSION)?;
        let history = CrewHistory::read_body(LogKind::Crew, &mut reader)?;
        reader.finish()?;
        Ok(history)
    }

    pub(crate) fn read_body(kind: LogKind, reader: &mut Reader<'_>) -> Result<CrewHistory> {
        let error = kind.error();
        let crew: Id = reader.array()?;
        let next_seq = reader.u64()?;
        let head: [u8; 32] = reader.array()?;
        let minute = reader.u32()?;
        let deleted_at = reader.u64()?.checked_sub(1);
        let count = usize::from(reader.u8()?);
        if is_zero(&crew) || next_seq == 0 || next_seq > LOG_MAX || is_zero(&head) {
            return Err(error);
        }
        if count > MEMBERS_MAX || deleted_at.is_some_and(|seq| seq + 1 != next_seq) {
            return Err(error);
        }
        let mut members = BTreeMap::new();
        for _ in 0..count {
            let (user, member) = read_member(reader, error)?;
            let member = member.ok_or(error)?;
            if members
                .last_key_value()
                .is_some_and(|(last, _)| *last >= user)
            {
                return Err(error);
            }
            members.insert(user, member);
        }
        let change_count = usize::try_from(reader.u32()?).map_err(|_| error)?;
        if change_count > CHANGES_MAX {
            return Err(error);
        }
        let mut changes = Vec::with_capacity(change_count);
        let mut replayed: BTreeMap<Id, Member> = BTreeMap::new();
        let mut joined: BTreeMap<Id, u64> = BTreeMap::new();
        let mut last = 0u64;
        for _ in 0..change_count {
            let seq = reader.u64()?;
            let (user, member) = read_member(reader, error)?;
            if seq >= next_seq || seq < last {
                return Err(error);
            }
            last = seq;
            if let Some(member) = member {
                if replayed.insert(user, member).is_none() {
                    joined.insert(user, seq);
                }
            } else {
                replayed.remove(&user);
                joined.remove(&user);
            }
            changes.push(Change { seq, user, member });
        }
        let owners = members
            .values()
            .filter(|member| member.role == Role::Owner)
            .count();
        let admins = members
            .values()
            .filter(|member| member.role == Role::Admin)
            .count();
        if replayed != members || owners != 1 || admins > kind.admins_max() {
            return Err(error);
        }
        Ok(CrewHistory {
            state: LogState {
                kind,
                crew,
                next_seq,
                head,
                minute,
                members,
                joined,
                deleted: deleted_at.is_some(),
            },
            changes,
            deleted_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::tests::{CREW, person};
    use crate::crew::{ENTRY_LEN, EpochRecord, entry_hash, key_id};
    use crate::identity::IdentitySecrets;

    fn entry(
        history: &CrewHistory,
        actor: (&Id, &IdentitySecrets),
        action: Action,
        subject: (&Id, Option<&IdentitySecrets>),
        role: Role,
    ) -> [u8; ENTRY_LEN] {
        let keys = subject.1.map(|secrets| {
            let keys = secrets.keys(*subject.0, 1);
            PinnedKeys {
                aik: keys.aik,
                aek: keys.aek,
                aik_version: 1,
            }
        });
        LogEntry {
            crew: CREW,
            seq: history.state.next_seq,
            prev: history.state.head,
            minute: 29_000_000,
            actor: *actor.0,
            action,
            subject: *subject.0,
            keys,
            role,
        }
        .sign(actor.1)
        .unwrap_or_else(|_| unreachable!())
    }

    fn epoch(signer: (&Id, &IdentitySecrets), number: u32, log_seq: u64) -> Vec<u8> {
        let seed = u8::try_from(number).unwrap_or(0).wrapping_add(1);
        let kid = key_id(&[seed; 32], &CREW, number).unwrap_or_else(|_| unreachable!());
        EpochRecord {
            crew: CREW,
            epoch: number,
            kid,
            log_seq,
            linked: number > 1,
            rotator: *signer.0,
        }
        .sign(signer.1)
        .unwrap_or_else(|_| unreachable!())
        .to_vec()
    }

    #[test]
    fn epochs_are_checked_against_the_log_at_their_sequence() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let mut history = CrewHistory::new(CREW).unwrap_or_else(|_| unreachable!());
        let create = entry(
            &history,
            (&owner, &owner_keys),
            Action::Create,
            (&owner, Some(&owner_keys)),
            Role::Owner,
        );
        let own_identity = owner_keys
            .identity(owner, 1)
            .unwrap_or_else(|_| unreachable!());
        history
            .push(&create, Some(&own_identity))
            .unwrap_or_else(|_| unreachable!());
        let add = entry(
            &history,
            (&owner, &owner_keys),
            Action::Add,
            (&ana, Some(&ana_keys)),
            Role::Member,
        );
        let wrong_identity = owner_keys
            .identity(ana, 1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            history.clone().push(&add, Some(&wrong_identity)).err(),
            Some(Error::CrewLog)
        );
        history.push(&add, None).unwrap_or_else(|_| unreachable!());
        let first = epoch((&owner, &owner_keys), 1, 0);
        assert!(history.verify_epoch(&first).is_ok());
        let by_ana_early = epoch((&ana, &ana_keys), 2, 0);
        assert_eq!(
            history.verify_epoch(&by_ana_early).err(),
            Some(Error::CrewEpoch)
        );
        let by_ana = epoch((&ana, &ana_keys), 2, 1);
        assert!(history.verify_epoch(&by_ana).is_ok());
        let leave = entry(
            &history,
            (&ana, &ana_keys),
            Action::Remove,
            (&ana, None),
            Role::None,
        );
        history
            .push(&leave, None)
            .unwrap_or_else(|_| unreachable!());
        assert!(history.verify_epoch(&by_ana).is_ok());
        let by_ana_late = epoch((&ana, &ana_keys), 3, 2);
        assert_eq!(
            history.verify_epoch(&by_ana_late).err(),
            Some(Error::CrewEpoch)
        );
        assert_eq!(
            history
                .verify_epoch(&epoch((&owner, &owner_keys), 2, 3))
                .err(),
            Some(Error::CrewEpoch)
        );
        assert_eq!(history.head_seq(), Ok(2));
        assert_eq!(history.state().head, entry_hash(&leave));
        assert_eq!(history.role(&ana), Role::None);
        assert_eq!(history.members(), vec![owner]);
    }

    #[test]
    fn checkpoints_round_trip_and_refuse_inconsistent_input() {
        let (owner, owner_keys) = person(1);
        let (ana, ana_keys) = person(2);
        let mut history = CrewHistory::new(CREW).unwrap_or_else(|_| unreachable!());
        assert_eq!(history.checkpoint().err(), Some(Error::CrewLog));
        for (action, subject, secrets, role) in [
            (Action::Create, owner, Some(&owner_keys), Role::Owner),
            (Action::Add, ana, Some(&ana_keys), Role::Member),
            (Action::Role, ana, None, Role::Admin),
        ] {
            let bytes = entry(
                &history,
                (&owner, &owner_keys),
                action,
                (&subject, secrets),
                role,
            );
            history
                .push(&bytes, None)
                .unwrap_or_else(|_| unreachable!());
        }
        let checkpoint = history.checkpoint().unwrap_or_else(|_| unreachable!());
        let resumed = CrewHistory::resume(&checkpoint).unwrap_or_else(|_| unreachable!());
        assert_eq!(resumed, history);
        assert_eq!(resumed.checkpoint(), Ok(checkpoint.clone()));
        assert_eq!(
            resumed.member_at(1, &ana).map(|member| member.role),
            Some(Role::Member)
        );
        assert_eq!(
            resumed.member_at(2, &ana).map(|member| member.role),
            Some(Role::Admin)
        );
        assert_eq!(resumed.member_at(0, &ana), None);
        for index in 0..checkpoint.len() {
            let mut bad = checkpoint.clone();
            bad[index] ^= 0x01;
            if let Ok(other) = CrewHistory::resume(&bad) {
                assert_ne!(other, history, "{index}");
            }
        }
        assert!(CrewHistory::resume(&checkpoint[..checkpoint.len() - 1]).is_err());
        let mut longer = checkpoint.clone();
        longer.push(0);
        assert!(CrewHistory::resume(&longer).is_err());
        let mut forged = checkpoint;
        forged[STATE_LEN + MEMBER_LEN + ID_LEN] = Role::Owner.byte();
        assert!(CrewHistory::resume(&forged).is_err());
    }
}
