use doxland_messages::crew::{Action, EpochRecord, LogEntry, LogState, Role, grant_epoch};
use doxland_messages::identity::{DXID_LEN, verify_identity};
use doxland_store::UserId;
use uuid::Uuid;

use crate::dm::wire::{crypto_error, id_bytes};
use crate::error::ApiError;
use crate::service::traced;
use crate::state::AppState;

pub async fn state(st: &AppState, crew: Uuid, upto: Option<i64>) -> Result<LogState, ApiError> {
    let mut state = LogState::new(*crew.as_bytes());
    let mut after: Option<i64> = None;
    loop {
        let page = traced(st).crews().log(crew, after).await?;
        let Some((last, _)) = page.last() else {
            break;
        };
        let last = *last;
        for (seq, entry) in &page {
            if upto.is_some_and(|limit| *seq > limit) {
                return Ok(state);
            }
            state.apply(entry).map_err(|_| {
                tracing::error!(
                    code = "crew_log_corrupt",
                    "a stored crew log does not replay"
                );
                ApiError::internal()
            })?;
        }
        after = Some(last);
    }
    Ok(state)
}

pub async fn keys_of(
    st: &AppState,
    user: UserId,
) -> Result<Option<doxland_messages::identity::IdentityKeys>, ApiError> {
    let Some(row) = traced(st).dm().identity(user).await? else {
        return Ok(None);
    };
    let dxid = row
        .identity
        .get(..DXID_LEN)
        .ok_or_else(ApiError::internal)?;
    verify_identity(dxid, &id_bytes(user), row.aik_version)
        .map(Some)
        .map_err(|_| ApiError::internal())
}

pub struct Expected {
    pub action: Action,
    pub actor: UserId,
    pub subject: UserId,
    pub role: Option<Role>,
}

pub async fn entry(
    st: &AppState,
    crew: Uuid,
    bytes: &[u8],
    expected: &Expected,
) -> Result<(i64, LogEntry), ApiError> {
    let mut log = state(st, crew, None).await?;
    let seq = i64::try_from(log.next_seq).map_err(|_| ApiError::internal())?;
    let entry = log.apply(bytes).map_err(crypto_error)?;
    let keys_ok = match expected.action {
        Action::Add | Action::Reaffirm | Action::Create => {
            let pinned = keys_of(st, expected.subject).await?;
            matches!((pinned, entry.keys), (Some(have), Some(given))
                if have.aik == given.aik && have.aek == given.aek && have.aik_version == given.aik_version)
        }
        _ => true,
    };
    let matches = entry.action == expected.action
        && entry.actor == id_bytes(expected.actor)
        && entry.subject == id_bytes(expected.subject)
        && expected.role.is_none_or(|role| entry.role == role)
        && keys_ok;
    if !matches {
        return Err(crypto_error(doxland_messages::Error::CrewLog));
    }
    Ok((seq, entry))
}

pub async fn epoch(
    st: &AppState,
    crew: Uuid,
    record: &[u8],
    rotator: UserId,
) -> Result<(EpochRecord, LogState), ApiError> {
    let (parsed, _) = EpochRecord::parse(record).map_err(crypto_error)?;
    let head = state(st, crew, None).await?;
    let head_seq = head
        .head_seq()
        .ok_or_else(|| crypto_error(doxland_messages::Error::CrewEpoch))?;
    let verified = if head_seq == parsed.log_seq {
        EpochRecord::verify(record, &head, head_seq)
    } else {
        let at = state(st, crew, i64::try_from(parsed.log_seq).ok()).await?;
        EpochRecord::verify(record, &at, head_seq)
    }
    .map_err(crypto_error)?;
    if verified.rotator != id_bytes(rotator) {
        return Err(crypto_error(doxland_messages::Error::CrewEpoch));
    }
    Ok((verified, head))
}

pub fn grant(bytes: &[u8], epoch: i32) -> Result<(), ApiError> {
    let found = grant_epoch(bytes).map_err(crypto_error)?;
    if i64::from(found) == i64::from(epoch) {
        Ok(())
    } else {
        Err(crypto_error(doxland_messages::Error::CrewKey))
    }
}
