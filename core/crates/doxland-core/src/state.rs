use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;

use doxland_store::{CursorKey, Store};
use ipnet::IpNet;
use tokio::sync::Semaphore;

use crate::cache::HotCache;
use crate::config::{Config, Secrets};
use crate::dbhealth::DbHealth;
use crate::fallback::{LocalGcra, LocalNonces};
use crate::http::budget::ResponseBudget;
use crate::intel::Slots;
use crate::pages::PageBook;
use crate::principal::Ctx;
use crate::ranks::RankCache;
use crate::valkey::Valkey;

pub const DIFF_CONCURRENCY: usize = 2;
pub const DETECT_CONCURRENCY: usize = 4;
pub const CREATOR_CACHE_ENTRIES: u64 = 16_384;
pub const CREATOR_CACHE_TTL: std::time::Duration = std::time::Duration::from_mins(10);
pub const SCANNER_CONCURRENCY: usize = 16;
pub const PAY_CONCURRENCY: usize = 4;
pub const ANNOUNCER_CONCURRENCY: usize = 8;
pub const NOTIFIER_CONCURRENCY: usize = 4;
pub const CARDS_CONCURRENCY: usize = 8;
pub const UPLOAD_CONCURRENCY: usize = 16;
pub const DISCOVER_TTL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Settings {
    pub secrets: Secrets,
    pub public_base_url: String,
    pub onion_base_url: Option<String>,
    pub trusted_proxies: Vec<IpNet>,
    pub blob_dir: PathBuf,
    pub cache_mb: u32,
    pub page_free_calls: u8,
    pub media: crate::media::MediaConfig,
    pub crew_reserved: Arc<[String]>,
    pub messages_on: bool,
}

impl Settings {
    pub fn from_config(config: &Config) -> Settings {
        Settings {
            secrets: config.secrets.clone(),
            public_base_url: config.public_base_url.clone(),
            onion_base_url: config.onion_base_url.clone(),
            trusted_proxies: config.trusted_proxies.clone(),
            blob_dir: config.blob_dir.clone(),
            cache_mb: config.cache_mb,
            page_free_calls: config.page_free_calls,
            media: config.media.clone(),
            crew_reserved: Arc::from(config.crew_reserved.clone()),
            messages_on: config.messages_on,
        }
    }
}

#[derive(Debug)]
pub struct Inner {
    pub store: Store,
    pub valkey: Valkey,
    pub secrets: Secrets,
    pub public_base_url: String,
    pub onion_base_url: Option<String>,
    pub trusted_proxies: Vec<IpNet>,
    pub blob_dir: PathBuf,
    pub cursor_key: CursorKey,
    pub intel: Slots,
    pub diffs: Arc<Semaphore>,
    pub detections: Arc<Semaphore>,
    pub creators: moka::future::Cache<String, Option<doxland_store::IpHash>>,
    pub scanner: Arc<Semaphore>,
    pub pay: Arc<Semaphore>,
    pub announcer: Arc<Semaphore>,
    pub ranks: RankCache,
    pub internal_uploads: Arc<Semaphore>,
    pub public_uploads: Arc<Semaphore>,
    pub response_budget: Arc<ResponseBudget>,
    pub cache: Arc<HotCache>,
    pub local_limits: LocalGcra,
    pub nonces: LocalNonces,
    pub db: Arc<DbHealth>,
    pub notifier: Arc<Semaphore>,
    pub cards: Arc<Semaphore>,
    pub pages: PageBook,
    pub media: crate::media::Media,
    pub crew_reserved: Arc<[String]>,
    pub messages_on: bool,
    pub discover: moka::future::Cache<u8, Arc<crate::service::discover::Home>>,
    pub events: Arc<crate::api::events::hub::Hub>,
}

#[derive(Debug, Clone)]
pub struct AppState(Arc<Inner>);

impl AppState {
    pub fn new(store: Store, valkey: Valkey, settings: Settings, intel: Slots) -> AppState {
        let cursor_key = CursorKey::new(*settings.secrets.cursor_key.expose());
        AppState(Arc::new(Inner {
            cursor_key,
            store,
            valkey,
            secrets: settings.secrets,
            public_base_url: settings.public_base_url,
            onion_base_url: settings.onion_base_url,
            trusted_proxies: settings.trusted_proxies,
            blob_dir: settings.blob_dir,
            intel,
            diffs: Arc::new(Semaphore::new(DIFF_CONCURRENCY)),
            detections: Arc::new(Semaphore::new(DETECT_CONCURRENCY)),
            creators: moka::future::Cache::builder()
                .max_capacity(CREATOR_CACHE_ENTRIES)
                .time_to_live(CREATOR_CACHE_TTL)
                .build(),
            scanner: Arc::new(Semaphore::new(SCANNER_CONCURRENCY)),
            pay: Arc::new(Semaphore::new(PAY_CONCURRENCY)),
            announcer: Arc::new(Semaphore::new(ANNOUNCER_CONCURRENCY)),
            ranks: RankCache::default(),
            internal_uploads: Arc::new(Semaphore::new(UPLOAD_CONCURRENCY)),
            public_uploads: Arc::new(Semaphore::new(UPLOAD_CONCURRENCY)),
            response_budget: Arc::new(ResponseBudget::default()),
            cache: Arc::new(HotCache::new(settings.cache_mb)),
            local_limits: LocalGcra::default(),
            nonces: LocalNonces::default(),
            db: Arc::new(DbHealth::default()),
            notifier: Arc::new(Semaphore::new(NOTIFIER_CONCURRENCY)),
            cards: Arc::new(Semaphore::new(CARDS_CONCURRENCY)),
            pages: PageBook::new(settings.page_free_calls),
            media: crate::media::Media::new(&settings.media),
            crew_reserved: settings.crew_reserved,
            messages_on: settings.messages_on,
            discover: moka::future::Cache::builder()
                .max_capacity(1)
                .time_to_live(DISCOVER_TTL)
                .build(),
            events: Arc::new(crate::api::events::hub::Hub::default()),
        }))
    }
}

impl Inner {
    pub fn base_url(&self, ctx: &Ctx) -> &str {
        match &self.onion_base_url {
            Some(onion) if ctx.onion => onion,
            _ => &self.public_base_url,
        }
    }
}

impl Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}
