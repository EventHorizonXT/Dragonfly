//! Cloud drive / NetDisk spider (`SiteType::NetDisk`) supporting Quark (`夸克`)
//! and Aliyun Drive (`阿里云盘`) provider endpoints with secure token handling.

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use core_model::{
    AppError, Category, Episode, PlaySource, PlayableStream, SiteConfig, VodDetail, VodSummary,
};
use serde::Deserialize;
use tracing::{debug, warn};
use url::Url;

use crate::SpiderEngine;

/// Supported cloud drive provider protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetDiskProvider {
    Quark,
    Aliyun,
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

        if hint.contains("ali")
            || site.api.to_ascii_lowercase().contains("aliyundrive")
            || site.api.to_ascii_lowercase().contains("alipan")
        {
            Self::Aliyun
        } else {
            Self::Quark
        }
    }

    fn flag_label(self) -> &'static str {
        match self {
            Self::Quark => "夸克原画",
            Self::Aliyun => "阿里原画",
        }
    }

    fn default_referer(self) -> &'static str {
        match self {
            Self::Quark => "https://pan.quark.cn/",
            Self::Aliyun => "https://www.alipan.com/",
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
            .and_then(|v| v.get("cookie"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let bearer_token = site
            .ext
            .as_ref()
            .and_then(|v| v.get("token"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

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
        if let Some(cookie) = &self.cookie {
            headers.insert("Cookie".to_string(), cookie.clone());
        }
        if let Some(token) = &self.bearer_token {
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
