//! High-level asynchronous core service facade (`OmniBoxCore`) shared by
//! HarmonyOS NAPI bindings, C-ABI hosts, and native player bridges (SPEC Section 5.5).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, Utc};
use core_config::{
    apply_site_rules, parse_subscription_bytes, ConfigFetcher, ConfigFilterOptions,
    ParsedSubscription,
};
use core_live::{
    fetch_epg_for_channel, fetch_playlist_with_headers, fetch_xmltv_epg, is_per_channel_epg_url,
    probe_channels_with_headers, EpgCache, DEFAULT_PROBE_CONCURRENCY, DEFAULT_PROBE_TIMEOUT,
};
use core_model::{
    AppError, Category, EpgProgram, FavoriteItem, LiveGroup, PlayableStream, ProbeResult,
    RepoConfig, RepoIndexEntry, RepoRecord, SearchEvent, SiteConfig, SiteRule, UpdateAsset,
    UpdateCheckResult, UpdateDownloadProgress, UpdateDownloadRoute, UpdatePlatform,
    UpdatePreferences, VodDetail, VodSummary, WatchHistory,
};
use core_spider::{
    create_spider_with_storage, is_searchable_for_aggregate, resolve_play_via_parses,
    set_remote_jar_bridge, AggregateSearchConfig, AggregateSearcher, SearchTarget, SpiderEngine,
};
use core_storage::{RollingLogStore, Storage, SyncReport, WebDavSyncClient, WebDavSyncConfig};
use core_update::{
    check_update as run_update_check, load_update_preferences, save_update_preferences,
    UpdateDownloadManager, UpdateServiceConfig,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

/// Response payload returned by [`OmniBoxCore::init_app`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitResult {
    pub data_dir: String,
    pub player_backend: String,
    pub active_repo_name: Option<String>,
    pub site_count: usize,
}

/// Response payload returned by [`OmniBoxCore::sync_repo`].
#[allow(clippy::large_enum_variant)]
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
    #[serde(default)]
    pub home_site_key: Option<String>,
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
    epg_templates: RwLock<Vec<String>>,
    active_repo: RwLock<Option<RepoConfig>>,
    spiders: RwLock<HashMap<String, Arc<dyn SpiderEngine>>>,
    update_manager: Arc<UpdateDownloadManager>,
    update_prefs_lock: Mutex<()>,
    player_backend_name: String,
}

impl OmniBoxCore {
    /// Initializes SQLite storage (`<data_dir>/omnibox.db`), rolling logs, and loads any
    /// previously active subscription repository.
    pub async fn init_app(data_dir: impl Into<PathBuf>) -> Result<(Self, InitResult), AppError> {
        Self::init_app_with_update_config(data_dir, UpdateServiceConfig::default()).await
    }

    /// Initializes `OmniBoxCore` with a custom [`UpdateServiceConfig`] (primarily for tests).
    pub async fn init_app_with_update_config(
        data_dir: impl Into<PathBuf>,
        update_config: UpdateServiceConfig,
    ) -> Result<(Self, InitResult), AppError> {
        let data_dir = data_dir.into();
        let storage = Storage::open(data_dir.join("omnibox.db"))?;
        let logs = RollingLogStore::open(data_dir.join("logs").join("omnibox.log"))?;
        let player_backend_name = "native".to_string();

        let core = Self {
            data_dir: data_dir.clone(),
            storage,
            logs,
            epg_cache: Arc::new(EpgCache::new()),
            epg_templates: RwLock::new(Vec::new()),
            active_repo: RwLock::new(None),
            spiders: RwLock::new(HashMap::new()),
            update_manager: Arc::new(UpdateDownloadManager::with_config(update_config)),
            update_prefs_lock: Mutex::new(()),
            player_backend_name: player_backend_name.clone(),
        };

        // Restore pre-configured cloud-drive credentials & optional Android LAN T4 Spider Bridge.
        core.sync_cloud_credentials_from_storage().await;
        core.sync_remote_jar_bridge_from_storage().await;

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

    pub fn update_manager(&self) -> &Arc<UpdateDownloadManager> {
        &self.update_manager
    }

    // -------------------------------------------------------------------------
    // In-App Update Engine Facade
    // -------------------------------------------------------------------------

    /// Loads persisted in-app update preferences (route, auto-check, skipped version, last check).
    pub async fn get_update_preferences(&self) -> Result<UpdatePreferences, AppError> {
        load_update_preferences(&self.storage).await
    }

    /// Persists in-app update preferences to SQLite KV in strictly serialized order and returns
    /// the authoritative merged preferences (preserving existing `last_checked_at` when `None`).
    pub async fn set_update_preferences(
        &self,
        prefs: UpdatePreferences,
    ) -> Result<UpdatePreferences, AppError> {
        let _guard = self.update_prefs_lock.lock().await;
        save_update_preferences(&self.storage, &prefs).await?;
        load_update_preferences(&self.storage).await
    }

    /// Checks GitHub Releases for a newer Dragonfly version using `route_override` (or the saved
    /// preferred route when `None`).
    ///
    /// H04: This method is intentionally side-effect-free with respect to `update.last_checked_at`.
    /// Callers (Android / Legacy TV / HarmonyOS) persist `last_checked_at` via `set_update_preferences`
    /// ONLY AFTER accepting the check result for their active route & sequence, preventing a late
    /// discarded check from racing ahead of a queued route-switch save and suppressing startup checks.
    pub async fn check_update(
        &self,
        current_version: &str,
        build_code: Option<u64>,
        platform: UpdatePlatform,
        route_override: Option<UpdateDownloadRoute>,
    ) -> Result<UpdateCheckResult, AppError> {
        let (prefs, effective_route) = {
            let _guard = self.update_prefs_lock.lock().await;
            let prefs = load_update_preferences(&self.storage).await?;
            let effective_route = route_override.unwrap_or(prefs.download_route);
            (prefs, effective_route)
        };
        let result = run_update_check(
            self.update_manager.config(),
            current_version,
            build_code,
            platform,
            effective_route,
            prefs.skipped_version.as_deref(),
        )
        .await?;
        let _ = self.logs.record(
            "INFO",
            "update",
            &format!(
                "Update check ({}): current={}, latest={}, has_update={}, route={}",
                platform.as_str(),
                result.current_version,
                result.latest_tag,
                result.has_update,
                result.resolved_route.as_str()
            ),
        );
        Ok(result)
    }

    /// Starts a background verified installer download into `dest_dir`, using `route_override`
    /// (or the saved preferred route when `None`), returning the initial progress with `task_id`.
    pub async fn start_update_download(
        &self,
        asset: UpdateAsset,
        dest_dir: impl Into<PathBuf>,
        route_override: Option<UpdateDownloadRoute>,
    ) -> Result<UpdateDownloadProgress, AppError> {
        let route = match route_override {
            Some(r) => r,
            None => load_update_preferences(&self.storage).await?.download_route,
        };
        let dest = dest_dir.into();
        let progress = self
            .update_manager
            .start_download(asset, dest.clone(), route)?;
        let _ = self.logs.record(
            "INFO",
            "update",
            &format!(
                "Started update download task={} asset={} route={} dest={}",
                progress.task_id,
                progress.asset_name,
                route.as_str(),
                dest.display()
            ),
        );
        Ok(progress)
    }

    /// Polls the live [`UpdateDownloadProgress`] snapshot for `task_id`.
    pub async fn poll_update_download(
        &self,
        task_id: u64,
    ) -> Result<UpdateDownloadProgress, AppError> {
        self.update_manager.poll_download(task_id)
    }

    /// Cancels an active update download task and returns its updated [`UpdateDownloadProgress`].
    pub async fn cancel_update_download(
        &self,
        task_id: u64,
    ) -> Result<UpdateDownloadProgress, AppError> {
        let progress = self.update_manager.cancel_download(task_id)?;
        let _ = self.logs.record(
            "INFO",
            "update",
            &format!("Cancelled update download task={task_id}"),
        );
        Ok(progress)
    }

    /// Fetches, parses, filters, persists, and activates a TVBox / CatVod subscription URL.
    pub async fn sync_repo(&self, url: &str) -> Result<SyncRepoResponse, AppError> {
        self.sync_repo_with_name(url, None).await
    }

    /// Fetches, parses, filters, persists, and activates a subscription URL with an optional
    /// user-specified custom display name.
    pub async fn sync_repo_with_name(
        &self,
        url: &str,
        custom_name: Option<&str>,
    ) -> Result<SyncRepoResponse, AppError> {
        let trimmed_url = url.trim();
        let requested_name = custom_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned);
        let existing_name = if requested_name.is_none() {
            self.storage
                .list_repos()
                .await
                .unwrap_or_default()
                .into_iter()
                .find(|r| r.url.trim() == trimmed_url)
                .map(|r| r.name)
        } else {
            None
        };
        let effective_name = requested_name.or(existing_name);

        let fetcher = ConfigFetcher::new(Duration::from_secs(12))?;
        let parsed = fetcher
            .fetch_subscription(
                trimmed_url,
                effective_name.as_deref(),
                &ConfigFilterOptions::default(),
            )
            .await?;

        match parsed.subscription {
            ParsedSubscription::MultiRepo { repos, .. } => {
                Ok(SyncRepoResponse::MultiRepo { repos })
            }
            ParsedSubscription::SingleRepo(mut repo) => {
                if let Some(name) = effective_name {
                    repo.name = name;
                }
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

    /// Activates a previously saved repository by `repo_id`.
    pub async fn activate_repo(&self, repo_id: &str) -> Result<RepoConfig, AppError> {
        let target = self
            .storage
            .list_repos()
            .await?
            .into_iter()
            .find(|r| r.id == repo_id)
            .ok_or_else(|| AppError::ConfigParse(format!("Repository '{repo_id}' not found")))?;

        let (raw_json, was_refetched) = match target.raw_json.as_deref() {
            Some(raw) if !raw.trim().is_empty() => (raw.to_string(), false),
            _ => {
                let fetcher = ConfigFetcher::new(Duration::from_secs(12))?;
                let fetched = fetcher
                    .fetch_subscription(
                        &target.url,
                        Some(&target.name),
                        &ConfigFilterOptions::default(),
                    )
                    .await?;
                (fetched.decoded_json, true)
            }
        };

        let parsed = parse_subscription_bytes(
            raw_json.as_bytes(),
            Some("application/json"),
            &target.url,
            Some(&target.name),
            &ConfigFilterOptions::default(),
        )?;
        let ParsedSubscription::SingleRepo(mut repo) = parsed.subscription else {
            return Err(AppError::ConfigParse(
                "Saved repository payload is not a single-repo configuration".into(),
            ));
        };
        repo.id = target.id.clone();
        repo.name = target.name.clone();
        let rules = self.storage.list_site_rules().await.unwrap_or_default();
        repo.sites = apply_site_rules(repo.sites, &rules);
        if was_refetched {
            self.storage
                .upsert_repo(RepoRecord {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    url: target.url.clone(),
                    raw_json: Some(raw_json),
                    is_active: true,
                    updated_at: Utc::now().timestamp(),
                })
                .await?;
        } else {
            self.storage.set_active_repo(&target.id).await?;
        }
        self.install_repo(repo.clone()).await;
        Ok(repo)
    }

    /// Renames a saved repository without re-fetching its remote payload.
    pub async fn rename_repo(&self, repo_id: &str, new_name: &str) -> Result<bool, AppError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::ConfigParse(
                "Repository name cannot be empty".into(),
            ));
        }
        let updated = self.storage.rename_repo(repo_id, trimmed).await?;
        if updated {
            let mut active = self.active_repo.write().await;
            if let Some(repo) = active.as_mut() {
                if repo.id == repo_id {
                    repo.name = trimmed.to_string();
                }
            }
        }
        Ok(updated)
    }

    /// Deletes a saved repository; if it was active, activates the next available saved repo
    /// or resets to an empty state.
    pub async fn delete_repo(&self, repo_id: &str) -> Result<AppStateSnapshot, AppError> {
        let was_active = self
            .active_repo
            .read()
            .await
            .as_ref()
            .map(|r| r.id == repo_id)
            .unwrap_or(false);
        self.storage.delete_repo(repo_id).await?;
        let remaining = self.storage.list_repos().await?;
        if was_active {
            if let Some(next) = remaining.first() {
                if self.activate_repo(&next.id).await.is_err() {
                    *self.active_repo.write().await = None;
                    self.spiders.write().await.clear();
                }
            } else {
                *self.active_repo.write().await = None;
                self.spiders.write().await.clear();
            }
        }
        self.get_state().await
    }

    /// Returns home categories and featured VOD cards for `site_key`.
    pub async fn get_home(&self, site_key: &str) -> Result<HomeResponse, AppError> {
        let spider = self.get_or_build_spider(site_key).await?;
        let (categories, mut items) = spider.home().await?;
        if items.is_empty() {
            if let Some(first_cat) = categories.first() {
                if let Ok(cat_items) = spider
                    .category(&first_cat.type_id, 1, &HashMap::new())
                    .await
                {
                    items = cat_items;
                }
            }
        }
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
            if !is_searchable_for_aggregate(&site) {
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
        let stream = spider.resolve_play_url(flag, url).await?;
        let parses = self
            .active_repo
            .read()
            .await
            .as_ref()
            .map(|r| r.parses.clone())
            .unwrap_or_default();
        if !parses.is_empty() {
            if let Some(parsed) =
                resolve_play_via_parses(&parses, &stream.url, Duration::from_secs(8)).await
            {
                return Ok(parsed);
            }
        }
        Ok(stream)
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

    /// Returns the currently active repository (with sites & live sources), saved home site key,
    /// and all stored repos.
    pub async fn get_state(&self) -> Result<AppStateSnapshot, AppError> {
        let active_repo = self.active_repo.read().await.clone();
        let repos = self.storage.list_repos().await?;
        let home_site_key = if let Some(ref repo) = active_repo {
            self.get_home_site(&repo.id).await.ok().flatten()
        } else {
            None
        };
        Ok(AppStateSnapshot {
            active_repo,
            repos,
            home_site_key,
        })
    }

    /// Persists the user's preferred Home Site (`site_key`) for `repo_id`.
    pub async fn set_home_site(&self, repo_id: &str, site_key: &str) -> Result<(), AppError> {
        let key = format!("home_site::{}", repo_id.trim());
        self.storage.set_kv(&key, site_key.trim()).await
    }

    /// Reads the user's persisted Home Site (`site_key`) for `repo_id`, if any.
    pub async fn get_home_site(&self, repo_id: &str) -> Result<Option<String>, AppError> {
        let key = format!("home_site::{}", repo_id.trim());
        self.storage.get_kv(&key).await
    }

    /// Synchronizes stored `cloud_*` KV settings (decrypted transparently) into `core_spider`'s
    /// global cloud credential store and `LocalMediaProxy`'s `/file/*` virtual files.
    pub async fn sync_cloud_credentials_from_storage(&self) {
        let creds = core_spider::CloudDriveCredentials {
            quark_cookie: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_quark_cookie")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            uc_cookie: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_uc_cookie")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            ali_token: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_ali_token")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            ali_open_token: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_ali_open_token")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            cookie_115: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_115_cookie")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            bili_cookie: self
                .storage
                .get_secret_or_migrate_plain_kv("cloud_bili_cookie")
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
        };
        let pikpak_token = self
            .storage
            .get_secret_or_migrate_plain_kv("cloud_pikpak_token")
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let token_123 = self
            .storage
            .get_secret_or_migrate_plain_kv("cloud_123_token")
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let pan189_cookie = self
            .storage
            .get_secret_or_migrate_plain_kv("cloud_pan189_cookie")
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if let Some(proxy) = core_player::LocalMediaProxy::global_if_started() {
            proxy.set_cloud_credentials_full(
                &creds.quark_cookie,
                &creds.uc_cookie,
                &creds.ali_token,
                &creds.ali_open_token,
                &creds.cookie_115,
                &creds.bili_cookie,
                &pikpak_token,
                &token_123,
                &pan189_cookie,
            );
        }
        core_spider::set_global_cloud_credentials(creds);
    }

    async fn sync_remote_jar_bridge_from_storage(&self) {
        let url = self
            .storage
            .get_kv("remote_jar_bridge_url")
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let pin = self
            .storage
            .get_secret_or_migrate_plain_kv("remote_jar_bridge_pin")
            .await
            .ok()
            .flatten();
        if !url.trim().is_empty() {
            set_remote_jar_bridge(Some(url.trim().to_string()), pin);
        } else {
            set_remote_jar_bridge(None, None);
        }
    }

    /// Configures and persists an optional Android LAN T4 Spider Bridge (`http://<ip>:9978`).
    pub async fn set_remote_jar_bridge(
        &self,
        url: Option<&str>,
        pin: Option<&str>,
    ) -> Result<(), AppError> {
        let clean_url = url.map(str::trim).filter(|s| !s.is_empty());
        let clean_pin = pin.map(str::trim).filter(|s| !s.is_empty());
        match clean_url {
            Some(u) => {
                self.storage.set_kv("remote_jar_bridge_url", u).await?;
                if let Some(p) = clean_pin {
                    self.storage
                        .set_secret_kv("remote_jar_bridge_pin", p)
                        .await?;
                } else {
                    let _ = self.storage.delete_kv("remote_jar_bridge_pin").await;
                }
                set_remote_jar_bridge(Some(u.to_string()), clean_pin.map(ToOwned::to_owned));
            }
            None => {
                let _ = self.storage.delete_kv("remote_jar_bridge_url").await;
                let _ = self.storage.delete_kv("remote_jar_bridge_pin").await;
                set_remote_jar_bridge(None, None);
            }
        }
        self.spiders.write().await.clear();
        Ok(())
    }

    /// Fetches a single watch history record for `(site_key, vod_id)`.
    pub async fn get_history(
        &self,
        site_key: &str,
        vod_id: &str,
    ) -> Result<Option<WatchHistory>, AppError> {
        self.storage.get_history(site_key, vod_id).await
    }

    /// Checks whether `(site_key, vod_id)` is currently favorited.
    pub async fn is_favorite(&self, site_key: &str, vod_id: &str) -> Result<bool, AppError> {
        self.storage.is_favorite(site_key, vod_id).await
    }

    /// Lists all configured per-site visibility/weight rules.
    pub async fn list_site_rules(&self) -> Result<Vec<SiteRule>, AppError> {
        self.storage.list_site_rules().await
    }

    /// Inserts or updates a per-site visibility/weight rule and re-applies rules to active repo.
    pub async fn upsert_site_rule(&self, rule: SiteRule) -> Result<(), AppError> {
        self.storage.upsert_site_rule(rule).await?;
        let rules = self.storage.list_site_rules().await.unwrap_or_default();
        let mut active = self.active_repo.write().await;
        if let Some(repo) = active.as_mut() {
            repo.sites = apply_site_rules(std::mem::take(&mut repo.sites), &rules);
        }
        Ok(())
    }

    /// Reads the most recent redacted rolling log lines (for diagnostics export).
    pub fn export_logs(&self, limit: usize) -> Result<Vec<String>, AppError> {
        self.logs.read_recent(limit.clamp(1, 2000))
    }

    /// Reads an arbitrary setting value from SQLite `kv_settings` (auto-decrypting `cloud_*` secrets).
    pub async fn get_kv(&self, key: &str) -> Result<Option<String>, AppError> {
        if key.starts_with("cloud_") {
            return self.storage.get_secret_or_migrate_plain_kv(key).await;
        }
        self.storage.get_kv(key).await
    }

    /// Persists an arbitrary setting value into SQLite `kv_settings` (encrypting `cloud_*` secrets at rest).
    pub async fn set_kv(&self, key: &str, value: &str) -> Result<(), AppError> {
        if key.starts_with("cloud_") {
            self.storage.set_secret_kv(key, value).await?;
            self.sync_cloud_credentials_from_storage().await;
            self.spiders.write().await.clear();
            return Ok(());
        }
        self.storage.set_kv(key, value).await
    }

    /// Atomically persists multiple KV settings in a single SQLite transaction (encrypting
    /// `cloud_*` secrets at rest) and hot-syncs cloud credentials + spider pool once upon commit.
    pub async fn set_kv_batch(&self, entries: &[(String, String)]) -> Result<(), AppError> {
        if entries.is_empty() {
            return Ok(());
        }
        let touches_cloud = entries.iter().any(|(k, _)| k.starts_with("cloud_"));
        self.storage.set_kv_batch_auto_secret(entries).await?;
        if touches_cloud {
            self.sync_cloud_credentials_from_storage().await;
            self.spiders.write().await.clear();
        }
        Ok(())
    }

    /// Deletes a single watch history record for `(site_key, vod_id)`.
    pub async fn delete_history(&self, site_key: &str, vod_id: &str) -> Result<bool, AppError> {
        self.storage.delete_history(site_key, vod_id).await
    }

    /// Clears all watch history records from SQLite.
    pub async fn clear_history(&self) -> Result<usize, AppError> {
        self.storage.clear_history().await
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

    /// Fetches and parses a remote IPTV M3U/TXT/JSON playlist, hydrating EPG if declared.
    pub async fn load_live_playlist(&self, url: &str) -> Result<Vec<LiveGroup>, AppError> {
        let (ua, epg_url, headers) = self
            .active_repo
            .read()
            .await
            .as_ref()
            .and_then(|repo| {
                repo.lives
                    .iter()
                    .find(|l| l.url.trim() == url.trim())
                    .map(|l| (l.ua.clone(), l.epg.clone(), l.headers.clone()))
            })
            .unwrap_or_default();
        let parsed =
            fetch_playlist_with_headers(url, ua.as_deref(), &headers, Duration::from_secs(10))
                .await?;

        let mut all_epg: Vec<String> = Vec::new();
        if let Some(raw) = epg_url {
            for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                all_epg.push(part.to_string());
            }
        }
        for u in &parsed.epg_urls {
            if !all_epg.iter().any(|e| e == u) {
                all_epg.push(u.clone());
            }
        }

        let mut templates = Vec::new();
        let mut bulk_urls = Vec::new();
        for u in all_epg {
            if is_per_channel_epg_url(&u) {
                templates.push(u);
            } else {
                bulk_urls.push(u);
            }
        }
        *self.epg_templates.write().await = templates;

        let tz_offset_secs = Local::now().offset().local_minus_utc();
        for epg_u in bulk_urls {
            if let Ok(xmltv) = fetch_xmltv_epg(&epg_u, Duration::from_secs(10)).await {
                if !xmltv.programs.is_empty() {
                    self.epg_cache
                        .insert_xmltv_by_program_date(xmltv, tz_offset_secs);
                    break;
                }
            }
        }

        Ok(parsed.groups)
    }

    /// Returns `(current_program, next_program)` for a live channel, falling back to
    /// DIYP per-channel EPG templates if configured.
    pub async fn get_epg_current_next(
        &self,
        channel_name: &str,
        date_yyyy_mm_dd: Option<&str>,
        now_ts: Option<i64>,
    ) -> (Option<EpgProgram>, Option<EpgProgram>) {
        let date = date_yyyy_mm_dd
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());
        let ts = now_ts.unwrap_or_else(|| Utc::now().timestamp());

        let (curr, next) = self.epg_cache.current_and_next(&date, channel_name, ts);
        if curr.is_some() || next.is_some() {
            return (curr, next);
        }

        let templates = self.epg_templates.read().await.clone();
        let tz_offset_secs = Local::now().offset().local_minus_utc();
        for tpl in templates {
            if let Ok(progs) = fetch_epg_for_channel(
                &tpl,
                channel_name,
                &date,
                tz_offset_secs,
                Duration::from_secs(5),
            )
            .await
            {
                if !progs.is_empty() {
                    self.epg_cache.insert_programs(&date, progs);
                    let pair = self.epg_cache.current_and_next(&date, channel_name, ts);
                    if pair.0.is_some() || pair.1.is_some() {
                        return pair;
                    }
                }
            }
        }
        (None, None)
    }

    /// Probes live stream URLs concurrently with optional HTTP headers.
    pub async fn probe_live_urls(
        &self,
        urls: &[String],
        headers: &HashMap<String, String>,
    ) -> Vec<ProbeResult> {
        probe_channels_with_headers(
            urls,
            headers,
            DEFAULT_PROBE_CONCURRENCY,
            DEFAULT_PROBE_TIMEOUT,
        )
        .await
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
        core_model::hosts::set_host_overrides(&repo.hosts);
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
