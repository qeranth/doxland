use doxland_store::PasteId;
use serde::Serialize;
use time::OffsetDateTime;

use crate::error::ApiError;
use crate::ranks;
use crate::service::discover::head_lines;
use crate::service::traced;
use crate::state::AppState;
use crate::timefmt::ser;

pub const CARD_LINES: usize = 14;
pub const CARD_COLUMNS: usize = 72;
pub const BANNER_LINES: usize = 8;

#[derive(Debug, Serialize)]
pub struct CardPasteOut {
    id: String,
    title: String,
    author: Option<String>,
    rank: Option<&'static str>,
    kind: Option<&'static str>,
    lines: Vec<String>,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
}

#[derive(Debug, Serialize)]
pub struct CardUserOut {
    username: String,
    rank: Option<&'static str>,
    banner: Option<Vec<String>>,
    #[serde(serialize_with = "ser")]
    joined: OffsetDateTime,
}

pub fn card_lines(text: &str, lines: usize) -> Vec<String> {
    head_lines(text, lines, CARD_COLUMNS)
        .into_iter()
        .map(|line| line.trim_end().to_owned())
        .collect()
}

pub async fn paste(st: &AppState, id: &PasteId) -> Result<CardPasteOut, ApiError> {
    let store = traced(st);
    let card = store
        .card_paste(id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let read = store.read_paste_content(id).await?;
    let rank = match card.meta.owner_id {
        Some(owner) => ranks::shown(st.ranks.exact(&store, owner).await?),
        None => None,
    };
    let out = CardPasteOut {
        id: card.meta.id.as_str().to_owned(),
        title: card.meta.title.clone(),
        author: card
            .meta
            .owner_name
            .as_ref()
            .map(|name| name.as_str().to_owned()),
        rank,
        kind: card.kind.map(doxland_store::Kind::as_str),
        lines: card_lines(&read.content, CARD_LINES),
        created_at: card.meta.created_at,
    };
    metrics::counter!("doxland_core_cards_total", "kind" => "paste").increment(1);
    Ok(out)
}

pub async fn user(st: &AppState, username: &str) -> Result<CardUserOut, ApiError> {
    let card = traced(st)
        .card_user(username)
        .await?
        .ok_or_else(ApiError::not_found)?;
    metrics::counter!("doxland_core_cards_total", "kind" => "user").increment(1);
    Ok(CardUserOut {
        username: card.username.as_str().to_owned(),
        rank: ranks::shown(card.rank),
        banner: card
            .banner
            .as_deref()
            .map(|banner| card_lines(banner, BANNER_LINES)),
        joined: card.joined,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_lines_are_capped_and_trimmed() {
        let text = format!("{}  \nsecond\n", "x".repeat(100));
        let lines = card_lines(&text, 14);
        assert_eq!(lines[0].len(), 72);
        assert_eq!(lines[1], "second");
        assert_eq!(card_lines(&"a\n".repeat(30), 14).len(), 14);
    }
}
