use std::collections::HashSet;

use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::discovery::metas_by_ids;
use crate::types::{InvalidValue, PasteId, PasteMeta};

pub const SIG_LEN: usize = 256;
pub const BANDS: usize = 16;
pub const VALUES: usize = 64;
pub const MIN_EQUAL: usize = 16;
pub const SHOWN: usize = 5;
pub const CANDIDATES: i64 = 500;
pub const INDEX_BATCH: i64 = 50;

#[derive(Clone, PartialEq, Eq)]
pub struct SimilaritySig {
    pub version: i16,
    pub sig: [u8; SIG_LEN],
    pub bands: [i64; BANDS],
}

impl std::fmt::Debug for SimilaritySig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimilaritySig")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

pub(crate) const CURSOR: &str =
    "SELECT seq, at FROM social_cursors WHERE name = 'similar' FOR UPDATE";
pub(crate) const RESET: &str = "UPDATE social_cursors SET seq = $1, at = '2000-01-01 00:00:00+00' \
     WHERE name = 'similar'";
pub(crate) const ADVANCE: &str =
    "UPDATE social_cursors SET at = $1 WHERE name = 'similar' AND at < $1";
pub(crate) const PENDING: &str = "SELECT paste_id, since FROM discovery WHERE since > $1 \
     ORDER BY since, paste_id LIMIT $2";
pub(crate) const SAME_SINCE: &str =
    "SELECT paste_id FROM discovery WHERE since = $1 AND paste_id <> ALL($2) ORDER BY paste_id";
pub(crate) const UPSERT: &str = "INSERT INTO paste_similarity (paste_id, sim_v, sig, bands) \
     SELECT $1, $2, $3, $4 FROM discovery WHERE paste_id = $1 \
     ON CONFLICT (paste_id) DO UPDATE SET sim_v = EXCLUDED.sim_v, sig = EXCLUDED.sig, \
     bands = EXCLUDED.bands";
pub(crate) const DROP: &str = "DELETE FROM paste_similarity WHERE paste_id = $1";
pub(crate) const CANDIDATES_OF: &str = "SELECT s.paste_id, s.sig FROM paste_similarity s \
     JOIN paste_similarity me ON me.paste_id = $1 JOIN discovery d ON d.paste_id = s.paste_id \
     WHERE s.bands && me.bands AND s.sim_v = me.sim_v AND s.paste_id <> $1 \
     ORDER BY d.created_at DESC, s.paste_id DESC LIMIT $2";
pub(crate) const OWN_SIG: &str = "SELECT sig FROM paste_similarity WHERE paste_id = $1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarBatch {
    pub version: i16,
    pub ids: Vec<PasteId>,
    pub through: Option<OffsetDateTime>,
}

pub fn equal_values(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(x, y)| x == y)
        .count()
}

pub(crate) fn rank(own: &[u8], candidates: Vec<(String, Vec<u8>)>) -> Vec<String> {
    let mut scored: Vec<(usize, usize, String)> = candidates
        .into_iter()
        .enumerate()
        .filter(|(_, (_, sig))| sig.len() == SIG_LEN)
        .map(|(recency, (id, sig))| (equal_values(own, &sig), recency, id))
        .filter(|(equal, _, _)| (MIN_EQUAL..VALUES).contains(equal))
        .collect();
    scored.sort_by_key(|(equal, recency, _)| (std::cmp::Reverse(*equal), *recency));
    scored
        .into_iter()
        .take(SHOWN)
        .map(|(_, _, id)| id)
        .collect()
}

fn timed_out(error: &StoreError) -> bool {
    error.db_kind() == Some(crate::error::DbKind::Deadline)
}

async fn candidates(conn: &mut PgConnection, id: &PasteId) -> StoreResult<Option<Vec<String>>> {
    let own: Option<Vec<u8>> = sqlx::query_scalar(OWN_SIG)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(own) = own else {
        return Ok(None);
    };
    let found: Vec<(String, Vec<u8>)> = sqlx::query_as(CANDIDATES_OF)
        .bind(id.as_str())
        .bind(CANDIDATES)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(Some(rank(&own, found)))
}

impl Store {
    pub async fn similar_pending(&self, version: i16, limit: i64) -> StoreResult<SimilarBatch> {
        self.timed("similar_pending", async {
            if version < 1 {
                return Err(StoreError::Invalid(InvalidValue("similarity version")));
            }
            let mut tx = self.begin().await?;
            let (seq, mut at): (i64, OffsetDateTime) = sqlx::query_as(CURSOR)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if seq != i64::from(version) {
                sqlx::query(RESET)
                    .bind(i64::from(version))
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                at = time::macros::datetime!(2000-01-01 00:00 UTC);
            }
            let limit = limit.clamp(1, INDEX_BATCH);
            let rows: Vec<(String, OffsetDateTime)> = sqlx::query_as(PENDING)
                .bind(at)
                .bind(limit)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let through = rows.last().map(|(_, since)| *since);
            let mut ids: Vec<String> = rows.into_iter().map(|(id, _)| id).collect();
            if let Some(through) = through
                && i64::try_from(ids.len()).unwrap_or(0) >= limit
            {
                let rest: Vec<String> = sqlx::query_scalar(SAME_SINCE)
                    .bind(through)
                    .bind(&ids)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                ids.extend(rest);
            }
            tx.commit().await.map_err(db::db)?;
            let ids = ids
                .iter()
                .map(|id| PasteId::parse(id).map_err(|_| db::corrupt_row("paste id")))
                .collect::<StoreResult<Vec<_>>>()?;
            Ok(SimilarBatch {
                version,
                ids,
                through,
            })
        })
        .await
    }

    pub async fn store_similarity(
        &self,
        batch: &SimilarBatch,
        signatures: &[(PasteId, Option<SimilaritySig>)],
    ) -> StoreResult<u64> {
        self.timed("store_similarity", async {
            let wanted: HashSet<&PasteId> = batch.ids.iter().collect();
            let mut tx = self.begin().await?;
            let mut stored = 0;
            for (id, sig) in signatures {
                if !wanted.contains(id) {
                    return Err(StoreError::Invalid(InvalidValue("paste_ids")));
                }
                match sig {
                    Some(sig) if sig.version == batch.version => {
                        stored += sqlx::query(UPSERT)
                            .bind(id.as_str())
                            .bind(sig.version)
                            .bind(sig.sig.as_slice())
                            .bind(sig.bands.as_slice())
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?
                            .rows_affected();
                    }
                    Some(_) => return Err(StoreError::Invalid(InvalidValue("similarity version"))),
                    None => {
                        sqlx::query(DROP)
                            .bind(id.as_str())
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                    }
                }
            }
            if let Some(through) = batch.through {
                sqlx::query(ADVANCE)
                    .bind(through)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(stored)
        })
        .await
    }

    pub async fn similar_pastes(&self, id: &PasteId) -> StoreResult<Vec<PasteMeta>> {
        self.timed("similar_pastes", async {
            let mut tx = self.begin().await?;
            sqlx::query("SET LOCAL statement_timeout = '2s'")
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            let ranked = match candidates(&mut tx, id).await {
                Ok(Some(ranked)) => ranked,
                Ok(None) => return Ok(Vec::new()),
                Err(error) if timed_out(&error) => {
                    tracing::warn!(code = "similar_timeout", "similar pastes timed out");
                    return Ok(Vec::new());
                }
                Err(error) => return Err(error),
            };
            let refs: Vec<&str> = ranked.iter().map(String::as_str).collect();
            let metas = metas_by_ids(self.keys(), &mut tx, &refs).await?;
            tx.commit().await.map_err(db::db)?;
            Ok(metas)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(equal_to: &[u8], equal: usize, salt: u8) -> Vec<u8> {
        let mut out = equal_to.to_vec();
        for value in 0..(VALUES - equal) {
            out[value * 4] ^= salt | 1;
        }
        out
    }

    #[test]
    fn ranking_needs_sixteen_equal_values_and_drops_exact_duplicates() {
        let own: Vec<u8> = (0..SIG_LEN)
            .map(|n| u8::try_from(n % 251).unwrap())
            .collect();
        let candidates = vec![
            ("dup".to_owned(), own.clone()),
            ("far".to_owned(), sig(&own, 15, 3)),
            ("near".to_owned(), sig(&own, 40, 5)),
            ("edge".to_owned(), sig(&own, 16, 7)),
            ("close".to_owned(), sig(&own, 63, 9)),
            ("short".to_owned(), vec![0; 12]),
        ];
        assert_eq!(rank(&own, candidates), ["close", "near", "edge"]);
        assert_eq!(equal_values(&own, &own), VALUES);
    }

    #[test]
    fn ranking_keeps_the_top_five_and_prefers_recent_on_ties() {
        let own = vec![7u8; SIG_LEN];
        let candidates: Vec<(String, Vec<u8>)> = (0..8)
            .map(|n| (format!("p{n}"), sig(&own, 32, 1)))
            .collect();
        assert_eq!(rank(&own, candidates), ["p0", "p1", "p2", "p3", "p4"]);
    }
}
