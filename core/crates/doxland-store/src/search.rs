use doxland_seal::search::is_unspaced_script;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::rows::{PasteRow, paste_columns};
use crate::search_index;
use crate::snippet;
use crate::types::{
    InvalidValue, Kind, PasteId, SEARCH_LIMIT_MAX, SEARCH_TERMS_MAX, SearchHit, SearchKeyset,
    SearchMode, SearchPage, SearchPageRequest,
};
use crate::validate;

const STATEMENT_TIMEOUT: &str = "5s";

struct RankedRow {
    paste: PasteRow,
    score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub(crate) text: String,
    pub(crate) unspaced: bool,
}

impl Prepared {
    pub(crate) fn new(query: &str) -> Result<Prepared, InvalidValue> {
        let query = validate::search_query(query)?;
        let text = query
            .split_whitespace()
            .take(SEARCH_TERMS_MAX)
            .collect::<Vec<_>>()
            .join(" ");
        Ok(Prepared {
            unspaced: text.chars().any(is_unspaced_script),
            text,
        })
    }

    pub(crate) fn terms(&self, mode: SearchMode) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |term: String| {
            if !term.is_empty() && !out.contains(&term) && out.len() < snippet::TERMS_MAX {
                out.push(term);
            }
        };
        match mode {
            SearchMode::Fts => {
                for token in self.text.split_whitespace() {
                    if token.eq_ignore_ascii_case("or")
                        || (token.starts_with('-') && token.len() > 1)
                    {
                        continue;
                    }
                    for word in token.split(|c: char| !snippet::is_word(c)) {
                        add(word.chars().map(snippet::fold).collect());
                    }
                }
            }
            SearchMode::Fuzzy => {
                let unquoted: String = self
                    .text
                    .chars()
                    .filter(|c| *c != '"')
                    .map(snippet::fold)
                    .collect();
                if unquoted.contains(' ') {
                    add(unquoted.clone());
                }
                for token in unquoted.split_whitespace() {
                    add(token.to_owned());
                }
            }
        }
        out
    }
}

type After = (Option<f64>, Option<OffsetDateTime>, Option<String>);

fn after(request: &SearchPageRequest) -> StoreResult<After> {
    match &request.after {
        None => Ok((None, None, None)),
        Some(keyset) => {
            let id = PasteId::parse(&keyset.id).map_err(|_| InvalidValue("cursor"))?;
            if !keyset.score.is_finite() || !(0.0..=1.0).contains(&keyset.score) {
                return Err(InvalidValue("cursor").into());
            }
            Ok((
                Some(keyset.score),
                Some(keyset.at),
                Some(id.as_str().to_owned()),
            ))
        }
    }
}

struct Ranking<'a> {
    prepared: &'a Prepared,
    as_of: OffsetDateTime,
    request: &'a SearchPageRequest,
    limit: usize,
    kind: Option<Kind>,
}

pub(crate) const RANKED_ROWS: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = ANY($1)"
);

async fn ranked(
    store: &Store,
    conn: &mut PgConnection,
    mode: SearchMode,
    ranking: &Ranking<'_>,
) -> StoreResult<Vec<RankedRow>> {
    let Ranking {
        prepared,
        as_of,
        request,
        limit,
        kind,
    } = *ranking;
    let cursor = after(request)?;
    let fetch = usize::try_from(db::fetch_limit(limit)).unwrap_or(limit);
    let all = search_index::rank(
        store,
        conn,
        &search_index::Search {
            text: &prepared.text,
            mode,
            as_of,
            kind,
        },
    )
    .await?;
    let page: Vec<search_index::Ranked> = all
        .into_iter()
        .filter(|hit| match (cursor.0, cursor.1, cursor.2.as_deref()) {
            (Some(last), Some(at), Some(id)) => match hit.score.total_cmp(&last) {
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Greater => false,
                std::cmp::Ordering::Equal => (hit.created_at, hit.paste_id.as_str()) < (at, id),
            },
            _ => true,
        })
        .take(fetch)
        .collect();
    let ids: Vec<&str> = page.iter().map(|hit| hit.paste_id.as_str()).collect();
    let mut rows: Vec<PasteRow> = sqlx::query_as(RANKED_ROWS)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut out = Vec::with_capacity(page.len());
    for hit in page {
        if let Some(position) = rows.iter().position(|row| row.id == hit.paste_id) {
            out.push(RankedRow {
                paste: rows.swap_remove(position),
                score: hit.score,
            });
        }
    }
    Ok(out)
}

pub(crate) async fn search_v2(
    store: &Store,
    query: &str,
    request: &SearchPageRequest,
    kind: Option<Kind>,
) -> StoreResult<SearchPage> {
    let prepared = Prepared::new(query)?;
    let limit = usize::try_from(request.limit.clamp(1, SEARCH_LIMIT_MAX)).unwrap_or(1);
    let as_of = match &request.after {
        Some(keyset) => keyset.as_of,
        None => request.as_of.truncate_to_second(),
    };
    let mut tx = store.begin().await?;
    sqlx::query("SELECT set_config('statement_timeout', $1, true)")
        .bind(STATEMENT_TIMEOUT)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let ranking = Ranking {
        prepared: &prepared,
        as_of,
        request,
        limit,
        kind,
    };
    let (mode, rows) = match &request.after {
        Some(keyset) => (
            keyset.mode,
            ranked(store, &mut tx, keyset.mode, &ranking).await?,
        ),
        None if prepared.unspaced => (
            SearchMode::Fuzzy,
            ranked(store, &mut tx, SearchMode::Fuzzy, &ranking).await?,
        ),
        None => {
            let rows = ranked(store, &mut tx, SearchMode::Fts, &ranking).await?;
            if rows.is_empty() {
                (
                    SearchMode::Fuzzy,
                    ranked(store, &mut tx, SearchMode::Fuzzy, &ranking).await?,
                )
            } else {
                (SearchMode::Fts, rows)
            }
        }
    };
    tx.commit().await.map_err(db::db)?;
    let mut rows = rows;
    crate::rows::unlock_all(&store.keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let mut items = rows
        .into_iter()
        .map(|row| {
            Ok(SearchHit {
                score: row.score,
                meta: row.paste.into_meta()?,
            })
        })
        .collect::<StoreResult<Vec<_>>>()?;
    let next = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|hit| SearchKeyset {
            mode,
            as_of,
            score: hit.score,
            at: hit.meta.created_at,
            id: hit.meta.id.as_str().to_owned(),
        })
    } else {
        None
    };
    Ok(SearchPage {
        mode,
        as_of,
        terms: prepared.terms(mode),
        items,
        next,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_keep_at_most_eight_terms() {
        let prepared = Prepared::new("a b c d e f g h i j").unwrap();
        assert_eq!(prepared.text, "a b c d e f g h");
        assert!(!prepared.unspaced);
        assert!(Prepared::new("").is_err());
        assert!(Prepared::new("   ").is_err());
        assert!(Prepared::new(&"q".repeat(101)).is_err());
        assert!(Prepared::new("a\u{7}b").is_err());
    }

    #[test]
    fn unspaced_scripts_are_detected() {
        for query in ["世界", "東京タワー", "서울", "ภาษา", "go 世"] {
            assert!(Prepared::new(query).unwrap().unspaced, "{query}");
        }
        assert!(!Prepared::new("istanbul şehir").unwrap().unspaced);
        assert!(!Prepared::new("привет мир").unwrap().unspaced);
    }

    #[test]
    fn highlight_terms_follow_the_query_syntax() {
        let prepared = Prepared::new("Rust \"tokio runtime\" -java or foo_bar x-y").unwrap();
        assert_eq!(
            prepared.terms(SearchMode::Fts),
            ["rust", "tokio", "runtime", "foo", "bar", "x", "y"]
        );
        assert_eq!(
            Prepared::new("Kernl Panic")
                .unwrap()
                .terms(SearchMode::Fuzzy),
            ["kernl panic", "kernl", "panic"]
        );
        assert_eq!(
            Prepared::new("İstanbul").unwrap().terms(SearchMode::Fts),
            ["istanbul"]
        );
        assert_eq!(
            Prepared::new("हिन्दी").unwrap().terms(SearchMode::Fts),
            ["हिन्दी"]
        );
        assert!(
            Prepared::new("-only")
                .unwrap()
                .terms(SearchMode::Fts)
                .is_empty()
        );
    }
}
