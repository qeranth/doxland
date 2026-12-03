use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::identity::{AKI1_LEN, DXID_LEN, verify_identity};
use doxland_messages::prekey::{PREKEY_LEN, PrekeyKind, verify_prekey};
use doxland_messages::roster::{Roster, parse_roster, verify_roster};
use doxland_store::UserId;
use doxland_store::dm::{
    BUNDLES_MAX, BundleTarget, DeviceRow, IdentityRow, NewDevice, NewIdentity, Refusal,
};
use http::StatusCode;
use serde::Serialize;
use serde_json::Value;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::wire::{
    array, bytes, crypto_error, done, id_bytes, object, refusal_error, user_named, uuid_member,
};
use crate::crypto::b64url;
use crate::error::{ApiError, json_response};
use crate::http::UuidPath;
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, now, traced};
use crate::state::AppState;
use crate::timefmt::ser_opt;

pub const UPLOAD_KEYS_MAX: usize = 50;
const PAIR_LABEL: &str = "bundle-pair";
const EPOCH_DAY: Date = time::macros::date!(1970 - 01 - 01);

fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

fn day_number(day: Date) -> Result<u32, ApiError> {
    u32::try_from((day - EPOCH_DAY).whole_days()).map_err(|_| ApiError::internal())
}

fn split(row: &IdentityRow) -> Result<(&[u8], &[u8]), ApiError> {
    if row.identity.len() != DXID_LEN + AKI1_LEN {
        return Err(ApiError::internal());
    }
    Ok(row.identity.split_at(DXID_LEN))
}

fn aki1_version(aki1: &[u8]) -> Option<u32> {
    (aki1.len() == AKI1_LEN && aki1.starts_with(b"AKI1") && aki1[4] == 1)
        .then(|| u32::from_be_bytes([aki1[5], aki1[6], aki1[7], aki1[8]]))
}

#[derive(Serialize)]
struct DeviceOut {
    device: Uuid,
    #[serde(serialize_with = "crate::timefmt::ser_day")]
    added_day: Date,
    #[serde(serialize_with = "crate::timefmt::ser_day_opt")]
    last_fetch_day: Option<Date>,
    one_time_keys: i64,
    #[serde(serialize_with = "crate::timefmt::ser_day")]
    fallback_day: Date,
}

#[derive(Serialize)]
struct PreviousOut {
    aik_version: u32,
    dxid: String,
    aki1: String,
    #[serde(serialize_with = "ser_opt")]
    until: Option<OffsetDateTime>,
}

#[derive(Serialize)]
struct IdentityOut {
    aik_version: u32,
    roster_version: u32,
    dxid: String,
    aki1: String,
    roster: Option<String>,
    devices: Vec<DeviceOut>,
    previous: Option<PreviousOut>,
}

#[derive(Serialize)]
struct IdentityBody {
    identity: Option<IdentityOut>,
}

pub async fn identity(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let user = user(&call)?;
    call.query.finish()?;
    let store = traced(&st);
    let found = store.dm().identity(user).await?;
    let identity = match found {
        None => None,
        Some(row) => {
            let (dxid, aki1) = split(&row)?;
            let devices = store.dm().devices(user).await?;
            let previous = match &row.previous {
                Some((version, sealed, until)) if sealed.len() == DXID_LEN + AKI1_LEN => {
                    let (old_dxid, old_aki1) = sealed.split_at(DXID_LEN);
                    Some(PreviousOut {
                        aik_version: *version,
                        dxid: b64url(old_dxid),
                        aki1: b64url(old_aki1),
                        until: Some(*until),
                    })
                }
                _ => None,
            };
            Some(IdentityOut {
                aik_version: row.aik_version,
                roster_version: row.roster_version,
                dxid: b64url(dxid),
                aki1: b64url(aki1),
                roster: row.roster.as_deref().map(b64url),
                devices: devices
                    .into_iter()
                    .map(|device| DeviceOut {
                        device: device.device_id,
                        added_day: device.added_day,
                        last_fetch_day: device.last_fetch_day,
                        one_time_keys: device.one_time_keys,
                        fallback_day: device.fallback_day,
                    })
                    .collect(),
                previous,
            })
        }
    };
    Ok(json_response(StatusCode::OK, &IdentityBody { identity }))
}

#[derive(Serialize)]
struct VersionsOut {
    aik_version: u32,
    roster_version: u32,
}

async fn write_identity(st: &AppState, call: &Call, reset: bool) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = user(call)?;
    limit_actor(st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let dxid = bytes(&mut obj, "dxid", DXID_LEN, DXID_LEN)?;
    let aki1 = bytes(&mut obj, "aki1", AKI1_LEN, AKI1_LEN)?;
    done(&obj)?;
    let store = traced(st);
    let version = if reset {
        let current = store
            .dm()
            .identity(user)
            .await?
            .ok_or_else(|| refusal_error(Refusal::NoIdentity))?;
        current
            .aik_version
            .checked_add(1)
            .ok_or_else(ApiError::internal)?
    } else {
        1
    };
    verify_identity(&dxid, &id_bytes(user), version).map_err(crypto_error)?;
    if aki1_version(&aki1) != Some(version) {
        return Err(ApiError::field("aki1", "invalid"));
    }
    let mut identity = dxid;
    identity.extend_from_slice(&aki1);
    let (aik_version, roster_version) = store
        .dm()
        .create_identity(
            &NewIdentity {
                user,
                aik_version: version,
                identity,
            },
            reset,
        )
        .await?;
    Ok(json_response(
        if reset {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        &VersionsOut {
            aik_version,
            roster_version,
        },
    ))
}

pub async fn create_identity(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    write_identity(&st, &call, false).await
}

pub async fn reset_identity(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    write_identity(&st, &call, true).await
}

pub async fn remove_identity(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let user = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    traced(&st).dm().remove_identity(user).await?;
    Ok(json_response(StatusCode::OK, &serde_json::json!({})))
}

struct Pinned {
    row: IdentityRow,
    aik: [u8; 32],
}

async fn pinned(st: &AppState, user: UserId) -> Result<Pinned, ApiError> {
    let row = traced(st)
        .dm()
        .identity(user)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NoIdentity))?;
    let (dxid, _) = split(&row)?;
    let keys = verify_identity(dxid, &id_bytes(user), row.aik_version).map_err(|_| {
        tracing::error!(
            code = "dm_identity_corrupt",
            "a stored identity does not verify"
        );
        ApiError::internal()
    })?;
    Ok(Pinned { row, aik: keys.aik })
}

fn same_device(roster: &doxland_messages::roster::Device, row: &DeviceRow) -> bool {
    roster.ik.as_slice() == row.ik.as_slice()
        && roster.sk.as_slice() == row.sk.as_slice()
        && Some(roster.added_day) == day_number(row.added_day).ok()
}

fn prekeys(
    values: Vec<Value>,
    user: UserId,
    device: Uuid,
    sk: &[u8; 32],
    kind: PrekeyKind,
) -> Result<Vec<Vec<u8>>, ApiError> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let Value::String(text) = value else {
            return Err(ApiError::field("one_time_keys", "invalid"));
        };
        let key = super::wire::decode(&text, PREKEY_LEN, PREKEY_LEN)
            .ok_or_else(|| ApiError::field("one_time_keys", "invalid"))?;
        let verified =
            verify_prekey(&key, &id_bytes(user), device.as_bytes(), sk).map_err(crypto_error)?;
        if verified.kind != kind {
            return Err(crypto_error(doxland_messages::Error::Prekey));
        }
        out.push(key);
    }
    Ok(out)
}

fn key_list(
    obj: &mut serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<Vec<Value>, ApiError> {
    match obj.remove(key) {
        Some(Value::Array(items)) if items.len() <= UPLOAD_KEYS_MAX => Ok(items),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

#[derive(Serialize)]
struct RosterVersionOut {
    roster_version: u32,
}

pub async fn add_device(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let device = uuid_member(&mut obj, "device")?;
    let ik: [u8; 32] = array(&mut obj, "ik")?;
    let sk: [u8; 32] = array(&mut obj, "sk")?;
    let roster_bytes = bytes(
        &mut obj,
        "roster",
        doxland_messages::roster::ROSTER_MIN_LEN,
        doxland_messages::roster::ROSTER_MAX_LEN,
    )?;
    let one_time = key_list(&mut obj, "one_time_keys")?;
    let fallback = bytes(&mut obj, "fallback", PREKEY_LEN, PREKEY_LEN)?;
    done(&obj)?;
    let pinned = pinned(&st, user).await?;
    if let Some(roster_version) = traced(&st)
        .dm()
        .repeat_device(user, device, (&ik, &sk), &roster_bytes)
        .await?
    {
        return Ok(json_response(
            StatusCode::CREATED,
            &RosterVersionOut { roster_version },
        ));
    }
    let current = pinned.row.roster_version;
    let roster: Roster = verify_roster(
        &roster_bytes,
        &pinned.aik,
        &id_bytes(user),
        pinned.row.aik_version,
        u64::from(current) + 1,
    )
    .map_err(crypto_error)?;
    if roster.version != u64::from(current) + 1 {
        return Err(crypto_error(doxland_messages::Error::Roster));
    }
    let existing = traced(&st).dm().devices(user).await?;
    let today = now().date();
    let listed: BTreeMap<[u8; 16], &doxland_messages::roster::Device> =
        roster.devices.iter().map(|item| (item.id, item)).collect();
    let new_ok = listed.get(device.as_bytes()).is_some_and(|item| {
        item.ik == ik && item.sk == sk && Some(item.added_day) == day_number(today).ok()
    });
    let old_ok = existing.iter().all(|row| {
        listed
            .get(row.device_id.as_bytes())
            .is_some_and(|item| same_device(item, row))
    });
    if !new_ok || !old_ok || listed.len() != existing.len() + 1 {
        return Err(refusal_error(Refusal::DevicesChanged));
    }
    let one_time = prekeys(one_time, user, device, &sk, PrekeyKind::OneTime)?;
    let fallback = prekeys(
        vec![Value::String(b64url(&fallback))],
        user,
        device,
        &sk,
        PrekeyKind::Fallback,
    )?
    .pop()
    .ok_or_else(ApiError::internal)?;
    let version = traced(&st)
        .dm()
        .add_device(
            user,
            current,
            current + 1,
            &roster_bytes,
            &NewDevice {
                device_id: device,
                ik,
                sk,
                added_day: today,
                one_time,
                fallback,
            },
        )
        .await?;
    Ok(json_response(
        StatusCode::CREATED,
        &RosterVersionOut {
            roster_version: version,
        },
    ))
}

pub async fn put_roster(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let roster_bytes = bytes(
        &mut obj,
        "roster",
        doxland_messages::roster::ROSTER_MIN_LEN,
        doxland_messages::roster::ROSTER_MAX_LEN,
    )?;
    let expected = match obj.remove("version") {
        Some(Value::Number(n)) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("version", "invalid"))?;
    done(&obj)?;
    let pinned = pinned(&st, user).await?;
    if pinned.row.roster_version != expected {
        return Err(refusal_error(Refusal::VersionConflict));
    }
    let roster = verify_roster(
        &roster_bytes,
        &pinned.aik,
        &id_bytes(user),
        pinned.row.aik_version,
        u64::from(expected) + 1,
    )
    .map_err(crypto_error)?;
    if roster.version != u64::from(expected) + 1 {
        return Err(crypto_error(doxland_messages::Error::Roster));
    }
    let existing = traced(&st).dm().devices(user).await?;
    let keep: Vec<Uuid> = roster
        .devices
        .iter()
        .map(|item| Uuid::from_bytes(item.id))
        .collect();
    let subset = roster.devices.iter().all(|item| {
        existing
            .iter()
            .find(|row| row.device_id.as_bytes() == &item.id)
            .is_some_and(|row| same_device(item, row))
    });
    if !subset {
        return Err(refusal_error(Refusal::DevicesChanged));
    }
    let removed = traced(&st)
        .dm()
        .put_roster(user, expected, expected + 1, &roster_bytes, &keep)
        .await?;
    super::live::forget(&removed);
    Ok(json_response(
        StatusCode::OK,
        &RosterVersionOut {
            roster_version: expected + 1,
        },
    ))
}

pub async fn remove_device(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    let user = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let found = traced(&st).dm().identity(user).await?;
    if let Some(roster) = found.as_ref().and_then(|row| row.roster.as_deref()) {
        let (parsed, _) = parse_roster(roster).map_err(|_| ApiError::internal())?;
        if parsed.device(device.as_bytes()).is_some() {
            return Err(refusal_error(Refusal::VersionConflict));
        }
    }
    traced(&st).dm().remove_device(user, device).await?;
    super::live::forget(&[device]);
    Ok(json_response(StatusCode::OK, &serde_json::json!({})))
}

async fn own_sk(st: &AppState, user: UserId, device: Uuid) -> Result<[u8; 32], ApiError> {
    let row = traced(st)
        .dm()
        .devices(user)
        .await?
        .into_iter()
        .find(|row| row.device_id == device)
        .ok_or_else(|| refusal_error(Refusal::DeviceRemoved))?;
    row.sk
        .as_slice()
        .try_into()
        .map_err(|_| ApiError::internal())
}

#[derive(Serialize)]
struct KeysOut {
    one_time_keys: i64,
}

pub async fn upload_keys(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let keys = key_list(&mut obj, "one_time_keys")?;
    done(&obj)?;
    if keys.is_empty() {
        return Err(ApiError::field("one_time_keys", "invalid"));
    }
    let sk = own_sk(&st, user, device).await?;
    let keys = prekeys(keys, user, device, &sk, PrekeyKind::OneTime)?;
    let counts = traced(&st).dm().upload_prekeys(user, device, &keys).await?;
    Ok(json_response(
        StatusCode::OK,
        &KeysOut {
            one_time_keys: counts.one_time,
        },
    ))
}

pub async fn rotate_fallback(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let fallback = bytes(&mut obj, "fallback", PREKEY_LEN, PREKEY_LEN)?;
    done(&obj)?;
    let sk = own_sk(&st, user, device).await?;
    let verified =
        verify_prekey(&fallback, &id_bytes(user), device.as_bytes(), &sk).map_err(crypto_error)?;
    if verified.kind != PrekeyKind::Fallback {
        return Err(crypto_error(doxland_messages::Error::Prekey));
    }
    traced(&st)
        .dm()
        .rotate_fallback(user, device, &fallback)
        .await?;
    Ok(json_response(StatusCode::OK, &serde_json::json!({})))
}

async fn peer(st: &AppState, call: &Call, name: &str) -> Result<UserId, ApiError> {
    let requester = user(call)?;
    let not_allowed = || refusal_error(Refusal::NotAllowed);
    let owner = user_named(st, name).await?.ok_or_else(not_allowed)?;
    if !traced(st).dm().access(requester, owner).await?.keys {
        return Err(not_allowed());
    }
    Ok(owner)
}

#[derive(Serialize)]
struct PeerOut {
    user_id: Uuid,
    aik_version: u32,
    dxid: String,
    roster: String,
}

pub async fn peer_identity(
    State(st): State<AppState>,
    Path(name): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let owner = peer(&st, &call, &name).await?;
    let row = traced(&st)
        .dm()
        .identity(owner)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    let roster = row
        .roster
        .as_deref()
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    let (dxid, _) = split(&row)?;
    Ok(json_response(
        StatusCode::OK,
        &PeerOut {
            user_id: owner.0,
            aik_version: row.aik_version,
            dxid: b64url(dxid),
            roster: b64url(roster),
        },
    ))
}

#[derive(Serialize)]
struct BundleOut {
    device: Uuid,
    prekey: String,
}

pub async fn bundle(
    State(st): State<AppState>,
    Path((name, device)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let device = crate::validate::lowercase_uuid(&device).ok_or_else(ApiError::not_found)?;
    limit_actor(&st, &call.ctx, Class::DmBundle).await?;
    let requester = user(&call)?;
    let owner = user_named(&st, &name)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    let found = traced(&st).dm().bundle(requester, owner, device).await?;
    Ok(json_response(
        StatusCode::OK,
        &BundleOut {
            device: found.device.device_id,
            prekey: b64url(&found.prekey),
        },
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Dm,
    Group(Uuid),
}

fn bundle_targets(
    obj: &mut serde_json::Map<String, Value>,
) -> Result<Vec<(UserId, Uuid)>, ApiError> {
    let items = match obj.remove("devices") {
        Some(Value::Array(items)) if (1..=BUNDLES_MAX).contains(&items.len()) => items,
        _ => return Err(ApiError::field("devices", "invalid")),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(mut map) = item else {
            return Err(ApiError::field("devices", "invalid"));
        };
        let owner = uuid_member(&mut map, "user")?;
        let device = uuid_member(&mut map, "device")?;
        done(&map)?;
        if owner.is_nil() || device.is_nil() || !seen.insert(device) {
            return Err(ApiError::field("devices", "invalid"));
        }
        out.push((UserId(owner), device));
    }
    Ok(out)
}

fn context_of(obj: &mut serde_json::Map<String, Value>) -> Result<Context, ApiError> {
    let Some(Value::String(context)) = obj.remove("context") else {
        return Err(ApiError::field("context", "invalid"));
    };
    match (context.as_str(), obj.remove("gid")) {
        ("dm", None) => Ok(Context::Dm),
        ("group", Some(Value::String(text))) => crate::groups::gid(&text)
            .map(Context::Group)
            .ok_or_else(|| ApiError::field("gid", "invalid")),
        _ => Err(ApiError::field("context", "invalid")),
    }
}

async fn group_peers(
    st: &AppState,
    group: Uuid,
    me: UserId,
) -> Result<std::collections::BTreeSet<UserId>, ApiError> {
    use doxland_store::groups::{MemberState, Role};
    let (_, mine) = traced(st)
        .groups()
        .membership(group, me)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    let (_, people) = traced(st).groups().facts(group).await?;
    let now = now();
    Ok(people
        .iter()
        .filter(|person| match (mine.state, person.state) {
            (MemberState::Member, MemberState::Member) => true,
            (MemberState::Member, MemberState::Invited) => {
                mine.role >= Role::Admin && person.invite_expires.is_some_and(|at| at > now)
            }
            (MemberState::Invited, MemberState::Member) => person.role >= Role::Admin,
            (MemberState::Invited, MemberState::Invited) => false,
        })
        .map(|person| person.user)
        .collect())
}

async fn pair_tag(st: &AppState, version: u32, from: Uuid, to: Uuid) -> Result<[u8; 32], ApiError> {
    let key = super::wire::ids_subkey(st, PAIR_LABEL, version).await?;
    Ok(crate::crypto::hmac_sha256(
        &key,
        &[b"doxland-bundle-pair-v1\0", from.as_bytes(), to.as_bytes()],
    ))
}

#[derive(Serialize)]
struct BatchOut {
    user: Uuid,
    device: Uuid,
    prekey: String,
    one_time: bool,
}

pub async fn bundles(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let context = context_of(&mut obj)?;
    let from = uuid_member(&mut obj, "device")?;
    let wanted = bundle_targets(&mut obj)?;
    done(&obj)?;
    limit_actor(
        &st,
        &call.ctx,
        match context {
            Context::Dm => Class::DmBundle,
            Context::Group(_) => Class::GroupBundle,
        },
    )
    .await?;
    let store = traced(&st);
    if !store
        .dm()
        .devices(me)
        .await?
        .iter()
        .any(|row| row.device_id == from)
    {
        return Err(refusal_error(Refusal::DeviceRemoved));
    }
    let peers = match context {
        Context::Group(group) => Some(group_peers(&st, group, me).await?),
        Context::Dm => None,
    };
    let mut allowed = std::collections::BTreeMap::new();
    for (owner, _) in &wanted {
        if *owner == me || allowed.contains_key(owner) {
            continue;
        }
        let ok = if let Some(peers) = &peers {
            peers.contains(owner)
        } else {
            let access = store.dm().access(me, *owner).await?;
            access.keys && access.readiness == doxland_store::dm::Readiness::Ready
        };
        allowed.insert(*owner, ok);
    }
    if allowed.values().any(|ok| !ok) {
        metrics::counter!("doxland_core_dm_bundles_refused_total").increment(1);
        return Err(refusal_error(Refusal::NotAllowed));
    }
    let ids = st.store.keys().core_ids().await?;
    let pair_v = i16::try_from(ids.version()).map_err(|_| ApiError::internal())?;
    let mut targets = Vec::with_capacity(wanted.len());
    for (owner, device) in &wanted {
        targets.push(BundleTarget {
            owner: *owner,
            device: *device,
            pair: pair_tag(&st, ids.version(), from, *device).await?,
        });
    }
    let found = store.dm().bundles(&targets, pair_v).await?;
    let out: Vec<Option<BatchOut>> = found
        .into_iter()
        .zip(&wanted)
        .map(|(bundle, (owner, _))| {
            bundle.map(|bundle| BatchOut {
                user: owner.0,
                device: bundle.device.device_id,
                prekey: b64url(&bundle.prekey),
                one_time: bundle.one_time,
            })
        })
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &serde_json::json!({"bundles": out}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_bodies_name_their_context_and_distinct_devices() {
        let parse = |text: &str| -> Result<(Context, Vec<(UserId, Uuid)>), ApiError> {
            let mut obj = object(text.as_bytes())?;
            let context = context_of(&mut obj)?;
            let targets = bundle_targets(&mut obj)?;
            Ok((context, targets))
        };
        let user = "01890a5d-ac96-774b-bcce-b302099a8057";
        let device = "01890a5d-ac96-774b-bcce-b302099a8058";
        let one =
            format!(r#"{{"context":"dm","devices":[{{"user":"{user}","device":"{device}"}}]}}"#);
        let (context, targets) = parse(&one).ok().unwrap_or((Context::Dm, Vec::new()));
        assert_eq!(context, Context::Dm);
        assert_eq!(targets.len(), 1);
        let twice = format!(
            r#"{{"context":"dm","devices":[{{"user":"{user}","device":"{device}"}},{{"user":"{user}","device":"{device}"}}]}}"#
        );
        assert!(parse(&twice).is_err());
        assert!(parse(r#"{"context":"dm","devices":[]}"#).is_err());
        assert!(parse(r#"{"context":"group","devices":[]}"#).is_err());
        let group_without_gid =
            format!(r#"{{"context":"group","devices":[{{"user":"{user}","device":"{device}"}}]}}"#);
        assert!(parse(&group_without_gid).is_err());
        let dm_with_gid = format!(
            r#"{{"context":"dm","gid":"AAAAAAAAAAAAAAAAAAAAAQ","devices":[{{"user":"{user}","device":"{device}"}}]}}"#
        );
        assert!(parse(&dm_with_gid).is_err());
        let gid = crate::groups::gid_text(Uuid::from_u128(7));
        let grouped = format!(
            r#"{{"context":"group","gid":"{gid}","devices":[{{"user":"{user}","device":"{device}"}}]}}"#
        );
        assert_eq!(
            parse(&grouped).ok().map(|(context, _)| context),
            Some(Context::Group(Uuid::from_u128(7)))
        );
        let over: Vec<String> = (0..=BUNDLES_MAX)
            .map(|n| {
                format!(
                    r#"{{"user":"{user}","device":"{}"}}"#,
                    Uuid::from_u128(n as u128 + 1)
                )
            })
            .collect();
        let oversized = format!(r#"{{"context":"dm","devices":[{}]}}"#, over.join(","));
        assert!(parse(&oversized).is_err());
    }

    #[test]
    fn day_numbers_count_from_the_epoch() {
        assert_eq!(day_number(EPOCH_DAY).ok(), Some(0));
        assert_eq!(
            day_number(time::macros::date!(2000 - 01 - 01)).ok(),
            Some(10_957)
        );
    }

    #[test]
    fn sealed_identity_versions_are_read_from_the_header() {
        let mut aki1 = vec![0u8; AKI1_LEN];
        aki1[..4].copy_from_slice(b"AKI1");
        aki1[4] = 1;
        aki1[8] = 3;
        assert_eq!(aki1_version(&aki1), Some(3));
        aki1[4] = 2;
        assert_eq!(aki1_version(&aki1), None);
        assert_eq!(aki1_version(&aki1[..100]), None);
    }
}
