//! Parser for TVBox / CatVod single-repo, multi-repo (`urls`), and DC (`storeHouse`) subscriptions.

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::Utc;
use core_model::{
    AppError, LiveSourceConfig, ParseConfig, RepoConfig, RepoIndexEntry, SiteConfig, SiteType,
};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::decoder::decode_and_parse_value_with_key;
use crate::filter::{ConfigFilterOptions, SiteFilter};

/// Output of parsing a subscription URL payload.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ParsedSubscription {
    /// A single directly usable repository with sites/lives/parses.
    SingleRepo(RepoConfig),
    /// A multi-repo or DC index listing multiple sub-repository URLs.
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
    parse_subscription_bytes_with_key(
        raw,
        content_type,
        source_url,
        repo_name,
        filter_options,
        None,
    )
}

/// Parses raw subscription bytes (with an optional TVBox AES-ECB key) into a repository or multi-repo index.
pub fn parse_subscription_bytes_with_key(
    raw: &[u8],
    content_type: Option<&str>,
    source_url: &str,
    repo_name: Option<&str>,
    filter_options: &ConfigFilterOptions,
    aes_key: Option<&str>,
) -> Result<ParsedPayload, AppError> {
    let (decoded_json, value) = match decode_and_parse_value_with_key(raw, content_type, aes_key) {
        Ok(pair) => pair,
        Err(json_err) => {
            // Support direct M3U / `#genre#` TXT IPTV live playlist URLs/files (just like FongMi TV!)
            if let Some(live_payload) = try_wrap_direct_live_playlist(raw, source_url, repo_name) {
                return Ok(live_payload);
            }
            return Err(json_err);
        }
    };
    let base_url = Url::parse(source_url).ok();

    if !value.is_object() {
        return Err(AppError::ConfigParse(
            "TVBox 配置文件根节点必须为 JSON 对象（例如包含 sites / lives / urls / storeHouse）"
                .into(),
        ));
    }

    let raw_doc: RawRootConfig = serde_json::from_value(value).map_err(|e| {
        AppError::ConfigParse(format!("Invalid TVBox/CatVod config structure: {e}"))
    })?;

    // 1. TVBox DC multi-repo (`storeHouse`: [{ sourceName, sourceUrl }])
    if !raw_doc.store_house.is_empty() {
        let repos = raw_doc
            .store_house
            .into_iter()
            .filter_map(|entry| {
                let raw_u = entry.source_url.or(entry.url)?;
                let url = raw_u.trim();
                if url.is_empty() {
                    return None;
                }
                let resolved_url = resolve_relative_url(base_url.as_ref(), url);
                let name = entry
                    .source_name
                    .or(entry.name)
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

        if !repos.is_empty() {
            return Ok(ParsedPayload {
                decoded_json,
                subscription: ParsedSubscription::MultiRepo {
                    name: repo_name.map(ToOwned::to_owned),
                    repos,
                },
            });
        }
    }

    // 2. TVBox standard multi-repo (`urls`: [{ name, url }])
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
    let raw_sites_count = raw_doc.sites.len();

    let sites: Vec<SiteConfig> = raw_doc
        .sites
        .into_iter()
        .enumerate()
        .filter_map(|(idx, raw_site)| {
            let api = raw_site.api.trim();
            if api.is_empty() {
                return None;
            }
            let raw_key = raw_site.key.trim();
            let raw_name = raw_site
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let key = if !raw_key.is_empty() {
                raw_key.to_string()
            } else if let Some(n) = raw_name {
                n.to_string()
            } else {
                format!("site_{idx}")
            };

            let name = raw_name.unwrap_or(&key).to_string();

            let resolved_api = resolve_site_api_url(base_url.as_ref(), api);
            let resolved_ext = raw_site
                .ext
                .map(|ext| resolve_ext_value(base_url.as_ref(), ext));
            let resolved_jar = raw_site
                .jar
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| resolve_spider_url(base_url.as_ref(), s));
            let resolved_play_url = raw_site
                .play_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| resolve_relative_url(base_url.as_ref(), s));

            let inferred_type = match raw_site.site_type {
                Some(code) => SiteType::from_code(code),
                None => {
                    let low = resolved_api.to_ascii_lowercase();
                    if low.starts_with("csp_") || low.ends_with(".js") || low.contains("drpy") {
                        SiteType::Js
                    } else if low.contains("/provide/vod") && low.contains("xml") {
                        SiteType::Xml
                    } else {
                        SiteType::Json
                    }
                }
            };

            Some(SiteConfig {
                key,
                name,
                site_type: inferred_type,
                api: resolved_api,
                ext: resolved_ext,
                jar: resolved_jar,
                play_url: resolved_play_url,
                changeable: raw_site.changeable,
                player_type: raw_site.player_type,
                categories: raw_site.categories,
                hide: raw_site.hide,
                timeout_secs: raw_site.timeout,
                headers: raw_site.header,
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
                name: p
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Parse")
                    .to_string(),
                parse_type: p.parse_type,
                url: resolve_relative_url(base_url.as_ref(), url),
                ext: p.ext,
            })
        })
        .collect::<Vec<_>>();

    if raw_sites_count == 0 && lives.is_empty() && parses.is_empty() {
        return Err(AppError::ConfigParse(
            "该 JSON 不包含有效的 TVBox 订阅结构（缺少 sites / lives / urls / storeHouse 字段）"
                .into(),
        ));
    }

    let spider_jar = raw_doc
        .spider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| resolve_spider_url(base_url.as_ref(), s));

    let wallpaper = raw_doc
        .wallpaper
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| resolve_relative_url(base_url.as_ref(), s));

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
        wallpaper,
        flags: raw_doc.flags,
        hosts: raw_doc.hosts,
        rules: raw_doc.rules,
        ads: raw_doc.ads,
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

/// Detects a direct IPTV M3U or `#genre#` TXT playlist (often pasted directly into FongMi/TVBox)
/// and wraps it as a valid single-repo subscription containing that live source.
fn try_wrap_direct_live_playlist(
    raw: &[u8],
    source_url: &str,
    repo_name: Option<&str>,
) -> Option<ParsedPayload> {
    let text = match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GB18030.decode(raw).0.into_owned(),
    };
    let trimmed = text.strip_prefix('\u{FEFF}').unwrap_or(&text).trim();
    // Never misclassify malformed JSON as a TXT live playlist!
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return None;
    }
    let is_m3u = trimmed.starts_with("#EXTM3U")
        || trimmed.lines().take(5).any(|l| {
            let t = l.trim();
            t.starts_with("#EXTM3U") || t.starts_with("#EXTINF:")
        });
    let is_txt_live = trimmed.contains("#genre#")
        || trimmed.lines().take(12).any(|l| {
            l.split_once(',').is_some_and(|(ch, u)| {
                let ch_t = ch.trim();
                !ch_t.is_empty() && !ch_t.starts_with('"') && u.trim().starts_with("http")
            })
        });

    if !is_m3u && !is_txt_live {
        return None;
    }

    let name = repo_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            let inferred = infer_repo_name(source_url);
            if inferred == "Custom Repo" {
                "直播订阅源".to_string()
            } else {
                inferred
            }
        });

    let live_url = if source_url.starts_with("inline://") {
        format!(
            "data:text/plain;base64,{}",
            STANDARD.encode(trimmed.as_bytes())
        )
    } else {
        source_url.to_string()
    };

    let live_cfg = LiveSourceConfig {
        name: name.clone(),
        url: live_url.clone(),
        live_type: 0,
        epg: None,
        logo: None,
        ua: None,
        headers: std::collections::HashMap::new(),
        player_type: None,
        boot: true,
    };

    let decoded_json = serde_json::json!({
        "lives": [{
            "name": name,
            "type": 0,
            "url": live_url,
            "boot": true
        }]
    })
    .to_string();

    let repo = RepoConfig {
        id: stable_repo_id(source_url),
        name,
        url: source_url.to_string(),
        spider_jar: None,
        wallpaper: None,
        flags: Vec::new(),
        hosts: Vec::new(),
        rules: Vec::new(),
        ads: Vec::new(),
        sites: Vec::new(),
        lives: vec![live_cfg],
        parses: Vec::new(),
        updated_at: Utc::now().timestamp(),
    };

    Some(ParsedPayload {
        decoded_json,
        subscription: ParsedSubscription::SingleRepo(repo),
    })
}

fn infer_repo_name(source_url: &str) -> String {
    if let Ok(u) = Url::parse(source_url) {
        if u.scheme() == "file" {
            if let Ok(path) = u.to_file_path() {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let trimmed = stem.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_string();
                    }
                }
            }
        }
        if let Some(host) = u.host_str() {
            if !host.is_empty() {
                return host.to_string();
            }
        }
    }
    "Custom Repo".to_string()
}

/// Resolves relative URLs (`./`, `../`, `/path`, `clan://localhost/...`) against `base`.
fn resolve_relative_url(base: Option<&Url>, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // TVBox `clan://localhost/path` is a standard synonym for `./path` relative to config base URL
    if let Some(rest) = trimmed
        .strip_prefix("clan://localhost/")
        .or_else(|| trimmed.strip_prefix("clan://localhost"))
    {
        let rel = format!("./{}", rest.trim_start_matches('/'));
        if let Some(base_url) = base {
            if let Ok(joined) = base_url.join(&rel) {
                return joined.to_string();
            }
        }
        return rel;
    }
    if trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || (trimmed.starts_with('/') && !trimmed.starts_with("//"))
    {
        if let Some(base_url) = base {
            if let Ok(joined) = base_url.join(trimmed) {
                return joined.to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Resolves a site `api` URL including bare relative asset paths (`js/drpy2.min.js`, `lib/foo.py`)
/// without disturbing `csp_*` class names.
fn resolve_site_api_url(base: Option<&Url>, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("csp_") || trimmed.contains("://") {
        return resolve_relative_url(base, trimmed);
    }
    if trimmed.starts_with("./") || trimmed.starts_with("../") || trimmed.starts_with('/') {
        return resolve_relative_url(base, trimmed);
    }
    let low = trimmed.to_ascii_lowercase();
    if low.ends_with(".js") || low.ends_with(".py") || low.ends_with(".jar") || low.contains('/') {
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
        let resolved = resolve_site_api_url(base, url_part);
        format!("{resolved};{suffix}")
    } else {
        resolve_site_api_url(base, raw)
    }
}

fn resolve_ext_string(base: Option<&Url>, s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.starts_with('{') || trimmed.starts_with('[') {
        return s.to_string();
    }
    // Composite `$$$` ext (e.g. `./a.txt$$$./b.txt`)
    if trimmed.contains("$$$") {
        return trimmed
            .split("$$$")
            .map(|part| resolve_ext_string(base, part))
            .collect::<Vec<_>>()
            .join("$$$");
    }
    // Composite `?type=url&params=./lib/cfg.json`
    if let Some((left, right)) = trimmed.split_once("params=") {
        let resolved_left = resolve_relative_url(base, left);
        let resolved_right = resolve_relative_url(base, right);
        return format!("{resolved_left}params={resolved_right}");
    }
    let resolved = resolve_relative_url(base, trimmed);
    if resolved != trimmed {
        return resolved;
    }
    // Bare relative asset path inside ext (e.g. `js/foo.js`, `lib/xbpq.json`, `txt/live.txt`)
    let low = trimmed.to_ascii_lowercase();
    if !trimmed.contains("://")
        && !trimmed.contains(' ')
        && (low.ends_with(".js")
            || low.ends_with(".json")
            || low.ends_with(".txt")
            || low.ends_with(".m3u")
            || low.ends_with(".jar"))
    {
        if let Some(base_url) = base {
            if let Ok(joined) = base_url.join(trimmed) {
                return joined.to_string();
            }
        }
    }
    s.to_string()
}

fn resolve_ext_value(base: Option<&Url>, value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(resolve_ext_string(base, &s)),
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.into_iter()
                .map(|v| resolve_ext_value(base, v))
                .collect(),
        ),
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, resolve_ext_value(base, v)))
                .collect(),
        ),
        other => other,
    }
}

fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Unwraps legacy TVBox live proxy URLs like `proxy://do=live&type=txt&ext=<base64_or_url>`
/// and `clan://localhost/...` into fetchable HTTP(S) / relative playlist URLs.
fn unwrap_tvbox_live_url(base: Option<&Url>, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.split("&&&").next().unwrap_or(trimmed).trim();
    if cleaned.is_empty() {
        return None;
    }

    if let Some(query) = cleaned.strip_prefix("proxy://") {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.trim().eq_ignore_ascii_case("ext") {
                    let dec_param = percent_decode_str(v.trim());
                    let param_t = dec_param.trim();
                    if param_t.starts_with("http://")
                        || param_t.starts_with("https://")
                        || param_t.starts_with("./")
                        || param_t.starts_with("../")
                        || param_t.starts_with("clan://")
                    {
                        return Some(resolve_relative_url(base, param_t));
                    }
                    let bytes = STANDARD
                        .decode(param_t)
                        .or_else(|_| STANDARD_NO_PAD.decode(param_t))
                        .or_else(|_| URL_SAFE.decode(param_t))
                        .or_else(|_| URL_SAFE_NO_PAD.decode(param_t));
                    if let Ok(decoded_bytes) = bytes {
                        if let Ok(decoded_url) = String::from_utf8(decoded_bytes) {
                            let target = decoded_url.trim();
                            if !target.is_empty() {
                                return Some(resolve_relative_url(base, target));
                            }
                        }
                    }
                }
            }
        }
        return None;
    }

    if cleaned.starts_with("assets://") {
        return None;
    }

    let resolved = resolve_relative_url(base, cleaned);
    if resolved.starts_with("clan://") {
        return None;
    }
    Some(resolved)
}

fn parse_lives(raw_lives: Vec<serde_json::Value>, base: Option<&Url>) -> Vec<LiveSourceConfig> {
    let mut out = Vec::new();
    for item in raw_lives {
        if let Ok(modern) = serde_json::from_value::<RawModernLive>(item.clone()) {
            let candidate_url = modern
                .url
                .as_deref()
                .and_then(|u| unwrap_tvbox_live_url(base, u))
                .or_else(|| {
                    modern
                        .ext
                        .as_deref()
                        .and_then(|u| unwrap_tvbox_live_url(base, u))
                });
            if let Some(url) = candidate_url {
                out.push(LiveSourceConfig {
                    name: modern
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Live")
                        .to_string(),
                    url,
                    live_type: modern.live_type,
                    epg: modern
                        .epg
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| resolve_relative_url(base, s)),
                    logo: modern
                        .logo
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    ua: modern
                        .ua
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    headers: modern.header,
                    player_type: modern.player_type,
                    boot: modern.boot,
                });
                continue;
            }
        }

        // Legacy TVBox grouped live format: { "group": "...", "channels": [{ "name": "...", "urls": [...] }] }
        if let Ok(legacy) = serde_json::from_value::<RawLegacyLiveGroup>(item) {
            for ch in legacy.channels {
                for raw_url in ch.urls {
                    let Some(resolved) = unwrap_tvbox_live_url(base, &raw_url) else {
                        continue;
                    };
                    out.push(LiveSourceConfig {
                        name: ch
                            .name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| {
                                legacy
                                    .group
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("Live")
                                    .to_string()
                            }),
                        url: resolved,
                        live_type: 0,
                        epg: legacy
                            .epg
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| resolve_relative_url(base, s)),
                        logo: legacy
                            .logo
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        ua: legacy
                            .ua
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        headers: std::collections::HashMap::new(),
                        player_type: None,
                        boot: legacy.boot,
                    });
                }
            }
        }
    }
    out
}

#[derive(Debug, Deserialize)]
struct RawRootConfig {
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    spider: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    wallpaper: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    flags: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    hosts: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    rules: Vec<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    ads: Vec<String>,
    #[serde(
        rename = "storeHouse",
        alias = "storehouse",
        alias = "store_house",
        default,
        deserialize_with = "deserialize_null_vec"
    )]
    store_house: Vec<RawStoreHouseEntry>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    urls: Vec<RawRepoUrl>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    sites: Vec<RawSiteConfig>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    lives: Vec<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    parses: Vec<RawParseConfig>,
}

#[derive(Debug, Deserialize)]
struct RawStoreHouseEntry {
    #[serde(
        rename = "sourceName",
        alias = "source_name",
        default,
        deserialize_with = "deserialize_opt_string"
    )]
    source_name: Option<String>,
    #[serde(
        rename = "sourceUrl",
        alias = "source_url",
        default,
        deserialize_with = "deserialize_opt_string"
    )]
    source_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawRepoUrl {
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    url: String,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSiteConfig {
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    key: String,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
    #[serde(rename = "type", default, deserialize_with = "deserialize_opt_i32")]
    site_type: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    api: String,
    #[serde(default)]
    ext: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    jar: Option<String>,
    #[serde(
        rename = "playUrl",
        alias = "play_url",
        default,
        deserialize_with = "deserialize_opt_string"
    )]
    play_url: Option<String>,
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_flexible_bool_default_true"
    )]
    changeable: bool,
    #[serde(
        rename = "playerType",
        alias = "player_type",
        default,
        deserialize_with = "deserialize_opt_i32"
    )]
    player_type: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    categories: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_flexible_bool")]
    hide: bool,
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    timeout: Option<u32>,
    #[serde(
        alias = "headers",
        default,
        deserialize_with = "deserialize_header_map"
    )]
    header: std::collections::HashMap<String, String>,
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_flexible_bool_default_true"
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
    #[serde(default, deserialize_with = "deserialize_flexible_i32")]
    weight: i32,
}

#[derive(Debug, Deserialize)]
struct RawModernLive {
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_flexible_i32"
    )]
    live_type: i32,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    epg: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    logo: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    ua: Option<String>,
    #[serde(
        alias = "headers",
        default,
        deserialize_with = "deserialize_header_map"
    )]
    header: std::collections::HashMap<String, String>,
    #[serde(
        rename = "playerType",
        alias = "player_type",
        default,
        deserialize_with = "deserialize_opt_i32"
    )]
    player_type: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_flexible_bool")]
    boot: bool,
}

#[derive(Debug, Deserialize)]
struct RawLegacyLiveGroup {
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    group: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    epg: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    logo: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    ua: Option<String>,
    #[serde(default, deserialize_with = "deserialize_flexible_bool")]
    boot: bool,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    channels: Vec<RawLegacyLiveChannel>,
}

#[derive(Debug, Deserialize)]
struct RawLegacyLiveChannel {
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawParseConfig {
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    name: Option<String>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_flexible_i32"
    )]
    parse_type: i32,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    url: String,
    #[serde(default)]
    ext: Option<serde_json::Value>,
}

fn default_true() -> bool {
    true
}

fn deserialize_null_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Ok(parsed) = serde_json::from_value::<T>(item) {
                    out.push(parsed);
                }
            }
            Ok(out)
        }
        _ => Ok(Vec::new()),
    }
}

fn deserialize_string_lossy<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

fn deserialize_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn deserialize_string_or_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::String(s) => vec![s],
        serde_json::Value::Array(arr) => arr
            .into_iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect(),
        _ => Vec::new(),
    })
}

fn deserialize_flexible_i32<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0) as i32,
        serde_json::Value::String(s) => s.trim().parse::<i32>().unwrap_or(0),
        serde_json::Value::Bool(b) => i32::from(b),
        _ => 0,
    })
}

fn deserialize_opt_i32<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .map(|v| v as i32),
        serde_json::Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    })
}

fn deserialize_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::Number(n) => n.as_u64().map(|v| v as u32),
        serde_json::Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    })
}

fn deserialize_header_map<'de, D>(
    deserializer: D,
) -> Result<std::collections::HashMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    let mut out = std::collections::HashMap::new();
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if let Some(s) = v.as_str() {
                    out.insert(k, s.to_string());
                } else if !v.is_null() {
                    out.insert(k, v.to_string());
                }
            }
        }
        serde_json::Value::String(s) => {
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(s.trim()) {
                for (k, v) in map {
                    if let Some(sv) = v.as_str() {
                        out.insert(k, sv.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    Ok(out)
}

fn deserialize_flexible_bool_default_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Null => Ok(true),
        serde_json::Value::Bool(b) => Ok(b),
        serde_json::Value::Number(n) => Ok(n.as_i64().map(|v| v != 0).unwrap_or(true)),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Ok(true),
        },
        _ => Ok(true),
    }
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
