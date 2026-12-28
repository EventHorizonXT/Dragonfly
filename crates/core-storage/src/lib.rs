//! Local SQLite persistence layer (`WAL` mode + foreign keys) for repositories,
//! watch history, favorites, site rules, and encrypted KV settings.
//!
//! All database calls execute on Tokio's blocking thread pool via
//! `tokio::task::spawn_blocking` so UI / async runtimes are never blocked.

pub mod crypto;
pub mod logger;
pub mod schema;
pub mod webdav_sync;

use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use core_model::{media_record_id, AppError, FavoriteItem, RepoRecord, SiteRule, WatchHistory};
use rusqlite::{params, Connection, OptionalExtension};
use tracing::debug;

pub use crypto::SecretCipher;
pub use logger::RollingLogStore;
pub use webdav_sync::{
    load_webdav_config, merge_snapshots, save_webdav_config, SyncRepoMeta, SyncReport,
    SyncSiteRule, SyncSnapshot, SyncTombstone, WebDavSyncClient, WebDavSyncConfig,
    SYNC_SCHEMA_VERSION,
};

const DEFAULT_FALLBACK_SECRET: &[u8] = b"omnibox-default-local-key-change-on-host";
const SECRET_PREFIX: &str = "enc:v1:";

/// Loads or generates a per-installation 32-byte random master key stored beside the database
/// (`<db_dir>/.omnibox.key`, mode `0600` on Unix). Falls back to `DEFAULT_FALLBACK_SECRET` only
/// if the key file cannot be persisted.
fn load_or_create_host_secret(db_path: &Path) -> Vec<u8> {
    let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return DEFAULT_FALLBACK_SECRET.to_vec();
    };
    let key_path = parent.join(".omnibox.key");
    if let Ok(existing) = std::fs::read(&key_path) {
        if existing.len() >= 32 {
            return existing;
        }
    }
    let mut key = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut key);
    if std::fs::create_dir_all(parent).is_ok() && std::fs::write(&key_path, key).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
        }
        return key.to_vec();
    }
    DEFAULT_FALLBACK_SECRET.to_vec()
}

/// Asynchronous SQLite storage handle safe to clone and share across tasks.
#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
    cipher: SecretCipher,
    legacy_cipher: SecretCipher,
}

/// Single atomic operation inside [`Storage::apply_kv_batch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KvBatchOp {
    SetPlain(String, String),
    SetSecret(String, String),
    Delete(String),
}

impl Storage {
    /// Opens (or creates) a file-backed SQLite database in WAL mode using a per-installation
    /// randomly generated master secret stored alongside the database.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref();
        let secret = load_or_create_host_secret(path);
        Self::open_with_secret(path, &secret)
    }

    /// Opens a file-backed SQLite database with a custom master secret for `kv_settings` encryption.
    pub fn open_with_secret(
        path: impl AsRef<Path>,
        master_secret: &[u8],
    ) -> Result<Self, AppError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    AppError::Storage(format!(
                        "Failed to create database directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        }
        let conn = Connection::open(path).map_err(|e| {
            AppError::Storage(format!(
                "Failed to open SQLite database '{}': {e}",
                path.display()
            ))
        })?;
        schema::initialize_connection(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            cipher: SecretCipher::from_secret(master_secret),
            legacy_cipher: SecretCipher::from_secret(DEFAULT_FALLBACK_SECRET),
        })
    }

    /// Opens an in-memory SQLite database (primarily for tests).
    pub fn open_in_memory() -> Result<Self, AppError> {
        Self::open_in_memory_with_secret(DEFAULT_FALLBACK_SECRET)
    }

    /// Opens an in-memory SQLite database with a custom master secret.
    pub fn open_in_memory_with_secret(master_secret: &[u8]) -> Result<Self, AppError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| AppError::Storage(format!("Failed to open in-memory SQLite: {e}")))?;
        schema::initialize_connection(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            cipher: SecretCipher::from_secret(master_secret),
            legacy_cipher: SecretCipher::from_secret(DEFAULT_FALLBACK_SECRET),
        })
    }

    async fn run_blocking<F, T>(&self, op: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        let conn_arc = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn_arc
                .lock()
                .map_err(|_| AppError::Storage("SQLite connection mutex poisoned".into()))?;
            op(&mut guard)
        })
        .await
        .map_err(|e| AppError::Storage(format!("Storage background task failed: {e}")))?
    }

    /// Returns the active SQLite `journal_mode` and `foreign_keys` setting (for diagnostics/tests).
    pub async fn pragma_status(&self) -> Result<(String, bool), AppError> {
        self.run_blocking(|conn| {
            let journal_mode: String = conn
                .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
                .map_err(map_sql_err)?;
            let fk: i64 = conn
                .query_row("PRAGMA foreign_keys;", [], |row| row.get(0))
                .map_err(map_sql_err)?;
            Ok((journal_mode, fk == 1))
        })
        .await
    }

    // -------------------------------------------------------------------------
    // 1. Repositories (`repos` table — multi-repo management)
    // -------------------------------------------------------------------------

    /// Inserts or updates a repository record. If `repo.is_active` is true,
    /// atomically deactivates all other repositories in the same transaction.
    pub async fn upsert_repo(&self, repo: RepoRecord) -> Result<(), AppError> {
        debug!(target: "core_storage", repo_id = %repo.id, active = repo.is_active, "Upserting repo");
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            if repo.is_active {
                tx.execute("UPDATE repos SET is_active = 0;", [])
                    .map_err(map_sql_err)?;
            }
            tx.execute(
                "INSERT INTO repos (id, name, url, raw_json, is_active, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     url = excluded.url,
                     raw_json = excluded.raw_json,
                     is_active = excluded.is_active,
                     updated_at = excluded.updated_at;",
                params![
                    repo.id,
                    repo.name,
                    repo.url,
                    repo.raw_json,
                    i32::from(repo.is_active),
                    repo.updated_at,
                ],
            )
            .map_err(map_sql_err)?;
            tx.execute(
                "DELETE FROM sync_tombstones WHERE kind = 'repo' AND record_id = ?1;",
                params![repo.id],
            )
            .map_err(map_sql_err)?;
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Lists all saved repositories ordered by active first, then `updated_at DESC`.
    pub async fn list_repos(&self) -> Result<Vec<RepoRecord>, AppError> {
        self.run_blocking(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, url, raw_json, is_active, updated_at
                     FROM repos
                     ORDER BY is_active DESC, updated_at DESC;",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map([], map_repo_row)
                .map_err(map_sql_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sql_err)?;
            Ok(rows)
        })
        .await
    }

    /// Returns the currently active repository, if any.
    pub async fn get_active_repo(&self) -> Result<Option<RepoRecord>, AppError> {
        self.run_blocking(|conn| {
            conn.query_row(
                "SELECT id, name, url, raw_json, is_active, updated_at
                 FROM repos
                 WHERE is_active = 1
                 LIMIT 1;",
                [],
                map_repo_row,
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    /// Atomically switches the active repository to `repo_id`.
    /// Returns `AppError::Storage` if `repo_id` does not exist.
    pub async fn set_active_repo(&self, repo_id: impl Into<String>) -> Result<(), AppError> {
        let repo_id = repo_id.into();
        debug!(target: "core_storage", repo_id = %repo_id, "Switching active repo");
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM repos WHERE id = ?1);",
                    params![repo_id],
                    |row| row.get::<_, i64>(0).map(|v| v == 1),
                )
                .map_err(map_sql_err)?;
            if !exists {
                return Err(AppError::Storage(format!(
                    "Cannot activate unknown repo '{repo_id}'"
                )));
            }
            tx.execute("UPDATE repos SET is_active = 0;", [])
                .map_err(map_sql_err)?;
            tx.execute(
                "UPDATE repos SET is_active = 1 WHERE id = ?1;",
                params![repo_id],
            )
            .map_err(map_sql_err)?;
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Deletes a repository by ID and records a sync tombstone. Returns `true` if a row was removed.
    pub async fn delete_repo(&self, repo_id: impl Into<String>) -> Result<bool, AppError> {
        let repo_id = repo_id.into();
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let affected = tx
                .execute("DELETE FROM repos WHERE id = ?1;", params![repo_id])
                .map_err(map_sql_err)?;
            if affected > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES ('repo', ?1, ?2)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![repo_id, now],
                )
                .map_err(map_sql_err)?;
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    /// Renames a saved repository in place while preserving its ID, URL, cached JSON, and active flag.
    pub async fn rename_repo(
        &self,
        repo_id: impl Into<String>,
        new_name: impl Into<String>,
    ) -> Result<bool, AppError> {
        let repo_id = repo_id.into();
        let new_name = new_name.into().trim().to_string();
        if new_name.is_empty() {
            return Err(AppError::Storage("配置名称不能为空".into()));
        }
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let affected = conn
                .execute(
                    "UPDATE repos SET name = ?2, updated_at = ?3 WHERE id = ?1;",
                    params![repo_id, new_name, now],
                )
                .map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    /// Atomically replaces an existing repository record (e.g., when editing its URL changes the ID).
    pub async fn replace_repo(
        &self,
        old_repo_id: impl Into<String>,
        replacement: RepoRecord,
    ) -> Result<(), AppError> {
        let old_repo_id = old_repo_id.into();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            if replacement.is_active {
                tx.execute("UPDATE repos SET is_active = 0;", [])
                    .map_err(map_sql_err)?;
            }
            if old_repo_id != replacement.id {
                let now = Utc::now().timestamp();
                tx.execute("DELETE FROM repos WHERE id = ?1;", params![old_repo_id])
                    .map_err(map_sql_err)?;
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES ('repo', ?1, ?2)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![old_repo_id, now],
                )
                .map_err(map_sql_err)?;
            }
            tx.execute(
                "INSERT INTO repos (id, name, url, raw_json, is_active, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     url = excluded.url,
                     raw_json = excluded.raw_json,
                     is_active = excluded.is_active,
                     updated_at = excluded.updated_at;",
                params![
                    replacement.id,
                    replacement.name,
                    replacement.url,
                    replacement.raw_json,
                    i32::from(replacement.is_active),
                    replacement.updated_at,
                ],
            )
            .map_err(map_sql_err)?;
            tx.execute(
                "DELETE FROM sync_tombstones WHERE kind = 'repo' AND record_id = ?1;",
                params![replacement.id],
            )
            .map_err(map_sql_err)?;
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    // -------------------------------------------------------------------------
    // 2. Watch History (`watch_history` table)
    // -------------------------------------------------------------------------

    /// Inserts or updates a watch history entry and its playback progress.
    pub async fn upsert_history(&self, mut item: WatchHistory) -> Result<(), AppError> {
        if item.id.trim().is_empty() {
            item.id = media_record_id(&item.site_key, &item.vod_id);
        }
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO watch_history (
                    id, site_key, vod_id, title, poster, play_flag,
                    episode_index, episode_name, position_ms, duration_ms,
                    intro_skip_ms, outro_skip_ms, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    poster = excluded.poster,
                    play_flag = excluded.play_flag,
                    episode_index = excluded.episode_index,
                    episode_name = excluded.episode_name,
                    position_ms = excluded.position_ms,
                    duration_ms = excluded.duration_ms,
                    intro_skip_ms = excluded.intro_skip_ms,
                    outro_skip_ms = excluded.outro_skip_ms,
                    updated_at = excluded.updated_at;",
                params![
                    item.id,
                    item.site_key,
                    item.vod_id,
                    item.title,
                    item.poster,
                    item.play_flag,
                    item.episode_index,
                    item.episode_name,
                    item.position_ms,
                    item.duration_ms,
                    item.intro_skip_ms,
                    item.outro_skip_ms,
                    item.updated_at,
                ],
            )
            .map_err(map_sql_err)?;
            conn.execute(
                "DELETE FROM sync_tombstones WHERE kind = 'history' AND record_id = ?1;",
                params![item.id],
            )
            .map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Fetches a single watch history entry by `(site_key, vod_id)`.
    pub async fn get_history(
        &self,
        site_key: &str,
        vod_id: &str,
    ) -> Result<Option<WatchHistory>, AppError> {
        let id = media_record_id(site_key, vod_id);
        self.run_blocking(move |conn| {
            conn.query_row(
                "SELECT id, site_key, vod_id, title, poster, play_flag,
                        episode_index, episode_name, position_ms, duration_ms,
                        intro_skip_ms, outro_skip_ms, updated_at
                 FROM watch_history
                 WHERE id = ?1;",
                params![id],
                map_history_row,
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    /// Lists watch history ordered by `updated_at DESC` (backed by `idx_history_updated`).
    pub async fn list_history(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<WatchHistory>, AppError> {
        self.run_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, site_key, vod_id, title, poster, play_flag,
                            episode_index, episode_name, position_ms, duration_ms,
                            intro_skip_ms, outro_skip_ms, updated_at
                     FROM watch_history
                     ORDER BY updated_at DESC
                     LIMIT ?1 OFFSET ?2;",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(params![limit as i64, offset as i64], map_history_row)
                .map_err(map_sql_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sql_err)?;
            Ok(rows)
        })
        .await
    }

    /// Deletes a single watch history item by `(site_key, vod_id)` and records a sync tombstone.
    pub async fn delete_history(&self, site_key: &str, vod_id: &str) -> Result<bool, AppError> {
        let id = media_record_id(site_key, vod_id);
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let affected = tx
                .execute("DELETE FROM watch_history WHERE id = ?1;", params![id])
                .map_err(map_sql_err)?;
            if affected > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES ('history', ?1, ?2)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![id, now],
                )
                .map_err(map_sql_err)?;
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    /// Clears all watch history entries (recording sync tombstones) and returns the number of deleted rows.
    pub async fn clear_history(&self) -> Result<usize, AppError> {
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            tx.execute(
                "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                 SELECT 'history', id, ?1 FROM watch_history WHERE true
                 ON CONFLICT(kind, record_id) DO UPDATE SET
                    deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                params![now],
            )
            .map_err(map_sql_err)?;
            let affected = tx
                .execute("DELETE FROM watch_history;", [])
                .map_err(map_sql_err)?;
            tx.commit().map_err(map_sql_err)?;
            Ok(affected)
        })
        .await
    }

    // -------------------------------------------------------------------------
    // 3. Favorites (`favorites` table)
    // -------------------------------------------------------------------------

    /// Adds or updates a favorite item.
    pub async fn add_favorite(&self, mut item: FavoriteItem) -> Result<(), AppError> {
        if item.id.trim().is_empty() {
            item.id = media_record_id(&item.site_key, &item.vod_id);
        }
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO favorites (id, site_key, vod_id, title, poster, remarks, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    poster = excluded.poster,
                    remarks = excluded.remarks,
                    created_at = excluded.created_at;",
                params![
                    item.id,
                    item.site_key,
                    item.vod_id,
                    item.title,
                    item.poster,
                    item.remarks,
                    item.created_at,
                ],
            )
            .map_err(map_sql_err)?;
            conn.execute(
                "DELETE FROM sync_tombstones WHERE kind = 'favorite' AND record_id = ?1;",
                params![item.id],
            )
            .map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Removes a favorite item by `(site_key, vod_id)` and records a sync tombstone. Returns `true` if removed.
    pub async fn remove_favorite(&self, site_key: &str, vod_id: &str) -> Result<bool, AppError> {
        let id = media_record_id(site_key, vod_id);
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let affected = tx
                .execute("DELETE FROM favorites WHERE id = ?1;", params![id])
                .map_err(map_sql_err)?;
            if affected > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES ('favorite', ?1, ?2)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![id, now],
                )
                .map_err(map_sql_err)?;
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    /// Checks whether `(site_key, vod_id)` is currently favorited.
    pub async fn is_favorite(&self, site_key: &str, vod_id: &str) -> Result<bool, AppError> {
        let id = media_record_id(site_key, vod_id);
        self.run_blocking(move |conn| {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM favorites WHERE id = ?1);",
                params![id],
                |row| row.get::<_, i64>(0).map(|v| v == 1),
            )
            .map_err(map_sql_err)
        })
        .await
    }

    /// Lists favorites ordered by `created_at DESC`.
    pub async fn list_favorites(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<FavoriteItem>, AppError> {
        self.run_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, site_key, vod_id, title, poster, remarks, created_at
                     FROM favorites
                     ORDER BY created_at DESC
                     LIMIT ?1 OFFSET ?2;",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(params![limit as i64, offset as i64], map_favorite_row)
                .map_err(map_sql_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sql_err)?;
            Ok(rows)
        })
        .await
    }

    // -------------------------------------------------------------------------
    // 4. Site Rules (`site_rules` table)
    // -------------------------------------------------------------------------

    /// Inserts or updates a per-site visibility / custom weight rule.
    pub async fn upsert_site_rule(&self, rule: SiteRule) -> Result<(), AppError> {
        self.upsert_site_rule_at(rule, Utc::now().timestamp()).await
    }

    /// Inserts or updates a site rule with an explicit timestamp (used by WebDAV LWW sync).
    pub async fn upsert_site_rule_at(
        &self,
        rule: SiteRule,
        updated_at: i64,
    ) -> Result<(), AppError> {
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO site_rules (site_key, is_hidden, custom_weight, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(site_key) DO UPDATE SET
                    is_hidden = excluded.is_hidden,
                    custom_weight = excluded.custom_weight,
                    updated_at = excluded.updated_at;",
                params![
                    rule.site_key,
                    i32::from(rule.is_hidden),
                    rule.custom_weight,
                    updated_at
                ],
            )
            .map_err(map_sql_err)?;
            conn.execute(
                "DELETE FROM sync_tombstones WHERE kind = 'site_rule' AND record_id = ?1;",
                params![rule.site_key],
            )
            .map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Fetches a single site rule by `site_key`.
    pub async fn get_site_rule(&self, site_key: &str) -> Result<Option<SiteRule>, AppError> {
        let key = site_key.to_string();
        self.run_blocking(move |conn| {
            conn.query_row(
                "SELECT site_key, is_hidden, custom_weight
                 FROM site_rules
                 WHERE site_key = ?1;",
                params![key],
                map_site_rule_row,
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    /// Lists all configured site rules.
    pub async fn list_site_rules(&self) -> Result<Vec<SiteRule>, AppError> {
        self.run_blocking(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT site_key, is_hidden, custom_weight
                     FROM site_rules
                     ORDER BY custom_weight DESC, site_key ASC;",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map([], map_site_rule_row)
                .map_err(map_sql_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sql_err)?;
            Ok(rows)
        })
        .await
    }

    /// Deletes a site rule by `site_key` and records a sync tombstone.
    pub async fn delete_site_rule(&self, site_key: &str) -> Result<bool, AppError> {
        let key = site_key.to_string();
        let now = Utc::now().timestamp();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;
            let affected = tx
                .execute("DELETE FROM site_rules WHERE site_key = ?1;", params![key])
                .map_err(map_sql_err)?;
            if affected > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES ('site_rule', ?1, ?2)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![key, now],
                )
                .map_err(map_sql_err)?;
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    // -------------------------------------------------------------------------
    // 5. Key-Value Settings (`kv_settings` table, plain & encrypted)
    // -------------------------------------------------------------------------

    /// Stores a plain key-value setting.
    pub async fn set_kv(
        &self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<(), AppError> {
        let key = key.into();
        let value = value.into();
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO kv_settings (key, value)
                 VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
                params![key, value],
            )
            .map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Reads a plain key-value setting.
    pub async fn get_kv(&self, key: &str) -> Result<Option<String>, AppError> {
        let key = key.to_string();
        self.run_blocking(move |conn| {
            conn.query_row(
                "SELECT value FROM kv_settings WHERE key = ?1;",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    /// Deletes a key-value setting.
    pub async fn delete_kv(&self, key: &str) -> Result<bool, AppError> {
        let key = key.to_string();
        self.run_blocking(move |conn| {
            let affected = conn
                .execute("DELETE FROM kv_settings WHERE key = ?1;", params![key])
                .map_err(map_sql_err)?;
            Ok(affected > 0)
        })
        .await
    }

    /// HIG-23: Atomically deletes multiple KV keys inside a single SQLite transaction so
    /// multi-key credential removal never leaves orphaned URL or PIN records on partial failure.
    pub async fn delete_kv_batch(&self, keys: &[&str]) -> Result<(), AppError> {
        if keys.is_empty() {
            return Ok(());
        }
        let owned: Vec<String> = keys.iter().map(|k| (*k).to_string()).collect();
        self.run_blocking(move |conn| {
            let tx = conn.unchecked_transaction().map_err(map_sql_err)?;
            {
                let mut stmt = tx
                    .prepare("DELETE FROM kv_settings WHERE key = ?1;")
                    .map_err(map_sql_err)?;
                for key in &owned {
                    stmt.execute(params![key]).map_err(map_sql_err)?;
                }
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// HIG-23: Atomically applies a mixed sequence of plain sets, encrypted secret sets, and
    /// deletes inside ONE SQLite transaction (encrypting all secrets before opening the tx).
    pub async fn apply_kv_batch(&self, ops: &[KvBatchOp]) -> Result<(), AppError> {
        if ops.is_empty() {
            return Ok(());
        }
        enum PreparedOp {
            Upsert(String, String),
            Delete(String),
        }
        let mut prepared = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                KvBatchOp::SetPlain(k, v) => prepared.push(PreparedOp::Upsert(k.clone(), v.clone())),
                KvBatchOp::SetSecret(k, plain) => {
                    let enc = format!("{SECRET_PREFIX}{}", self.cipher.encrypt(plain)?);
                    prepared.push(PreparedOp::Upsert(k.clone(), enc));
                }
                KvBatchOp::Delete(k) => prepared.push(PreparedOp::Delete(k.clone())),
            }
        }
        self.run_blocking(move |conn| {
            let tx = conn.unchecked_transaction().map_err(map_sql_err)?;
            {
                let mut upsert_stmt = tx
                    .prepare(
                        "INSERT INTO kv_settings (key, value)
                         VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
                    )
                    .map_err(map_sql_err)?;
                let mut del_stmt = tx
                    .prepare("DELETE FROM kv_settings WHERE key = ?1;")
                    .map_err(map_sql_err)?;
                for op in &prepared {
                    match op {
                        PreparedOp::Upsert(k, v) => {
                            upsert_stmt.execute(params![k, v]).map_err(map_sql_err)?;
                        }
                        PreparedOp::Delete(k) => {
                            del_stmt.execute(params![k]).map_err(map_sql_err)?;
                        }
                    }
                }
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Encrypts `plaintext` with ChaCha20-Poly1305 before persisting to `kv_settings`.
    /// Plaintext is never written to logs.
    pub async fn set_secret_kv(
        &self,
        key: impl Into<String>,
        plaintext: &str,
    ) -> Result<(), AppError> {
        let encrypted = format!("{SECRET_PREFIX}{}", self.cipher.encrypt(plaintext)?);
        self.set_kv(key, encrypted).await
    }

    /// Atomically encrypts and persists multiple secret KV pairs inside a single SQLite
    /// transaction so multi-key credential updates either all commit or all roll back.
    pub async fn set_secret_kv_batch(&self, entries: &[(&str, &str)]) -> Result<(), AppError> {
        self.set_secret_kv_batch_guarded(entries, || true)
            .await
            .map(|_| ())
    }

    /// Atomically encrypts and persists multiple secret KV pairs inside a single SQLite
    /// transaction only if `should_commit()` returns `true` while holding `commit_lock`.
    /// Because `commit_lock` stays held across `should_commit()` and `tx.commit()`, concurrent
    /// cancellation on the same lock cannot interleave between the check and SQLite commit.
    pub async fn set_secret_kv_batch_locked<F>(
        &self,
        entries: &[(&str, &str)],
        commit_lock: Arc<std::sync::Mutex<()>>,
        should_commit: F,
    ) -> Result<bool, AppError>
    where
        F: FnOnce() -> bool + Send + 'static,
    {
        if entries.is_empty() {
            let _guard = commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(should_commit());
        }
        let mut encrypted_pairs = Vec::with_capacity(entries.len());
        for (k, plaintext) in entries {
            let encrypted = format!("{SECRET_PREFIX}{}", self.cipher.encrypt(plaintext)?);
            encrypted_pairs.push(((*k).to_string(), encrypted));
        }
        self.run_blocking(move |conn| {
            let _guard = commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            if !should_commit() {
                return Ok(false);
            }
            let tx = conn.unchecked_transaction().map_err(map_sql_err)?;
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO kv_settings (key, value)
                         VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
                    )
                    .map_err(map_sql_err)?;
                for (k, v) in &encrypted_pairs {
                    stmt.execute(params![k, v]).map_err(map_sql_err)?;
                }
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(true)
        })
        .await
    }

    /// Atomically encrypts and persists multiple secret KV pairs inside a single SQLite
    /// transaction only if `should_commit()` returns `true` inside the blocking SQLite section.
    /// Returns `Ok(true)` if committed, `Ok(false)` if aborted by the guard before writing.
    pub async fn set_secret_kv_batch_guarded<F>(
        &self,
        entries: &[(&str, &str)],
        should_commit: F,
    ) -> Result<bool, AppError>
    where
        F: FnOnce() -> bool + Send + 'static,
    {
        self.set_secret_kv_batch_locked(entries, Arc::new(std::sync::Mutex::new(())), should_commit)
            .await
    }

    /// Atomically persists a mixed batch of KV settings in a single SQLite transaction,
    /// encrypting every key matching `cloud_*` at rest and storing other keys plainly.
    pub async fn set_kv_batch_auto_secret(
        &self,
        entries: &[(String, String)],
    ) -> Result<(), AppError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut prepared = Vec::with_capacity(entries.len());
        for (k, v) in entries {
            let stored = if k.starts_with("cloud_") {
                format!("{SECRET_PREFIX}{}", self.cipher.encrypt(v)?)
            } else {
                v.clone()
            };
            prepared.push((k.clone(), stored));
        }
        self.run_blocking(move |conn| {
            let tx = conn.unchecked_transaction().map_err(map_sql_err)?;
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO kv_settings (key, value)
                         VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
                    )
                    .map_err(map_sql_err)?;
                for (k, v) in &prepared {
                    stmt.execute(params![k, v]).map_err(map_sql_err)?;
                }
            }
            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }

    /// Reads and decrypts a secret previously stored with [`Self::set_secret_kv`].
    /// Transparently supports legacy records encrypted with the pre-v2 fallback key.
    pub async fn get_secret_kv(&self, key: &str) -> Result<Option<String>, AppError> {
        let Some(raw) = self.get_kv(key).await? else {
            return Ok(None);
        };
        let payload = raw.strip_prefix(SECRET_PREFIX).unwrap_or(&raw);
        if let Ok(plain) = self.cipher.decrypt(payload) {
            return Ok(Some(plain));
        }
        if let Ok(plain) = self.legacy_cipher.decrypt(payload) {
            let _ = self.set_secret_kv(key, &plain).await;
            return Ok(Some(plain));
        }
        Err(AppError::Storage(format!(
            "Failed to decrypt secret kv '{key}'"
        )))
    }

    /// R5-HIG-02: Strictly reads a secret KV value (migrating legacy plaintext if needed),
    /// returning `Ok(None)` ONLY when the key is genuinely absent and `Err(...)` whenever an
    /// existing encrypted value fails decryption — NEVER disguising unreadable secrets as absent!
    pub async fn get_secret_kv_strict(&self, key: &str) -> Result<Option<String>, AppError> {
        let Some(raw) = self.get_kv(key).await? else {
            return Ok(None);
        };
        if let Some(payload) = raw.strip_prefix(SECRET_PREFIX) {
            if let Ok(plain) = self.cipher.decrypt(payload) {
                return Ok(Some(plain));
            }
            if let Ok(plain) = self.legacy_cipher.decrypt(payload) {
                let _ = self.set_secret_kv(key, &plain).await;
                return Ok(Some(plain));
            }
            return Err(AppError::Storage(format!(
                "Failed to decrypt secret kv '{key}'"
            )));
        }
        if !raw.is_empty() {
            let _ = self.set_secret_kv(key, &raw).await;
        }
        Ok(Some(raw))
    }

    /// Test helper: toggles SQLite `PRAGMA query_only` so integration tests can deterministically
    /// simulate write failures while reads continue succeeding (R6-HIG-03 / R6-HIG-08 / HIG-23).
    #[doc(hidden)]
    pub async fn set_query_only_for_test(&self, enabled: bool) -> Result<(), AppError> {
        let sql = if enabled {
            "PRAGMA query_only = ON;"
        } else {
            "PRAGMA query_only = OFF;"
        };
        self.run_blocking(move |conn| {
            conn.execute_batch(sql)
                .map_err(|e| AppError::Storage(format!("Failed to set query_only: {e}")))
        })
        .await
    }

    /// Reads a secret KV value and transparently migrates legacy plaintext values (e.g. pre-B0
    /// `cloud_*` cookies stored via `set_kv`) to encrypted storage on read.
    pub async fn get_secret_or_migrate_plain_kv(
        &self,
        key: &str,
    ) -> Result<Option<String>, AppError> {
        let Some(raw) = self.get_kv(key).await? else {
            return Ok(None);
        };
        if let Some(payload) = raw.strip_prefix(SECRET_PREFIX) {
            if let Ok(plain) = self.cipher.decrypt(payload) {
                return Ok(Some(plain));
            }
            if let Ok(plain) = self.legacy_cipher.decrypt(payload) {
                let _ = self.set_secret_kv(key, &plain).await;
                return Ok(Some(plain));
            }
            return Ok(None);
        }
        if !raw.is_empty() {
            let _ = self.set_secret_kv(key, &raw).await;
        }
        Ok(Some(raw))
    }

    // -------------------------------------------------------------------------
    // 6. WebDAV Snapshot Export & Atomic Import
    // -------------------------------------------------------------------------

    /// Exports local `repos` (URL metadata only), `watch_history`, `favorites`,
    /// and `site_rules` into a timestamped [`SyncSnapshot`].
    pub async fn export_sync_snapshot(
        &self,
        device_id: impl Into<String>,
    ) -> Result<SyncSnapshot, AppError> {
        let device_id = device_id.into();
        self.run_blocking(move |conn| {
            let repos = {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, name, url, is_active, updated_at
                         FROM repos
                         ORDER BY updated_at DESC;",
                    )
                    .map_err(map_sql_err)?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok(SyncRepoMeta {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            url: row.get(2)?,
                            is_active: row.get::<_, i64>(3)? != 0,
                            updated_at: row.get(4)?,
                        })
                    })
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;
                rows
            };

            let watch_history = {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, site_key, vod_id, title, poster, play_flag,
                                episode_index, episode_name, position_ms, duration_ms,
                                intro_skip_ms, outro_skip_ms, updated_at
                         FROM watch_history
                         ORDER BY updated_at DESC;",
                    )
                    .map_err(map_sql_err)?;
                let rows = stmt
                    .query_map([], map_history_row)
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;
                rows
            };

            let favorites = {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, site_key, vod_id, title, poster, remarks, created_at
                         FROM favorites
                         ORDER BY created_at DESC;",
                    )
                    .map_err(map_sql_err)?;
                let rows = stmt
                    .query_map([], map_favorite_row)
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;
                rows
            };

            let site_rules = {
                let mut stmt = conn
                    .prepare(
                        "SELECT site_key, is_hidden, custom_weight, updated_at
                         FROM site_rules
                         ORDER BY site_key ASC;",
                    )
                    .map_err(map_sql_err)?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok(SyncSiteRule {
                            site_key: row.get(0)?,
                            is_hidden: row.get::<_, i64>(1)? != 0,
                            custom_weight: row.get(2)?,
                            updated_at: row.get(3)?,
                        })
                    })
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;
                rows
            };

            let tombstones = {
                let mut stmt = conn
                    .prepare(
                        "SELECT kind, record_id, deleted_at
                         FROM sync_tombstones
                         ORDER BY kind ASC, record_id ASC;",
                    )
                    .map_err(map_sql_err)?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok(SyncTombstone {
                            kind: row.get(0)?,
                            id: row.get(1)?,
                            deleted_at: row.get(2)?,
                        })
                    })
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;
                rows
            };

            Ok(SyncSnapshot {
                schema_version: SYNC_SCHEMA_VERSION,
                exported_at: Utc::now().timestamp(),
                device_id,
                repos,
                watch_history,
                favorites,
                site_rules,
                tombstones,
            })
        })
        .await
    }

    /// Atomically applies a merged [`SyncSnapshot`] to local SQLite tables,
    /// applying deletion tombstones and preserving any existing cached `repos.raw_json`
    /// when only metadata changed.
    pub async fn apply_sync_snapshot(&self, snapshot: &SyncSnapshot) -> Result<(), AppError> {
        let snapshot = snapshot.clone();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_sql_err)?;

            for tomb in &snapshot.tombstones {
                tx.execute(
                    "INSERT INTO sync_tombstones (kind, record_id, deleted_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(kind, record_id) DO UPDATE SET
                        deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at);",
                    params![tomb.kind, tomb.id, tomb.deleted_at],
                )
                .map_err(map_sql_err)?;

                match tomb.kind.as_str() {
                    "repo" => {
                        tx.execute(
                            "DELETE FROM repos WHERE id = ?1 AND updated_at < ?2;",
                            params![tomb.id, tomb.deleted_at],
                        )
                        .map_err(map_sql_err)?;
                    }
                    "history" => {
                        tx.execute(
                            "DELETE FROM watch_history WHERE id = ?1 AND updated_at < ?2;",
                            params![tomb.id, tomb.deleted_at],
                        )
                        .map_err(map_sql_err)?;
                    }
                    "favorite" => {
                        tx.execute(
                            "DELETE FROM favorites WHERE id = ?1 AND created_at < ?2;",
                            params![tomb.id, tomb.deleted_at],
                        )
                        .map_err(map_sql_err)?;
                    }
                    "site_rule" => {
                        tx.execute(
                            "DELETE FROM site_rules WHERE site_key = ?1 AND updated_at < ?2;",
                            params![tomb.id, tomb.deleted_at],
                        )
                        .map_err(map_sql_err)?;
                    }
                    _ => {}
                }
            }

            if snapshot.repos.iter().any(|r| r.is_active) {
                tx.execute("UPDATE repos SET is_active = 0;", [])
                    .map_err(map_sql_err)?;
            }
            for repo in &snapshot.repos {
                tx.execute(
                    "INSERT INTO repos (id, name, url, raw_json, is_active, updated_at)
                     VALUES (?1, ?2, ?3, NULL, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                        name = excluded.name,
                        url = excluded.url,
                        is_active = excluded.is_active,
                        updated_at = excluded.updated_at;",
                    params![
                        repo.id,
                        repo.name,
                        repo.url,
                        i32::from(repo.is_active),
                        repo.updated_at,
                    ],
                )
                .map_err(map_sql_err)?;
            }

            for item in &snapshot.watch_history {
                tx.execute(
                    "INSERT INTO watch_history (
                        id, site_key, vod_id, title, poster, play_flag,
                        episode_index, episode_name, position_ms, duration_ms,
                        intro_skip_ms, outro_skip_ms, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                     ON CONFLICT(id) DO UPDATE SET
                        title = excluded.title,
                        poster = excluded.poster,
                        play_flag = excluded.play_flag,
                        episode_index = excluded.episode_index,
                        episode_name = excluded.episode_name,
                        position_ms = excluded.position_ms,
                        duration_ms = excluded.duration_ms,
                        intro_skip_ms = excluded.intro_skip_ms,
                        outro_skip_ms = excluded.outro_skip_ms,
                        updated_at = excluded.updated_at;",
                    params![
                        item.id,
                        item.site_key,
                        item.vod_id,
                        item.title,
                        item.poster,
                        item.play_flag,
                        item.episode_index,
                        item.episode_name,
                        item.position_ms,
                        item.duration_ms,
                        item.intro_skip_ms,
                        item.outro_skip_ms,
                        item.updated_at,
                    ],
                )
                .map_err(map_sql_err)?;
            }

            for fav in &snapshot.favorites {
                tx.execute(
                    "INSERT INTO favorites (id, site_key, vod_id, title, poster, remarks, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET
                        title = excluded.title,
                        poster = excluded.poster,
                        remarks = excluded.remarks,
                        created_at = excluded.created_at;",
                    params![
                        fav.id,
                        fav.site_key,
                        fav.vod_id,
                        fav.title,
                        fav.poster,
                        fav.remarks,
                        fav.created_at,
                    ],
                )
                .map_err(map_sql_err)?;
            }

            for rule in &snapshot.site_rules {
                tx.execute(
                    "INSERT INTO site_rules (site_key, is_hidden, custom_weight, updated_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(site_key) DO UPDATE SET
                        is_hidden = excluded.is_hidden,
                        custom_weight = excluded.custom_weight,
                        updated_at = excluded.updated_at;",
                    params![
                        rule.site_key,
                        i32::from(rule.is_hidden),
                        rule.custom_weight,
                        rule.updated_at,
                    ],
                )
                .map_err(map_sql_err)?;
            }

            tx.commit().map_err(map_sql_err)?;
            Ok(())
        })
        .await
    }
}

fn map_sql_err(err: rusqlite::Error) -> AppError {
    AppError::Storage(err.to_string())
}

fn map_repo_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RepoRecord> {
    Ok(RepoRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        url: row.get(2)?,
        raw_json: row.get(3)?,
        is_active: row.get::<_, i64>(4)? != 0,
        updated_at: row.get(5)?,
    })
}

fn map_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WatchHistory> {
    Ok(WatchHistory {
        id: row.get(0)?,
        site_key: row.get(1)?,
        vod_id: row.get(2)?,
        title: row.get(3)?,
        poster: row.get(4)?,
        play_flag: row.get(5)?,
        episode_index: row.get(6)?,
        episode_name: row.get(7)?,
        position_ms: row.get(8)?,
        duration_ms: row.get(9)?,
        intro_skip_ms: row.get(10)?,
        outro_skip_ms: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn map_favorite_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FavoriteItem> {
    Ok(FavoriteItem {
        id: row.get(0)?,
        site_key: row.get(1)?,
        vod_id: row.get(2)?,
        title: row.get(3)?,
        poster: row.get(4)?,
        remarks: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn map_site_rule_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SiteRule> {
    Ok(SiteRule {
        site_key: row.get(0)?,
        is_hidden: row.get::<_, i64>(1)? != 0,
        custom_weight: row.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct TempDbPath(PathBuf);

    impl TempDbPath {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "omnibox_storage_test_{label}_{}_{nanos}",
                std::process::id()
            ));
            Self(dir.join("omnibox.db"))
        }
    }

    impl Drop for TempDbPath {
        fn drop(&mut self) {
            if let Some(parent) = self.0.parent() {
                let _ = std::fs::remove_dir_all(parent);
            }
        }
    }

    #[tokio::test]
    async fn file_backed_sqlite_enables_wal_foreign_keys_and_persists_across_reopen() {
        let temp = TempDbPath::new("wal");

        {
            let db = Storage::open_with_secret(&temp.0, b"test-device-secret").unwrap();
            let (journal_mode, fk) = db.pragma_status().await.unwrap();
            assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
            assert!(fk);

            db.set_kv("ui_layout_override", "tv").await.unwrap();
            db.set_secret_kv("webdav_password", "super-secret-pass-123")
                .await
                .unwrap();

            // Verify raw column value is NOT plaintext.
            let raw_stored = db.get_kv("webdav_password").await.unwrap().unwrap();
            assert!(raw_stored.starts_with("enc:v1:"));
            assert!(!raw_stored.contains("super-secret-pass-123"));
        }

        // Reopen with the same secret and verify persistence.
        let reopened = Storage::open_with_secret(&temp.0, b"test-device-secret").unwrap();
        assert_eq!(
            reopened
                .get_kv("ui_layout_override")
                .await
                .unwrap()
                .as_deref(),
            Some("tv")
        );
        assert_eq!(
            reopened
                .get_secret_kv("webdav_password")
                .await
                .unwrap()
                .as_deref(),
            Some("super-secret-pass-123")
        );

        // Wrong secret must fail decryption cleanly without panic.
        let wrong_key = Storage::open_with_secret(&temp.0, b"wrong-secret").unwrap();
        assert!(wrong_key.get_secret_kv("webdav_password").await.is_err());
    }

    #[tokio::test]
    async fn multi_repo_switch_keeps_single_active_repo() {
        let db = Storage::open_in_memory().unwrap();

        db.upsert_repo(RepoRecord {
            id: "repo_a".into(),
            name: "主仓 A".into(),
            url: "https://a.example.com/config.json".into(),
            raw_json: Some("{}".into()),
            is_active: true,
            updated_at: 100,
        })
        .await
        .unwrap();

        db.upsert_repo(RepoRecord {
            id: "repo_b".into(),
            name: "备仓 B".into(),
            url: "https://b.example.com/config.json".into(),
            raw_json: Some("{}".into()),
            is_active: false,
            updated_at: 200,
        })
        .await
        .unwrap();

        assert_eq!(db.get_active_repo().await.unwrap().unwrap().id, "repo_a");

        // Switch active repo to B atomically
        db.set_active_repo("repo_b").await.unwrap();
        assert_eq!(db.get_active_repo().await.unwrap().unwrap().id, "repo_b");

        let all = db.list_repos().await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().filter(|r| r.is_active).count(), 1);
        assert_eq!(all[0].id, "repo_b");

        // Activating unknown repo returns Storage error
        assert!(db.set_active_repo("missing").await.is_err());
    }

    #[tokio::test]
    async fn watch_history_crud_ordering_and_progress_resume() {
        let db = Storage::open_in_memory().unwrap();

        db.upsert_history(WatchHistory {
            id: String::new(), // auto-populated as "{site_key}::{vod_id}"
            site_key: "cms_hd".into(),
            vod_id: "1001".into(),
            title: "流浪地球2".into(),
            poster: Some("https://img.example.com/1001.jpg".into()),
            play_flag: "蓝光直连".into(),
            episode_index: 0,
            episode_name: "正片".into(),
            position_ms: 120_000,
            duration_ms: 10_380_000,
            intro_skip_ms: 90_000,
            outro_skip_ms: 180_000,
            updated_at: 1_000,
        })
        .await
        .unwrap();

        db.upsert_history(WatchHistory {
            id: media_record_id("cms_hd", "1002"),
            site_key: "cms_hd".into(),
            vod_id: "1002".into(),
            title: "三体".into(),
            poster: None,
            play_flag: "极速M3U8".into(),
            episode_index: 2,
            episode_name: "第03集".into(),
            position_ms: 450_000,
            duration_ms: 2_700_000,
            intro_skip_ms: 0,
            outro_skip_ms: 0,
            updated_at: 2_000,
        })
        .await
        .unwrap();

        // Ordered by updated_at DESC
        let list = db.list_history(10, 0).await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].vod_id, "1002");
        assert_eq!(list[1].id, "cms_hd::1001");

        // Update progress for 1001 and verify it moves to top
        db.upsert_history(WatchHistory {
            id: media_record_id("cms_hd", "1001"),
            site_key: "cms_hd".into(),
            vod_id: "1001".into(),
            title: "流浪地球2".into(),
            poster: Some("https://img.example.com/1001.jpg".into()),
            play_flag: "极速M3U8".into(),
            episode_index: 0,
            episode_name: "正片".into(),
            position_ms: 980_000,
            duration_ms: 10_380_000,
            intro_skip_ms: 90_000,
            outro_skip_ms: 180_000,
            updated_at: 3_000,
        })
        .await
        .unwrap();

        let resumed = db.get_history("cms_hd", "1001").await.unwrap().unwrap();
        assert_eq!(resumed.play_flag, "极速M3U8");
        assert_eq!(resumed.position_ms, 980_000);

        let list = db.list_history(10, 0).await.unwrap();
        assert_eq!(list[0].vod_id, "1001");

        assert!(db.delete_history("cms_hd", "1002").await.unwrap());
        assert_eq!(db.clear_history().await.unwrap(), 1);
        assert!(db.list_history(10, 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn favorites_and_site_rules_crud() {
        let db = Storage::open_in_memory().unwrap();

        assert!(!db.is_favorite("cms_hd", "1002").await.unwrap());
        db.add_favorite(FavoriteItem {
            id: String::new(),
            site_key: "cms_hd".into(),
            vod_id: "1002".into(),
            title: "三体".into(),
            poster: Some("https://img.example.com/1002.jpg".into()),
            remarks: Some("全30集".into()),
            created_at: 1_500,
        })
        .await
        .unwrap();

        assert!(db.is_favorite("cms_hd", "1002").await.unwrap());
        let favs = db.list_favorites(20, 0).await.unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].id, "cms_hd::1002");

        assert!(db.remove_favorite("cms_hd", "1002").await.unwrap());
        assert!(!db.is_favorite("cms_hd", "1002").await.unwrap());

        // Site rules
        db.upsert_site_rule(SiteRule {
            site_key: "cms_hd".into(),
            is_hidden: false,
            custom_weight: 50,
        })
        .await
        .unwrap();
        db.upsert_site_rule(SiteRule {
            site_key: "spam_site".into(),
            is_hidden: true,
            custom_weight: -10,
        })
        .await
        .unwrap();

        let rules = db.list_site_rules().await.unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].site_key, "cms_hd");
        assert_eq!(rules[0].custom_weight, 50);
        assert!(
            db.get_site_rule("spam_site")
                .await
                .unwrap()
                .unwrap()
                .is_hidden
        );
        assert!(db.delete_site_rule("spam_site").await.unwrap());
        assert!(!db.delete_site_rule("spam_site").await.unwrap());
        assert!(!db.delete_repo("non_existent_repo").await.unwrap());
        assert!(!db.delete_kv("non_existent_key").await.unwrap());
    }

    #[test]
    fn rolling_log_store_rotates_redacts_and_exports() {
        let temp = TempDbPath::new("logs");
        let log_path = temp.0.parent().unwrap().join("logs/omnibox.log");
        let store = RollingLogStore::open_with_limits(&log_path, 1024, 2).unwrap();

        for idx in 0..30 {
            store
                .record(
                    "ERROR",
                    "network",
                    &format!("req #{idx} failed password=mysecretpass&ok=1"),
                )
                .unwrap();
        }

        let recent = store.read_recent(10).unwrap();
        assert!(!recent.is_empty());
        assert!(recent.iter().all(|l| !l.contains("mysecretpass")));
        assert!(recent.iter().any(|l| l.contains("password=***")));

        let export_path = temp.0.parent().unwrap().join("exported.log");
        let exported_lines = store.export_to(&export_path).unwrap();
        assert!(exported_lines >= 15);
        assert!(export_path.exists());
    }

    #[test]
    fn webdav_lww_merge_resolves_conflicts_by_updated_at_and_keeps_single_active_repo() {
        let local = SyncSnapshot {
            schema_version: SYNC_SCHEMA_VERSION,
            exported_at: 1000,
            device_id: "mac".into(),
            repos: vec![SyncRepoMeta {
                id: "repo_1".into(),
                name: "Old Local Name".into(),
                url: "https://r1.test/cfg.json".into(),
                is_active: true,
                updated_at: 100,
            }],
            watch_history: vec![
                WatchHistory {
                    id: "s::1".into(),
                    site_key: "s".into(),
                    vod_id: "1".into(),
                    title: "三体".into(),
                    poster: None,
                    play_flag: "蓝光".into(),
                    episode_index: 1,
                    episode_name: "第02集".into(),
                    position_ms: 120_000,
                    duration_ms: 2_700_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: 500, // older than remote
                },
                WatchHistory {
                    id: "s::2".into(),
                    site_key: "s".into(),
                    vod_id: "2".into(),
                    title: "流浪地球2".into(),
                    poster: None,
                    play_flag: "4K".into(),
                    episode_index: 0,
                    episode_name: "正片".into(),
                    position_ms: 900_000,
                    duration_ms: 10_000_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: 900, // newer than remote
                },
            ],
            favorites: vec![FavoriteItem {
                id: "s::1".into(),
                site_key: "s".into(),
                vod_id: "1".into(),
                title: "三体".into(),
                poster: None,
                remarks: Some("更新中".into()),
                created_at: 300,
            }],
            site_rules: vec![SyncSiteRule {
                site_key: "spam".into(),
                is_hidden: true,
                custom_weight: -10,
                updated_at: 400,
            }],
            tombstones: Vec::new(),
        };

        let remote = SyncSnapshot {
            schema_version: SYNC_SCHEMA_VERSION,
            exported_at: 1100,
            device_id: "tv".into(),
            repos: vec![
                SyncRepoMeta {
                    id: "repo_1".into(),
                    name: "New Remote Name".into(),
                    url: "https://r1.test/cfg.json".into(),
                    is_active: false,
                    updated_at: 200, // newer
                },
                SyncRepoMeta {
                    id: "repo_2".into(),
                    name: "TV Repo".into(),
                    url: "https://r2.test/cfg.json".into(),
                    is_active: true,
                    updated_at: 300, // active & newest
                },
            ],
            watch_history: vec![
                WatchHistory {
                    id: "s::1".into(),
                    site_key: "s".into(),
                    vod_id: "1".into(),
                    title: "三体".into(),
                    poster: None,
                    play_flag: "极速".into(),
                    episode_index: 2,
                    episode_name: "第03集".into(),
                    position_ms: 600_000,
                    duration_ms: 2_700_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: 800, // newer -> wins!
                },
                WatchHistory {
                    id: "s::2".into(),
                    site_key: "s".into(),
                    vod_id: "2".into(),
                    title: "流浪地球2".into(),
                    poster: None,
                    play_flag: "HD".into(),
                    episode_index: 0,
                    episode_name: "正片".into(),
                    position_ms: 100_000,
                    duration_ms: 10_000_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: 200, // older -> local wins!
                },
            ],
            favorites: vec![FavoriteItem {
                id: "s::3".into(),
                site_key: "s".into(),
                vod_id: "3".into(),
                title: "星际穿越".into(),
                poster: None,
                remarks: Some("IMAX".into()),
                created_at: 700,
            }],
            site_rules: vec![SyncSiteRule {
                site_key: "spam".into(),
                is_hidden: false,
                custom_weight: 5,
                updated_at: 950, // newer -> wins!
            }],
            tombstones: Vec::new(),
        };

        let merged = merge_snapshots(&local, &remote, "mac");
        assert_eq!(merged.repos.len(), 2);
        assert_eq!(merged.repos.iter().filter(|r| r.is_active).count(), 1);
        assert!(
            merged
                .repos
                .iter()
                .find(|r| r.id == "repo_2")
                .unwrap()
                .is_active
        );
        assert_eq!(
            merged.repos.iter().find(|r| r.id == "repo_1").unwrap().name,
            "New Remote Name"
        );

        let h1 = merged
            .watch_history
            .iter()
            .find(|h| h.id == "s::1")
            .unwrap();
        assert_eq!(h1.episode_index, 2);
        assert_eq!(h1.position_ms, 600_000);
        let h2 = merged
            .watch_history
            .iter()
            .find(|h| h.id == "s::2")
            .unwrap();
        assert_eq!(h2.position_ms, 900_000);

        assert_eq!(merged.favorites.len(), 2);
        assert!(!merged.site_rules[0].is_hidden);
        assert_eq!(merged.site_rules[0].custom_weight, 5);
    }

    #[tokio::test]
    async fn webdav_sync_end_to_end_two_devices_converge_and_encrypt_credentials() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // Shared in-memory mock WebDAV file store
        let remote_store: Arc<Mutex<HashMap<String, Vec<u8>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let store_ref = Arc::clone(&remote_store);
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let store_ref = Arc::clone(&store_ref);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end;
                    loop {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }

                    let header_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    assert!(
                        header_str
                            .to_ascii_lowercase()
                            .contains("authorization: basic "),
                        "WebDAV must include Basic Auth"
                    );
                    let content_len: usize = header_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);

                    while buf.len() < header_end + content_len {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = buf[header_end..header_end + content_len].to_vec();

                    let mut first = header_str.lines().next().unwrap_or("").split_whitespace();
                    let method = first.next().unwrap_or("GET");
                    let path = first.next().unwrap_or("/").to_string();

                    match method {
                        "MKCOL" => {
                            let _ = stream
                                .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                        "PUT" => {
                            store_ref.lock().unwrap().insert(path, body);
                            let _ = stream
                                .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                        "GET" => {
                            let found = store_ref.lock().unwrap().get(&path).cloned();
                            match found {
                                Some(data) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        data.len()
                                    );
                                    let _ = stream.write_all(hdr.as_bytes()).await;
                                    let _ = stream.write_all(&data).await;
                                }
                                None => {
                                    let _ = stream
                                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                        .await;
                                }
                            }
                        }
                        _ => {
                            let _ = stream
                                .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let cfg = WebDavSyncConfig {
            endpoint_url: format!("http://{addr}/dav"),
            username: "omnibox".into(),
            password: "ultra-secret-webdav-pw".into(),
            remote_path: "omnibox/sync.json".into(),
        };
        // Redline #3: Debug output must never leak plaintext password
        assert!(!format!("{cfg:?}").contains("ultra-secret-webdav-pw"));

        let dev_a = Storage::open_in_memory().unwrap();
        let dev_b = Storage::open_in_memory().unwrap();

        // Save encrypted credentials on Device A and verify roundtrip
        save_webdav_config(&dev_a, &cfg).await.unwrap();
        let raw_pw = dev_a.get_kv("webdav.password").await.unwrap().unwrap();
        assert!(!raw_pw.contains("ultra-secret-webdav-pw"));
        assert_eq!(load_webdav_config(&dev_a).await.unwrap(), Some(cfg.clone()));

        // Device A watches ep 1 to 120s (updated_at = 1000) and adds a favorite
        dev_a
            .upsert_history(WatchHistory {
                id: media_record_id("cms", "1002"),
                site_key: "cms".into(),
                vod_id: "1002".into(),
                title: "三体".into(),
                poster: None,
                play_flag: "蓝光".into(),
                episode_index: 0,
                episode_name: "第01集".into(),
                position_ms: 120_000,
                duration_ms: 2_700_000,
                intro_skip_ms: 0,
                outro_skip_ms: 0,
                updated_at: 1_000,
            })
            .await
            .unwrap();
        dev_a
            .add_favorite(FavoriteItem {
                id: media_record_id("cms", "1002"),
                site_key: "cms".into(),
                vod_id: "1002".into(),
                title: "三体".into(),
                poster: None,
                remarks: Some("全30集".into()),
                created_at: 1_000,
            })
            .await
            .unwrap();

        let client = WebDavSyncClient::default();
        // Sync #1 (Device A -> empty remote -> upload)
        let r1 = client
            .sync_bidirectional(&dev_a, &cfg, "macbook")
            .await
            .unwrap();
        assert!(!r1.remote_found);
        assert!(r1.uploaded);
        assert_eq!(r1.merged_history, 1);

        // Device B watches ep 2 to 650s (newer updated_at = 2000)
        dev_b
            .upsert_history(WatchHistory {
                id: media_record_id("cms", "1002"),
                site_key: "cms".into(),
                vod_id: "1002".into(),
                title: "三体".into(),
                poster: None,
                play_flag: "极速".into(),
                episode_index: 1,
                episode_name: "第02集".into(),
                position_ms: 650_000,
                duration_ms: 2_700_000,
                intro_skip_ms: 0,
                outro_skip_ms: 0,
                updated_at: 2_000,
            })
            .await
            .unwrap();

        // Sync #2 (Device B pulls A's favorite, keeps B's newer history, uploads merged)
        let r2 = client
            .sync_bidirectional(&dev_b, &cfg, "apple-tv")
            .await
            .unwrap();
        assert!(r2.remote_found);
        assert_eq!(r2.merged_favorites, 1);
        assert!(dev_b.is_favorite("cms", "1002").await.unwrap());
        assert_eq!(
            dev_b
                .get_history("cms", "1002")
                .await
                .unwrap()
                .unwrap()
                .position_ms,
            650_000
        );

        // Sync #3 (Device A pulls B's newer history -> converges to 650_000ms on ep 2!)
        let _r3 = client
            .sync_bidirectional(&dev_a, &cfg, "macbook")
            .await
            .unwrap();
        let h_a = dev_a.get_history("cms", "1002").await.unwrap().unwrap();
        assert_eq!(h_a.episode_index, 1);
        assert_eq!(h_a.play_flag, "极速");
        assert_eq!(h_a.position_ms, 650_000);

        server.abort();
    }

    #[tokio::test]
    async fn phase_b6_webdav_tombstones_etag_retry_and_recursive_mkcol() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let remote_store: Arc<Mutex<HashMap<String, Vec<u8>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let mkcol_paths: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let inject_412_once = Arc::new(AtomicBool::new(false));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let store_ref = Arc::clone(&remote_store);
        let mkcol_ref = Arc::clone(&mkcol_paths);
        let conflict_ref = Arc::clone(&inject_412_once);
        let server = tokio::spawn(async move {
            let mut version = 1u64;
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let store_ref = Arc::clone(&store_ref);
                let mkcol_ref = Arc::clone(&mkcol_ref);
                let conflict_ref = Arc::clone(&conflict_ref);
                version += 1;
                let etag_val = format!("\"v{version}\"");
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end;
                    loop {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }
                    let header_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let content_len: usize = header_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_len {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = buf[header_end..header_end + content_len].to_vec();
                    let mut first = header_str.lines().next().unwrap_or("").split_whitespace();
                    let method = first.next().unwrap_or("GET");
                    let path = first.next().unwrap_or("/").to_string();

                    match method {
                        "MKCOL" => {
                            mkcol_ref.lock().unwrap().push(path);
                            let _ = stream
                                .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                        "PUT" => {
                            if conflict_ref.swap(false, Ordering::SeqCst) {
                                let _ = stream
                                    .write_all(b"HTTP/1.1 412 Precondition Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                    .await;
                                return;
                            }
                            store_ref.lock().unwrap().insert(path, body);
                            let resp = format!(
                                "HTTP/1.1 201 Created\r\nETag: {etag_val}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                        }
                        "GET" => {
                            let found = store_ref.lock().unwrap().get(&path).cloned();
                            match found {
                                Some(data) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: {etag_val}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        data.len()
                                    );
                                    let _ = stream.write_all(hdr.as_bytes()).await;
                                    let _ = stream.write_all(&data).await;
                                }
                                None => {
                                    let _ = stream
                                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                        .await;
                                }
                            }
                        }
                        _ => {}
                    }
                });
            }
        });

        let cfg = WebDavSyncConfig {
            endpoint_url: format!("http://{addr}/dav"),
            username: "u".into(),
            password: "p".into(),
            remote_path: "nested/dragonfly/sync.json".into(),
        };

        let dev_a = Storage::open_in_memory().unwrap();
        let dev_b = Storage::open_in_memory().unwrap();
        let client = WebDavSyncClient::default();

        // Both devices start with favorite "cms::42" (created_at = 1000)
        dev_a
            .add_favorite(FavoriteItem {
                id: media_record_id("cms", "42"),
                site_key: "cms".into(),
                vod_id: "42".into(),
                title: "沙丘2".into(),
                poster: None,
                remarks: None,
                created_at: 1_000,
            })
            .await
            .unwrap();
        client
            .sync_bidirectional(&dev_a, &cfg, "mac")
            .await
            .unwrap();
        client
            .sync_bidirectional(&dev_b, &cfg, "ios")
            .await
            .unwrap();
        assert!(dev_b.is_favorite("cms", "42").await.unwrap());

        // Verify recursive MKCOL created both intermediate directories
        let dirs = mkcol_paths.lock().unwrap().clone();
        assert!(dirs.iter().any(|p| p == "/dav/nested/"));
        assert!(dirs.iter().any(|p| p == "/dav/nested/dragonfly/"));

        // Device A deletes favorite "cms::42" -> tombstone recorded with current timestamp (> 1000)
        assert!(dev_a.remove_favorite("cms", "42").await.unwrap());
        // Inject a 412 Precondition Failed conflict on first PUT to verify ETag retry works!
        inject_412_once.store(true, Ordering::SeqCst);
        let r_del = client
            .sync_bidirectional(&dev_a, &cfg, "mac")
            .await
            .unwrap();
        assert_eq!(r_del.merged_favorites, 0);

        // Device B syncs -> favorite is deleted on Device B (never resurrected!)
        let r_b = client
            .sync_bidirectional(&dev_b, &cfg, "ios")
            .await
            .unwrap();
        assert_eq!(r_b.merged_favorites, 0);
        assert!(!dev_b.is_favorite("cms", "42").await.unwrap());

        server.abort();
    }

    #[tokio::test]
    async fn set_secret_kv_batch_commits_atomically() {
        let storage = Storage::open_in_memory().unwrap();
        storage
            .set_secret_kv_batch(&[
                ("cloud_ali_token", "rt_new_123"),
                ("cloud_ali_open_token", ""),
            ])
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_secret_kv("cloud_ali_token")
                .await
                .unwrap()
                .as_deref(),
            Some("rt_new_123")
        );
        assert_eq!(
            storage
                .get_secret_kv("cloud_ali_open_token")
                .await
                .unwrap()
                .as_deref(),
            Some("")
        );

        // Guard returning false must leave SQLite untouched
        let lock = Arc::new(std::sync::Mutex::new(()));
        let committed = storage
            .set_secret_kv_batch_locked(&[("cloud_ali_token", "stale_overwrite")], lock, || false)
            .await
            .unwrap();
        assert!(!committed);
        assert_eq!(
            storage
                .get_secret_kv("cloud_ali_token")
                .await
                .unwrap()
                .as_deref(),
            Some("rt_new_123")
        );
    }

    #[tokio::test]
    async fn apply_kv_batch_and_delete_kv_batch_are_atomic() {
        let storage = Storage::open_in_memory().unwrap();
        // Atomic save of URL + encrypted PIN
        storage
            .apply_kv_batch(&[
                KvBatchOp::SetPlain(
                    "remote_jar_bridge_url".to_string(),
                    "http://192.168.1.99:9978".to_string(),
                ),
                KvBatchOp::SetSecret("remote_jar_bridge_pin".to_string(), "654321".to_string()),
            ])
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_kv("remote_jar_bridge_url")
                .await
                .unwrap()
                .as_deref(),
            Some("http://192.168.1.99:9978")
        );
        assert_eq!(
            storage
                .get_secret_kv("remote_jar_bridge_pin")
                .await
                .unwrap()
                .as_deref(),
            Some("654321")
        );
        // Atomic URL update preserving existing PIN
        storage
            .apply_kv_batch(&[KvBatchOp::SetPlain(
                "remote_jar_bridge_url".to_string(),
                "http://192.168.1.100:9978".to_string(),
            )])
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_secret_kv("remote_jar_bridge_pin")
                .await
                .unwrap()
                .as_deref(),
            Some("654321")
        );
        // Atomic multi-key deletion removes both keys together
        storage
            .delete_kv_batch(&["remote_jar_bridge_url", "remote_jar_bridge_pin"])
            .await
            .unwrap();
        assert_eq!(storage.get_kv("remote_jar_bridge_url").await.unwrap(), None);
        assert_eq!(
            storage.get_kv("remote_jar_bridge_pin").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn r5_hig_02_strict_secret_kv_errors_on_corrupted_ciphertext() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(
            storage.get_secret_kv_strict("remote_jar_bridge_pin").await.unwrap(),
            None
        );
        storage
            .set_kv("remote_jar_bridge_pin", "enc:v1:not_valid_ciphertext!!!")
            .await
            .unwrap();
        assert!(
            storage.get_secret_kv_strict("remote_jar_bridge_pin").await.is_err(),
            "R5-HIG-02: undecryptable secret MUST return Err instead of Ok(None)"
        );
    }
}
