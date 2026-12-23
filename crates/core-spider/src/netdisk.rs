//! Cloud drive / NetDisk spider (`SiteType::NetDisk`) supporting Quark (`夸克`),
//! UC (`UC网盘`), Aliyun Drive (`阿里云盘`), and 115 provider endpoints with global pre-configured
//! credential fallback and strict header sanitization.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use core_model::{
    AppError, Category, Episode, PlaySource, PlayableStream, SiteConfig, VodDetail, VodSummary,
};
use serde::Deserialize;
use tracing::{debug, warn};
use url::Url;

use crate::SpiderEngine;

/// Global pre-configured cloud-drive credentials shared across Desktop, iOS, TV, and FFI hosts.
#[derive(Debug, Clone, Default)]
pub struct CloudDriveCredentials {
    pub quark_cookie: String,
    pub uc_cookie: String,
    pub ali_token: String,
    pub ali_open_token: String,
    pub cookie_115: String,
    pub bili_cookie: String,
}

impl CloudDriveCredentials {
    pub fn sanitized(mut self) -> Self {
        self.quark_cookie = sanitize_header_secret(&self.quark_cookie);
        self.uc_cookie = sanitize_header_secret(&self.uc_cookie);
        self.ali_token = sanitize_header_secret(&self.ali_token);
        self.ali_open_token = sanitize_header_secret(&self.ali_open_token);
        self.cookie_115 = sanitize_header_secret(&self.cookie_115);
        self.bili_cookie = sanitize_header_secret(&self.bili_cookie);
        self
    }
}

/// Strips accidental `Cookie:` / `Authorization:` prefixes, CR/LF line breaks, and extra whitespace.
pub fn sanitize_header_secret(raw: &str) -> String {
    let mut s = raw
        .replace(['\r', '\n'], " ")
        .replace('\u{3000}', " ")
        .trim()
        .to_string();
    for prefix in ["cookie:", "Cookie:", "COOKIE:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    s
}

fn global_cloud_slot() -> &'static RwLock<CloudDriveCredentials> {
    static CREDS: OnceLock<RwLock<CloudDriveCredentials>> = OnceLock::new();
    CREDS.get_or_init(|| RwLock::new(CloudDriveCredentials::default()))
}

/// Updates the process-wide pre-configured cloud-drive credentials consumed by `NetDiskSpider`.
pub fn set_global_cloud_credentials(creds: CloudDriveCredentials) {
    if let Ok(mut guard) = global_cloud_slot().write() {
        *guard = creds.sanitized();
    }
}

/// Returns a snapshot of the process-wide pre-configured cloud-drive credentials.
pub fn global_cloud_credentials() -> CloudDriveCredentials {
    global_cloud_slot()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Supported cloud drive provider protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetDiskProvider {
    Quark,
    Uc,
    Aliyun,
    Pan115,
}

impl NetDiskProvider {
    fn from_site(site: &SiteConfig) -> Self {
        let hint = site
            .ext
            .as_ref()
            .and_then(|v| v.get("provider"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let api_low = site.api.to_ascii_lowercase();
        let name_low = site.name.to_ascii_lowercase();

        if hint.contains("ali") || api_low.contains("aliyundrive") || api_low.contains("alipan") {
            Self::Aliyun
        } else if hint.contains("uc") || api_low.contains("drive.uc.cn") || name_low.contains("uc")
        {
            Self::Uc
        } else if hint.contains("115") || api_low.contains("115.com") || name_low.contains("115") {
            Self::Pan115
        } else {
            Self::Quark
        }
    }

    fn flag_label(self) -> &'static str {
        match self {
            Self::Quark => "夸克原画",
            Self::Uc => "UC原画",
            Self::Aliyun => "阿里原画",
            Self::Pan115 => "115原画",
        }
    }

    fn default_referer(self) -> &'static str {
        match self {
            Self::Quark => "https://pan.quark.cn/",
            Self::Uc => "https://drive.uc.cn/",
            Self::Aliyun => "https://www.alipan.com/",
            Self::Pan115 => "https://115.com/",
        }
    }
}

/// NetDisk spider implementing `SpiderEngine` over a configured cloud-drive API gateway
/// or provider endpoint (Quark / Aliyun Drive). Credentials (`token` / `cookie`) are
/// kept strictly in memory and never logged.
#[derive(Clone)]
pub struct NetDiskSpider {
    site: SiteConfig,
    provider: NetDiskProvider,
    cookie: Option<String>,
    bearer_token: Option<String>,
    client: reqwest::Client,
}

impl NetDiskSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let is_local = Url::parse(&site.api)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent("OmniBox/0.1 (NetDisk-Spider)");
        if is_local {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|e| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("Failed to build NetDisk HTTP client: {e}"),
        })?;
        Ok(Self::with_client(site, client))
    }

    pub fn with_client(site: SiteConfig, client: reqwest::Client) -> Self {
        let provider = NetDiskProvider::from_site(&site);
        let cookie = site
            .ext
            .as_ref()
            .and_then(|v| {
                v.get("cookie")
                    .or_else(|| v.get("quark_cookie"))
                    .or_else(|| v.get("uc_cookie"))
                    .or_else(|| v.get("115_cookie"))
            })
            .and_then(|v| v.as_str())
            .map(sanitize_header_secret)
            .filter(|s| !s.is_empty());
        let bearer_token = site
            .ext
            .as_ref()
            .and_then(|v| v.get("token").or_else(|| v.get("ali_token")))
            .and_then(|v| v.as_str())
            .map(sanitize_header_secret)
            .filter(|s| !s.is_empty());

        Self {
            site,
            provider,
            cookie,
            bearer_token,
            client,
        }
    }

    fn build_endpoint(&self, action: &str, params: &[(&str, String)]) -> Result<Url, AppError> {
        let mut url = Url::parse(&self.site.api).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid NetDisk API URL '{}': {e}", self.site.api),
        })?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("action", action);
            for (k, v) in params {
                q.append_pair(k, v);
            }
        }
        Ok(url)
    }

    fn auth_headers(&self) -> HashMap<String, String> {
        let mut headers = HashMap::new();
        headers.insert(
            "Referer".to_string(),
            self.provider.default_referer().to_string(),
        );
        let global = global_cloud_credentials();
        let effective_cookie =
            self.cookie
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(match self.provider {
                    NetDiskProvider::Quark if !global.quark_cookie.is_empty() => {
                        Some(global.quark_cookie.as_str())
                    }
                    NetDiskProvider::Uc if !global.uc_cookie.is_empty() => {
                        Some(global.uc_cookie.as_str())
                    }
                    NetDiskProvider::Pan115 if !global.cookie_115.is_empty() => {
                        Some(global.cookie_115.as_str())
                    }
                    _ => None,
                });
        if let Some(cookie) = effective_cookie {
            headers.insert("Cookie".to_string(), cookie.to_string());
        }
        let effective_token = self
            .bearer_token
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(match self.provider {
                NetDiskProvider::Aliyun if !global.ali_token.is_empty() => {
                    Some(global.ali_token.as_str())
                }
                _ => None,
            });
        if let Some(token) = effective_token {
            headers.insert("Authorization".to_string(), format!("Bearer {token}"));
        }
        headers
    }

    async fn fetch_json<T: for<'de> Deserialize<'de>>(
        &self,
        action: &str,
        params: &[(&str, String)],
    ) -> Result<T, AppError> {
        let url = self.build_endpoint(action, params)?;
        debug!(target: "core_spider", site = %self.site.key, provider = ?self.provider, action = %action, "NetDisk request");

        let mut req = self.client.get(url);
        for (k, v) in self.auth_headers() {
            req = req.header(k, v);
        }

        let resp = req.send().await.map_err(|e| {
            warn!(target: "core_spider", site = %self.site.key, error = %e, "NetDisk HTTP error");
            AppError::Network(format!("NetDisk request failed: {e}"))
        })?;
        if !resp.status().is_success() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("NetDisk HTTP {}", resp.status()),
            });
        }
        resp.json::<T>().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid NetDisk JSON payload: {e}"),
        })
    }
}

#[async_trait]
impl SpiderEngine for NetDiskSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let resp: NetDiskListResponse = self.fetch_json("list", &[("dir", "0".into())]).await?;
        let categories = resp
            .folders
            .into_iter()
            .map(|f| Category {
                type_id: f.id,
                type_name: f.name,
                filters: Vec::new(),
            })
            .collect();
        let items = resp
            .files
            .into_iter()
            .map(|f| f.into_summary(&self.site.key, self.provider))
            .collect();
        Ok((categories, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let resp: NetDiskListResponse = self
            .fetch_json(
                "list",
                &[("dir", tid.to_string()), ("pg", page.max(1).to_string())],
            )
            .await?;
        Ok(resp
            .files
            .into_iter()
            .map(|f| f.into_summary(&self.site.key, self.provider))
            .collect())
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let resp: NetDiskDetailResponse = self
            .fetch_json("detail", &[("file_id", vod_id.to_string())])
            .await?;
        let episodes: Vec<Episode> = resp
            .items
            .into_iter()
            .map(|ep| Episode {
                name: ep.name,
                url: ep.file_id,
            })
            .collect();

        Ok(VodDetail {
            summary: VodSummary {
                site_key: self.site.key.clone(),
                vod_id: vod_id.to_string(),
                title: resp.title,
                poster: resp.poster.unwrap_or_default(),
                remarks: resp
                    .remarks
                    .unwrap_or_else(|| self.provider.flag_label().to_string()),
                year: resp.year,
            },
            director: None,
            actors: None,
            area: Some(self.provider.flag_label().to_string()),
            content: resp.description,
            play_sources: vec![PlaySource {
                flag: self.provider.flag_label().to_string(),
                episodes,
            }],
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let resp: NetDiskListResponse = self
            .fetch_json(
                "search",
                &[("wd", keyword.to_string()), ("pg", page.max(1).to_string())],
            )
            .await?;
        Ok(resp
            .files
            .into_iter()
            .map(|f| f.into_summary(&self.site.key, self.provider))
            .collect())
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "Empty NetDisk file identifier".into(),
            });
        }
        let mut headers = self.auth_headers();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return Ok(PlayableStream {
                url: trimmed.to_string(),
                headers,
                subtitles: Vec::new(),
                is_live: false,
            });
        }

        let resolved: NetDiskPlayResponse = self
            .fetch_json("play", &[("file_id", trimmed.to_string())])
            .await?;
        for (k, v) in resolved.headers {
            headers.insert(k, v);
        }
        Ok(PlayableStream {
            url: resolved.url,
            headers,
            subtitles: Vec::new(),
            is_live: false,
        })
    }
}

#[derive(Debug, Deserialize)]
struct NetDiskListResponse {
    #[serde(default)]
    folders: Vec<NetDiskFolder>,
    #[serde(default)]
    files: Vec<NetDiskFile>,
}

#[derive(Debug, Deserialize)]
struct NetDiskFolder {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct NetDiskFile {
    id: String,
    name: String,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    remarks: Option<String>,
    #[serde(default)]
    year: Option<String>,
}

impl NetDiskFile {
    fn into_summary(self, site_key: &str, provider: NetDiskProvider) -> VodSummary {
        VodSummary {
            site_key: site_key.to_string(),
            vod_id: self.id,
            title: self.name,
            poster: self.poster.unwrap_or_default(),
            remarks: self
                .remarks
                .unwrap_or_else(|| provider.flag_label().to_string()),
            year: self.year,
        }
    }
}

#[derive(Debug, Deserialize)]
struct NetDiskDetailResponse {
    title: String,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    remarks: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    items: Vec<NetDiskEpisode>,
}

#[derive(Debug, Deserialize)]
struct NetDiskEpisode {
    file_id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct NetDiskPlayResponse {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
}
