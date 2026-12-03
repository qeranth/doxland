use std::collections::{BTreeSet, HashMap};

use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::envelope::{olm_header, parse_envelope};
use doxland_messages::frank::{Delivery, ReportItem, report_tag, verify_report_item};
use doxland_store::dm::{
    Conversation, DeviceRow, Envelope, EvidenceItem, NewMessageReport, NewSend, Peer, Position,
    Reach, Readiness, Refusal, Who,
};
use doxland_store::{PageRequest, ReportReason, UserId};
use http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use super::wire::{
    array, bytes, done, frank_keys, id_bytes, ids_subkey, object, photos_of, refusal_error,
    user_named, uuid_member,
};
use crate::crypto::b64url;
use crate::error::{ApiError, json_response};
use crate::http::UuidPath;
use crate::ratelimit::{Class, Subject};
use crate::service::{Call, ensure_not_banned, limit, limit_actor, traced};
use crate::state::AppState;
use crate::styles::{UserRefOut, refs};
use crate::timefmt::ser;

pub const CONVERSATIONS_DEFAULT: u32 = 30;
pub const ENVELOPE_MAX: usize = doxland_messages::envelope::ENVELOPE_MAX;
pub const RECORD_MAX: usize = 21_504;
pub const NOTE_MAX_CHARS: usize = 500;
const CURSOR: &str = "dm";

fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

#[derive(Serialize)]
struct ConvState {
    conv: Uuid,
    state: &'static str,
    muted: bool,
    unread: bool,
    mine: bool,
}

#[derive(Serialize)]
struct WithOut {
    with: Option<UserRefOut>,
    user_id: Uuid,
    conv: Option<ConvState>,
    can_send: bool,
    state: &'static str,
    first: Option<&'static str>,
}

fn peer_state(access: &doxland_store::dm::Access) -> &'static str {
    match (access.keys, access.send, access.readiness) {
        (false, ..) => "closed",
        (true, Reach::Pending, _) => "request",
        (true, _, Readiness::Waiting) => "waiting",
        (true, _, Readiness::Ready) => "ready",
    }
}

const fn first_kind(send: Reach) -> Option<&'static str> {
    match send {
        Reach::Start(doxland_store::dm::ConvState::Request) => Some("request"),
        Reach::Start(_) => Some("direct"),
        Reach::Existing | Reach::Accept | Reach::Pending | Reach::No => None,
    }
}

fn conv_state(conversation: &Conversation) -> ConvState {
    ConvState {
        conv: conversation.conv_id,
        state: conversation.state.as_str(),
        muted: conversation.muted,
        unread: conversation.unread,
        mine: conversation.started_by_me,
    }
}

pub async fn with(
    State(st): State<AppState>,
    Path(name): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let hidden = || refusal_error(Refusal::NotAllowed);
    let other = user_named(&st, &name).await?.ok_or_else(hidden)?;
    let access = traced(&st).dm().access(me, other).await?;
    if !access.keys && access.conversation.is_none() {
        return Err(hidden());
    }
    let found = refs(&st, &[other]).await;
    Ok(json_response(
        StatusCode::OK,
        &WithOut {
            with: found.get(other).cloned(),
            user_id: other.0,
            conv: access.conversation.as_ref().map(conv_state),
            can_send: matches!(
                access.send,
                Reach::Existing | Reach::Accept | Reach::Start(_)
            ),
            state: peer_state(&access),
            first: first_kind(access.send),
        },
    ))
}

pub async fn wait(
    State(st): State<AppState>,
    Path(name): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    done(&object(&call.body)?)?;
    limit_actor(&st, &call.ctx, Class::DmSend).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let other = user_named(&st, &name)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    traced(&st).dm().notify_waiting(me, other).await?;
    Ok(json_response(StatusCode::ACCEPTED, &json!({})))
}

#[derive(Serialize)]
struct ConversationOut {
    conv: Uuid,
    with: Option<UserRefOut>,
    user_id: Uuid,
    state: &'static str,
    unread: bool,
    muted: bool,
    mine: bool,
    #[serde(serialize_with = "ser")]
    activity: OffsetDateTime,
}

#[derive(Serialize)]
struct ConversationsOut {
    items: Vec<ConversationOut>,
    next: Option<String>,
}

async fn list(st: &AppState, mut call: Call, requests: bool) -> Result<Response, ApiError> {
    let me = user(&call)?;
    let purpose = format!("{CURSOR}:{}:{requests}", me.0);
    let page: PageRequest =
        crate::service::page_request(st, &mut call.query, &purpose, CONVERSATIONS_DEFAULT)?;
    call.query.finish()?;
    if page.limit > doxland_store::dm::PAGE_MAX {
        return Err(ApiError::bad_request());
    }
    limit_actor(st, &call.ctx, Class::DmFetch).await?;
    let found = traced(st).dm().conversations(me, requests, &page).await?;
    let people: Vec<UserId> = found.items.iter().map(|item| item.with).collect();
    let named = refs(st, &people).await;
    let next = crate::service::next_cursor(st, &purpose, found.next.as_ref())?;
    let items = found
        .items
        .iter()
        .map(|item| ConversationOut {
            conv: item.conv_id,
            with: named.get(item.with).cloned(),
            user_id: item.with.0,
            state: item.state.as_str(),
            unread: item.unread,
            muted: item.muted,
            mine: item.started_by_me,
            activity: item.activity,
        })
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &ConversationsOut { items, next },
    ))
}

pub async fn conversations(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    list(&st, call, false).await
}

pub async fn requests(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    list(&st, call, true).await
}

pub async fn act(
    State(st): State<AppState>,
    Path((conv, action)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let conv = crate::validate::lowercase_uuid(&conv).ok_or_else(ApiError::not_found)?;
    let action = match action.as_str() {
        "accept" => Peer::Accept,
        "decline" => Peer::Decline,
        "mute" => Peer::Mute,
        "unmute" => Peer::Unmute,
        "hide" => Peer::Hide,
        "read" => {
            let mut obj = object(&call.body)?;
            let seq = match obj.remove("seq") {
                Some(Value::Number(n)) => n.as_i64().filter(|seq| *seq >= 0),
                _ => None,
            }
            .ok_or_else(|| ApiError::field("seq", "invalid"))?;
            done(&obj)?;
            Peer::Read(seq)
        }
        _ => return Err(ApiError::not_found()),
    };
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let updated = traced(&st).dm().act(me, conv, action).await?;
    Ok(json_response(StatusCode::OK, &conv_state(&updated)))
}

#[derive(Serialize)]
struct SentOut {
    conv: Uuid,
    seq: i64,
    minute: i64,
    kind: &'static str,
}

struct Parsed {
    to: String,
    client_id: Uuid,
    c_f: [u8; 32],
    envelopes: Vec<(Uuid, Vec<u8>)>,
    photos: Vec<doxland_store::media::MessagePhoto>,
}

fn parse_send(body: &[u8]) -> Result<Parsed, ApiError> {
    let mut obj = object(body)?;
    let to = match obj.remove("to") {
        Some(Value::String(name)) if (3..=24).contains(&name.len()) => name,
        _ => return Err(ApiError::field("to", "invalid")),
    };
    let client_id = uuid_member(&mut obj, "client_id")?;
    let c_f: [u8; 32] = array(&mut obj, "c_f")?;
    let items = match obj.remove("envelopes") {
        Some(Value::Array(items))
            if (1..=doxland_store::dm::ENVELOPES_MAX).contains(&items.len()) =>
        {
            items
        }
        _ => return Err(ApiError::field("envelopes", "invalid")),
    };
    let photos = match obj.remove("photos") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if items.len() <= doxland_store::media::MESSAGE_PHOTOS_MAX => {
            photos_of(items)?
        }
        Some(_) => return Err(ApiError::field("photos", "invalid")),
    };
    done(&obj)?;
    let mut envelopes = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    for item in items {
        let Value::Object(mut map) = item else {
            return Err(ApiError::field("envelopes", "invalid"));
        };
        let device = uuid_member(&mut map, "device")?;
        let dxdm = bytes(
            &mut map,
            "dxdm",
            doxland_store::dm::ENVELOPE_MIN_LEN,
            ENVELOPE_MAX,
        )?;
        done(&map)?;
        if !seen.insert(device) {
            return Err(ApiError::field("envelopes", "invalid"));
        }
        envelopes.push((device, dxdm));
    }
    Ok(Parsed {
        to,
        client_id,
        c_f,
        envelopes,
        photos,
    })
}

fn sealed_envelopes(
    own: &[DeviceRow],
    raw: &[(Uuid, Vec<u8>)],
) -> Result<(Uuid, Vec<Envelope>), ApiError> {
    let mut sender_device = None;
    let mut envelopes = Vec::with_capacity(raw.len());
    for (device, bytes) in raw {
        let envelope = parse_envelope(bytes).map_err(super::wire::crypto_error)?;
        let header = olm_header(&envelope).map_err(super::wire::crypto_error)?;
        if *sender_device.get_or_insert(envelope.sender_device) != envelope.sender_device {
            return Err(ApiError::field("envelopes", "invalid"));
        }
        if let Some(identity) = header.sender_identity {
            let matches = own.iter().any(|row| {
                row.device_id.as_bytes() == &envelope.sender_device && row.ik == identity
            });
            if !matches {
                return Err(super::wire::crypto_error(doxland_messages::Error::Header));
            }
        }
        envelopes.push(Envelope {
            device: *device,
            olm_type: envelope.olm_type.byte(),
            envelope: bytes.clone(),
            position: Position {
                ratchet_key: header.ratchet_key,
                chain_index: u32::try_from(header.chain_index)
                    .map_err(|_| ApiError::field("envelopes", "invalid"))?,
            },
        });
    }
    let sender_device = sender_device.ok_or_else(|| ApiError::field("envelopes", "invalid"))?;
    Ok((Uuid::from_bytes(sender_device), envelopes))
}

pub async fn send(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let parsed = parse_send(&call.body)?;
    limit_actor(&st, &call.ctx, Class::DmSend).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let to = user_named(&st, &parsed.to)
        .await?
        .ok_or_else(|| refusal_error(Refusal::NotAllowed))?;
    let own = traced(&st).dm().devices(me).await?;
    let (sender_device, envelopes) = sealed_envelopes(&own, &parsed.envelopes)?;
    let (lo, hi) = if me.0 < to.0 {
        (me.0, to.0)
    } else {
        (to.0, me.0)
    };
    limit(
        &st,
        &call.ctx,
        Class::DmConversation,
        Subject::Conversation(Uuid::from_u128(lo.as_u128() ^ hi.as_u128())),
    )
    .await?;
    let ids = st.store.keys().core_ids().await?;
    let k_frank = ids_subkey(&st, "frank", ids.version()).await?;
    let c_f = parsed.c_f;
    let tag = move |delivery: &doxland_store::dm::Delivery| -> [u8; 32] {
        report_tag(
            &k_frank,
            &c_f,
            &Delivery {
                sender_user: *delivery.sender_user.as_bytes(),
                sender_device: *delivery.sender_device.as_bytes(),
                recipient_user: *delivery.recipient_user.as_bytes(),
                recipient_device: *delivery.recipient_device.as_bytes(),
                conversation: *delivery.conversation.as_bytes(),
                seq: delivery.seq,
                minute: delivery.minute,
            },
        )
        .unwrap_or([0; 32])
    };
    let sent = traced(&st)
        .dm()
        .send(
            &NewSend {
                sender: me,
                sender_device,
                to,
                client_id: parsed.client_id,
                c_f,
                envelopes,
                photos: parsed.photos,
            },
            &tag,
        )
        .await?;
    if !sent.replayed {
        super::live::wake(&sent.devices);
        metrics::counter!("doxland_core_dm_messages_total", "kind" => sent.outcome.as_str())
            .increment(1);
    }
    Ok(json_response(
        if sent.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        &SentOut {
            conv: sent.conv_id,
            seq: sent.seq,
            minute: sent.minute.unix_timestamp(),
            kind: sent.outcome.as_str(),
        },
    ))
}

#[derive(Serialize)]
struct CopyOut {
    id: Uuid,
    conv: Uuid,
    with: Option<String>,
    seq: i64,
    from_user: Value,
    from_device: Value,
    c_f: Value,
    rt: Value,
    minute: Value,
    olm_type: Value,
    dxdm: String,
    photos: Vec<Value>,
}

#[derive(Serialize)]
struct PendingOut {
    items: Vec<CopyOut>,
    more: bool,
    one_time_keys: i64,
    fallback: bool,
}

pub async fn pending(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let found = traced(&st)
        .dm()
        .pending(me, device, doxland_store::dm::PENDING_MAX)
        .await?;
    let people: Vec<UserId> = found.copies.iter().map(|copy| copy.with).collect();
    let named = refs(&st, &people).await;
    let mut items = Vec::with_capacity(found.copies.len());
    for copy in &found.copies {
        let meta: HashMap<String, Value> =
            serde_json::from_slice(&copy.meta).map_err(|_| ApiError::internal())?;
        let field = |name: &str| meta.get(name).cloned().unwrap_or(Value::Null);
        items.push(CopyOut {
            id: copy.id,
            conv: copy.conv_id,
            with: named.get(copy.with).map(|item| item.username.clone()),
            seq: copy.seq,
            from_user: field("from_user"),
            from_device: field("from_device"),
            c_f: field("c_f"),
            rt: field("rt"),
            minute: field("minute"),
            olm_type: field("olm_type"),
            dxdm: b64url(&copy.envelope),
            photos: photo_caps(&st, copy.conv_id, &copy.photos).await?,
        });
    }
    metrics::gauge!("doxland_core_dm_pending_last")
        .set(f64::from(u32::try_from(items.len()).unwrap_or(u32::MAX)));
    Ok(json_response(
        StatusCode::OK,
        &PendingOut {
            items,
            more: found.more,
            one_time_keys: found.prekeys.one_time,
            fallback: found.prekeys.fallback,
        },
    ))
}

async fn photo_caps(
    st: &AppState,
    conversation: Uuid,
    photos: &[([u8; 16], i16)],
) -> Result<Vec<Value>, ApiError> {
    let mut out = Vec::with_capacity(photos.len());
    for (att, code) in photos {
        let variant = doxland_media::Variant::from_db_code(*code).ok_or_else(ApiError::internal)?;
        out.push(json!({
            "att_id": hex::encode(att),
            "variant": code,
            "cap": crate::media::message_capability(st, conversation, *att, variant, false).await?,
        }));
    }
    Ok(out)
}

pub async fn ack(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let mut obj = object(&call.body)?;
    let ids = match obj.remove("ids") {
        Some(Value::Array(items)) if (1..=doxland_store::dm::ACK_MAX).contains(&items.len()) => {
            items
        }
        _ => return Err(ApiError::field("ids", "invalid")),
    };
    done(&obj)?;
    let ids: Vec<Uuid> = ids
        .iter()
        .map(|value| value.as_str().and_then(crate::validate::lowercase_uuid))
        .collect::<Option<Vec<Uuid>>>()
        .ok_or_else(|| ApiError::field("ids", "invalid"))?;
    let acked = traced(&st).dm().ack(me, device, &ids).await?;
    Ok(json_response(StatusCode::OK, &json!({"acked": acked})))
}

pub async fn unread(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let me = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::NotifyRead).await?;
    let found = traced(&st).dm().unread(me).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"conversations": found.conversations, "requests": found.requests}),
    ))
}

pub async fn settings(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let me = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let who = traced(&st).dm().settings(me).await?;
    Ok(json_response(StatusCode::OK, &json!({"who": who.as_str()})))
}

pub async fn put_settings(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let who = match obj.remove("who") {
        Some(Value::String(text)) => Who::parse(&text).ok(),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("who", "invalid"))?;
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::ProfileWrite).await?;
    let saved = traced(&st).dm().put_settings(me, who).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"who": saved.as_str()}),
    ))
}

struct RawItem {
    seq: i64,
    minute: i64,
    from_device: Uuid,
    to_device: Uuid,
    record: Vec<u8>,
    fk: [u8; 32],
    c_f: [u8; 32],
    rt: [u8; 32],
}

fn parse_items(values: Vec<Value>) -> Result<Vec<RawItem>, ApiError> {
    if values.is_empty() || values.len() > doxland_store::dm::REPORT_ITEMS_MAX {
        return Err(ApiError::field("items", "invalid"));
    }
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let Value::Object(mut map) = value else {
            return Err(ApiError::field("items", "invalid"));
        };
        let number =
            |map: &mut serde_json::Map<String, Value>, key: &'static str| match map.remove(key) {
                Some(Value::Number(n)) => n
                    .as_i64()
                    .filter(|v| *v >= 1)
                    .ok_or_else(|| ApiError::field(key, "invalid")),
                _ => Err(ApiError::field(key, "invalid")),
            };
        let seq = number(&mut map, "seq")?;
        let minute = number(&mut map, "minute")?;
        let from_device = uuid_member(&mut map, "from_device")?;
        let to_device = uuid_member(&mut map, "to_device")?;
        let record = bytes(&mut map, "record", 1, RECORD_MAX)?;
        let fk = array(&mut map, "fk")?;
        let c_f = array(&mut map, "c_f")?;
        let rt = array(&mut map, "rt")?;
        done(&map)?;
        out.push(RawItem {
            seq,
            minute,
            from_device,
            to_device,
            record,
            fk,
            c_f,
            rt,
        });
    }
    Ok(out)
}

pub async fn report(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let Some(Value::String(with)) = obj.remove("with") else {
        return Err(ApiError::field("with", "invalid"));
    };
    let reason = match obj.remove("reason") {
        Some(Value::String(text)) => match text.as_str() {
            "harassment" => ReportReason::Harassment,
            "spam" => ReportReason::Spam,
            "illegal" => ReportReason::Illegal,
            "other" => ReportReason::Other,
            _ => return Err(ApiError::field("reason", "invalid")),
        },
        _ => return Err(ApiError::field("reason", "invalid")),
    };
    let note = match obj.remove("note") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) if text.chars().count() <= NOTE_MAX_CHARS => {
            text.trim().to_owned()
        }
        _ => return Err(ApiError::field("note", "invalid")),
    };
    let items = match obj.remove("items") {
        Some(Value::Array(values)) => parse_items(values)?,
        _ => return Err(ApiError::field("items", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::ReportCreate).await?;
    let other = user_named(&st, &with)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let conversation = traced(&st)
        .dm()
        .conversation_with(me, other)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let keys = frank_keys(&st).await?;
    let evidence: Vec<EvidenceItem> = items
        .iter()
        .map(|item| {
            let delivery = Delivery {
                sender_user: id_bytes(other),
                sender_device: *item.from_device.as_bytes(),
                recipient_user: id_bytes(me),
                recipient_device: *item.to_device.as_bytes(),
                conversation: *conversation.conv_id.as_bytes(),
                seq: u64::try_from(item.seq).unwrap_or(0),
                minute: u64::try_from(item.minute).unwrap_or(0),
            };
            let outcome = keys.iter().find_map(|key| {
                verify_report_item(
                    key,
                    &ReportItem {
                        record: &item.record,
                        fk: &item.fk,
                        c_f: &item.c_f,
                        tag: &item.rt,
                        delivery,
                    },
                )
                .ok()
            });
            EvidenceItem {
                seq: item.seq,
                minute: item.minute,
                from_device: item.from_device,
                to_device: item.to_device,
                record: b64url(&item.record),
                fk: b64url(&item.fk),
                c_f: b64url(&item.c_f),
                rt: b64url(&item.rt),
                verified: outcome.is_some(),
                failure: outcome.is_none().then(|| "dm_frank".to_owned()),
            }
        })
        .collect();
    let (report, verified) = traced(&st)
        .dm()
        .report(&NewMessageReport {
            reporter: me,
            with: other,
            reason,
            note,
            items: evidence,
        })
        .await?;
    metrics::counter!("doxland_core_dm_reports_total", "verified" => if verified { "yes" } else { "no" })
        .increment(1);
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"report": report, "verified": verified}),
    ))
}

pub async fn evidence(
    State(st): State<AppState>,
    UuidPath(report): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let found = traced(&st)
        .dm()
        .evidence(report, &actor)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(json_response(StatusCode::OK, &found))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope() -> String {
        b64url(&[7u8; 40])
    }

    #[test]
    fn send_bodies_are_strict() {
        let device = Uuid::from_u128(5).hyphenated().to_string();
        let good = json!({
            "to": "zoe_writes",
            "client_id": Uuid::from_u128(9).hyphenated().to_string(),
            "c_f": b64url(&[1; 32]),
            "envelopes": [{"device": device, "dxdm": envelope()}],
            "photos": []
        });
        assert!(parse_send(good.to_string().as_bytes()).is_ok());
        let mut extra = good.clone();
        extra["x"] = json!(1);
        assert!(parse_send(extra.to_string().as_bytes()).is_err());
        let mut twice = good.clone();
        twice["envelopes"] =
            json!([{"device": device, "dxdm": envelope()}, {"device": device, "dxdm": envelope()}]);
        assert!(parse_send(twice.to_string().as_bytes()).is_err());
        let mut many = good.clone();
        let list: Vec<Value> = (1..=10u128)
            .map(|i| json!({"device": Uuid::from_u128(i).hyphenated().to_string(), "dxdm": envelope()}))
            .collect();
        many["envelopes"] = Value::Array(list);
        assert!(parse_send(many.to_string().as_bytes()).is_err());
        let mut short = good.clone();
        short["c_f"] = json!(b64url(&[1; 31]));
        assert!(parse_send(short.to_string().as_bytes()).is_err());
        let mut photos = good;
        photos["photos"] = json!([{"att_id": "x"}]);
        assert!(parse_send(photos.to_string().as_bytes()).is_err());
    }

    #[test]
    fn report_items_are_bounded() {
        let item = json!({
            "seq": 1, "minute": 60,
            "from_device": Uuid::from_u128(1).hyphenated().to_string(),
            "to_device": Uuid::from_u128(2).hyphenated().to_string(),
            "record": b64url(&[1; 80]), "fk": b64url(&[2; 32]), "c_f": b64url(&[3; 32]), "rt": b64url(&[4; 32])
        });
        assert!(parse_items(vec![item.clone()]).is_ok());
        assert!(parse_items(vec![]).is_err());
        assert!(parse_items(vec![item.clone(); 11]).is_err());
        let mut zero = item;
        zero["seq"] = json!(0);
        assert!(parse_items(vec![zero]).is_err());
    }
}
