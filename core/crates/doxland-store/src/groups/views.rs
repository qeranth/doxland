use std::collections::HashMap;

use time::OffsetDateTime;
use uuid::Uuid;

use super::members::{active, groups_of, roster};
use super::{
    Family, GroupRow, Groups, MemberState, Membership, PAGE_MAX, RawGroup, Refusal, Role, Summary,
    refused,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::types::{InvalidValue, Keyset, Page, PageRequest, UserId};

const ROWS: &str = "SELECT group_id, family, crew_id, state, epoch, rotation_due, log_head, state_version, \
     members, admins, next_seq, created_day, ended_at, activity_min, succession_due, epoch_since FROM groups \
     WHERE group_id = ANY($1) AND state = 'active'";
const CREW_TAGS: &str = "SELECT crew_id, tag FROM crews WHERE crew_id = ANY($1)";
const CREW_ROLE: &str = "SELECT role FROM crew_members WHERE crew_id = $1 AND user_id = $2";
const ROSTERS: &str =
    "SELECT COALESCE(sum(roster_version), 0)::int8 FROM dm_identities WHERE user_id = ANY($1)";

fn ordered(items: &mut [Summary]) {
    items.sort_by(|a, b| {
        b.group
            .activity_min
            .cmp(&a.group.activity_min)
            .then(b.group.group_id.cmp(&a.group.group_id))
    });
}

fn keyset(summary: &Summary) -> Keyset {
    Keyset {
        at: summary.group.activity_min,
        id: summary.group.group_id.hyphenated().to_string(),
    }
}

fn after(page: &PageRequest) -> StoreResult<Option<(OffsetDateTime, Uuid)>> {
    let (at, id) = db::after_uuid(page)?;
    match (at, id) {
        (Some(at), Some(id)) => Ok(Some((at, id))),
        (None, None) => Ok(None),
        _ => Err(StoreError::Invalid(InvalidValue("cursor"))),
    }
}

impl Groups<'_> {
    pub async fn summaries(
        &self,
        user: UserId,
        state: MemberState,
        page: &PageRequest,
        unread: &HashMap<Uuid, bool>,
    ) -> StoreResult<Page<Summary>> {
        let limit = usize::try_from(page.limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let after = after(page)?;
        self.store()
            .timed("groups.summaries", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut conn = store.acquire().await?;
                let mine = groups_of(store, &mut conn, user).await?;
                let wanted: Vec<Uuid> = mine
                    .iter()
                    .filter(|(_, found, _)| *found == state)
                    .map(|(group, _, _)| *group)
                    .collect();
                if wanted.is_empty() {
                    return Ok(Page {
                        items: Vec::new(),
                        next: None,
                    });
                }
                let rows: Vec<RawGroup> = sqlx::query_as(ROWS)
                    .bind(&wanted)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let crews: Vec<Uuid> = rows.iter().filter_map(|row| row.crew_id).collect();
                let crew_tags: HashMap<Uuid, String> = if crews.is_empty() {
                    HashMap::new()
                } else {
                    sqlx::query_as::<_, (Uuid, String)>(CREW_TAGS)
                        .bind(&crews)
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .into_iter()
                        .collect()
                };
                let mut items = Vec::with_capacity(rows.len());
                for raw in rows {
                    let group: GroupRow = raw.into_row()?;
                    if group.family != Family::Group {
                        continue;
                    }
                    let muted = mine
                        .iter()
                        .any(|(id, _, muted)| *id == group.group_id && *muted);
                    let role = match group.crew_id {
                        Some(crew) => {
                            let role: Option<String> = sqlx::query_scalar(CREW_ROLE)
                                .bind(crew)
                                .bind(user.0)
                                .fetch_optional(&mut *conn)
                                .await
                                .map_err(db::db)?;
                            role.map(|role| Role::from_crew(&role))
                                .transpose()?
                                .unwrap_or(Role::Member)
                        }
                        None => super::members::member_of(&mut conn, &tags, &group, user)
                            .await?
                            .map_or(Role::Member, |member| member.role),
                    };
                    items.push(Summary {
                        crew_tag: group.crew_id.and_then(|crew| crew_tags.get(&crew).cloned()),
                        unread: unread.get(&group.group_id).copied().unwrap_or(false),
                        group,
                        role,
                        state,
                        muted,
                    });
                }
                ordered(&mut items);
                if let Some((at, id)) = after {
                    items.retain(|item| (item.group.activity_min, item.group.group_id) < (at, id));
                }
                Ok(db::page(items, limit, keyset))
            })
            .await
    }

    pub async fn summary(
        &self,
        user: UserId,
        group: Uuid,
        unread: bool,
    ) -> StoreResult<Option<(Summary, i64)>> {
        self.store()
            .timed("groups.summary", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut conn = store.acquire().await?;
                let Some(row) = super::members::load(&mut conn, group, false)
                    .await?
                    .filter(GroupRow::active)
                else {
                    return Ok(None);
                };
                let Some(me) = super::members::member_of(&mut conn, &tags, &row, user).await?
                else {
                    return Ok(None);
                };
                let muted = groups_of(store, &mut conn, user)
                    .await?
                    .iter()
                    .any(|(id, _, muted)| *id == group && *muted);
                let crew_tag: Option<String> = match row.crew_id {
                    Some(crew) => sqlx::query_as::<_, (Uuid, String)>(CREW_TAGS)
                        .bind([crew])
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .map(|(_, tag)| tag),
                    None => None,
                };
                let members: Vec<Uuid> = roster(store, &mut conn, &row)
                    .await?
                    .iter()
                    .filter(|m| m.state == MemberState::Member)
                    .map(|m| m.user.0)
                    .collect();
                let devices_version: i64 = sqlx::query_scalar(ROSTERS)
                    .bind(&members)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(Some((
                    Summary {
                        crew_tag,
                        unread: unread && me.state == MemberState::Member,
                        role: me.role,
                        state: me.state,
                        muted,
                        group: row,
                    },
                    devices_version,
                )))
            })
            .await
    }

    pub async fn members(&self, group: Uuid) -> StoreResult<(GroupRow, Vec<Membership>)> {
        self.store()
            .timed("groups.members", async {
                let mut conn = self.store().acquire().await?;
                let row = active(&mut conn, group, false).await?;
                let mut people = roster(self.store(), &mut conn, &row).await?;
                let now = OffsetDateTime::now_utc();
                people.retain(|m| {
                    m.state == MemberState::Member || m.invite_expires.is_some_and(|at| at > now)
                });
                people.sort_by(|a, b| {
                    b.role
                        .cmp(&a.role)
                        .then(a.state.cmp(&b.state))
                        .then(a.joined_day.cmp(&b.joined_day))
                        .then(a.user.0.cmp(&b.user.0))
                });
                if people.is_empty() {
                    return Err(refused(Refusal::NotFound));
                }
                Ok((row, people))
            })
            .await
    }
}
