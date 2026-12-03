use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use doxland_seal::DataKey;
use serde::Serialize;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::devices::own_device;
use super::threads::{PAIR_LOCK, Reach, Thread, start_rule, thread};
use super::{
    COPY_DAYS, ConvState, Dm, ENVELOPE_MAX_LEN, ENVELOPE_MIN_LEN, ENVELOPES_MAX, Error,
    NEW_ACCOUNT_DAYS, NEW_ACCOUNT_STARTS_PER_DAY, POSITIONS_PER_PAIR, Refusal, SEND_KEEP_HOURS,
    STARTS_PER_DAY, conversation_key, minute, pair, refused, seal_copy, utc_day,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::blocks::blocked_either;
use crate::types::{InvalidValue, UserId};

const REPLAY: &str = "SELECT s.conv_id, s.seq, s.minute, s.kind, c.user_lo, c.user_hi FROM dm_sends s \
     JOIN dm_conversations c ON c.conv_id = s.conv_id \
     WHERE s.sending_device = $1 AND s.client_id = $2 AND s.expires_at > now()";
const PEOPLE: &str = "SELECT user_id, state = 'active', joined_at FROM user_directory \
     WHERE user_id = ANY($1) FOR SHARE";
const DEVICES: &str = "SELECT device_id, user_id FROM dm_devices WHERE user_id = ANY($1)";
const ROSTERS: &str = "SELECT user_id, roster_version FROM dm_identities WHERE user_id = ANY($1)";
const DAILY: &str = "SELECT started FROM dm_daily WHERE user_id = $1 AND day = $2 FOR UPDATE";
const COUNT_DAY: &str = "INSERT INTO dm_daily AS d (user_id, day, started, messages) VALUES ($1, $2, $3, 1) \
     ON CONFLICT (user_id, day) DO UPDATE SET started = d.started + EXCLUDED.started, \
     messages = LEAST(d.messages + 1, 100000)";
const CREATE: &str = "INSERT INTO dm_conversations (user_lo, user_hi, state, started_by, activity_min, \
     created_at) VALUES ($1, $2, $3, $4, $5, $5) RETURNING conv_id, user_lo, user_hi, state, started_by, \
     next_seq, activity_min, lo_hidden, hi_hidden, lo_muted, hi_muted, lo_read_seq, hi_read_seq, \
     lo_sent_seq, hi_sent_seq";
const RESTART: &str = "UPDATE dm_conversations SET state = $2, started_by = $3 WHERE conv_id = $1";
const ADVANCE_LO: &str = "UPDATE dm_conversations SET state = $2, next_seq = $3 + 1, activity_min = $4, \
     lo_sent_seq = $3, lo_read_seq = $3, lo_hidden = false, hi_hidden = false WHERE conv_id = $1";
const ADVANCE_HI: &str = "UPDATE dm_conversations SET state = $2, next_seq = $3 + 1, activity_min = $4, \
     hi_sent_seq = $3, hi_read_seq = $3, lo_hidden = false, hi_hidden = false WHERE conv_id = $1";
const POSITIONS: &str = "SELECT receiving_device, ratchet_key, chain_index, last_seq FROM dm_send_positions \
     WHERE sending_device = $1 AND receiving_device = ANY($2) FOR UPDATE";
const PUT_POSITION: &str = "INSERT INTO dm_send_positions AS p (sending_device, receiving_device, \
     ratchet_key, chain_index, last_seq) VALUES ($1, $2, $3, $4, $5) \
     ON CONFLICT (sending_device, receiving_device, ratchet_key) \
     DO UPDATE SET chain_index = EXCLUDED.chain_index, last_seq = EXCLUDED.last_seq";
const TRIM_POSITIONS: &str = "DELETE FROM dm_send_positions p USING (SELECT receiving_device, ratchet_key, \
     row_number() OVER (PARTITION BY receiving_device ORDER BY last_seq DESC, ratchet_key) AS n \
     FROM dm_send_positions WHERE sending_device = $1 AND receiving_device = ANY($2)) AS old \
     WHERE p.sending_device = $1 AND p.receiving_device = old.receiving_device \
     AND p.ratchet_key = old.ratchet_key AND old.n > $3";
const INSERT_COPY: &str = "INSERT INTO dm_copies (conv_id, recipient_device, seq, envelope_sealed, \
     meta_sealed, expires_at) VALUES ($1, $2, $3, $4, $5, $6)";
const INSERT_SEND: &str = "INSERT INTO dm_sends (sending_device, client_id, conv_id, seq, minute, kind, \
     expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub ratchet_key: [u8; 32],
    pub chain_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub device: Uuid,
    pub olm_type: u8,
    pub envelope: Vec<u8>,
    pub position: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delivery {
    pub sender_user: Uuid,
    pub sender_device: Uuid,
    pub recipient_user: Uuid,
    pub recipient_device: Uuid,
    pub conversation: Uuid,
    pub seq: u64,
    pub minute: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSend {
    pub sender: UserId,
    pub sender_device: Uuid,
    pub to: UserId,
    pub client_id: Uuid,
    pub c_f: [u8; 32],
    pub envelopes: Vec<Envelope>,
    pub photos: Vec<crate::media::MessagePhoto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Message,
    Request,
}

impl SendOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            SendOutcome::Message => "message",
            SendOutcome::Request => "request",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub conv_id: Uuid,
    pub seq: i64,
    pub minute: OffsetDateTime,
    pub outcome: SendOutcome,
    pub replayed: bool,
    pub devices: Vec<Uuid>,
    pub recipient: UserId,
    pub notify: bool,
}

#[derive(Serialize)]
struct Meta<'a> {
    c_f: &'a str,
    from_device: Uuid,
    from_user: Uuid,
    minute: i64,
    olm_type: u8,
    rt: &'a str,
}

fn check(send: &NewSend) -> StoreResult<()> {
    let mut devices = BTreeSet::new();
    let shaped = !send.envelopes.is_empty()
        && send.envelopes.len() <= ENVELOPES_MAX
        && send.envelopes.iter().all(|item| {
            devices.insert(item.device)
                && !item.device.is_nil()
                && item.device != send.sender_device
                && item.olm_type <= 1
                && (ENVELOPE_MIN_LEN..=ENVELOPE_MAX_LEN).contains(&item.envelope.len())
                && i32::try_from(item.position.chain_index).is_ok()
        })
        && !send.client_id.is_nil()
        && !send.sender_device.is_nil()
        && send.c_f.iter().any(|b| *b != 0)
        && send.photos.len() <= crate::media::MESSAGE_PHOTOS_MAX;
    if shaped {
        Ok(())
    } else {
        Err(InvalidValue("message").into())
    }
}

async fn replayed(conn: &mut PgConnection, send: &NewSend) -> StoreResult<Option<Sent>> {
    let row: Option<(Uuid, i64, OffsetDateTime, String, Uuid, Uuid)> = sqlx::query_as(REPLAY)
        .bind(send.sender_device)
        .bind(send.client_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((conv_id, seq, minute, kind, lo, hi)) = row else {
        return Ok(None);
    };
    if pair(send.sender, send.to) != (lo, hi) {
        return Err(InvalidValue("client id").into());
    }
    Ok(Some(Sent {
        conv_id,
        seq,
        minute,
        outcome: if kind == "request" {
            SendOutcome::Request
        } else {
            SendOutcome::Message
        },
        replayed: true,
        devices: Vec::new(),
        recipient: send.to,
        notify: false,
    }))
}

async fn rosters(conn: &mut PgConnection, send: &NewSend) -> StoreResult<StoreError> {
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(ROSTERS)
        .bind(vec![send.sender.0, send.to.0])
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let of = |user: UserId| rows.iter().find(|row| row.0 == user.0).map(|row| row.1);
    metrics::counter!("doxland_store_dm_refusals_total", "code" => "dm_devices_changed")
        .increment(1);
    Ok(StoreError::Dm(Error::DevicesChanged {
        sender_roster: of(send.sender),
        recipient_roster: of(send.to),
    }))
}

pub(crate) async fn guard_positions(
    conn: &mut PgConnection,
    sending_device: Uuid,
    items: &[(Uuid, Position)],
) -> StoreResult<Option<Uuid>> {
    if items.is_empty() {
        return Ok(None);
    }
    let receivers: Vec<Uuid> = items.iter().map(|(device, _)| *device).collect();
    let seen: Vec<(Uuid, Vec<u8>, i32, i64)> = sqlx::query_as(POSITIONS)
        .bind(sending_device)
        .bind(&receivers)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (device, position) in items {
        let index = i32::try_from(position.chain_index).map_err(|_| InvalidValue("chain"))?;
        let reused = seen.iter().any(|(seen_device, key, chain, _)| {
            seen_device == device && key.as_slice() == position.ratchet_key && *chain >= index
        });
        if reused {
            metrics::counter!("doxland_store_dm_refusals_total", "code" => "dm_state_reused")
                .increment(1);
            return Ok(Some(*device));
        }
        let written = seen
            .iter()
            .filter(|(seen_device, ..)| seen_device == device)
            .map(|(.., last)| *last)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| db::corrupt_row("position"))?;
        sqlx::query(PUT_POSITION)
            .bind(sending_device)
            .bind(device)
            .bind(position.ratchet_key.as_slice())
            .bind(index)
            .bind(written)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    sqlx::query(TRIM_POSITIONS)
        .bind(sending_device)
        .bind(&receivers)
        .bind(POSITIONS_PER_PAIR)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(None)
}

async fn guard(conn: &mut PgConnection, send: &NewSend) -> StoreResult<()> {
    let items: Vec<(Uuid, Position)> = send
        .envelopes
        .iter()
        .map(|item| (item.device, item.position))
        .collect();
    match guard_positions(conn, send.sender_device, &items).await? {
        Some(device) => Err(StoreError::Dm(Error::StateReused { device })),
        None => Ok(()),
    }
}

struct Admitted {
    thread: Thread,
    state: ConvState,
    started: bool,
}

async fn admit(
    conn: &mut PgConnection,
    store: &crate::Store,
    send: &NewSend,
    now: OffsetDateTime,
) -> StoreResult<Admitted> {
    let people: Vec<(Uuid, bool, OffsetDateTime)> = sqlx::query_as(PEOPLE)
        .bind(vec![send.sender.0, send.to.0])
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let find = |id: UserId| people.iter().find(|row| row.0 == id.0).copied();
    let (Some(me), Some(them)) = (find(send.sender), find(send.to)) else {
        return Err(refused(Refusal::NotAllowed));
    };
    let social = store.social_keys().await?;
    let tags = store.keys().tag_set().await?;
    if !me.1 || !them.1 || blocked_either(conn, &social, send.sender, send.to).await? {
        return Err(refused(Refusal::NotAllowed));
    }
    let existing = thread(conn, send.sender, send.to, true).await?;
    let state = existing.as_ref().map(Thread::state).transpose()?;
    let starter = existing
        .as_ref()
        .is_some_and(|found| found.started_by == send.sender.0);
    let reach = match (state, starter) {
        (Some(ConvState::Open), _) => Reach::Existing,
        (Some(ConvState::Request), false) => Reach::Accept,
        (Some(ConvState::Request | ConvState::Declined), true) => Reach::Pending,
        _ => start_rule(conn, &tags, send.sender, send.to, me.2, now).await?,
    };
    match (reach, existing) {
        (Reach::Existing | Reach::Accept, Some(thread)) => Ok(Admitted {
            thread,
            state: ConvState::Open,
            started: false,
        }),
        (Reach::Pending, _) => Err(refused(Refusal::RequestPending)),
        (Reach::Start(state), existing) => {
            let day = utc_day(now);
            let begun_today: Option<i32> = sqlx::query_scalar(DAILY)
                .bind(send.sender.0)
                .bind(day)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            let young = now - me.2 < Duration::days(NEW_ACCOUNT_DAYS);
            let cap = if young {
                NEW_ACCOUNT_STARTS_PER_DAY
            } else {
                STARTS_PER_DAY
            };
            if begun_today.unwrap_or(0) >= cap {
                return Err(refused(Refusal::Limit));
            }
            let thread = if let Some(mut thread) = existing {
                sqlx::query(RESTART)
                    .bind(thread.conv_id)
                    .bind(state.as_str())
                    .bind(send.sender.0)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?;
                thread.started_by = send.sender.0;
                thread
            } else {
                let (lo, hi) = pair(send.sender, send.to);
                sqlx::query_as(CREATE)
                    .bind(lo)
                    .bind(hi)
                    .bind(state.as_str())
                    .bind(send.sender.0)
                    .bind(minute(now))
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?
            };
            Ok(Admitted {
                thread,
                state,
                started: true,
            })
        }
        _ => Err(refused(Refusal::NotAllowed)),
    }
}

async fn targets(
    conn: &mut PgConnection,
    send: &NewSend,
) -> StoreResult<Option<Vec<(Uuid, Uuid)>>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(DEVICES)
        .bind(vec![send.sender.0, send.to.0])
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let wanted: BTreeSet<Uuid> = rows
        .iter()
        .filter(|(device, _)| *device != send.sender_device)
        .map(|(device, _)| *device)
        .collect();
    let recipient_has_device = rows.iter().any(|(_, user)| *user == send.to.0);
    let given: BTreeSet<Uuid> = send.envelopes.iter().map(|item| item.device).collect();
    Ok((recipient_has_device && wanted == given).then_some(rows))
}

struct Stamp {
    conv: Uuid,
    seq: i64,
    at: OffsetDateTime,
    expires: OffsetDateTime,
}

async fn store_copies(
    conn: &mut PgConnection,
    dek: &DataKey,
    send: &NewSend,
    stamp: &Stamp,
    device_rows: &[(Uuid, Uuid)],
    tag: &(dyn Fn(&Delivery) -> [u8; 32] + Sync),
) -> StoreResult<()> {
    let c_f = URL_SAFE_NO_PAD.encode(send.c_f);
    let seq = u64::try_from(stamp.seq).map_err(|_| db::corrupt_row("seq"))?;
    let minute = u64::try_from(stamp.at.unix_timestamp()).map_err(|_| db::corrupt_row("minute"))?;
    for item in &send.envelopes {
        let recipient = device_rows
            .iter()
            .find(|(device, _)| *device == item.device)
            .map(|(_, user)| *user)
            .ok_or_else(|| db::corrupt_row("device"))?;
        let delivery = Delivery {
            sender_user: send.sender.0,
            sender_device: send.sender_device,
            recipient_user: recipient,
            recipient_device: item.device,
            conversation: stamp.conv,
            seq,
            minute,
        };
        let rt = URL_SAFE_NO_PAD.encode(tag(&delivery));
        let meta = serde_json::to_vec(&Meta {
            c_f: &c_f,
            from_device: send.sender_device,
            from_user: send.sender.0,
            minute: stamp.at.unix_timestamp(),
            olm_type: item.olm_type,
            rt: &rt,
        })
        .map_err(|_| InvalidValue("meta"))?;
        let (envelope, meta) = seal_copy(
            dek,
            stamp.conv,
            stamp.seq,
            item.device,
            &item.envelope,
            &meta,
        )?;
        sqlx::query(INSERT_COPY)
            .bind(stamp.conv)
            .bind(item.device)
            .bind(stamp.seq)
            .bind(envelope)
            .bind(meta)
            .bind(stamp.expires)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

async fn record_send(
    tx: &mut PgConnection,
    send: &NewSend,
    stamp: &Stamp,
    outcome: SendOutcome,
    started: bool,
    now: OffsetDateTime,
) -> StoreResult<()> {
    sqlx::query(COUNT_DAY)
        .bind(send.sender.0)
        .bind(utc_day(now))
        .bind(i32::from(started))
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    sqlx::query(INSERT_SEND)
        .bind(send.sender_device)
        .bind(send.client_id)
        .bind(stamp.conv)
        .bind(stamp.seq)
        .bind(stamp.at)
        .bind(outcome.as_str())
        .bind(now + Duration::hours(SEND_KEEP_HOURS))
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    Ok(())
}

impl Dm<'_> {
    pub async fn send(
        &self,
        send: &NewSend,
        tag: &(dyn Fn(&Delivery) -> [u8; 32] + Sync),
    ) -> StoreResult<Sent> {
        check(send)?;
        if send.sender == send.to {
            return Err(refused(Refusal::NotAllowed));
        }
        self.store()
            .timed("dm.send", async {
                let now = OffsetDateTime::now_utc();
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, send.sender, send.sender_device).await?;
                if let Some(done) = replayed(&mut tx, send).await? {
                    tx.commit().await.map_err(db::db)?;
                    metrics::counter!("doxland_store_dm_sends_total", "outcome" => "replayed")
                        .increment(1);
                    return Ok(done);
                }
                let (lo, hi) = pair(send.sender, send.to);
                db::xact_lock_for(
                    &mut tx,
                    PAIR_LOCK,
                    Uuid::from_u128(lo.as_u128() ^ hi.as_u128()),
                )
                .await?;
                let admitted = admit(&mut tx, self.store(), send, now).await?;
                if !send.photos.is_empty() && admitted.state == ConvState::Request {
                    return Err(StoreError::Field {
                        field: "photos",
                        code: "request",
                    });
                }
                let Some(device_rows) = targets(&mut tx, send).await? else {
                    return Err(rosters(&mut tx, send).await?);
                };
                let thread = admitted.thread;
                let seq = thread.next_seq;
                guard(&mut tx, send).await?;
                let at = minute(now);
                let lo_sender = thread.is_lo(send.sender);
                sqlx::query(if lo_sender { ADVANCE_LO } else { ADVANCE_HI })
                    .bind(thread.conv_id)
                    .bind(admitted.state.as_str())
                    .bind(seq)
                    .bind(at)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let dek = conversation_key(self.store().keys(), &mut tx, thread.conv_id).await?;
                let stamp = Stamp {
                    conv: thread.conv_id,
                    seq,
                    at,
                    expires: now + Duration::days(COPY_DAYS),
                };
                store_copies(&mut tx, &dek, send, &stamp, &device_rows, tag).await?;
                if !send.photos.is_empty() {
                    crate::media::bind_message_photos(
                        self.store(),
                        &mut tx,
                        thread.conv_id,
                        seq,
                        send.sender,
                        &send.photos,
                        now + Duration::days(super::PHOTO_DAYS),
                    )
                    .await?;
                }
                let outcome = if admitted.state == ConvState::Request {
                    SendOutcome::Request
                } else {
                    SendOutcome::Message
                };
                record_send(&mut tx, send, &stamp, outcome, admitted.started, now).await?;
                let muted = if lo_sender {
                    thread.hi_muted
                } else {
                    thread.lo_muted
                };
                let notify = outcome == SendOutcome::Message
                    && !muted
                    && crate::social::notifications::message_notice(&mut tx, send.to, now).await?;
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_sends_total", "outcome" => outcome.as_str())
                    .increment(1);
                Ok(Sent {
                    conv_id: thread.conv_id,
                    seq,
                    minute: at,
                    outcome,
                    replayed: false,
                    devices: send.envelopes.iter().map(|item| item.device).collect(),
                    recipient: send.to,
                    notify,
                })
            })
            .await
    }
}
