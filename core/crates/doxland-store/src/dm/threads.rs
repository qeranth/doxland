use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{ConvState, Dm, HOLD_DAYS, NEW_ACCOUNT_DAYS, PAGE_MAX, Refusal, Who, pair, refused};
use crate::db;
use crate::error::StoreResult;
use crate::keys::TagSet;
use crate::social::SocialKeys;
use crate::social::blocks::{blocked_by_viewer, blocked_either};
use crate::types::{InvalidValue, Keyset, Page, PageRequest, UserId};

pub(crate) const PAIR_LOCK: i32 = 7140;

const SETTINGS: &str = "SELECT who FROM dm_settings WHERE user_id = $1";
const PUT_SETTINGS: &str = "INSERT INTO dm_settings AS s (user_id, who) \
     SELECT d.user_id, $2 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET who = EXCLUDED.who, updated_at = date_trunc('minute', now()) \
     RETURNING s.who";
const PEOPLE: &str =
    "SELECT user_id, state = 'active', joined_at FROM user_directory WHERE user_id = ANY($1)";
const FOLLOWS: &str =
    "SELECT EXISTS (SELECT 1 FROM follows WHERE follower_id = $1 AND followed_id = $2)";
const READY: &str = "SELECT EXISTS (SELECT 1 FROM dm_identities i WHERE i.user_id = $1 \
     AND i.roster_sealed IS NOT NULL AND EXISTS (SELECT 1 FROM dm_devices d WHERE d.user_id = i.user_id))";
const HOLD: &str = "SELECT EXISTS (SELECT 1 FROM dm_holds WHERE requester = $1 AND recipient = $2 \
     AND until > now())";
const THREAD: &str = "SELECT conv_id, user_lo, user_hi, state, started_by, next_seq, activity_min, \
     lo_hidden, hi_hidden, lo_muted, hi_muted, lo_read_seq, hi_read_seq, lo_sent_seq, hi_sent_seq \
     FROM dm_conversations WHERE user_lo = $1 AND user_hi = $2";
const THREAD_LOCK: &str = "SELECT conv_id, user_lo, user_hi, state, started_by, next_seq, activity_min, \
     lo_hidden, hi_hidden, lo_muted, hi_muted, lo_read_seq, hi_read_seq, lo_sent_seq, hi_sent_seq \
     FROM dm_conversations WHERE user_lo = $1 AND user_hi = $2 FOR UPDATE";
const THREAD_BY_ID: &str = "SELECT conv_id, user_lo, user_hi, state, started_by, next_seq, activity_min, \
     lo_hidden, hi_hidden, lo_muted, hi_muted, lo_read_seq, hi_read_seq, lo_sent_seq, hi_sent_seq \
     FROM dm_conversations WHERE conv_id = $1 AND (user_lo = $2 OR user_hi = $2) FOR UPDATE";
macro_rules! list {
    ($side:literal, $filter:literal) => {
        concat!(
            "SELECT conv_id, user_lo, user_hi, state, started_by, next_seq, activity_min, \
             lo_hidden, hi_hidden, lo_muted, hi_muted, lo_read_seq, hi_read_seq, lo_sent_seq, hi_sent_seq \
             FROM dm_conversations WHERE user_",
            $side,
            " = $1 AND NOT ",
            $side,
            "_hidden AND ",
            $filter,
            " AND ($2::timestamptz IS NULL OR (activity_min, conv_id) < ($2, $3::uuid)) \
             ORDER BY activity_min DESC, conv_id DESC LIMIT $4"
        )
    };
}
const CHATS_LO: &str = list!(
    "lo",
    "(state = 'open' OR (state IN ('request', 'declined') AND started_by = $1))"
);
const CHATS_HI: &str = list!(
    "hi",
    "(state = 'open' OR (state IN ('request', 'declined') AND started_by = $1))"
);
const REQUESTS_LO: &str = list!("lo", "state = 'request' AND started_by <> $1");
const REQUESTS_HI: &str = list!("hi", "state = 'request' AND started_by <> $1");
const UNREAD: &str = "SELECT \
     (SELECT count(*) FROM (SELECT 1 FROM dm_conversations WHERE user_lo = $1 AND NOT lo_hidden \
      AND NOT lo_muted AND state = 'open' AND hi_sent_seq > lo_read_seq LIMIT 100) AS a) + \
     (SELECT count(*) FROM (SELECT 1 FROM dm_conversations WHERE user_hi = $1 AND NOT hi_hidden \
      AND NOT hi_muted AND state = 'open' AND lo_sent_seq > hi_read_seq LIMIT 100) AS b), \
     (SELECT count(*) FROM (SELECT 1 FROM dm_conversations WHERE user_lo = $1 AND NOT lo_hidden \
      AND state = 'request' AND started_by <> $1 LIMIT 100) AS c) + \
     (SELECT count(*) FROM (SELECT 1 FROM dm_conversations WHERE user_hi = $1 AND NOT hi_hidden \
      AND state = 'request' AND started_by <> $1 LIMIT 100) AS d)";
const SET_STATE: &str = "UPDATE dm_conversations SET state = $2, lo_hidden = $3, hi_hidden = $4, \
     lo_muted = $5, hi_muted = $6, lo_read_seq = $7, hi_read_seq = $8 WHERE conv_id = $1";
const PUT_HOLD: &str = "INSERT INTO dm_holds AS h (requester, recipient, until) VALUES ($1, $2, $3) \
     ON CONFLICT (requester, recipient) DO UPDATE SET until = GREATEST(h.until, EXCLUDED.until)";
const CLOSE_PAIR: &str = "UPDATE dm_conversations SET state = 'closed', \
     lo_hidden = lo_hidden OR user_lo = $3, hi_hidden = hi_hidden OR user_hi = $3 \
     WHERE user_lo = $1 AND user_hi = $2 AND state <> 'closed'";
const CLOSE_ACCOUNT: &str = "UPDATE dm_conversations SET state = 'closed' \
     WHERE (user_lo = $1 OR user_hi = $1) AND state <> 'closed'";

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct Thread {
    pub(crate) conv_id: Uuid,
    pub(crate) user_lo: Uuid,
    pub(crate) user_hi: Uuid,
    pub(crate) state: String,
    pub(crate) started_by: Uuid,
    pub(crate) next_seq: i64,
    pub(crate) activity_min: OffsetDateTime,
    pub(crate) lo_hidden: bool,
    pub(crate) hi_hidden: bool,
    pub(crate) lo_muted: bool,
    pub(crate) hi_muted: bool,
    pub(crate) lo_read_seq: i64,
    pub(crate) hi_read_seq: i64,
    pub(crate) lo_sent_seq: i64,
    pub(crate) hi_sent_seq: i64,
}

impl Thread {
    pub(crate) fn is_lo(&self, user: UserId) -> bool {
        self.user_lo == user.0
    }

    pub(crate) fn other(&self, user: UserId) -> UserId {
        UserId(if self.is_lo(user) {
            self.user_hi
        } else {
            self.user_lo
        })
    }

    pub(crate) fn state(&self) -> StoreResult<ConvState> {
        ConvState::parse(&self.state)
    }

    fn view(&self, user: UserId) -> StoreResult<Conversation> {
        let lo = self.is_lo(user);
        let (hidden, muted, read, mine, theirs) = if lo {
            (
                self.lo_hidden,
                self.lo_muted,
                self.lo_read_seq,
                self.lo_sent_seq,
                self.hi_sent_seq,
            )
        } else {
            (
                self.hi_hidden,
                self.hi_muted,
                self.hi_read_seq,
                self.hi_sent_seq,
                self.lo_sent_seq,
            )
        };
        Ok(Conversation {
            conv_id: self.conv_id,
            with: self.other(user),
            state: self.state()?,
            started_by_me: self.started_by == user.0,
            unread: theirs > read,
            muted,
            hidden,
            activity: self.activity_min,
            last_seq: self.next_seq - 1,
            read_seq: read,
            sent_seq: mine,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub conv_id: Uuid,
    pub with: UserId,
    pub state: ConvState,
    pub started_by_me: bool,
    pub unread: bool,
    pub muted: bool,
    pub hidden: bool,
    pub activity: OffsetDateTime,
    pub last_seq: i64,
    pub read_seq: i64,
    pub sent_seq: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread {
    pub conversations: i64,
    pub requests: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    Accept,
    Decline,
    Mute,
    Unmute,
    Hide,
    Read(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Existing,
    Accept,
    Start(ConvState),
    Pending,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Waiting,
}

impl Readiness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Readiness::Ready => "ready",
            Readiness::Waiting => "waiting",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub keys: bool,
    pub send: Reach,
    pub conversation: Option<Conversation>,
    pub readiness: Readiness,
}

impl Access {
    const NONE: Access = Access {
        keys: false,
        send: Reach::No,
        conversation: None,
        readiness: Readiness::Waiting,
    };
}

pub(crate) async fn readiness(conn: &mut PgConnection, user: UserId) -> StoreResult<Readiness> {
    let ready: bool = sqlx::query_scalar(READY)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(if ready {
        Readiness::Ready
    } else {
        Readiness::Waiting
    })
}

pub(crate) async fn thread(
    conn: &mut PgConnection,
    a: UserId,
    b: UserId,
    lock: bool,
) -> StoreResult<Option<Thread>> {
    let (lo, hi) = pair(a, b);
    sqlx::query_as(if lock { THREAD_LOCK } else { THREAD })
        .bind(lo)
        .bind(hi)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn who(conn: &mut PgConnection, user: UserId) -> StoreResult<Who> {
    let found: Option<String> = sqlx::query_scalar(SETTINGS)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match found {
        Some(value) => Who::parse(&value).map_err(|_| db::corrupt_row("dm settings")),
        None => Ok(Who::DEFAULT),
    }
}

async fn follows(conn: &mut PgConnection, fan: UserId, target: UserId) -> StoreResult<bool> {
    sqlx::query_scalar(FOLLOWS)
        .bind(fan.0)
        .bind(target.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn start_rule(
    conn: &mut PgConnection,
    tags: &TagSet,
    starter: UserId,
    recipient: UserId,
    starter_joined: OffsetDateTime,
    now: OffsetDateTime,
) -> StoreResult<Reach> {
    let held: bool = sqlx::query_scalar(HOLD)
        .bind(starter.0)
        .bind(recipient.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if held {
        return Ok(Reach::No);
    }
    let setting = who(conn, recipient).await?;
    if setting == Who::Nobody {
        return Ok(Reach::No);
    }
    let friends = crate::friends::are_friends(conn, tags, recipient, starter).await?;
    let followed = follows(conn, recipient, starter).await?;
    let young = now - starter_joined < Duration::days(NEW_ACCOUNT_DAYS);
    Ok(rule(setting, friends, followed, young))
}

pub(crate) const fn rule(setting: Who, friends: bool, followed: bool, young: bool) -> Reach {
    match setting {
        Who::Friends if friends => Reach::Start(ConvState::Open),
        Who::Following | Who::Everyone if friends || followed => Reach::Start(ConvState::Open),
        Who::Everyone if !young => Reach::Start(ConvState::Request),
        Who::Nobody | Who::Friends | Who::Following | Who::Everyone => Reach::No,
    }
}

pub(crate) async fn access(
    conn: &mut PgConnection,
    social: &SocialKeys,
    tags: &TagSet,
    requester: UserId,
    owner: UserId,
) -> StoreResult<Access> {
    if requester == owner {
        return Ok(Access::NONE);
    }
    let people: Vec<(Uuid, bool, OffsetDateTime)> = sqlx::query_as(PEOPLE)
        .bind(vec![requester.0, owner.0])
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let find = |id: UserId| people.iter().find(|row| row.0 == id.0).copied();
    let (Some(me), Some(them)) = (find(requester), find(owner)) else {
        return Ok(Access::NONE);
    };
    if !me.1 || !them.1 || blocked_either(conn, social, requester, owner).await? {
        return Ok(Access::NONE);
    }
    let existing = thread(conn, requester, owner, false).await?;
    let conversation = existing
        .as_ref()
        .map(|found| found.view(requester))
        .transpose()?;
    let state = existing.as_ref().map(Thread::state).transpose()?;
    let starter = existing
        .as_ref()
        .is_some_and(|found| found.started_by == requester.0);
    let send = match (state, starter) {
        (Some(ConvState::Open), _) => Reach::Existing,
        (Some(ConvState::Request), false) => Reach::Accept,
        (Some(ConvState::Request | ConvState::Declined), true) => Reach::Pending,
        (Some(ConvState::Declined | ConvState::Closed), false)
        | (Some(ConvState::Closed), true)
        | (None, _) => {
            start_rule(
                conn,
                tags,
                requester,
                owner,
                me.2,
                OffsetDateTime::now_utc(),
            )
            .await?
        }
    };
    let allowed = send != Reach::No;
    Ok(Access {
        keys: allowed,
        send,
        conversation,
        readiness: if allowed {
            readiness(conn, owner).await?
        } else {
            Readiness::Waiting
        },
    })
}

fn after(page: &PageRequest) -> StoreResult<(Option<OffsetDateTime>, Option<Uuid>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => {
            let id = Uuid::parse_str(&keyset.id).map_err(|_| InvalidValue("cursor"))?;
            Ok((Some(keyset.at), Some(id)))
        }
    }
}

pub async fn close_pair(conn: &mut PgConnection, by: UserId, target: UserId) -> StoreResult<u64> {
    let (lo, hi) = pair(by, target);
    let closed = sqlx::query(CLOSE_PAIR)
        .bind(lo)
        .bind(hi)
        .bind(by.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    Ok(closed)
}

pub async fn close_account(conn: &mut PgConnection, user: UserId) -> StoreResult<u64> {
    let closed = sqlx::query(CLOSE_ACCOUNT)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    Ok(closed)
}

impl Dm<'_> {
    pub async fn settings(&self, user: UserId) -> StoreResult<Who> {
        self.store()
            .timed("dm.settings", async {
                let mut conn = self.store().acquire().await?;
                who(&mut conn, user).await
            })
            .await
    }

    pub async fn put_settings(&self, user: UserId, value: Who) -> StoreResult<Who> {
        self.store()
            .timed("dm.settings_put", async {
                let mut conn = self.store().acquire().await?;
                let saved: Option<String> = sqlx::query_scalar(PUT_SETTINGS)
                    .bind(user.0)
                    .bind(value.as_str())
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                match saved {
                    Some(saved) => Who::parse(&saved).map_err(|_| db::corrupt_row("dm settings")),
                    None => Err(refused(Refusal::NotFound)),
                }
            })
            .await
    }

    pub async fn conversations(
        &self,
        user: UserId,
        requests: bool,
        page: &PageRequest,
    ) -> StoreResult<Page<Conversation>> {
        let limit = usize::try_from(page.limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let (at, id) = after(page)?;
        let (lo_sql, hi_sql) = if requests {
            (REQUESTS_LO, REQUESTS_HI)
        } else {
            (CHATS_LO, CHATS_HI)
        };
        self.store()
            .timed(
                if requests {
                    "dm.requests"
                } else {
                    "dm.conversations"
                },
                async {
                    let social = self.store().social_keys().await?;
                    let mut conn = self.store().acquire().await?;
                    let fetch = db::fetch_limit(limit);
                    let mut rows: Vec<Thread> = Vec::with_capacity(2 * limit + 2);
                    for sql in [lo_sql, hi_sql] {
                        let found: Vec<Thread> = sqlx::query_as(sql)
                            .bind(user.0)
                            .bind(at)
                            .bind(id)
                            .bind(fetch)
                            .fetch_all(&mut *conn)
                            .await
                            .map_err(db::db)?;
                        rows.extend(found);
                    }
                    rows.sort_by(|a, b| {
                        b.activity_min
                            .cmp(&a.activity_min)
                            .then(b.conv_id.cmp(&a.conv_id))
                    });
                    rows.truncate(limit + 1);
                    let others: Vec<UserId> = rows.iter().map(|row| row.other(user)).collect();
                    let blocked = blocked_by_viewer(&mut conn, &social, user, &others).await?;
                    let items = rows
                        .iter()
                        .map(|row| row.view(user))
                        .collect::<StoreResult<Vec<Conversation>>>()?;
                    let mut page = db::page(items, limit, |item: &Conversation| Keyset {
                        at: item.activity,
                        id: item.conv_id.hyphenated().to_string(),
                    });
                    page.items.retain(|item| !blocked.contains(&item.with));
                    Ok(page)
                },
            )
            .await
    }

    pub async fn conversation_with(
        &self,
        user: UserId,
        other: UserId,
    ) -> StoreResult<Option<Conversation>> {
        self.store()
            .timed("dm.conversation", async {
                let mut conn = self.store().acquire().await?;
                thread(&mut conn, user, other, false)
                    .await?
                    .map(|found| found.view(user))
                    .transpose()
            })
            .await
    }

    pub async fn unread(&self, user: UserId) -> StoreResult<Unread> {
        self.store()
            .timed("dm.unread", async {
                let mut conn = self.store().acquire().await?;
                let (conversations, requests): (i64, i64) = sqlx::query_as(UNREAD)
                    .bind(user.0)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(Unread {
                    conversations,
                    requests,
                })
            })
            .await
    }

    pub async fn act(&self, user: UserId, conv: Uuid, action: Peer) -> StoreResult<Conversation> {
        if let Peer::Read(seq) = action
            && seq < 0
        {
            return Err(InvalidValue("seq").into());
        }
        self.store()
            .timed("dm.act", async {
                let mut tx = self.store().begin().await?;
                let found: Option<Thread> = sqlx::query_as(THREAD_BY_ID)
                    .bind(conv)
                    .bind(user.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let Some(mut row) = found else {
                    return Err(refused(Refusal::NotFound));
                };
                let lo = row.is_lo(user);
                let state = row.state()?;
                let recipient = row.started_by != user.0;
                let (hidden, muted, read) = if lo {
                    (&mut row.lo_hidden, &mut row.lo_muted, &mut row.lo_read_seq)
                } else {
                    (&mut row.hi_hidden, &mut row.hi_muted, &mut row.hi_read_seq)
                };
                let mut next_state = state;
                match action {
                    Peer::Accept if state == ConvState::Request && recipient => {
                        next_state = ConvState::Open;
                        *hidden = false;
                    }
                    Peer::Decline if state == ConvState::Request && recipient => {
                        next_state = ConvState::Declined;
                        *hidden = true;
                        sqlx::query(PUT_HOLD)
                            .bind(row.started_by)
                            .bind(user.0)
                            .bind(OffsetDateTime::now_utc() + Duration::days(HOLD_DAYS))
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                    Peer::Mute => *muted = true,
                    Peer::Unmute => *muted = false,
                    Peer::Hide => *hidden = true,
                    Peer::Read(seq) => *read = (*read).max(seq.min(row.next_seq - 1)),
                    Peer::Accept | Peer::Decline => return Err(refused(Refusal::NotFound)),
                }
                next_state.as_str().clone_into(&mut row.state);
                sqlx::query(SET_STATE)
                    .bind(row.conv_id)
                    .bind(&row.state)
                    .bind(row.lo_hidden)
                    .bind(row.hi_hidden)
                    .bind(row.lo_muted)
                    .bind(row.hi_muted)
                    .bind(row.lo_read_seq)
                    .bind(row.hi_read_seq)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_actions_total", "action" => match action {
                    Peer::Accept => "accept",
                    Peer::Decline => "decline",
                    Peer::Mute => "mute",
                    Peer::Unmute => "unmute",
                    Peer::Hide => "hide",
                    Peer::Read(_) => "read",
                })
                .increment(1);
                row.view(user)
            })
            .await
    }
}
