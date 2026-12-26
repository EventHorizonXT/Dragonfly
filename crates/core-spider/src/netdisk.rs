//! Cloud drive / NetDisk spider (`SiteType::NetDisk`) and real cloud share resolver supporting:
//! - Quark Drive (`pan.quark.cn` / `drive-pc.quark.cn`)
//! - UC Drive (`drive.uc.cn` / `pc-api.uc.cn`)
//! - Aliyun Drive (`alipan.com` / `api.aliyundrive.com` / `openapi.alipan.com` with real
//!   `refresh_token -> access_token` exchange!)
//! - 115 Drive (`115.com` / `webapi.115.com`)
//! - Custom NetDisk gateway APIs (`?action=list/detail/search/play`) for full backward compatibility.
//!
//! Credentials (`cookie` / `token`) are kept strictly in memory, sanitized (`Cookie:`/`Authorization:`/`Bearer ` stripped),
//! scoped strictly to matching provider domains, and never logged.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use core_model::{
    AppError, Category, Episode, PlaySource, PlayableStream, SiteConfig, VodDetail, VodSummary,
};
use serde::Deserialize;
use tracing::{debug, warn};
use url::Url;

use crate::SpiderEngine;

const QUARK_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch";
const UC_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) uc-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch";
const ALI_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "flv", "ts", "m3u8", "webm", "m4v", "iso",
];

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

/// Strips accidental `Cookie:`, `Authorization:`, `Bearer ` prefixes, CR/LF line breaks, and extra whitespace.
pub fn sanitize_header_secret(raw: &str) -> String {
    let mut s = raw
        .replace(['\r', '\n'], " ")
        .replace('\u{3000}', " ")
        .trim()
        .to_string();
    loop {
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("cookie:") {
            s = s[7..].trim().to_string();
        } else if lower.starts_with("authorization:") {
            s = s[14..].trim().to_string();
        } else if lower.starts_with("bearer ") {
            s = s[7..].trim().to_string();
        } else {
            break;
        }
    }
    s
}

fn global_cloud_slot() -> &'static RwLock<CloudDriveCredentials> {
    static CREDS: OnceLock<RwLock<CloudDriveCredentials>> = OnceLock::new();
    CREDS.get_or_init(|| RwLock::new(CloudDriveCredentials::default()))
}

#[derive(Clone)]
struct CachedAliAccessToken {
    refresh_token: String,
    access_token: String,
    default_drive_id: String,
    expires_at: Instant,
}

fn ali_token_cache() -> &'static RwLock<Option<CachedAliAccessToken>> {
    static CACHE: OnceLock<RwLock<Option<CachedAliAccessToken>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

/// Updates the process-wide pre-configured cloud-drive credentials consumed by `NetDiskSpider` & `BiliSpider`.
pub fn set_global_cloud_credentials(creds: CloudDriveCredentials) {
    if let Ok(mut guard) = global_cloud_slot().write() {
        *guard = creds.sanitized();
    }
    if let Ok(mut cache) = ali_token_cache().write() {
        *cache = None;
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
    pub fn detect_from_url(url: &str) -> Option<Self> {
        let low = url.to_ascii_lowercase();
        if low.contains("quark.cn") {
            Some(Self::Quark)
        } else if low.contains("drive.uc.cn") || low.contains("pc-api.uc.cn") {
            Some(Self::Uc)
        } else if low.contains("alipan.com") || low.contains("aliyundrive.com") {
            Some(Self::Aliyun)
        } else if low.contains("115.com") || low.contains("115cdn.com") || low.contains("anxia.com")
        {
            Some(Self::Pan115)
        } else {
            None
        }
    }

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
        } else if hint.contains("uc")
            || api_low.contains("drive.uc.cn")
            || api_low.contains("pc-api.uc.cn")
            || name_low.contains("uc")
        {
            Self::Uc
        } else if hint.contains("115") || api_low.contains("115.com") || name_low.contains("115") {
            Self::Pan115
        } else {
            Self::Quark
        }
    }

    pub fn flag_label(self) -> &'static str {
        match self {
            Self::Quark => "夸克原画",
            Self::Uc => "UC原画",
            Self::Aliyun => "阿里原画",
            Self::Pan115 => "115原画",
        }
    }

    pub fn default_referer(self) -> &'static str {
        match self {
            Self::Quark => "https://pan.quark.cn/",
            Self::Uc => "https://drive.uc.cn/",
            Self::Aliyun => "https://www.alipan.com/",
            Self::Pan115 => "https://115.com/",
        }
    }

    fn matches_host(self, url: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else {
            return false;
        };
        let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
            return false;
        };
        if host == "127.0.0.1" || host == "localhost" || host == "::1" {
            return true;
        }
        match self {
            Self::Quark => host.ends_with("quark.cn") || host.ends_with("ucweb.com"),
            Self::Uc => host.ends_with("uc.cn") || host.ends_with("ucweb.com"),
            Self::Aliyun => {
                host.ends_with("alipan.com")
                    || host.ends_with("aliyundrive.com")
                    || host.ends_with("aliyundrive.net")
            }
            Self::Pan115 => host.ends_with("115.com") || host.ends_with("115cdn.net"),
        }
    }
}

/// NetDisk spider implementing `SpiderEngine` over BOTH:
/// 1. Native real cloud-drive APIs (Quark `drive-pc.quark.cn`, UC `pc-api.uc.cn`,
///    Aliyun `api.aliyundrive.com`/`auth.aliyundrive.com`, 115 `webapi.115.com`)
/// 2. Custom NetDisk gateway APIs (`?action=list/detail/search/play`)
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
            .and_then(|v| {
                v.get("token")
                    .or_else(|| v.get("ali_token"))
                    .or_else(|| v.get("ali_open_token"))
            })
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

    fn is_native_official_endpoint(&self) -> bool {
        NetDiskProvider::detect_from_url(&self.site.api).is_some()
    }

    fn effective_cookie(&self) -> Option<String> {
        if let Some(c) = self.cookie.as_deref().filter(|s| !s.is_empty()) {
            return Some(c.to_string());
        }
        let global = global_cloud_credentials();
        match self.provider {
            NetDiskProvider::Quark if !global.quark_cookie.is_empty() => Some(global.quark_cookie),
            NetDiskProvider::Uc if !global.uc_cookie.is_empty() => Some(global.uc_cookie),
            NetDiskProvider::Pan115 if !global.cookie_115.is_empty() => Some(global.cookie_115),
            _ => None,
        }
    }

    fn effective_ali_refresh_token(&self) -> Option<String> {
        if let Some(t) = self.bearer_token.as_deref().filter(|s| !s.is_empty()) {
            return Some(t.to_string());
        }
        let global = global_cloud_credentials();
        if !global.ali_open_token.is_empty() {
            Some(global.ali_open_token)
        } else if !global.ali_token.is_empty() {
            Some(global.ali_token)
        } else {
            None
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

    fn auth_headers_for_url(&self, target_url: &str) -> HashMap<String, String> {
        let mut headers = HashMap::new();
        headers.insert(
            "Referer".to_string(),
            self.provider.default_referer().to_string(),
        );
        // Domain-scoped credential guard: only attach cookies/tokens to matching provider hosts
        // or the configured site gateway host (never leak to unrelated third-party CDN hosts!).
        let same_site_host = Url::parse(&self.site.api)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| {
                Url::parse(target_url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                    .is_some_and(|th| th == h)
            });
        if !same_site_host && !self.provider.matches_host(target_url) {
            return headers;
        }
        if let Some(cookie) = self.effective_cookie() {
            headers.insert("Cookie".to_string(), cookie);
        }
        if self.provider == NetDiskProvider::Aliyun {
            if let Some(token) = self.effective_ali_refresh_token() {
                headers.insert("Authorization".to_string(), format!("Bearer {token}"));
            }
        }
        headers
    }

    async fn fetch_gateway_json<T: for<'de> Deserialize<'de>>(
        &self,
        action: &str,
        params: &[(&str, String)],
    ) -> Result<T, AppError> {
        let url = self.build_endpoint(action, params)?;
        debug!(target: "core_spider", site = %self.site.key, provider = ?self.provider, action = %action, "NetDisk gateway request");

        let mut req = self.client.get(url.clone());
        for (k, v) in self.auth_headers_for_url(url.as_str()) {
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

    // -------------------------------------------------------------------------
    // Real Native Cloud Drive APIs (Quark / UC / Aliyun / 115)
    // -------------------------------------------------------------------------

    async fn native_quark_or_uc_list(&self, pdir_fid: &str) -> Result<Vec<VodSummary>, AppError> {
        let cookie = self.effective_cookie().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!(
                "请先在「设置 -> 网盘预配置」填写 {} Cookie",
                self.provider.flag_label()
            ),
        })?;
        let (api_host, pr, ua, referer) = match self.provider {
            NetDiskProvider::Uc => (
                "https://pc-api.uc.cn",
                "UCBrowser",
                UC_UA,
                "https://drive.uc.cn/",
            ),
            _ => (
                "https://drive-pc.quark.cn",
                "ucpro",
                QUARK_UA,
                "https://pan.quark.cn/",
            ),
        };
        let url = format!(
            "{api_host}/1/clouddrive/file/sort?pr={pr}&fr=pc&pdir_fid={pdir_fid}&_page=1&_size=100&_sort=file_type:asc,file_name:asc"
        );
        let resp = self
            .client
            .get(&url)
            .header("Cookie", cookie)
            .header("Referer", referer)
            .header("User-Agent", ua)
            .send()
            .await
            .map_err(|e| AppError::Network(format!("网盘目录请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("网盘目录响应解析失败: {e}"),
        })?;
        let list = val
            .get("data")
            .and_then(|d| d.get("list"))
            .and_then(|l| l.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(list
            .into_iter()
            .filter_map(|item| {
                let fid = item.get("fid")?.as_str()?.to_string();
                let name = item.get("file_name")?.as_str()?.to_string();
                let is_dir = item.get("dir").and_then(|v| v.as_bool()).unwrap_or(false);
                if !is_dir && !is_video_filename(&name) {
                    return None;
                }
                let prefix = if self.provider == NetDiskProvider::Uc {
                    "uc"
                } else {
                    "quark"
                };
                let vod_id = format!("{prefix}:{}:{}", if is_dir { "dir" } else { "file" }, fid);
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id,
                    title: name,
                    poster: String::new(),
                    remarks: if is_dir {
                        "文件夹".to_string()
                    } else {
                        self.provider.flag_label().to_string()
                    },
                    year: None,
                })
            })
            .collect())
    }

    async fn native_quark_or_uc_play(&self, fid: &str) -> Result<PlayableStream, AppError> {
        let cookie = self.effective_cookie().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("请先配置 {} Cookie", self.provider.flag_label()),
        })?;
        let (api_host, pr, ua, referer) = match self.provider {
            NetDiskProvider::Uc => (
                "https://pc-api.uc.cn",
                "UCBrowser",
                UC_UA,
                "https://drive.uc.cn/",
            ),
            _ => (
                "https://drive-pc.quark.cn",
                "ucpro",
                QUARK_UA,
                "https://pan.quark.cn/",
            ),
        };
        let url = format!("{api_host}/1/clouddrive/file/download?pr={pr}&fr=pc");
        let resp = self
            .client
            .post(&url)
            .header("Cookie", &cookie)
            .header("Referer", referer)
            .header("User-Agent", ua)
            .json(&serde_json::json!({ "fids": [fid] }))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("网盘直链请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("网盘直链响应解析失败: {e}"),
        })?;
        let dl_url = val
            .get("data")
            .and_then(|d| d.as_array())
            .and_then(|a| a.first())
            .and_then(|f| f.get("download_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if dl_url.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "网盘未返回可播直链（请检查 Cookie 是否过期）".into(),
            });
        }
        let mut headers = HashMap::new();
        headers.insert("Cookie".to_string(), cookie);
        headers.insert("Referer".to_string(), referer.to_string());
        headers.insert("User-Agent".to_string(), ua.to_string());
        Ok(PlayableStream {
            url: dl_url,
            headers,
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }

    async fn exchange_ali_access_token(&self) -> Result<(String, String), AppError> {
        let refresh = self
            .effective_ali_refresh_token()
            .ok_or_else(|| AppError::Spider {
                site_key: self.site.key.clone(),
                message: "请先在「设置 -> 网盘预配置」填写阿里云盘 Token".into(),
            })?;
        if let Ok(guard) = ali_token_cache().read() {
            if let Some(ref c) = *guard {
                if c.refresh_token == refresh && Instant::now() < c.expires_at {
                    return Ok((c.access_token.clone(), c.default_drive_id.clone()));
                }
            }
        }
        let resp = self
            .client
            .post("https://auth.aliyundrive.com/v2/account/token")
            .header("User-Agent", ALI_UA)
            .header("Referer", "https://www.alipan.com/")
            .json(&serde_json::json!({
                "grant_type": "refresh_token",
                "refresh_token": refresh
            }))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("阿里云盘 Token 换取失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("阿里云盘 Token 响应解析失败: {e}"),
        })?;
        let access_token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let drive_id = val
            .get("default_drive_id")
            .or_else(|| val.get("resource_drive_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let expires_in = val
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(3600)
            .saturating_sub(120);
        if access_token.is_empty() {
            let err_msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("refresh_token 无效或已过期");
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("阿里云盘登录失败: {err_msg}"),
            });
        }
        if let Ok(mut guard) = ali_token_cache().write() {
            *guard = Some(CachedAliAccessToken {
                refresh_token: refresh,
                access_token: access_token.clone(),
                default_drive_id: drive_id.clone(),
                expires_at: Instant::now() + Duration::from_secs(expires_in),
            });
        }
        Ok((access_token, drive_id))
    }

    async fn native_ali_list(&self, parent_file_id: &str) -> Result<Vec<VodSummary>, AppError> {
        let (access_token, drive_id) = self.exchange_ali_access_token().await?;
        let resp = self
            .client
            .post("https://api.aliyundrive.com/adrive/v3/file/list")
            .header("Authorization", format!("Bearer {access_token}"))
            .header("User-Agent", ALI_UA)
            .header("Referer", "https://www.alipan.com/")
            .json(&serde_json::json!({
                "drive_id": drive_id,
                "parent_file_id": parent_file_id,
                "limit": 100,
                "order_by": "name",
                "order_direction": "ASC"
            }))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("阿里云盘目录请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("阿里云盘目录解析失败: {e}"),
        })?;
        let items = val
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(items
            .into_iter()
            .filter_map(|it| {
                let fid = it.get("file_id")?.as_str()?.to_string();
                let name = it.get("name")?.as_str()?.to_string();
                let is_dir = it.get("type").and_then(|v| v.as_str()) == Some("folder");
                if !is_dir && !is_video_filename(&name) {
                    return None;
                }
                let vod_id = format!(
                    "ali:{}:{drive_id}:{fid}",
                    if is_dir { "dir" } else { "file" }
                );
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id,
                    title: name,
                    poster: it
                        .get("thumbnail")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    remarks: if is_dir {
                        "文件夹".to_string()
                    } else {
                        "阿里原画".to_string()
                    },
                    year: None,
                })
            })
            .collect())
    }

    async fn native_ali_play(
        &self,
        drive_id: &str,
        file_id: &str,
    ) -> Result<PlayableStream, AppError> {
        let (access_token, default_drive) = self.exchange_ali_access_token().await?;
        let effective_drive = if drive_id.is_empty() {
            default_drive.as_str()
        } else {
            drive_id
        };
        let resp = self
            .client
            .post("https://api.aliyundrive.com/v2/file/get_download_url")
            .header("Authorization", format!("Bearer {access_token}"))
            .header("User-Agent", ALI_UA)
            .header("Referer", "https://www.alipan.com/")
            .json(&serde_json::json!({
                "drive_id": effective_drive,
                "file_id": file_id,
                "expire_sec": 14400
            }))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("阿里云盘直链请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("阿里云盘直链解析失败: {e}"),
        })?;
        let dl_url = val
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if dl_url.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "阿里云盘未返回可播直链".into(),
            });
        }
        let mut headers = HashMap::new();
        headers.insert("Referer".to_string(), "https://www.alipan.com/".to_string());
        headers.insert("User-Agent".to_string(), ALI_UA.to_string());
        Ok(PlayableStream {
            url: dl_url,
            headers,
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }

    async fn native_115_list(&self, cid: &str) -> Result<Vec<VodSummary>, AppError> {
        let cookie = self.effective_cookie().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "请先在「设置 -> 网盘预配置」填写 115 网盘 Cookie".into(),
        })?;
        let url = format!(
            "https://webapi.115.com/files?aid=1&cid={cid}&o=file_name&asc=1&offset=0&show_dir=1&limit=100&format=json"
        );
        let resp = self
            .client
            .get(&url)
            .header("Cookie", cookie)
            .header("Referer", "https://115.com/")
            .header("User-Agent", ALI_UA)
            .send()
            .await
            .map_err(|e| AppError::Network(format!("115 网盘目录请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("115 网盘目录解析失败: {e}"),
        })?;
        let data = val
            .get("data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(data
            .into_iter()
            .filter_map(|item| {
                let name = item.get("n")?.as_str()?.to_string();
                let is_dir = item.get("fid").is_none();
                let id = if is_dir {
                    item.get("cid")?.as_str()?.to_string()
                } else {
                    item.get("pc")?.as_str()?.to_string()
                };
                if !is_dir && !is_video_filename(&name) {
                    return None;
                }
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id: format!("115:{}:{id}", if is_dir { "dir" } else { "file" }),
                    title: name,
                    poster: String::new(),
                    remarks: if is_dir {
                        "文件夹".to_string()
                    } else {
                        "115原画".to_string()
                    },
                    year: None,
                })
            })
            .collect())
    }
}

/// Resolves a public Quark/UC share link (`https://pan.quark.cn/s/<pwd_id>` or `https://drive.uc.cn/s/<pwd_id>`)
/// into playable episodes using the configured global cookie.
pub async fn resolve_quark_uc_share_detail(
    client: &reqwest::Client,
    site_key: &str,
    share_url: &str,
) -> Result<VodDetail, AppError> {
    let provider = NetDiskProvider::detect_from_url(share_url).unwrap_or(NetDiskProvider::Quark);
    let global = global_cloud_credentials();
    let cookie = match provider {
        NetDiskProvider::Uc => global.uc_cookie,
        _ => global.quark_cookie,
    };
    let (api_host, pr, ua, referer) = match provider {
        NetDiskProvider::Uc => (
            "https://pc-api.uc.cn",
            "UCBrowser",
            UC_UA,
            "https://drive.uc.cn/",
        ),
        _ => (
            "https://drive-pc.quark.cn",
            "ucpro",
            QUARK_UA,
            "https://pan.quark.cn/",
        ),
    };
    let pwd_id = share_url
        .split("/s/")
        .nth(1)
        .map(|s| s.split(['?', '#', '/']).next().unwrap_or("").trim())
        .unwrap_or("");
    if pwd_id.is_empty() {
        return Err(AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("无法解析网盘分享 ID: {share_url}"),
        });
    }

    let token_url = format!("{api_host}/1/clouddrive/share/sharepage/token?pr={pr}&fr=pc");
    let mut req = client
        .post(&token_url)
        .header("Referer", referer)
        .header("User-Agent", ua)
        .json(&serde_json::json!({ "pwd_id": pwd_id, "passcode": "" }));
    if !cookie.is_empty() {
        req = req.header("Cookie", &cookie);
    }
    let tok_resp: serde_json::Value = req
        .send()
        .await
        .map_err(|e| AppError::Network(format!("网盘分享 token 获取失败: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("网盘分享 token 解析失败: {e}"),
        })?;
    let stoken = tok_resp
        .get("data")
        .and_then(|d| d.get("stoken"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let title = tok_resp
        .get("data")
        .and_then(|d| d.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or(pwd_id)
        .to_string();
    if stoken.is_empty() {
        return Err(AppError::Spider {
            site_key: site_key.to_string(),
            message: "网盘分享已失效或需要提取码".into(),
        });
    }

    let encoded_stoken: String = url::form_urlencoded::byte_serialize(stoken.as_bytes()).collect();
    let detail_url = format!(
        "{api_host}/1/clouddrive/share/sharepage/detail?pr={pr}&fr=pc&pwd_id={pwd_id}&stoken={encoded_stoken}&pdir_fid=0&_page=1&_size=100"
    );
    let mut dreq = client
        .get(&detail_url)
        .header("Referer", referer)
        .header("User-Agent", ua);
    if !cookie.is_empty() {
        dreq = dreq.header("Cookie", &cookie);
    }
    let det_val: serde_json::Value = dreq
        .send()
        .await
        .map_err(|e| AppError::Network(format!("网盘分享列表请求失败: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("网盘分享列表解析失败: {e}"),
        })?;
    let files = det_val
        .get("data")
        .and_then(|d| d.get("list"))
        .and_then(|l| l.as_array())
        .cloned()
        .unwrap_or_default();

    let prefix = if provider == NetDiskProvider::Uc {
        "uc"
    } else {
        "quark"
    };
    let episodes: Vec<Episode> = files
        .into_iter()
        .filter_map(|f| {
            let fid = f.get("fid")?.as_str()?;
            let name = f.get("file_name")?.as_str()?;
            if !is_video_filename(name) {
                return None;
            }
            Some(Episode {
                name: name.to_string(),
                url: format!("{prefix}:file:{fid}"),
            })
        })
        .collect();

    Ok(VodDetail {
        summary: VodSummary {
            site_key: site_key.to_string(),
            vod_id: share_url.to_string(),
            title,
            poster: String::new(),
            remarks: format!("{} · {} 集", provider.flag_label(), episodes.len()),
            year: None,
        },
        director: None,
        actors: None,
        area: Some(provider.flag_label().to_string()),
        content: Some(format!("网盘分享链接：{share_url}")),
        play_sources: if episodes.is_empty() {
            Vec::new()
        } else {
            vec![PlaySource {
                flag: provider.flag_label().to_string(),
                episodes,
            }]
        },
    })
}

fn is_video_filename(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .is_some_and(|ext| VIDEO_EXTS.contains(&ext.as_str()))
}

#[async_trait]
impl SpiderEngine for NetDiskSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        if self.is_native_official_endpoint() {
            let items = match self.provider {
                NetDiskProvider::Quark | NetDiskProvider::Uc => {
                    self.native_quark_or_uc_list("0").await?
                }
                NetDiskProvider::Aliyun => self.native_ali_list("root").await?,
                NetDiskProvider::Pan115 => self.native_115_list("0").await?,
            };
            let cats = items
                .iter()
                .filter(|v| v.remarks == "文件夹")
                .map(|v| Category {
                    type_id: v.vod_id.clone(),
                    type_name: v.title.clone(),
                    filters: Vec::new(),
                })
                .collect();
            return Ok((cats, items));
        }

        let resp: NetDiskListResponse = self
            .fetch_gateway_json("list", &[("dir", "0".into())])
            .await?;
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
        if self.is_native_official_endpoint() {
            return match self.provider {
                NetDiskProvider::Quark | NetDiskProvider::Uc => {
                    let fid = tid.rsplit(':').next().unwrap_or(tid);
                    self.native_quark_or_uc_list(fid).await
                }
                NetDiskProvider::Aliyun => {
                    let fid = tid.rsplit(':').next().unwrap_or(tid);
                    self.native_ali_list(fid).await
                }
                NetDiskProvider::Pan115 => {
                    let cid = tid.rsplit(':').next().unwrap_or(tid);
                    self.native_115_list(cid).await
                }
            };
        }

        let resp: NetDiskListResponse = self
            .fetch_gateway_json(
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
        if vod_id.contains("pan.quark.cn/s/") || vod_id.contains("drive.uc.cn/s/") {
            return resolve_quark_uc_share_detail(&self.client, &self.site.key, vod_id).await;
        }
        if self.is_native_official_endpoint() {
            let episodes = if vod_id.contains(":dir:") {
                let children = self.category(vod_id, 1, &HashMap::new()).await?;
                children
                    .into_iter()
                    .filter(|c| c.remarks != "文件夹")
                    .map(|c| Episode {
                        name: c.title,
                        url: c.vod_id,
                    })
                    .collect()
            } else {
                vec![Episode {
                    name: "原画播放".to_string(),
                    url: vod_id.to_string(),
                }]
            };
            return Ok(VodDetail {
                summary: VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id: vod_id.to_string(),
                    title: vod_id.rsplit(':').next().unwrap_or(vod_id).to_string(),
                    poster: String::new(),
                    remarks: self.provider.flag_label().to_string(),
                    year: None,
                },
                director: None,
                actors: None,
                area: Some(self.provider.flag_label().to_string()),
                content: None,
                play_sources: vec![PlaySource {
                    flag: self.provider.flag_label().to_string(),
                    episodes,
                }],
            });
        }

        let resp: NetDiskDetailResponse = self
            .fetch_gateway_json("detail", &[("file_id", vod_id.to_string())])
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
        if self.is_native_official_endpoint() {
            let needle = keyword.trim().to_ascii_lowercase();
            let (_, root_items) = self.home().await?;
            return Ok(root_items
                .into_iter()
                .filter(|it| it.title.to_ascii_lowercase().contains(&needle))
                .collect());
        }
        let resp: NetDiskListResponse = self
            .fetch_gateway_json(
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
        if let Some(fid) = trimmed
            .strip_prefix("quark:file:")
            .or_else(|| trimmed.strip_prefix("uc:file:"))
        {
            return self.native_quark_or_uc_play(fid).await;
        }
        if let Some(rest) = trimmed.strip_prefix("ali:file:") {
            let (drive_id, fid) = rest.split_once(':').unwrap_or(("", rest));
            return self.native_ali_play(drive_id, fid).await;
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let headers = self.auth_headers_for_url(trimmed);
            return Ok(PlayableStream {
                url: trimmed.to_string(),
                headers,
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            });
        }

        let resolved: NetDiskPlayResponse = self
            .fetch_gateway_json("play", &[("file_id", trimmed.to_string())])
            .await?;
        let mut headers = self.auth_headers_for_url(&resolved.url);
        for (k, v) in resolved.headers {
            headers.insert(k, v);
        }
        Ok(PlayableStream {
            url: resolved.url,
            headers,
            subtitles: Vec::new(),
            danmaku: Vec::new(),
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
