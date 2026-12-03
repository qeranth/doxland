use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::types::{InvalidValue, Rank, Role, UserId, Username};

pub const REF_LOOKUP_MAX: usize = 500;

const GET: &str = "SELECT colour, effect FROM name_styles WHERE user_id = $1";
const UPSERT: &str = "INSERT INTO name_styles AS s (user_id, colour, effect) \
     SELECT d.user_id, $2, $3 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET colour = EXCLUDED.colour, effect = EXCLUDED.effect, \
     updated_at = now() RETURNING s.user_id";
const CLEAR: &str = "DELETE FROM name_styles WHERE user_id = $1";
const RANK: &str = "SELECT rank FROM user_ranks WHERE user_id = $1";
const REFS: &str = "SELECT d.user_id, d.username, d.role, d.state, r.rank, s.colour, s.effect, \
     CASE WHEN c.state = 'active' THEN c.tag END \
     FROM user_directory d \
     LEFT JOIN user_ranks r ON r.user_id = d.user_id \
     LEFT JOIN name_styles s ON s.user_id = d.user_id \
     LEFT JOIN crew_members m ON m.user_id = d.user_id \
     LEFT JOIN crews c ON c.crew_id = m.crew_id \
     WHERE d.user_id = ANY($1)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    Ember,
    Amber,
    Mint,
    Sky,
    Iris,
    Rose,
    Lemon,
    Lime,
    Cobalt,
    Orchid,
    Sand,
    Frost,
    Dawn,
    Lagoon,
    Nebula,
    Aurora,
}

impl Colour {
    pub const ALL: [Colour; 16] = [
        Colour::Ember,
        Colour::Amber,
        Colour::Mint,
        Colour::Sky,
        Colour::Iris,
        Colour::Rose,
        Colour::Lemon,
        Colour::Lime,
        Colour::Cobalt,
        Colour::Orchid,
        Colour::Sand,
        Colour::Frost,
        Colour::Dawn,
        Colour::Lagoon,
        Colour::Nebula,
        Colour::Aurora,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Colour::Ember => "ember",
            Colour::Amber => "amber",
            Colour::Mint => "mint",
            Colour::Sky => "sky",
            Colour::Iris => "iris",
            Colour::Rose => "rose",
            Colour::Lemon => "lemon",
            Colour::Lime => "lime",
            Colour::Cobalt => "cobalt",
            Colour::Orchid => "orchid",
            Colour::Sand => "sand",
            Colour::Frost => "frost",
            Colour::Dawn => "dawn",
            Colour::Lagoon => "lagoon",
            Colour::Nebula => "nebula",
            Colour::Aurora => "aurora",
        }
    }

    pub fn parse(value: &str) -> Result<Colour, InvalidValue> {
        Colour::ALL
            .into_iter()
            .find(|colour| colour.as_str() == value)
            .ok_or(InvalidValue("name colour"))
    }

    pub const fn two_tone(self) -> bool {
        matches!(
            self,
            Colour::Dawn | Colour::Lagoon | Colour::Nebula | Colour::Aurora
        )
    }

    pub const fn allowed(self, rank: Rank) -> bool {
        match rank {
            Rank::None => false,
            Rank::Rich => matches!(
                self,
                Colour::Ember
                    | Colour::Amber
                    | Colour::Mint
                    | Colour::Sky
                    | Colour::Iris
                    | Colour::Rose
            ),
            Rank::Elite => true,
        }
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    None,
    Glow,
    Shimmer,
    Sparkle,
    Glitch,
}

impl Effect {
    pub const ALL: [Effect; 5] = [
        Effect::None,
        Effect::Glow,
        Effect::Shimmer,
        Effect::Sparkle,
        Effect::Glitch,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Effect::None => "none",
            Effect::Glow => "glow",
            Effect::Shimmer => "shimmer",
            Effect::Sparkle => "sparkle",
            Effect::Glitch => "glitch",
        }
    }

    pub fn parse(value: &str) -> Result<Effect, InvalidValue> {
        Effect::ALL
            .into_iter()
            .find(|effect| effect.as_str() == value)
            .ok_or(InvalidValue("name effect"))
    }

    pub const fn allowed(self, rank: Rank) -> bool {
        match rank {
            Rank::None => false,
            Rank::Rich => matches!(self, Effect::None | Effect::Glow),
            Rank::Elite => true,
        }
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NameStyle {
    pub colour: Option<Colour>,
    pub effect: Effect,
}

impl NameStyle {
    pub const PLAIN: NameStyle = NameStyle {
        colour: None,
        effect: Effect::None,
    };

    pub fn allowed(self, rank: Rank) -> bool {
        rank != Rank::None
            && self.colour.is_none_or(|colour| colour.allowed(rank))
            && self.effect.allowed(rank)
    }

    pub fn shown(self, rank: Rank, role: Role) -> Option<NameStyle> {
        (role == Role::User && self != NameStyle::PLAIN && self.allowed(rank)).then_some(self)
    }

    pub fn options(rank: Rank) -> (Vec<Colour>, Vec<Effect>) {
        (
            Colour::ALL
                .into_iter()
                .filter(|colour| colour.allowed(rank))
                .collect(),
            Effect::ALL
                .into_iter()
                .filter(|effect| effect.allowed(rank))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRef {
    pub user_id: UserId,
    pub username: Username,
    pub rank: Rank,
    pub role: Role,
    pub style: Option<NameStyle>,
    pub crew: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotAllowed,
    Unknown,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::NotAllowed => "style_not_allowed",
            Refusal::Unknown => "not_found",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("name style refused: {}", .0.code())]
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub style: NameStyle,
    pub rank: Rank,
}

#[derive(Debug, Clone, Copy)]
pub struct Styles<'a> {
    store: &'a Store,
}

type RefRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn style_of(colour: Option<&str>, effect: Option<&str>) -> StoreResult<NameStyle> {
    let colour = colour
        .map(Colour::parse)
        .transpose()
        .map_err(|_| db::corrupt_row("name colour"))?;
    let effect = effect
        .map(Effect::parse)
        .transpose()
        .map_err(|_| db::corrupt_row("name effect"))?
        .unwrap_or(Effect::None);
    Ok(NameStyle { colour, effect })
}

fn user_ref(row: RefRow) -> StoreResult<UserRef> {
    let (user, username, role, state, rank, colour, effect, crew) = row;
    let rank = rank
        .as_deref()
        .map(Rank::parse)
        .transpose()
        .map_err(|_| db::corrupt_row("rank"))?
        .unwrap_or(Rank::None);
    let role = Role::parse(&role).map_err(|_| db::corrupt_row("role"))?;
    let style = style_of(colour.as_deref(), effect.as_deref())?.shown(rank, role);
    Ok(UserRef {
        user_id: UserId(user),
        username: Username::parse(&username).map_err(|_| db::corrupt_row("username"))?,
        rank,
        role,
        style,
        crew,
        active: state == "active",
    })
}

impl<'a> Styles<'a> {
    pub(crate) fn new(store: &'a Store) -> Styles<'a> {
        Styles { store }
    }

    pub async fn stored(&self, user: UserId) -> StoreResult<Stored> {
        self.store
            .timed("styles.stored", async {
                let mut conn = self.store.acquire().await?;
                let row: Option<(Option<String>, String)> = sqlx::query_as(GET)
                    .bind(user.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let rank: Option<String> = sqlx::query_scalar(RANK)
                    .bind(user.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let rank = rank
                    .as_deref()
                    .map(Rank::parse)
                    .transpose()
                    .map_err(|_| db::corrupt_row("rank"))?
                    .unwrap_or(Rank::None);
                let style = match row {
                    Some((colour, effect)) => style_of(colour.as_deref(), Some(&effect))?,
                    None => NameStyle::PLAIN,
                };
                Ok(Stored { style, rank })
            })
            .await
    }

    pub async fn set(&self, user: UserId, style: NameStyle) -> StoreResult<NameStyle> {
        self.store
            .timed("styles.set", async {
                let mut tx = self.store.begin().await?;
                let rank: Option<String> = sqlx::query_scalar(RANK)
                    .bind(user.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let rank = rank
                    .as_deref()
                    .map(Rank::parse)
                    .transpose()
                    .map_err(|_| db::corrupt_row("rank"))?
                    .unwrap_or(Rank::None);
                if style == NameStyle::PLAIN {
                    sqlx::query(CLEAR)
                        .bind(user.0)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    tx.commit().await.map_err(db::db)?;
                    metrics::counter!("doxland_store_name_styles_total", "outcome" => "cleared")
                        .increment(1);
                    return Ok(style);
                }
                if !style.allowed(rank) {
                    metrics::counter!("doxland_store_name_styles_total", "outcome" => "refused")
                        .increment(1);
                    return Err(Error::Refused(Refusal::NotAllowed).into());
                }
                let written: Option<Uuid> = sqlx::query_scalar(UPSERT)
                    .bind(user.0)
                    .bind(style.colour.map(Colour::as_str))
                    .bind(style.effect.as_str())
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if written.is_none() {
                    return Err(Error::Refused(Refusal::Unknown).into());
                }
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_name_styles_total", "outcome" => "saved")
                    .increment(1);
                Ok(style)
            })
            .await
    }

    pub async fn refs(&self, users: &[UserId]) -> StoreResult<HashMap<UserId, UserRef>> {
        if users.len() > REF_LOOKUP_MAX {
            return Err(InvalidValue("users").into());
        }
        self.store
            .timed("styles.refs", async {
                let mut ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
                ids.sort_unstable();
                ids.dedup();
                if ids.is_empty() {
                    return Ok(HashMap::new());
                }
                let mut conn = self.store.acquire().await?;
                let rows: Vec<RefRow> = sqlx::query_as(REFS)
                    .bind(&ids)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                rows.into_iter()
                    .map(|row| user_ref(row).map(|found| (found.user_id, found)))
                    .collect()
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_refuse_unknown_values() {
        for colour in Colour::ALL {
            assert_eq!(Colour::parse(colour.as_str()), Ok(colour));
        }
        for effect in Effect::ALL {
            assert_eq!(Effect::parse(effect.as_str()), Ok(effect));
        }
        for bad in ["", "Sky", "sky ", "red", "glow;", "none\0"] {
            assert!(Colour::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Effect::parse("blink").is_err());
    }

    #[test]
    fn ranks_gate_every_choice() {
        let (rich_colours, rich_effects) = NameStyle::options(Rank::Rich);
        assert_eq!(rich_colours.len(), 6);
        assert_eq!(rich_effects, vec![Effect::None, Effect::Glow]);
        let (elite_colours, elite_effects) = NameStyle::options(Rank::Elite);
        assert_eq!(elite_colours.len(), 16);
        assert_eq!(elite_effects.len(), 5);
        assert_eq!(NameStyle::options(Rank::None), (vec![], vec![]));
        let lemon = NameStyle {
            colour: Some(Colour::Lemon),
            effect: Effect::Glow,
        };
        assert!(!lemon.allowed(Rank::Rich));
        assert!(lemon.allowed(Rank::Elite));
        let shimmer = NameStyle {
            colour: Some(Colour::Sky),
            effect: Effect::Shimmer,
        };
        assert!(!shimmer.allowed(Rank::Rich));
        assert!(!NameStyle::PLAIN.allowed(Rank::None));
        assert!(Colour::Dawn.two_tone() && !Colour::Sky.two_tone());
    }

    #[test]
    fn shown_styles_drop_after_the_rank_ends_and_for_staff() {
        let style = NameStyle {
            colour: Some(Colour::Frost),
            effect: Effect::Glitch,
        };
        assert_eq!(style.shown(Rank::Elite, Role::User), Some(style));
        assert_eq!(style.shown(Rank::Rich, Role::User), None);
        assert_eq!(style.shown(Rank::None, Role::User), None);
        assert_eq!(style.shown(Rank::Elite, Role::Moderator), None);
        assert_eq!(style.shown(Rank::Elite, Role::Admin), None);
        assert_eq!(NameStyle::PLAIN.shown(Rank::Elite, Role::User), None);
    }
}
