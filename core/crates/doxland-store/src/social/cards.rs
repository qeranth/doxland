use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::social::banners::Banner;
use crate::social::discovery::still_discoverable;
use crate::types::{BioState, Kind, PasteId, PasteMeta, Rank, UserId, Username};

pub(crate) const USER: &str = concat!(
    "SELECT d.user_id, d.username, d.joined_at, COALESCE((SELECT u.rank FROM user_ranks u \
     WHERE u.user_id = d.user_id), 'none') FROM user_directory d WHERE d.username = $1 \
     AND d.state = 'active' AND NOT ",
    crate::social::active_ban!("d.user_id"),
    " AND EXISTS (SELECT 1 FROM discovery x JOIN pastes p ON p.id = x.paste_id \
     WHERE x.owner_id = d.user_id AND p.status = 'active' \
     AND (p.expires_at IS NULL OR p.expires_at > now()))"
);

#[derive(Clone, PartialEq, Eq)]
pub struct CardPaste {
    pub meta: PasteMeta,
    pub kind: Option<Kind>,
}

impl std::fmt::Debug for CardPaste {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CardPaste")
            .field("id", &self.meta.id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardUser {
    pub user_id: UserId,
    pub username: Username,
    pub rank: Rank,
    pub joined: OffsetDateTime,
    pub banner: Option<String>,
}

impl Store {
    pub async fn card_paste(&self, id: &PasteId) -> StoreResult<Option<CardPaste>> {
        self.timed("card_paste", async {
            if !still_discoverable(self, id).await? {
                return Ok(None);
            }
            let meta = self.get_paste(id).await?;
            Ok(Some(CardPaste {
                kind: meta.kind,
                meta,
            }))
        })
        .await
    }

    pub async fn card_user(&self, username: &str) -> StoreResult<Option<CardUser>> {
        self.timed("card_user", async {
            let Ok(name) = Username::parse(username) else {
                return Ok(None);
            };
            let mut conn = self.acquire().await?;
            let row: Option<(Uuid, String, OffsetDateTime, String)> = sqlx::query_as(USER)
                .bind(name.as_str())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            drop(conn);
            let Some((user, username, joined, rank)) = row else {
                return Ok(None);
            };
            let rank = Rank::parse(&rank).map_err(|_| db::corrupt_row("rank"))?;
            let banner = match self.banner(UserId(user), None, false).await? {
                Some(Banner {
                    text: Some(text),
                    state: BioState::Shown,
                    ..
                }) => Some(text),
                _ => None,
            };
            Ok(Some(CardUser {
                user_id: UserId(user),
                username: Username::parse(&username).map_err(|_| db::corrupt_row("username"))?,
                rank,
                joined,
                banner,
            }))
        })
        .await
    }
}
