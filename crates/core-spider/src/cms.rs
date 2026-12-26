//! Apple CMS v10 JSON (`ac=list/detail/videolist`), CMS XML, and TVBox T4 HTTP spider engine.

use std::collections::HashMap;
use std::error::Error;
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use core_model::{
    AppError, Category, Episode, FilterGroup, FilterOption, PlaySource, PlayableStream, SiteConfig,
    SiteType, VodDetail, VodSummary,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Deserializer};
use tracing::{debug, warn};
use url::Url;

use crate::js::parse_js_play_response;
use crate::SpiderEngine;

const DEFAULT_USER_AGENT: &str = "okhttp/3.15";

/// Wire format spoken by a CMS / remote HTTP spider endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmsFormat {
    Json,
    Xml,
    /// TVBox `type = 4` remote HTTP JSON spider API (also used by Android LAN Spider Bridge).
    TvBoxT4,
}

/// Spider implementation supporting MacCMS v10 JSON, CMS XML, legacy type=2, and TVBox T4 HTTP protocols.
#[derive(Clone)]
pub struct CmsSpider {
    site: SiteConfig,
    format: CmsFormat,
    client: reqwest::Client,
    insecure_client: Option<reqwest::Client>,
}

impl CmsSpider {
    /// Creates a new `CmsSpider` with a default HTTP client and timeout.
    /// Automatically bypasses system proxies for loopback (`127.0.0.1` / `localhost`) endpoints.
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let effective_timeout = site
            .timeout_secs
            .map(|s| Duration::from_secs(s.clamp(3, 60) as u64))
            .unwrap_or(timeout);
        let is_local = Url::parse(&site.api)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");
        let mut builder = reqwest::Client::builder()
            .timeout(effective_timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(DEFAULT_USER_AGENT);
        if is_local {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|e| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("Failed to build HTTP client: {e}"),
        })?;
        let insecure_client = if !is_local {
            reqwest::Client::builder()
                .timeout(effective_timeout)
                .redirect(reqwest::redirect::Policy::limited(10))
                .danger_accept_invalid_certs(true)
                .user_agent(DEFAULT_USER_AGENT)
                .build()
                .ok()
        } else {
            None
        };
        let mut spider = Self::with_client(site, client)?;
        spider.insecure_client = insecure_client;
        Ok(spider)
    }

    /// Creates a `CmsSpider` with a caller-supplied `reqwest::Client`.
    pub fn with_client(site: SiteConfig, client: reqwest::Client) -> Result<Self, AppError> {
        let format = match site.site_type {
            SiteType::Xml => CmsFormat::Xml,
            SiteType::Json | SiteType::Unknown(2) => CmsFormat::Json,
            SiteType::WebDav => CmsFormat::TvBoxT4,
            other => {
                return Err(AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("CmsSpider does not support site type {other:?}"),
                });
            }
        };
        Ok(Self {
            site,
            format,
            client,
            insecure_client: None,
        })
    }

    /// Creates a TVBox T4 spider explicitly (used by Android LAN Spider Bridge for remote JAR sites).
    pub fn new_t4(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let mut cloned = site;
        cloned.site_type = SiteType::WebDav;
        Self::new(cloned, timeout)
    }

    /// Returns the underlying site configuration.
    pub fn site(&self) -> &SiteConfig {
        &self.site
    }

    /// Builds a clean URL with deduplicated query parameters (never producing `?ac=videolist&ac=detail`).
    fn build_url(&self, params: &[(&str, String)]) -> Result<(Url, Option<String>), AppError> {
        let (rewritten_api, orig_host) = core_model::hosts::resolve_host_override(&self.site.api);
        let mut url = Url::parse(&rewritten_api).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid CMS API URL '{}': {e}", self.site.api),
        })?;

        let existing_pairs: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        let override_keys: Vec<&str> = params.iter().map(|(k, _)| *k).collect();
        let mut final_pairs: Vec<(String, String)> = existing_pairs
            .into_iter()
            .filter(|(k, _)| !override_keys.iter().any(|ok| ok.eq_ignore_ascii_case(k)))
            .collect();

        for (k, v) in params {
            final_pairs.push(((*k).to_string(), v.clone()));
        }

        // TVBox T4 servers accept an optional `ext` parameter from the site config
        if self.format == CmsFormat::TvBoxT4
            && !final_pairs
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("ext"))
        {
            let ext_param = self.site.ext.as_ref().and_then(|v| match v {
                serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                serde_json::Value::Object(m) if !m.is_empty() => Some(v.to_string()),
                _ => None,
            });
            if let Some(ext) = ext_param {
                final_pairs.push(("ext".to_string(), ext));
            }
        }

        if final_pairs.is_empty() {
            url.set_query(None);
        } else {
            let mut pairs = url.query_pairs_mut();
            pairs.clear();
            for (k, v) in &final_pairs {
                pairs.append_pair(k, v);
            }
        }
        Ok((url, orig_host))
    }

    fn extract_site_headers(&self) -> HashMap<String, String> {
        let mut headers = self.site.headers.clone();
        if let Some(serde_json::Value::Object(map)) = &self.site.ext {
            if let Some(serde_json::Value::Object(hdrs)) =
                map.get("headers").or_else(|| map.get("header"))
            {
                for (k, v) in hdrs {
                    if let Some(val) = v.as_str() {
                        headers.entry(k.clone()).or_insert_with(|| val.to_string());
                    }
                }
            }
            if let Some(ua) = map.get("ua").and_then(|v| v.as_str()) {
                headers
                    .entry("User-Agent".to_string())
                    .or_insert_with(|| ua.to_string());
            }
            if let Some(referer) = map.get("referer").and_then(|v| v.as_str()) {
                headers
                    .entry("Referer".to_string())
                    .or_insert_with(|| referer.to_string());
            }
        }
        headers
    }

    async fn fetch_text_with_client(
        &self,
        client: &reqwest::Client,
        url: &Url,
        orig_host: Option<&str>,
    ) -> Result<String, AppError> {
        let mut req = client.get(url.clone());
        if let Some(host) = orig_host {
            req = req.header("Host", host);
        }
        for (k, v) in self.extract_site_headers() {
            req = req.header(k, v);
        }

        let resp = req.send().await.map_err(|e| {
            let chain = format_err_chain(&e);
            warn!(target: "core_spider", site = %self.site.key, error = %chain, "CMS network failure");
            AppError::Network(format!(
                "CMS request for '{}' failed: {chain}",
                self.site.key
            ))
        })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("CMS HTTP error {status} for {url}"),
            });
        }

        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let bytes = resp.bytes().await.map_err(|e| {
            AppError::Network(format!(
                "Failed to read CMS response body for '{}': {}",
                self.site.key,
                format_err_chain(&e)
            ))
        })?;
        Ok(crate::js::crypto::decode_response_bytes(
            &bytes,
            None,
            ct.as_deref(),
        ))
    }

    async fn fetch_text(&self, params: &[(&str, String)]) -> Result<String, AppError> {
        let (url, orig_host) = self.build_url(params)?;
        debug!(target: "core_spider", site = %self.site.key, url = %url, "Sending CMS request");

        match self
            .fetch_text_with_client(&self.client, &url, orig_host.as_deref())
            .await
        {
            Ok(text) => Ok(text),
            Err(first_err) => {
                if is_tls_error_msg(&first_err.to_string()) {
                    if let Some(ref insecure) = self.insecure_client {
                        if let Ok(text) = self
                            .fetch_text_with_client(insecure, &url, orig_host.as_deref())
                            .await
                        {
                            return Ok(text);
                        }
                    }
                }
                Err(first_err)
            }
        }
    }
}

pub(crate) fn format_err_chain(err: &dyn Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    let mut depth = 0;
    while let Some(src) = cur {
        if depth >= 6 {
            break;
        }
        let s = src.to_string();
        if !parts.last().is_some_and(|p| p.contains(&s)) {
            parts.push(s);
        }
        cur = src.source();
        depth += 1;
    }
    parts.join(" -> ")
}

pub(crate) fn is_tls_error_msg(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    low.contains("tls")
        || low.contains("ssl")
        || low.contains("cert")
        || low.contains("handshake")
        || low.contains("invalidpeer")
        || low.contains("unknownissuer")
        || low.contains("expired")
        || low.contains("notvalidforname")
        || low.contains("rustls")
}

#[async_trait]
impl SpiderEngine for CmsSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        match self.format {
            CmsFormat::TvBoxT4 => {
                // TVBox T4 servers accept bare URL or `?ac=list`
                let body = match self.fetch_text(&[]).await {
                    Ok(b) if !b.trim().is_empty() => b,
                    _ => self.fetch_text(&[("ac", "list".to_string())]).await?,
                };
                let (cats, mut items) = parse_cms_json_list(&self.site.key, &body)?;
                if items.is_empty() {
                    if let Ok(detail_body) = self
                        .fetch_text(&[("ac", "detail".to_string()), ("pg", "1".to_string())])
                        .await
                    {
                        if let Ok((_, rich_items)) =
                            parse_cms_json_list(&self.site.key, &detail_body)
                        {
                            items = rich_items;
                        }
                    }
                }
                Ok((cats, items))
            }
            CmsFormat::Json => {
                let body = self.fetch_text(&[("ac", "list".to_string())]).await?;
                let (cats, mut items) = parse_cms_json_list(&self.site.key, &body)?;
                // Real MacCMS v10 `ac=list` often omits `vod_pic` posters or list items.
                // Only issue a follow-up `ac=detail&pg=1` when items are empty or lack posters.
                let missing_posters =
                    items.is_empty() || items.iter().all(|item| item.poster.trim().is_empty());
                if missing_posters && !cats.is_empty() {
                    if let Ok(rich_body) = self
                        .fetch_text(&[("ac", "detail".to_string()), ("pg", "1".to_string())])
                        .await
                    {
                        if let Ok((_, rich_items)) = parse_cms_json_list(&self.site.key, &rich_body)
                        {
                            if !rich_items.is_empty() {
                                items = rich_items;
                            }
                        }
                    }
                }
                Ok((cats, items))
            }
            CmsFormat::Xml => {
                let body = self.fetch_text(&[("ac", "list".to_string())]).await?;
                parse_cms_xml_list(&self.site.key, &body)
            }
        }
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let page = page.max(1);
        let ac = match self.format {
            CmsFormat::TvBoxT4 => "detail",
            CmsFormat::Json | CmsFormat::Xml => "videolist",
        };
        let mut params = vec![
            ("ac", ac.to_string()),
            ("t", tid.to_string()),
            ("pg", page.to_string()),
        ];
        if self.format == CmsFormat::TvBoxT4 {
            if !filters.is_empty() {
                if let Ok(json) = serde_json::to_string(filters) {
                    params.push(("extend", URL_SAFE_NO_PAD.encode(json.as_bytes())));
                }
            }
        } else {
            for (k, v) in filters {
                if !v.is_empty() {
                    params.push((k.as_str(), v.clone()));
                }
            }
        }
        let body = self.fetch_text(&params).await?;
        let (_, items) = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_list(&self.site.key, &body)?,
            CmsFormat::Xml => parse_cms_xml_list(&self.site.key, &body)?,
        };
        Ok(items)
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let ac = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => "detail",
            CmsFormat::Xml => "videolist",
        };
        let body = self
            .fetch_text(&[("ac", ac.to_string()), ("ids", vod_id.to_string())])
            .await?;
        match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_detail(&self.site.key, &body),
            CmsFormat::Xml => parse_cms_xml_detail(&self.site.key, &body),
        }
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let page = page.max(1);
        let params = match self.format {
            CmsFormat::TvBoxT4 => vec![("wd", keyword.to_string()), ("pg", page.to_string())],
            CmsFormat::Json => vec![
                ("ac", "detail".to_string()),
                ("wd", keyword.to_string()),
                ("pg", page.to_string()),
            ],
            CmsFormat::Xml => vec![
                ("ac", "videolist".to_string()),
                ("wd", keyword.to_string()),
                ("pg", page.to_string()),
            ],
        };
        let body = self.fetch_text(&params).await?;
        let (_, items) = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_list(&self.site.key, &body)?,
            CmsFormat::Xml => parse_cms_xml_list(&self.site.key, &body)?,
        };
        Ok(items)
    }

    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "Empty episode play URL".into(),
            });
        }

        // For TVBox T4 servers, ALWAYS call `?play=...&flag=...` first so signed URLs,
        // per-stream headers, multi-quality arrays, and subtitles are returned cleanly.
        if self.format == CmsFormat::TvBoxT4 {
            if let Ok(body) = self
                .fetch_text(&[("play", trimmed.to_string()), ("flag", flag.to_string())])
                .await
            {
                if let Ok(mut stream) =
                    parse_js_play_response(&self.site.key, extract_json_slice(&body))
                {
                    let mut merged = self.extract_site_headers();
                    merged.extend(stream.headers);
                    stream.headers = merged;
                    return Ok(stream);
                }
            }
        }

        // Respect site-level `playUrl` prefix for CMS sites when episode URL is not direct media.
        if let Some(ref play_prefix) = self.site.play_url {
            let p = play_prefix.trim();
            if !p.is_empty() && !looks_like_direct_media_url(trimmed) && !trimmed.starts_with(p) {
                let target = format!("{p}{trimmed}");
                if p.starts_with("http://") || p.starts_with("https://") {
                    // Check if the play_url endpoint returns JSON `{ url: "..." }`
                    let parse_cfg = core_model::ParseConfig {
                        name: self.site.name.clone(),
                        parse_type: 1,
                        url: p.to_string(),
                        ext: None,
                    };
                    if let Some(resolved) = crate::tvbox_native::resolve_play_via_parses(
                        &[parse_cfg],
                        trimmed,
                        Duration::from_secs(6),
                    )
                    .await
                    {
                        return Ok(resolved);
                    }
                    return Ok(PlayableStream {
                        url: target,
                        headers: self.extract_site_headers(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    });
                }
            }
        }

        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: self.extract_site_headers(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

fn looks_like_direct_media_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    path.ends_with(".m3u8")
        || path.ends_with(".mp4")
        || path.ends_with(".mkv")
        || path.ends_with(".flv")
        || path.ends_with(".ts")
        || path.ends_with(".webm")
}

fn extract_json_slice(raw: &str) -> &str {
    let trimmed = raw.strip_prefix('\u{FEFF}').unwrap_or(raw).trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return trimmed;
    }
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if start < end {
            return &trimmed[start..=end];
        }
    }
    trimmed
}

fn extract_xml_slice(raw: &str) -> &str {
    let trimmed = raw.strip_prefix('\u{FEFF}').unwrap_or(raw).trim();
    if trimmed.starts_with('<') {
        return trimmed;
    }
    if let Some(start) = trimmed.find('<') {
        return &trimmed[start..];
    }
    trimmed
}

/// Parses a MacCMS v10 / TVBox T4 / CatVod JSON response (`ac=list`, `ac=videolist`, `ac=detail`)
/// into categories (with T4/CatVod `filters`!) and `VodSummary` items.
pub fn parse_cms_json_list(
    site_key: &str,
    body: &str,
) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
    let parsed: CmsJsonResponse =
        serde_json::from_str(extract_json_slice(body)).map_err(|e| AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("Failed to parse CMS JSON list: {e}"),
        })?;

    let filters_map = parse_filters_map(&parsed.filters);

    let categories = parsed
        .class
        .into_iter()
        .filter_map(|c| {
            let id = c.type_id.into_string();
            let name = c.type_name.trim().to_string();
            if id.is_empty() || name.is_empty() {
                return None;
            }
            let cat_filters = filters_map.get(&id).cloned().unwrap_or_default();
            Some(Category {
                type_id: id,
                type_name: name,
                filters: cat_filters,
            })
        })
        .collect();

    let items = parsed
        .list
        .into_iter()
        .map(|item| item.into_summary(site_key))
        .collect();

    Ok((categories, items))
}

fn parse_filters_map(raw: &serde_json::Value) -> HashMap<String, Vec<FilterGroup>> {
    let mut out = HashMap::new();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for (tid, group_val) in obj {
        let Some(arr) = group_val.as_array() else {
            continue;
        };
        let mut groups = Vec::new();
        for g in arr {
            let Some(g_obj) = g.as_object() else {
                continue;
            };
            let key = g_obj
                .get("key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let name = g_obj
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&key)
                .trim()
                .to_string();
            if key.is_empty() {
                continue;
            }
            let values: Vec<FilterOption> = g_obj
                .get("value")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|opt| {
                    let o = opt.as_object()?;
                    let n = o
                        .get("n")
                        .or_else(|| o.get("name"))
                        .and_then(|v| v.as_str())?
                        .trim()
                        .to_string();
                    let v = o
                        .get("v")
                        .or_else(|| o.get("value"))
                        .map(|val| match val {
                            serde_json::Value::String(s) => s.trim().to_string(),
                            serde_json::Value::Number(num) => num.to_string(),
                            _ => String::new(),
                        })
                        .unwrap_or_default();
                    if n.is_empty() {
                        None
                    } else {
                        Some(FilterOption { name: n, value: v })
                    }
                })
                .collect();
            if !values.is_empty() {
                groups.push(FilterGroup { key, name, values });
            }
        }
        if !groups.is_empty() {
            out.insert(tid.clone(), groups);
        }
    }
    out
}

/// Parses a MacCMS v10 JSON detail response (`ac=detail&ids=...`) into `VodDetail`.
pub fn parse_cms_json_detail(site_key: &str, body: &str) -> Result<VodDetail, AppError> {
    let parsed: CmsJsonResponse =
        serde_json::from_str(extract_json_slice(body)).map_err(|e| AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("Failed to parse CMS JSON detail: {e}"),
        })?;

    let item = parsed
        .list
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Spider {
            site_key: site_key.to_string(),
            message: "CMS JSON detail response contained empty list".into(),
        })?;

    let play_sources = parse_play_sources(
        item.vod_play_from.as_deref().unwrap_or_default(),
        item.vod_play_url.as_deref().unwrap_or_default(),
    );

    let director = non_empty(item.vod_director.as_deref());
    let actors = non_empty(item.vod_actor.as_deref());
    let area = non_empty(item.vod_area.as_deref());
    let content = non_empty(item.vod_content.as_deref()).map(|s| strip_simple_html(&s));
    let summary = item.into_summary(site_key);

    Ok(VodDetail {
        summary,
        director,
        actors,
        area,
        content,
        play_sources,
    })
}

/// Parses a CMS XML response into categories and `VodSummary` items.
pub fn parse_cms_xml_list(
    site_key: &str,
    body: &str,
) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
    let parsed = parse_cms_xml_raw(site_key, extract_xml_slice(body))?;
    let summaries = parsed
        .videos
        .into_iter()
        .map(|v| v.into_summary(site_key))
        .collect();
    Ok((parsed.categories, summaries))
}

/// Parses a CMS XML detail response into `VodDetail`.
pub fn parse_cms_xml_detail(site_key: &str, body: &str) -> Result<VodDetail, AppError> {
    let parsed = parse_cms_xml_raw(site_key, extract_xml_slice(body))?;
    let video = parsed
        .videos
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Spider {
            site_key: site_key.to_string(),
            message: "CMS XML detail response contained no <video> entries".into(),
        })?;

    let mut play_sources = Vec::new();
    for (idx, (flag, raw_urls)) in video.play_dds.iter().enumerate() {
        let group_flags: Vec<&str> = flag.split("$$$").collect();
        let group_urls: Vec<&str> = raw_urls.split("$$$").collect();
        for (sub_idx, url_group) in group_urls.iter().enumerate() {
            let episodes = parse_episode_group(url_group);
            if episodes.is_empty() {
                continue;
            }
            let resolved_flag = group_flags
                .get(sub_idx)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("线路{}", idx + sub_idx + 1));
            play_sources.push(PlaySource {
                flag: resolved_flag,
                episodes,
            });
        }
    }

    let director = non_empty(video.director.as_deref());
    let actors = non_empty(video.actor.as_deref());
    let area = non_empty(video.area.as_deref());
    let content = non_empty(video.des.as_deref()).map(|s| strip_simple_html(&s));
    let summary = video.into_summary(site_key);

    Ok(VodDetail {
        summary,
        director,
        actors,
        area,
        content,
        play_sources,
    })
}

/// Parses MacCMS `vod_play_from` + `vod_play_url` (`$$$`, `#`, `$`) into `Vec<PlaySource>`.
pub fn parse_play_sources(play_from: &str, play_url: &str) -> Vec<PlaySource> {
    if play_url.trim().is_empty() {
        return Vec::new();
    }

    let flags: Vec<&str> = play_from.split("$$$").collect();
    let groups: Vec<&str> = play_url.split("$$$").collect();

    let mut sources = Vec::new();
    for (idx, group) in groups.iter().enumerate() {
        let episodes = parse_episode_group(group);
        if episodes.is_empty() {
            continue;
        }
        let flag = flags
            .get(idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("线路{}", idx + 1));
        sources.push(PlaySource { flag, episodes });
    }
    sources
}

fn parse_episode_group(group: &str) -> Vec<Episode> {
    let mut episodes = Vec::new();
    for segment in group.split('#') {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (name, url) = match trimmed.split_once('$') {
            Some((n, u)) => {
                let n = n.trim();
                let u = u.trim();
                if u.is_empty() {
                    continue;
                }
                let ep_name = if n.is_empty() {
                    format!("第{}集", episodes.len() + 1)
                } else {
                    n.to_string()
                };
                (ep_name, u.to_string())
            }
            None => (format!("第{}集", episodes.len() + 1), trimmed.to_string()),
        };
        episodes.push(Episode { name, url });
    }
    episodes
}

fn non_empty(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn strip_simple_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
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

#[derive(Debug, Default)]
struct StringOrInt(String);

impl StringOrInt {
    fn into_string(self) -> String {
        self.0.trim().to_string()
    }
}

impl<'de> Deserialize<'de> for StringOrInt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let val = serde_json::Value::deserialize(deserializer)?;
        let s = match val {
            serde_json::Value::String(s) => s,
            serde_json::Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        Ok(Self(s))
    }
}

#[derive(Debug, Deserialize)]
struct CmsJsonResponse {
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    class: Vec<CmsJsonClass>,
    #[serde(default, deserialize_with = "deserialize_null_vec")]
    list: Vec<CmsJsonVod>,
    #[serde(default)]
    filters: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct CmsJsonClass {
    #[serde(default)]
    type_id: StringOrInt,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    type_name: String,
}

#[derive(Debug, Deserialize)]
struct CmsJsonVod {
    #[serde(default)]
    vod_id: StringOrInt,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    vod_name: String,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    vod_pic: String,
    #[serde(default, deserialize_with = "deserialize_string_lossy")]
    vod_remarks: String,
    #[serde(default)]
    vod_year: Option<StringOrInt>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_area: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_director: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_actor: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_content: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_play_from: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    vod_play_url: Option<String>,
}

impl CmsJsonVod {
    fn into_summary(self, site_key: &str) -> VodSummary {
        let year = self
            .vod_year
            .map(StringOrInt::into_string)
            .filter(|s| !s.is_empty());
        VodSummary {
            site_key: site_key.to_string(),
            vod_id: self.vod_id.into_string(),
            title: self.vod_name.trim().to_string(),
            poster: self.vod_pic.trim().to_string(),
            remarks: self.vod_remarks.trim().to_string(),
            year,
        }
    }
}

struct ParsedCmsXml {
    categories: Vec<Category>,
    videos: Vec<XmlVideo>,
}

#[derive(Default)]
struct XmlVideo {
    id: String,
    name: String,
    pic: String,
    note: String,
    year: Option<String>,
    area: Option<String>,
    director: Option<String>,
    actor: Option<String>,
    des: Option<String>,
    play_dds: Vec<(String, String)>,
}

impl XmlVideo {
    fn into_summary(self, site_key: &str) -> VodSummary {
        VodSummary {
            site_key: site_key.to_string(),
            vod_id: self.id.trim().to_string(),
            title: self.name.trim().to_string(),
            poster: self.pic.trim().to_string(),
            remarks: self.note.trim().to_string(),
            year: non_empty(self.year.as_deref()),
        }
    }
}

/// Escapes bare `&` outside CDATA sections so messy MacCMS XML feeds with unescaped query
/// strings (`http://host/play?a=1&b=2`) never fail strict XML entity parsing.
fn sanitize_bare_xml_ampersands(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() + 64);
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if xml[i..].starts_with("<![CDATA[") {
            if let Some(end) = xml[i + 9..].find("]]>") {
                let end_idx = i + 9 + end + 3;
                out.push_str(&xml[i..end_idx]);
                i = end_idx;
                continue;
            }
        }
        if bytes[i] == b'&' {
            let rest = &xml[i + 1..];
            let is_entity = rest.starts_with("amp;")
                || rest.starts_with("lt;")
                || rest.starts_with("gt;")
                || rest.starts_with("quot;")
                || rest.starts_with("apos;")
                || (rest.starts_with('#')
                    && rest.find(';').is_some_and(|semi| (2..=8).contains(&semi)));
            if is_entity {
                out.push('&');
            } else {
                out.push_str("&amp;");
            }
            i += 1;
            continue;
        }
        let ch = xml[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_cms_xml_raw(site_key: &str, body: &str) -> Result<ParsedCmsXml, AppError> {
    let sanitized = sanitize_bare_xml_ampersands(body.trim());
    let mut reader = Reader::from_str(&sanitized);
    reader.config_mut().trim_text(false);

    let mut categories = Vec::new();
    let mut videos = Vec::new();

    let mut in_class = false;
    let mut current_ty_id: Option<String> = None;
    let mut current_video: Option<XmlVideo> = None;
    let mut current_tag: Option<String> = None;
    let mut current_dd_flag: Option<String> = None;
    let mut in_des = false;
    let mut text_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if in_des {
                    // Ignore nested HTML tags inside `<des>` (e.g. `<p>`, `<br>`) instead of resetting!
                    continue;
                }
                text_buf.clear();
                match tag.as_str() {
                    "class" => in_class = true,
                    "ty" if in_class => {
                        let mut id = String::new();
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref().eq_ignore_ascii_case(b"id") {
                                id = attr
                                    .unescape_value()
                                    .map(|v| v.into_owned())
                                    .unwrap_or_default();
                            }
                        }
                        current_ty_id = Some(id);
                        current_tag = Some("ty".to_string());
                    }
                    "video" => {
                        current_video = Some(XmlVideo::default());
                    }
                    "dd" if current_video.is_some() => {
                        let mut flag = String::new();
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref().eq_ignore_ascii_case(b"flag") {
                                flag = attr
                                    .unescape_value()
                                    .map(|v| v.into_owned())
                                    .unwrap_or_default();
                            }
                        }
                        current_dd_flag = Some(flag);
                        current_tag = Some("dd".to_string());
                    }
                    "des" if current_video.is_some() => {
                        in_des = true;
                        current_tag = Some("des".to_string());
                    }
                    _ if current_video.is_some() => {
                        current_tag = Some(tag);
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let s = e
                    .unescape()
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(e.as_ref()).into_owned());
                text_buf.push_str(&s);
            }
            Ok(Event::CData(e)) => {
                text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if in_des && tag != "des" {
                    continue;
                }
                let val = text_buf.trim().to_string();
                match tag.as_str() {
                    "class" => in_class = false,
                    "ty" => {
                        if let Some(id) = current_ty_id.take() {
                            if !id.is_empty() && !val.is_empty() {
                                categories.push(Category {
                                    type_id: id,
                                    type_name: val,
                                    filters: Vec::new(),
                                });
                            }
                        }
                        current_tag = None;
                    }
                    "video" => {
                        if let Some(video) = current_video.take() {
                            videos.push(video);
                        }
                        current_tag = None;
                        in_des = false;
                    }
                    "dd" => {
                        if let (Some(video), Some(flag)) =
                            (current_video.as_mut(), current_dd_flag.take())
                        {
                            if !val.is_empty() {
                                video.play_dds.push((flag, val));
                            }
                        }
                        current_tag = None;
                    }
                    "des" => {
                        in_des = false;
                        if let Some(video) = current_video.as_mut() {
                            video.des = non_empty(Some(&val));
                        }
                        current_tag = None;
                    }
                    _ => {
                        if let (Some(video), Some(active_tag)) =
                            (current_video.as_mut(), current_tag.as_deref())
                        {
                            if active_tag == tag {
                                match tag.as_str() {
                                    "id" => video.id = val,
                                    "name" => video.name = val,
                                    "pic" => video.pic = val,
                                    "note" => video.note = val,
                                    "year" => video.year = non_empty(Some(&val)),
                                    "area" => video.area = non_empty(Some(&val)),
                                    "director" => video.director = non_empty(Some(&val)),
                                    "actor" => video.actor = non_empty(Some(&val)),
                                    _ => {}
                                }
                            }
                        }
                        current_tag = None;
                    }
                }
                text_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(AppError::Spider {
                    site_key: site_key.to_string(),
                    message: format!(
                        "Malformed CMS XML at pos {}: {err}",
                        reader.buffer_position()
                    ),
                });
            }
            _ => {}
        }
    }

    Ok(ParsedCmsXml { categories, videos })
}
