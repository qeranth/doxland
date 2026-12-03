pub mod crews;
pub mod cursor;
pub mod dm;
pub mod error;
pub mod friends;
#[cfg(feature = "fuzzing")]
pub mod fuzzing;
pub mod groups;
pub mod live;
pub mod media;
pub mod snippet;
pub mod social;
pub mod styles;
pub mod types;

mod api_keys;
mod appeals;
mod audit;
mod bans;
mod blob;
mod blocklist;
mod bookmarks;
mod channel;
mod collections;
mod comments;
mod counters;
mod db;
mod erase;
mod flags;
mod idempotency;
mod inbox;
mod intel;
mod jobs;
mod keys;
mod migrate;
mod notes;
mod outbox;
mod pastes;
pub mod phases;
#[cfg(test)]
mod plans;
mod profile;
mod reports;
mod retention;
mod revisions;
mod rows;
mod seal_migrate;
mod search;
mod search_index;
mod stats;
#[cfg(test)]
mod testkeyd;
mod trending;
mod validate;
mod vault;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sqlx::postgres::{PgConnectOptions, PgConnection, PgPoolOptions};
use sqlx::{Connection, PgPool};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

pub use cursor::{
    CursorKey, decode_cursor, decode_search_cursor, encode_cursor, encode_search_cursor,
};
pub use db::{Mode, READ_STATEMENT_TIMEOUT, SLOW_QUERY, WRITE_STATEMENT_TIMEOUT};
pub use error::{DbKind, StoreError, StoreResult};
pub use idempotency::IdempotentTx;
pub use inbox::PENDING_CAP;
pub use intel::{BACKLOG_COUNT_CAP, BACKLOG_LIMIT_MAX};
pub use jobs::JobListener;
pub use keys::Keys;
pub use seal_migrate::SealReport;
pub use types::*;

const MAX_CONNECTIONS: u32 = 256;

#[derive(Clone)]
pub struct StoreConfig {
    pub database_url: String,
    pub max_connections: u32,
    pub blob_dir: PathBuf,
    pub keys: Keys,
}

impl std::fmt::Debug for StoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreConfig")
            .field("database_url", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .field("blob_dir", &self.blob_dir)
            .field("keys", &self.keys)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pool: PgPool,
    blob_dir: Arc<PathBuf>,
    trace: Option<Arc<str>>,
    deadline: Option<Instant>,
    mode: Mode,
    stats: Arc<stats::Cache>,
    keys: Keys,
}

impl Store {
    pub async fn connect(config: &StoreConfig) -> StoreResult<Store> {
        if !(1..=MAX_CONNECTIONS).contains(&config.max_connections) {
            return Err(StoreError::Invalid(InvalidValue("max connections")));
        }
        let named = |error| StoreError::database("connect", error);
        let options: PgConnectOptions = config.database_url.parse().map_err(named)?;
        let read_budget = format!("{}ms", db::millis(READ_STATEMENT_TIMEOUT));
        let options = options.application_name("doxland-core").options([
            ("search_path", "core"),
            ("lock_timeout", "10s"),
            ("idle_in_transaction_session_timeout", "60s"),
            ("statement_timeout", read_budget.as_str()),
        ]);
        blob::prepare_dir(config.blob_dir.clone()).await?;
        let pool = PgPoolOptions::new()
            .max_connections(config.max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .idle_timeout(Duration::from_mins(10))
            .max_lifetime(Duration::from_mins(30))
            .test_before_acquire(false)
            .before_acquire(|conn, meta| {
                Box::pin(async move {
                    if db::stale(meta.idle_for) {
                        metrics::counter!("doxland_store_acquire_pings_total").increment(1);
                        conn.ping().await?;
                    }
                    Ok(true)
                })
            })
            .connect_with(options)
            .await
            .map_err(named)?;
        Ok(Store::from_pool(
            pool,
            &config.blob_dir,
            config.keys.clone(),
        ))
    }

    pub fn from_pool(pool: PgPool, blob_dir: &Path, keys: Keys) -> Store {
        Store {
            pool,
            blob_dir: Arc::new(blob_dir.to_path_buf()),
            trace: None,
            deadline: None,
            mode: Mode::Write,
            stats: Arc::new(stats::Cache::default()),
            keys,
        }
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    pub fn media(&self) -> media::Media<'_> {
        media::Media::new(self)
    }

    pub fn dm(&self) -> dm::Dm<'_> {
        dm::Dm::new(self)
    }

    pub fn crews(&self) -> crews::Crews<'_> {
        crews::Crews::new(self)
    }

    pub fn friends(&self) -> friends::Friends<'_> {
        friends::Friends::new(self)
    }

    pub fn groups(&self) -> groups::Groups<'_> {
        groups::Groups::new(self)
    }

    pub fn live(&self) -> live::Live<'_> {
        live::Live::new(self)
    }

    pub fn styles(&self) -> styles::Styles<'_> {
        styles::Styles::new(self)
    }

    #[must_use]
    pub fn scoped(
        &self,
        traceparent: Option<&str>,
        deadline: Option<Instant>,
        mode: Mode,
    ) -> Store {
        Store {
            trace: traceparent
                .filter(|value| validate::traceparent(value))
                .map(Arc::from),
            deadline,
            mode,
            ..self.clone()
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub(crate) fn trace(&self) -> Option<&str> {
        self.trace.as_deref()
    }

    pub async fn migrate(&self) -> StoreResult<()> {
        migrate::run(self, &sqlx::migrate!("../../migrations")).await
    }

    pub async fn ping(&self) -> StoreResult<()> {
        let mut conn = self.acquire().await.map_err(|error| error.named("ping"))?;
        let read_only: bool = sqlx::query_scalar(
            "SELECT pg_is_in_recovery() OR current_setting('transaction_read_only') = 'on'",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(|error| StoreError::database("ping", error))?;
        if read_only {
            tracing::warn!(
                code = "database_read_only",
                "the database refuses writes; core is not ready"
            );
            return Err(StoreError::database(
                "ping",
                sqlx::Error::Protocol("database is read-only".to_owned()),
            ));
        }
        Ok(())
    }

    pub async fn reachable(&self) -> StoreResult<()> {
        let options = self.pool.connect_options();
        let named = |error| StoreError::database("reachable", error);
        let mut conn = PgConnection::connect_with(&options).await.map_err(named)?;
        let answered = sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&mut conn)
            .await
            .map_err(named);
        let closed = conn.close().await.map_err(named);
        match answered? {
            1 => closed,
            _ => Err(db::corrupt_row("reachability probe").named("reachable")),
        }
    }

    pub fn pool_stats(&self) -> PoolStats {
        PoolStats {
            size: self.pool.size(),
            idle: u32::try_from(self.pool.num_idle()).unwrap_or(u32::MAX),
        }
    }

    pub async fn create_paste(&self, paste: &NewPaste) -> StoreResult<PasteMeta> {
        self.timed("create_paste", pastes::create(self, paste, None))
            .await
    }

    pub async fn create_paste_keeping(
        &self,
        paste: &NewPaste,
        owner: UserId,
        entry: &[u8],
    ) -> StoreResult<PasteMeta> {
        self.timed(
            "create_paste_keeping",
            pastes::create(self, paste, Some((owner, entry))),
        )
        .await
    }

    pub async fn put_vault_entry(
        &self,
        owner: UserId,
        paste: &PasteId,
        entry: &[u8],
        version: i32,
    ) -> StoreResult<i32> {
        self.timed(
            "put_vault_entry",
            vault::put(self, owner, paste, entry, version),
        )
        .await
    }

    pub async fn vault_entries(
        &self,
        owner: UserId,
        pastes: &[PasteId],
    ) -> StoreResult<Vec<(PasteId, VaultEntry)>> {
        self.timed("vault_entries", vault::of_pastes(self, owner, pastes))
            .await
    }

    pub async fn get_paste(&self, id: &PasteId) -> StoreResult<PasteMeta> {
        self.timed("get_paste", pastes::get(self, id)).await
    }

    pub async fn get_paste_secrets(&self, id: &PasteId) -> StoreResult<PasteSecrets> {
        self.timed("get_paste_secrets", pastes::secrets(self, id))
            .await
    }

    pub async fn creator_address(&self, id: &PasteId) -> StoreResult<Option<IpSubject>> {
        self.timed("creator_address", pastes::creator_address(self, id))
            .await
    }

    pub async fn read_paste_content(&self, id: &PasteId) -> StoreResult<PasteContent> {
        self.timed("read_paste_content", pastes::read_content(self, id))
            .await
    }

    pub async fn read_paste_blob(&self, id: &PasteId) -> StoreResult<PasteBlob> {
        self.timed("read_paste_blob", pastes::read_blob(self, id))
            .await
    }

    pub async fn read_blob(&self, paste: &PasteId, hash: &BlobHash) -> StoreResult<BlobData> {
        self.timed("read_blob", pastes::read_blob_by_hash(self, paste, hash))
            .await
    }

    pub async fn consume(&self, id: &PasteId) -> StoreResult<Consumption> {
        self.timed("consume", pastes::consume(self, id)).await
    }

    pub async fn delete_paste(&self, id: &PasteId, reason: TombstoneReason) -> StoreResult<()> {
        self.timed("delete_paste", pastes::delete(self, id, reason))
            .await
    }

    pub async fn recent_public(&self, limit: u32) -> StoreResult<Vec<PasteMeta>> {
        self.timed("recent_public", pastes::recent_public(self, limit))
            .await
    }

    pub async fn pinned(&self) -> StoreResult<Vec<PasteMeta>> {
        self.timed("pinned", pastes::pinned(self)).await
    }

    pub async fn archive(
        &self,
        kind: Option<Kind>,
        page: &PageRequest,
    ) -> StoreResult<Page<PasteMeta>> {
        self.timed("archive", pastes::archive(self, kind, page))
            .await
    }

    pub async fn user_pastes(
        &self,
        owner: UserId,
        include_non_public: bool,
        page: &PageRequest,
    ) -> StoreResult<Page<PasteMeta>> {
        self.timed(
            "user_pastes",
            pastes::user_pastes(self, owner, include_non_public, page),
        )
        .await
    }

    pub async fn account_summary(&self, owner: UserId) -> StoreResult<AccountSummary> {
        self.timed("account_summary", pastes::account_summary(self, owner))
            .await
    }

    pub async fn search_v2(
        &self,
        query: &str,
        page: &SearchPageRequest,
        kind: Option<Kind>,
    ) -> StoreResult<SearchPage> {
        self.timed("search_v2", search::search_v2(self, query, page, kind))
            .await
    }

    pub async fn blob_intel(&self, hash: &BlobHash, engine: u16) -> StoreResult<Option<IntelRow>> {
        self.timed("blob_intel", intel::blob_intel(self, hash, engine))
            .await
    }

    pub async fn intel_backlog(
        &self,
        engine: u16,
        after: Option<&BacklogCursor>,
        limit: u32,
    ) -> StoreResult<Vec<BacklogItem>> {
        self.timed("intel_backlog", intel::backlog(self, engine, after, limit))
            .await
    }

    pub async fn intel_backlog_count(&self, engine: u16) -> StoreResult<i64> {
        self.timed("intel_backlog_count", intel::backlog_count(self, engine))
            .await
    }

    pub async fn apply_intel(
        &self,
        paste_id: &PasteId,
        blob_hash: &BlobHash,
        row: &IntelRow,
        search_config: SearchConfig,
        content_prefix: &str,
    ) -> StoreResult<IntelApply> {
        self.timed(
            "apply_intel",
            intel::apply(
                self,
                paste_id,
                blob_hash,
                row,
                search_config,
                content_prefix,
            ),
        )
        .await
    }

    pub async fn mod_pastes_with_ips(
        &self,
        status: Option<PasteStatus>,
        page: &PageRequest,
    ) -> StoreResult<Page<(PasteMeta, bool)>> {
        self.timed(
            "mod_pastes_with_ips",
            pastes::mod_pastes_with_ips(self, status, page),
        )
        .await
    }

    pub async fn moderate_paste(
        &self,
        id: &PasteId,
        action: PasteModAction,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<PasteMeta> {
        self.timed(
            "moderate_paste",
            pastes::moderate(self, id, action, actor, reason),
        )
        .await
    }

    pub async fn pin_paste(&self, id: &PasteId, actor: &ModActor) -> StoreResult<()> {
        self.timed("pin_paste", pastes::pin(self, id, actor)).await
    }

    pub async fn unpin_paste(&self, id: &PasteId, actor: &ModActor) -> StoreResult<()> {
        self.timed("unpin_paste", pastes::unpin(self, id, actor))
            .await
    }

    pub async fn list_forks(
        &self,
        id: &PasteId,
        viewer: Option<UserId>,
        staff: bool,
        page: &PageRequest,
    ) -> StoreResult<Page<PasteMeta>> {
        self.timed(
            "list_forks",
            pastes::list_forks(self, id, viewer, staff, page),
        )
        .await
    }

    pub async fn edit_paste(&self, edit: &PasteEdit) -> StoreResult<PasteMeta> {
        self.timed("edit_paste", revisions::edit(self, edit)).await
    }

    pub async fn list_revisions(
        &self,
        id: &PasteId,
    ) -> StoreResult<(PasteMeta, Vec<RevisionMeta>)> {
        self.timed("list_revisions", revisions::list(self, id))
            .await
    }

    pub async fn read_revision(&self, id: &PasteId, rev: i32) -> StoreResult<RevisionContent> {
        self.timed("read_revision", revisions::read(self, id, rev))
            .await
    }

    pub async fn remove_revision(
        &self,
        id: &PasteId,
        rev: i32,
        by: RevisionRemover,
        actor: Option<&ModActor>,
        reason: &str,
    ) -> StoreResult<RevisionMeta> {
        self.timed(
            "remove_revision",
            revisions::remove(self, id, rev, by, actor, reason),
        )
        .await
    }

    pub async fn revision_of_blob(&self, id: &PasteId, hash: &BlobHash) -> StoreResult<Vec<i32>> {
        self.timed("revision_of_blob", revisions::of_blob(self, id, hash))
            .await
    }

    pub async fn revision_by_envelope_id(
        &self,
        id: &PasteId,
        envelope_id: &str,
    ) -> StoreResult<Option<i32>> {
        self.timed(
            "revision_by_envelope_id",
            revisions::by_envelope_id(self, id, envelope_id),
        )
        .await
    }

    pub async fn add_views(&self, views: &[(PasteId, i64)], day: Date) -> StoreResult<u64> {
        self.timed("add_views", counters::add_views(self, views, day))
            .await
    }

    pub async fn add_comment(&self, comment: &NewComment) -> StoreResult<Comment> {
        self.timed("add_comment", comments::add(self, comment))
            .await
    }

    pub async fn get_comment(&self, id: Uuid) -> StoreResult<Comment> {
        self.timed("get_comment", comments::get(self, id)).await
    }

    pub async fn list_comments(
        &self,
        paste_id: &PasteId,
        include_hidden: bool,
        page: &PageRequest,
    ) -> StoreResult<Page<Comment>> {
        self.timed(
            "list_comments",
            comments::list(self, paste_id, include_hidden, page),
        )
        .await
    }

    pub async fn delete_own_comment(&self, id: Uuid, author: UserId) -> StoreResult<()> {
        self.timed("delete_own_comment", comments::delete_own(self, id, author))
            .await
    }

    pub async fn moderate_comment(
        &self,
        id: Uuid,
        action: CommentModAction,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<Comment> {
        self.timed(
            "moderate_comment",
            comments::moderate(self, id, action, actor, reason),
        )
        .await
    }

    pub async fn create_report(&self, report: &NewReport) -> StoreResult<Report> {
        self.timed("create_report", reports::create(self, report))
            .await
    }

    pub async fn get_report(&self, id: Uuid) -> StoreResult<Report> {
        self.timed("get_report", reports::get(self, id)).await
    }

    pub async fn list_reports(
        &self,
        status: Option<ReportStatus>,
        target: Option<&str>,
        page: &PageRequest,
    ) -> StoreResult<Page<Report>> {
        self.timed("list_reports", reports::list(self, status, target, page))
            .await
    }

    pub async fn reports_for_paste(&self, paste_id: &PasteId) -> StoreResult<Vec<Report>> {
        self.timed("reports_for_paste", reports::for_paste(self, paste_id))
            .await
    }

    pub async fn reports_for_collection(&self, id: &CollectionId) -> StoreResult<Vec<Report>> {
        self.timed("reports_for_collection", reports::for_collection(self, id))
            .await
    }

    pub async fn resolve_report(
        &self,
        id: Uuid,
        status: ReportStatus,
        note: &str,
        actor: &ModActor,
    ) -> StoreResult<Report> {
        self.timed(
            "resolve_report",
            reports::resolve(self, id, status, note, actor),
        )
        .await
    }

    pub async fn reveal_review_token(
        &self,
        id: Uuid,
        actor: &ModActor,
    ) -> StoreResult<Option<zeroize::Zeroizing<Vec<u8>>>> {
        self.timed(
            "reveal_review_token",
            reports::reveal_review_token(self, id, actor),
        )
        .await
    }

    pub async fn scan_target(
        &self,
        id: &PasteId,
        revision: Option<i32>,
        engine: u16,
    ) -> StoreResult<ScanTarget> {
        self.timed(
            "scan_target",
            flags::scan_target(self, id, revision, engine),
        )
        .await
    }

    pub async fn add_scan_flag(&self, flag: &NewScanFlag) -> StoreResult<FlagInsert> {
        self.timed("add_scan_flag", flags::add(self, flag)).await
    }

    pub async fn get_scan_flag(&self, id: Uuid) -> StoreResult<ScanFlag> {
        self.timed("get_scan_flag", flags::get(self, id)).await
    }

    pub async fn list_scan_flags(
        &self,
        status: Option<FlagStatus>,
        page: &PageRequest,
    ) -> StoreResult<Page<ScanFlag>> {
        self.timed("list_scan_flags", flags::list(self, status, page))
            .await
    }

    pub async fn flags_for_paste(&self, paste_id: &PasteId) -> StoreResult<Vec<ScanFlag>> {
        self.timed("flags_for_paste", flags::for_paste(self, paste_id))
            .await
    }

    pub async fn resolve_scan_flag(
        &self,
        id: Uuid,
        status: FlagStatus,
        note: &str,
        actor: &ModActor,
    ) -> StoreResult<ScanFlag> {
        self.timed(
            "resolve_scan_flag",
            flags::resolve(self, id, status, note, actor),
        )
        .await
    }

    pub async fn is_blocked(&self, kind: HashKind, hash: &BlobHash) -> StoreResult<bool> {
        self.timed("is_blocked", blocklist::is_blocked(self, kind, hash))
            .await
    }

    pub async fn blocked_matches(
        &self,
        kind: HashKind,
        hashes: &[BlobHash],
    ) -> StoreResult<Vec<BlobHash>> {
        self.timed("blocked_matches", blocklist::matches(self, kind, hashes))
            .await
    }

    pub async fn add_blocked_hash(
        &self,
        entry: &NewBlockedHash,
        actor: &ModActor,
    ) -> StoreResult<BlockedHash> {
        self.timed("add_blocked_hash", blocklist::add(self, entry, actor))
            .await
    }

    pub async fn block_paste_content(
        &self,
        id: &PasteId,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<[(BlockedHash, bool); 2]> {
        self.timed(
            "block_paste_content",
            blocklist::block_paste_content(self, id, actor, reason),
        )
        .await
    }

    pub async fn remove_blocked_hash(
        &self,
        id: Uuid,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<()> {
        self.timed(
            "remove_blocked_hash",
            blocklist::remove(self, id, actor, reason),
        )
        .await
    }

    pub async fn list_blocked_hashes(&self, page: &PageRequest) -> StoreResult<Page<BlockedHash>> {
        self.timed("list_blocked_hashes", blocklist::list(self, page))
            .await
    }

    pub async fn create_api_key(&self, key: &NewApiKey) -> StoreResult<ApiKey> {
        self.timed("create_api_key", api_keys::create(self, key))
            .await
    }

    pub async fn list_api_keys(&self, owner: UserId) -> StoreResult<Vec<ApiKey>> {
        self.timed("list_api_keys", api_keys::list(self, owner))
            .await
    }

    pub async fn find_api_key(&self, hash: &TokenHash) -> StoreResult<Option<ApiKey>> {
        self.timed("find_api_key", api_keys::find(self, hash)).await
    }

    pub async fn touch_api_key(&self, id: Uuid, at: OffsetDateTime) -> StoreResult<()> {
        self.timed("touch_api_key", api_keys::touch(self, id, at))
            .await
    }

    pub async fn revoke_api_key(&self, owner: UserId, id: Uuid) -> StoreResult<()> {
        self.timed("revoke_api_key", api_keys::revoke(self, owner, id))
            .await
    }

    pub async fn revoke_all_api_keys(&self, owner: UserId) -> StoreResult<u64> {
        self.timed("revoke_all_api_keys", api_keys::revoke_all(self, owner))
            .await
    }

    pub async fn add_ban(&self, ban: &NewBan, actor: &ModActor) -> StoreResult<Ban> {
        self.timed("add_ban", bans::add(self, ban, actor)).await
    }

    pub async fn lift_ban(&self, id: Uuid, actor: &ModActor, reason: &str) -> StoreResult<Ban> {
        self.timed("lift_ban", bans::lift(self, id, actor, reason))
            .await
    }

    pub async fn lift_bans_for_subject(
        &self,
        subject: &BanSubject,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<u64> {
        self.timed(
            "lift_bans_for_subject",
            bans::lift_subject(self, subject, actor, reason),
        )
        .await
    }

    pub async fn active_ban(
        &self,
        subjects: &[BanSubject],
        now: OffsetDateTime,
    ) -> StoreResult<Option<Ban>> {
        self.timed("active_ban", bans::active(self, subjects, now))
            .await
    }

    pub async fn list_bans(&self, active_only: bool, page: &PageRequest) -> StoreResult<Page<Ban>> {
        self.timed("list_bans", bans::list(self, active_only, page))
            .await
    }

    pub async fn create_collection(&self, collection: &NewCollection) -> StoreResult<Collection> {
        self.timed("create_collection", collections::create(self, collection))
            .await
    }

    pub async fn get_collection(&self, id: &CollectionId) -> StoreResult<Collection> {
        self.timed("get_collection", collections::get(self, id))
            .await
    }

    pub async fn update_collection(
        &self,
        id: &CollectionId,
        owner: UserId,
        update: &CollectionUpdate,
    ) -> StoreResult<Collection> {
        self.timed(
            "update_collection",
            collections::update(self, id, owner, update),
        )
        .await
    }

    pub async fn delete_collection(&self, id: &CollectionId, owner: UserId) -> StoreResult<()> {
        self.timed("delete_collection", collections::delete(self, id, owner))
            .await
    }

    pub async fn add_collection_item(
        &self,
        id: &CollectionId,
        owner: UserId,
        paste_id: &PasteId,
        note: &str,
    ) -> StoreResult<CollectionEntry> {
        self.timed(
            "add_collection_item",
            collections::add_item(self, id, owner, paste_id, note),
        )
        .await
    }

    pub async fn move_collection_item(
        &self,
        id: &CollectionId,
        owner: UserId,
        paste_id: &PasteId,
        position: i32,
    ) -> StoreResult<()> {
        self.timed(
            "move_collection_item",
            collections::move_item(self, id, owner, paste_id, position),
        )
        .await
    }

    pub async fn remove_collection_item(
        &self,
        id: &CollectionId,
        owner: UserId,
        paste_id: &PasteId,
    ) -> StoreResult<()> {
        self.timed(
            "remove_collection_item",
            collections::remove_item(self, id, owner, paste_id),
        )
        .await
    }

    pub async fn collection_page(
        &self,
        id: &CollectionId,
        view: ItemView,
        page: u32,
    ) -> StoreResult<CollectionPage> {
        self.timed("collection_page", collections::page(self, id, view, page))
            .await
    }

    pub async fn user_collections(
        &self,
        owner: UserId,
        include_non_public: bool,
        containing: Option<&PasteId>,
        page: &PageRequest,
    ) -> StoreResult<Page<(Collection, Option<bool>)>> {
        self.timed(
            "user_collections",
            collections::of_user(self, owner, include_non_public, containing, page),
        )
        .await
    }

    pub async fn mod_collections(
        &self,
        status: Option<CollectionStatus>,
        page: &PageRequest,
    ) -> StoreResult<Page<Collection>> {
        self.timed(
            "mod_collections",
            collections::for_staff(self, status, page),
        )
        .await
    }

    pub async fn moderate_collection(
        &self,
        id: &CollectionId,
        action: CollectionModAction,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<Option<Collection>> {
        self.timed(
            "moderate_collection",
            collections::moderate(self, id, action, actor, reason),
        )
        .await
    }

    pub async fn add_bookmark(&self, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
        self.timed("add_bookmark", bookmarks::add(self, user, paste_id))
            .await
    }

    pub async fn remove_bookmark(&self, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
        self.timed("remove_bookmark", bookmarks::remove(self, user, paste_id))
            .await
    }

    pub async fn is_bookmarked(&self, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
        self.timed("is_bookmarked", bookmarks::contains(self, user, paste_id))
            .await
    }

    pub async fn bookmarks(&self, user: UserId, page: &PageRequest) -> StoreResult<Page<Bookmark>> {
        self.timed("bookmarks", bookmarks::list(self, user, page))
            .await
    }

    pub async fn add_uniques(&self, entries: &[(PasteId, Date, i32)]) -> StoreResult<u64> {
        self.timed("add_uniques", trending::add_uniques(self, entries))
            .await
    }

    pub async fn compute_trending(&self) -> StoreResult<TrendingReport> {
        self.timed("compute_trending", trending::compute(self))
            .await
    }

    pub async fn trending(&self, limit: u32) -> StoreResult<TrendingPage> {
        self.timed("trending", trending::read(self, limit)).await
    }

    pub async fn rollup_stats(&self) -> StoreResult<StatsRollup> {
        self.timed("rollup_stats", stats::rollup(self)).await
    }

    pub async fn public_stats_v2(&self) -> StoreResult<PublicStatsV2> {
        self.timed("public_stats_v2", stats::public_v2(self)).await
    }

    pub async fn create_appeal(
        &self,
        paste_id: &PasteId,
        owner: UserId,
        owner_name: &Username,
        reason: &str,
    ) -> StoreResult<Appeal> {
        self.timed(
            "create_appeal",
            appeals::create(self, paste_id, owner, owner_name, reason),
        )
        .await
    }

    pub async fn paste_appeal(&self, paste_id: &PasteId) -> StoreResult<Option<Appeal>> {
        self.timed("paste_appeal", appeals::latest_for_paste(self, paste_id))
            .await
    }

    pub async fn user_appeals(
        &self,
        owner: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<(Appeal, Option<PasteMeta>)>> {
        self.timed("user_appeals", appeals::of_user(self, owner, page))
            .await
    }

    pub async fn get_appeal(&self, id: Uuid) -> StoreResult<Appeal> {
        self.timed("get_appeal", appeals::get(self, id)).await
    }

    pub async fn list_appeals(
        &self,
        status: Option<AppealStatus>,
        page: &PageRequest,
    ) -> StoreResult<Page<Appeal>> {
        self.timed("list_appeals", appeals::list(self, status, page))
            .await
    }

    pub async fn decide_appeal(
        &self,
        id: Uuid,
        decision: AppealDecision,
        note: &str,
        actor: &ModActor,
    ) -> StoreResult<(Appeal, PasteMeta)> {
        self.timed(
            "decide_appeal",
            appeals::decide(self, id, decision, note, actor),
        )
        .await
    }

    pub async fn add_note(
        &self,
        target: &NoteTarget,
        body: &str,
        actor: &ModActor,
    ) -> StoreResult<ModNote> {
        self.timed("add_note", notes::add(self, target, body, actor))
            .await
    }

    pub async fn list_notes(
        &self,
        target: &NoteTarget,
        page: &PageRequest,
    ) -> StoreResult<Page<ModNote>> {
        self.timed("list_notes", notes::list(self, target, page))
            .await
    }

    pub async fn delete_note(&self, id: Uuid, actor: &ModActor, reason: &str) -> StoreResult<()> {
        self.timed("delete_note", notes::delete(self, id, actor, reason))
            .await
    }

    pub async fn erase_account(&self, owner: UserId, max_pastes: u32) -> StoreResult<EraseReport> {
        self.timed("erase_account", erase::run(self, owner, max_pastes))
            .await
    }

    pub async fn begin_idempotent(
        &self,
        scope: &str,
        key_hash: &[u8; 32],
    ) -> StoreResult<IdempotentTx> {
        self.timed(
            "begin_idempotent",
            idempotency::begin(self, scope, key_hash),
        )
        .await
    }

    pub async fn claim_due_schedules(&self) -> StoreResult<ScheduleTick> {
        self.timed("claim_due_schedules", jobs::claim_due_schedules(self))
            .await
    }

    pub async fn pending_requests(&self, user: UserId) -> StoreResult<PendingRequests> {
        self.timed("pending_requests", inbox::pending(self, user))
            .await
    }

    pub async fn wake_job(&self, kind: &str) -> StoreResult<Wake> {
        self.timed("wake_job", jobs::wake(self, kind)).await
    }

    pub async fn job_listener(&self) -> StoreResult<JobListener> {
        jobs::listener(self).await
    }

    pub async fn enqueue_job(&self, job: &NewJob) -> StoreResult<Option<i64>> {
        self.timed("enqueue_job", jobs::enqueue(self, job)).await
    }

    pub async fn claim_job(
        &self,
        owner: &str,
        default_lease: Duration,
    ) -> StoreResult<Option<ClaimedJob>> {
        self.timed("claim_job", jobs::claim(self, owner, default_lease))
            .await
    }

    pub async fn heartbeat_job(&self, id: i64, owner: &str, lease: Duration) -> StoreResult<bool> {
        self.timed("heartbeat_job", jobs::heartbeat(self, id, owner, lease))
            .await
    }

    pub async fn complete_job(&self, id: i64, owner: &str) -> StoreResult<Completion> {
        self.timed("complete_job", jobs::complete(self, id, owner))
            .await
    }

    pub async fn fail_job(
        &self,
        id: i64,
        owner: &str,
        code: &str,
        delay: Duration,
    ) -> StoreResult<Option<JobState>> {
        self.timed("fail_job", jobs::fail(self, id, owner, code, delay))
            .await
    }

    pub async fn reap_jobs(&self) -> StoreResult<ReapReport> {
        self.timed("reap_jobs", jobs::reap(self)).await
    }

    pub async fn job_counts(&self) -> StoreResult<Vec<JobCount>> {
        self.timed("job_counts", jobs::counts(self)).await
    }

    pub async fn get_job(&self, id: i64) -> StoreResult<Job> {
        self.timed("get_job", jobs::get(self, id)).await
    }

    pub async fn list_jobs(&self, state: JobState, page: &PageRequest) -> StoreResult<Page<Job>> {
        self.timed("list_jobs", jobs::list(self, state, page)).await
    }

    pub async fn retry_job(&self, id: i64, actor: &ModActor) -> StoreResult<Job> {
        self.timed("retry_job", jobs::retry(self, id, actor)).await
    }

    pub async fn claim_outbox(&self, limit: u32) -> StoreResult<Vec<OutboxEvent>> {
        self.timed("claim_outbox", outbox::claim(self, limit)).await
    }

    pub async fn mark_outbox_published(&self, ids: &[i64]) -> StoreResult<()> {
        self.timed("mark_outbox_published", outbox::mark_published(self, ids))
            .await
    }

    pub async fn list_audit(&self, page: SeqPageRequest) -> StoreResult<SeqPage<AuditEntry>> {
        self.timed("list_audit", audit::list(self, page)).await
    }

    pub async fn verify_audit_chain(&self) -> StoreResult<AuditVerification> {
        self.timed("verify_audit_chain", audit::verify(self)).await
    }

    pub async fn run_retention(
        &self,
        now: OffsetDateTime,
        engine: u16,
    ) -> StoreResult<RetentionReport> {
        self.timed("run_retention", retention::run(self, now, engine))
            .await
    }

    pub async fn gc_blobs(&self, now: OffsetDateTime) -> StoreResult<BlobGcReport> {
        self.timed("gc_blobs", retention::gc_blobs(self, now)).await
    }

    pub async fn seal_legacy(
        &self,
        after: Option<&PasteId>,
        batch: u32,
    ) -> StoreResult<(SealReport, Option<PasteId>)> {
        self.timed(
            "seal_legacy",
            seal_migrate::run(self, after, i64::from(batch.clamp(1, 500))),
        )
        .await
    }

    pub async fn public_stats(&self) -> StoreResult<PublicStats> {
        self.timed("public_stats", stats::public(self)).await
    }

    pub async fn mod_stats(&self) -> StoreResult<ModStats> {
        self.timed("mod_stats", stats::moderation(self)).await
    }

    pub async fn apply_rank_push(&self, push: &RankPush) -> StoreResult<RankApply> {
        self.timed("apply_rank_push", channel::apply_rank_push(self, push))
            .await
    }

    pub async fn user_ranks(&self, users: &[UserId]) -> StoreResult<HashMap<UserId, Rank>> {
        self.timed("user_ranks", channel::user_ranks(self, users))
            .await
    }

    pub async fn record_verdict(&self, verdict: &NewVerdict) -> StoreResult<VerdictStored> {
        self.timed("record_verdict", channel::record_verdict(self, verdict))
            .await
    }

    pub async fn channel_feed(&self, after: i64, limit: u32) -> StoreResult<FeedPage> {
        self.timed("channel_feed", channel::feed(self, after, limit))
            .await
    }

    pub async fn channel_facts(&self, ids: &[PasteId]) -> StoreResult<Vec<AnnounceFacts>> {
        self.timed("channel_facts", channel::facts(self, ids)).await
    }

    pub async fn channel_recent(
        &self,
        since: OffsetDateTime,
        page: &PageRequest,
    ) -> StoreResult<Page<RecentPaste>> {
        self.timed("channel_recent", channel::recent(self, since, page))
            .await
    }

    pub async fn channel_state(&self, id: &PasteId) -> StoreResult<ChannelState> {
        self.timed("channel_state", channel::state(self, id)).await
    }

    pub async fn suppress_channel(
        &self,
        id: &PasteId,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<()> {
        self.timed(
            "suppress_channel",
            channel::suppress(self, id, actor, reason),
        )
        .await
    }

    pub async fn unsuppress_channel(
        &self,
        id: &PasteId,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<()> {
        self.timed(
            "unsuppress_channel",
            channel::unsuppress(self, id, actor, reason),
        )
        .await
    }

    pub async fn restrict_channel(
        &self,
        restriction: &NewRestriction,
        actor: &ModActor,
    ) -> StoreResult<Restriction> {
        self.timed(
            "restrict_channel",
            channel::restrict(self, restriction, actor),
        )
        .await
    }

    pub async fn lift_channel_restriction(
        &self,
        id: Uuid,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<Restriction> {
        self.timed(
            "lift_channel_restriction",
            channel::lift_restriction(self, id, actor, reason),
        )
        .await
    }

    pub async fn channel_restrictions(&self, page: &PageRequest) -> StoreResult<Page<Restriction>> {
        self.timed("channel_restrictions", channel::restrictions(self, page))
            .await
    }

    pub async fn channel_restriction_of(&self, user: UserId) -> StoreResult<Option<Restriction>> {
        self.timed(
            "channel_restriction_of",
            channel::restriction_of(self, user),
        )
        .await
    }

    pub async fn set_bio(&self, bio: &NewBio) -> StoreResult<BioResult> {
        self.timed("set_bio", profile::set_bio(self, bio)).await
    }

    pub async fn delete_bio(&self, user: UserId) -> StoreResult<PasteId> {
        self.timed("delete_bio", profile::delete_bio(self, user))
            .await
    }

    pub async fn set_pins(&self, user: UserId, ids: &[PasteId]) -> StoreResult<Vec<PasteMeta>> {
        self.timed("set_pins", profile::set_pins(self, user, ids))
            .await
    }

    pub async fn profile(
        &self,
        user: UserId,
        viewer: Option<UserId>,
        staff: bool,
    ) -> StoreResult<Profile> {
        self.timed("profile", profile::profile(self, user, viewer, staff))
            .await
    }
}
