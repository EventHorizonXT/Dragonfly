//! WebDAV cross-device incremental sync using timestamped JSON snapshots,
//! Last-Write-Wins (LWW by `updated_at`) conflict resolution, deletion tombstones,
//! `ETag`/`If-Match` optimistic concurrency, and same-origin recursive `MKCOL`.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use chrono::Utc;
use core_model::{AppError, FavoriteItem, RepoRecord, SiteRule, WatchHistory};
use reqwest::header::{HeaderName, ETAG, IF_MATCH, IF_NONE_MATCH};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use tracing::{debug, info};
use url::{Host, Url};

use crate::Storage;

pub const SYNC_SCHEMA_VERSION: u32 = 1;
pub(crate) const KV_WEBDAV_ENDPOINT: &str = "webdav.endpoint_url";
pub(crate) const KV_WEBDAV_USERNAME: &str = "webdav.username";
pub(crate) const KV_WEBDAV_PASSWORD_SECRET: &str = "webdav.password";
pub(crate) const KV_WEBDAV_REMOTE_PATH: &str = "webdav.remote_path";

/// User WebDAV sync configuration. Debug output omits credentials and paths.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebDavSyncConfig {
    pub endpoint_url: String,
    pub username: String,
    pub password: String,
    /// Relative snapshot file path under `endpoint_url`, e.g. `"omnibox/sync_snapshot.json"`.
    pub remote_path: String,
}

impl WebDavSyncConfig {
    pub(crate) fn endpoint(&self) -> Option<Url> {
        let url = Url::parse(self.endpoint_url.trim()).ok()?;
        (matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none())
        .then_some(url)
    }
}

impl fmt::Debug for WebDavSyncConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebDavSyncConfig")
            .field("destination", &self.diagnostics_destination())
            .finish_non_exhaustive()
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

/// Deletion tombstone propagated across devices so deleted items do not resurrect on sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncTombstone {
    /// One of `"repo"`, `"history"`, `"favorite"`, `"site_rule"`.
    pub kind: String,
    pub id: String,
    pub deleted_at: i64,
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
    #[serde(default)]
    pub tombstones: Vec<SyncTombstone>,
}

impl SyncSnapshot {
    pub(crate) fn check_version(&self) -> Result<(), AppError> {
        if self.schema_version != SYNC_SCHEMA_VERSION {
            return Err(AppError::Storage(format!(
                "Unsupported WebDAV snapshot version {} (expected {SYNC_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        Ok(())
    }
}

/// Divergent versions resolved by LWW, counted once per shared identifier.
/// Includes record-vs-deletion decisions, excludes records known on only one
/// side and stale tombstones already superseded by a live record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConflicts {
    pub history: usize,
    pub favorites: usize,
    pub site_rules: usize,
}

impl SyncConflicts {
    pub fn total(&self) -> usize {
        self.history + self.favorites + self.site_rules
    }

    pub(crate) fn between(local: &SyncSnapshot, remote: &SyncSnapshot) -> Self {
        // Keep only references to the latest version per ID on each device.
        // None represents a deletion, distinct from an unknown ID.
        fn count<T: Eq>(
            local: &SyncSnapshot,
            remote: &SyncSnapshot,
            kind: &str,
            rows: fn(&SyncSnapshot) -> &[T],
            id: fn(&T) -> &str,
            timestamp: fn(&T) -> i64,
        ) -> usize {
            let versions = |snapshot| {
                let mut by_id: HashMap<&str, Option<&T>> = HashMap::new();
                for row in rows(snapshot) {
                    let existing = by_id.entry(id(row)).or_default();
                    if existing.is_none_or(|prev| timestamp(row) > timestamp(prev)) {
                        *existing = Some(row);
                    }
                }
                for tomb in snapshot.tombstones.iter().filter(|t| t.kind == kind) {
                    let existing = by_id.entry(&tomb.id).or_default();
                    if existing.is_some_and(|row| tomb.deleted_at > timestamp(row)) {
                        *existing = None;
                    }
                }
                by_id
            };
            let lhs = versions(local);
            let rhs = versions(remote);
            lhs.into_iter()
                .filter(|(key, row)| rhs.get(key).is_some_and(|other| other != row))
                .count()
        }
        Self {
            history: count(
                local,
                remote,
                "history",
                |s| &s.watch_history,
                |r| &r.id,
                |r| r.updated_at,
            ),
            favorites: count(
                local,
                remote,
                "favorite",
                |s| &s.favorites,
                |r| &r.id,
                |r| r.created_at,
            ),
            site_rules: count(
                local,
                remote,
                "site_rule",
                |s| &s.site_rules,
                |r| &r.site_key,
                |r| r.updated_at,
            ),
        }
    }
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
    #[serde(default)]
    pub conflicts: SyncConflicts,
}

/// Persists WebDAV sync config atomically in `kv_settings` with `password` encrypted via ChaCha20-Poly1305.
pub async fn save_webdav_config(storage: &Storage, cfg: &WebDavSyncConfig) -> Result<(), AppError> {
    storage
        .apply_kv_batch(&[
            crate::KvBatchOp::SetPlain(
                KV_WEBDAV_ENDPOINT.to_string(),
                cfg.endpoint_url.trim().to_string(),
            ),
            crate::KvBatchOp::SetPlain(
                KV_WEBDAV_USERNAME.to_string(),
                cfg.username.trim().to_string(),
            ),
            crate::KvBatchOp::SetSecret(
                KV_WEBDAV_PASSWORD_SECRET.to_string(),
                cfg.password.clone(),
            ),
            crate::KvBatchOp::SetPlain(
                KV_WEBDAV_REMOTE_PATH.to_string(),
                cfg.remote_path.trim().to_string(),
            ),
        ])
        .await
}

/// Loads persisted WebDAV sync config, decrypting `password` from `kv_settings`.
pub async fn load_webdav_config(storage: &Storage) -> Result<Option<WebDavSyncConfig>, AppError> {
    let db = storage.clone();
    storage
        .run_blocking(move |conn| read_webdav_config(conn, &db))
        .await
}

/// Read all fields from a single SQLite snapshot. Overlapping credential
/// changes must never send one account's password to a different server.
pub(crate) fn read_webdav_config(
    conn: &rusqlite::Connection,
    db: &Storage,
) -> Result<Option<WebDavSyncConfig>, AppError> {
    let (endpoint, username, encrypted, remote_path): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = conn
        .query_row(
            "SELECT (SELECT value FROM kv_settings WHERE key = ?1),
                (SELECT value FROM kv_settings WHERE key = ?2),
                (SELECT value FROM kv_settings WHERE key = ?3),
                (SELECT value FROM kv_settings WHERE key = ?4)",
            [
                KV_WEBDAV_ENDPOINT,
                KV_WEBDAV_USERNAME,
                KV_WEBDAV_PASSWORD_SECRET,
                KV_WEBDAV_REMOTE_PATH,
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(crate::map_sql_err)?;
    let Some(endpoint_url) = endpoint else {
        return Ok(None);
    };
    let password = encrypted
        .map(|raw| db.decrypt_setting(conn, KV_WEBDAV_PASSWORD_SECRET, &raw))
        .transpose()?
        .unwrap_or_default();
    Ok(Some(WebDavSyncConfig {
        endpoint_url,
        username: username.unwrap_or_default(),
        password,
        remote_path: remote_path.unwrap_or_else(|| "omnibox/sync_snapshot.json".into()),
    }))
}

/// Pure Last-Write-Wins merge of a `local` and `remote` [`SyncSnapshot`] with tombstone support.
///
/// Conflict resolution rules:
/// - `tombstones` (by `(kind, id)`): highest `deleted_at` wins.
/// - Any record whose matching tombstone has `deleted_at > record_ts` is suppressed.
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
    // 0. Merge tombstones (max deleted_at per (kind, id))
    let mut tomb_map: HashMap<(String, String), i64> = HashMap::new();
    for t in local.tombstones.iter().chain(remote.tombstones.iter()) {
        let key = (t.kind.clone(), t.id.clone());
        tomb_map
            .entry(key)
            .and_modify(|ts| {
                if t.deleted_at > *ts {
                    *ts = t.deleted_at;
                }
            })
            .or_insert(t.deleted_at);
    }
    let is_deleted = |kind: &str, id: &str, item_ts: i64| -> bool {
        tomb_map
            .get(&(kind.to_string(), id.to_string()))
            .is_some_and(|&del_ts| del_ts > item_ts)
    };
    // A local deletion also dominates records from a snapshot exported before
    // that deletion. This handles devices whose wall clock is ahead and
    // stamped an old row with a timestamp newer than our local clock.
    let local_delete_is_after_remote_export = |kind: &str, id: &str| -> bool {
        local
            .tombstones
            .iter()
            .filter(|t| t.kind == kind && t.id == id)
            .any(|t| t.deleted_at >= remote.exported_at)
    };

    // 1. Repos (LWW by updated_at). Keep the local row on equal
    // revisions. Ignore older duplicates within either input as well.
    let mut repos_map: HashMap<&str, &SyncRepoMeta> = HashMap::new();
    for r in &local.repos {
        if !is_deleted("repo", &r.id, r.updated_at) {
            repos_map.entry(&r.id).or_insert(r);
        }
    }
    for r in &remote.repos {
        if is_deleted("repo", &r.id, r.updated_at)
            || local_delete_is_after_remote_export("repo", &r.id)
        {
            continue;
        }
        let row = repos_map.entry(&r.id).or_insert(r);
        if row.updated_at < r.updated_at {
            *row = r;
        }
    }
    let mut repos: Vec<SyncRepoMeta> = repos_map
        .into_values()
        .filter(|r| !is_deleted("repo", &r.id, r.updated_at))
        .cloned()
        .collect();
    repos.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    // Match the transactional import tie-break. Otherwise equal timestamps
    // would make the selected ID depend on randomized HashMap iteration.
    let previous_active = local
        .repos
        .iter()
        .filter(|r| r.is_active)
        .min_by_key(|r| (std::cmp::Reverse(r.updated_at), &r.id))
        .map(|r| r.id.as_str());
    if let Some(winner) = repos
        .iter()
        .filter(|r| r.is_active)
        .min_by_key(|r| {
            (
                std::cmp::Reverse(r.updated_at),
                Some(r.id.as_str()) != previous_active,
                &r.id,
            )
        })
        .map(|r| r.id.clone())
    {
        for repo in &mut repos {
            repo.is_active = repo.id == winner;
        }
    }

    // 2. Watch history (LWW by updated_at)
    let mut history_map: HashMap<String, WatchHistory> = HashMap::new();
    for h in &local.watch_history {
        if !is_deleted("history", &h.id, h.updated_at) {
            history_map.insert(h.id.clone(), h.clone());
        }
    }
    for h in &remote.watch_history {
        if is_deleted("history", &h.id, h.updated_at)
            || local_delete_is_after_remote_export("history", &h.id)
        {
            continue;
        }
        match history_map.get(&h.id) {
            Some(existing) if existing.updated_at >= h.updated_at => {}
            _ => {
                history_map.insert(h.id.clone(), h.clone());
            }
        }
    }
    let mut watch_history: Vec<WatchHistory> = history_map
        .into_values()
        .filter(|h| !is_deleted("history", &h.id, h.updated_at))
        .collect();
    watch_history.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // 3. Favorites (LWW by created_at)
    let mut fav_map: HashMap<String, FavoriteItem> = HashMap::new();
    for f in &local.favorites {
        if !is_deleted("favorite", &f.id, f.created_at) {
            fav_map.insert(f.id.clone(), f.clone());
        }
    }
    for f in &remote.favorites {
        if is_deleted("favorite", &f.id, f.created_at)
            || local_delete_is_after_remote_export("favorite", &f.id)
        {
            continue;
        }
        match fav_map.get(&f.id) {
            Some(existing) if existing.created_at >= f.created_at => {}
            _ => {
                fav_map.insert(f.id.clone(), f.clone());
            }
        }
    }
    let mut favorites: Vec<FavoriteItem> = fav_map
        .into_values()
        .filter(|f| !is_deleted("favorite", &f.id, f.created_at))
        .collect();
    favorites.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // 4. Site rules (LWW by updated_at)
    let mut rule_map: HashMap<String, SyncSiteRule> = HashMap::new();
    for r in &local.site_rules {
        if !is_deleted("site_rule", &r.site_key, r.updated_at) {
            rule_map.insert(r.site_key.clone(), r.clone());
        }
    }
    for r in &remote.site_rules {
        if is_deleted("site_rule", &r.site_key, r.updated_at)
            || local_delete_is_after_remote_export("site_rule", &r.site_key)
        {
            continue;
        }
        match rule_map.get(&r.site_key) {
            Some(existing) if existing.updated_at >= r.updated_at => {}
            _ => {
                rule_map.insert(r.site_key.clone(), r.clone());
            }
        }
    }
    let mut site_rules: Vec<SyncSiteRule> = rule_map
        .into_values()
        .filter(|r| !is_deleted("site_rule", &r.site_key, r.updated_at))
        .collect();
    site_rules.sort_by(|a, b| a.site_key.cmp(&b.site_key));

    let mut tombstones: Vec<SyncTombstone> = tomb_map
        .into_iter()
        .map(|((kind, id), deleted_at)| SyncTombstone {
            kind,
            id,
            deleted_at,
        })
        .collect();
    tombstones.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.id.cmp(&b.id)));

    SyncSnapshot {
        schema_version: SYNC_SCHEMA_VERSION,
        exported_at: Utc::now().timestamp(),
        device_id: device_id.into(),
        repos,
        watch_history,
        favorites,
        site_rules,
        tombstones,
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

    fn build_client(&self, target: &Url) -> Result<reqwest::Client, AppError> {
        let mut builder = reqwest::Client::builder()
            .timeout(self.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("OmniBox/0.1 (WebDAV-Sync)");
        let loopback = match target.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        if loopback {
            builder = builder.no_proxy();
        }
        builder
            .build()
            .map_err(|_| AppError::Network("WebDAV client initialization failed".into()))
    }

    fn base_and_target_url(&self, cfg: &WebDavSyncConfig) -> Result<(Url, Url), AppError> {
        let invalid =
            || AppError::Storage("Invalid WebDAV endpoint or relative snapshot path".into());
        let mut base = cfg.endpoint().ok_or_else(invalid)?;
        if !base.path().ends_with('/') {
            base.path_segments_mut().map_err(|_| invalid())?.push("");
        }
        // Accept a single leading slash for existing settings. Never interpret
        // a path as another URL, or let it leave the configured collection.
        let path = cfg.remote_path.trim();
        let rel = path.strip_prefix('/').unwrap_or(path);
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.ends_with('/')
            || rel.contains(['\\', '?', '#'])
            || rel.chars().any(char::is_control)
            || rel
                .split('/')
                .next()
                .is_some_and(|first| first.contains(':'))
            || rel.split('/').any(|segment| {
                let lower = segment.to_ascii_lowercase();
                matches!(lower.replace("%2e", ".").as_str(), "." | "..")
                    || lower.contains("%2f")
                    || lower.contains("%5c")
            })
        {
            return Err(invalid());
        }
        let target = base.join(rel).map_err(|_| invalid())?;
        if target.origin() != base.origin() || !target.path().starts_with(base.path()) {
            return Err(invalid());
        }
        Ok((base, target))
    }

    /// Downloads the remote JSON snapshot from WebDAV. Returns `Ok(None)` on HTTP 404.
    pub async fn download_snapshot(
        &self,
        cfg: &WebDavSyncConfig,
    ) -> Result<Option<SyncSnapshot>, AppError> {
        let (snap, _) = self.download_snapshot_with_etag(cfg).await?;
        Ok(snap)
    }

    /// Downloads the remote JSON snapshot along with its `ETag` header (if present).
    pub async fn download_snapshot_with_etag(
        &self,
        cfg: &WebDavSyncConfig,
    ) -> Result<(Option<SyncSnapshot>, Option<String>), AppError> {
        let (_, url) = self.base_and_target_url(cfg)?;
        debug!(target: "core_storage", "Downloading WebDAV sync snapshot");
        let resp = self
            .build_client(&url)?
            .get(url)
            .basic_auth(&cfg.username, Some(&cfg.password))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("WebDAV GET failed: {}", e.without_url())))?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok((None, None));
        }
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "WebDAV GET returned HTTP {}",
                resp.status()
            )));
        }

        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let snapshot = resp
            .json::<SyncSnapshot>()
            .await
            .map_err(|_| AppError::Storage("Corrupted remote WebDAV snapshot".into()))?;
        snapshot.check_version()?;
        Ok((Some(snapshot), etag))
    }

    /// Derive every parent from the already validated target. Never resolve
    /// untrusted partial paths separately against the server URL.
    async fn ensure_parent_collections(
        &self,
        client: &reqwest::Client,
        base: &Url,
        target: &Url,
        cfg: &WebDavSyncConfig,
    ) -> Result<(), AppError> {
        let method = Method::from_bytes(b"MKCOL")
            .map_err(|_| AppError::Network("Invalid WebDAV method".into()))?;
        for (index, _) in target
            .path()
            .match_indices('/')
            .filter(|(i, _)| *i >= base.path().len())
        {
            let mut parent = target.clone();
            parent.set_path(&target.path()[..=index]);
            let resp = client
                .request(method.clone(), parent)
                .basic_auth(&cfg.username, Some(&cfg.password))
                .send()
                .await
                .map_err(|e| {
                    AppError::Network(format!("WebDAV MKCOL failed: {}", e.without_url()))
                })?;
            // Existing collections can return 405 or 403. Keep permitting
            // writes there, but reject redirects instead of following them.
            if resp.status().is_redirection() {
                return Err(AppError::Network("WebDAV MKCOL redirect refused".into()));
            }
        }
        Ok(())
    }

    /// Uploads a JSON snapshot to WebDAV (recursive `MKCOL` parents, then `PUT`).
    pub async fn upload_snapshot(
        &self,
        cfg: &WebDavSyncConfig,
        snapshot: &SyncSnapshot,
    ) -> Result<(), AppError> {
        // A caller without a validator may create the object only. Existing
        // snapshots are never overwritten by an unconditional PUT.
        if self
            .put_snapshot(cfg, snapshot, Some((IF_NONE_MATCH, "*")))
            .await?
        {
            Ok(())
        } else {
            Err(AppError::Network(
                "WebDAV PUT precondition failed (HTTP 412)".into(),
            ))
        }
    }

    /// Uploads a JSON snapshot with optional `If-Match` optimistic concurrency check.
    /// Returns `Ok(true)` on 2xx success, `Ok(false)` on `412 Precondition Failed`,
    /// or `Err(...)` on network / HTTP errors.
    pub async fn upload_snapshot_if_match(
        &self,
        cfg: &WebDavSyncConfig,
        snapshot: &SyncSnapshot,
        if_match_etag: Option<&str>,
    ) -> Result<bool, AppError> {
        // Preserve the old optional API while making its no-validator branch
        // safe for concurrent callers. Callers that update an existing object
        // must provide the ETag obtained from the preceding GET.
        self.put_snapshot(
            cfg,
            snapshot,
            Some(if_match_etag.map_or((IF_NONE_MATCH, "*"), |etag| (IF_MATCH, etag))),
        )
        .await
    }

    async fn put_snapshot(
        &self,
        cfg: &WebDavSyncConfig,
        snapshot: &SyncSnapshot,
        condition: Option<(HeaderName, &str)>,
    ) -> Result<bool, AppError> {
        snapshot.check_version()?;
        let (base, url) = self.base_and_target_url(cfg)?;
        let payload = serde_json::to_vec_pretty(snapshot)
            .map_err(|e| AppError::Storage(format!("Failed serializing sync snapshot: {e}")))?;

        debug!(target: "core_storage", bytes = payload.len(), "Uploading WebDAV sync snapshot");
        let client = self.build_client(&url)?;
        self.ensure_parent_collections(&client, &base, &url, cfg)
            .await?;
        let mut req = client
            .put(url)
            .basic_auth(&cfg.username, Some(&cfg.password))
            .header("Content-Type", "application/json; charset=utf-8")
            .body(payload);
        if let Some((header, value)) = condition {
            req = req.header(header, value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Network(format!("WebDAV PUT failed: {}", e.without_url())))?;

        if resp.status() == StatusCode::PRECONDITION_FAILED {
            return Ok(false);
        }
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "WebDAV PUT returned HTTP {}",
                resp.status()
            )));
        }
        Ok(true)
    }

    /// Executes full bidirectional sync with optimistic `ETag` / `If-Match` retry:
    /// export local -> download remote (+ETag) -> LWW + tombstone merge -> conditional PUT
    /// (re-downloading and re-merging once on HTTP 412 conflict) -> apply merged snapshot locally.
    pub async fn sync_bidirectional(
        &self,
        storage: &Storage,
        cfg: &WebDavSyncConfig,
        device_id: impl Into<String>,
    ) -> Result<SyncReport, AppError> {
        let device_id = device_id.into();
        let mut accepted_merge = None;

        for attempt in 0..2 {
            let local = storage.export_sync_snapshot(&device_id).await?;
            let (remote, etag) = self.download_snapshot_with_etag(cfg).await?;
            let merged = match &remote {
                Some(rem) => merge_snapshots(&local, rem, &device_id),
                None => local.clone(),
            };

            if remote.is_some() && etag.is_none() {
                return Err(AppError::Network(
                    "WebDAV sync refused because the existing snapshot has no ETag".into(),
                ));
            }

            // Only a 404 permits creation. Two clients observing the same
            // missing file must compete atomically, then re-merge on 412.
            // An existing file without a server ETag is not a missing file.
            let condition = if remote.is_none() {
                Some((IF_NONE_MATCH, "*"))
            } else {
                etag.as_deref().map(|etag| (IF_MATCH, etag))
            };
            let accepted = self.put_snapshot(cfg, &merged, condition).await?;
            if accepted {
                // Report the accepted revision only, even after an ETag retry.
                let conflicts = remote
                    .as_ref()
                    .map(|rem| SyncConflicts::between(&local, rem))
                    .unwrap_or_default();
                accepted_merge = Some((merged, remote.is_some(), conflicts));
                break;
            }
            debug!(
                target: "core_storage",
                attempt,
                "WebDAV write conflict (HTTP 412); re-downloading and re-merging"
            );
        }

        let (merged, remote_found, conflicts) = accepted_merge.ok_or_else(|| {
            AppError::Network(
                "WebDAV sync conflict (HTTP 412 Precondition Failed) persisted after retry".into(),
            )
        })?;

        storage.apply_sync_snapshot(&merged).await?;

        info!(
            target: "core_storage",
            remote_found,
            conflicts = conflicts.total(),
            repos = merged.repos.len(),
            history = merged.watch_history.len(),
            favorites = merged.favorites.len(),
            rules = merged.site_rules.len(),
            tombstones = merged.tombstones.len(),
            "WebDAV bidirectional sync completed"
        );

        Ok(SyncReport {
            remote_found,
            conflicts,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> WebDavSyncConfig {
        WebDavSyncConfig {
            endpoint_url: "https://dav.example.test:8443/account".into(),
            username: "example-user".into(),
            password: "example-password".into(),
            remote_path: "/media folder/历史.json".into(),
        }
    }

    #[test]
    fn sync_paths_stay_below_the_configured_collection() {
        let client = WebDavSyncClient::default();
        let mut cfg = account();
        let (base, target) = client.base_and_target_url(&cfg).unwrap();
        assert_eq!(base.as_str(), "https://dav.example.test:8443/account/");
        assert_eq!(target.origin(), base.origin());
        assert_eq!(
            target.path(),
            "/account/media%20folder/%E5%8E%86%E5%8F%B2.json"
        );
        for path in [
            "",
            "/",
            "//other.invalid/sync.json",
            "https://other.invalid/x",
            "/https://other.invalid",
            "https:/other.invalid",
            r"\\other.invalid\path",
            "../sync.json",
            "%2e./sync.json",
            "dir/../sync.json",
            "dir/file?token=secret",
            "folder/#fragment",
            "folder/%2Fother",
            "folder/%5Cother",
            "folder/\n../sync",
        ] {
            cfg.remote_path = path.into();
            assert!(client.base_and_target_url(&cfg).is_err(), "{path:?}");
        }
        cfg.remote_path = "/sync.json".into();
        for endpoint in [
            "ftp://dav.invalid",
            "https://user:pw@dav.invalid",
            "https://dav.invalid?k=1",
        ] {
            cfg.endpoint_url = endpoint.into();
            assert!(client.base_and_target_url(&cfg).is_err());
        }
    }

    #[tokio::test]
    async fn credentials_never_follow_get_mkcol_or_put_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let dav = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint_url = format!("http://{}/dav", dav.local_addr().unwrap());
        let location = format!("http://{}/elsewhere", other.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for method in ["GET", "MKCOL", "PUT"] {
                let (mut stream, _) = dav.accept().await.unwrap();
                let mut buf = [0; 1024];
                let n = stream.read(&mut buf).await.unwrap();
                assert!(buf[..n].starts_with(method.as_bytes()));
                let response = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let mut cfg = WebDavSyncConfig {
            endpoint_url,
            ..account()
        };
        let client = WebDavSyncClient::new(Duration::from_secs(2));
        let db = Storage::open_in_memory().unwrap();
        let snap = db.export_sync_snapshot("test").await.unwrap();
        assert!(client.download_snapshot(&cfg).await.is_err());
        assert!(client.upload_snapshot(&cfg, &snap).await.is_err());
        cfg.remote_path = "snapshot.json".into();
        assert!(client.upload_snapshot(&cfg, &snap).await.is_err());
        server.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(25), other.accept())
                .await
                .is_err()
        );
    }
}
