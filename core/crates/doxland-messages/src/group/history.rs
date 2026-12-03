use crate::bytes::{Id, Reader, is_zero};
use crate::crew::LogEntry;
use crate::error::{Error, Result};
use crate::group::copy::VerifiedEpoch;
use crate::group::epoch::{EpochRecord, Previous};
use crate::group::{Family, GROUP_VERSION, members_digest};
use crate::history::CrewHistory;

pub const CHECKPOINT_MAGIC: [u8; 4] = *b"DXGC";
const EPOCH_TAIL_LEN: usize = 4 + 4 + 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Head {
    epoch: u32,
    minute: u32,
    digest: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupHistory {
    family: Family,
    group: Id,
    log: CrewHistory,
    head: Option<Head>,
    current: Option<VerifiedEpoch>,
    previous: Option<VerifiedEpoch>,
}

impl GroupHistory {
    pub fn new(family: Family, group: Id, log_id: Id) -> Result<GroupHistory> {
        if is_zero(&group) || (family == Family::Group && group != log_id) {
            return Err(Error::GroupLog);
        }
        Ok(GroupHistory {
            family,
            group,
            log: CrewHistory::with_kind(family.log_kind(), log_id)?,
            head: None,
            current: None,
            previous: None,
        })
    }

    pub fn family(&self) -> Family {
        self.family
    }

    pub fn group(&self) -> Id {
        self.group
    }

    pub fn log(&self) -> &CrewHistory {
        &self.log
    }

    pub fn epoch(&self) -> u32 {
        self.head.map_or(0, |head| head.epoch)
    }

    pub fn current(&self) -> Option<&VerifiedEpoch> {
        self.current.as_ref()
    }

    pub fn epochs(&self) -> Vec<VerifiedEpoch> {
        self.previous
            .iter()
            .chain(self.current.iter())
            .cloned()
            .collect()
    }

    pub fn push_entry(
        &mut self,
        bytes: &[u8],
        subject_identity: Option<&[u8]>,
    ) -> Result<LogEntry> {
        self.log.push(bytes, subject_identity)
    }

    pub fn push_epoch(&mut self, record: &[u8], members: &[Id]) -> Result<VerifiedEpoch> {
        let (parsed, _) = EpochRecord::parse(record)?;
        let head_seq = self.log.head_seq().map_err(|_| Error::GroupEpoch)?;
        let at = self
            .log
            .snapshot(parsed.log_seq)
            .map_err(|_| Error::GroupEpoch)?;
        let previous = self.head.map(|head| Previous {
            epoch: head.epoch,
            minute: head.minute,
        });
        let verified = EpochRecord::verify(record, &self.group, members, &at, head_seq, previous)?;
        if verified.family != self.family {
            return Err(Error::GroupEpoch);
        }
        let epoch = VerifiedEpoch {
            record: verified,
            members: members.to_vec(),
        };
        self.head = Some(Head {
            epoch: verified.epoch,
            minute: verified.minute,
            digest: verified.members_digest,
        });
        self.previous = self.current.replace(epoch.clone());
        Ok(epoch)
    }

    pub fn adopt_epoch(&mut self, record: &[u8], members: &[Id]) -> Result<VerifiedEpoch> {
        let (parsed, _) = EpochRecord::parse(record)?;
        let head = self.head.ok_or(Error::GroupEpoch)?;
        let digest = members_digest(&self.group, parsed.epoch, members)?;
        let is_current = parsed.epoch == head.epoch;
        let is_previous = parsed.epoch.checked_add(1) == Some(head.epoch);
        let matches = parsed.group == self.group
            && parsed.family == self.family
            && digest == parsed.members_digest
            && (!is_current || (digest == head.digest && parsed.minute == head.minute));
        if !(matches && (is_current || is_previous)) {
            return Err(Error::GroupEpoch);
        }
        let at = self
            .log
            .snapshot(parsed.log_seq)
            .map_err(|_| Error::GroupEpoch)?;
        let previous = parsed
            .epoch
            .checked_sub(1)
            .filter(|epoch| *epoch >= 1)
            .map(|epoch| Previous { epoch, minute: 0 });
        let head_seq = self.log.head_seq().map_err(|_| Error::GroupEpoch)?;
        let verified = EpochRecord::verify(record, &self.group, members, &at, head_seq, previous)?;
        let epoch = VerifiedEpoch {
            record: verified,
            members: members.to_vec(),
        };
        if is_current {
            self.current = Some(epoch.clone());
        } else {
            self.previous = Some(epoch.clone());
        }
        Ok(epoch)
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(4 + 1 + 1 + 16 + self.log.body_len() + EPOCH_TAIL_LEN);
        out.extend_from_slice(&CHECKPOINT_MAGIC);
        out.push(GROUP_VERSION);
        out.push(self.family.byte());
        out.extend_from_slice(&self.group);
        self.log.write_body(&mut out)?;
        let head = self.head.unwrap_or(Head {
            epoch: 0,
            minute: 0,
            digest: [0; 32],
        });
        out.extend_from_slice(&head.epoch.to_be_bytes());
        out.extend_from_slice(&head.minute.to_be_bytes());
        out.extend_from_slice(&head.digest);
        Ok(out)
    }

    pub fn resume(bytes: &[u8]) -> Result<GroupHistory> {
        let mut reader = Reader::new(bytes, Error::GroupLog);
        reader.magic(CHECKPOINT_MAGIC, GROUP_VERSION)?;
        let family = Family::from_byte(reader.u8()?).ok_or(Error::GroupLog)?;
        let group: Id = reader.array()?;
        let log = CrewHistory::read_body(family.log_kind(), &mut reader)?;
        let epoch = reader.u32()?;
        let minute = reader.u32()?;
        let digest: [u8; 32] = reader.array()?;
        reader.finish()?;
        let head = match (epoch, is_zero(&digest), minute) {
            (0, true, 0) => None,
            (1.., false, _) => Some(Head {
                epoch,
                minute,
                digest,
            }),
            _ => return Err(Error::GroupLog),
        };
        let log_id = log.state().crew;
        if is_zero(&group) || (family == Family::Group && group != log_id) {
            return Err(Error::GroupLog);
        }
        Ok(GroupHistory {
            family,
            group,
            log,
            head,
            current: None,
            previous: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::{Action, LogKind, Role};
    use crate::group::key_id;
    use crate::group::tests::{GROUP, founded};

    fn epoch_bytes(
        people: &[(Id, crate::identity::IdentitySecrets)],
        signer: usize,
        epoch: u32,
        log_seq: u64,
        members: &[Id],
        minute: u32,
    ) -> Vec<u8> {
        EpochRecord {
            group: GROUP,
            family: Family::Group,
            epoch,
            kid: key_id(&[0x51; 32], &GROUP, epoch).unwrap_or_default(),
            log_seq,
            members_digest: members_digest(&GROUP, epoch, members).unwrap_or_default(),
            rotator: people[signer].0,
            minute,
        }
        .sign(&people[signer].1)
        .map(|bytes| bytes.to_vec())
        .unwrap_or_default()
    }

    #[test]
    fn group_histories_follow_epochs_and_resume_from_checkpoints() {
        let (script, people) = founded();
        let mut history =
            GroupHistory::new(Family::Group, GROUP, GROUP).unwrap_or_else(|_| unreachable!());
        for entry in &script.entries {
            history
                .push_entry(entry, None)
                .unwrap_or_else(|_| unreachable!());
        }
        let head = history.log().head_seq().unwrap_or(0);
        let mut members: Vec<Id> = people.iter().map(|(id, _)| *id).collect();
        members.sort_unstable();
        let first = epoch_bytes(&people, 0, 1, head, &members, 100);
        history
            .push_epoch(&first, &members)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(history.epoch(), 1);
        let owner = (&people[0].0, &people[0].1);
        let leaving = people[3].0;
        let entry = crate::crew::LogEntry {
            crew: GROUP,
            seq: head + 1,
            prev: history.log().state().head,
            minute: 29_000_100,
            actor: *owner.0,
            action: Action::Remove,
            subject: leaving,
            keys: None,
            role: Role::None,
        };
        let removal = entry
            .sign_as(LogKind::Group, owner.1)
            .unwrap_or_else(|_| unreachable!());
        history
            .push_entry(&removal, None)
            .unwrap_or_else(|_| unreachable!());
        let remaining: Vec<Id> = members
            .iter()
            .copied()
            .filter(|id| *id != leaving)
            .collect();
        let stale = epoch_bytes(&people, 1, 2, head, &members, 101);
        history
            .clone()
            .push_epoch(&stale, &members)
            .unwrap_or_else(|_| unreachable!());
        let with_removed = epoch_bytes(&people, 1, 2, head + 1, &members, 101);
        assert_eq!(
            history.clone().push_epoch(&with_removed, &members).err(),
            Some(Error::GroupEpoch)
        );
        let second = epoch_bytes(&people, 1, 2, head + 1, &remaining, 101);
        let verified = history
            .push_epoch(&second, &remaining)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(verified.members, remaining);
        assert_eq!(history.epochs().len(), 2);
        let replayed = epoch_bytes(&people, 1, 2, head + 1, &remaining, 102);
        assert_eq!(
            history.clone().push_epoch(&replayed, &remaining).err(),
            Some(Error::GroupEpoch)
        );
        let checkpoint = history.checkpoint().unwrap_or_else(|_| unreachable!());
        let mut resumed = GroupHistory::resume(&checkpoint).unwrap_or_else(|_| unreachable!());
        assert_eq!(resumed.epoch(), 2);
        assert_eq!(resumed.log(), history.log());
        assert!(resumed.current().is_none());
        assert_eq!(
            resumed
                .adopt_epoch(&second, &remaining)
                .map(|epoch| epoch.members),
            Ok(remaining.clone())
        );
        assert!(resumed.adopt_epoch(&first, &members).is_ok());
        assert_eq!(
            resumed.adopt_epoch(&second, &members).err(),
            Some(Error::GroupEpoch)
        );
        let third = epoch_bytes(&people, 2, 3, head + 1, &remaining, 103);
        assert_eq!(
            resumed
                .push_epoch(&third, &remaining)
                .map(|epoch| epoch.record.epoch),
            Ok(3)
        );
        for index in 0..checkpoint.len() {
            let mut bad = checkpoint.clone();
            bad[index] ^= 0x01;
            if let Ok(other) = GroupHistory::resume(&bad) {
                assert_ne!(other.checkpoint().ok(), Some(checkpoint.clone()), "{index}");
            }
        }
        assert!(GroupHistory::resume(&checkpoint[..checkpoint.len() - 1]).is_err());
    }

    #[test]
    fn crew_chat_histories_use_the_crew_log() {
        let crew = [0xC5; 16];
        assert!(GroupHistory::new(Family::Crew, GROUP, crew).is_ok());
        assert_eq!(
            GroupHistory::new(Family::Group, GROUP, crew).err(),
            Some(Error::GroupLog)
        );
        assert_eq!(
            GroupHistory::new(Family::Group, [0; 16], [0; 16]).err(),
            Some(Error::GroupLog)
        );
        let history =
            GroupHistory::new(Family::Crew, GROUP, crew).unwrap_or_else(|_| unreachable!());
        assert_eq!(history.log().kind(), LogKind::Crew);
        assert!(history.checkpoint().is_err());
    }
}
