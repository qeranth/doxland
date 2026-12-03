use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use doxland_messages::crew::{Action, LogEntry, LogState, PinnedKeys, Role as LogRole};
use doxland_messages::envelope::{checked_header, parse_olm_within};
use doxland_messages::group::copy::{COPY_OLM_MAX, copy_header, parse_copy};
use doxland_messages::group::epoch::{EPOCH_LEN, EpochRecord, Previous};
use doxland_messages::group::message::{MessageHeader, message_header};
use doxland_messages::group::state::{StateHeader, state_header};
use doxland_messages::group::{Family as WireFamily, GroupLog, parse_members};
use doxland_store::UserId;
use doxland_store::dm::Position;
use doxland_store::groups::{Change, Family, GroupRow, KeyCopy, MemberState, Membership, Role};
use uuid::Uuid;

use crate::crews::verify::keys_of;
use crate::dm::wire::{crypto_error, id_bytes};
use crate::error::ApiError;
use crate::service::traced;
use crate::state::AppState;

const LOG_PAGE: i64 = 500;
const LOG_CACHE_ENTRIES: u64 = 2_048;
const LOG_CACHE_TTL: Duration = Duration::from_mins(10);

static LOGS: LazyLock<moka::future::Cache<(Uuid, i64), Arc<LogState>>> = LazyLock::new(|| {
    moka::future::Cache::builder()
        .max_capacity(LOG_CACHE_ENTRIES)
        .time_to_live(LOG_CACHE_TTL)
        .build()
});

fn corrupt() -> ApiError {
    tracing::error!(
        code = "group_log_corrupt",
        "a stored group log does not replay"
    );
    ApiError::internal()
}

async fn replay(st: &AppState, group: Uuid, upto: Option<i64>) -> Result<LogState, ApiError> {
    let mut state = GroupLog::new(*group.as_bytes());
    let mut after: Option<i64> = None;
    loop {
        let page = traced(st).groups().log(group, after, LOG_PAGE).await?;
        let Some((last, _)) = page.last() else {
            break;
        };
        let last = *last;
        for (seq, entry) in &page {
            if upto.is_some_and(|limit| *seq > limit) {
                return Ok(state.state().clone());
            }
            state.apply(entry).map_err(|_| corrupt())?;
        }
        if i64::try_from(page.len()).unwrap_or(0) < LOG_PAGE {
            break;
        }
        after = Some(last);
    }
    Ok(state.state().clone())
}

pub async fn log_state(
    st: &AppState,
    row: &GroupRow,
    upto: Option<i64>,
) -> Result<Arc<LogState>, ApiError> {
    match (row.family, row.crew_id) {
        (Family::Crew, Some(crew)) => {
            Ok(Arc::new(crate::crews::verify::state(st, crew, upto).await?))
        }
        (Family::Group, None) => {
            let head = upto.unwrap_or(row.log_head).min(row.log_head);
            if let Some(found) = LOGS.get(&(row.group_id, head)).await {
                return Ok(found);
            }
            let state = Arc::new(replay(st, row.group_id, Some(head)).await?);
            if state.head_seq() != u64::try_from(head).ok() {
                return Err(corrupt());
            }
            LOGS.insert((row.group_id, head), Arc::clone(&state)).await;
            Ok(state)
        }
        _ => Err(ApiError::internal()),
    }
}

pub fn wire_family(family: Family) -> WireFamily {
    match family {
        Family::Group => WireFamily::Group,
        Family::Crew => WireFamily::Crew,
    }
}

pub fn same_keys(
    pinned: &PinnedKeys,
    current: Option<&doxland_messages::identity::IdentityKeys>,
) -> bool {
    current.is_some_and(|keys| {
        crate::crypto::ct_eq(&keys.aik, &pinned.aik)
            && crate::crypto::ct_eq(&keys.aek, &pinned.aek)
            && keys.aik_version == pinned.aik_version
    })
}

pub struct Recipients {
    pub members: Vec<UserId>,
    pub excluded: Vec<UserId>,
}

pub async fn recipients(
    st: &AppState,
    state: &LogState,
    people: &[Membership],
) -> Result<Recipients, ApiError> {
    let mut members = Vec::new();
    let mut excluded = Vec::new();
    for person in people.iter().filter(|m| m.state == MemberState::Member) {
        let pinned = state.members.get(&id_bytes(person.user));
        let current = keys_of(st, person.user).await?;
        match pinned {
            Some(member) if same_keys(&member.keys, current.as_ref()) => members.push(person.user),
            _ => excluded.push(person.user),
        }
    }
    members.sort_by_key(|user| user.0);
    excluded.sort_by_key(|user| user.0);
    Ok(Recipients { members, excluded })
}

pub fn change_of(entry: &LogEntry, caller: UserId, never_again: bool) -> Result<Change, ApiError> {
    if entry.actor != id_bytes(caller) {
        return Err(crypto_error(doxland_messages::Error::GroupLog));
    }
    let subject = UserId(Uuid::from_bytes(entry.subject));
    let leaving = entry.actor == entry.subject;
    Ok(match entry.action {
        Action::Add => Change::Add { subject },
        Action::Remove if leaving => Change::Leave { never_again },
        Action::Remove => Change::Remove { subject },
        Action::Role => Change::Role {
            subject,
            role: match entry.role {
                LogRole::Admin => Role::Admin,
                LogRole::Member => Role::Member,
                LogRole::None | LogRole::Owner => {
                    return Err(crypto_error(doxland_messages::Error::GroupLog));
                }
            },
        },
        Action::Transfer => Change::Transfer { subject },
        Action::Succeed => Change::Succeed,
        Action::Reaffirm => Change::Reaffirm { subject },
        Action::Delete => Change::Delete,
        Action::Create => return Err(crypto_error(doxland_messages::Error::GroupLog)),
    })
}

pub async fn pinned_current(st: &AppState, entry: &LogEntry) -> Result<bool, ApiError> {
    let Some(keys) = entry.keys.as_ref() else {
        return Ok(true);
    };
    let current = keys_of(st, UserId(Uuid::from_bytes(entry.subject))).await?;
    Ok(same_keys(keys, current.as_ref()))
}

pub struct VerifiedEpoch {
    pub record: EpochRecord,
    pub members: Vec<UserId>,
}

pub fn split_epoch(bytes: &[u8]) -> Result<(&[u8], Vec<UserId>), ApiError> {
    if bytes.len() <= EPOCH_LEN {
        return Err(crypto_error(doxland_messages::Error::GroupEpoch));
    }
    let (record, list) = bytes.split_at(EPOCH_LEN);
    let members = parse_members(list).map_err(crypto_error)?;
    Ok((
        record,
        members
            .into_iter()
            .map(|id| UserId(Uuid::from_bytes(id)))
            .collect(),
    ))
}

pub async fn epoch(
    st: &AppState,
    row: &GroupRow,
    bytes: &[u8],
    rotator: UserId,
) -> Result<VerifiedEpoch, ApiError> {
    let (record, members) = split_epoch(bytes)?;
    let (parsed, _) = EpochRecord::parse(record).map_err(crypto_error)?;
    let head = log_state(st, row, None).await?;
    let head_seq = head
        .head_seq()
        .ok_or_else(|| crypto_error(doxland_messages::Error::GroupEpoch))?;
    let at_seq = i64::try_from(parsed.log_seq)
        .map_err(|_| crypto_error(doxland_messages::Error::GroupEpoch))?;
    let at = log_state(st, row, Some(at_seq)).await?;
    let previous = traced(st)
        .groups()
        .epochs(
            row.group_id,
            Some(parsed.epoch.saturating_sub(2).try_into().unwrap_or(0)),
            2,
        )
        .await?
        .into_iter()
        .filter(|stored| i64::from(stored.e) == i64::from(parsed.epoch) - 1)
        .find_map(|stored| {
            stored
                .record
                .get(..EPOCH_LEN)
                .and_then(|bytes| EpochRecord::parse(bytes).ok())
                .map(|(record, _)| Previous {
                    epoch: record.epoch,
                    minute: record.minute,
                })
        });
    let ids: Vec<doxland_messages::Id> = members.iter().map(|user| id_bytes(*user)).collect();
    let verified = EpochRecord::verify(
        record,
        row.group_id.as_bytes(),
        &ids,
        &at,
        head_seq,
        previous,
    )
    .map_err(crypto_error)?;
    if verified.rotator != id_bytes(rotator) || verified.family != wire_family(row.family) {
        return Err(crypto_error(doxland_messages::Error::GroupEpoch));
    }
    Ok(VerifiedEpoch {
        record: verified,
        members,
    })
}

pub fn state(bytes: &[u8], group: Uuid, epoch: i32, version: i32) -> Result<StateHeader, ApiError> {
    let header = state_header(bytes).map_err(crypto_error)?;
    let fits = header.group == *group.as_bytes()
        && i64::from(header.epoch) == i64::from(epoch)
        && i64::from(header.state_version) == i64::from(version);
    if fits {
        Ok(header)
    } else {
        Err(crypto_error(doxland_messages::Error::GroupState))
    }
}

pub struct RawCopy {
    pub device: Uuid,
    pub envelope: Vec<u8>,
    pub carries_state: bool,
}

pub async fn copies(
    st: &AppState,
    group: Uuid,
    sender: UserId,
    sender_device: Uuid,
    raw: Vec<RawCopy>,
) -> Result<Vec<KeyCopy>, ApiError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let own = traced(st).dm().devices(sender).await?;
    let ik = own
        .iter()
        .find(|row| row.device_id == sender_device)
        .map(|row| row.ik.clone())
        .ok_or_else(|| crate::dm::wire::refusal_error(doxland_store::dm::Refusal::DeviceRemoved))?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for copy in raw {
        let header = copy_header(&copy.envelope).map_err(crypto_error)?;
        if header.sender_device != *sender_device.as_bytes() || header.group != *group.as_bytes() {
            return Err(crypto_error(doxland_messages::Error::GroupHeader));
        }
        let envelope = parse_copy(&copy.envelope).map_err(crypto_error)?;
        let message = parse_olm_within(envelope.olm_type, envelope.olm, COPY_OLM_MAX)
            .map_err(|_| crypto_error(doxland_messages::Error::GroupHeader))?;
        let olm = checked_header(envelope.olm_type, &message)
            .map_err(|_| crypto_error(doxland_messages::Error::GroupHeader))?;
        if olm
            .sender_identity
            .is_some_and(|identity| identity.as_slice() != ik.as_slice())
        {
            return Err(crypto_error(doxland_messages::Error::GroupHeader));
        }
        if !seen.insert((copy.device, copy.carries_state)) {
            return Err(ApiError::field("key_copies", "invalid"));
        }
        out.push(KeyCopy {
            device: copy.device,
            envelope: copy.envelope,
            carries_state: copy.carries_state,
            position: Position {
                ratchet_key: olm.ratchet_key,
                chain_index: u32::try_from(olm.chain_index)
                    .map_err(|_| ApiError::field("key_copies", "invalid"))?,
            },
        });
    }
    Ok(out)
}

pub fn message(
    bytes: &[u8],
    row: &GroupRow,
    epoch: i32,
    device: Uuid,
) -> Result<MessageHeader, ApiError> {
    let header = message_header(bytes).map_err(crypto_error)?;
    let fits = header.group == *row.group_id.as_bytes()
        && header.family == wire_family(row.family)
        && i64::from(header.epoch) == i64::from(epoch)
        && header.sender_device == *device.as_bytes();
    if fits {
        Ok(header)
    } else {
        Err(crypto_error(doxland_messages::Error::GroupHeader))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_bytes_need_a_member_list() {
        assert!(split_epoch(&[0u8; EPOCH_LEN]).is_err());
        let mut bytes = vec![0u8; EPOCH_LEN];
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&[7u8; 16]);
        let (record, members) = split_epoch(&bytes).ok().unwrap_or_default();
        assert_eq!(record.len(), EPOCH_LEN);
        assert_eq!(members, vec![UserId(Uuid::from_bytes([7u8; 16]))]);
        bytes.push(0);
        assert!(split_epoch(&bytes).is_err());
    }

    #[test]
    fn log_changes_follow_the_signed_action() {
        let me = UserId(Uuid::from_u128(1));
        let other = UserId(Uuid::from_u128(2));
        let entry = |action: Action, subject: UserId, role: LogRole| LogEntry {
            crew: [9; 16],
            seq: 3,
            prev: [1; 32],
            minute: 60,
            actor: id_bytes(me),
            action,
            subject: id_bytes(subject),
            keys: None,
            role,
        };
        assert_eq!(
            change_of(&entry(Action::Remove, me, LogRole::None), me, true).ok(),
            Some(Change::Leave { never_again: true })
        );
        assert_eq!(
            change_of(&entry(Action::Remove, other, LogRole::None), me, false).ok(),
            Some(Change::Remove { subject: other })
        );
        assert_eq!(
            change_of(&entry(Action::Role, other, LogRole::Admin), me, false).ok(),
            Some(Change::Role {
                subject: other,
                role: Role::Admin
            })
        );
        assert!(change_of(&entry(Action::Role, other, LogRole::Owner), me, false).is_err());
        assert!(change_of(&entry(Action::Create, me, LogRole::Owner), me, false).is_err());
        assert!(change_of(&entry(Action::Add, other, LogRole::Member), other, false).is_err());
    }
}
