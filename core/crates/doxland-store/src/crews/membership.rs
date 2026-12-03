use doxland_seal::Domain;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::keys::{append_entry, put_grant};
use super::{
    ADMINS_MAX, CREATE_EVERY_DAYS, CREW_LOCK, Crew, CrewRole, CrewRow, CrewState, Crews, HOLD_DAYS,
    INVITE_DAYS, INVITES_PER_DAY, JoinPolicy, MEMBER_LOCK, MEMBERS_MAX, NEW_ACCOUNT_DAYS,
    RENAMES_PER_DAY, REQUEST_DAYS, REQUESTS_PER_DAY, Refusal, TAG_CHANGE_DAYS, TAG_HOLD_DAYS, bump,
    counted, crew_key, crew_ref, locked, refused, role_in, role_of, seal_texts, valid_tag,
};
use crate::db;
use crate::error::StoreResult;
use crate::groups::crew_chat;
use crate::keys::{self as sealing, Keys, TagSet};
use crate::social::blocks::blocked_either;
use crate::social::notifications::{Notice, notify};
use crate::social::{NotificationType, SocialKeys};
use crate::types::{InvalidValue, TombstoneReason, UserId, Username};

const PERSON: &str =
    "SELECT state = 'active', joined_at FROM user_directory WHERE user_id = $1 FOR SHARE";
const TAG_HELD: &str =
    "SELECT EXISTS (SELECT 1 FROM crew_tag_holds WHERE tag = $1 AND until > now())";
const TAG_TAKEN: &str = "SELECT EXISTS (SELECT 1 FROM crews WHERE tag = $1)";
const CREATED: &str = "SELECT created_at FROM crew_created WHERE user_id = $1 FOR UPDATE";
const PUT_CREATED: &str = "INSERT INTO crew_created (user_id, created_at) VALUES ($1, $2) \
     ON CONFLICT (user_id) DO UPDATE SET created_at = EXCLUDED.created_at";
const INSERT_CREW: &str = "INSERT INTO crews (crew_id, tag, name_sealed, description_sealed, text_state, \
     state, join_policy, owner_id, members) VALUES ($1, $2, $3, $4, 'checking', 'active', $5, $6, 1)";
const INSERT_MEMBER: &str =
    "INSERT INTO crew_members (user_id, crew_id, role, add_seq) VALUES ($1, $2, $3, $4)";
const DELETE_MEMBER: &str = "DELETE FROM crew_members WHERE user_id = $1 AND crew_id = $2";
const SET_ROLE: &str = "UPDATE crew_members SET role = $3 WHERE user_id = $1 AND crew_id = $2";
const ADMINS: &str = "SELECT count(*) FROM crew_members WHERE crew_id = $1 AND role = 'admin'";
const PENDING_SIGNED: &str =
    "SELECT count(*) FROM crew_invites WHERE crew_id = $1 AND signed AND expires_at > now()";
const FORGET_KEYS: &str = "DELETE FROM crew_keys WHERE crew_id = $1 AND user_id = $2";
const FORGET_GRANTS: &str = "DELETE FROM crew_grants WHERE crew_id = $1 AND user_id = $2";
const ROTATE_DUE: &str = "UPDATE crews SET rotation_due = true WHERE crew_id = $1";
const HOLD: &str = "INSERT INTO crew_holds AS h (crew_id, user_id, until) VALUES ($1, $2, $3) \
     ON CONFLICT (crew_id, user_id) DO UPDATE SET until = GREATEST(h.until, EXCLUDED.until)";
const HELD: &str = "SELECT EXISTS (SELECT 1 FROM crew_holds WHERE crew_id = $1 AND user_id = $2 AND until > now())";
const INVITES_ON: &str = "SELECT invites FROM crew_settings WHERE user_id = $1";
const INVITES_CLOSED: &str =
    "SELECT user_id FROM crew_settings WHERE user_id = ANY($1) AND NOT invites";
const PUT_INVITES_ON: &str = "INSERT INTO crew_settings AS s (user_id, invites) \
     SELECT d.user_id, $2 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET invites = EXCLUDED.invites, updated_at = now() RETURNING s.invites";
const INVITE: &str = "INSERT INTO crew_invites (crew_id, user_id, invited_by, signed, expires_at, add_seq) \
     VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (crew_id, user_id) DO NOTHING";
const TAKE_INVITE: &str = "DELETE FROM crew_invites WHERE crew_id = $1 AND user_id = $2 \
     RETURNING signed, expires_at > now(), add_seq";
const REQUEST: &str = "INSERT INTO crew_requests (crew_id, user_id, expires_at) VALUES ($1, $2, $3) \
     ON CONFLICT DO NOTHING";
const TAKE_REQUEST: &str =
    "DELETE FROM crew_requests WHERE crew_id = $1 AND user_id = $2 RETURNING expires_at > now()";
const DROP_REQUESTS_OF: &str = "DELETE FROM crew_requests WHERE user_id = $1";
const DROP_INVITES_OF: &str = "DELETE FROM crew_invites WHERE user_id = $1";
const MANAGERS: &str =
    "SELECT user_id FROM crew_members WHERE crew_id = $1 AND role IN ('owner', 'admin')";
const DAILY: &str = "INSERT INTO crew_daily AS d (user_id, day, requests) VALUES ($1, current_date, 1) \
     ON CONFLICT (user_id, day) DO UPDATE SET requests = d.requests + 1 RETURNING d.requests";
const ACTIVITY_INVITE: &str = "INSERT INTO crew_activity AS a (crew_id, day, invites) VALUES ($1, current_date, 1) \
     ON CONFLICT (crew_id, day) DO UPDATE SET invites = a.invites + 1 RETURNING a.invites";
const ACTIVITY_RENAME: &str = "INSERT INTO crew_activity AS a (crew_id, day, renames) VALUES ($1, current_date, 1) \
     ON CONFLICT (crew_id, day) DO UPDATE SET renames = a.renames + 1 RETURNING a.renames";
const UPDATE_TEXT: &str = "UPDATE crews SET name_sealed = $2, description_sealed = $3, text_v = $4, \
     text_state = 'checking', text_sent_at = NULL WHERE crew_id = $1";
const UPDATE_POLICY: &str = "UPDATE crews SET join_policy = $2 WHERE crew_id = $1";
const UPDATE_TAG: &str = "UPDATE crews SET tag = $2, tag_changed_at = now() WHERE crew_id = $1";
const PUT_TAG_HOLD: &str = "INSERT INTO crew_tag_holds AS h (tag, until) VALUES ($1, $2) \
     ON CONFLICT (tag) DO UPDATE SET until = GREATEST(h.until, EXCLUDED.until)";
const SET_OWNER: &str = "UPDATE crews SET owner_id = $2 WHERE crew_id = $1";
const SUCCESSION_DUE: &str =
    "UPDATE crews SET succession_due = key_epoch > 0, rotation_due = true WHERE crew_id = $1";
const MEMBERS_ONLY: &str =
    "SELECT paste_id FROM crew_pastes WHERE crew_id = $1 AND mode = 'members'";
const DELETE_CREW: &str = "DELETE FROM crews WHERE crew_id = $1";
const SUCCESSOR: &str = "SELECT user_id FROM crew_members WHERE crew_id = $1 AND user_id <> $2 \
     ORDER BY CASE role WHEN 'admin' THEN 0 ELSE 1 END, add_seq NULLS LAST, joined_day, user_id LIMIT 1";
const ACCOUNT_INVITES: &str = "SELECT c.crew_id, c.tag, i.invited_by, i.expires_at FROM crew_invites i \
     JOIN crews c ON c.crew_id = i.crew_id WHERE i.user_id = $1 AND i.expires_at > now() AND c.state = 'active' \
     ORDER BY i.created_at DESC LIMIT 20";
const ACCOUNT_REQUEST: &str = "SELECT c.crew_id, c.tag, r.expires_at FROM crew_requests r \
     JOIN crews c ON c.crew_id = r.crew_id WHERE r.user_id = $1 AND r.expires_at > now()";
const CANCEL_BETWEEN: &str = "DELETE FROM crew_invites WHERE (user_id = $1 AND invited_by = $2) \
     OR (user_id = $2 AND invited_by = $1)";
const REQUESTS_BETWEEN: &str = "DELETE FROM crew_requests r USING crew_members m \
     WHERE r.crew_id = m.crew_id AND ((r.user_id = $1 AND m.user_id = $2) OR (r.user_id = $2 AND m.user_id = $1))";

#[derive(Clone, PartialEq, Eq)]
pub struct NewCrew {
    pub crew_id: Uuid,
    pub owner: UserId,
    pub tag: String,
    pub name: String,
    pub description: String,
    pub join_policy: JoinPolicy,
    pub keys: Option<super::keys::Bootstrap>,
}

impl std::fmt::Debug for NewCrew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewCrew")
            .field("crew_id", &self.crew_id)
            .field("tag", &self.tag)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub user_id: UserId,
    pub username: Username,
    pub invited_by: UserId,
    pub signed: bool,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRequest {
    pub user_id: UserId,
    pub username: Username,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInvite {
    pub crew_id: Uuid,
    pub tag: String,
    pub by: UserId,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCrew {
    pub crew: Option<(Uuid, String, CrewRole)>,
    pub invites: Vec<AccountInvite>,
    pub request: Option<(Uuid, String, OffsetDateTime)>,
    pub invites_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyMaterial {
    pub entry: Option<(i64, Vec<u8>)>,
    pub grant: Option<(i32, Vec<u8>)>,
}

impl KeyMaterial {
    pub const NONE: KeyMaterial = KeyMaterial {
        entry: None,
        grant: None,
    };
}

async fn person(
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<Option<(bool, OffsetDateTime)>> {
    sqlx::query_as(PERSON)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)
}

async fn tag_free(conn: &mut PgConnection, tag: &str) -> StoreResult<()> {
    let held: bool = sqlx::query_scalar(TAG_HELD)
        .bind(tag)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if held {
        return Err(refused(Refusal::TagHeld));
    }
    let taken: bool = sqlx::query_scalar(TAG_TAKEN)
        .bind(tag)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if taken {
        return Err(refused(Refusal::TagTaken));
    }
    Ok(())
}

async fn notify_crew(
    conn: &mut PgConnection,
    user: UserId,
    kind: NotificationType,
    crew: Uuid,
    actor: Option<UserId>,
) -> StoreResult<()> {
    let mut notice = Notice::new(user, kind);
    notice.crew_id = Some(crew);
    notice.actor = actor;
    notify(conn, notice).await?;
    Ok(())
}

async fn managers(conn: &mut PgConnection, crew: Uuid) -> StoreResult<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(MANAGERS)
        .bind(crew)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(ids.into_iter().map(UserId).collect())
}

pub(crate) async fn drop_member(
    conn: &mut PgConnection,
    tags: Option<&TagSet>,
    crew: Uuid,
    user: UserId,
    hold: bool,
) -> StoreResult<()> {
    sqlx::query(DELETE_MEMBER)
        .bind(user.0)
        .bind(crew)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    for sql in [FORGET_KEYS, FORGET_GRANTS] {
        sqlx::query(sql)
            .bind(crew)
            .bind(user.0)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    if hold {
        sqlx::query(HOLD)
            .bind(crew)
            .bind(user.0)
            .bind(OffsetDateTime::now_utc() + Duration::days(HOLD_DAYS))
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    sqlx::query(ROTATE_DUE)
        .bind(crew)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    bump(conn, crew).await?;
    crew_chat::departed(conn, tags, crew, user).await
}

pub(crate) async fn dissolve(
    conn: &mut PgConnection,
    trace: Option<&str>,
    crew: &CrewRow,
    hold_days: i64,
) -> StoreResult<u64> {
    let pastes: Vec<String> = sqlx::query_scalar(MEMBERS_ONLY)
        .bind(crew.crew_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let ids: Vec<&str> = pastes.iter().map(String::as_str).collect();
    let gone = crate::pastes::tombstone(conn, trace, &ids, TombstoneReason::Crew, None).await?;
    gone.announce(conn).await?;
    crew_chat::dissolve(conn, crew.crew_id).await?;
    sqlx::query(DELETE_CREW)
        .bind(crew.crew_id)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sealing::shred(conn, Domain::CREW, &[crew_ref(crew.crew_id).as_str()]).await?;
    sqlx::query(PUT_TAG_HOLD)
        .bind(&crew.tag)
        .bind(OffsetDateTime::now_utc() + Duration::days(hold_days))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(u64::try_from(pastes.len()).unwrap_or(0))
}

async fn space(conn: &mut PgConnection, crew: &CrewRow) -> StoreResult<bool> {
    let signed: i64 = sqlx::query_scalar(PENDING_SIGNED)
        .bind(crew.crew_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(i64::from(crew.members) + signed < MEMBERS_MAX)
}

async fn material(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: &CrewRow,
    user: UserId,
    material: &KeyMaterial,
) -> StoreResult<()> {
    if let Some((seq, entry)) = &material.entry {
        append_entry(conn, keys, crew.crew_id, *seq, entry).await?;
    }
    if let Some((epoch, grant)) = &material.grant {
        if *epoch != crew.key_epoch {
            return Err(refused(Refusal::EpochConflict));
        }
        put_grant(conn, keys, crew.crew_id, *epoch, user, grant).await?;
    }
    Ok(())
}

pub async fn on_block(conn: &mut PgConnection, by: UserId, target: UserId) -> StoreResult<()> {
    sqlx::query(CANCEL_BETWEEN)
        .bind(by.0)
        .bind(target.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(REQUESTS_BETWEEN)
        .bind(by.0)
        .bind(target.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub async fn on_ban(conn: &mut PgConnection, trace: Option<&str>, user: UserId) -> StoreResult<()> {
    sqlx::query(DROP_REQUESTS_OF)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(DROP_INVITES_OF)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((crew_id, role)) = role_of(conn, user).await? else {
        return Ok(());
    };
    db::xact_lock_for(conn, CREW_LOCK, crew_id).await?;
    let crew = locked(conn, crew_id).await?;
    if role != CrewRole::Owner {
        drop_member(conn, None, crew_id, user, false).await?;
        counted("banned");
        return Ok(());
    }
    let successor: Option<Uuid> = sqlx::query_scalar(SUCCESSOR)
        .bind(crew_id)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(next) = successor else {
        dissolve(conn, trace, &crew, TAG_HOLD_DAYS).await?;
        counted("dissolved");
        return Ok(());
    };
    drop_member(conn, None, crew_id, user, false).await?;
    sqlx::query(SET_ROLE)
        .bind(next)
        .bind(crew_id)
        .bind(CrewRole::Owner.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(SET_OWNER)
        .bind(crew_id)
        .bind(next)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(SUCCESSION_DUE)
        .bind(crew_id)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    notify_crew(
        conn,
        UserId(next),
        NotificationType::CrewRole,
        crew_id,
        None,
    )
    .await?;
    crew_chat::changed(conn, crew_id, true).await?;
    counted("succeeded_on_ban");
    Ok(())
}

impl Crews<'_> {
    pub async fn create(&self, new: &NewCrew, now: OffsetDateTime) -> StoreResult<()> {
        if !valid_tag(&new.tag) || new.crew_id.is_nil() {
            return Err(InvalidValue("crew").into());
        }
        self.store()
            .timed("crews.create", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, MEMBER_LOCK, new.owner.0).await?;
                let Some((active, joined)) = person(&mut tx, new.owner).await? else {
                    return Err(refused(Refusal::Forbidden));
                };
                if !active {
                    return Err(refused(Refusal::Forbidden));
                }
                if now - joined < Duration::days(NEW_ACCOUNT_DAYS) {
                    return Err(refused(Refusal::TooNew));
                }
                if role_of(&mut tx, new.owner).await?.is_some() {
                    return Err(refused(Refusal::AlreadyMember));
                }
                let created: Option<OffsetDateTime> = sqlx::query_scalar(CREATED)
                    .bind(new.owner.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if created.is_some_and(|at| now - at < Duration::days(CREATE_EVERY_DAYS)) {
                    return Err(refused(Refusal::CreateLimit));
                }
                tag_free(&mut tx, &new.tag).await?;
                let dek = crew_key(self.store().keys(), &mut tx, new.crew_id).await?;
                let (name, description) =
                    seal_texts(&dek, new.crew_id, 1, &new.name, &new.description)?;
                let inserted = sqlx::query(INSERT_CREW)
                    .bind(new.crew_id)
                    .bind(&new.tag)
                    .bind(name)
                    .bind(description)
                    .bind(new.join_policy.as_str())
                    .bind(new.owner.0)
                    .execute(&mut *tx)
                    .await;
                match inserted {
                    Ok(_) => {}
                    Err(error) if db::unique_violation(&error, &["crews_tag"]) => {
                        return Err(refused(Refusal::TagTaken));
                    }
                    Err(error) if db::unique_violation(&error, &["crews_pkey"]) => {
                        return Err(InvalidValue("crew id").into());
                    }
                    Err(error) => return Err(db::db(error)),
                }
                sqlx::query(INSERT_MEMBER)
                    .bind(new.owner.0)
                    .bind(new.crew_id)
                    .bind(CrewRole::Owner.as_str())
                    .bind(new.keys.as_ref().map(|_| 0i64))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(PUT_CREATED)
                    .bind(new.owner.0)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DROP_REQUESTS_OF)
                    .bind(new.owner.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if let Some(bootstrap) = &new.keys {
                    super::keys::bootstrap(
                        &mut tx,
                        self.store().keys(),
                        new.crew_id,
                        new.owner,
                        bootstrap,
                    )
                    .await?;
                }
                crew_chat::open(&mut tx, new.crew_id).await?;
                tx.commit().await.map_err(db::db)?;
                counted("created");
                Ok(())
            })
            .await
    }

    pub async fn update_texts(
        &self,
        crew: Uuid,
        actor: UserId,
        name: &str,
        description: &str,
    ) -> StoreResult<i32> {
        self.store()
            .timed("crews.update_texts", async {
                let mut tx = self.store().begin().await?;
                let row = locked(&mut tx, crew).await?;
                if !role_in(&mut tx, crew, actor)
                    .await?
                    .is_some_and(CrewRole::manages)
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let renames: i32 = sqlx::query_scalar(ACTIVITY_RENAME)
                    .bind(crew)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if renames > RENAMES_PER_DAY {
                    return Err(refused(Refusal::Limit));
                }
                let version = row.text_v.checked_add(1).ok_or(InvalidValue("version"))?;
                let dek = crew_key(self.store().keys(), &mut tx, crew).await?;
                let (name, description) = seal_texts(&dek, crew, version, name, description)?;
                sqlx::query(UPDATE_TEXT)
                    .bind(crew)
                    .bind(name)
                    .bind(description)
                    .bind(version)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                counted("renamed");
                Ok(version)
            })
            .await
    }

    pub async fn set_policy(
        &self,
        crew: Uuid,
        actor: UserId,
        policy: JoinPolicy,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.set_policy", async {
                let mut tx = self.store().begin().await?;
                locked(&mut tx, crew).await?;
                if !role_in(&mut tx, crew, actor)
                    .await?
                    .is_some_and(CrewRole::manages)
                {
                    return Err(refused(Refusal::Forbidden));
                }
                sqlx::query(UPDATE_POLICY)
                    .bind(crew)
                    .bind(policy.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await
    }

    pub async fn change_tag(
        &self,
        crew: Uuid,
        actor: UserId,
        tag: &str,
        now: OffsetDateTime,
    ) -> StoreResult<()> {
        if !valid_tag(tag) {
            return Err(InvalidValue("tag").into());
        }
        self.store()
            .timed("crews.change_tag", async {
                let mut tx = self.store().begin().await?;
                let row = locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await? != Some(CrewRole::Owner) {
                    return Err(refused(Refusal::Forbidden));
                }
                if row.tag == tag {
                    return Ok(());
                }
                let changed: Option<OffsetDateTime> =
                    sqlx::query_scalar("SELECT tag_changed_at FROM crews WHERE crew_id = $1")
                        .bind(crew)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                if changed.is_some_and(|at| now - at < Duration::days(TAG_CHANGE_DAYS)) {
                    return Err(refused(Refusal::TagLocked));
                }
                tag_free(&mut tx, tag).await?;
                sqlx::query(PUT_TAG_HOLD)
                    .bind(&row.tag)
                    .bind(now + Duration::days(TAG_HOLD_DAYS))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let updated = sqlx::query(UPDATE_TAG)
                    .bind(crew)
                    .bind(tag)
                    .execute(&mut *tx)
                    .await;
                match updated {
                    Ok(_) => {}
                    Err(error) if db::unique_violation(&error, &["crews_tag"]) => {
                        return Err(refused(Refusal::TagTaken));
                    }
                    Err(error) => return Err(db::db(error)),
                }
                tx.commit().await.map_err(db::db)?;
                counted("tag");
                Ok(())
            })
            .await
    }

    pub async fn invite(
        &self,
        crew: Uuid,
        actor: UserId,
        invitee: UserId,
        keys: &KeyMaterial,
        social: &SocialKeys,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.invite", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                db::xact_lock_for(&mut tx, MEMBER_LOCK, invitee.0).await?;
                let row = locked(&mut tx, crew).await?;
                if !role_in(&mut tx, crew, actor)
                    .await?
                    .is_some_and(CrewRole::manages)
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let target_active = person(&mut tx, invitee)
                    .await?
                    .is_some_and(|(active, _)| active);
                let opted_in: Option<bool> = sqlx::query_scalar(INVITES_ON)
                    .bind(invitee.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let held: bool = sqlx::query_scalar(HELD)
                    .bind(crew)
                    .bind(invitee.0)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let allowed = target_active
                    && actor != invitee
                    && row.state_active()
                    && opted_in.unwrap_or(true)
                    && !held
                    && role_of(&mut tx, invitee).await?.is_none()
                    && !blocked_either(&mut tx, social, actor, invitee).await?
                    && space(&mut tx, &row).await?;
                if !allowed {
                    return Err(refused(Refusal::CannotInvite));
                }
                let sent_today: i32 = sqlx::query_scalar(ACTIVITY_INVITE)
                    .bind(crew)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if sent_today > INVITES_PER_DAY {
                    return Err(refused(Refusal::Limit));
                }
                let inserted = sqlx::query(INVITE)
                    .bind(crew)
                    .bind(invitee.0)
                    .bind(actor.0)
                    .bind(keys.entry.is_some())
                    .bind(OffsetDateTime::now_utc() + Duration::days(INVITE_DAYS))
                    .bind(keys.entry.as_ref().map(|(seq, _)| *seq))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if inserted == 0 {
                    return Err(refused(Refusal::CannotInvite));
                }
                material(&mut tx, self.store().keys(), &row, invitee, keys).await?;
                bump(&mut tx, crew).await?;
                crew_chat::changed(&mut tx, crew, keys.entry.is_some()).await?;
                notify_crew(
                    &mut tx,
                    invitee,
                    NotificationType::CrewInvite,
                    crew,
                    Some(actor),
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("invited");
                Ok(())
            })
            .await
    }

    pub async fn cancel_invite(
        &self,
        crew: Uuid,
        actor: UserId,
        invitee: UserId,
    ) -> StoreResult<bool> {
        self.store()
            .timed("crews.cancel_invite", async {
                let mut tx = self.store().begin().await?;
                locked(&mut tx, crew).await?;
                if !role_in(&mut tx, crew, actor)
                    .await?
                    .is_some_and(CrewRole::manages)
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let taken: Option<(bool, bool, Option<i64>)> = sqlx::query_as(TAKE_INVITE)
                    .bind(crew)
                    .bind(invitee.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if let Some((true, ..)) = taken {
                    crew_chat::changed(&mut tx, crew, true).await?;
                    sqlx::query(ROTATE_DUE)
                        .bind(crew)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    sqlx::query(FORGET_GRANTS)
                        .bind(crew)
                        .bind(invitee.0)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                }
                bump(&mut tx, crew).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(taken.is_some())
            })
            .await
    }

    pub async fn answer_invite(
        &self,
        crew: Uuid,
        invitee: UserId,
        accept: bool,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.answer_invite", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                db::xact_lock_for(&mut tx, MEMBER_LOCK, invitee.0).await?;
                let row = locked(&mut tx, crew).await?;
                let taken: Option<(bool, bool, Option<i64>)> = sqlx::query_as(TAKE_INVITE)
                    .bind(crew)
                    .bind(invitee.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let Some((signed, live, add_seq)) = taken else {
                    return Err(refused(Refusal::NotFound));
                };
                if !accept || !live {
                    if signed {
                        crew_chat::changed(&mut tx, crew, true).await?;
                        sqlx::query(ROTATE_DUE)
                            .bind(crew)
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                        sqlx::query(FORGET_GRANTS)
                            .bind(crew)
                            .bind(invitee.0)
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                    if !accept {
                        sqlx::query(HOLD)
                            .bind(crew)
                            .bind(invitee.0)
                            .bind(OffsetDateTime::now_utc() + Duration::days(HOLD_DAYS))
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                    bump(&mut tx, crew).await?;
                    tx.commit().await.map_err(db::db)?;
                    if live {
                        counted("declined");
                        return Ok(());
                    }
                    return Err(refused(Refusal::Gone));
                }
                if !row.state_active() || role_of(&mut tx, invitee).await?.is_some() {
                    return Err(refused(Refusal::AlreadyMember));
                }
                if i64::from(row.members) >= MEMBERS_MAX {
                    return Err(refused(Refusal::Full));
                }
                sqlx::query(INSERT_MEMBER)
                    .bind(invitee.0)
                    .bind(crew)
                    .bind(CrewRole::Member.as_str())
                    .bind(add_seq)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DROP_REQUESTS_OF)
                    .bind(invitee.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DROP_INVITES_OF)
                    .bind(invitee.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                bump(&mut tx, crew).await?;
                crew_chat::joined(&mut tx, &tags, crew, invitee).await?;
                tx.commit().await.map_err(db::db)?;
                counted("joined");
                Ok(())
            })
            .await
    }

    pub async fn ask(&self, crew: Uuid, user: UserId, social: &SocialKeys) -> StoreResult<()> {
        self.store()
            .timed("crews.ask", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, MEMBER_LOCK, user.0).await?;
                let row = locked(&mut tx, crew).await?;
                let active = person(&mut tx, user)
                    .await?
                    .is_some_and(|(active, _)| active);
                let held: bool = sqlx::query_scalar(HELD)
                    .bind(crew)
                    .bind(user.0)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let blocked = blocked_either(&mut tx, social, UserId(row.owner_id), user).await?;
                let allowed = active
                    && row.state_active()
                    && row.join_policy == JoinPolicy::Anyone.as_str()
                    && !held
                    && !blocked
                    && role_of(&mut tx, user).await?.is_none()
                    && i64::from(row.members) < MEMBERS_MAX;
                if !allowed {
                    return Err(refused(Refusal::RequestHeld));
                }
                let today: i32 = sqlx::query_scalar(DAILY)
                    .bind(user.0)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if today > REQUESTS_PER_DAY {
                    return Err(refused(Refusal::Limit));
                }
                let inserted = sqlx::query(REQUEST)
                    .bind(crew)
                    .bind(user.0)
                    .bind(OffsetDateTime::now_utc() + Duration::days(REQUEST_DAYS))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if inserted == 0 {
                    return Err(refused(Refusal::RequestHeld));
                }
                for manager in managers(&mut tx, crew).await? {
                    notify_crew(
                        &mut tx,
                        manager,
                        NotificationType::CrewRequest,
                        crew,
                        Some(user),
                    )
                    .await?;
                }
                tx.commit().await.map_err(db::db)?;
                counted("asked");
                Ok(())
            })
            .await
    }

    pub async fn answer_request(
        &self,
        crew: Uuid,
        actor: UserId,
        requester: UserId,
        accept: bool,
        keys: &KeyMaterial,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.answer_request", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                db::xact_lock_for(&mut tx, MEMBER_LOCK, requester.0).await?;
                let row = locked(&mut tx, crew).await?;
                if !role_in(&mut tx, crew, actor)
                    .await?
                    .is_some_and(CrewRole::manages)
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let live: Option<bool> = sqlx::query_scalar(TAKE_REQUEST)
                    .bind(crew)
                    .bind(requester.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if live != Some(true) {
                    tx.commit().await.map_err(db::db)?;
                    return Err(refused(Refusal::NotFound));
                }
                if !accept {
                    sqlx::query(HOLD)
                        .bind(crew)
                        .bind(requester.0)
                        .bind(OffsetDateTime::now_utc() + Duration::days(HOLD_DAYS))
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    tx.commit().await.map_err(db::db)?;
                    counted("refused_request");
                    return Ok(());
                }
                if role_of(&mut tx, requester).await?.is_some() {
                    return Err(refused(Refusal::AlreadyMember));
                }
                if !space(&mut tx, &row).await? {
                    return Err(refused(Refusal::Full));
                }
                sqlx::query(INSERT_MEMBER)
                    .bind(requester.0)
                    .bind(crew)
                    .bind(CrewRole::Member.as_str())
                    .bind(keys.entry.as_ref().map(|(seq, _)| *seq))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(DROP_INVITES_OF)
                    .bind(requester.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                material(&mut tx, self.store().keys(), &row, requester, keys).await?;
                bump(&mut tx, crew).await?;
                crew_chat::joined(&mut tx, &tags, crew, requester).await?;
                notify_crew(
                    &mut tx,
                    requester,
                    NotificationType::CrewJoined,
                    crew,
                    Some(actor),
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("accepted");
                Ok(())
            })
            .await
    }

    pub async fn leave(
        &self,
        crew: Uuid,
        user: UserId,
        entry: Option<(i64, Vec<u8>)>,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.leave", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                locked(&mut tx, crew).await?;
                match role_in(&mut tx, crew, user).await? {
                    None => return Err(refused(Refusal::NotMember)),
                    Some(CrewRole::Owner) => return Err(refused(Refusal::OwnerMustTransfer)),
                    Some(_) => {}
                }
                if let Some((seq, bytes)) = &entry {
                    append_entry(&mut tx, self.store().keys(), crew, *seq, bytes).await?;
                }
                drop_member(&mut tx, Some(&tags), crew, user, false).await?;
                tx.commit().await.map_err(db::db)?;
                counted("left");
                Ok(())
            })
            .await
    }

    pub async fn remove(
        &self,
        crew: Uuid,
        actor: UserId,
        member: UserId,
        entry: Option<(i64, Vec<u8>)>,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.remove", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                locked(&mut tx, crew).await?;
                let actor_role = role_in(&mut tx, crew, actor).await?;
                let member_role = role_in(&mut tx, crew, member).await?;
                let allowed = match (actor_role, member_role) {
                    (Some(CrewRole::Owner), Some(role)) => role != CrewRole::Owner,
                    (Some(CrewRole::Admin), Some(CrewRole::Member)) => true,
                    _ => false,
                };
                if member_role.is_none() {
                    return Err(refused(Refusal::NotMember));
                }
                if !allowed || actor == member {
                    return Err(refused(Refusal::Forbidden));
                }
                if let Some((seq, bytes)) = &entry {
                    append_entry(&mut tx, self.store().keys(), crew, *seq, bytes).await?;
                }
                drop_member(&mut tx, Some(&tags), crew, member, true).await?;
                notify_crew(
                    &mut tx,
                    member,
                    NotificationType::CrewRemoved,
                    crew,
                    Some(actor),
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("removed");
                Ok(())
            })
            .await
    }

    pub async fn set_role(
        &self,
        crew: Uuid,
        actor: UserId,
        member: UserId,
        role: CrewRole,
        entry: Option<(i64, Vec<u8>)>,
    ) -> StoreResult<()> {
        if role == CrewRole::Owner {
            return Err(InvalidValue("role").into());
        }
        self.store()
            .timed("crews.set_role", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await? != Some(CrewRole::Owner) || actor == member
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let current = role_in(&mut tx, crew, member)
                    .await?
                    .ok_or_else(|| refused(Refusal::NotMember))?;
                if current == role {
                    return Ok(());
                }
                if role == CrewRole::Admin {
                    let admins: i64 = sqlx::query_scalar(ADMINS)
                        .bind(crew)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    if admins >= ADMINS_MAX {
                        return Err(refused(Refusal::Full));
                    }
                }
                if let Some((seq, bytes)) = &entry {
                    append_entry(&mut tx, self.store().keys(), crew, *seq, bytes).await?;
                }
                sqlx::query(SET_ROLE)
                    .bind(member.0)
                    .bind(crew)
                    .bind(role.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                bump(&mut tx, crew).await?;
                crew_chat::changed(&mut tx, crew, false).await?;
                notify_crew(
                    &mut tx,
                    member,
                    NotificationType::CrewRole,
                    crew,
                    Some(actor),
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("role");
                Ok(())
            })
            .await
    }

    pub async fn transfer(
        &self,
        crew: Uuid,
        actor: UserId,
        member: UserId,
        entry: Option<(i64, Vec<u8>)>,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.transfer", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await? != Some(CrewRole::Owner) || actor == member
                {
                    return Err(refused(Refusal::Forbidden));
                }
                let current = role_in(&mut tx, crew, member)
                    .await?
                    .ok_or_else(|| refused(Refusal::NotMember))?;
                if current == CrewRole::Member {
                    let admins: i64 = sqlx::query_scalar(ADMINS)
                        .bind(crew)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    if admins >= ADMINS_MAX {
                        return Err(refused(Refusal::Full));
                    }
                }
                if let Some((seq, bytes)) = &entry {
                    append_entry(&mut tx, self.store().keys(), crew, *seq, bytes).await?;
                }
                for (user, role) in [(actor, CrewRole::Admin), (member, CrewRole::Owner)] {
                    sqlx::query(SET_ROLE)
                        .bind(user.0)
                        .bind(crew)
                        .bind(role.as_str())
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                }
                sqlx::query(SET_OWNER)
                    .bind(crew)
                    .bind(member.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                bump(&mut tx, crew).await?;
                crew_chat::changed(&mut tx, crew, false).await?;
                notify_crew(
                    &mut tx,
                    member,
                    NotificationType::CrewRole,
                    crew,
                    Some(actor),
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("transferred");
                Ok(())
            })
            .await
    }

    pub async fn delete(&self, crew: Uuid, actor: UserId) -> StoreResult<u64> {
        self.store()
            .timed("crews.delete", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                let row = locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await? != Some(CrewRole::Owner) {
                    return Err(refused(Refusal::Forbidden));
                }
                let pastes = dissolve(&mut tx, self.store().trace(), &row, TAG_HOLD_DAYS).await?;
                tx.commit().await.map_err(db::db)?;
                counted("deleted");
                Ok(pastes)
            })
            .await
    }

    pub async fn account(&self, user: UserId) -> StoreResult<AccountCrew> {
        self.store()
            .timed("crews.account", async {
                let mut conn = self.store().acquire().await?;
                let crew = match role_of(&mut conn, user).await? {
                    Some((crew_id, role)) => {
                        let tag: String =
                            sqlx::query_scalar("SELECT tag FROM crews WHERE crew_id = $1")
                                .bind(crew_id)
                                .fetch_one(&mut *conn)
                                .await
                                .map_err(db::db)?;
                        Some((crew_id, tag, role))
                    }
                    None => None,
                };
                let invites: Vec<(Uuid, String, Uuid, OffsetDateTime)> =
                    sqlx::query_as(ACCOUNT_INVITES)
                        .bind(user.0)
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?;
                let request: Option<(Uuid, String, OffsetDateTime)> =
                    sqlx::query_as(ACCOUNT_REQUEST)
                        .bind(user.0)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db::db)?;
                let enabled: Option<bool> = sqlx::query_scalar(INVITES_ON)
                    .bind(user.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(AccountCrew {
                    crew,
                    invites: invites
                        .into_iter()
                        .map(|(crew_id, tag, by, expires_at)| AccountInvite {
                            crew_id,
                            tag,
                            by: UserId(by),
                            expires_at,
                        })
                        .collect(),
                    request,
                    invites_enabled: enabled.unwrap_or(true),
                })
            })
            .await
    }

    pub async fn invites_closed(&self, users: &[UserId]) -> StoreResult<Vec<UserId>> {
        if users.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
        self.store()
            .timed("crews.invites_closed", async {
                let mut conn = self.store().acquire().await?;
                let closed: Vec<Uuid> = sqlx::query_scalar(INVITES_CLOSED)
                    .bind(&ids)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(closed.into_iter().map(UserId).collect())
            })
            .await
    }

    pub async fn set_invites(&self, user: UserId, enabled: bool) -> StoreResult<bool> {
        self.store()
            .timed("crews.set_invites", async {
                let mut conn = self.store().acquire().await?;
                let saved: Option<bool> = sqlx::query_scalar(PUT_INVITES_ON)
                    .bind(user.0)
                    .bind(enabled)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                saved.ok_or_else(|| refused(Refusal::NotFound))
            })
            .await
    }
}

impl CrewRow {
    pub(crate) fn state_active(&self) -> bool {
        self.state == CrewState::Active.as_str()
    }
}

impl Crew {
    pub fn visible(&self) -> bool {
        self.state == CrewState::Active
    }
}
