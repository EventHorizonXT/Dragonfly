//! WebDAV cross-device incremental sync using timestamped JSON snapshots and
//! Last-Write-Wins (LWW by `updated_at`) conflict resolution (SPEC Section 4 & Phase 3).

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::Utc;
use core_model::{AppError, FavoriteItem, RepoRecord, SiteRule, WatchHistory};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};
use url::Url;

use crate::Storage;

pub const SYNC_SCHEMA_VERSION: u32 = 1;
const KV_WEBDAV_ENDPOINT: &str = "webdav.endpoint_url";
const KV_WEBDAV_USERNAME: &str = "webdav.username";
const KV_WEBDAV_PASSWORD_SECRET: &str = "webdav.password";
const KV_WEBDAV_REMOTE_PATH: &str = "webdav.remote_path";

/// User WebDAV sync configuration. Custom `Debug` always redacts `password`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebDavSyncConfig {
    pub endpoint_url: String,
    pub username: String,
    pub password: String,
    /// Relative snapshot file path under `endpoint_url`, e.g. `"omnibox/sync_snapshot.json"`.
    pub remote_path: String,
}

impl fmt::Debug for WebDavSyncConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebDavSyncConfig")
            .field("endpoint_url", &self.endpoint_url)
            .field("username", &self.username)
            .field("password", &"***")
            .field("remote_path", &self.remote_path)
            .finish()
    }
}

/// URL-only repository metadata synced across devices (deliberately omits `raw_json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRepoMeta {
    pub id: String,
    pub name: String,
    pub url: String,
    pub is_active: bool,
    pub updated_at: i64,
}

/// Site rule with timestamp for LWW conflict resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSiteRule {
    pub site_key: String,
    pub is_hidden: bool,
    pub custom_weight: i32,
    pub updated_at: i64,
}

/// Portable JSON snapshot uploaded to and downloaded from WebDAV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSnapshot {
    pub schema_version: u32,
    pub exported_at: i64,
    pub device_id: String,
    #[serde(default)]
    pub repos: Vec<SyncRepoMeta>,
    #[serde(default)]
    pub watch_history: Vec<WatchHistory>,
    #[serde(default)]
    pub favorites: Vec<FavoriteItem>,
    #[serde(default)]
    pub site_rules: Vec<SyncSiteRule>,
}

/// Summary returned after a bidirectional WebDAV sync run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncReport {
    pub remote_found: bool,
    pub uploaded: bool,
    pub merged_repos: usize,
    pub merged_history: usize,
    pub merged_favorites: usize,
    pub merged_site_rules: usize,
    pub synced_at: i64,
}

/// Persists WebDAV sync config in `kv_settings` with `password` encrypted via ChaCha20-Poly1305.
pub async fn save_webdav_config(storage: &Storage, cfg: &WebDavSyncConfig) -> Result<(), AppError> {
    storage
        .set_kv(KV_WEBDAV_ENDPOINT, cfg.endpoint_url.trim())
        .await?;
    storage
        .set_kv(KV_WEBDAV_USERNAME, cfg.username.trim())
        .await?;
    storage
        .set_secret_kv(KV_WEBDAV_PASSWORD_SECRET, &cfg.password)
        .await?;
    storage
        .set_kv(KV_WEBDAV_REMOTE_PATH, cfg.remote_path.trim())
        .await?;
    Ok(())
}

/// Loads persisted WebDAV sync config, decrypting `password` from `kv_settings`.
pub async fn load_webdav_config(storage: &Storage) -> Result<Option<WebDavSyncConfig>, AppError> {
    let Some(endpoint_url) = storage.get_kv(KV_WEBDAV_ENDPOINT).await? else {
        return Ok(None);
    };
    let username = storage
        .get_kv(KV_WEBDAV_USERNAME)
        .await?
        .unwrap_or_default();
    let password = storage
        .get_secret_kv(KV_WEBDAV_PASSWORD_SECRET)
        .await?
        .unwrap_or_default();
    let remote_path = storage
        .get_kv(KV_WEBDAV_REMOTE_PATH)
        .await?
        .unwrap_or_else(|| "omnibox/sync_snapshot.json".to_string());
    Ok(Some(WebDavSyncConfig {
        endpoint_url,
        username,
        password,
        remote_path,
    }))
}

/// Pure Last-Write-Wins merge of a `local` and `remote` [`SyncSnapshot`].
///
/// Conflict resolution rules:
/// - `repos` (by `id`): higher `updated_at` wins; ties keep `local`. At most one
///   repo remains `is_active = true` (the active repo with the highest `updated_at`).
/// - `watch_history` (by `id`): higher `updated_at` wins; ties keep `local`.
/// - `favorites` (by `id`): higher `created_at` wins; ties keep `local`.
/// - `site_rules` (by `site_key`): higher `updated_at` wins; ties keep `local`.
pub fn merge_snapshots(
    local: &SyncSnapshot,
    remote: &SyncSnapshot,
    device_id: impl Into<String>,
) -> SyncSnapshot {
    // 1. Repos (LWW by updated_at)
    let mut repos_map: HashMap<String, SyncRepoMeta> = HashMap::new();
    for r in &local.repos {
        repos_map.insert(r.id.clone(), r.clone());
    }
    for r in &remote.repos {
        match repos_map.get(&r.id) {
            Some(existing) if existing.updated_at >= r.updated_at => {}
            _ => {
                repos_map.insert(r.id.clone(), r.clone());
            }
        }
    }
    let mut repos: Vec<SyncRepoMeta> = repos_map.into_values().collect();
    // Enforce single active repo invariant: keep the active repo with newest updated_at.
    if let Some(winning_active_id) = repos
        .iter()
        .filter(|r| r.is_active)
        .max_by_key(|r| r.updated_at)
        .map(|r| r.id.clone())
    {
        for repo in &mut repos {
            repo.is_active = repo.id == winning_active_id;
        }
    }
    repos.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // 2. Watch history (LWW by updated_at)
    let mut history_map: HashMap<String, WatchHistory> = HashMap::new();
    for h in &local.watch_history {
        history_map.insert(h.id.clone(), h.clone());
    }
    for h in &remote.watch_history {
        match history_map.get(&h.id) {
            Some(existing) if existing.updated_at >= h.updated_at => {}
            _ => {
                history_map.insert(h.id.clone(), h.clone());
            }
        }
    }
    let mut watch_history: Vec<WatchHistory> = history_map.into_values().collect();
    watch_history.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // 3. Favorites (LWW by created_at)
    let mut fav_map: HashMap<String, FavoriteItem> = HashMap::new();
    for f in &local.favorites {
        fav_map.insert(f.id.clone(), f.clone());
    }
    for f in &remote.favorites {
        match fav_map.get(&f.id) {
            Some(existing) if existing.created_at >= f.created_at => {}
            _ => {
                fav_map.insert(f.id.clone(), f.clone());
            }
        }
    }
    let mut favorites: Vec<FavoriteItem> = fav_map.into_values().collect();
    favorites.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // 4. Site rules (LWW by updated_at)
    let mut rule_map: HashMap<String, SyncSiteRule> = HashMap::new();
    for r in &local.site_rules {
        rule_map.insert(r.site_key.clone(), r.clone());
    }
    for r in &remote.site_rules {
        match rule_map.get(&r.site_key) {
            Some(existing) if existing.updated_at >= r.updated_at => {}
            _ => {
                rule_map.insert(r.site_key.clone(), r.clone());
            }
        }
    }
    let mut site_rules: Vec<SyncSiteRule> = rule_map.into_values().collect();
    site_rules.sort_by(|a, b| a.site_key.cmp(&b.site_key));

    SyncSnapshot {
        schema_version: SYNC_SCHEMA_VERSION,
        exported_at: Utc::now().timestamp(),
        device_id: device_id.into(),
        repos,
        watch_history,
        favorites,
        site_rules,
    }
}

/// WebDAV HTTP synchronization client.
#[derive(Clone)]
pub struct WebDavSyncClient {
    timeout: Duration,
}

impl Default for WebDavSyncClient {
    fn default() -> Self {
        Self::new(Duration::from_secs(15))
    }
}

impl WebDavSyncClient {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }

    fn build_client(&self, target_url: &str) -> Result<reqwest::Client, AppError> {
        let is_local = Url::parse(target_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");
        let mut builder = reqwest::Client::builder()
            .timeout(self.timeout)
            .user_agent("OmniBox/0.1 (WebDAV-Sync)");
        if is_local {
            builder = builder.no_proxy();
        }
        builder
            .build()
            .map_err(|e| AppError::Network(format!("WebDAV sync client build error: {e}")))
    }

    fn target_url(&self, cfg: &WebDavSyncConfig) -> Result<Url, AppError> {
        let mut base_str = cfg.endpoint_url.trim().to_string();
        if !base_str.ends_with('/') {
            base_str.push('/');
        }
        let base = Url::parse(&base_str)
            .map_err(|e| AppError::Storage(format!("Invalid WebDAV endpoint URL: {e}")))?;
        let rel = cfg.remote_path.trim().trim_start_matches('/');
        if rel.is_empty() {
            return Err(AppError::Storage(
                "WebDAV remote_path cannot be empty".into(),
            ));
        }
        base.join(rel)
            .map_err(|e| AppError::Storage(format!("Invalid WebDAV remote_path '{rel}': {e}")))
    }

    fn auth_header(cfg: &WebDavSyncConfig) -> String {
        let token = STANDARD.encode(format!("{}:{}", cfg.username, cfg.password));
        format!("Basic {token}")
    }

    /// Downloads the remote JSON snapshot from WebDAV. Returns `Ok(None)` on HTTP 404.
    pub async fn download_snapshot(
        &self,
        cfg: &WebDavSyncConfig,
    ) -> Result<Option<SyncSnapshot>, AppError> {
        let url = self.target_url(cfg)?;
        let client = self.build_client(url.as_str())?;
        debug!(target: "core_storage", path = %url.path(), "Downloading WebDAV sync snapshot");

        let resp = client
            .get(url.clone())
            .header("Authorization", Self::auth_header(cfg))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("WebDAV GET failed: {e}")))?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "WebDAV GET returned HTTP {}",
                resp.status()
            )));
        }

        let snapshot = resp
            .json::<SyncSnapshot>()
            .await
            .map_err(|e| AppError::Storage(format!("Corrupted remote WebDAV snapshot: {e}")))?;
        Ok(Some(snapshot))
    }

    /// Uploads a JSON snapshot to WebDAV (`MKCOL` parent folder best-effort, then `PUT`).
    pub async fn upload_snapshot(
        &self,
        cfg: &WebDavSyncConfig,
        snapshot: &SyncSnapshot,
    ) -> Result<(), AppError> {
        let url = self.target_url(cfg)?;
        let client = self.build_client(url.as_str())?;
        let auth = Self::auth_header(cfg);

        // Best-effort MKCOL on parent collection if remote_path has a subdirectory.
        if cfg.remote_path.trim().trim_start_matches('/').contains('/') {
            if let Ok(parent_url) = url.join("./") {
                if let Ok(mkcol) = Method::from_bytes(b"MKCOL") {
                    let _ = client
                        .request(mkcol, parent_url)
                        .header("Authorization", &auth)
                        .send()
                        .await;
                }
            }
        }

        let payload = serde_json::to_vec_pretty(snapshot)
            .map_err(|e| AppError::Storage(format!("Failed serializing sync snapshot: {e}")))?;

        debug!(
            target: "core_storage",
            path = %url.path(),
            bytes = payload.len(),
            "Uploading WebDAV sync snapshot"
        );

        let resp = client
            .put(url)
            .header("Authorization", auth)
            .header("Content-Type", "application/json; charset=utf-8")
            .body(payload)
            .send()
            .await
            .map_err(|e| {
                warn!(target: "core_storage", error = %e, "WebDAV PUT failed");
                AppError::Network(format!("WebDAV PUT failed: {e}"))
            })?;

        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "WebDAV PUT returned HTTP {}",
                resp.status()
            )));
        }
        Ok(())
    }

    /// Executes full bidirectional sync:
    /// export local -> download remote -> LWW merge -> apply to local SQLite -> upload merged snapshot.
    pub async fn sync_bidirectional(
        &self,
        storage: &Storage,
        cfg: &WebDavSyncConfig,
        device_id: impl Into<String>,
    ) -> Result<SyncReport, AppError> {
        let device_id = device_id.into();
        let local = storage.export_sync_snapshot(&device_id).await?;
        let remote = self.download_snapshot(cfg).await?;
        let remote_found = remote.is_some();

        let merged = match remote {
            Some(rem) => merge_snapshots(&local, &rem, &device_id),
            None => local,
        };

        storage.apply_sync_snapshot(&merged).await?;
        self.upload_snapshot(cfg, &merged).await?;

        info!(
            target: "core_storage",
            remote_found,
            repos = merged.repos.len(),
            history = merged.watch_history.len(),
            favorites = merged.favorites.len(),
            rules = merged.site_rules.len(),
            "WebDAV bidirectional sync completed"
        );

        Ok(SyncReport {
            remote_found,
            uploaded: true,
            merged_repos: merged.repos.len(),
            merged_history: merged.watch_history.len(),
            merged_favorites: merged.favorites.len(),
            merged_site_rules: merged.site_rules.len(),
            synced_at: merged.exported_at,
        })
    }
}

/// Helper converting [`RepoRecord`] into [`SyncRepoMeta`] (stripping `raw_json`).
pub fn repo_record_to_sync_meta(r: RepoRecord) -> SyncRepoMeta {
    SyncRepoMeta {
        id: r.id,
        name: r.name,
        url: r.url,
        is_active: r.is_active,
        updated_at: r.updated_at,
    }
}

/// Helper converting [`SyncSiteRule`] into [`SiteRule`].
pub fn sync_rule_to_site_rule(r: SyncSiteRule) -> SiteRule {
    SiteRule {
        site_key: r.site_key,
        is_hidden: r.is_hidden,
        custom_weight: r.custom_weight,
    }
}
