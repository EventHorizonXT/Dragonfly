//! High-level asynchronous core service facade (`OmniBoxCore`) shared by
//! HarmonyOS NAPI bindings, C-ABI hosts, and native player bridges (SPEC Section 5.5).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use core_config::{
    apply_site_rules, parse_subscription_bytes, ConfigFetcher, ConfigFilterOptions,
    ParsedSubscription,
};
use core_live::{fetch_playlist, EpgCache};
use core_model::{
    AppError, Category, FavoriteItem, LiveGroup, PlayableStream, RepoConfig, RepoIndexEntry,
    RepoRecord, SearchEvent, SiteConfig, VodDetail, VodSummary, WatchHistory,
};
use core_player::{DesktopPlayerBackend, MpvConfig};
use core_spider::{
    create_spider_with_storage, AggregateSearchConfig, AggregateSearcher, SearchTarget,
    SpiderEngine,
};
use core_storage::{RollingLogStore, Storage, SyncReport, WebDavSyncClient, WebDavSyncConfig};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

/// Response payload returned by [`OmniBoxCore::init_app`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitResult {
    pub data_dir: String,
    pub player_backend: String,
    pub active_repo_name: Option<String>,
    pub site_count: usize,
}

/// Response payload returned by [`OmniBoxCore::sync_repo`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncRepoResponse {
    SingleRepo { repo: RepoConfig },
    MultiRepo { repos: Vec<RepoIndexEntry> },
}

/// Snapshot of the active subscription repository and all stored repositories.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStateSnapshot {
    pub active_repo: Option<RepoConfig>,
    pub repos: Vec<RepoRecord>,
}

/// Aggregated search payload returned by [`OmniBoxCore::search_collect`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchCollectResponse {
    pub summary: SearchSummary,
    pub items: Vec<VodSummary>,
}

/// Response payload returned by [`OmniBoxCore::get_home`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeResponse {
    pub categories: Vec<Category>,
    pub items: Vec<VodSummary>,
}

/// Final summary returned when [`OmniBoxCore::search_stream`] finishes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchSummary {
    pub total_sites: usize,
    pub succeeded_sites: usize,
    pub timed_out_sites: usize,
    pub failed_sites: usize,
    pub total_items: usize,
}

/// Stateful cross-platform core coordinator encapsulating all `crates/core-*` modules.
pub struct OmniBoxCore {
    data_dir: PathBuf,
    storage: Storage,
    logs: RollingLogStore,
    epg_cache: Arc<EpgCache>,
    active_repo: RwLock<Option<RepoConfig>>,
    spiders: RwLock<HashMap<String, Arc<dyn SpiderEngine>>>,
    player_backend_name: String,
}

impl OmniBoxCore {
    /// Initializes SQLite storage (`<data_dir>/omnibox.db`), rolling logs, and loads any
    /// previously active subscription repository.
    pub async fn init_app(data_dir: impl Into<PathBuf>) -> Result<(Self, InitResult), AppError> {
        let data_dir = data_dir.into();
        let storage = Storage::open(data_dir.join("omnibox.db"))?;
        let logs = RollingLogStore::open(data_dir.join("logs").join("omnibox.log"))?;
        let player_backend_name = DesktopPlayerBackend::auto(MpvConfig::headless())
            .backend_name()
            .to_string();

        let core = Self {
            data_dir: data_dir.clone(),
            storage,
            logs,
            epg_cache: Arc::new(EpgCache::new()),
            active_repo: RwLock::new(None),
            spiders: RwLock::new(HashMap::new()),
            player_backend_name: player_backend_name.clone(),
        };

        // Restore previously active repo from SQLite cache if present.
        let mut active_repo_name = None;
        let mut site_count = 0usize;
        if let Some(rec) = core.storage.get_active_repo().await? {
            if let Some(raw) = rec.raw_json {
                if let Ok(parsed) = parse_subscription_bytes(
                    raw.as_bytes(),
                    Some("application/json"),
                    &rec.url,
                    Some(&rec.name),
                    &ConfigFilterOptions::default(),
                ) {
                    if let ParsedSubscription::SingleRepo(mut repo) = parsed.subscription {
                        let rules = core.storage.list_site_rules().await.unwrap_or_default();
                        repo.sites = apply_site_rules(repo.sites, &rules);
                        active_repo_name = Some(repo.name.clone());
                        site_count = repo.sites.len();
                        core.install_repo(repo).await;
                    }
                }
            }
        }

        let _ = core.logs.record(
            "INFO",
            "ffi",
            &format!("OmniBoxCore initialized at {}", data_dir.display()),
        );

        let info = InitResult {
            data_dir: data_dir.display().to_string(),
            player_backend: player_backend_name,
            active_repo_name,
            site_count,
        };
        Ok((core, info))
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn epg_cache(&self) -> &Arc<EpgCache> {
        &self.epg_cache
    }

    pub fn player_backend_name(&self) -> &str {
        &self.player_backend_name
    }

    /// Fetches, parses, filters, persists, and activates a TVBox / CatVod subscription URL.
    pub async fn sync_repo(&self, url: &str) -> Result<SyncRepoResponse, AppError> {
        let fetcher = ConfigFetcher::new(Duration::from_secs(10))?;
        let parsed = fetcher
            .fetch_subscription(url, None, &ConfigFilterOptions::default())
            .await?;

        match parsed.subscription {
            ParsedSubscription::MultiRepo { repos, .. } => {
                Ok(SyncRepoResponse::MultiRepo { repos })
            }
            ParsedSubscription::SingleRepo(mut repo) => {
                let rules = self.storage.list_site_rules().await.unwrap_or_default();
                repo.sites = apply_site_rules(repo.sites, &rules);
                self.storage
                    .upsert_repo(RepoRecord {
                        id: repo.id.clone(),
                        name: repo.name.clone(),
                        url: repo.url.clone(),
                        raw_json: Some(parsed.decoded_json),
                        is_active: true,
                        updated_at: Utc::now().timestamp(),
                    })
                    .await?;
                self.install_repo(repo.clone()).await;
                let _ = self.logs.record(
                    "INFO",
                    "ffi",
                    &format!("Synced repo '{}' ({} sites)", repo.name, repo.sites.len()),
                );
                Ok(SyncRepoResponse::SingleRepo { repo })
            }
        }
    }

    /// Returns home categories and featured VOD cards for `site_key`.
    pub async fn get_home(&self, site_key: &str) -> Result<HomeResponse, AppError> {
        let spider = self.get_or_build_spider(site_key).await?;
        let (categories, items) = spider.home().await?;
        Ok(HomeResponse { categories, items })
    }

    /// Returns paginated VOD cards for a category `tid` on `site_key`.
    pub async fn get_category(
        &self,
        site_key: &str,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let spider = self.get_or_build_spider(site_key).await?;
        spider.category(tid, page, filters).await
    }

    /// Streams concurrent multi-site aggregate search events to `callback`.
    pub async fn search_stream<F>(
        &self,
        keyword: &str,
        page: u32,
        callback: F,
    ) -> Result<SearchSummary, AppError>
    where
        F: Fn(SearchEvent) + Send + Sync + 'static,
    {
        let sites = self
            .active_repo
            .read()
            .await
            .as_ref()
            .map(|r| r.sites.clone())
            .unwrap_or_default();

        let mut targets = Vec::new();
        for site in sites {
            if !site.searchable {
                continue;
            }
            if let Ok(engine) = self.get_or_build_spider_from_config(site.clone()).await {
                targets.push(SearchTarget { site, engine });
            }
        }

        let searcher = AggregateSearcher::new(targets, AggregateSearchConfig::default());
        let mut rx = searcher.search_stream(keyword.to_string(), page);
        let mut total_items = 0usize;
        let mut summary = SearchSummary {
            total_sites: 0,
            succeeded_sites: 0,
            timed_out_sites: 0,
            failed_sites: 0,
            total_items: 0,
        };

        while let Some(ev) = rx.recv().await {
            match &ev {
                SearchEvent::SiteResults { items, .. } => total_items += items.len(),
                SearchEvent::Completed {
                    total_sites,
                    succeeded_sites,
                    timed_out_sites,
                    failed_sites,
                } => {
                    summary = SearchSummary {
                        total_sites: *total_sites,
                        succeeded_sites: *succeeded_sites,
                        timed_out_sites: *timed_out_sites,
                        failed_sites: *failed_sites,
                        total_items,
                    };
                }
                _ => {}
            }
            callback(ev);
        }

        Ok(summary)
    }

    /// Fetches full VOD detail & episode lists for `(site_key, vod_id)`.
    pub async fn get_detail(&self, site_key: &str, vod_id: &str) -> Result<VodDetail, AppError> {
        let spider = self.get_or_build_spider(site_key).await?;
        spider.detail(vod_id).await
    }

    /// Resolves a raw episode identifier into a final [`PlayableStream`].
    pub async fn resolve_play(
        &self,
        site_key: &str,
        flag: &str,
        url: &str,
    ) -> Result<PlayableStream, AppError> {
        let spider = self.get_or_build_spider(site_key).await?;
        spider.resolve_play_url(flag, url).await
    }

    /// Persists a `WatchHistory` JSON record to local SQLite.
    pub async fn save_history(&self, history_json: &str) -> Result<(), AppError> {
        let item: WatchHistory = serde_json::from_str(history_json)
            .map_err(|e| AppError::Storage(format!("Invalid WatchHistory JSON payload: {e}")))?;
        self.storage.upsert_history(item).await
    }

    /// Lists saved watch history entries ordered by `updated_at DESC`.
    pub async fn list_history(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<WatchHistory>, AppError> {
        self.storage.list_history(limit, offset).await
    }

    /// Returns the currently active repository (with sites & live sources) and all stored repos.
    pub async fn get_state(&self) -> Result<AppStateSnapshot, AppError> {
        let active_repo = self.active_repo.read().await.clone();
        let repos = self.storage.list_repos().await?;
        Ok(AppStateSnapshot { active_repo, repos })
    }

    /// Runs concurrent aggregate search across searchable sites and collects all items into
    /// a single response (ideal for JNI/thin-shell hosts that avoid cross-thread C callbacks).
    pub async fn search_collect(
        &self,
        keyword: &str,
        page: u32,
    ) -> Result<SearchCollectResponse, AppError> {
        let collected = Arc::new(std::sync::Mutex::new(Vec::<VodSummary>::new()));
        let sink = Arc::clone(&collected);
        let summary = self
            .search_stream(keyword, page, move |ev| {
                if let SearchEvent::SiteResults { items, .. } = ev {
                    if let Ok(mut guard) = sink.lock() {
                        guard.extend(items);
                    }
                }
            })
            .await?;
        let items = collected.lock().map(|g| g.clone()).unwrap_or_default();
        Ok(SearchCollectResponse { summary, items })
    }

    /// Lists saved favorites ordered by `created_at DESC`.
    pub async fn list_favorites(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<FavoriteItem>, AppError> {
        self.storage.list_favorites(limit, offset).await
    }

    /// Toggles a `FavoriteItem` JSON record in local SQLite.
    /// Returns `true` if now favorited, `false` if removed.
    pub async fn toggle_favorite(&self, favorite_json: &str) -> Result<bool, AppError> {
        let item: FavoriteItem = serde_json::from_str(favorite_json)
            .map_err(|e| AppError::Storage(format!("Invalid FavoriteItem JSON payload: {e}")))?;
        if self
            .storage
            .is_favorite(&item.site_key, &item.vod_id)
            .await?
        {
            self.storage
                .remove_favorite(&item.site_key, &item.vod_id)
                .await?;
            Ok(false)
        } else {
            self.storage.add_favorite(item).await?;
            Ok(true)
        }
    }

    /// Persists a `FavoriteItem` JSON record to local SQLite.
    pub async fn add_favorite(&self, favorite_json: &str) -> Result<(), AppError> {
        let item: FavoriteItem = serde_json::from_str(favorite_json)
            .map_err(|e| AppError::Storage(format!("Invalid FavoriteItem JSON payload: {e}")))?;
        self.storage.add_favorite(item).await
    }

    /// Fetches and parses a remote IPTV M3U/TXT playlist.
    pub async fn load_live_playlist(&self, url: &str) -> Result<Vec<LiveGroup>, AppError> {
        let parsed = fetch_playlist(url, None, Duration::from_secs(10)).await?;
        Ok(parsed.groups)
    }

    /// Executes bidirectional WebDAV Last-Write-Wins sync using the JSON config.
    pub async fn sync_webdav(
        &self,
        config_json: &str,
        device_id: &str,
    ) -> Result<SyncReport, AppError> {
        let cfg: WebDavSyncConfig = serde_json::from_str(config_json).map_err(|e| {
            AppError::Storage(format!("Invalid WebDavSyncConfig JSON payload: {e}"))
        })?;
        let client = WebDavSyncClient::default();
        client
            .sync_bidirectional(&self.storage, &cfg, device_id)
            .await
    }

    async fn install_repo(&self, repo: RepoConfig) {
        *self.active_repo.write().await = Some(repo);
        self.spiders.write().await.clear();
    }

    async fn get_or_build_spider(&self, site_key: &str) -> Result<Arc<dyn SpiderEngine>, AppError> {
        if let Some(existing) = self.spiders.read().await.get(site_key).cloned() {
            return Ok(existing);
        }
        let site = self
            .active_repo
            .read()
            .await
            .as_ref()
            .and_then(|repo| repo.sites.iter().find(|s| s.key == site_key).cloned())
            .ok_or_else(|| AppError::Spider {
                site_key: site_key.to_string(),
                message: format!("Unknown site_key '{site_key}' in active repository"),
            })?;
        self.get_or_build_spider_from_config(site).await
    }

    async fn get_or_build_spider_from_config(
        &self,
        site: SiteConfig,
    ) -> Result<Arc<dyn SpiderEngine>, AppError> {
        if let Some(existing) = self.spiders.read().await.get(&site.key).cloned() {
            return Ok(existing);
        }
        let key = site.key.clone();
        let engine =
            create_spider_with_storage(site, Duration::from_secs(8), Some(self.storage.clone()))?;
        self.spiders.write().await.insert(key, Arc::clone(&engine));
        Ok(engine)
    }
}
