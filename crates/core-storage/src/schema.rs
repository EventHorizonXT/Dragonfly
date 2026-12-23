//! SQLite schema initialization and PRAGMA configuration (Section 4 of SPEC).

use core_model::AppError;
use rusqlite::Connection;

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
    custom_weight INTEGER NOT NULL DEFAULT 0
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
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| AppError::Storage(format!("Failed to configure SQLite PRAGMAs: {e}")))?;

    conn.execute_batch(SCHEMA_SQL)
        .map_err(|e| AppError::Storage(format!("Failed to initialize SQLite schema: {e}")))?;

    // Forward-compatible migration: track updated_at on site_rules for WebDAV LWW merging.
    let has_site_rules_updated_at = conn
        .prepare("PRAGMA table_info(site_rules);")
        .and_then(|mut stmt| {
            let cols = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(cols.iter().any(|c| c == "updated_at"))
        })
        .map_err(|e| AppError::Storage(format!("Failed inspecting site_rules schema: {e}")))?;

    if !has_site_rules_updated_at {
        conn.execute(
            "ALTER TABLE site_rules ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;",
            [],
        )
        .map_err(|e| AppError::Storage(format!("Failed migrating site_rules.updated_at: {e}")))?;
    }

    Ok(())
}
