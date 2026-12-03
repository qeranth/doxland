use std::collections::{HashMap, HashSet};

use sqlx::PgConnection;
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::blocks::blocked_by;
use crate::social::notifications::{Notice, notify};
use crate::social::{
    NotificationType, ReactionCode, SocialKeys, TagTarget, active_user, mark_dirty, public_paste,
    qualified_user,
};
use crate::types::{InvalidValue, PasteId, Rank, UserId};

pub const COUNTS_LOOKUP_MAX: usize = 200;

pub(crate) const PASTE_TARGET: &str = concat!(
    "SELECT p.owner_id, p.status, (",
    public_paste!("p"),
    ") AS public_class, (p.expires_at IS NOT NULL AND p.expires_at <= now()) \
     OR p.consumed_at IS NOT NULL AS gone FROM pastes p WHERE p.id = $1 FOR SHARE"
);
pub(crate) const COMMENT_PASTE: &str = "SELECT paste_id FROM comments WHERE id = $1";
pub(crate) const COMMENT_TARGET: &str =
    "SELECT author_id, status, paste_id FROM comments WHERE id = $1 FOR SHARE";
pub(crate) const PASTE_MINE: &str =
    "SELECT reaction FROM paste_reactions WHERE paste_id = $1 AND reactor_tag = ANY($2)";
pub(crate) const COMMENT_MINE: &str =
    "SELECT reaction FROM comment_reactions WHERE comment_id = $1 AND reactor_tag = ANY($2)";
pub(crate) const PASTE_INSERT: &str = "INSERT INTO paste_reactions (paste_id, reaction, reactor_tag, \
     author_tag, weight, tag_v) VALUES ($1, $2, $3, $4, round($5::float8::numeric, 4), $6) \
     ON CONFLICT DO NOTHING";
pub(crate) const COMMENT_INSERT: &str = "INSERT INTO comment_reactions (comment_id, paste_id, reaction, \
     reactor_tag, author_tag, weight, tag_v) VALUES ($1, $2, $3, $4, $5, \
     round($6::float8::numeric, 4), $7) ON CONFLICT DO NOTHING";
pub(crate) const PASTE_DELETE: &str =
    "DELETE FROM paste_reactions WHERE paste_id = $1 AND reaction = $2 AND reactor_tag = ANY($3)";
pub(crate) const COMMENT_DELETE: &str = "DELETE FROM comment_reactions WHERE comment_id = $1 \
     AND reaction = $2 AND reactor_tag = ANY($3)";
pub(crate) const PASTE_COUNTS: &str = "SELECT paste_id, reaction, count(*) FROM paste_reactions \
     WHERE paste_id = ANY($1) GROUP BY paste_id, reaction";
pub(crate) const COMMENT_COUNTS: &str = "SELECT comment_id, reaction, count(*) FROM comment_reactions \
     WHERE comment_id = ANY($1) GROUP BY comment_id, reaction";
pub(crate) const COMMENT_TAGS: &str = "SELECT comment_id, reaction, reactor_tag FROM comment_reactions \
     WHERE comment_id = ANY($1) AND reactor_tag = ANY($2)";
pub(crate) const RING: &str = "SELECT count(DISTINCT paste_id) FROM paste_reactions \
     WHERE author_tag = ANY($1) AND created_at > now() - interval '30 days' AND paste_id <> $2";
pub(crate) const RECIPROCAL: &str = "SELECT count(DISTINCT paste_id) FROM paste_reactions \
     WHERE author_tag = ANY($1) AND created_at > now() - interval '30 days'";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReactionTarget {
    Paste(PasteId),
    Comment(Uuid),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts(Vec<(ReactionCode, i64)>);

impl Counts {
    fn add(&mut self, code: ReactionCode, count: i64) {
        if count > 0 {
            self.0.push((code, count));
            self.0.sort_by_key(|(code, _)| *code);
        }
    }

    pub fn items(&self) -> &[(ReactionCode, i64)] {
        &self.0
    }

    pub fn total(&self) -> i64 {
        self.0.iter().map(|(_, n)| n).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReactionState {
    pub counts: Counts,
    pub mine: Vec<ReactionCode>,
}

fn tags(keys: &SocialKeys, target: TagTarget<'_>, user: UserId) -> Vec<Vec<u8>> {
    keys.all()
        .iter()
        .map(|k| k.reactor(target, user).to_vec())
        .collect()
}

fn author_tags(keys: &SocialKeys, reactor: UserId, author: UserId) -> Vec<Vec<u8>> {
    keys.all()
        .iter()
        .map(|k| k.reactor_author(reactor, author).to_vec())
        .collect()
}

pub(crate) fn weight(qualified: bool, ring: i64, reciprocal: i64) -> f64 {
    if !qualified {
        return 0.0;
    }
    let rho = if reciprocal >= 3 { 0.5 } else { 1.0 };
    let c = f64::from(u32::try_from(ring.max(0)).unwrap_or(u32::MAX));
    let raw = rho / (1.0 + c);
    (raw * 10_000.0).round() / 10_000.0
}

async fn paste_weight(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    paste_id: &str,
    user: UserId,
    author: UserId,
) -> StoreResult<f64> {
    let qualified = qualified_user(conn, user).await?;
    if !qualified {
        return Ok(0.0);
    }
    let ring: i64 = sqlx::query_scalar(RING)
        .bind(author_tags(keys, user, author))
        .bind(paste_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let reciprocal: i64 = sqlx::query_scalar(RECIPROCAL)
        .bind(author_tags(keys, author, user))
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(weight(true, ring, reciprocal))
}

struct Resolved {
    paste_id: String,
    author: Option<UserId>,
}

async fn resolve_paste(conn: &mut PgConnection, id: &PasteId) -> StoreResult<Resolved> {
    let row: Option<(Option<Uuid>, String, bool, bool)> = sqlx::query_as(PASTE_TARGET)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((owner, status, public_class, gone)) = row else {
        return Err(StoreError::NotFound);
    };
    if status != "active" || gone {
        return Err(StoreError::NotFound);
    }
    if !public_class {
        return Err(StoreError::Conflict("reactions_closed"));
    }
    Ok(Resolved {
        paste_id: id.as_str().to_owned(),
        author: owner.map(UserId),
    })
}

async fn resolve_comment(conn: &mut PgConnection, id: Uuid) -> StoreResult<Resolved> {
    let paste: Option<String> = sqlx::query_scalar(COMMENT_PASTE)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let paste = paste.ok_or(StoreError::NotFound)?;
    let paste = PasteId::parse(&paste).map_err(|_| db::corrupt_row("paste id"))?;
    resolve_paste(conn, &paste).await?;
    let row: Option<(Uuid, String, String)> = sqlx::query_as(COMMENT_TARGET)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((author, status, paste_id)) = row else {
        return Err(StoreError::NotFound);
    };
    if status != "visible" || paste_id != paste.as_str() {
        return Err(StoreError::NotFound);
    }
    Ok(Resolved {
        paste_id,
        author: Some(UserId(author)),
    })
}

async fn mine_on(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    target: &ReactionTarget,
    user: UserId,
) -> StoreResult<Vec<ReactionCode>> {
    let rows: Vec<String> = match target {
        ReactionTarget::Paste(id) => {
            sqlx::query_scalar(PASTE_MINE)
                .bind(id.as_str())
                .bind(tags(keys, TagTarget::Paste(id), user))
                .fetch_all(&mut *conn)
                .await
        }
        ReactionTarget::Comment(id) => {
            sqlx::query_scalar(COMMENT_MINE)
                .bind(id)
                .bind(tags(keys, TagTarget::Comment(*id), user))
                .fetch_all(&mut *conn)
                .await
        }
    }
    .map_err(db::db)?;
    ReactionCode::parse_all(&rows)
}

pub(crate) async fn paste_counts_on(
    conn: &mut PgConnection,
    ids: &[&str],
) -> StoreResult<HashMap<String, Counts>> {
    let mut out: HashMap<String, Counts> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let rows: Vec<(String, String, i64)> = sqlx::query_as(PASTE_COUNTS)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (id, code, count) in rows {
        let code = ReactionCode::parse(&code).map_err(|_| db::corrupt_row("reaction"))?;
        out.entry(id).or_default().add(code, count);
    }
    Ok(out)
}

pub(crate) async fn comment_states_on(
    conn: &mut PgConnection,
    viewer: Option<(UserId, &SocialKeys)>,
    ids: &[Uuid],
) -> StoreResult<HashMap<Uuid, ReactionState>> {
    let mut out: HashMap<Uuid, ReactionState> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let rows: Vec<(Uuid, String, i64)> = sqlx::query_as(COMMENT_COUNTS)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (id, code, count) in rows {
        let code = ReactionCode::parse(&code).map_err(|_| db::corrupt_row("reaction"))?;
        out.entry(id).or_default().counts.add(code, count);
    }
    if let Some((viewer, keys)) = viewer {
        let mut wanted: HashSet<(Uuid, Vec<u8>)> = HashSet::new();
        for id in ids {
            for tag in tags(keys, TagTarget::Comment(*id), viewer) {
                wanted.insert((*id, tag));
            }
        }
        let all: Vec<Vec<u8>> = wanted.iter().map(|(_, tag)| tag.clone()).collect();
        let found: Vec<(Uuid, String, Vec<u8>)> = sqlx::query_as(COMMENT_TAGS)
            .bind(ids)
            .bind(&all)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        for (id, code, tag) in found {
            if wanted.contains(&(id, tag)) {
                let code = ReactionCode::parse(&code).map_err(|_| db::corrupt_row("reaction"))?;
                let state = out.entry(id).or_default();
                if !state.mine.contains(&code) {
                    state.mine.push(code);
                    state.mine.sort();
                }
            }
        }
    }
    Ok(out)
}

async fn state_on(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    target: &ReactionTarget,
    viewer: Option<UserId>,
) -> StoreResult<ReactionState> {
    match target {
        ReactionTarget::Paste(id) => {
            let mut counts = paste_counts_on(conn, &[id.as_str()]).await?;
            let mine = match viewer {
                Some(user) => mine_on(conn, keys, target, user).await?,
                None => Vec::new(),
            };
            Ok(ReactionState {
                counts: counts.remove(id.as_str()).unwrap_or_default(),
                mine,
            })
        }
        ReactionTarget::Comment(id) => {
            Ok(
                comment_states_on(conn, viewer.map(|viewer| (viewer, keys)), &[*id])
                    .await?
                    .remove(id)
                    .unwrap_or_default(),
            )
        }
    }
}

async fn notify_author(
    conn: &mut PgConnection,
    target: &ReactionTarget,
    resolved: &Resolved,
    author: UserId,
    actor: UserId,
    code: ReactionCode,
    reacted_before: bool,
) -> StoreResult<()> {
    let mut notice = Notice::new(author, NotificationType::Reaction);
    notice.actor = Some(actor);
    notice.repeat_actor = reacted_before;
    notice.paste_id = Some(resolved.paste_id.clone());
    notice.codes = Some(vec![code]);
    notice.group = Some(match target {
        ReactionTarget::Paste(id) => format!("reaction:{}", id.as_str()),
        ReactionTarget::Comment(id) => {
            notice.comment_id = Some(*id);
            format!("comment_reaction:{}", id.hyphenated())
        }
    });
    notify(conn, notice).await?;
    Ok(())
}

async fn add(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    target: &ReactionTarget,
    resolved: &Resolved,
    user: UserId,
    code: ReactionCode,
    reacted_before: bool,
) -> StoreResult<bool> {
    let current = keys.current();
    let tag_v = current.tag_v();
    let author_tag = resolved
        .author
        .map(|author| current.reactor_author(user, author).to_vec());
    let weight = match resolved.author {
        Some(author) => paste_weight(conn, keys, &resolved.paste_id, user, author).await?,
        None => weight(qualified_user(conn, user).await?, 0, 0),
    };
    let added = match target {
        ReactionTarget::Paste(id) => {
            sqlx::query(PASTE_INSERT)
                .bind(id.as_str())
                .bind(code.as_str())
                .bind(current.reactor(TagTarget::Paste(id), user).as_slice())
                .bind(author_tag.as_deref())
                .bind(weight)
                .bind(tag_v)
                .execute(&mut *conn)
                .await
        }
        ReactionTarget::Comment(id) => {
            sqlx::query(COMMENT_INSERT)
                .bind(id)
                .bind(&resolved.paste_id)
                .bind(code.as_str())
                .bind(current.reactor(TagTarget::Comment(*id), user).as_slice())
                .bind(author_tag.as_deref())
                .bind(weight)
                .bind(tag_v)
                .execute(&mut *conn)
                .await
        }
    }
    .map_err(db::db)?
    .rows_affected()
        == 1;
    if let Some(author) = resolved.author.filter(|_| added) {
        notify_author(conn, target, resolved, author, user, code, reacted_before).await?;
        mark_dirty(conn, &[author]).await?;
    }
    Ok(added)
}

impl Store {
    pub async fn react(
        &self,
        keys: &SocialKeys,
        user: UserId,
        rank: Rank,
        target: &ReactionTarget,
        code: ReactionCode,
        on: bool,
    ) -> StoreResult<ReactionState> {
        self.timed("react", async {
            let mut tx = self.begin().await?;
            let resolved = match target {
                ReactionTarget::Paste(id) => resolve_paste(&mut tx, id).await?,
                ReactionTarget::Comment(id) => resolve_comment(&mut tx, *id).await?,
            };
            if resolved.author == Some(user) {
                return Err(StoreError::Refused("own_content"));
            }
            let mine = match target {
                ReactionTarget::Paste(id) => tags(keys, TagTarget::Paste(id), user),
                ReactionTarget::Comment(id) => tags(keys, TagTarget::Comment(*id), user),
            };
            if !on {
                match target {
                    ReactionTarget::Paste(id) => {
                        sqlx::query(PASTE_DELETE)
                            .bind(id.as_str())
                            .bind(code.as_str())
                            .bind(&mine)
                            .execute(&mut *tx)
                            .await
                    }
                    ReactionTarget::Comment(id) => {
                        sqlx::query(COMMENT_DELETE)
                            .bind(id)
                            .bind(code.as_str())
                            .bind(&mine)
                            .execute(&mut *tx)
                            .await
                    }
                }
                .map_err(db::db)?;
                let state = state_on(&mut tx, keys, target, Some(user)).await?;
                tx.commit().await.map_err(db::db)?;
                record("off", target);
                return Ok(state);
            }
            if code.premium() && rank == Rank::None {
                return Err(StoreError::Refused("rank_required"));
            }
            if !active_user(&mut tx, user).await? {
                return Err(StoreError::Refused("banned"));
            }
            if let Some(author) = resolved.author
                && blocked_by(&mut tx, keys, author, user).await?
            {
                return Err(StoreError::Refused("blocked"));
            }
            let earlier = mine_on(&mut tx, keys, target, user).await?;
            let added = !earlier.contains(&code)
                && add(
                    &mut tx,
                    keys,
                    target,
                    &resolved,
                    user,
                    code,
                    !earlier.is_empty(),
                )
                .await?;
            let state = state_on(&mut tx, keys, target, Some(user)).await?;
            tx.commit().await.map_err(db::db)?;
            record(if added { "on" } else { "unchanged" }, target);
            Ok(state)
        })
        .await
    }

    pub async fn reactions(
        &self,
        keys: &SocialKeys,
        target: &ReactionTarget,
        viewer: Option<UserId>,
    ) -> StoreResult<ReactionState> {
        self.timed("reactions", async {
            let mut conn = self.acquire().await?;
            state_on(&mut conn, keys, target, viewer).await
        })
        .await
    }

    pub async fn reaction_counts(&self, ids: &[PasteId]) -> StoreResult<HashMap<PasteId, Counts>> {
        self.timed("reaction_counts", async {
            if ids.len() > COUNTS_LOOKUP_MAX {
                return Err(StoreError::Invalid(InvalidValue("paste_ids")));
            }
            let wanted: Vec<&str> = ids.iter().map(PasteId::as_str).collect();
            let mut conn = self.acquire().await?;
            let mut found = paste_counts_on(&mut conn, &wanted).await?;
            Ok(ids
                .iter()
                .map(|id| (id.clone(), found.remove(id.as_str()).unwrap_or_default()))
                .collect())
        })
        .await
    }
}

fn record(result: &'static str, target: &ReactionTarget) {
    let target = match target {
        ReactionTarget::Paste(_) => "paste",
        ReactionTarget::Comment(_) => "comment",
    };
    metrics::counter!("doxland_core_reactions_total", "target" => target, "result" => result)
        .increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_dampen_rings_and_reciprocity() {
        assert!((weight(false, 0, 0)).abs() < f64::EPSILON);
        assert!((weight(true, 0, 0) - 1.0).abs() < f64::EPSILON);
        assert!((weight(true, 1, 0) - 0.5).abs() < f64::EPSILON);
        assert!((weight(true, 2, 0) - 0.3333).abs() < f64::EPSILON);
        assert!((weight(true, 0, 3) - 0.5).abs() < f64::EPSILON);
        assert!((weight(true, 0, 2) - 1.0).abs() < f64::EPSILON);
        assert!((weight(true, 3, 5) - 0.125).abs() < f64::EPSILON);
        assert!(weight(true, i64::MAX, 9) >= 0.0);
    }

    #[test]
    fn counts_keep_table_order_and_skip_zero() {
        let mut counts = Counts::default();
        counts.add(ReactionCode::Starry, 2);
        counts.add(ReactionCode::Plus, 3);
        counts.add(ReactionCode::Lol, 0);
        assert_eq!(
            counts.items(),
            [(ReactionCode::Plus, 3), (ReactionCode::Starry, 2)]
        );
        assert_eq!(counts.total(), 5);
    }
}
