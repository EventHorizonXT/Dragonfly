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

/// Final resolved media stream ready for the player backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayableStream {
    pub url: String,
    #[serde(default, alias = "header")]
    pub headers: HashMap<String, String>,
    #[serde(default, alias = "subs")]
    pub subtitles: Vec<SubtitleTrack>,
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
}
