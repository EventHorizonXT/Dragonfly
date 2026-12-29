//! SQLite schema initialization and PRAGMA configuration (Section 4 of SPEC).

use core_model::AppError;
use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Version of the on-disk SQLite schema managed by this crate.
///
/// SQLite's `user_version` pragma is used as the durable marker so existing
/// databases can be upgraded in place without changing any public storage APIs.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Complete DDL matching Section 4 of `SPEC.md`.
pub const SCHEMA_SQL: &str = r#"
-- 1. 仓库配置表（支持多仓切换）
CREATE TABLE IF NOT EXISTS repos (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    raw_json TEXT,
    is_active INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

-- 2. 观看历史与续播进度表
CREATE TABLE IF NOT EXISTS watch_history (
    id TEXT PRIMARY KEY,
    site_key TEXT NOT NULL,
    vod_id TEXT NOT NULL,
    title TEXT NOT NULL,
    poster TEXT,
    play_flag TEXT NOT NULL,
    episode_index INTEGER NOT NULL,
    episode_name TEXT NOT NULL,
    position_ms INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    intro_skip_ms INTEGER NOT NULL DEFAULT 0,
    outro_skip_ms INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_history_updated ON watch_history(updated_at DESC);

-- 3. 收藏表
CREATE TABLE IF NOT EXISTS favorites (
    id TEXT PRIMARY KEY,
    site_key TEXT NOT NULL,
    vod_id TEXT NOT NULL,
    title TEXT NOT NULL,
    poster TEXT,
    remarks TEXT,
    created_at INTEGER NOT NULL
);

-- 4. 站点屏蔽/置顶规则表
CREATE TABLE IF NOT EXISTS site_rules (
    site_key TEXT PRIMARY KEY,
    is_hidden INTEGER NOT NULL DEFAULT 0,
    custom_weight INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0
);

-- 5. 全局键值对配置（WebDAV 凭证、UI 模式覆盖、播放器偏好等，敏感字段加密存储）
CREATE TABLE IF NOT EXISTS kv_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- 6. WebDAV 同步墓碑表（防止跨端删除后在下次同步时“复活”）
CREATE TABLE IF NOT EXISTS sync_tombstones (
    kind TEXT NOT NULL,
    record_id TEXT NOT NULL,
    deleted_at INTEGER NOT NULL,
    PRIMARY KEY (kind, record_id)
);
"#;

/// Applies WAL journal mode, foreign key enforcement, busy timeout, and creates tables.
pub fn initialize_connection(conn: &Connection) -> Result<(), AppError> {
    // PRAGMA journal_mode persists even if a subsequent migration fails.
    // An unsupported database must be left entirely untouched.
    supported_version(conn)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| AppError::Storage(format!("Failed to configure SQLite PRAGMAs: {e}")))?;

    migrate_schema(conn)
}

/// Returns the durable schema version stored by [`initialize_connection`].
pub fn schema_version(conn: &Connection) -> Result<u32, AppError> {
    let version: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .map_err(|e| AppError::Storage(format!("Failed reading SQLite schema version: {e}")))?;
    u32::try_from(version).map_err(|_| {
        AppError::Storage(format!(
            "SQLite schema version is outside the supported range: {version}"
        ))
    })
}

fn supported_version(conn: &Connection) -> Result<u32, AppError> {
    let version = schema_version(conn)?;
    if version > CURRENT_SCHEMA_VERSION {
        return Err(AppError::Storage(format!(
            "SQLite schema version {version} is newer than this application supports ({CURRENT_SCHEMA_VERSION})"
        )));
    }
    Ok(version)
}

fn migrate_schema(conn: &Connection) -> Result<(), AppError> {
    // Read again after obtaining the write lock in case another opener ran an
    // upgrade. DDL and user_version must commit or roll back together.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(|e| AppError::Storage(format!("Failed to begin SQLite schema migration: {e}")))?;
    let mut version = supported_version(&tx)?;
    tx.execute_batch(SCHEMA_SQL)
        .map_err(|e| AppError::Storage(format!("Failed to initialize SQLite schema: {e}")))?;
    while version < CURRENT_SCHEMA_VERSION {
        match version {
            0 => {
                // Unversioned installations may already have this column.
                let has_timestamp: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('site_rules')
                                   WHERE name = 'updated_at' COLLATE NOCASE)",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|e| {
                        AppError::Storage(format!(
                            "Failed inspecting legacy site_rules schema: {e}"
                        ))
                    })?;
                if !has_timestamp {
                    tx.execute(
                        "ALTER TABLE site_rules ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;",
                        [],
                    )
                    .map_err(|e| {
                        AppError::Storage(format!("Failed migrating site_rules.updated_at: {e}"))
                    })?;
                }
                version = 1;
            }
            unsupported => {
                return Err(AppError::Storage(format!(
                    "No migration is defined for SQLite schema version {unsupported}"
                )));
            }
        }
        tx.pragma_update(None, "user_version", version)
            .map_err(|e| {
                AppError::Storage(format!(
                    "Failed recording SQLite schema version {version}: {e}"
                ))
            })?;
    }
    tx.commit()
        .map_err(|e| AppError::Storage(format!("Failed to commit SQLite schema migration: {e}")))
}
