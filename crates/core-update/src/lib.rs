//! Shared cross-platform in-app update engine for Dragonfly (`crates/core-update`).
//!
//! Supports 3 selectable download & update-check routes ("安装包下载线路"):
//! - `gh_proxy_com` (default): `gh-proxy.com` -> `ghproxy.net` -> `GitHub`
//! - `gh_proxy_net`: `ghproxy.net` -> `gh-proxy.com` -> `GitHub`
//! - `github_direct`: strict `GitHub` direct only (never contacts any third-party proxy)

pub mod checker;
pub mod downloader;
pub mod manager;
pub mod prefs;
pub mod routes;
pub mod version;

pub use checker::check_update;
pub use downloader::{download_asset_with_fallback, verify_downloaded_installer};
pub use manager::UpdateDownloadManager;
pub use prefs::{
    load_update_preferences, record_last_checked_at, save_update_preferences, KV_UPDATE_AUTO_CHECK,
    KV_UPDATE_DOWNLOAD_ROUTE, KV_UPDATE_LAST_CHECKED_AT, KV_UPDATE_SKIPPED_VERSION,
};
pub use routes::{
    extract_tag_from_redirect_location, match_platform_asset, normalize_sha256_hex,
    parse_sha256sums, validate_magic_bytes, validate_safe_asset_name, UpdateServiceConfig,
    DEFAULT_GH_PROXY_COM_BASE, DEFAULT_GH_PROXY_NET_BASE, DEFAULT_GITHUB_API_BASE,
    DEFAULT_GITHUB_WEB_BASE, DEFAULT_REPO_NAME, DEFAULT_REPO_OWNER,
};
pub use version::DragonflyVersion;
