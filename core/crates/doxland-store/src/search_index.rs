use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use doxland_seal::client::KeydError;
use doxland_seal::search::{
    BODY_TOKENS_MAX, GRAM_TOKENS_MAX, Query, SearchKey, TITLE_TOKENS_MAX, TRGM_CONFIG, TokenKind,
    bigrams, parse_query, trigrams,
};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::keyd_error;
use crate::types::{Kind, PasteId, SearchConfig, SearchMode};

pub(crate) const UPSERT: &str = "INSERT INTO search_index (paste_id, search_v, search_config, \
     body, title, grams, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7) \
     ON CONFLICT (paste_id) DO UPDATE SET search_v = excluded.search_v, \
     search_config = excluded.search_config, body = excluded.body, title = excluded.title, \
     grams = excluded.grams, created_at = excluded.created_at, indexed_at = now()";
pub(crate) const REMOVE: &str = "DELETE FROM search_index WHERE paste_id = ANY($1)";
const STALE: &str = "SELECT paste_id FROM search_index WHERE search_v < $1 \
     ORDER BY paste_id LIMIT $2";
const LOCK_STALE: &str = "SELECT s.search_v::int4, s.search_config, s.created_at, \
     (p.status = 'active' AND p.visibility = 'public' AND p.search_tsv IS NOT NULL) \
     FROM search_index s JOIN pastes p ON p.id = s.paste_id WHERE s.paste_id = $1 FOR UPDATE OF s";
const VERSIONS: &str = "SELECT search_v::int4, count(*) FROM search_index \
     GROUP BY search_v ORDER BY search_v";
pub const REINDEX_BATCH_MAX: i64 = 200;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reindexed {
    pub version: u32,
    pub selected: u64,
    pub rewritten: u64,
    pub removed: u64,
    pub skipped: u64,
}
pub(crate) const LEXEMES: &str =
    "SELECT DISTINCT lexeme FROM unnest(to_tsvector($1::text::regconfig, $2::text))";
pub(crate) const QUERY_LEXEMES: &str = "SELECT c.cfg, t.i::int4, l.lexeme \
     FROM unnest($1::text[]) AS c(cfg) \
     CROSS JOIN unnest($2::text[]) WITH ORDINALITY AS t(term, i) \
     CROSS JOIN LATERAL unnest(to_tsvector(c.cfg::regconfig, t.term)) AS l";
macro_rules! candidates {
    ($filter:literal) => {
        concat!(
            "SELECT s.paste_id, s.search_v::int4, s.search_config, s.body, s.title, s.grams, \
             s.created_at FROM search_index s JOIN pastes p ON p.id = s.paste_id WHERE ",
            $filter,
            " AND p.status = 'active' AND p.visibility = 'public' AND p.search_tsv IS NOT NULL \
             AND (p.expires_at IS NULL OR p.expires_at > now()) \
             AND ($2::text IS NULL OR p.kind = $2::text) \
             ORDER BY s.created_at DESC, s.paste_id DESC LIMIT $3"
        )
    };
}
pub(crate) const CANDIDATES_FTS: &str = candidates!("(s.body && $1 OR s.title && $1)");
pub(crate) const CANDIDATES_FUZZY: &str = candidates!("s.grams && $1");

const CANDIDATES_MAX: i64 = 5_000;
const CONTENT_CHARS_MAX: usize = 65_536;
const FUZZY_THRESHOLD: f64 = 0.4;
const AGE_HOURS_HALF: f64 = 72.0;

pub(crate) struct Indexed<'a> {
    pub(crate) paste_id: &'a str,
    pub(crate) config: SearchConfig,
    pub(crate) title: &'a str,
    pub(crate) content: &'a str,
    pub(crate) created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    paste_id: String,
    search_v: i32,
    search_config: String,
    body: Vec<i64>,
    title: Vec<i64>,
    grams: Vec<i64>,
    created_at: OffsetDateTime,
}

pub(crate) struct Ranked {
    pub(crate) paste_id: String,
    pub(crate) score: f64,
    pub(crate) created_at: OffsetDateTime,
}

fn prefix(text: &str) -> &str {
    match text.char_indices().nth(CONTENT_CHARS_MAX) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

async fn lexemes(
    conn: &mut PgConnection,
    config: SearchConfig,
    text: &str,
) -> StoreResult<Vec<String>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(LEXEMES)
        .bind(config.as_str())
        .bind(text)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)
}

fn gram_tokens(key: &SearchKey, title: &str) -> Vec<i64> {
    let trigrams = trigrams(title);
    let bigrams = bigrams(title);
    let mut out = key.tokens(
        TokenKind::TitleTrigram,
        TRGM_CONFIG,
        trigrams.iter().map(String::as_str),
        GRAM_TOKENS_MAX,
    );
    out.extend(key.tokens(
        TokenKind::TitleBigram,
        TRGM_CONFIG,
        bigrams.iter().map(String::as_str),
        GRAM_TOKENS_MAX,
    ));
    out.sort_unstable();
    out.dedup();
    out.truncate(GRAM_TOKENS_MAX);
    out
}

fn query_grams(key: &SearchKey, text: &str) -> Vec<i64> {
    let pairs = bigrams(text);
    if pairs.is_empty() {
        let grams = trigrams(text);
        return key.tokens(
            TokenKind::TitleTrigram,
            TRGM_CONFIG,
            grams.iter().map(String::as_str),
            GRAM_TOKENS_MAX,
        );
    }
    key.tokens(
        TokenKind::TitleBigram,
        TRGM_CONFIG,
        pairs.iter().map(String::as_str),
        GRAM_TOKENS_MAX,
    )
}

pub(crate) async fn write(
    store: &Store,
    conn: &mut PgConnection,
    paste: &Indexed<'_>,
) -> StoreResult<()> {
    let key = store.keys.search(0).await?;
    let title_lexemes = lexemes(conn, paste.config, paste.title).await?;
    let body_lexemes = lexemes(conn, paste.config, prefix(paste.content)).await?;
    let config = paste.config.as_str();
    let body = key.tokens(
        TokenKind::BodyLexeme,
        config,
        body_lexemes.iter().map(String::as_str),
        BODY_TOKENS_MAX,
    );
    let title = key.tokens(
        TokenKind::TitleLexeme,
        config,
        title_lexemes.iter().map(String::as_str),
        TITLE_TOKENS_MAX,
    );
    let grams = gram_tokens(&key, paste.title);
    sqlx::query(UPSERT)
        .bind(paste.paste_id)
        .bind(i16::try_from(key.version()).map_err(|_| db::corrupt_row("search version"))?)
        .bind(config)
        .bind(&body)
        .bind(&title)
        .bind(&grams)
        .bind(paste.created_at)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn remove(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(REMOVE)
        .bind(ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn live_keys(store: &Store) -> StoreResult<Vec<Arc<SearchKey>>> {
    let current = store.keys.search(0).await?;
    let mut out = vec![Arc::clone(&current)];
    if current.version() > 1 {
        match store
            .keys
            .keyd()
            .purpose_key(
                doxland_seal::PurposeKeyId::CoreSearch,
                current.version() - 1,
            )
            .await
        {
            Ok(_) => out.push(store.keys.search(current.version() - 1).await?),
            Err(KeydError::Status(_)) => {}
            Err(error) => return Err(keyd_error(error)),
        }
    }
    Ok(out)
}

struct Terms {
    query: Query,
    lexemes: HashMap<(String, usize), Vec<String>>,
    positive: Vec<String>,
}

impl Terms {
    fn index_of(&self, term: &str) -> Option<usize> {
        self.positive.iter().position(|known| known == term)
    }
}

async fn parse_terms(conn: &mut PgConnection, text: &str) -> StoreResult<Terms> {
    let query = parse_query(text);
    let positive: Vec<String> = query.all_terms().into_iter().map(str::to_owned).collect();
    let configs: Vec<&str> = SearchConfig::ALL
        .iter()
        .map(|config| config.as_str())
        .collect();
    let rows: Vec<(String, i32, String)> = if positive.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(QUERY_LEXEMES)
            .bind(&configs)
            .bind(&positive)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?
    };
    let mut lexemes: HashMap<(String, usize), Vec<String>> = HashMap::new();
    for (config, ordinal, lexeme) in rows {
        let index = usize::try_from(ordinal - 1).map_err(|_| db::corrupt_row("ordinal"))?;
        lexemes.entry((config, index)).or_default().push(lexeme);
    }
    Ok(Terms {
        query,
        lexemes,
        positive,
    })
}

struct Tokens {
    body: HashMap<(String, usize), Vec<i64>>,
    title: HashMap<(String, usize), Vec<i64>>,
}

fn term_tokens(key: &SearchKey, terms: &Terms) -> Tokens {
    let mut body = HashMap::new();
    let mut title = HashMap::new();
    for ((config, index), lexemes) in &terms.lexemes {
        let items = || lexemes.iter().map(String::as_str);
        body.insert(
            (config.clone(), *index),
            key.tokens(TokenKind::BodyLexeme, config, items(), usize::MAX),
        );
        title.insert(
            (config.clone(), *index),
            key.tokens(TokenKind::TitleLexeme, config, items(), usize::MAX),
        );
    }
    Tokens { body, title }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Dropped,
    Missing,
    Body,
    Title,
    Both,
}

fn hit(tokens: &Tokens, config: &str, index: usize, body: &[i64], title: &[i64]) -> Hit {
    let key = (config.to_owned(), index);
    let (Some(in_body), Some(in_title)) = (tokens.body.get(&key), tokens.title.get(&key)) else {
        return Hit::Dropped;
    };
    let all = |wanted: &[i64], have: &[i64]| wanted.iter().all(|t| have.binary_search(t).is_ok());
    match (all(in_body, body), all(in_title, title)) {
        (true, true) => Hit::Both,
        (true, false) => Hit::Body,
        (false, true) => Hit::Title,
        (false, false) => Hit::Missing,
    }
}

fn fts_score(
    terms: &Terms,
    tokens: &Tokens,
    row: &Candidate,
    as_of: OffsetDateTime,
) -> Option<f64> {
    let hits: Vec<Hit> = (0..terms.positive.len())
        .map(|index| hit(tokens, &row.search_config, index, &row.body, &row.title))
        .collect();
    let matched = |term: &String| {
        terms
            .index_of(term)
            .is_some_and(|index| hits[index] != Hit::Missing)
    };
    let group_ok = |group: &Vec<Vec<String>>| {
        group
            .iter()
            .any(|alternative| alternative.iter().all(&matched))
    };
    if !terms.query.groups.iter().all(group_ok) {
        return None;
    }
    let excluded = terms.query.negated.iter().any(|phrase| {
        phrase.iter().all(|term| {
            terms
                .index_of(term)
                .is_some_and(|index| !matches!(hits[index], Hit::Missing | Hit::Dropped))
        })
    });
    let present: Vec<usize> = terms
        .query
        .positive_terms()
        .into_iter()
        .filter_map(|term| terms.index_of(term))
        .filter(|index| hits[*index] != Hit::Dropped)
        .collect();
    if excluded || present.is_empty() {
        return None;
    }
    let count = |wanted: &[Hit]| {
        present
            .iter()
            .filter(|index| wanted.contains(&hits[**index]))
            .count()
    };
    let total = f64::from(u32::try_from(present.len()).unwrap_or(u32::MAX));
    let title_hit = f64::from(u32::try_from(count(&[Hit::Title, Hit::Both])).unwrap_or(0)) / total;
    let body_hit = f64::from(u32::try_from(count(&[Hit::Body, Hit::Both])).unwrap_or(0)) / total;
    if title_hit == 0.0 && body_hit == 0.0 {
        return None;
    }
    let age_hours = ((as_of - row.created_at).as_seconds_f64() / 3600.0).max(0.0);
    let score =
        0.75 * (0.6 * title_hit + 0.4 * body_hit) + 0.25 / (1.0 + age_hours / AGE_HOURS_HALF);
    Some(round6(score))
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn fuzzy_score(wanted: &[i64], row: &Candidate) -> Option<f64> {
    if wanted.is_empty() {
        return None;
    }
    let found = wanted
        .iter()
        .filter(|token| row.grams.binary_search(token).is_ok())
        .count();
    let score = round6(
        f64::from(u32::try_from(found).unwrap_or(0))
            / f64::from(u32::try_from(wanted.len()).unwrap_or(u32::MAX)),
    );
    (score >= FUZZY_THRESHOLD).then_some(score)
}

pub(crate) struct Search<'a> {
    pub(crate) text: &'a str,
    pub(crate) mode: SearchMode,
    pub(crate) as_of: OffsetDateTime,
    pub(crate) kind: Option<Kind>,
}

pub(crate) async fn rank(
    store: &Store,
    conn: &mut PgConnection,
    search: &Search<'_>,
) -> StoreResult<Vec<Ranked>> {
    let keys = live_keys(store).await?;
    let kind = search.kind.map(Kind::as_str);
    let mut out = Vec::new();
    match search.mode {
        SearchMode::Fts => {
            let terms = parse_terms(conn, search.text).await?;
            if terms.query.is_empty() {
                return Ok(out);
            }
            let by_version: Vec<(u32, Tokens)> = keys
                .iter()
                .map(|key| (key.version(), term_tokens(key, &terms)))
                .collect();
            let mut any: HashSet<i64> = HashSet::new();
            for (_, tokens) in &by_version {
                any.extend(tokens.body.values().flatten());
                any.extend(tokens.title.values().flatten());
            }
            let any: Vec<i64> = any.into_iter().collect();
            let rows: Vec<Candidate> = sqlx::query_as(CANDIDATES_FTS)
                .bind(&any)
                .bind(kind)
                .bind(CANDIDATES_MAX)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            for row in rows {
                let version = u32::try_from(row.search_v).unwrap_or(0);
                let Some((_, tokens)) = by_version.iter().find(|(v, _)| *v == version) else {
                    continue;
                };
                if let Some(score) = fts_score(&terms, tokens, &row, search.as_of) {
                    out.push(Ranked {
                        paste_id: row.paste_id,
                        score,
                        created_at: row.created_at,
                    });
                }
            }
        }
        SearchMode::Fuzzy => {
            let text: String = search.text.chars().filter(|c| *c != '"').collect();
            let by_version: Vec<(u32, Vec<i64>)> = keys
                .iter()
                .map(|key| (key.version(), query_grams(key, &text)))
                .collect();
            let any: Vec<i64> = by_version
                .iter()
                .flat_map(|(_, grams)| grams.iter().copied())
                .collect();
            let rows: Vec<Candidate> = sqlx::query_as(CANDIDATES_FUZZY)
                .bind(&any)
                .bind(kind)
                .bind(CANDIDATES_MAX)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            for row in rows {
                let version = u32::try_from(row.search_v).unwrap_or(0);
                let Some((_, wanted)) = by_version.iter().find(|(v, _)| *v == version) else {
                    continue;
                };
                if let Some(score) = fuzzy_score(wanted, &row) {
                    out.push(Ranked {
                        paste_id: row.paste_id,
                        score,
                        created_at: row.created_at,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.created_at.cmp(&a.created_at))
            .then(b.paste_id.cmp(&a.paste_id))
    });
    Ok(out)
}

enum Stale {
    Current,
    Hidden,
    Rewrite(String, OffsetDateTime),
}

async fn lock_stale(conn: &mut PgConnection, id: &str, version: i32) -> StoreResult<Stale> {
    let row: Option<(i32, String, OffsetDateTime, Option<bool>)> = sqlx::query_as(LOCK_STALE)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(match row {
        None => Stale::Current,
        Some((found, _, _, _)) if found >= version => Stale::Current,
        Some((_, _, _, searchable)) if searchable != Some(true) => Stale::Hidden,
        Some((_, config, created_at, _)) => Stale::Rewrite(config, created_at),
    })
}

impl Store {
    pub async fn reindex_search(&self, limit: i64, until: Instant) -> StoreResult<Reindexed> {
        let limit = limit.clamp(1, REINDEX_BATCH_MAX);
        self.timed("reindex_search", async {
            let key = self.keys.search(0).await?;
            let version =
                i32::try_from(key.version()).map_err(|_| db::corrupt_row("search version"))?;
            let mut out = Reindexed {
                version: key.version(),
                ..Reindexed::default()
            };
            let mut conn = self.acquire().await?;
            let ids: Vec<String> = sqlx::query_scalar(STALE)
                .bind(version)
                .bind(limit)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            drop(conn);
            out.selected = u64::try_from(ids.len()).unwrap_or(u64::MAX);
            for id in &ids {
                if Instant::now() >= until {
                    break;
                }
                let paste = PasteId::parse(id).map_err(|_| db::corrupt_row("paste id"))?;
                let content = match crate::pastes::read_content(self, &paste).await {
                    Ok(read) => Some(read),
                    Err(StoreError::NotFound | StoreError::Gone(_)) => None,
                    Err(error) => return Err(error),
                };
                let mut tx = self.begin().await?;
                match (lock_stale(&mut tx, id, version).await?, content) {
                    (Stale::Current, _) => out.skipped += 1,
                    (Stale::Hidden, _) | (Stale::Rewrite(..), None) => {
                        remove(&mut tx, &[id.as_str()]).await?;
                        out.removed += 1;
                    }
                    (Stale::Rewrite(config, created_at), Some(read)) => {
                        write(
                            self,
                            &mut tx,
                            &Indexed {
                                paste_id: id,
                                config: SearchConfig::parse(&config)?,
                                title: &read.meta.title,
                                content: &read.content,
                                created_at,
                            },
                        )
                        .await?;
                        out.rewritten += 1;
                    }
                }
                tx.commit().await.map_err(db::db)?;
            }
            Ok(out)
        })
        .await
    }

    pub async fn search_versions(&self) -> StoreResult<Vec<(u32, u64)>> {
        self.timed("search_versions", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<(i32, i64)> = sqlx::query_as(VERSIONS)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            Ok(rows
                .into_iter()
                .filter_map(|(version, rows)| {
                    Some((u32::try_from(version).ok()?, u64::try_from(rows).ok()?))
                })
                .collect())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(body: Vec<i64>, title: Vec<i64>, grams: Vec<i64>) -> Candidate {
        Candidate {
            paste_id: "Ab3dE5gH9jK1".to_owned(),
            search_v: 1,
            search_config: "simple".to_owned(),
            body,
            title,
            grams,
            created_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    fn terms(text: &str, lexemes: &[(usize, &str)]) -> Terms {
        let query = parse_query(text);
        let positive: Vec<String> = query.all_terms().into_iter().map(str::to_owned).collect();
        let mut map: HashMap<(String, usize), Vec<String>> = HashMap::new();
        for (index, lexeme) in lexemes {
            map.entry(("simple".to_owned(), *index))
                .or_default()
                .push((*lexeme).to_owned());
        }
        Terms {
            query,
            lexemes: map,
            positive,
        }
    }

    fn key() -> SearchKey {
        let purpose = doxland_seal::PurposeKey::from_bytes([7; 32]).unwrap();
        SearchKey::new(&purpose, 1).unwrap()
    }

    #[test]
    fn fts_needs_every_group_and_no_negated_phrase() {
        let key = key();
        let parsed = terms("quokka -wombat", &[(0, "quokka"), (1, "wombat")]);
        let tokens = term_tokens(&key, &parsed);
        let body =
            |words: &[&str]| key.tokens(TokenKind::BodyLexeme, "simple", words.iter().copied(), 99);
        let at = OffsetDateTime::UNIX_EPOCH;
        assert!(
            fts_score(
                &parsed,
                &tokens,
                &candidate(body(&["quokka"]), vec![], vec![]),
                at
            )
            .is_some()
        );
        assert!(
            fts_score(
                &parsed,
                &tokens,
                &candidate(body(&["quokka", "wombat"]), vec![], vec![]),
                at
            )
            .is_none()
        );
        assert!(
            fts_score(
                &parsed,
                &tokens,
                &candidate(body(&["platypus"]), vec![], vec![]),
                at
            )
            .is_none()
        );
        let either = terms("quokka or wombat", &[(0, "quokka"), (1, "wombat")]);
        let tokens = term_tokens(&key, &either);
        assert!(
            fts_score(
                &either,
                &tokens,
                &candidate(body(&["wombat"]), vec![], vec![]),
                at
            )
            .is_some()
        );
    }

    #[test]
    fn titles_weigh_more_than_bodies_and_age_lowers_the_score() {
        let key = key();
        let parsed = terms("quokka", &[(0, "quokka")]);
        let tokens = term_tokens(&key, &parsed);
        let body = key.tokens(TokenKind::BodyLexeme, "simple", ["quokka"], 9);
        let title = key.tokens(TokenKind::TitleLexeme, "simple", ["quokka"], 9);
        let at = OffsetDateTime::UNIX_EPOCH;
        let in_title = fts_score(&parsed, &tokens, &candidate(vec![], title, vec![]), at).unwrap();
        let in_body = fts_score(
            &parsed,
            &tokens,
            &candidate(body.clone(), vec![], vec![]),
            at,
        )
        .unwrap();
        assert!(in_title > in_body);
        assert!((in_body - 0.55).abs() < 1e-9);
        let later = at + time::Duration::hours(72);
        let older = fts_score(&parsed, &tokens, &candidate(body, vec![], vec![]), later).unwrap();
        assert!((older - 0.425).abs() < 1e-9);
    }

    #[test]
    fn fuzzy_scores_the_share_of_query_grams_from_the_threshold() {
        let key = key();
        let stored = gram_tokens(&key, "Platypus field notes");
        let row = candidate(vec![], vec![], stored);
        assert_eq!(fuzzy_score(&query_grams(&key, "platypus"), &row), Some(1.0));
        assert!(fuzzy_score(&query_grams(&key, "platipus"), &row).is_some());
        assert_eq!(fuzzy_score(&query_grams(&key, "zebra"), &row), None);
        assert_eq!(fuzzy_score(&[], &row), None);
        let cjk = candidate(vec![], vec![], gram_tokens(&key, "你好世界服务器"));
        assert_eq!(fuzzy_score(&query_grams(&key, "世界"), &cjk), Some(1.0));
        assert_eq!(fuzzy_score(&query_grams(&key, "东京"), &cjk), None);
    }

    #[test]
    fn content_is_indexed_up_to_its_first_64_kib_of_characters() {
        let long = "é".repeat(CONTENT_CHARS_MAX + 10);
        assert_eq!(prefix(&long).chars().count(), CONTENT_CHARS_MAX);
        assert_eq!(prefix("short"), "short");
    }
}
