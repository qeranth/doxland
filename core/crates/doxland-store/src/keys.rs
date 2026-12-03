use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use doxland_seal::client::{Keyd, KeydError, KeydState};
use doxland_seal::dxs1::{self, Binding};
use doxland_seal::proto::Status;
use doxland_seal::registry::Purpose;
use doxland_seal::search::SearchKey;
use doxland_seal::similar::SimilarKey;
use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, Domain, EpochKey, PurposeKeyId, SealError, Wrapped};
use sqlx::PgConnection;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};

const OBJECT_KEY: &str = "SELECT wrapped FROM object_keys WHERE domain = $1 AND ref = $2";
const INSERT_OBJECT_KEY: &str = "INSERT INTO object_keys (domain, ref, gen, wrapped) \
     VALUES ($1, $2, $3, $4) ON CONFLICT (domain, ref) DO NOTHING RETURNING wrapped";
const SHRED: &str = "DELETE FROM object_keys WHERE domain = $1 AND ref = ANY($2)";
const STALE: &str = "SELECT gen, domain, ref, wrapped FROM object_keys WHERE gen < $1 \
     AND (gen, domain, ref) > ($3, $4::int2, $5) ORDER BY gen, domain, ref LIMIT $2";
const MOVE: &str = "UPDATE object_keys SET wrapped = $4, gen = $5 \
     WHERE domain = $1 AND ref = $2 AND wrapped = $3";
const HELD: &str = "SELECT gen, domain, count(*) FROM object_keys WHERE gen < $1 \
     GROUP BY gen, domain ORDER BY gen, domain";
pub const REWRAP_BATCH_MAX: i64 = 256;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rewrapped {
    pub selected: u64,
    pub moved: u64,
    pub skipped: u64,
    pub failed: u64,
    pub busy: bool,
    pub last: Option<RewrapCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewrapCursor {
    generation: i32,
    domain: i16,
    reference: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldKeys {
    pub generation: u32,
    pub domain: Domain,
    pub rows: u64,
}

type StaleRow = (i32, i16, String, Vec<u8>);

#[derive(Clone)]
pub struct Keys {
    keyd: Keyd,
    derived: Arc<Mutex<Derived>>,
}

#[derive(Default)]
struct Derived {
    ids: HashMap<u32, Arc<CoreIds>>,
    search: HashMap<u32, Arc<SearchKey>>,
    similar: HashMap<u32, Arc<SimilarKey>>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys")
            .field("keyd", &self.keyd)
            .finish_non_exhaustive()
    }
}

pub(crate) const TAG_VERSIONS_MAX: usize = 8;

#[derive(Clone)]
pub(crate) struct TagSet {
    current: Arc<CoreIds>,
    versions: Vec<Arc<CoreIds>>,
}

impl std::fmt::Debug for TagSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TagSet")
            .field("versions", &self.versions.len())
            .finish_non_exhaustive()
    }
}

fn tag_version(ids: &CoreIds) -> StoreResult<i16> {
    i16::try_from(ids.version())
        .ok()
        .filter(|version| *version >= 1)
        .ok_or(StoreError::Keys)
}

impl TagSet {
    pub(crate) fn current(&self) -> &CoreIds {
        &self.current
    }

    pub(crate) fn current_v(&self) -> i16 {
        tag_version(self.current()).unwrap_or(1)
    }

    pub(crate) fn every(&self, tag: impl Fn(&CoreIds) -> [u8; 32]) -> Vec<Vec<u8>> {
        self.versions.iter().map(|ids| tag(ids).to_vec()).collect()
    }
}

pub(crate) fn keyd_error(error: KeydError) -> StoreError {
    match error {
        KeydError::Sealed | KeydError::Unreachable | KeydError::Protocol => StoreError::Keys,
        KeydError::Status(_) | KeydError::Seal(_) => db::corrupt_row("object key"),
    }
}

pub(crate) fn sealed_error(_: SealError) -> StoreError {
    db::corrupt_row("sealed value")
}

impl Keys {
    pub fn new(keyd: Keyd) -> Keys {
        Keys {
            keyd,
            derived: Arc::new(Mutex::new(Derived::default())),
        }
    }

    pub fn keyd(&self) -> &Keyd {
        &self.keyd
    }

    pub fn ready(&self) -> bool {
        self.keyd.state() == KeydState::Unsealed
    }

    pub fn serving(&self) -> bool {
        self.keyd.serving()
    }

    fn derived(&self) -> std::sync::MutexGuard<'_, Derived> {
        self.derived.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn core_ids(&self) -> StoreResult<Arc<CoreIds>> {
        let (version, key) = self
            .keyd
            .purpose_key(PurposeKeyId::CoreIds, 0)
            .await
            .map_err(keyd_error)?;
        if let Some(found) = self.derived().ids.get(&version) {
            return Ok(Arc::clone(found));
        }
        let ids = Arc::new(CoreIds::new(&key, version).map_err(sealed_error)?);
        self.derived().ids.insert(version, Arc::clone(&ids));
        Ok(ids)
    }

    pub async fn core_ids_versions(&self) -> StoreResult<Vec<Arc<CoreIds>>> {
        let current = self.core_ids().await?;
        let mut out = vec![Arc::clone(&current)];
        let mut version = current.version();
        while version > 1 && out.len() < TAG_VERSIONS_MAX {
            version -= 1;
            let cached = self.derived().ids.get(&version).map(Arc::clone);
            if let Some(found) = cached {
                out.push(found);
                continue;
            }
            match self.keyd.purpose_key(PurposeKeyId::CoreIds, version).await {
                Ok((got, key)) if got == version => {
                    let ids = Arc::new(CoreIds::new(&key, version).map_err(sealed_error)?);
                    self.derived().ids.insert(version, Arc::clone(&ids));
                    out.push(ids);
                }
                Ok(_) => return Err(StoreError::Keys),
                Err(KeydError::Status(_)) => break,
                Err(error) => return Err(keyd_error(error)),
            }
        }
        Ok(out)
    }

    pub(crate) async fn tag_set(&self) -> StoreResult<TagSet> {
        let versions = self.core_ids_versions().await?;
        let current = versions.first().map(Arc::clone).ok_or(StoreError::Keys)?;
        if versions.len() > TAG_VERSIONS_MAX {
            return Err(StoreError::Keys);
        }
        for ids in &versions {
            tag_version(ids)?;
        }
        Ok(TagSet { current, versions })
    }

    pub async fn search(&self, version: u32) -> StoreResult<Arc<SearchKey>> {
        let (got, key) = self
            .keyd
            .purpose_key(PurposeKeyId::CoreSearch, version)
            .await
            .map_err(keyd_error)?;
        if let Some(found) = self.derived().search.get(&got) {
            return Ok(Arc::clone(found));
        }
        let derived = Arc::new(SearchKey::new(&key, got).map_err(sealed_error)?);
        self.derived().search.insert(got, Arc::clone(&derived));
        Ok(derived)
    }

    pub async fn similar(&self, version: u32) -> StoreResult<Arc<SimilarKey>> {
        let (got, key) = self
            .keyd
            .purpose_key(PurposeKeyId::CoreSimilar, version)
            .await
            .map_err(keyd_error)?;
        if let Some(found) = self.derived().similar.get(&got) {
            return Ok(Arc::clone(found));
        }
        let derived = Arc::new(SimilarKey::new(&key, got).map_err(sealed_error)?);
        self.derived().similar.insert(got, Arc::clone(&derived));
        Ok(derived)
    }

    pub async fn epoch(&self, key: PurposeKeyId, number: u32) -> StoreResult<EpochKey> {
        self.keyd.epoch_key(key, number).await.map_err(keyd_error)
    }

    pub fn forget_derived(&self) {
        let mut derived = self.derived();
        derived.ids.clear();
        derived.search.clear();
        derived.similar.clear();
    }

    pub(crate) async fn object_key(
        &self,
        conn: &mut PgConnection,
        domain: Domain,
        reference: &str,
    ) -> StoreResult<Option<DataKey>> {
        let wrapped: Option<Vec<u8>> = sqlx::query_scalar(OBJECT_KEY)
            .bind(i16::from(domain.id()))
            .bind(reference)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
        match wrapped {
            Some(bytes) => self.unwrap(domain, reference, &bytes).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) async fn object_key_or_create(
        &self,
        conn: &mut PgConnection,
        domain: Domain,
        reference: &str,
    ) -> StoreResult<DataKey> {
        if let Some(found) = self.object_key(conn, domain, reference).await? {
            return Ok(found);
        }
        let (dek, wrapped) = self
            .keyd
            .new_dek(domain, reference)
            .await
            .map_err(keyd_error)?;
        let inserted: Option<Vec<u8>> = sqlx::query_scalar(INSERT_OBJECT_KEY)
            .bind(i16::from(domain.id()))
            .bind(reference)
            .bind(i32::try_from(wrapped.generation()).map_err(|_| db::corrupt_row("generation"))?)
            .bind(wrapped.as_bytes().as_slice())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
        if inserted.is_some() {
            return Ok(dek);
        }
        self.object_key(conn, domain, reference)
            .await?
            .ok_or_else(|| db::corrupt_row("object key"))
    }

    pub(crate) async fn unwrap(
        &self,
        domain: Domain,
        reference: &str,
        wrapped: &[u8],
    ) -> StoreResult<DataKey> {
        let wrapped = Wrapped::parse(wrapped).map_err(|_| db::corrupt_row("object key"))?;
        self.keyd
            .unwrap(domain, reference, &wrapped)
            .await
            .map_err(keyd_error)
    }

    pub(crate) async fn unwrap_many(
        &self,
        items: &[(Domain, &str, &[u8])],
    ) -> StoreResult<Vec<DataKey>> {
        let mut parsed = Vec::with_capacity(items.len());
        for (domain, reference, wrapped) in items {
            parsed.push((
                *domain,
                *reference,
                Wrapped::parse(wrapped).map_err(|_| db::corrupt_row("object key"))?,
            ));
        }
        self.keyd
            .unwrap_many(&parsed)
            .await
            .map_err(keyd_error)?
            .into_iter()
            .map(|key| key.map_err(keyd_error))
            .collect()
    }
}

pub(crate) async fn shred(
    conn: &mut PgConnection,
    domain: Domain,
    refs: &[&str],
) -> StoreResult<u64> {
    if refs.is_empty() {
        return Ok(0);
    }
    let done = sqlx::query(SHRED)
        .bind(i16::from(domain.id()))
        .bind(refs)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(done.rows_affected())
}

pub(crate) async fn seal_row_text(
    keys: &Keys,
    conn: &mut PgConnection,
    domain: Domain,
    purpose: Purpose,
    binding: &Binding<'_>,
    text: &str,
) -> StoreResult<Option<Vec<u8>>> {
    let dek = keys.object_key_or_create(conn, domain, binding.row).await?;
    seal_text(&dek, purpose, binding, text)
}

pub(crate) async fn open_row_text(
    keys: &Keys,
    domain: Domain,
    purpose: Purpose,
    binding: &Binding<'_>,
    sealed: Option<&[u8]>,
    wrapped: Option<&[u8]>,
) -> StoreResult<String> {
    let (Some(sealed), Some(wrapped)) = (sealed, wrapped) else {
        return Ok(String::new());
    };
    let mut opened = keys.unwrap_many(&[(domain, binding.row, wrapped)]).await?;
    let dek = opened.pop().ok_or_else(|| db::corrupt_row("object key"))?;
    open_text(Some(&dek), purpose, binding, Some(sealed))
}

pub(crate) fn seal_text(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    text: &str,
) -> StoreResult<Option<Vec<u8>>> {
    if text.is_empty() {
        return Ok(None);
    }
    dxs1::seal(dek, purpose, binding, text.as_bytes())
        .map(Some)
        .map_err(|_| StoreError::Invalid(crate::types::InvalidValue("sealed text")))
}

pub(crate) fn seal_bytes(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    data: &[u8],
) -> StoreResult<Vec<u8>> {
    dxs1::seal(dek, purpose, binding, data)
        .map_err(|_| StoreError::Invalid(crate::types::InvalidValue("sealed value")))
}

pub(crate) fn open_text(
    dek: Option<&DataKey>,
    purpose: Purpose,
    binding: &Binding<'_>,
    sealed: Option<&[u8]>,
) -> StoreResult<String> {
    match (sealed, dek) {
        (None, _) => Ok(String::new()),
        (Some(record), Some(dek)) => {
            dxs1::open_text(dek, purpose, binding, record).map_err(sealed_error)
        }
        (Some(_), None) => Err(db::corrupt_row("object key")),
    }
}

pub(crate) fn open_bytes(
    dek: &DataKey,
    purpose: Purpose,
    binding: &Binding<'_>,
    sealed: &[u8],
) -> StoreResult<Vec<u8>> {
    dxs1::open(dek, purpose, binding, sealed)
        .map(|data| data.to_vec())
        .map_err(sealed_error)
}

fn domain_of(id: i16) -> StoreResult<Domain> {
    u8::try_from(id)
        .map(Domain::new)
        .map_err(|_| db::corrupt_row("key domain"))
}

impl Store {
    pub async fn rewrap_keys(
        &self,
        current: u32,
        after: Option<&RewrapCursor>,
        limit: i64,
    ) -> StoreResult<Rewrapped> {
        let current = i32::try_from(current).map_err(|_| db::corrupt_row("generation"))?;
        let limit = limit.clamp(1, REWRAP_BATCH_MAX);
        self.timed("rewrap_keys", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<StaleRow> = sqlx::query_as(STALE)
                .bind(current)
                .bind(limit)
                .bind(after.map_or(0, |cursor| cursor.generation))
                .bind(after.map_or(0, |cursor| cursor.domain))
                .bind(after.map_or("", |cursor| cursor.reference.as_str()))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let mut out = Rewrapped {
                selected: u64::try_from(rows.len()).unwrap_or(u64::MAX),
                last: rows
                    .last()
                    .map(|(generation, domain, reference, _)| RewrapCursor {
                        generation: *generation,
                        domain: *domain,
                        reference: reference.clone(),
                    }),
                ..Rewrapped::default()
            };
            let mut items = Vec::with_capacity(rows.len());
            let mut kept = Vec::with_capacity(rows.len());
            for (_, domain, reference, wrapped) in &rows {
                match (Wrapped::parse(wrapped), domain_of(*domain)) {
                    (Ok(parsed), Ok(domain_id)) => {
                        items.push((domain_id, reference.as_str(), parsed));
                        kept.push((domain, reference, wrapped));
                    }
                    _ => out.failed += 1,
                }
            }
            if items.is_empty() {
                return Ok(out);
            }
            let results = match self.keys.keyd.rewrap(&items).await {
                Ok(results) => results,
                Err(KeydError::Status(Status::Busy)) => {
                    out.busy = true;
                    return Ok(out);
                }
                Err(error) => return Err(keyd_error(error)),
            };
            if results.len() != kept.len() {
                return Err(StoreError::Keys);
            }
            for ((domain, reference, old), result) in kept.into_iter().zip(results) {
                let fresh = match result {
                    Ok(fresh) => fresh,
                    Err(KeydError::Status(Status::Busy)) => {
                        out.busy = true;
                        continue;
                    }
                    Err(_) => {
                        out.failed += 1;
                        continue;
                    }
                };
                let generation =
                    i32::try_from(fresh.generation()).map_err(|_| db::corrupt_row("generation"))?;
                if generation < current {
                    out.failed += 1;
                    continue;
                }
                let moved = sqlx::query(MOVE)
                    .bind(domain)
                    .bind(reference)
                    .bind(old)
                    .bind(fresh.as_bytes().as_slice())
                    .bind(generation)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if moved == 1 {
                    out.moved += 1;
                } else {
                    out.skipped += 1;
                }
            }
            Ok(out)
        })
        .await
    }

    pub async fn held_keys(&self, current: u32) -> StoreResult<Vec<HeldKeys>> {
        let current = i32::try_from(current).map_err(|_| db::corrupt_row("generation"))?;
        self.timed("held_keys", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<(i32, i16, i64)> = sqlx::query_as(HELD)
                .bind(current)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            rows.into_iter()
                .map(|(generation, domain, rows)| {
                    Ok(HeldKeys {
                        generation: u32::try_from(generation)
                            .map_err(|_| db::corrupt_row("generation"))?,
                        domain: domain_of(domain)?,
                        rows: u64::try_from(rows).unwrap_or(0),
                    })
                })
                .collect()
        })
        .await
    }
}
