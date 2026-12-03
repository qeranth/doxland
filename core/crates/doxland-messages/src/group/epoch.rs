use crate::bytes::{Id, Reader, SIGNATURE_LEN, is_zero, t_g};
use crate::crew::{LOG_MAX, LogState, Role};
use crate::error::{Error, Result};
use crate::group::{Family, GROUP_VERSION, KID_LEN, members_digest};
use crate::identity::{IdentitySecrets, verify};

pub const EPOCH_MAGIC: [u8; 4] = *b"DXGE";
pub const EPOCH_SIGNED_LEN: usize = 102;
pub const EPOCH_LEN: usize = EPOCH_SIGNED_LEN + SIGNATURE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EpochRecord {
    pub group: Id,
    pub family: Family,
    pub epoch: u32,
    pub kid: [u8; KID_LEN],
    pub log_seq: u64,
    pub members_digest: [u8; 32],
    pub rotator: Id,
    pub minute: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Previous {
    pub epoch: u32,
    pub minute: u32,
}

impl EpochRecord {
    fn body(&self) -> [u8; EPOCH_SIGNED_LEN] {
        let mut out = [0u8; EPOCH_SIGNED_LEN];
        out[..4].copy_from_slice(&EPOCH_MAGIC);
        out[4] = GROUP_VERSION;
        out[5..21].copy_from_slice(&self.group);
        out[21] = self.family.byte();
        out[22..26].copy_from_slice(&self.epoch.to_be_bytes());
        out[26..42].copy_from_slice(&self.kid);
        out[42..50].copy_from_slice(&self.log_seq.to_be_bytes());
        out[50..82].copy_from_slice(&self.members_digest);
        out[82..98].copy_from_slice(&self.rotator);
        out[98..102].copy_from_slice(&self.minute.to_be_bytes());
        out
    }

    fn check_shape(&self) -> Result<()> {
        let kid_ok = match self.family {
            Family::Group => !is_zero(&self.kid),
            Family::Crew => is_zero(&self.kid),
        };
        if kid_ok
            && self.epoch >= 1
            && self.log_seq < LOG_MAX
            && !is_zero(&self.group)
            && !is_zero(&self.members_digest)
            && !is_zero(&self.rotator)
        {
            Ok(())
        } else {
            Err(Error::GroupEpoch)
        }
    }

    pub fn sign(&self, secrets: &IdentitySecrets) -> Result<[u8; EPOCH_LEN]> {
        self.check_shape()?;
        let body = self.body();
        let mut out = [0u8; EPOCH_LEN];
        out[..EPOCH_SIGNED_LEN].copy_from_slice(&body);
        out[EPOCH_SIGNED_LEN..].copy_from_slice(&secrets.sign(&t_g("epoch"), &body));
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<(EpochRecord, [u8; SIGNATURE_LEN])> {
        if bytes.len() != EPOCH_LEN {
            return Err(Error::GroupEpoch);
        }
        let mut reader = Reader::new(bytes, Error::GroupEpoch);
        reader.magic(EPOCH_MAGIC, GROUP_VERSION)?;
        let group = reader.array()?;
        let family = Family::from_byte(reader.u8()?).ok_or(Error::GroupEpoch)?;
        let record = EpochRecord {
            group,
            family,
            epoch: reader.u32()?,
            kid: reader.array()?,
            log_seq: reader.u64()?,
            members_digest: reader.array()?,
            rotator: reader.array()?,
            minute: reader.u32()?,
        };
        let signature = reader.array()?;
        reader.finish()?;
        record.check_shape()?;
        Ok((record, signature))
    }

    pub fn verify(
        bytes: &[u8],
        group: &Id,
        members: &[Id],
        at: &LogState,
        head_seq: u64,
        previous: Option<Previous>,
    ) -> Result<EpochRecord> {
        let (record, signature) = EpochRecord::parse(bytes)?;
        let rotator = at.members.get(&record.rotator).ok_or(Error::GroupEpoch)?;
        let bound = record.group == *group
            && at.kind == record.family.log_kind()
            && (record.family == Family::Crew || at.crew == *group);
        let positioned =
            at.head_seq() == Some(record.log_seq) && record.log_seq <= head_seq && !at.deleted;
        let continuous = match previous {
            None => record.epoch == 1,
            Some(last) => {
                last.epoch.checked_add(1) == Some(record.epoch) && record.minute >= last.minute
            }
        };
        let founder_ok =
            record.epoch != 1 || record.family == Family::Crew || rotator.role == Role::Owner;
        let listed = members.binary_search(&record.rotator).is_ok()
            && members.iter().all(|id| at.members.contains_key(id));
        let digest_ok = members_digest(&record.group, record.epoch, members)
            .is_ok_and(|digest| digest == record.members_digest);
        if !(bound && positioned && continuous && founder_ok && listed && digest_ok) {
            return Err(Error::GroupEpoch);
        }
        verify(
            &rotator.keys.aik,
            &t_g("epoch"),
            &bytes[..EPOCH_SIGNED_LEN],
            &signature,
            Error::GroupEpoch,
        )?;
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Action;
    use crate::group::key_id;
    use crate::group::tests::{GROUP, founded};

    fn record(rotator: Id, epoch: u32, log_seq: u64, members: &[Id], minute: u32) -> EpochRecord {
        EpochRecord {
            group: GROUP,
            family: Family::Group,
            epoch,
            kid: key_id(
                &[u8::try_from(epoch).unwrap_or(0).wrapping_add(1); 32],
                &GROUP,
                epoch,
            )
            .unwrap_or_default(),
            log_seq,
            members_digest: members_digest(&GROUP, epoch, members).unwrap_or_default(),
            rotator,
            minute,
        }
    }

    #[test]
    fn epochs_bind_their_group_rotator_members_and_order() {
        let (script, people) = founded();
        let head = script.log.head_seq().unwrap_or(0);
        let at = script.log.snapshot(head).unwrap_or_else(|_| unreachable!());
        let mut members: Vec<Id> = people.iter().map(|(id, _)| *id).collect();
        members.sort_unstable();
        let first = record(people[0].0, 1, head, &members, 30_000_000);
        let signed = first.sign(&people[0].1).unwrap_or_else(|_| unreachable!());
        assert_eq!(signed.len(), EPOCH_LEN);
        assert_eq!(
            EpochRecord::verify(&signed, &GROUP, &members, &at, head, None),
            Ok(first)
        );
        let by_member = record(people[1].0, 1, head, &members, 30_000_000)
            .sign(&people[1].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            EpochRecord::verify(&by_member, &GROUP, &members, &at, head, None),
            Err(Error::GroupEpoch)
        );
        let previous = Some(Previous {
            epoch: 1,
            minute: 30_000_000,
        });
        let second = record(people[1].0, 2, head, &members, 30_000_001);
        let rotated = second.sign(&people[1].1).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            EpochRecord::verify(&rotated, &GROUP, &members, &at, head, previous),
            Ok(second)
        );
        for (name, outcome) in [
            (
                "no previous",
                EpochRecord::verify(&rotated, &GROUP, &members, &at, head, None),
            ),
            (
                "gap",
                EpochRecord::verify(
                    &rotated,
                    &GROUP,
                    &members,
                    &at,
                    head,
                    Some(Previous {
                        epoch: 0,
                        minute: 0,
                    }),
                ),
            ),
            (
                "minute back",
                EpochRecord::verify(
                    &rotated,
                    &GROUP,
                    &members,
                    &at,
                    head,
                    Some(Previous {
                        epoch: 1,
                        minute: 30_000_002,
                    }),
                ),
            ),
            (
                "other list",
                EpochRecord::verify(&rotated, &GROUP, &members[..3], &at, head, previous),
            ),
            (
                "other group",
                EpochRecord::verify(&rotated, &[9; 16], &members, &at, head, previous),
            ),
            (
                "head below",
                EpochRecord::verify(&rotated, &GROUP, &members, &at, head - 1, previous),
            ),
        ] {
            assert_eq!(outcome, Err(Error::GroupEpoch), "{name}");
        }
        let forged = second.sign(&people[2].1).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            EpochRecord::verify(&forged, &GROUP, &members, &at, head, previous),
            Err(Error::GroupEpoch)
        );
        for index in 0..EPOCH_LEN {
            let mut bad = rotated;
            bad[index] ^= 0x04;
            assert!(
                EpochRecord::verify(&bad, &GROUP, &members, &at, head, previous).is_err(),
                "{index}"
            );
        }
        assert!(EpochRecord::parse(&rotated[..EPOCH_LEN - 1]).is_err());
    }

    #[test]
    fn outsiders_and_earlier_positions_are_refused() {
        let (mut script, people) = founded();
        let early = script.log.snapshot(1).unwrap_or_else(|_| unreachable!());
        let head = script.log.head_seq().unwrap_or(0);
        let mut members: Vec<Id> = people.iter().map(|(id, _)| *id).collect();
        members.sort_unstable();
        let by_late_member = record(people[3].0, 1, 1, &members, 1)
            .sign(&people[3].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            EpochRecord::verify(&by_late_member, &GROUP, &members, &early, head, None),
            Err(Error::GroupEpoch)
        );
        let owner = (&people[0].0, &people[0].1);
        script
            .push(owner, Action::Remove, (&people[3].0, None), Role::None)
            .unwrap_or_else(|_| unreachable!());
        let now = script.log.head_seq().unwrap_or(0);
        let at = script.log.snapshot(now).unwrap_or_else(|_| unreachable!());
        let with_removed = record(people[0].0, 1, now, &members, 1)
            .sign(&people[0].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(
            EpochRecord::verify(&with_removed, &GROUP, &members, &at, now, None),
            Err(Error::GroupEpoch)
        );
    }

    #[test]
    fn crew_chat_epochs_carry_a_zero_key_id() {
        let crew = EpochRecord {
            family: Family::Crew,
            kid: [0; KID_LEN],
            ..record([1; 16], 1, 0, &[[1; 16]], 5)
        };
        let secrets = IdentitySecrets::new([1; 32], [2; 32]).unwrap_or_else(|_| unreachable!());
        assert!(crew.sign(&secrets).is_ok());
        let wrong = EpochRecord {
            kid: [1; KID_LEN],
            ..crew
        };
        assert_eq!(wrong.sign(&secrets).err(), Some(Error::GroupEpoch));
        let group_zero = EpochRecord {
            family: Family::Group,
            ..crew
        };
        assert_eq!(group_zero.sign(&secrets).err(), Some(Error::GroupEpoch));
    }
}
