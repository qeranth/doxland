use std::collections::{HashMap, HashSet};

use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Keys;
use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::pastes::{NO_KEY_LOCK_BY_ID, fetch_row, gone_row};
use crate::rows::{CommentRow, PasteRow, comment_columns, seal_comment, unlock_comments};
use crate::social::blocks::{blocked_by, blocked_by_viewer, blockers_of};
use crate::social::mentions::{self, DAILY_MAX, NOTIFIED_PER_COMMENT};
use crate::social::notifications::{Notice, mentions_today, moderated_comment, notify};
use crate::social::reactions::{ReactionState, comment_states_on};
use crate::social::{NotificationType, NotifyEvent, SocialKeys, mark_dirty};
use crate::types::{
    Comment, CommentModAction, CommentStatus, ENCRYPTED_COMMENTS_MAX, InvalidValue, Keyset,
    ModActor, NewComment, Page, PageRequest, PasteId, PasteStatus, UserId, Username,
};
use crate::validate;

pub const THREAD_DEPTH_MAX: i16 = 3;

macro_rules! thread_columns {
    () => {
        concat!(comment_columns!(), ", c.parent_id, c.root_id, c.depth")
    };
}

pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    thread_columns!(),
    " FROM comments c WHERE c.id = $1"
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    thread_columns!(),
    " FROM comments c WHERE c.id = $1 FOR UPDATE"
);
pub(crate) const SHARE_BY_ID: &str = concat!(
    "SELECT ",
    thread_columns!(),
    " FROM comments c WHERE c.id = $1 FOR SHARE"
);
pub(crate) const LIST: &str = concat!(
    "SELECT ",
    thread_columns!(),
    " FROM comments c WHERE c.paste_id = $1 AND ($2 OR c.status = 'visible') \
     AND ($3::uuid IS NULL OR (coalesce(c.root_id, c.id), c.id) > ($3, $4::uuid)) \
     ORDER BY coalesce(c.root_id, c.id), c.id LIMIT $5"
);
pub(crate) const INSERT: &str = concat!(
    "INSERT INTO comments AS c (id, paste_id, author_id, author_name, body, ip_hash, envelope, \
     body_sealed, envelope_sealed, parent_id, root_id, depth) \
     VALUES ($1, $2, $3, $4, '', $5, NULL, $6, $7, $8, $9, $10) RETURNING ",
    thread_columns!()
);
pub(crate) const COUNT_CAPPED: &str =
    "SELECT count(*) FROM (SELECT 1 FROM comments WHERE paste_id = $1 LIMIT $2) AS c";
pub(crate) const SET_STATUS: &str = concat!(
    "UPDATE comments c SET status = $2, status_changed_at = now() WHERE c.id = $1 RETURNING ",
    thread_columns!()
);
pub(crate) const DELETE: &str = concat!(
    "DELETE FROM comments c WHERE c.id = $1 RETURNING ",
    thread_columns!()
);

#[derive(sqlx::FromRow)]
struct ThreadRow {
    #[sqlx(flatten)]
    comment: CommentRow,
    parent_id: Option<Uuid>,
    root_id: Option<Uuid>,
    depth: i16,
}

async fn opened(keys: &Keys, rows: Vec<ThreadRow>) -> StoreResult<Vec<Threaded>> {
    let mut comments = Vec::with_capacity(rows.len());
    let mut places = Vec::with_capacity(rows.len());
    for row in rows {
        if !(0..=THREAD_DEPTH_MAX).contains(&row.depth) {
            return Err(db::corrupt_row("comment depth"));
        }
        comments.push(row.comment);
        places.push((row.parent_id, row.root_id, row.depth));
    }
    unlock_comments(keys, &mut comments).await?;
    comments
        .into_iter()
        .zip(places)
        .map(|(comment, (parent_id, root_id, depth))| {
            Ok(Threaded {
                comment: comment.into_comment()?,
                parent_id,
                root_id,
                depth,
            })
        })
        .collect()
}

async fn opened_one(keys: &Keys, row: ThreadRow) -> StoreResult<Threaded> {
    opened(keys, vec![row])
        .await?
        .pop()
        .ok_or_else(|| db::corrupt_row("comment"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Threaded {
    pub comment: Comment,
    pub parent_id: Option<Uuid>,
    pub root_id: Option<Uuid>,
    pub depth: i16,
}

impl Threaded {
    fn thread_root(&self) -> Uuid {
        self.root_id.unwrap_or(self.comment.id)
    }

    fn keyset(&self) -> Keyset {
        Keyset {
            at: self.comment.created_at,
            id: format!(
                "{}{}",
                self.thread_root().simple(),
                self.comment.id.simple()
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentView {
    pub threaded: Threaded,
    pub mentions: Vec<Username>,
    pub reactions: ReactionState,
    pub blocked: bool,
}

fn thread_after(page: &PageRequest) -> StoreResult<(Option<Uuid>, Option<Uuid>)> {
    let Some(keyset) = &page.after else {
        return Ok((None, None));
    };
    let invalid = InvalidValue("cursor");
    if keyset.id.len() != 64 {
        return Err(StoreError::Invalid(invalid));
    }
    let root = Uuid::try_parse(&keyset.id[..32]).map_err(|_| invalid)?;
    let id = Uuid::try_parse(&keyset.id[32..]).map_err(|_| invalid)?;
    if root.simple().to_string() != keyset.id[..32] || id.simple().to_string() != keyset.id[32..] {
        return Err(StoreError::Invalid(invalid));
    }
    Ok((Some(root), Some(id)))
}

async fn adjust_count(conn: &mut PgConnection, paste_id: &str, delta: i32) -> StoreResult<()> {
    let adjusted = sqlx::query(
        "UPDATE pastes SET comment_count = comment_count + $2 \
         WHERE id = $1 AND comment_count + $2 >= 0",
    )
    .bind(paste_id)
    .bind(delta)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    if adjusted.rows_affected() == 0 {
        tracing::warn!(
            code = "counter_drift",
            counter = "comment_count",
            delta,
            "comment count would have gone negative and was left for reconciliation"
        );
    }
    Ok(())
}

async fn paste_of(conn: &mut PgConnection, id: Uuid) -> StoreResult<PasteId> {
    let paste_id: Option<String> =
        sqlx::query_scalar("SELECT paste_id FROM comments WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
    let paste_id = paste_id.ok_or(StoreError::NotFound)?;
    PasteId::parse(&paste_id).map_err(|_| db::corrupt_row("paste id"))
}

async fn fetch_threaded(
    keys: &Keys,
    conn: &mut PgConnection,
    sql: &'static str,
    id: Uuid,
) -> StoreResult<Option<Threaded>> {
    let row: Option<ThreadRow> = sqlx::query_as(sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match row {
        Some(row) => Ok(Some(opened_one(keys, row).await?)),
        None => Ok(None),
    }
}

fn v2_envelope_id(row: &PasteRow) -> StoreResult<Option<String>> {
    let Some(value) = row.opened_e2e()? else {
        return Ok(None);
    };
    let Some(e2e) = value.as_object() else {
        return Ok(None);
    };
    if e2e.get("v").and_then(serde_json::Value::as_u64) != Some(2) {
        return Ok(None);
    }
    Ok(e2e
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned))
}

fn public_class(row: &PasteRow) -> bool {
    row.public() && row.purpose.is_none() && !row.encrypted && !row.ephemeral()
}

async fn check_envelope(
    conn: &mut PgConnection,
    row: &PasteRow,
    comment: &NewComment,
) -> StoreResult<()> {
    let current = if row.encrypted {
        v2_envelope_id(row)?
    } else {
        None
    };
    let Some(envelope) = &comment.envelope else {
        let protected = row.purpose.is_none() && !public_class(row);
        return if current.is_some() || protected {
            Err(StoreError::Invalid(InvalidValue("body")))
        } else {
            Ok(())
        };
    };
    validate::comment_envelope(&envelope.armored)?;
    validate::envelope_id(&envelope.revision_id)?;
    if !comment.body.is_empty() {
        return Err(StoreError::Invalid(InvalidValue("body")));
    }
    let Some(current) = current else {
        return Err(StoreError::Invalid(InvalidValue("envelope")));
    };
    if current != envelope.revision_id {
        return Err(StoreError::Conflict("envelope_revision"));
    }
    let existing: i64 = sqlx::query_scalar(COUNT_CAPPED)
        .bind(row.id.as_str())
        .bind(ENCRYPTED_COMMENTS_MAX)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if existing >= ENCRYPTED_COMMENTS_MAX {
        return Err(StoreError::LimitExceeded("comments"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    parent_id: Option<Uuid>,
    root_id: Option<Uuid>,
    depth: i16,
    replied_to: Option<UserId>,
}

const TOP_LEVEL: Place = Place {
    parent_id: None,
    root_id: None,
    depth: 0,
    replied_to: None,
};

fn invalid_parent() -> StoreError {
    StoreError::Field {
        field: "parent_id",
        code: "invalid",
    }
}

async fn place_under(
    keys: &Keys,
    conn: &mut PgConnection,
    paste_id: &PasteId,
    parent_id: Uuid,
) -> StoreResult<Place> {
    let parent = fetch_threaded(keys, conn, SHARE_BY_ID, parent_id)
        .await?
        .ok_or_else(invalid_parent)?;
    if parent.comment.paste_id != *paste_id || parent.comment.status != CommentStatus::Visible {
        return Err(invalid_parent());
    }
    let replied_to = Some(parent.comment.author_id);
    if parent.depth >= THREAD_DEPTH_MAX {
        return Ok(Place {
            parent_id: parent.parent_id,
            root_id: parent.root_id,
            depth: THREAD_DEPTH_MAX,
            replied_to,
        });
    }
    Ok(Place {
        parent_id: Some(parent.comment.id),
        root_id: Some(parent.root_id.unwrap_or(parent.comment.id)),
        depth: parent.depth + 1,
        replied_to,
    })
}

async fn insert(
    keys: &Keys,
    conn: &mut PgConnection,
    comment: &NewComment,
    body: &str,
    place: Place,
) -> StoreResult<Threaded> {
    let id = Uuid::now_v7();
    let sealed = seal_comment(
        keys,
        conn,
        comment.paste_id.as_str(),
        id,
        body,
        comment
            .envelope
            .as_ref()
            .map(|envelope| envelope.armored.as_str()),
    )
    .await?;
    let row: ThreadRow = sqlx::query_as(INSERT)
        .bind(id)
        .bind(comment.paste_id.as_str())
        .bind(comment.author.id.0)
        .bind(comment.author.name.as_str())
        .bind(comment.ip_hash.map(|hash| hash.0))
        .bind(sealed.body)
        .bind(sealed.envelope)
        .bind(place.parent_id)
        .bind(place.root_id)
        .bind(place.depth)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    opened_one(keys, row).await
}

async fn open_paste(
    keys: &Keys,
    conn: &mut PgConnection,
    comment: &NewComment,
) -> StoreResult<PasteRow> {
    let mut row = fetch_row(conn, NO_KEY_LOCK_BY_ID, &comment.paste_id).await?;
    crate::rows::unlock(keys, std::slice::from_mut(&mut row)).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    let allowed = row.stored_status()? == PasteStatus::Active
        && row.visibility != "private"
        && !row.ephemeral()
        && row.consumed_at.is_none()
        && row.comments_enabled;
    if !allowed {
        return Err(StoreError::Conflict("comments_disabled"));
    }
    check_envelope(conn, &row, comment).await?;
    Ok(row)
}

fn body_of(comment: &NewComment) -> StoreResult<&str> {
    if comment.envelope.is_some() {
        Ok("")
    } else {
        Ok(validate::comment_body(&comment.body)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedComment {
    pub threaded: Threaded,
    pub mentions: Vec<Username>,
}

struct Delivery<'a> {
    keys: &'a SocialKeys,
    author: UserId,
    paste: &'a PasteRow,
    comment: &'a Threaded,
    place: Place,
}

async fn deliver(conn: &mut PgConnection, d: Delivery<'_>) -> StoreResult<Vec<Username>> {
    let owner = d.paste.owner_id.map(UserId);
    let mut told: HashSet<UserId> = HashSet::new();
    let (kind, recipient) = match d.place.replied_to {
        Some(parent_author) => (NotificationType::Reply, Some(parent_author)),
        None => (NotificationType::Comment, owner),
    };
    if let Some(recipient) = recipient.filter(|r| *r != d.author)
        && !blocked_by(conn, d.keys, recipient, d.author).await?
    {
        let mut notice = Notice::new(recipient, kind);
        notice.actor = Some(d.author);
        notice.paste_id = Some(d.paste.id.clone());
        notice.comment_id = Some(d.comment.comment.id);
        notify(conn, notice).await?;
        told.insert(recipient);
    }
    let mut touched: Vec<UserId> = owner.into_iter().collect();
    touched.push(d.author);
    mark_dirty(conn, &touched).await?;
    if !public_class(d.paste) || d.comment.comment.body.is_empty() {
        return Ok(Vec::new());
    }
    let resolved = mentions::resolve(conn, &mentions::parse(&d.comment.comment.body)).await?;
    let first: Vec<UserId> = resolved
        .iter()
        .map(|(user, _)| *user)
        .take(NOTIFIED_PER_COMMENT)
        .filter(|user| *user != d.author && !told.contains(user))
        .collect();
    let blockers = blockers_of(conn, d.keys, &first, d.author).await?;
    let mut budget = DAILY_MAX - mentions_today(conn, d.author).await?;
    for user in first.into_iter().filter(|user| !blockers.contains(user)) {
        if budget <= 0 {
            break;
        }
        let mut notice = Notice::new(user, NotificationType::Mention);
        notice.actor = Some(d.author);
        notice.paste_id = Some(d.paste.id.clone());
        notice.comment_id = Some(d.comment.comment.id);
        if notify(conn, notice).await?.is_some() {
            budget -= 1;
        }
    }
    Ok(resolved.into_iter().map(|(_, name)| name).collect())
}

async fn mentions_of(
    conn: &mut PgConnection,
    rows: &[Threaded],
) -> StoreResult<HashMap<Uuid, Vec<Username>>> {
    let parsed: Vec<(Uuid, Vec<String>)> = rows
        .iter()
        .filter(|row| {
            row.comment.envelope.is_none() && row.comment.status == CommentStatus::Visible
        })
        .map(|row| (row.comment.id, mentions::parse(&row.comment.body)))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    let mut all: Vec<String> = parsed.iter().flat_map(|(_, names)| names.clone()).collect();
    all.sort();
    all.dedup();
    let known: HashMap<String, Username> = mentions::resolve(conn, &all)
        .await?
        .into_iter()
        .map(|(_, name)| (name.as_str().to_owned(), name))
        .collect();
    Ok(parsed
        .into_iter()
        .map(|(id, names)| {
            let found = names
                .iter()
                .filter_map(|name| known.get(name).cloned())
                .collect();
            (id, found)
        })
        .collect())
}

impl Store {
    pub async fn post_comment(
        &self,
        keys: &SocialKeys,
        comment: &NewComment,
        parent_id: Option<Uuid>,
    ) -> StoreResult<PostedComment> {
        self.timed("post_comment", async {
            let body = body_of(comment)?;
            let mut tx = self.begin().await?;
            let paste = open_paste(&self.keys, &mut tx, comment).await?;
            let author = comment.author.id;
            if let Some(owner) = paste.owner_id.map(UserId)
                && blocked_by(&mut tx, keys, owner, author).await?
            {
                return Err(StoreError::Refused("blocked"));
            }
            let place = match parent_id {
                Some(parent) => {
                    place_under(self.keys(), &mut tx, &comment.paste_id, parent).await?
                }
                None => TOP_LEVEL,
            };
            if let Some(parent_author) = place.replied_to
                && blocked_by(&mut tx, keys, parent_author, author).await?
            {
                return Err(StoreError::Refused("blocked"));
            }
            let threaded = insert(self.keys(), &mut tx, comment, body, place).await?;
            adjust_count(&mut tx, comment.paste_id.as_str(), 1).await?;
            let mentions = deliver(
                &mut tx,
                Delivery {
                    keys,
                    author,
                    paste: &paste,
                    comment: &threaded,
                    place,
                },
            )
            .await?;
            tx.commit().await.map_err(db::db)?;
            Ok(PostedComment { threaded, mentions })
        })
        .await
    }

    pub async fn get_threaded_comment(&self, id: Uuid) -> StoreResult<Threaded> {
        self.timed("get_threaded_comment", async {
            let mut conn = self.acquire().await?;
            fetch_threaded(self.keys(), &mut conn, SELECT_BY_ID, id)
                .await?
                .ok_or(StoreError::NotFound)
        })
        .await
    }

    pub async fn comment_thread(
        &self,
        keys: Option<&SocialKeys>,
        paste_id: &PasteId,
        include_hidden: bool,
        viewer: Option<UserId>,
        page: &PageRequest,
    ) -> StoreResult<Page<CommentView>> {
        self.timed("comment_thread", async {
            let limit = db::limit(page.limit);
            let (root, after) = thread_after(page)?;
            let mut conn = self.acquire().await?;
            let rows: Vec<ThreadRow> = sqlx::query_as(LIST)
                .bind(paste_id.as_str())
                .bind(include_hidden)
                .bind(root)
                .bind(after)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let threaded = opened(self.keys(), rows).await?;
            let page = db::page(threaded, limit, Threaded::keyset);
            let ids: Vec<Uuid> = page.items.iter().map(|t| t.comment.id).collect();
            let authors: Vec<UserId> = page.items.iter().map(|t| t.comment.author_id).collect();
            let mut mentions = mentions_of(&mut conn, &page.items).await?;
            let viewer = viewer.zip(keys);
            let mut reactions = comment_states_on(&mut conn, viewer, &ids).await?;
            let blocked = match viewer {
                Some((viewer, keys)) => {
                    blocked_by_viewer(&mut conn, keys, viewer, &authors).await?
                }
                None => HashSet::new(),
            };
            let items = page
                .items
                .into_iter()
                .map(|threaded| {
                    let id = threaded.comment.id;
                    CommentView {
                        blocked: blocked.contains(&threaded.comment.author_id),
                        mentions: mentions.remove(&id).unwrap_or_default(),
                        reactions: reactions.remove(&id).unwrap_or_default(),
                        threaded,
                    }
                })
                .collect();
            Ok(Page {
                items,
                next: page.next,
            })
        })
        .await
    }
}

pub(crate) async fn add(store: &Store, comment: &NewComment) -> StoreResult<Comment> {
    let body = body_of(comment)?;
    let mut tx = store.begin().await?;
    open_paste(store.keys(), &mut tx, comment).await?;
    let threaded = insert(store.keys(), &mut tx, comment, body, TOP_LEVEL).await?;
    adjust_count(&mut tx, comment.paste_id.as_str(), 1).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(threaded.comment)
}

pub(crate) async fn get(store: &Store, id: Uuid) -> StoreResult<Comment> {
    Ok(store.get_threaded_comment(id).await?.comment)
}

pub(crate) async fn list(
    store: &Store,
    paste_id: &PasteId,
    include_hidden: bool,
    page: &PageRequest,
) -> StoreResult<Page<Comment>> {
    let limit = db::limit(page.limit);
    let (root, after) = thread_after(page)?;
    let mut conn = store.acquire().await?;
    let rows: Vec<ThreadRow> = sqlx::query_as(LIST)
        .bind(paste_id.as_str())
        .bind(include_hidden)
        .bind(root)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let threaded = opened(store.keys(), rows).await?;
    let page = db::page(threaded, limit, Threaded::keyset);
    Ok(Page {
        items: page.items.into_iter().map(|t| t.comment).collect(),
        next: page.next,
    })
}

pub(crate) async fn delete_own(store: &Store, id: Uuid, author: UserId) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let paste_id = paste_of(&mut tx, id).await?;
    fetch_row(&mut tx, NO_KEY_LOCK_BY_ID, &paste_id).await?;
    let comment = fetch_threaded(store.keys(), &mut tx, LOCK_BY_ID, id)
        .await?
        .ok_or(StoreError::NotFound)?
        .comment;
    if comment.author_id != author {
        return Err(StoreError::NotFound);
    }
    sqlx::query("DELETE FROM comments WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    if comment.status == CommentStatus::Visible {
        adjust_count(&mut tx, paste_id.as_str(), -1).await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn moderate(
    store: &Store,
    id: Uuid,
    action: CommentModAction,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<Comment> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let paste_id = paste_of(&mut tx, id).await?;
    fetch_row(&mut tx, NO_KEY_LOCK_BY_ID, &paste_id).await?;
    let current = fetch_threaded(store.keys(), &mut tx, LOCK_BY_ID, id)
        .await?
        .ok_or(StoreError::NotFound)?
        .comment;
    let (sql, status, delta, name, event) = match (action, current.status) {
        (CommentModAction::Hide, CommentStatus::Visible) => (
            SET_STATUS,
            Some(CommentStatus::Hidden),
            -1,
            "comment.hide",
            NotifyEvent::Hidden,
        ),
        (CommentModAction::Restore, CommentStatus::Hidden) => (
            SET_STATUS,
            Some(CommentStatus::Visible),
            1,
            "comment.restore",
            NotifyEvent::Restored,
        ),
        (CommentModAction::Delete, status) => (
            DELETE,
            None,
            if status == CommentStatus::Visible {
                -1
            } else {
                0
            },
            "comment.delete",
            NotifyEvent::Removed,
        ),
        _ => return Err(StoreError::Conflict("invalid_transition")),
    };
    let query = sqlx::query_as::<_, ThreadRow>(sql).bind(id);
    let query = match status {
        Some(status) => query.bind(status.as_str()),
        None => query,
    };
    let row: ThreadRow = query.fetch_one(&mut *tx).await.map_err(db::db)?;
    let result = opened_one(store.keys(), row).await?.comment;
    if delta != 0 {
        adjust_count(&mut tx, paste_id.as_str(), delta).await?;
    }
    let kept = (event != NotifyEvent::Removed).then_some(id);
    moderated_comment(&mut tx, current.author_id, paste_id.as_str(), kept, event).await?;
    let target = id.hyphenated().to_string();
    audit::append(
            &store.keys,
            &mut tx,
            actor,
            Entry {
                action: name,
                target_type: "comment",
                target_id: &target,
                reason,
                details: json!({"paste_id": paste_id.as_str(), "author_id": current.author_id.0.hyphenated().to_string()}),
            },
        )
        .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    #[test]
    fn thread_cursors_carry_root_and_id_and_refuse_anything_else() {
        let root = Uuid::now_v7();
        let id = Uuid::now_v7();
        let keyset = Keyset {
            at: OffsetDateTime::now_utc(),
            id: format!("{}{}", root.simple(), id.simple()),
        };
        let page = PageRequest {
            after: Some(keyset),
            limit: 10,
        };
        assert_eq!(thread_after(&page).unwrap(), (Some(root), Some(id)));
        for bad in [
            format!("{}", root.simple()),
            format!("{}{}", root.hyphenated(), id.simple()),
            format!("{}{}", root.simple(), id.simple()).to_uppercase(),
            format!("{}{}x", root.simple(), id.simple()),
        ] {
            let page = PageRequest {
                after: Some(Keyset {
                    at: OffsetDateTime::now_utc(),
                    id: bad.clone(),
                }),
                limit: 10,
            };
            assert!(thread_after(&page).is_err(), "{bad}");
        }
        assert_eq!(
            thread_after(&PageRequest {
                after: None,
                limit: 1
            })
            .unwrap(),
            (None, None)
        );
    }
}
