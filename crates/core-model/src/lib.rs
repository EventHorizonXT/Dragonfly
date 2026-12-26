//! Shared domain models, error definitions, and DTOs for OmniBox.
//!
//! This crate intentionally avoids heavy runtime dependencies so every core
//! crate, NSH UI layer, and HarmonyOS FFI bridge can depend on it cleanly.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Unified error model across all core crates (panics are forbidden in core).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum AppError {
    #[error("Network error: {0}")]
    Network(String),
    #[error("Config parse error: {0}")]
    ConfigParse(String),
    #[error("Spider execution error [{site_key}]: {message}")]
    Spider { site_key: String, message: String },
    #[error("Player error: {0}")]
    Player(String),
    #[error("Storage error: {0}")]
    Storage(String),
}

/// Subscription repository configuration parsed from a TVBox / CatVod source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    pub spider_jar: Option<String>,
    #[serde(default)]
    pub wallpaper: Option<String>,
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub rules: Vec<serde_json::Value>,
    #[serde(default)]
    pub ads: Vec<String>,
    pub sites: Vec<SiteConfig>,
    pub lives: Vec<LiveSourceConfig>,
    pub parses: Vec<ParseConfig>,
    pub updated_at: i64,
}

/// Entry inside a multi-repo subscription index (`urls` array).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoIndexEntry {
    pub name: String,
    pub url: String,
}

/// Supported VOD data source types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SiteType {
    /// CMS XML protocol (`type = 0`).
    Xml,
    /// CMS JSON protocol (`type = 1`).
    Json,
    /// CatVod / drpy QuickJS script (`type = 3`).
    Js,
    /// WebDAV media source (`type = 4`).
    WebDav,
    /// Cloud drive / NetDisk source (`type = 5`).
    NetDisk,
    /// Any other / legacy numeric type (e.g. Android DEX spider).
    Unknown(i32),
}

impl SiteType {
    /// Maps a TVBox / CatVod numeric `type` field into a strongly typed `SiteType`.
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Xml,
            1 => Self::Json,
            3 => Self::Js,
            4 => Self::WebDav,
            5 => Self::NetDisk,
            other => Self::Unknown(other),
        }
    }

    /// Returns the numeric code corresponding to this `SiteType`.
    pub fn as_code(self) -> i32 {
        match self {
            Self::Xml => 0,
            Self::Json => 1,
            Self::Js => 3,
            Self::WebDav => 4,
            Self::NetDisk => 5,
            Self::Unknown(code) => code,
        }
    }
}

fn default_site_changeable() -> bool {
    true
}

/// Single VOD site configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteConfig {
    pub key: String,
    pub name: String,
    pub site_type: SiteType,
    pub api: String,
    pub ext: Option<serde_json::Value>,
    #[serde(default)]
    pub jar: Option<String>,
    #[serde(default)]
    pub play_url: Option<String>,
    #[serde(default = "default_site_changeable")]
    pub changeable: bool,
    #[serde(default)]
    pub player_type: Option<i32>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub hide: bool,
    #[serde(default)]
    pub timeout_secs: Option<u32>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub searchable: bool,
    pub quick_search: bool,
    pub filterable: bool,
    pub weight: i32,
}

/// IPTV live playlist source configured inside a repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveSourceConfig {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub live_type: i32,
    #[serde(default)]
    pub epg: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub ua: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub player_type: Option<i32>,
    #[serde(default)]
    pub boot: bool,
}

/// Video URL parser configuration (`parses` section in TVBox configs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParseConfig {
    pub name: String,
    #[serde(default)]
    pub parse_type: i32,
    pub url: String,
    #[serde(default)]
    pub ext: Option<serde_json::Value>,
}

/// Category tab returned by a site's home endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub type_id: String,
    pub type_name: String,
    #[serde(default)]
    pub filters: Vec<FilterGroup>,
}

/// Filter group for category browsing (e.g., Year, Area, Genre).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterGroup {
    pub key: String,
    pub name: String,
    pub values: Vec<FilterOption>,
}

/// Single selectable option inside a `FilterGroup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterOption {
    pub name: String,
    pub value: String,
}

/// Compact VOD metadata used on poster grids and search results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VodSummary {
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: String,
    pub remarks: String,
    pub year: Option<String>,
}

/// Full VOD detail including multi-line play sources and episode lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VodDetail {
    pub summary: VodSummary,
    pub director: Option<String>,
    pub actors: Option<String>,
    pub area: Option<String>,
    pub content: Option<String>,
    pub play_sources: Vec<PlaySource>,
}

/// Single playback line/route (e.g. "蓝光直连", "夸克4K").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySource {
    pub flag: String,
    pub episodes: Vec<Episode>,
}

/// Single episode entry within a `PlaySource`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    pub name: String,
    pub url: String,
}

/// External subtitle track attached to a `PlayableStream`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub url: String,
    pub name: String,
    pub lang: Option<String>,
    pub format: Option<String>,
}

/// Danmaku (bullet-comment) source attached to a `PlayableStream`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanmakuSource {
    pub name: String,
    pub url: String,
}

/// Search hit returned by the in-app online subtitle searcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlineSubtitleResult {
    pub id: String,
    pub title: String,
    pub language: String,
    pub format: String,
    pub download_url: String,
    pub source: String,
    pub downloads: u64,
    #[serde(default)]
    pub needs_detail_resolve: bool,
}

/// Persistent subtitle visual styling & timing offset shared across platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleStyleConfig {
    /// 0=Small, 1=Normal, 2=Large, 3=XL
    #[serde(default = "default_sub_size")]
    pub size_preset: u8,
    /// 0=Sans-Serif, 1=Serif, 2=Monospace
    #[serde(default)]
    pub font_family: u8,
    #[serde(default = "default_true")]
    pub bold: bool,
    /// RGB hex (e.g. `0xF8FAFC`, `0xFFE066`, `0x7DD3FC`, `0x86EFAC`, `0xFBCFE8`)
    #[serde(default = "default_sub_color")]
    pub text_color_rgb: u32,
    /// 0=DropShadow, 1=Outline, 2=None
    #[serde(default)]
    pub edge_style: u8,
    /// 0=Transparent, 1=Translucent (default), 2=Dark
    #[serde(default = "default_sub_bg")]
    pub bg_opacity: u8,
    /// 0=Low, 1=Standard, 2=High
    #[serde(default = "default_sub_pos")]
    pub bottom_position: u8,
    /// Timing shift in milliseconds (positive = show later, negative = show earlier)
    #[serde(default)]
    pub offset_ms: i64,
}

fn default_sub_size() -> u8 {
    1
}
fn default_true() -> bool {
    true
}
fn default_sub_color() -> u32 {
    0xF8FAFC
}
fn default_sub_bg() -> u8 {
    1
}
fn default_sub_pos() -> u8 {
    1
}

impl Default for SubtitleStyleConfig {
    fn default() -> Self {
        Self {
            size_preset: 1,
            font_family: 0,
            bold: true,
            text_color_rgb: 0xF8FAFC,
            edge_style: 0,
            bg_opacity: 1,
            bottom_position: 1,
            offset_ms: 0,
        }
    }
}

/// Persistent danmaku playback settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DanmakuSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Opacity in `[0.25, 1.0]`
    #[serde(default = "default_dm_opacity")]
    pub opacity: f32,
    /// Font scale in `[0.75, 1.5]`
    #[serde(default = "default_dm_scale")]
    pub font_scale: f32,
    /// Top display region fraction: 0.25, 0.50, or 0.75
    #[serde(default = "default_dm_area")]
    pub area_fraction: f32,
    /// Scroll speed multiplier in `[0.7, 1.5]`
    #[serde(default = "default_dm_scale")]
    pub speed_scale: f32,
}

fn default_dm_opacity() -> f32 {
    0.85
}
fn default_dm_scale() -> f32 {
    1.0
}
fn default_dm_area() -> f32 {
    0.5
}

impl Default for DanmakuSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.85,
            font_scale: 1.0,
            area_fraction: 0.5,
            speed_scale: 1.0,
        }
    }
}

/// Final resolved media stream ready for the player backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayableStream {
    pub url: String,
    #[serde(default, alias = "header")]
    pub headers: HashMap<String, String>,
    #[serde(default, alias = "subs")]
    pub subtitles: Vec<SubtitleTrack>,
    #[serde(default)]
    pub danmaku: Vec<DanmakuSource>,
    #[serde(default)]
    pub is_live: bool,
}

/// Streaming event emitted by the aggregate search scheduler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchEvent {
    SiteResults {
        site_key: String,
        site_name: String,
        items: Vec<VodSummary>,
        elapsed_ms: u64,
    },
    SiteTimeout {
        site_key: String,
        site_name: String,
        timeout_ms: u64,
    },
    SiteError {
        site_key: String,
        site_name: String,
        error: String,
    },
    Completed {
        total_sites: usize,
        succeeded_sites: usize,
        timed_out_sites: usize,
        failed_sites: usize,
    },
}

/// Parsed IPTV live channel (may hold multiple backup stream URLs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveChannel {
    pub name: String,
    pub group: String,
    pub urls: Vec<String>,
    pub tvg_id: Option<String>,
    pub tvg_name: Option<String>,
    #[serde(default, alias = "logo")]
    pub tvg_logo: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

/// Group of IPTV live channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGroup {
    pub name: String,
    pub channels: Vec<LiveChannel>,
}

/// Single EPG programme slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpgProgram {
    pub channel: String,
    pub title: String,
    pub start_ts: i64,
    pub end_ts: i64,
    pub description: Option<String>,
}

/// Latency and reachability probe result for a live stream URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub url: String,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// Persisted repository row in SQLite (`repos` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRecord {
    pub id: String,
    pub name: String,
    pub url: String,
    pub raw_json: Option<String>,
    pub is_active: bool,
    pub updated_at: i64,
}

/// Persisted watch history & resume progress row (`watch_history` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchHistory {
    pub id: String,
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: Option<String>,
    pub play_flag: String,
    pub episode_index: i32,
    pub episode_name: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub intro_skip_ms: i64,
    pub outro_skip_ms: i64,
    pub updated_at: i64,
}

/// Persisted user favorite row (`favorites` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteItem {
    pub id: String,
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: Option<String>,
    pub remarks: Option<String>,
    pub created_at: i64,
}

/// Per-site visibility and custom weight override (`site_rules` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRule {
    pub site_key: String,
    pub is_hidden: bool,
    pub custom_weight: i32,
}

/// Builds the canonical composite key `"{site_key}::{vod_id}"` used by
/// `watch_history` and `favorites`.
pub fn media_record_id(site_key: &str, vod_id: &str) -> String {
    format!("{site_key}::{vod_id}")
}

// =============================================================================
// In-App Update Engine DTOs (`crates/core-update` & `crates/core-ffi`)
// =============================================================================

/// Selectable installer download & update check route ("安装包下载线路").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateDownloadRoute {
    /// Default accelerated mirror: `gh-proxy.com` -> `ghproxy.net` -> `GitHub`.
    #[default]
    GhProxyCom,
    /// Alternate accelerated mirror: `ghproxy.net` -> `gh-proxy.com` -> `GitHub`.
    GhProxyNet,
    /// Strict official GitHub direct connection (never contacts any third-party mirror).
    GithubDirect,
}

impl UpdateDownloadRoute {
    /// All selectable routes in UI presentation order.
    pub const ALL: [Self; 3] = [Self::GhProxyCom, Self::GhProxyNet, Self::GithubDirect];

    /// Canonical `snake_case` identifier persisted in KV storage and FFI payloads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GhProxyCom => "gh_proxy_com",
            Self::GhProxyNet => "gh_proxy_net",
            Self::GithubDirect => "github_direct",
        }
    }

    /// User-facing Chinese label for the settings selector.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::GhProxyCom => "gh-proxy.com 加速（默认）",
            Self::GhProxyNet => "ghproxy.net 加速",
            Self::GithubDirect => "GitHub 官方直连",
        }
    }

    /// Short route name used in progress and fallback status messages.
    pub fn short_name(self) -> &'static str {
        match self {
            Self::GhProxyCom => "gh-proxy.com",
            Self::GhProxyNet => "ghproxy.net",
            Self::GithubDirect => "GitHub",
        }
    }

    /// Ordered route fallback sequence on failure / timeout / stall / verification error.
    pub fn fallback_chain(self) -> &'static [Self] {
        match self {
            Self::GhProxyCom => &[Self::GhProxyCom, Self::GhProxyNet, Self::GithubDirect],
            Self::GhProxyNet => &[Self::GhProxyNet, Self::GhProxyCom, Self::GithubDirect],
            Self::GithubDirect => &[Self::GithubDirect],
        }
    }

    /// Returns `true` when this route proxies traffic through a third-party mirror.
    pub fn is_third_party_mirror(self) -> bool {
        matches!(self, Self::GhProxyCom | Self::GhProxyNet)
    }

    /// Rewrites an official canonical GitHub URL (`https://github.com/...` or
    /// `https://api.github.com/...`) according to this route.
    pub fn rewrite_github_url(self, github_url: &str) -> String {
        let trimmed = github_url.trim();
        match self {
            Self::GhProxyCom => {
                if trimmed.starts_with("https://gh-proxy.com/") {
                    trimmed.to_string()
                } else {
                    format!("https://gh-proxy.com/{trimmed}")
                }
            }
            Self::GhProxyNet => {
                if trimmed.starts_with("https://ghproxy.net/") {
                    trimmed.to_string()
                } else {
                    format!("https://ghproxy.net/{trimmed}")
                }
            }
            Self::GithubDirect => trimmed.to_string(),
        }
    }
}

impl std::fmt::Display for UpdateDownloadRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for UpdateDownloadRoute {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gh_proxy_com" | "gh-proxy.com" | "ghproxy_com" => Ok(Self::GhProxyCom),
            "gh_proxy_net" | "ghproxy.net" | "gh-proxy.net" => Ok(Self::GhProxyNet),
            "github_direct" | "github" | "direct" => Ok(Self::GithubDirect),
            other => Err(AppError::ConfigParse(format!(
                "Unknown update download route '{other}'"
            ))),
        }
    }
}

/// Target platform / distribution artifact for Dragonfly in-app updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePlatform {
    MacosArm64,
    WindowsX64Setup,
    WindowsX64Portable,
    IosUniversal,
    AndroidMobile,
    AndroidTvUniversal,
    HarmonyOs,
    LinuxX64,
}

impl UpdatePlatform {
    /// Canonical `snake_case` identifier used across FFI boundaries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacosArm64 => "macos_arm64",
            Self::WindowsX64Setup => "windows_x64_setup",
            Self::WindowsX64Portable => "windows_x64_portable",
            Self::IosUniversal => "ios_universal",
            Self::AndroidMobile => "android_mobile",
            Self::AndroidTvUniversal => "android_tv_universal",
            Self::HarmonyOs => "harmony_os",
            Self::LinuxX64 => "linux_x64",
        }
    }

    /// Returns whether this platform supports direct in-app installer download & local handoff
    /// when a matching release asset is present.
    pub fn allows_direct_download(self) -> bool {
        !matches!(self, Self::IosUniversal | Self::HarmonyOs)
    }
}

impl std::fmt::Display for UpdatePlatform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for UpdatePlatform {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "macos_arm64" | "macos-arm64" => Ok(Self::MacosArm64),
            "windows_x64_setup" | "windows-x64-setup" => Ok(Self::WindowsX64Setup),
            "windows_x64_portable" | "windows-x64-portable" => Ok(Self::WindowsX64Portable),
            "ios_universal" | "ios-universal" => Ok(Self::IosUniversal),
            "android_mobile" | "android-mobile" => Ok(Self::AndroidMobile),
            "android_tv_universal" | "android-tv-universal" => Ok(Self::AndroidTvUniversal),
            "harmony_os" | "harmonyos" | "harmony-os" => Ok(Self::HarmonyOs),
            "linux_x64" | "linux-x64" => Ok(Self::LinuxX64),
            other => Err(AppError::ConfigParse(format!(
                "Unknown update platform '{other}'"
            ))),
        }
    }
}

fn default_update_auto_check() -> bool {
    true
}

/// Persisted user preferences for in-app update checking and installer downloading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePreferences {
    pub download_route: UpdateDownloadRoute,
    #[serde(default = "default_update_auto_check")]
    pub auto_check: bool,
    pub skipped_version: Option<String>,
    pub last_checked_at: Option<i64>,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            download_route: UpdateDownloadRoute::GhProxyCom,
            auto_check: true,
            skipped_version: None,
            last_checked_at: None,
        }
    }
}

/// Single downloadable release installer artifact.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateAsset {
    pub name: String,
    /// Always the canonical official GitHub release asset URL (`https://github.com/...`).
    pub download_url: String,
    /// Expected byte length from release metadata (0 if unknown before HTTP response).
    pub size: u64,
    /// Lowercase 64-char hex SHA-256 checksum parsed from `SHA256SUMS.txt`, if available.
    pub sha256: Option<String>,
}

/// Result of checking GitHub Releases for a newer Dragonfly version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub latest_tag: String,
    pub has_update: bool,
    pub is_skipped: bool,
    pub release_notes: String,
    pub published_at: Option<String>,
    /// Official GitHub Release HTML page (`https://github.com/EventHorizonXT/Dragonfly/releases/tag/<tag>`).
    pub html_url: String,
    /// Matched release asset for the requested platform, if published.
    pub asset: Option<UpdateAsset>,
    /// Convenience download URL rewritten for `selected_route` (useful for iOS/browser handoff).
    pub routed_download_url: Option<String>,
    /// Whether the app can download & hand off installation locally.
    pub can_direct_download: bool,
    /// The route requested by user preference or override.
    pub selected_route: UpdateDownloadRoute,
    /// The actual route that succeeded in fetching release metadata.
    pub resolved_route: UpdateDownloadRoute,
    /// Unix epoch seconds when this check completed.
    pub checked_at: i64,
}

/// Categorized failure reason for a single route attempt during update check or download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFailureKind {
    /// Network / DNS / TLS / non-2xx HTTP status / HTML error page instead of binary.
    HttpError,
    /// Connect timeout or response header (TTFB) timeout.
    Timeout,
    /// Per-chunk idle stall, mid-stream read error, or premature EOF truncation.
    Stalled,
    /// Magic bytes mismatch, SHA-256 mismatch, or unverified third-party mirror.
    VerificationFailed,
    /// Download cancelled by the user.
    Cancelled,
    /// Local filesystem I/O or invalid path error.
    IoError,
}

/// Diagnostic record of a single route attempt (for UI status messages & fallback audit).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteAttemptRecord {
    pub route: UpdateDownloadRoute,
    pub succeeded: bool,
    pub failure_kind: Option<UpdateFailureKind>,
    pub message: String,
    pub elapsed_ms: u64,
}

/// Lifecycle phase of an in-app update download task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateDownloadState {
    #[default]
    Queued,
    Downloading,
    Verifying,
    SwitchingRoute,
    Completed,
    Failed,
    Cancelled,
}

/// Live progress snapshot returned by `start_update_download` / `poll_update_download`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateDownloadProgress {
    pub task_id: u64,
    pub state: UpdateDownloadState,
    pub selected_route: UpdateDownloadRoute,
    pub active_route: UpdateDownloadRoute,
    pub asset_name: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub saved_path: Option<String>,
    /// SHA-256 hex computed locally over the downloaded file (present even if no expected manifest
    /// digest was available to compare against).
    pub computed_sha256: Option<String>,
    /// SHA-256 hex ONLY populated when the file digest matched a trusted release manifest checksum.
    pub verified_sha256: Option<String>,
    pub cache_hit: bool,
    pub status_message: String,
    pub error: Option<String>,
    pub attempts: Vec<RouteAttemptRecord>,
}

/// Global TVBox `hosts` DNS/domain override registry (e.g. `sub.ottiptv.cc=cmcc.vvvv.ee`).
pub mod hosts {
    use std::sync::{OnceLock, RwLock};

    static HOST_OVERRIDES: OnceLock<RwLock<Vec<(String, String)>>> = OnceLock::new();

    fn store() -> &'static RwLock<Vec<(String, String)>> {
        HOST_OVERRIDES.get_or_init(|| RwLock::new(Vec::new()))
    }

    /// Replaces the active repository's `hosts` override entries (`"src=dst"`).
    pub fn set_host_overrides(entries: &[String]) {
        let parsed: Vec<(String, String)> = entries
            .iter()
            .filter_map(|raw| {
                let (from, to) = raw.split_once('=')?;
                let from = from.trim().to_ascii_lowercase();
                let to = to.trim().to_string();
                if from.is_empty() || to.is_empty() {
                    None
                } else {
                    Some((from, to))
                }
            })
            .collect();
        if let Ok(mut guard) = store().write() {
            *guard = parsed;
        }
    }

    /// Rewrites `url` if its host matches an active `hosts` override.
    /// Returns `(rewritten_url, original_host_if_ip_target)`.
    pub fn resolve_host_override(url: &str) -> (String, Option<String>) {
        let overrides = match store().read() {
            Ok(g) if !g.is_empty() => g.clone(),
            _ => return (url.to_string(), None),
        };
        apply_host_overrides(url, &overrides)
    }

    /// Applies explicit `(from_host, to_host)` overrides to `url`.
    pub fn apply_host_overrides(
        url: &str,
        overrides: &[(String, String)],
    ) -> (String, Option<String>) {
        let Some(scheme_pos) = url.find("://") else {
            return (url.to_string(), None);
        };
        let auth_start = scheme_pos + 3;
        let rest = &url[auth_start..];
        let auth_end = rest
            .find(['/', '?', '#'])
            .map(|i| auth_start + i)
            .unwrap_or(url.len());
        let authority = &url[auth_start..auth_end];
        let (userinfo, hostport) = match authority.rsplit_once('@') {
            Some((u, hp)) => (Some(u), hp),
            None => (None, authority),
        };
        let (host, port) = if hostport.starts_with('[') {
            match hostport.find(']') {
                Some(end) => (&hostport[..=end], &hostport[end + 1..]),
                None => (hostport, ""),
            }
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => (h, &hostport[h.len()..]),
                _ => (hostport, ""),
            }
        };
        let host_lower = host.to_ascii_lowercase();
        for (from, to) in overrides {
            let matched = if let Some(suffix) = from.strip_prefix("*.") {
                host_lower == suffix || host_lower.ends_with(&format!(".{suffix}"))
            } else {
                host_lower == *from
            };
            if matched {
                let mut rebuilt = String::with_capacity(url.len() + to.len());
                rebuilt.push_str(&url[..auth_start]);
                if let Some(u) = userinfo {
                    rebuilt.push_str(u);
                    rebuilt.push('@');
                }
                rebuilt.push_str(to);
                rebuilt.push_str(port);
                rebuilt.push_str(&url[auth_end..]);
                let is_ip = to
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'.' || b == b':');
                let orig_host = is_ip.then(|| host.to_string());
                return (rebuilt, orig_host);
            }
        }
        (url.to_string(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_type_code_roundtrip() {
        assert_eq!(SiteType::from_code(0), SiteType::Xml);
        assert_eq!(SiteType::from_code(1), SiteType::Json);
        assert_eq!(SiteType::from_code(3), SiteType::Js);
        assert_eq!(SiteType::from_code(4), SiteType::WebDav);
        assert_eq!(SiteType::from_code(5), SiteType::NetDisk);
        assert_eq!(SiteType::from_code(99), SiteType::Unknown(99));

        assert_eq!(SiteType::Xml.as_code(), 0);
        assert_eq!(SiteType::Json.as_code(), 1);
        assert_eq!(SiteType::Js.as_code(), 3);
        assert_eq!(SiteType::WebDav.as_code(), 4);
        assert_eq!(SiteType::NetDisk.as_code(), 5);
        assert_eq!(SiteType::Unknown(99).as_code(), 99);
    }

    #[test]
    fn media_record_id_format_matches_spec() {
        assert_eq!(media_record_id("cms_hd", "10086"), "cms_hd::10086");
    }

    #[test]
    fn core_models_serialize_and_deserialize_cleanly() {
        let detail = VodDetail {
            summary: VodSummary {
                site_key: "site_a".into(),
                vod_id: "42".into(),
                title: "三体".into(),
                poster: "https://img.example.com/42.jpg".into(),
                remarks: "全30集".into(),
                year: Some("2023".into()),
            },
            director: Some("杨磊".into()),
            actors: Some("张鲁一,于和伟".into()),
            area: Some("中国大陆".into()),
            content: Some("纳米科学家汪淼...".into()),
            play_sources: vec![PlaySource {
                flag: "蓝光直连".into(),
                episodes: vec![Episode {
                    name: "第01集".into(),
                    url: "https://cdn.example.com/ep01.m3u8".into(),
                }],
            }],
        };

        let json = serde_json::to_string(&detail).expect("serialize VodDetail");
        let parsed: VodDetail = serde_json::from_str(&json).expect("deserialize VodDetail");
        assert_eq!(parsed, detail);
    }

    #[test]
    fn app_error_display_messages() {
        let err = AppError::Spider {
            site_key: "demo".into(),
            message: "timeout".into(),
        };
        assert_eq!(err.to_string(), "Spider execution error [demo]: timeout");
    }

    #[test]
    fn update_route_defaults_chains_and_url_rewriting() {
        assert_eq!(
            UpdateDownloadRoute::default(),
            UpdateDownloadRoute::GhProxyCom
        );
        assert_eq!(
            UpdateDownloadRoute::GhProxyCom.fallback_chain(),
            &[
                UpdateDownloadRoute::GhProxyCom,
                UpdateDownloadRoute::GhProxyNet,
                UpdateDownloadRoute::GithubDirect,
            ]
        );
        assert_eq!(
            UpdateDownloadRoute::GhProxyNet.fallback_chain(),
            &[
                UpdateDownloadRoute::GhProxyNet,
                UpdateDownloadRoute::GhProxyCom,
                UpdateDownloadRoute::GithubDirect,
            ]
        );
        assert_eq!(
            UpdateDownloadRoute::GithubDirect.fallback_chain(),
            &[UpdateDownloadRoute::GithubDirect]
        );

        let raw = "https://github.com/EventHorizonXT/Dragonfly/releases/download/v26.12.25_fix1/Dragonfly-26.12.25_fix1-macos-arm64.dmg";
        assert_eq!(
            UpdateDownloadRoute::GhProxyCom.rewrite_github_url(raw),
            format!("https://gh-proxy.com/{raw}")
        );
        assert_eq!(
            UpdateDownloadRoute::GhProxyNet.rewrite_github_url(raw),
            format!("https://ghproxy.net/{raw}")
        );
        assert_eq!(
            UpdateDownloadRoute::GithubDirect.rewrite_github_url(raw),
            raw
        );

        let prefs: UpdatePreferences = serde_json::from_str("{}").expect("default prefs");
        assert_eq!(prefs.download_route, UpdateDownloadRoute::GhProxyCom);
        assert!(prefs.auto_check);
        assert_eq!(prefs.skipped_version, None);
        assert_eq!(prefs.last_checked_at, None);

        let serialized = serde_json::to_string(&prefs).unwrap();
        assert!(serialized.contains(r#""download_route":"gh_proxy_com""#));
    }
}
