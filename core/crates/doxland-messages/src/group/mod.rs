pub mod copy;
pub mod epoch;
pub mod history;
pub mod message;
pub mod report;
#[cfg(feature = "client")]
pub mod session;
pub mod state;

use core::ops::Deref;

use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, hkdf, is_zero, sha256, t_g};
use crate::crew::{LogEntry, LogKind, LogState, MEMBERS_MAX};
use crate::error::{Error, Result};

pub use crate::crew::{GROUP_ADMINS_MAX, GROUP_LOG_MAGIC};

pub const GROUP_VERSION: u8 = 0x01;
pub const KID_LEN: usize = 16;
pub const MEMBER_LIST_MAX: usize = 2 + MEMBERS_MAX * ID_LEN;
pub const SESSION_MESSAGES_MAX: u32 = 100;
pub const SESSION_MINUTES_MAX: u32 = 7 * 24 * 60;
pub const EPOCH_MINUTES_MAX: u32 = 30 * 24 * 60;
pub const KEY_WAIT_MINUTES: u32 = 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Group,
    Crew,
}

impl Family {
    pub const fn byte(self) -> u8 {
        match self {
            Family::Group => 0x01,
            Family::Crew => 0x02,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Family> {
        match byte {
            0x01 => Some(Family::Group),
            0x02 => Some(Family::Crew),
            _ => None,
        }
    }

    pub const fn log_kind(self) -> LogKind {
        match self {
            Family::Group => LogKind::Group,
            Family::Crew => LogKind::Crew,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLog(LogState);

impl GroupLog {
    pub fn new(group: Id) -> GroupLog {
        GroupLog(LogState::with_kind(LogKind::Group, group))
    }

    pub fn replay<'a>(group: Id, entries: impl IntoIterator<Item = &'a [u8]>) -> Result<GroupLog> {
        LogState::replay_as(LogKind::Group, group, entries).map(GroupLog)
    }

    pub fn apply(&mut self, bytes: &[u8]) -> Result<LogEntry> {
        self.0.apply(bytes)
    }

    pub fn state(&self) -> &LogState {
        &self.0
    }

    pub fn members(&self) -> Vec<Id> {
        self.0.members.keys().copied().collect()
    }
}

impl Deref for GroupLog {
    type Target = LogState;

    fn deref(&self) -> &LogState {
        &self.0
    }
}

pub fn group_entry_hash(entry: &[u8]) -> [u8; 32] {
    LogKind::Group.hash(entry)
}

pub fn key_id(gsk: &[u8; KEY_LEN], group: &Id, epoch: u32) -> Result<[u8; KID_LEN]> {
    if epoch == 0 || is_zero(gsk) || is_zero(group) {
        return Err(Error::GroupEpoch);
    }
    Ok(*hkdf::<KID_LEN>(
        gsk,
        group,
        &[&t_g("kid"), &epoch.to_be_bytes()],
    )?)
}

pub fn state_key(gsk: &[u8; KEY_LEN], group: &Id, epoch: u32) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    if epoch == 0 || is_zero(gsk) || is_zero(group) {
        return Err(Error::GroupState);
    }
    hkdf::<KEY_LEN>(gsk, group, &[&t_g("state"), &epoch.to_be_bytes()])
}

fn members_ok(members: &[Id]) -> bool {
    (1..=MEMBERS_MAX).contains(&members.len())
        && members.windows(2).all(|pair| pair[0] < pair[1])
        && members.iter().all(|id| !is_zero(id))
}

pub fn encode_members(members: &[Id]) -> Result<Vec<u8>> {
    if !members_ok(members) {
        return Err(Error::GroupEpoch);
    }
    let count = u16::try_from(members.len()).map_err(|_| Error::GroupEpoch)?;
    let mut out = Vec::with_capacity(2 + members.len() * ID_LEN);
    out.extend_from_slice(&count.to_be_bytes());
    for id in members {
        out.extend_from_slice(id);
    }
    Ok(out)
}

pub fn parse_members(bytes: &[u8]) -> Result<Vec<Id>> {
    if !(2 + ID_LEN..=MEMBER_LIST_MAX).contains(&bytes.len()) {
        return Err(Error::GroupEpoch);
    }
    let mut reader = Reader::new(bytes, Error::GroupEpoch);
    let count = usize::from(reader.u16()?);
    if bytes.len() != 2 + count * ID_LEN {
        return Err(Error::GroupEpoch);
    }
    let mut members = Vec::with_capacity(count);
    for _ in 0..count {
        members.push(reader.array::<ID_LEN>()?);
    }
    reader.finish()?;
    if members_ok(&members) {
        Ok(members)
    } else {
        Err(Error::GroupEpoch)
    }
}

pub fn members_digest(group: &Id, epoch: u32, members: &[Id]) -> Result<[u8; 32]> {
    if epoch == 0 || is_zero(group) {
        return Err(Error::GroupEpoch);
    }
    let list = encode_members(members)?;
    Ok(sha256(&[
        &t_g("members"),
        group,
        &epoch.to_be_bytes(),
        &list,
    ]))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crew::tests::person;
    use crate::crew::{Action, PinnedKeys, Role};
    use crate::identity::IdentitySecrets;

    pub(crate) const GROUP: Id = [0x6A; 16];

    pub(crate) struct Script {
        pub log: crate::history::CrewHistory,
        pub entries: Vec<[u8; crate::crew::ENTRY_LEN]>,
        pub minute: u32,
    }

    impl Script {
        pub(crate) fn new(kind: LogKind, id: Id) -> Script {
            Script {
                log: crate::history::CrewHistory::with_kind(kind, id)
                    .unwrap_or_else(|_| unreachable!()),
                entries: Vec::new(),
                minute: 29_000_000,
            }
        }

        pub(crate) fn push(
            &mut self,
            actor: (&Id, &IdentitySecrets),
            action: Action,
            subject: (&Id, Option<&IdentitySecrets>),
            role: Role,
        ) -> Result<LogEntry> {
            self.minute += 1;
            let state = self.log.state();
            let entry = LogEntry {
                crew: state.crew,
                seq: state.next_seq,
                prev: state.head,
                minute: self.minute,
                actor: *actor.0,
                action,
                subject: *subject.0,
                keys: subject.1.map(|secrets| PinnedKeys {
                    aik: secrets.aik(),
                    aek: secrets.aek(),
                    aik_version: 1,
                }),
                role,
            }
            .sign_as(state.kind, actor.1)?;
            let applied = self.log.push(&entry, None)?;
            self.entries.push(entry);
            Ok(applied)
        }
    }

    pub(crate) fn founded() -> (Script, Vec<(Id, IdentitySecrets)>) {
        let people: Vec<(Id, IdentitySecrets)> = (1..=4).map(person).collect();
        let mut script = Script::new(LogKind::Group, GROUP);
        let (owner, owner_keys) = (&people[0].0, &people[0].1);
        script
            .push(
                (owner, owner_keys),
                Action::Create,
                (owner, Some(owner_keys)),
                Role::Owner,
            )
            .unwrap_or_else(|_| unreachable!());
        for (id, keys) in &people[1..] {
            script
                .push(
                    (owner, owner_keys),
                    Action::Add,
                    (id, Some(keys)),
                    Role::Member,
                )
                .unwrap_or_else(|_| unreachable!());
        }
        (script, people)
    }

    #[test]
    fn member_lists_are_ascending_bounded_and_digested() {
        let members = [[1u8; 16], [2; 16], [3; 16]];
        let encoded = encode_members(&members).unwrap_or_default();
        assert_eq!(encoded.len(), 2 + 3 * 16);
        assert_eq!(parse_members(&encoded), Ok(members.to_vec()));
        assert_eq!(encode_members(&[]), Err(Error::GroupEpoch));
        assert_eq!(
            encode_members(&[[2u8; 16], [1; 16]]),
            Err(Error::GroupEpoch)
        );
        assert_eq!(
            encode_members(&[[2u8; 16], [2; 16]]),
            Err(Error::GroupEpoch)
        );
        assert_eq!(encode_members(&[[0u8; 16]]), Err(Error::GroupEpoch));
        let hundred: Vec<Id> = (0..100u8).map(|index| [index + 1; 16]).collect();
        let full = encode_members(&hundred).unwrap_or_default();
        assert_eq!(full.len(), MEMBER_LIST_MAX);
        assert_eq!(parse_members(&full).map(|list| list.len()), Ok(100));
        let over: Vec<Id> = (0..101u16)
            .map(|index| {
                let mut id = [1u8; 16];
                id[..2].copy_from_slice(&(index + 1).to_be_bytes());
                id
            })
            .collect();
        assert_eq!(encode_members(&over), Err(Error::GroupEpoch));
        assert_eq!(
            parse_members(&encoded[..encoded.len() - 1]),
            Err(Error::GroupEpoch)
        );
        let mut longer = encoded.clone();
        longer.extend_from_slice(&[4; 16]);
        assert_eq!(parse_members(&longer), Err(Error::GroupEpoch));
        let mut miscounted = encoded.clone();
        miscounted[1] = 2;
        assert_eq!(parse_members(&miscounted), Err(Error::GroupEpoch));
        let digest = members_digest(&GROUP, 3, &members).unwrap_or_default();
        assert_ne!(members_digest(&GROUP, 4, &members).ok(), Some(digest));
        assert_ne!(members_digest(&[1; 16], 3, &members).ok(), Some(digest));
        assert_ne!(members_digest(&GROUP, 3, &members[..2]).ok(), Some(digest));
        assert_eq!(members_digest(&GROUP, 0, &members), Err(Error::GroupEpoch));
    }

    #[test]
    fn key_ids_and_state_keys_are_separated_by_group_and_epoch() {
        let gsk = [0x31u8; 32];
        let kid = key_id(&gsk, &GROUP, 1).unwrap_or_default();
        assert_ne!(key_id(&gsk, &GROUP, 2).ok(), Some(kid));
        assert_ne!(key_id(&gsk, &[1; 16], 1).ok(), Some(kid));
        assert_eq!(key_id(&[0; 32], &GROUP, 1), Err(Error::GroupEpoch));
        assert_eq!(key_id(&gsk, &GROUP, 0), Err(Error::GroupEpoch));
        let state = state_key(&gsk, &GROUP, 1).unwrap_or_else(|_| unreachable!());
        assert_ne!(state[..16], kid);
        let crew_kid = crate::crew::key_id(&gsk, &GROUP, 1).unwrap_or_default();
        assert_ne!(crew_kid, kid);
    }

    #[test]
    fn group_logs_follow_the_group_rules() {
        let (mut script, people) = founded();
        let owner = (&people[0].0, &people[0].1);
        for (index, (id, _)) in people[1..].iter().enumerate() {
            script
                .push(owner, Action::Role, (id, None), Role::Admin)
                .unwrap_or_else(|_| unreachable!());
            assert_eq!(script.log.state().admins(), index + 1);
        }
        let more: Vec<(Id, IdentitySecrets)> = (10..=17).map(person).collect();
        for (id, keys) in &more {
            script
                .push(owner, Action::Add, (id, Some(keys)), Role::Member)
                .unwrap_or_else(|_| unreachable!());
        }
        for (index, (id, _)) in more.iter().enumerate() {
            let outcome = script.push(owner, Action::Role, (id, None), Role::Admin);
            assert_eq!(outcome.is_ok(), index + 3 < GROUP_ADMINS_MAX, "{index}");
            if outcome.is_err() {
                assert_eq!(outcome.err(), Some(Error::GroupLog));
            }
        }
        let replayed = GroupLog::replay(GROUP, script.entries.iter().map(<[u8; 231]>::as_slice))
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(replayed.state(), script.log.state());
        assert_eq!(replayed.members().len(), 12);
        assert_eq!(group_entry_hash(&script.entries[0]), {
            let mut fresh = GroupLog::new(GROUP);
            fresh
                .apply(&script.entries[0])
                .unwrap_or_else(|_| unreachable!());
            fresh.head
        });
        let mut crew_view = LogState::new(GROUP);
        assert_eq!(
            crew_view.apply(&script.entries[0]).err(),
            Some(Error::CrewLog)
        );
        let mut swapped = script.entries[0];
        swapped[..4].copy_from_slice(b"DXCL");
        let mut fresh = GroupLog::new(GROUP);
        assert_eq!(fresh.apply(&swapped).err(), Some(Error::GroupLog));
    }

    #[test]
    fn succession_names_the_earliest_admin_then_the_earliest_member() {
        let (mut script, people) = founded();
        let owner = (&people[0].0, &people[0].1);
        let first = (&people[1].0, &people[1].1);
        let second = (&people[2].0, &people[2].1);
        let third = (&people[3].0, &people[3].1);
        assert_eq!(script.log.state().successor(), Some(*first.0));
        script
            .push(owner, Action::Role, (third.0, None), Role::Admin)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(script.log.state().successor(), Some(*third.0));
        script
            .push(owner, Action::Role, (second.0, None), Role::Admin)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(script.log.state().successor(), Some(*second.0));
        let wrong = script.push(third, Action::Succeed, (owner.0, None), Role::Owner);
        assert_eq!(wrong.err(), Some(Error::GroupLog));
        let by_member = script.push(first, Action::Succeed, (owner.0, None), Role::Owner);
        assert_eq!(by_member.err(), Some(Error::GroupLog));
        let not_owner = script.push(second, Action::Succeed, (third.0, None), Role::Owner);
        assert_eq!(not_owner.err(), Some(Error::GroupLog));
        script
            .push(second, Action::Succeed, (owner.0, None), Role::Owner)
            .unwrap_or_else(|_| unreachable!());
        let state = script.log.state();
        assert_eq!(state.owner(), Some(*second.0));
        assert!(!state.members.contains_key(owner.0));
        assert_eq!(state.admins(), 1);
        assert_eq!(state.successor(), Some(*third.0));
        let checkpoint_ok = script.log.snapshot(state.head_seq().unwrap_or(0));
        assert_eq!(
            checkpoint_ok.map(|snapshot| snapshot.members),
            Ok(state.members.clone())
        );
    }

    #[test]
    fn a_lone_owner_has_no_successor() {
        let (owner, owner_keys) = person(1);
        let mut script = Script::new(LogKind::Group, GROUP);
        script
            .push(
                (&owner, &owner_keys),
                Action::Create,
                (&owner, Some(&owner_keys)),
                Role::Owner,
            )
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(script.log.state().successor(), None);
    }
}
