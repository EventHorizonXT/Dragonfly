//! Parser for TVBox / CatVod single-repo and multi-repo subscription payloads.

use chrono::Utc;
use core_model::{
    AppError, LiveSourceConfig, ParseConfig, RepoConfig, RepoIndexEntry, SiteConfig, SiteType,
};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::decoder::decode_and_parse_value;
use crate::filter::{ConfigFilterOptions, SiteFilter};

/// Output of parsing a subscription URL payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ParsedSubscription {
    /// A single directly usable repository with sites/lives/parses.
    SingleRepo(RepoConfig),
    /// A multi-repo index listing multiple sub-repository URLs.
    MultiRepo {
        name: Option<String>,
        repos: Vec<RepoIndexEntry>,
    },
}

/// Detailed parse result including the decoded raw JSON string for persistence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedPayload {
    pub decoded_json: String,
    pub subscription: ParsedSubscription,
}

/// Parses raw subscription bytes into either a single repository or multi-repo index.
pub fn parse_subscription_bytes(
    raw: &[u8],
    content_type: Option<&str>,
    source_url: &str,
    repo_name: Option<&str>,
    filter_options: &ConfigFilterOptions,
) -> Result<ParsedPayload, AppError> {
    let (decoded_json, value) = decode_and_parse_value(raw, content_type)?;
    let base_url = Url::parse(source_url).ok();

    let raw_doc: RawRootConfig = serde_json::from_value(value).map_err(|e| {
        AppError::ConfigParse(format!("Invalid TVBox/CatVod config structure: {e}"))
    })?;

    if !raw_doc.urls.is_empty() {
        let repos = raw_doc
            .urls
            .into_iter()
            .filter_map(|entry| {
                let url = entry.url.trim();
                if url.is_empty() {
                    return None;
                }
                let resolved_url = resolve_relative_url(base_url.as_ref(), url);
                let name = entry
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| resolved_url.clone());
                Some(RepoIndexEntry {
                    name,
                    url: resolved_url,
                })
            })
            .collect::<Vec<_>>();

        if repos.is_empty() {
            return Err(AppError::ConfigParse(
                "Multi-repo 'urls' array contained no valid URLs".into(),
            ));
        }

        return Ok(ParsedPayload {
            decoded_json,
            subscription: ParsedSubscription::MultiRepo {
                name: repo_name.map(ToOwned::to_owned),
                repos,
            },
        });
    }

    let filter = SiteFilter::compile(filter_options)?;

    let sites: Vec<SiteConfig> = raw_doc
        .sites
        .into_iter()
        .filter_map(|raw_site| {
            let key = raw_site.key.trim().to_string();
            let api = raw_site.api.trim();
            if key.is_empty() || api.is_empty() {
                return None;
            }
            let name = raw_site
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&key)
                .to_string();

            let resolved_api = resolve_relative_url(base_url.as_ref(), api);
            let resolved_ext = raw_site
                .ext
                .map(|ext| resolve_ext_value(base_url.as_ref(), ext));

            Some(SiteConfig {
                key,
                name,
                site_type: SiteType::from_code(raw_site.site_type),
                api: resolved_api,
                ext: resolved_ext,
                searchable: raw_site.searchable,
                quick_search: raw_site.quick_search,
                filterable: raw_site.filterable,
                weight: raw_site.weight,
            })
        })
        .collect();

    let filtered_sites = filter.filter_sites(sites);

    let lives = parse_lives(raw_doc.lives, base_url.as_ref());

    let parses = raw_doc
        .parses
        .into_iter()
        .filter_map(|p| {
            let url = p.url.trim();
            if url.is_empty() {
                return None;
            }
            Some(ParseConfig {
                name: p.name.unwrap_or_else(|| "Parse".to_string()),
                parse_type: p.parse_type,
                url: resolve_relative_url(base_url.as_ref(), url),
                ext: p.ext,
            })
        })
        .collect();

    let spider_jar = raw_doc
        .spider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| resolve_spider_url(base_url.as_ref(), s));

    let id = stable_repo_id(source_url);
    let name = repo_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| infer_repo_name(source_url));

    let repo = RepoConfig {
        id,
        name,
        url: source_url.to_string(),
        spider_jar,
        sites: filtered_sites,
        lives,
        parses,
        updated_at: Utc::now().timestamp(),
    };

    Ok(ParsedPayload {
        decoded_json,
        subscription: ParsedSubscription::SingleRepo(repo),
    })
}

/// Computes a deterministic 16-hex-char repository ID from a normalized URL.
pub fn stable_repo_id(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.trim().as_bytes());
    let digest = hasher.finalize();
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn infer_repo_name(source_url: &str) -> String {
    Url::parse(source_url)
        .ok()
        .and_then(|u| u.host_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "Custom Repo".to_string())
}

fn resolve_relative_url(base: Option<&Url>, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("./") || trimmed.starts_with("../") {
        if let Some(base_url) = base {
            if let Ok(joined) = base_url.join(trimmed) {
                return joined.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn resolve_spider_url(base: Option<&Url>, raw: &str) -> String {
    if let Some((url_part, suffix)) = raw.split_once(';') {
        let resolved = resolve_relative_url(base, url_part);
        format!("{resolved};{suffix}")
    } else {
        resolve_relative_url(base, raw)
    }
}

fn resolve_ext_value(base: Option<&Url>, value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(resolve_relative_url(base, &s)),
        other => other,
    }
}

fn parse_lives(raw_lives: Vec<serde_json::Value>, base: Option<&Url>) -> Vec<LiveSourceConfig> {
    let mut out = Vec::new();
    for item in raw_lives {
        if let Ok(modern) = serde_json::from_value::<RawModernLive>(item.clone()) {
            if let Some(url) = modern
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                out.push(LiveSourceConfig {
                    name: modern.name.unwrap_or_else(|| "Live".to_string()),
                    url: resolve_relative_url(base, url),
                    epg: modern.epg,
                    logo: modern.logo,
                    ua: modern.ua,
                    boot: modern.boot,
                });
                continue;
            }
        }

        // Legacy TVBox grouped live format: { "group": "...", "channels": [{ "name": "...", "urls": [...] }] }
        if let Ok(legacy) = serde_json::from_value::<RawLegacyLiveGroup>(item) {
            for ch in legacy.channels {
                for raw_url in ch.urls {
                    let trimmed = raw_url.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    out.push(LiveSourceConfig {
                        name: ch.name.clone().unwrap_or_else(|| {
                            legacy.group.clone().unwrap_or_else(|| "Live".to_string())
                        }),
                        url: resolve_relative_url(base, trimmed),
                        epg: None,
                        logo: None,
                        ua: None,
                        boot: false,
                    });
                }
            }
        }
    }
    out
}

#[derive(Debug, Deserialize)]
struct RawRootConfig {
    #[serde(default)]
    spider: Option<String>,
    #[serde(default)]
    urls: Vec<RawRepoUrl>,
    #[serde(default)]
    sites: Vec<RawSiteConfig>,
    #[serde(default)]
    lives: Vec<serde_json::Value>,
    #[serde(default)]
    parses: Vec<RawParseConfig>,
}

#[derive(Debug, Deserialize)]
struct RawRepoUrl {
    url: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSiteConfig {
    key: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    site_type: i32,
    #[serde(default)]
    api: String,
    #[serde(default)]
    ext: Option<serde_json::Value>,
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_flexible_bool"
    )]
    searchable: bool,
    #[serde(
        rename = "quickSearch",
        alias = "quick_search",
        default,
        deserialize_with = "deserialize_flexible_bool"
    )]
    quick_search: bool,
    #[serde(default, deserialize_with = "deserialize_flexible_bool")]
    filterable: bool,
    #[serde(default)]
    weight: i32,
}

#[derive(Debug, Deserialize)]
struct RawModernLive {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    epg: Option<String>,
    #[serde(default)]
    logo: Option<String>,
    #[serde(default)]
    ua: Option<String>,
    #[serde(default, deserialize_with = "deserialize_flexible_bool")]
    boot: bool,
}

#[derive(Debug, Deserialize)]
struct RawLegacyLiveGroup {
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    channels: Vec<RawLegacyLiveChannel>,
}

#[derive(Debug, Deserialize)]
struct RawLegacyLiveChannel {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawParseConfig {
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    parse_type: i32,
    #[serde(default)]
    url: String,
    #[serde(default)]
    ext: Option<serde_json::Value>,
}

fn default_true() -> bool {
    true
}

fn deserialize_flexible_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Bool(b) => Ok(b),
        serde_json::Value::Number(n) => Ok(n.as_i64().map(|v| v != 0).unwrap_or(false)),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" | "" => Ok(false),
            _ => Ok(false),
        },
        _ => Ok(false),
    }
}
