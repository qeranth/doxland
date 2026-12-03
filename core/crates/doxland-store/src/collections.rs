use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::channel;
use crate::db::{self, COLLECTION_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::keys::{Keys, open_text, seal_text};
use crate::pastes::{self, fetch_row, gone_row};
use crate::rows::{PasteRow, listable, paste_columns};
use crate::types::{
    COLLECTION_ITEMS_MAX, COLLECTION_PAGE_SIZE, COLLECTION_PAGES_MAX, COLLECTIONS_MAX, Collection,
    CollectionEntry, CollectionId, CollectionModAction, CollectionPage, CollectionStatus,
    CollectionUpdate, InvalidValue, ItemView, Keyset, ModActor, NewCollection, Page, PageRequest,
    PasteId, PasteStatus, TierRule, UserId, Username, Visibility,
};
use crate::validate;

macro_rules! collection_columns {
    () => {
        "c.id, c.owner_id, c.owner_name, c.title, c.description, c.visibility, c.status, \
         c.created_at, c.updated_at, c.status_changed_at, c.title_sealed, c.description_sealed, \
         c.seal_v, (SELECT ck.wrapped FROM object_keys ck WHERE ck.domain = 5 AND ck.ref = c.id) \
         AS key_wrapped"
    };
}

macro_rules! all_items {
    () => {
        "(SELECT count(*) FROM collection_items ci WHERE ci.collection_id = c.id)::int4 AS items"
    };
}

macro_rules! listable_items {
    () => {
        concat!(
            "(SELECT count(*) FROM collection_items ci JOIN pastes p ON p.id = ci.paste_id \
             WHERE ci.collection_id = c.id AND ",
            listable!("p"),
            ")::int4 AS items"
        )
    };
}

macro_rules! owner_unlisted {
    ($flag:literal, $owner:literal) => {
        concat!(
            "(",
            $flag,
            " AND p.owner_id = ",
            $owner,
            " AND p.status = 'active' AND p.visibility = 'unlisted' \
             AND (p.expires_at IS NULL OR p.expires_at > now()) AND p.consumed_at IS NULL)"
        )
    };
}

pub(crate) const INSERT: &str = concat!(
    "INSERT INTO collections AS c (id, owner_id, owner_name, title, description, \
     title_sealed, description_sealed, visibility) VALUES ($1, $2, $3, '', '', $4, $5, $6) \
     ON CONFLICT (id) DO NOTHING RETURNING ",
    collection_columns!(),
    ", 0::int4 AS items"
);
pub(crate) const SELECT_BY_ID: &str = concat!(
    "SELECT ",
    collection_columns!(),
    ", ",
    all_items!(),
    " FROM collections c WHERE c.id = $1"
);
pub(crate) const LOCK_BY_ID: &str = concat!(
    "SELECT ",
    collection_columns!(),
    ", ",
    all_items!(),
    " FROM collections c WHERE c.id = $1 FOR UPDATE OF c"
);
pub(crate) const UPDATE: &str = concat!(
    "UPDATE collections c SET title = '', description = '', title_sealed = $2, \
     description_sealed = $3, visibility = $4, seal_v = $5, \
     updated_at = greatest(now(), c.updated_at) WHERE c.id = $1 RETURNING ",
    collection_columns!(),
    ", ",
    all_items!()
);
pub(crate) const TOUCH: &str =
    "UPDATE collections SET updated_at = greatest(now(), updated_at) WHERE id = $1";
pub(crate) const COUNT_OWNED: &str = "SELECT count(*) FROM collections WHERE owner_id = $1";
pub(crate) const ITEM_STATE: &str = "SELECT count(*), COALESCE(max(position), 0)::int4, \
     bool_or(paste_id = $2) FROM collection_items WHERE collection_id = $1";
pub(crate) const RENUMBER: &str = "UPDATE collection_items i SET position = r.pos FROM \
     (SELECT paste_id, row_number() OVER (ORDER BY position, paste_id)::int4 AS pos \
      FROM collection_items WHERE collection_id = $1) AS r \
     WHERE i.collection_id = $1 AND i.paste_id = r.paste_id AND i.position <> r.pos";
pub(crate) const INSERT_ITEM: &str = "INSERT INTO collection_items (collection_id, paste_id, \
     position, note, note_sealed) VALUES ($1, $2, $3, '', $4) RETURNING position, added_at";
pub(crate) const MOVE_ITEM: &str = "WITH ordered AS (SELECT paste_id, \
     row_number() OVER (ORDER BY position, paste_id)::int4 AS rn FROM collection_items \
     WHERE collection_id = $1), target AS (SELECT rn FROM ordered WHERE paste_id = $2), \
     placed AS (SELECT o.paste_id, CASE WHEN o.paste_id = $2 THEN $3 \
     WHEN t.rn < $3 AND o.rn > t.rn AND o.rn <= $3 THEN o.rn - 1 \
     WHEN t.rn > $3 AND o.rn >= $3 AND o.rn < t.rn THEN o.rn + 1 ELSE o.rn END AS pos \
     FROM ordered o, target t) \
     UPDATE collection_items i SET position = placed.pos FROM placed \
     WHERE i.collection_id = $1 AND i.paste_id = placed.paste_id AND i.position <> placed.pos";
pub(crate) const REMOVE_ITEM: &str =
    "DELETE FROM collection_items WHERE collection_id = $1 AND paste_id = $2";
pub(crate) const MANAGE_ITEMS: &str = concat!(
    "SELECT ci.position, ci.note, ci.note_sealed, ci.added_at, ",
    paste_columns!(),
    " FROM collection_items ci JOIN pastes p ON p.id = ci.paste_id WHERE ci.collection_id = $1 \
     ORDER BY ci.position, ci.paste_id LIMIT $2 OFFSET $3"
);
pub(crate) const PUBLIC_ITEMS: &str = concat!(
    "SELECT ci.position, ci.note, ci.note_sealed, ci.added_at, ",
    paste_columns!(),
    " FROM collection_items ci JOIN pastes p ON p.id = ci.paste_id WHERE ci.collection_id = $1 \
     AND ((",
    listable!("p"),
    ") OR ",
    owner_unlisted!("$2", "$3"),
    ") ORDER BY ci.position, ci.paste_id LIMIT $4 OFFSET $5"
);
pub(crate) const PUBLIC_COUNT: &str = concat!(
    "SELECT count(*) FROM collection_items ci JOIN pastes p ON p.id = ci.paste_id \
     WHERE ci.collection_id = $1 AND ((",
    listable!("p"),
    ") OR ",
    owner_unlisted!("$2", "$3"),
    ")"
);
pub(crate) const USER_ALL: &str = concat!(
    "SELECT ",
    collection_columns!(),
    ", ",
    all_items!(),
    ", CASE WHEN $2::text IS NULL THEN NULL ELSE EXISTS (SELECT 1 FROM collection_items x \
     WHERE x.collection_id = c.id AND x.paste_id = $2) END AS contains FROM collections c \
     WHERE c.owner_id = $1 AND (c.updated_at, c.id) < (COALESCE($3::timestamptz, 'infinity'), \
     COALESCE($4::text, '')) ORDER BY c.updated_at DESC, c.id DESC LIMIT $5"
);
pub(crate) const USER_PUBLIC: &str = concat!(
    "SELECT ",
    collection_columns!(),
    ", ",
    listable_items!(),
    ", CASE WHEN $2::text IS NULL THEN NULL ELSE EXISTS (SELECT 1 FROM collection_items x \
     WHERE x.collection_id = c.id AND x.paste_id = $2) END AS contains FROM collections c \
     WHERE c.owner_id = $1 AND c.visibility = 'public' AND c.status = 'active' \
     AND (c.updated_at, c.id) < (COALESCE($3::timestamptz, 'infinity'), COALESCE($4::text, '')) \
     ORDER BY c.updated_at DESC, c.id DESC LIMIT $5"
);
pub(crate) const STAFF_ANY: &str = concat!(
    "SELECT ",
    collection_columns!(),
    ", ",
    all_items!(),
    " FROM collections c WHERE (c.created_at, c.id) < (COALESCE($1::timestamptz, 'infinity'), \
     COALESCE($2::text, '')) ORDER BY c.created_at DESC, c.id DESC LIMIT $3"
);
macro_rules! staff_by_status {
    ($status:literal) => {
        concat!(
            "SELECT ",
            collection_columns!(),
            ", ",
            all_items!(),
            " FROM collections c WHERE c.status = '",
            $status,
            "' AND (c.created_at, c.id) < (COALESCE($1::timestamptz, 'infinity'), \
             COALESCE($2::text, '')) ORDER BY c.created_at DESC, c.id DESC LIMIT $3"
        )
    };
}
pub(crate) const STAFF_ACTIVE: &str = staff_by_status!("active");
pub(crate) const STAFF_HIDDEN: &str = staff_by_status!("hidden");
pub(crate) const SET_STATUS: &str = concat!(
    "UPDATE collections c SET status = $2, \
     status_changed_at = CASE WHEN $2 = 'hidden' THEN now() END WHERE c.id = $1 RETURNING ",
    collection_columns!(),
    ", ",
    all_items!()
);

#[derive(sqlx::FromRow)]
pub(crate) struct CollectionRow {
    id: String,
    owner_id: Uuid,
    owner_name: String,
    title: String,
    description: String,
    visibility: String,
    status: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    status_changed_at: Option<OffsetDateTime>,
    title_sealed: Option<Vec<u8>>,
    description_sealed: Option<Vec<u8>>,
    seal_v: i32,
    key_wrapped: Option<Vec<u8>>,
    items: i32,
    #[sqlx(skip)]
    dek: Option<DataKey>,
}

#[derive(sqlx::FromRow)]
struct ListedRow {
    #[sqlx(flatten)]
    collection: CollectionRow,
    contains: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    position: i32,
    note: String,
    note_sealed: Option<Vec<u8>>,
    added_at: OffsetDateTime,
    #[sqlx(flatten)]
    paste: PasteRow,
}

const TABLE: &str = "core.collections";
const ITEMS_TABLE: &str = "core.collection_items";

fn seal_version(row: i32) -> StoreResult<u32> {
    u32::try_from(row).map_err(|_| db::corrupt_row("seal version"))
}

struct SealedTexts {
    title: Option<Vec<u8>>,
    description: Option<Vec<u8>>,
}

async fn collection_key(keys: &Keys, conn: &mut PgConnection, id: &str) -> StoreResult<DataKey> {
    keys.object_key_or_create(conn, Domain::COLLECTION, id)
        .await
}

fn seal_texts(
    dek: &DataKey,
    id: &str,
    version: u32,
    title: &str,
    description: &str,
) -> StoreResult<SealedTexts> {
    Ok(SealedTexts {
        title: seal_text(
            dek,
            SealPurpose::COLLECTION_TITLE,
            &Binding::new(TABLE, "title", id, version),
            title,
        )?,
        description: seal_text(
            dek,
            SealPurpose::COLLECTION_DESCRIPTION,
            &Binding::new(TABLE, "description", id, version),
            description,
        )?,
    })
}

fn note_row(collection: &str, paste: &str) -> String {
    format!("{collection}/{paste}")
}

async fn unlock(keys: &Keys, rows: &mut [&mut CollectionRow]) -> StoreResult<()> {
    let mut wanted: Vec<usize> = Vec::new();
    let mut items: Vec<(Domain, &str, &[u8])> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.dek.is_none()
            && (row.title_sealed.is_some() || row.description_sealed.is_some())
            && let Some(wrapped) = row.key_wrapped.as_deref()
        {
            wanted.push(index);
            items.push((Domain::COLLECTION, row.id.as_str(), wrapped));
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    let opened = keys.unwrap_many(&items).await?;
    for (index, key) in wanted.into_iter().zip(opened) {
        rows[index].dek = Some(key);
    }
    Ok(())
}

impl CollectionRow {
    fn peek(&self) -> StoreResult<Collection> {
        Ok(Collection {
            id: CollectionId::parse(&self.id).map_err(|_| db::corrupt_row("collection id"))?,
            owner_id: UserId(self.owner_id),
            owner_name: Username::parse(&self.owner_name)
                .map_err(|_| db::corrupt_row("owner name"))?,
            title: String::new(),
            description: String::new(),
            visibility: Visibility::parse(&self.visibility)
                .map_err(|_| db::corrupt_row("visibility"))?,
            status: CollectionStatus::parse(&self.status)
                .map_err(|_| db::corrupt_row("collection status"))?,
            items: self.items,
            created_at: self.created_at,
            updated_at: self.updated_at,
            status_changed_at: self.status_changed_at,
        })
    }
}

async fn opened(keys: &Keys, mut row: CollectionRow) -> StoreResult<Collection> {
    unlock(keys, &mut [&mut row]).await?;
    row.into_collection()
}

impl CollectionRow {
    pub(crate) fn into_collection(self) -> StoreResult<Collection> {
        let version = seal_version(self.seal_v)?;
        let title = if self.title_sealed.is_some() {
            open_text(
                self.dek.as_ref(),
                SealPurpose::COLLECTION_TITLE,
                &Binding::new(TABLE, "title", &self.id, version),
                self.title_sealed.as_deref(),
            )?
        } else {
            self.title.clone()
        };
        let description = if self.description_sealed.is_some() {
            open_text(
                self.dek.as_ref(),
                SealPurpose::COLLECTION_DESCRIPTION,
                &Binding::new(TABLE, "description", &self.id, version),
                self.description_sealed.as_deref(),
            )?
        } else {
            self.description.clone()
        };
        let mut collection = self.peek()?;
        collection.title = title;
        collection.description = description;
        Ok(collection)
    }
}

impl EntryRow {
    fn into_entry(self, collection: &str, dek: Option<&DataKey>) -> StoreResult<CollectionEntry> {
        let note = if self.note_sealed.is_some() {
            let row = note_row(collection, &self.paste.id);
            open_text(
                dek,
                SealPurpose::COLLECTION_NOTE,
                &Binding::new(ITEMS_TABLE, "note", &row, 0),
                self.note_sealed.as_deref(),
            )?
        } else {
            self.note
        };
        Ok(CollectionEntry {
            position: self.position,
            note,
            added_at: self.added_at,
            paste: self.paste.into_meta()?,
        })
    }
}

fn updated_keyset(collection: &Collection) -> Keyset {
    Keyset {
        at: collection.updated_at,
        id: collection.id.as_str().to_owned(),
    }
}

fn created_keyset(collection: &Collection) -> Keyset {
    Keyset {
        at: collection.created_at,
        id: collection.id.as_str().to_owned(),
    }
}

async fn fetch_collection(
    conn: &mut PgConnection,
    sql: &'static str,
    id: &CollectionId,
) -> StoreResult<CollectionRow> {
    sqlx::query_as::<_, CollectionRow>(sql)
        .bind(id.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)
}

async fn lock_owned(
    conn: &mut PgConnection,
    id: &CollectionId,
    owner: UserId,
) -> StoreResult<CollectionRow> {
    let row = fetch_collection(conn, LOCK_BY_ID, id).await?;
    if row.owner_id != owner.0 {
        return Err(StoreError::NotFound);
    }
    Ok(row)
}

async fn touch(conn: &mut PgConnection, id: &CollectionId) -> StoreResult<()> {
    sqlx::query(TOUCH)
        .bind(id.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn create(store: &Store, new: &NewCollection) -> StoreResult<Collection> {
    let title = validate::collection_title(&new.title)?;
    let description = validate::collection_description(&new.description)?;
    let mut tx = store.begin().await?;
    db::xact_lock_for(&mut tx, COLLECTION_LOCK, new.owner_id.0).await?;
    let owned: i64 = sqlx::query_scalar(COUNT_OWNED)
        .bind(new.owner_id.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if owned >= COLLECTIONS_MAX {
        return Err(StoreError::LimitExceeded("collections"));
    }
    let tier = channel::rank_for_update(&mut tx, new.owner_id)
        .await?
        .tier();
    if owned >= tier.caps().collections {
        return Err(StoreError::TierLimit {
            rule: TierRule::Collections,
            tier,
        });
    }
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM collections WHERE id = $1)")
        .bind(new.id.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if taken {
        return Err(StoreError::Conflict("id"));
    }
    let dek = collection_key(&store.keys, &mut tx, new.id.as_str()).await?;
    let sealed = seal_texts(&dek, new.id.as_str(), 0, title, description)?;
    let created: Option<CollectionRow> = sqlx::query_as(INSERT)
        .bind(new.id.as_str())
        .bind(new.owner_id.0)
        .bind(new.owner_name.as_str())
        .bind(sealed.title)
        .bind(sealed.description)
        .bind(new.visibility.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut created = created.ok_or(StoreError::Conflict("id"))?;
    created.dek = Some(dek);
    let created = created.into_collection()?;
    tx.commit().await.map_err(db::db)?;
    Ok(created)
}

pub(crate) async fn get(store: &Store, id: &CollectionId) -> StoreResult<Collection> {
    let mut conn = store.acquire().await?;
    let row = fetch_collection(&mut conn, SELECT_BY_ID, id).await?;
    drop(conn);
    opened(&store.keys, row).await
}

pub(crate) async fn update(
    store: &Store,
    id: &CollectionId,
    owner: UserId,
    update: &CollectionUpdate,
) -> StoreResult<Collection> {
    let title = validate::collection_title(&update.title)?;
    let description = validate::collection_description(&update.description)?;
    let mut tx = store.begin().await?;
    let current = lock_owned(&mut tx, id, owner).await?;
    let version = current
        .seal_v
        .checked_add(1)
        .ok_or_else(|| db::corrupt_row("seal version"))?;
    let dek = collection_key(&store.keys, &mut tx, id.as_str()).await?;
    let sealed = seal_texts(
        &dek,
        id.as_str(),
        seal_version(version)?,
        title,
        description,
    )?;
    let mut updated: CollectionRow = sqlx::query_as(UPDATE)
        .bind(id.as_str())
        .bind(sealed.title)
        .bind(sealed.description)
        .bind(update.visibility.as_str())
        .bind(version)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    updated.dek = Some(dek);
    let updated = updated.into_collection()?;
    tx.commit().await.map_err(db::db)?;
    Ok(updated)
}

pub(crate) async fn delete(store: &Store, id: &CollectionId, owner: UserId) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let deleted = sqlx::query("DELETE FROM collections WHERE id = $1 AND owner_id = $2")
        .bind(id.as_str())
        .bind(owner.0)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    if deleted.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    crate::keys::shred(&mut tx, Domain::COLLECTION, &[id.as_str()]).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

fn collectable(row: &PasteRow, owner: UserId) -> StoreResult<()> {
    let own = row.owner_id == Some(owner.0);
    if row.is_bio() && !row.gone_or_deleted() {
        return if own || row.stored_status()? == PasteStatus::Active {
            Err(StoreError::Conflict("not_collectable"))
        } else {
            Err(StoreError::NotFound)
        };
    }
    if row.gone_or_deleted() {
        if !own && row.visibility == Visibility::Private.as_str() {
            return Err(StoreError::NotFound);
        }
        return Err(gone_row(row));
    }
    let status = row.stored_status()?;
    if own {
        return if status == PasteStatus::Active && !row.ephemeral() {
            Ok(())
        } else {
            Err(StoreError::Conflict("not_collectable"))
        };
    }
    if status != PasteStatus::Active || row.visibility == Visibility::Private.as_str() {
        return Err(StoreError::NotFound);
    }
    if row.listable() && !row.ephemeral() {
        Ok(())
    } else {
        Err(StoreError::Conflict("not_collectable"))
    }
}

pub(crate) async fn add_item(
    store: &Store,
    id: &CollectionId,
    owner: UserId,
    paste_id: &PasteId,
    note: &str,
) -> StoreResult<CollectionEntry> {
    let note = validate::collection_note(note)?;
    let mut tx = store.begin().await?;
    lock_owned(&mut tx, id, owner).await?;
    let paste = fetch_row(&mut tx, pastes::SELECT_BY_ID, paste_id).await?;
    collectable(&paste, owner)?;
    let (count, last, present): (i64, i32, Option<bool>) = sqlx::query_as(ITEM_STATE)
        .bind(id.as_str())
        .bind(paste_id.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if present == Some(true) {
        return Err(StoreError::Conflict("duplicate"));
    }
    if count >= COLLECTION_ITEMS_MAX {
        return Err(StoreError::LimitExceeded("collection_items"));
    }
    let tier = channel::rank_for_update(&mut tx, owner).await?.tier();
    if count >= tier.caps().collection_items {
        return Err(StoreError::TierLimit {
            rule: TierRule::Items,
            tier,
        });
    }
    let mut position = last + 1;
    if i64::from(position) > COLLECTION_ITEMS_MAX {
        sqlx::query(RENUMBER)
            .bind(id.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        position = i32::try_from(count + 1).map_err(|_| db::corrupt_row("position"))?;
    }
    let dek = collection_key(&store.keys, &mut tx, id.as_str()).await?;
    let row = note_row(id.as_str(), paste_id.as_str());
    let sealed = seal_text(
        &dek,
        SealPurpose::COLLECTION_NOTE,
        &Binding::new(ITEMS_TABLE, "note", &row, 0),
        note,
    )?;
    let (position, added_at): (i32, OffsetDateTime) = sqlx::query_as(INSERT_ITEM)
        .bind(id.as_str())
        .bind(paste_id.as_str())
        .bind(position)
        .bind(sealed)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    touch(&mut tx, id).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(CollectionEntry {
        position,
        note: note.to_owned(),
        added_at,
        paste: crate::rows::meta(&store.keys, paste).await?,
    })
}

pub(crate) async fn move_item(
    store: &Store,
    id: &CollectionId,
    owner: UserId,
    paste_id: &PasteId,
    position: i32,
) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let collection = lock_owned(&mut tx, id, owner).await?;
    if !(1..=collection.items).contains(&position) {
        return Err(StoreError::Invalid(InvalidValue("position")));
    }
    let present: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM collection_items WHERE collection_id = $1 AND paste_id = $2)",
    )
    .bind(id.as_str())
    .bind(paste_id.as_str())
    .fetch_one(&mut *tx)
    .await
    .map_err(db::db)?;
    if !present {
        return Err(StoreError::NotFound);
    }
    sqlx::query(MOVE_ITEM)
        .bind(id.as_str())
        .bind(paste_id.as_str())
        .bind(position)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    touch(&mut tx, id).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

pub(crate) async fn remove_item(
    store: &Store,
    id: &CollectionId,
    owner: UserId,
    paste_id: &PasteId,
) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    lock_owned(&mut tx, id, owner).await?;
    let removed = sqlx::query(REMOVE_ITEM)
        .bind(id.as_str())
        .bind(paste_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    if removed.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    touch(&mut tx, id).await?;
    tx.commit().await.map_err(db::db)?;
    Ok(())
}

fn pages(visible: i64) -> u32 {
    let size = i64::from(COLLECTION_PAGE_SIZE);
    let pages = (visible + size - 1) / size;
    u32::try_from(pages.clamp(1, i64::from(COLLECTION_PAGES_MAX))).unwrap_or(1)
}

pub(crate) async fn page(
    store: &Store,
    id: &CollectionId,
    view: ItemView,
    page: u32,
) -> StoreResult<CollectionPage> {
    if !(1..=COLLECTION_PAGES_MAX).contains(&page) {
        return Err(StoreError::Invalid(InvalidValue("page")));
    }
    let limit = i64::from(COLLECTION_PAGE_SIZE);
    let offset = i64::from(page - 1) * limit;
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let row = fetch_collection(&mut tx, SELECT_BY_ID, id).await?;
    let mut collection = row.peek()?;
    let (visible, rows): (i64, Vec<EntryRow>) = match view {
        ItemView::Manage => {
            let rows = sqlx::query_as(MANAGE_ITEMS)
                .bind(id.as_str())
                .bind(limit)
                .bind(offset)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            (i64::from(collection.items), rows)
        }
        ItemView::Public => {
            if collection.visibility == Visibility::Private
                || collection.status != CollectionStatus::Active
            {
                return Err(StoreError::NotFound);
            }
            let unlisted = collection.visibility == Visibility::Unlisted;
            let visible: i64 = sqlx::query_scalar(PUBLIC_COUNT)
                .bind(id.as_str())
                .bind(unlisted)
                .bind(collection.owner_id.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            let rows = sqlx::query_as(PUBLIC_ITEMS)
                .bind(id.as_str())
                .bind(unlisted)
                .bind(collection.owner_id.0)
                .bind(limit)
                .bind(offset)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            (visible, rows)
        }
    };
    tx.commit().await.map_err(db::db)?;
    let mut row = row;
    unlock(&store.keys, &mut [&mut row]).await?;
    let dek = row.dek.clone();
    let opened = row.into_collection()?;
    collection.title = opened.title;
    collection.description = opened.description;
    let mut rows = rows;
    crate::rows::unlock_all(&store.keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    collection.items = i32::try_from(visible).map_err(|_| db::corrupt_row("items"))?;
    let entries = rows
        .into_iter()
        .map(|entry| entry.into_entry(id.as_str(), dek.as_ref()))
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(CollectionPage {
        collection,
        entries,
        page,
        pages: pages(visible),
    })
}

pub(crate) async fn of_user(
    store: &Store,
    owner: UserId,
    include_non_public: bool,
    containing: Option<&PasteId>,
    page: &PageRequest,
) -> StoreResult<Page<(Collection, Option<bool>)>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_collection(page)?;
    let sql = if include_non_public {
        USER_ALL
    } else {
        USER_PUBLIC
    };
    let mut conn = store.acquire().await?;
    let mut rows: Vec<ListedRow> = sqlx::query_as(sql)
        .bind(owner.0)
        .bind(containing.map(PasteId::as_str))
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    unlock(
        &store.keys,
        &mut rows
            .iter_mut()
            .map(|row| &mut row.collection)
            .collect::<Vec<_>>(),
    )
    .await?;
    let items = rows
        .into_iter()
        .map(|row| Ok((row.collection.into_collection()?, row.contains)))
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(items, limit, |(collection, _)| {
        updated_keyset(collection)
    }))
}

pub(crate) async fn for_staff(
    store: &Store,
    status: Option<CollectionStatus>,
    page: &PageRequest,
) -> StoreResult<Page<Collection>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_collection(page)?;
    let sql = match status {
        None => STAFF_ANY,
        Some(CollectionStatus::Active) => STAFF_ACTIVE,
        Some(CollectionStatus::Hidden) => STAFF_HIDDEN,
    };
    let mut conn = store.acquire().await?;
    let mut rows: Vec<CollectionRow> = sqlx::query_as(sql)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    unlock(&store.keys, &mut rows.iter_mut().collect::<Vec<_>>()).await?;
    let items = rows
        .into_iter()
        .map(CollectionRow::into_collection)
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(items, limit, created_keyset))
}

const LEGACY: &str = "SELECT id, title, description, seal_v FROM collections \
     WHERE title_sealed IS NULL ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED";
const SEAL_LEGACY: &str = "UPDATE collections SET title = '', description = '', title_sealed = $2, \
     description_sealed = $3 WHERE id = $1";
const LEGACY_NOTES: &str = "SELECT collection_id, paste_id, note FROM collection_items \
     WHERE note <> '' AND note_sealed IS NULL ORDER BY collection_id, paste_id LIMIT $1 \
     FOR UPDATE SKIP LOCKED";
const SEAL_LEGACY_NOTE: &str = "UPDATE collection_items SET note = '', note_sealed = $3 \
     WHERE collection_id = $1 AND paste_id = $2";

pub(crate) async fn seal_legacy(store: &Store, batch: i64) -> StoreResult<u32> {
    let mut tx = store.begin().await?;
    let rows: Vec<(String, String, String, i32)> = sqlx::query_as(LEGACY)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let mut sealed = 0u32;
    for (id, title, description, version) in rows {
        let dek = collection_key(&store.keys, &mut tx, &id).await?;
        let done = seal_texts(&dek, &id, seal_version(version)?, &title, &description)?;
        sqlx::query(SEAL_LEGACY)
            .bind(&id)
            .bind(done.title)
            .bind(done.description)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    let notes: Vec<(String, String, String)> = sqlx::query_as(LEGACY_NOTES)
        .bind(batch)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for (collection, paste, note) in notes {
        let dek = collection_key(&store.keys, &mut tx, &collection).await?;
        let row = note_row(&collection, &paste);
        let done = seal_text(
            &dek,
            SealPurpose::COLLECTION_NOTE,
            &Binding::new(ITEMS_TABLE, "note", &row, 0),
            &note,
        )?;
        sqlx::query(SEAL_LEGACY_NOTE)
            .bind(&collection)
            .bind(&paste)
            .bind(done)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sealed += 1;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(sealed)
}

fn action_name(action: CollectionModAction) -> &'static str {
    match action {
        CollectionModAction::Hide => "collection.hide",
        CollectionModAction::Restore => "collection.restore",
        CollectionModAction::Remove => "collection.remove",
    }
}

pub(crate) async fn moderate(
    store: &Store,
    id: &CollectionId,
    action: CollectionModAction,
    actor: &ModActor,
    reason: &str,
) -> StoreResult<Option<Collection>> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let current = fetch_collection(&mut tx, LOCK_BY_ID, id).await?.peek()?;
    let owner = current.owner_id.0.hyphenated().to_string();
    let (result, details) = match (action, current.status) {
        (CollectionModAction::Hide, CollectionStatus::Active)
        | (CollectionModAction::Restore, CollectionStatus::Hidden) => {
            let to = if action == CollectionModAction::Hide {
                CollectionStatus::Hidden
            } else {
                CollectionStatus::Active
            };
            let row: CollectionRow = sqlx::query_as(SET_STATUS)
                .bind(id.as_str())
                .bind(to.as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            (
                Some(opened(&store.keys, row).await?),
                json!({"owner_id": owner}),
            )
        }
        (CollectionModAction::Remove, _) => {
            sqlx::query("DELETE FROM collections WHERE id = $1")
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            crate::keys::shred(&mut tx, Domain::COLLECTION, &[id.as_str()]).await?;
            (None, json!({"owner_id": owner}))
        }
        _ => return Err(StoreError::Conflict("invalid_transition")),
    };
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: action_name(action),
            target_type: "collection",
            target_id: id.as_str(),
            reason,
            details,
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_cover_the_visible_items() {
        assert_eq!(pages(0), 1);
        assert_eq!(pages(1), 1);
        assert_eq!(pages(50), 1);
        assert_eq!(pages(51), 2);
        assert_eq!(pages(500), 10);
        assert_eq!(pages(10_000), 10);
    }
}
