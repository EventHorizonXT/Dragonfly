//! Native Rust implementations of mainstream TVBox built-in `type: 3` spiders
//! (zero JVM / Android DEX JAR required) plus JSON parser (`parses`) resolution:
//!
//! - [`DoubanSpider`] (`csp_Douban`, `csp_DouDou`, `csp_DouDouGuard`, `csp_NewDouBanGuard`)
//! - [`AppYsV2Spider`] (`csp_AppYsV2`, `csp_AppYs`)
//! - [`AppGetSpider`] (`csp_AppGet`, `csp_AppQi`, `csp_AppRJ`, `csp_AppFox`, `csp_AppV3`)
//! - [`XbpqSpider`] (`csp_XBPQ`) — with `二次截取`, `||`/`[替换]`/`[不包含]`, AJAX search, GBK, `player_aaaa` play sniffing
//! - [`XyqHikerSpider`] (`csp_XYQHiker`, `csp_XYQ`) — dedicated Jsoup/CSS engine
//! - [`BiliSpider`] (`csp_Bili`, `csp_BiliGuard`, `csp_BiliYs`) — powers TVBox Bilibili collections
//! - [`AlistSpider`] (`csp_Alist`, `csp_AList`, `csp_AlistGuard`) — with nested dirs, search & token/password
//! - [`resolve_play_via_parses`] for TVBox `parses` (`type = 1` JSON parsers)

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use core_model::{
    AppError, Category, Episode, ParseConfig, PlaySource, PlayableStream, SiteConfig, VodDetail,
    VodSummary,
};
use serde::Deserialize;
use tracing::{debug, warn};
use url::Url;

use crate::cms::{format_err_chain, is_tls_error_msg, parse_play_sources};
use crate::js::crypto::{
    aes_decrypt_bytes, base64_decode_bytes, decode_response_bytes, url_decode,
};
use crate::js::html::{pd, pdfa, pdfh};
use crate::netdisk::global_cloud_credentials;
use crate::SpiderEngine;

const TVBOX_UA: &str = "okhttp/3.15";
const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";

/// Recognizes native Rust-supported built-in TVBox `csp_*` spider kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCspKind {
    Douban,
    AppYsV2,
    AppGet,
    Xbpq,
    XyqHiker,
    Bili,
    Alist,
    WebDav,
}

/// Classifies a `type = 3` `csp_*` site `api` string into a supported native Rust spider.
/// Strictly requires `api` to begin with `csp_` so remote JS URLs containing words like
/// `douban` or `alist` are never hijacked away from QuickJS!
pub fn detect_native_csp(site: &SiteConfig) -> Option<NativeCspKind> {
    let lower = site.api.trim().to_ascii_lowercase();
    if !lower.starts_with("csp_") {
        return None;
    }
    if lower.contains("douban") || lower.contains("doudou") {
        return Some(NativeCspKind::Douban);
    }
    if lower == "csp_appysv2" || lower == "csp_appys" || lower.contains("appysv2") {
        if extract_ext_url(site).is_some() {
            return Some(NativeCspKind::AppYsV2);
        }
        return None;
    }
    if lower.starts_with("csp_appget")
        || lower.starts_with("csp_appqi")
        || lower.starts_with("csp_apprj")
        || lower.starts_with("csp_appfox")
        || lower.starts_with("csp_appv3")
    {
        if site.ext.is_some() {
            return Some(NativeCspKind::AppGet);
        }
        return None;
    }
    if lower == "csp_xyqhiker" || lower == "csp_xyq" || lower.starts_with("csp_xyq") {
        if site.ext.is_some() {
            return Some(NativeCspKind::XyqHiker);
        }
        return None;
    }
    if lower == "csp_xbpq" || lower.starts_with("csp_xbpq") {
        if site.ext.is_some() {
            return Some(NativeCspKind::Xbpq);
        }
        return None;
    }
    if lower == "csp_bili"
        || lower == "csp_biliguard"
        || lower == "csp_biliys"
        || lower.starts_with("csp_bili")
    {
        return Some(NativeCspKind::Bili);
    }
    if lower == "csp_alist" || lower.starts_with("csp_alist") {
        if site.ext.is_some() {
            return Some(NativeCspKind::Alist);
        }
        return None;
    }
    if lower == "csp_webdav" || lower.starts_with("csp_webdav") {
        if site.ext.is_some() {
            return Some(NativeCspKind::WebDav);
        }
        return None;
    }
    None
}

fn extract_ext_url(site: &SiteConfig) -> Option<String> {
    match &site.ext {
        Some(serde_json::Value::String(s)) => {
            let t = s.trim();
            if t.starts_with("http://") || t.starts_with("https://") {
                Some(t.to_string())
            } else {
                None
            }
        }
        Some(serde_json::Value::Object(map)) => map
            .get("url")
            .or_else(|| map.get("api"))
            .or_else(|| map.get("host"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(ToOwned::to_owned),
        _ => None,
    }
}

fn build_clients(
    is_local: bool,
    timeout: Duration,
    ua: &str,
) -> Result<(reqwest::Client, Option<reqwest::Client>), AppError> {
    let mut b = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(ua);
    if is_local {
        b = b.no_proxy();
    }
    let client = b
        .build()
        .map_err(|e| AppError::Network(format!("HTTP client build failed: {e}")))?;
    let insecure = if !is_local {
        reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .danger_accept_invalid_certs(true)
            .user_agent(ua)
            .build()
            .ok()
    } else {
        None
    };
    Ok((client, insecure))
}

async fn get_text_resilient(
    client: &reqwest::Client,
    insecure: Option<&reqwest::Client>,
    url: &str,
    headers: &HashMap<String, String>,
) -> Result<String, AppError> {
    get_text_with_encoding(client, insecure, url, headers, None).await
}

async fn get_text_with_encoding(
    client: &reqwest::Client,
    insecure: Option<&reqwest::Client>,
    url: &str,
    headers: &HashMap<String, String>,
    explicit_encoding: Option<&str>,
) -> Result<String, AppError> {
    let (rewritten_url, orig_host) = core_model::hosts::resolve_host_override(url);
    let send = |c: &reqwest::Client| {
        let mut req = c.get(&rewritten_url);
        if let Some(ref h) = orig_host {
            req = req.header("Host", h);
        }
        for (k, v) in headers {
            req = req.header(k, v);
        }
        async move {
            let resp = req.send().await.map_err(|e| {
                AppError::Network(format!("Request to {url} failed: {}", format_err_chain(&e)))
            })?;
            if !resp.status().is_success() {
                return Err(AppError::Network(format!(
                    "HTTP {} for {url}",
                    resp.status()
                )));
            }
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let bytes = resp.bytes().await.map_err(|e| {
                AppError::Network(format!(
                    "Read body from {url} failed: {}",
                    format_err_chain(&e)
                ))
            })?;
            Ok(decode_response_bytes(
                &bytes,
                explicit_encoding,
                ct.as_deref(),
            ))
        }
    };

    match send(client).await {
        Ok(text) => Ok(text),
        Err(first_err) => {
            if is_tls_error_msg(&first_err.to_string()) {
                if let Some(ins) = insecure {
                    if let Ok(text) = send(ins).await {
                        return Ok(text);
                    }
                }
            }
            Err(first_err)
        }
    }
}

async fn post_form_resilient(
    client: &reqwest::Client,
    insecure: Option<&reqwest::Client>,
    url: &str,
    body: &str,
    headers: &HashMap<String, String>,
    explicit_encoding: Option<&str>,
) -> Result<String, AppError> {
    let (rewritten_url, orig_host) = core_model::hosts::resolve_host_override(url);
    let send = |c: &reqwest::Client| {
        let mut req = c
            .post(&rewritten_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.to_string());
        if let Some(ref h) = orig_host {
            req = req.header("Host", h);
        }
        for (k, v) in headers {
            req = req.header(k, v);
        }
        async move {
            let resp = req.send().await.map_err(|e| {
                AppError::Network(format!("POST {url} failed: {}", format_err_chain(&e)))
            })?;
            if !resp.status().is_success() {
                return Err(AppError::Network(format!(
                    "HTTP {} for {url}",
                    resp.status()
                )));
            }
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| AppError::Network(format!("Read POST body failed: {e}")))?;
            Ok(decode_response_bytes(
                &bytes,
                explicit_encoding,
                ct.as_deref(),
            ))
        }
    };

    match send(client).await {
        Ok(text) => Ok(text),
        Err(first_err) => {
            if is_tls_error_msg(&first_err.to_string()) {
                if let Some(ins) = insecure {
                    if let Ok(text) = send(ins).await {
                        return Ok(text);
                    }
                }
            }
            Err(first_err)
        }
    }
}

fn is_loopback(u: &str) -> bool {
    Url::parse(u)
        .ok()
        .and_then(|p| p.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1")
}

// =============================================================================
// 1. DoubanSpider (`csp_Douban`, `csp_DouDouGuard`, `csp_NewDouBanGuard`)
// =============================================================================

const DOUBAN_SEP: char = '\u{001F}';

/// Native Douban Hot Movies / TV / Variety / Anime browser with Rexxar fallback and safe vod_id encoding.
#[derive(Clone)]
pub struct DoubanSpider {
    site: SiteConfig,
    api_base: String,
    client: reqwest::Client,
    insecure: Option<reqwest::Client>,
}

impl DoubanSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let api_base = extract_ext_url(&site)
            .filter(|u| u.contains("127.0.0.1") || u.contains("localhost") || u.contains("douban"))
            .unwrap_or_else(|| "https://movie.douban.com".to_string());
        let (client, insecure) = build_clients(is_loopback(&api_base), timeout, BROWSER_UA)?;
        Ok(Self {
            site,
            api_base: api_base.trim_end_matches('/').to_string(),
            client,
            insecure,
        })
    }

    fn categories() -> Vec<Category> {
        vec![
            ("movie|热门", "热门电影"),
            ("tv|热门", "热门剧集"),
            ("tv|综艺", "热门综艺"),
            ("tv|日本动画", "热门动漫"),
            ("movie|豆瓣高分", "豆瓣高分"),
            ("movie|华语", "华语电影"),
            ("tv|美剧", "热门美剧"),
            ("tv|韩剧", "热门韩剧"),
        ]
        .into_iter()
        .map(|(id, name)| Category {
            type_id: id.to_string(),
            type_name: name.to_string(),
            filters: Vec::new(),
        })
        .collect()
    }

    async fn fetch_subjects(&self, tid: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let (kind, tag) = tid.split_once('|').unwrap_or(("movie", "热门"));
        let start = (page.max(1) - 1) * 20;
        let encoded_tag = url::form_urlencoded::byte_serialize(tag.as_bytes()).collect::<String>();
        let url = format!(
            "{}/j/search_subjects?type={kind}&tag={encoded_tag}&sort=recommend&page_limit=20&page_start={start}",
            self.api_base
        );
        let mut headers = HashMap::new();
        headers.insert(
            "Referer".to_string(),
            "https://movie.douban.com/".to_string(),
        );
        headers.insert("Accept".to_string(), "application/json".to_string());

        match get_text_resilient(&self.client, self.insecure.as_ref(), &url, &headers).await {
            Ok(body) => {
                if let Ok(parsed) = serde_json::from_str::<DoubanSubjectsResponse>(&body) {
                    if !parsed.subjects.is_empty() {
                        return Ok(self.map_subjects(parsed.subjects));
                    }
                }
            }
            Err(primary_err) => {
                // If custom local test base failed, propagate error directly
                if is_loopback(&self.api_base) {
                    return Err(primary_err);
                }
                debug!(target: "core_spider", error = %primary_err, "Douban primary API failed; trying Rexxar fallback");
            }
        }

        // Fallback: Douban Mobile Rexxar collection API (works even when web `search_subjects` rate-limits!)
        let collection = match (kind, tag) {
            ("movie", "豆瓣高分") => "movie_top250",
            ("movie", _) => "movie_showing",
            ("tv", "综艺") => "tv_variety_show",
            ("tv", "日本动画") => "tv_animation",
            ("tv", "美剧") => "tv_american",
            ("tv", "韩剧") => "tv_korean",
            _ => "tv_hot",
        };
        let rexxar_url = format!(
            "https://m.douban.com/rexxar/api/v2/subject_collection/{collection}/items?start={start}&count=20"
        );
        let mut rx_headers = HashMap::new();
        rx_headers.insert(
            "Referer".to_string(),
            format!("https://m.douban.com/subject_collection/{collection}/"),
        );
        rx_headers.insert("User-Agent".to_string(), MOBILE_UA.to_string());
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &rexxar_url,
            &rx_headers,
        )
        .await?;
        let val: serde_json::Value = serde_json::from_str(&body).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("豆瓣 Rexxar 片单解析失败: {e}"),
        })?;
        let arr = val
            .get("subject_collection_items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let subjects: Vec<DoubanSubject> = arr
            .into_iter()
            .filter_map(|it| {
                let id = value_to_string(it.get("id"))?;
                let title = value_to_string(it.get("title"))?;
                let rate = it
                    .get("rating")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_f64())
                    .filter(|&v| v > 0.0)
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_default();
                let cover = it
                    .get("cover")
                    .and_then(|c| c.get("url"))
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        it.get("pic")
                            .and_then(|p| p.get("normal"))
                            .and_then(|v| v.as_str())
                    })
                    .unwrap_or("")
                    .to_string();
                let episodes_info = value_to_string(it.get("episodes_info")).unwrap_or_default();
                Some(DoubanSubject {
                    id,
                    title,
                    rate,
                    cover,
                    episodes_info,
                })
            })
            .collect();
        Ok(self.map_subjects(subjects))
    }

    fn map_subjects(&self, subjects: Vec<DoubanSubject>) -> Vec<VodSummary> {
        subjects
            .into_iter()
            .filter(|s| !s.title.trim().is_empty())
            .map(|s| {
                let remarks = if !s.rate.trim().is_empty() {
                    format!("豆瓣 {}", s.rate.trim())
                } else if !s.episodes_info.trim().is_empty() {
                    s.episodes_info.trim().to_string()
                } else {
                    "豆瓣推荐".to_string()
                };
                // Use ASCII Unit Separator (0x1F) so titles containing `:` (e.g. `碟中谍7：致命清算`) never break!
                let vod_id = format!(
                    "douban{DOUBAN_SEP}{}{DOUBAN_SEP}{}{DOUBAN_SEP}{}{DOUBAN_SEP}{}",
                    s.id.trim(),
                    s.title.trim(),
                    s.rate.trim(),
                    s.cover.trim()
                );
                VodSummary {
                    vod_id,
                    title: s.title.trim().to_string(),
                    poster: s.cover.trim().to_string(),
                    remarks,
                    year: None,
                    site_key: self.site.key.clone(),
                }
            })
            .collect()
    }
}

#[derive(Debug, Deserialize)]
struct DoubanSubjectsResponse {
    #[serde(default)]
    subjects: Vec<DoubanSubject>,
}

#[derive(Debug, Deserialize)]
struct DoubanSubject {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    rate: String,
    #[serde(default)]
    cover: String,
    #[serde(default)]
    episodes_info: String,
}

#[async_trait]
impl SpiderEngine for DoubanSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let cats = Self::categories();
        let items = self.fetch_subjects("movie|热门", 1).await?;
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        self.fetch_subjects(tid, page).await
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let (title, rate, cover) = if vod_id.contains(DOUBAN_SEP) {
            let parts: Vec<&str> = vod_id.split(DOUBAN_SEP).collect();
            (
                parts.get(2).copied().unwrap_or(vod_id).to_string(),
                parts.get(3).copied().unwrap_or(""),
                parts.get(4).copied().unwrap_or("").to_string(),
            )
        } else {
            let parts: Vec<&str> = vod_id.splitn(4, ':').collect();
            if parts.len() >= 3 && parts[0] == "douban" {
                (
                    parts[2].to_string(),
                    parts.get(3).copied().unwrap_or(""),
                    String::new(),
                )
            } else {
                (vod_id.to_string(), "", String::new())
            }
        };
        let remarks = if !rate.is_empty() {
            format!("豆瓣 {rate}")
        } else {
            "豆瓣片单".to_string()
        };
        Ok(VodDetail {
            summary: VodSummary {
                vod_id: vod_id.to_string(),
                title,
                poster: cover,
                remarks,
                year: None,
                site_key: self.site.key.clone(),
            },
            director: None,
            actors: None,
            area: None,
            content: Some(
                "豆瓣片单仅提供热门榜单与评分信息，请点击「换源搜片」一键检索可播站源。"
                    .to_string(),
            ),
            play_sources: Vec::new(),
        })
    }

    async fn search(&self, _keyword: &str, _page: u32) -> Result<Vec<VodSummary>, AppError> {
        Ok(Vec::new())
    }

    async fn resolve_play_url(&self, _flag: &str, _url: &str) -> Result<PlayableStream, AppError> {
        Err(AppError::Spider {
            site_key: self.site.key.clone(),
            message: "豆瓣片单不包含直链，请点击「换源搜片」选择可播站点".into(),
        })
    }
}

// =============================================================================
// 2. AppYsV2Spider (`csp_AppYsV2` / `csp_AppYs`)
// =============================================================================

/// Native Rust client for TVBox `csp_AppYsV2` JSON APIs:
/// Supports both classic `/nav` + `/video` + `/video_detail` + `/search` AND `/api.php/v1.vod` paths,
/// `data.list` envelopes, and per-player `parse_api` resolution!
#[derive(Clone)]
pub struct AppYsV2Spider {
    site: SiteConfig,
    api_base: String,
    is_v1_vod: bool,
    client: reqwest::Client,
    insecure: Option<reqwest::Client>,
}

impl AppYsV2Spider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let api_base = extract_ext_url(&site).ok_or_else(|| AppError::Spider {
            site_key: site.key.clone(),
            message: "AppYsV2 站点缺少有效的 ext 接口地址".into(),
        })?;
        let clean = api_base.trim_end_matches('/').to_string();
        let is_v1_vod = clean.to_ascii_lowercase().contains("v1.vod")
            || clean.to_ascii_lowercase().contains("xgapp.php");
        let (client, insecure) = build_clients(is_loopback(&clean), timeout, TVBOX_UA)?;
        Ok(Self {
            site,
            api_base: clean,
            is_v1_vod,
            client,
            insecure,
        })
    }

    fn endpoint(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.api_base)
    }

    fn parse_vod_list(&self, val: &serde_json::Value) -> Vec<VodSummary> {
        let arr = val
            .get("list")
            .and_then(|v| v.as_array())
            .or_else(|| {
                val.get("data")
                    .and_then(|d| d.get("list").and_then(|v| v.as_array()))
            })
            .or_else(|| val.get("data").and_then(|v| v.as_array()))
            .cloned()
            .unwrap_or_default();
        arr.into_iter()
            .filter_map(|item| {
                let obj = item.as_object()?;
                let id = value_to_string(obj.get("vod_id").or_else(|| obj.get("id")))?;
                let title = value_to_string(obj.get("vod_name").or_else(|| obj.get("name")))?;
                let poster = value_to_string(obj.get("vod_pic").or_else(|| obj.get("pic")))
                    .unwrap_or_default();
                let remarks =
                    value_to_string(obj.get("vod_remarks").or_else(|| obj.get("remarks")))
                        .unwrap_or_default();
                let year = value_to_string(obj.get("vod_year").or_else(|| obj.get("year")));
                Some(VodSummary {
                    vod_id: id,
                    title,
                    poster,
                    remarks,
                    year,
                    site_key: self.site.key.clone(),
                })
            })
            .collect()
    }
}

#[async_trait]
impl SpiderEngine for AppYsV2Spider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let url = if self.is_v1_vod {
            self.endpoint("types")
        } else {
            self.endpoint("nav")
        };
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &self.site.headers,
        )
        .await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 nav 解析失败: {e}"),
            })?;

        let arr = val
            .get("list")
            .and_then(|v| v.as_array())
            .or_else(|| {
                val.get("data").and_then(|d| {
                    d.get("typelist")
                        .or_else(|| d.get("list"))
                        .and_then(|v| v.as_array())
                })
            })
            .or_else(|| val.get("data").and_then(|v| v.as_array()));

        let cats: Vec<Category> = arr
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let obj = c.as_object()?;
                let id = value_to_string(obj.get("type_id").or_else(|| obj.get("id")))?;
                let name = value_to_string(obj.get("type_name").or_else(|| obj.get("name")))?;
                Some(Category {
                    type_id: id,
                    type_name: name,
                    filters: Vec::new(),
                })
            })
            .collect();

        let items = if let Some(first) = cats.first() {
            self.category(&first.type_id, 1, &HashMap::new())
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let url = if self.is_v1_vod {
            format!("{}?type={tid}&page={}&limit=20", self.api_base, page.max(1))
        } else {
            format!("{}?tid={tid}&pg={}", self.endpoint("video"), page.max(1))
        };
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &self.site.headers,
        )
        .await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 video 解析失败: {e}"),
            })?;
        Ok(self.parse_vod_list(&val))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let url = if self.is_v1_vod {
            format!("{}?vod_id={vod_id}", self.endpoint("detail"))
        } else {
            format!("{}?id={vod_id}", self.endpoint("video_detail"))
        };
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &self.site.headers,
        )
        .await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 detail 解析失败: {e}"),
            })?;
        let data = val.get("data").unwrap_or(&val);
        let obj = data.as_object().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "AppYsV2 detail 响应为空".into(),
        })?;

        let summary = VodSummary {
            vod_id: value_to_string(obj.get("vod_id").or_else(|| obj.get("id")))
                .unwrap_or_else(|| vod_id.to_string()),
            title: value_to_string(obj.get("vod_name").or_else(|| obj.get("name")))
                .unwrap_or_default(),
            poster: value_to_string(obj.get("vod_pic").or_else(|| obj.get("pic")))
                .unwrap_or_default(),
            remarks: value_to_string(obj.get("vod_remarks").or_else(|| obj.get("remarks")))
                .unwrap_or_default(),
            year: value_to_string(obj.get("vod_year").or_else(|| obj.get("year"))),
            site_key: self.site.key.clone(),
        };

        let mut play_sources = Vec::new();
        if let Some(arr) = obj.get("vod_url_with_player").and_then(|v| v.as_array()) {
            for src in arr {
                let flag = src
                    .get("name")
                    .or_else(|| src.get("code"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("默认线路")
                    .trim()
                    .to_string();
                let raw_url = src.get("url").and_then(|v| v.as_str()).unwrap_or("");
                let parse_api = src
                    .get("parse_api")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                    .unwrap_or("");
                let mut parsed = parse_play_sources(&flag, raw_url);
                if !parse_api.is_empty() {
                    for ps in &mut parsed {
                        for ep in &mut ps.episodes {
                            if !looks_like_direct_stream(&ep.url) {
                                ep.url = format!("appys_parse::{parse_api}||{}", ep.url);
                            }
                        }
                    }
                }
                play_sources.append(&mut parsed);
            }
        }
        if play_sources.is_empty() {
            let from = value_to_string(obj.get("vod_play_from")).unwrap_or_default();
            let urls = value_to_string(obj.get("vod_play_url")).unwrap_or_default();
            play_sources = parse_play_sources(&from, &urls);
        }

        Ok(VodDetail {
            summary,
            director: value_to_string(obj.get("vod_director")),
            actors: value_to_string(obj.get("vod_actor")),
            area: value_to_string(obj.get("vod_area")),
            content: value_to_string(obj.get("vod_content").or_else(|| obj.get("vod_blurb"))),
            play_sources,
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let encoded = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect::<String>();
        let url = if self.is_v1_vod {
            format!(
                "{}?wd={encoded}&page={}&limit=20",
                self.api_base,
                page.max(1)
            )
        } else {
            format!(
                "{}?text={encoded}&pg={}",
                self.endpoint("search"),
                page.max(1)
            )
        };
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &self.site.headers,
        )
        .await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 search 解析失败: {e}"),
            })?;
        Ok(self.parse_vod_list(&val))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if let Some(rest) = trimmed.strip_prefix("appys_parse::") {
            if let Some((parse_api, raw_ep)) = rest.split_once("||") {
                let p_cfg = ParseConfig {
                    name: self.site.name.clone(),
                    parse_type: 1,
                    url: parse_api.to_string(),
                    ext: None,
                };
                if let Some(resolved) =
                    resolve_play_via_parses_forced(&[p_cfg], raw_ep, Duration::from_secs(8)).await
                {
                    return Ok(resolved);
                }
                return Ok(PlayableStream {
                    url: raw_ep.to_string(),
                    headers: self.site.headers.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: false,
                });
            }
        }
        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: self.site.headers.clone(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 3. AppGetSpider (`csp_AppGet`, `csp_AppQi`, `csp_AppRJ`, `csp_AppFox`, `csp_AppV3`)
// =============================================================================

/// Native Rust engine for modern HTTP-AES TVBox App APIs (`AppGet` / `AppQi` / `AppRJ` / `AppFox`).
#[derive(Clone)]
pub struct AppGetSpider {
    site: SiteConfig,
    base_url: String,
    data_key: String,
    data_iv: String,
    api_prefix: String,
    client: reqwest::Client,
    insecure: Option<reqwest::Client>,
}

impl AppGetSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let mut base_url = String::new();
        let mut data_key = String::new();
        let mut data_iv = String::new();
        let mut api_prefix = "/api.php/getappapi".to_string();

        match &site.ext {
            Some(serde_json::Value::Object(map)) => {
                base_url = map
                    .get("url")
                    .or_else(|| map.get("host"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches('/')
                    .to_string();
                data_key = map
                    .get("dataKey")
                    .or_else(|| map.get("key"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                data_iv = map
                    .get("dataIv")
                    .or_else(|| map.get("iv"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&data_key)
                    .trim()
                    .to_string();
                if let Some(p) = map.get("api").and_then(|v| v.as_str()) {
                    if !p.trim().is_empty() {
                        api_prefix = p.trim().to_string();
                    }
                }
            }
            Some(serde_json::Value::String(s)) => {
                if let Ok(serde_json::Value::Object(map)) =
                    serde_json::from_str::<serde_json::Value>(s)
                {
                    base_url = map
                        .get("url")
                        .or_else(|| map.get("host"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches('/')
                        .to_string();
                    data_key = map
                        .get("dataKey")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    data_iv = map
                        .get("dataIv")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&data_key)
                        .trim()
                        .to_string();
                } else if s.trim().starts_with("http") {
                    base_url = s.trim().trim_end_matches('/').to_string();
                }
            }
            _ => {}
        }

        if base_url.is_empty() {
            return Err(AppError::Spider {
                site_key: site.key.clone(),
                message: "AppGet 站点缺少 url 配置".into(),
            });
        }
        let (client, insecure) = build_clients(is_loopback(&base_url), timeout, TVBOX_UA)?;
        Ok(Self {
            site,
            base_url,
            data_key,
            data_iv,
            api_prefix,
            client,
            insecure,
        })
    }

    fn decrypt_envelope(&self, raw_body: &str) -> Result<serde_json::Value, AppError> {
        let root: serde_json::Value =
            serde_json::from_str(trim_json(raw_body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppGet JSON 解析失败: {e}"),
            })?;
        if let Some(enc_str) = root.get("data").and_then(|v| v.as_str()) {
            if !self.data_key.is_empty() {
                if let Ok(cipher) = base64_decode_bytes(enc_str) {
                    let iv = if self.data_iv.is_empty() {
                        self.data_key.as_bytes()
                    } else {
                        self.data_iv.as_bytes()
                    };
                    if let Ok(plain) =
                        aes_decrypt_bytes(&cipher, self.data_key.as_bytes(), iv, "CBC", "Pkcs7")
                    {
                        if let Ok(text) = String::from_utf8(plain) {
                            if let Ok(val) =
                                serde_json::from_str::<serde_json::Value>(trim_json(&text))
                            {
                                return Ok(val);
                            }
                        }
                    }
                }
            }
        }
        Ok(root.get("data").cloned().unwrap_or(root))
    }

    fn endpoint(&self, action: &str) -> String {
        if self.base_url.contains("api.php") {
            format!("{}/{action}", self.base_url)
        } else {
            format!("{}{}/{action}", self.base_url, self.api_prefix)
        }
    }

    fn parse_list(&self, val: &serde_json::Value) -> Vec<VodSummary> {
        let arr = val
            .get("recommend_list")
            .or_else(|| val.get("list"))
            .or_else(|| val.get("search_list"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        arr.into_iter()
            .filter_map(|it| {
                let obj = it.as_object()?;
                let id = value_to_string(obj.get("vod_id").or_else(|| obj.get("id")))?;
                let title = value_to_string(obj.get("vod_name").or_else(|| obj.get("name")))?;
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id: id,
                    title,
                    poster: value_to_string(obj.get("vod_pic")).unwrap_or_default(),
                    remarks: value_to_string(obj.get("vod_remarks")).unwrap_or_default(),
                    year: value_to_string(obj.get("vod_year")),
                })
            })
            .collect()
    }
}

#[async_trait]
impl SpiderEngine for AppGetSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let url = self.endpoint("initV119");
        let body = get_text_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &self.site.headers,
        )
        .await?;
        let data = self.decrypt_envelope(&body)?;
        let cats: Vec<Category> = data
            .get("type_list")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let id = value_to_string(c.get("type_id"))?;
                let name = value_to_string(c.get("type_name"))?;
                Some(Category {
                    type_id: id,
                    type_name: name,
                    filters: Vec::new(),
                })
            })
            .collect();
        let items = self.parse_list(&data);
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let url = self.endpoint("typeFilterVodList");
        let form = format!(
            "type_id={tid}&page={}&class=&area=&year=&lang=&sort=",
            page.max(1)
        );
        let body = post_form_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &form,
            &self.site.headers,
            None,
        )
        .await?;
        let data = self.decrypt_envelope(&body)?;
        Ok(self.parse_list(&data))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let url = self.endpoint("vodDetail");
        let form = format!("vod_id={vod_id}");
        let body = post_form_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &form,
            &self.site.headers,
            None,
        )
        .await?;
        let data = self.decrypt_envelope(&body)?;
        let vod = data.get("vod").unwrap_or(&data);
        let summary = VodSummary {
            site_key: self.site.key.clone(),
            vod_id: value_to_string(vod.get("vod_id")).unwrap_or_else(|| vod_id.to_string()),
            title: value_to_string(vod.get("vod_name")).unwrap_or_default(),
            poster: value_to_string(vod.get("vod_pic")).unwrap_or_default(),
            remarks: value_to_string(vod.get("vod_remarks")).unwrap_or_default(),
            year: value_to_string(vod.get("vod_year")),
        };
        let mut play_sources = Vec::new();
        if let Some(arr) = data.get("vod_play_list").and_then(|v| v.as_array()) {
            for pl in arr {
                let flag = pl
                    .get("player_info")
                    .and_then(|p| p.get("show").or_else(|| p.get("from")))
                    .and_then(|v| v.as_str())
                    .unwrap_or("默认线路")
                    .to_string();
                let parse_api = pl
                    .get("player_info")
                    .and_then(|p| p.get("parse"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let eps: Vec<Episode> = pl
                    .get("urls")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|u| {
                        let name = value_to_string(u.get("name"))?;
                        let ep_u = value_to_string(u.get("url"))?;
                        let full = if !parse_api.is_empty() && !looks_like_direct_stream(&ep_u) {
                            format!("appys_parse::{parse_api}||{ep_u}")
                        } else {
                            ep_u
                        };
                        Some(Episode { name, url: full })
                    })
                    .collect();
                if !eps.is_empty() {
                    play_sources.push(PlaySource {
                        flag,
                        episodes: eps,
                    });
                }
            }
        }
        Ok(VodDetail {
            summary,
            director: value_to_string(vod.get("vod_director")),
            actors: value_to_string(vod.get("vod_actor")),
            area: value_to_string(vod.get("vod_area")),
            content: value_to_string(vod.get("vod_content")),
            play_sources,
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let url = self.endpoint("searchList");
        let enc: String = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect();
        let form = format!("keywords={enc}&type_id=0&page={}", page.max(1));
        let body = post_form_resilient(
            &self.client,
            self.insecure.as_ref(),
            &url,
            &form,
            &self.site.headers,
            None,
        )
        .await?;
        let data = self.decrypt_envelope(&body)?;
        Ok(self.parse_list(&data))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if let Some(rest) = trimmed.strip_prefix("appys_parse::") {
            if let Some((parse_api, raw_ep)) = rest.split_once("||") {
                let p_cfg = ParseConfig {
                    name: self.site.name.clone(),
                    parse_type: 1,
                    url: parse_api.to_string(),
                    ext: None,
                };
                if let Some(resolved) =
                    resolve_play_via_parses_forced(&[p_cfg], raw_ep, Duration::from_secs(8)).await
                {
                    return Ok(resolved);
                }
                return Ok(PlayableStream {
                    url: raw_ep.to_string(),
                    headers: self.site.headers.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: false,
                });
            }
        }
        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: self.site.headers.clone(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 4. XbpqSpider (`csp_XBPQ`) — Full Native Engine + `player_aaaa` Play Sniffer
// =============================================================================

/// Native declarative HTML-scraping engine for TVBox `csp_XBPQ` JSON rules:
/// Supports `二次截取`, default selectors, `||`/`+`/`[替换]`/`[不包含]`/`[包含]`,
/// dynamic `分类数组`, `[firstPage]`, `$`-delimited `请求头`, GBK encoding,
/// `搜索模式: 1` (AJAX JSON suggest), `;post` search, and `var player_aaaa` (`encrypt=0/1/2`) playback extraction!
#[derive(Clone)]
pub struct XbpqSpider {
    site: SiteConfig,
    timeout: Duration,
}

#[derive(Debug, Default, Clone)]
struct XbpqRule {
    home_url: String,
    cat_names_urls: String,
    cat_array: String,
    cat_title: String,
    cat_id: String,
    cat_url_tpl: String,
    search_url_tpl: String,
    search_mode: String,
    search_array: String,
    search_title: String,
    search_pic: String,
    search_remarks: String,
    search_link: String,
    pre_slice: String,
    item_array: String,
    item_title: String,
    item_pic: String,
    item_remarks: String,
    item_link: String,
    link_prefix: String,
    link_suffix: String,
    line_slice: String,
    line_array: String,
    line_title: String,
    play_slice: String,
    play_array: String,
    play_list: String,
    play_prefix: String,
    play_suffix: String,
    jump_play_rule: String,
    synopsis: String,
    director: String,
    actors: String,
    encoding: Option<String>,
    headers: HashMap<String, String>,
}

impl XbpqSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        Ok(Self { site, timeout })
    }

    async fn load_rule(&self) -> Result<XbpqRule, AppError> {
        let val = load_json_ext(&self.site, self.timeout, "XBPQ").await?;
        let obj = val.as_object().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "XBPQ 规则必须为 JSON 对象".into(),
        })?;
        let get = |keys: &[&str]| -> String {
            for k in keys {
                if let Some(v) = obj.get(*k) {
                    if let Some(s) = v.as_str() {
                        if !s.trim().is_empty() {
                            return s.trim().to_string();
                        }
                    } else if let Some(n) = v.as_i64() {
                        return n.to_string();
                    }
                }
            }
            String::new()
        };

        let headers = parse_xbpq_headers(&get(&["请求头"]), &self.site.headers);
        let enc_raw = get(&["编码"]);
        let encoding = (!enc_raw.is_empty()).then_some(enc_raw);

        Ok(XbpqRule {
            home_url: get(&["主页url", "首页推荐链接", "host"]),
            cat_names_urls: get(&["分类"]),
            cat_array: get(&["分类数组"]),
            cat_title: get(&["分类标题"]),
            cat_id: get(&["分类ID", "分类id"]),
            cat_url_tpl: get(&["分类url"]),
            search_url_tpl: get(&["搜索url"]),
            search_mode: get(&["搜索模式"]),
            search_array: get(&["搜索数组"]),
            search_title: get(&["搜索标题"]),
            search_pic: get(&["搜索图片"]),
            search_remarks: get(&["搜索副标题"]),
            search_link: get(&["搜索链接"]),
            pre_slice: get(&["二次截取"]),
            item_array: get(&["数组"]),
            item_title: {
                let s = get(&["标题"]);
                if s.is_empty() {
                    "title=\"&&\"".to_string()
                } else {
                    s
                }
            },
            item_pic: {
                let s = get(&["图片"]);
                if s.is_empty() {
                    "data-original=\"&&\"||data-src=\"&&\"||src=\"&&\"".to_string()
                } else {
                    s
                }
            },
            item_remarks: get(&["副标题"]),
            item_link: {
                let s = get(&["链接"]);
                if s.is_empty() {
                    "href=\"&&\"".to_string()
                } else {
                    s
                }
            },
            link_prefix: get(&["链接前缀"]),
            link_suffix: get(&["链接后缀"]),
            line_slice: get(&["线路二次截取"]),
            line_array: get(&["线路数组"]),
            line_title: get(&["线路标题"]),
            play_slice: get(&["播放二次截取"]),
            play_array: get(&["播放数组"]),
            play_list: get(&["播放列表"]),
            play_prefix: get(&["播放链接前缀"]),
            play_suffix: get(&["播放链接后缀"]),
            jump_play_rule: get(&["跳转播放链接"]),
            synopsis: get(&["简介"]),
            director: get(&["导演"]),
            actors: get(&["主演"]),
            encoding,
            headers,
        })
    }

    fn parse_items(
        &self,
        rule: &XbpqRule,
        html: &str,
        base_url: &str,
        is_search: bool,
    ) -> Vec<VodSummary> {
        let scoped = if !is_search && !rule.pre_slice.is_empty() {
            extract_xbpq_value(html, &rule.pre_slice).unwrap_or_else(|| html.to_string())
        } else {
            html.to_string()
        };
        let arr_rule = if is_search && !rule.search_array.is_empty() {
            &rule.search_array
        } else if !rule.item_array.is_empty() {
            &rule.item_array
        } else {
            "<li&&</li>"
        };
        let title_rule = if is_search && !rule.search_title.is_empty() {
            &rule.search_title
        } else {
            &rule.item_title
        };
        let pic_rule = if is_search && !rule.search_pic.is_empty() {
            &rule.search_pic
        } else {
            &rule.item_pic
        };
        let rem_rule = if is_search && !rule.search_remarks.is_empty() {
            &rule.search_remarks
        } else {
            &rule.item_remarks
        };
        let link_rule = if is_search && !rule.search_link.is_empty() {
            &rule.search_link
        } else {
            &rule.item_link
        };

        let blocks = extract_xbpq_array(&scoped, arr_rule);
        let mut out = Vec::new();
        for block in blocks {
            let title = extract_xbpq_value(&block, title_rule)
                .map(|s| strip_tags(&s))
                .unwrap_or_default();
            let raw_link = extract_xbpq_value(&block, link_rule).unwrap_or_default();
            if title.is_empty() || raw_link.is_empty() {
                continue;
            }
            let full_link = resolve_href(
                base_url,
                &format!(
                    "{}{}{}",
                    rule.link_prefix,
                    raw_link.trim(),
                    rule.link_suffix
                ),
            );
            let poster = extract_xbpq_value(&block, pic_rule)
                .map(|p| resolve_href(base_url, p.trim()))
                .unwrap_or_default();
            let remarks = extract_xbpq_value(&block, rem_rule)
                .map(|s| strip_tags(&s))
                .unwrap_or_default();
            out.push(VodSummary {
                vod_id: full_link,
                title,
                poster,
                remarks,
                year: None,
                site_key: self.site.key.clone(),
            });
        }
        out
    }
}

#[async_trait]
impl SpiderEngine for XbpqSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let rule = self.load_rule().await?;
        let mut cats: Vec<Category> = rule
            .cat_names_urls
            .split('#')
            .filter_map(|pair| {
                let (name, id) = pair.split_once('$')?;
                let n = name.trim();
                let i = id.trim();
                if n.is_empty() || i.is_empty() {
                    None
                } else {
                    Some(Category {
                        type_id: i.to_string(),
                        type_name: n.to_string(),
                        filters: Vec::new(),
                    })
                }
            })
            .collect();

        let base = if !rule.home_url.is_empty() {
            rule.home_url.clone()
        } else if let Some(first) = cats.first() {
            render_xbpq_cat_url(&rule.cat_url_tpl, &first.type_id, 1)
        } else {
            return Ok((cats, Vec::new()));
        };

        let (c, ins) = build_clients(is_loopback(&base), self.timeout, BROWSER_UA)?;
        let html = get_text_with_encoding(
            &c,
            ins.as_ref(),
            &base,
            &rule.headers,
            rule.encoding.as_deref(),
        )
        .await
        .unwrap_or_default();

        // Dynamic category parsing when static `分类` is omitted
        if cats.is_empty() && !rule.cat_array.is_empty() {
            for blk in extract_xbpq_array(&html, &rule.cat_array) {
                let name = extract_xbpq_value(&blk, &rule.cat_title)
                    .map(|s| strip_tags(&s))
                    .unwrap_or_default();
                let id = extract_xbpq_value(&blk, &rule.cat_id).unwrap_or_default();
                if !name.is_empty() && !id.is_empty() {
                    cats.push(Category {
                        type_id: id,
                        type_name: name,
                        filters: Vec::new(),
                    });
                }
            }
        }

        let items = self.parse_items(&rule, &html, &base, false);
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let rule = self.load_rule().await?;
        let url = render_xbpq_cat_url(&rule.cat_url_tpl, tid, page.max(1));
        if url.is_empty() {
            return Ok(Vec::new());
        }
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_with_encoding(
            &c,
            ins.as_ref(),
            &url,
            &rule.headers,
            rule.encoding.as_deref(),
        )
        .await?;
        Ok(self.parse_items(&rule, &html, &url, false))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let rule = self.load_rule().await?;
        let url = resolve_href(&rule.home_url, vod_id);
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_with_encoding(
            &c,
            ins.as_ref(),
            &url,
            &rule.headers,
            rule.encoding.as_deref(),
        )
        .await?;

        let line_scope = if !rule.line_slice.is_empty() {
            extract_xbpq_value(&html, &rule.line_slice).unwrap_or_else(|| html.clone())
        } else {
            html.clone()
        };
        let line_names: Vec<String> = if !rule.line_array.is_empty() {
            extract_xbpq_array(&line_scope, &rule.line_array)
                .into_iter()
                .enumerate()
                .map(|(i, blk)| {
                    let t = if rule.line_title.is_empty() {
                        Some(strip_tags(&blk))
                    } else {
                        extract_xbpq_value(&blk, &rule.line_title).map(|s| strip_tags(&s))
                    };
                    t.filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("线路 {}", i + 1))
                })
                .collect()
        } else {
            Vec::new()
        };

        let play_scope = if !rule.play_slice.is_empty() {
            extract_xbpq_value(&html, &rule.play_slice).unwrap_or_else(|| html.clone())
        } else {
            html.clone()
        };
        let play_groups = if !rule.play_array.is_empty() {
            extract_xbpq_array(&play_scope, &rule.play_array)
        } else {
            vec![play_scope]
        };

        let mut play_sources = Vec::new();
        for (i, group_html) in play_groups.into_iter().enumerate() {
            let link_blocks = if !rule.play_list.is_empty() {
                extract_xbpq_array(&group_html, &rule.play_list)
            } else {
                extract_xbpq_array(&group_html, "<a&&</a>")
            };
            let mut episodes = Vec::new();
            for lb in link_blocks {
                let ep_url = extract_xbpq_value(&lb, "href=\"&&\"||href='&&'").unwrap_or_default();
                let ep_name = extract_xbpq_value(&lb, ">&&<")
                    .map(|s| strip_tags(&s))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("第{}集", episodes.len() + 1));
                if !ep_url.is_empty() {
                    let full = resolve_href(
                        &url,
                        &format!("{}{}{}", rule.play_prefix, ep_url.trim(), rule.play_suffix),
                    );
                    episodes.push(Episode {
                        name: ep_name,
                        url: full,
                    });
                }
            }
            if !episodes.is_empty() {
                let flag = line_names
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("线路 {}", i + 1));
                play_sources.push(PlaySource { flag, episodes });
            }
        }

        let title = extract_xbpq_value(&html, "<h1&&</h1>||<title>&&</title>")
            .map(|s| strip_tags(&s))
            .unwrap_or_else(|| vod_id.to_string());

        Ok(VodDetail {
            summary: VodSummary {
                vod_id: vod_id.to_string(),
                title,
                poster: extract_xbpq_value(&html, &rule.item_pic)
                    .map(|p| resolve_href(&url, p.trim()))
                    .unwrap_or_default(),
                remarks: String::new(),
                year: None,
                site_key: self.site.key.clone(),
            },
            director: extract_xbpq_value(&html, &rule.director).map(|s| strip_tags(&s)),
            actors: extract_xbpq_value(&html, &rule.actors).map(|s| strip_tags(&s)),
            area: None,
            content: extract_xbpq_value(&html, &rule.synopsis).map(|s| strip_tags(&s)),
            play_sources,
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let rule = self.load_rule().await?;
        let encoded = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect::<String>();

        // Mode 1: MacCMS AJAX JSON suggest (`/index.php/ajax/suggest?mid=1&wd=...`)
        if rule.search_mode == "1" || rule.search_url_tpl.contains("ajax/suggest") {
            let url = if !rule.search_url_tpl.is_empty() {
                rule.search_url_tpl
                    .replace("{wd}", &encoded)
                    .replace("**", &encoded)
                    .replace("{pg}", &page.max(1).to_string())
            } else {
                format!(
                    "{}/index.php/ajax/suggest?mid=1&wd={encoded}&limit=50",
                    rule.home_url.trim_end_matches('/')
                )
            };
            let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
            let body = get_text_with_encoding(
                &c,
                ins.as_ref(),
                &url,
                &rule.headers,
                rule.encoding.as_deref(),
            )
            .await?;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trim_json(&body)) {
                let items: Vec<VodSummary> = val
                    .get("list")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|it| {
                        let id = value_to_string(it.get("id"))?;
                        let name = value_to_string(it.get("name"))?;
                        let pic = value_to_string(it.get("pic")).unwrap_or_default();
                        let link = if !rule.link_prefix.is_empty() || !rule.link_suffix.is_empty() {
                            resolve_href(
                                &rule.home_url,
                                &format!("{}{}{}", rule.link_prefix, id, rule.link_suffix),
                            )
                        } else {
                            resolve_href(&rule.home_url, &format!("/voddetail/{id}.html"))
                        };
                        Some(VodSummary {
                            site_key: self.site.key.clone(),
                            vod_id: link,
                            title: name,
                            poster: resolve_href(&rule.home_url, &pic),
                            remarks: String::new(),
                            year: None,
                        })
                    })
                    .collect();
                if !items.is_empty() {
                    return Ok(items);
                }
            }
        }

        if rule.search_url_tpl.is_empty() {
            return Ok(Vec::new());
        }
        let expanded = rule
            .search_url_tpl
            .replace("{wd}", &encoded)
            .replace("**", &encoded)
            .replace("{pg}", &page.max(1).to_string());

        let (html, base) = if expanded.contains(";post") {
            let parts: Vec<&str> = expanded.split(';').collect();
            let target = parts[0].to_string();
            let post_body = parts.get(2).copied().unwrap_or("");
            let (c, ins) = build_clients(is_loopback(&target), self.timeout, BROWSER_UA)?;
            let body = post_form_resilient(
                &c,
                ins.as_ref(),
                &target,
                post_body,
                &rule.headers,
                rule.encoding.as_deref(),
            )
            .await?;
            (body, target)
        } else {
            let (c, ins) = build_clients(is_loopback(&expanded), self.timeout, BROWSER_UA)?;
            let body = get_text_with_encoding(
                &c,
                ins.as_ref(),
                &expanded,
                &rule.headers,
                rule.encoding.as_deref(),
            )
            .await?;
            (body, expanded)
        };
        Ok(self.parse_items(&rule, &html, &base, true))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        let rule = self.load_rule().await.unwrap_or_default();
        if looks_like_direct_stream(trimmed) {
            return Ok(PlayableStream {
                url: trimmed.to_string(),
                headers: rule.headers,
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            });
        }
        // Fetch play page HTML and extract `var player_aaaa` (encrypt=0/1/2), `跳转播放链接`, or direct media URL!
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            if let Ok((c, ins)) = build_clients(is_loopback(trimmed), self.timeout, BROWSER_UA) {
                if let Ok(html) = get_text_with_encoding(
                    &c,
                    ins.as_ref(),
                    trimmed,
                    &rule.headers,
                    rule.encoding.as_deref(),
                )
                .await
                {
                    if !rule.jump_play_rule.is_empty() {
                        if let Some(jumped) = extract_xbpq_value(&html, &rule.jump_play_rule) {
                            let resolved = resolve_href(trimmed, &jumped);
                            if !resolved.is_empty() {
                                return Ok(PlayableStream {
                                    url: resolved,
                                    headers: rule.headers,
                                    subtitles: Vec::new(),
                                    danmaku: Vec::new(),
                                    is_live: false,
                                });
                            }
                        }
                    }
                    if let Some(sniffed) = extract_player_aaaa_or_media_url(&html, trimmed) {
                        let mut hdrs = rule.headers;
                        hdrs.entry("Referer".to_string())
                            .or_insert_with(|| trimmed.to_string());
                        return Ok(PlayableStream {
                            url: sniffed,
                            headers: hdrs,
                            subtitles: Vec::new(),
                            danmaku: Vec::new(),
                            is_live: false,
                        });
                    }
                }
            }
        }
        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: rule.headers,
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 5. XyqHikerSpider (`csp_XYQHiker` / `csp_XYQ`) — Dedicated Jsoup/CSS Engine
// =============================================================================

/// Dedicated native Rust engine for TVBox `csp_XYQHiker` rules (CSS/Jsoup selectors via `scraper`).
#[derive(Clone)]
pub struct XyqHikerSpider {
    site: SiteConfig,
    timeout: Duration,
}

impl XyqHikerSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        Ok(Self { site, timeout })
    }

    async fn load_json(&self) -> Result<serde_json::Map<String, serde_json::Value>, AppError> {
        let val = load_json_ext(&self.site, self.timeout, "XYQHiker").await?;
        val.as_object().cloned().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "XYQHiker 规则必须为 JSON 对象".into(),
        })
    }

    fn str_field(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> String {
        obj.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_css_list(
        &self,
        html: &str,
        base_url: &str,
        arr_sel: &str,
        title_sel: &str,
        pic_sel: &str,
        rem_sel: &str,
        link_sel: &str,
        link_prefix: &str,
        link_suffix: &str,
    ) -> Vec<VodSummary> {
        if arr_sel.is_empty() {
            return Vec::new();
        }
        pdfa(html, arr_sel)
            .into_iter()
            .filter_map(|node| {
                let title = pdfh(&node, title_sel);
                let raw_link = pdfh(&node, link_sel);
                if title.is_empty() || raw_link.is_empty() {
                    return None;
                }
                let full_link =
                    resolve_href(base_url, &format!("{link_prefix}{raw_link}{link_suffix}"));
                let poster = if pic_sel.is_empty() {
                    String::new()
                } else {
                    pd(&node, pic_sel, base_url)
                };
                let remarks = if rem_sel.is_empty() {
                    String::new()
                } else {
                    pdfh(&node, rem_sel)
                };
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id: full_link,
                    title,
                    poster,
                    remarks,
                    year: None,
                })
            })
            .collect()
    }
}

#[async_trait]
impl SpiderEngine for XyqHikerSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let obj = self.load_json().await?;
        let names: Vec<&str> = obj
            .get("分类名称")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split('&')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let ids: Vec<&str> = obj
            .get("分类名称替换词")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split('&')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let cats: Vec<Category> = names
            .iter()
            .enumerate()
            .map(|(i, n)| Category {
                type_id: ids.get(i).copied().unwrap_or(n).to_string(),
                type_name: (*n).to_string(),
                filters: Vec::new(),
            })
            .collect();

        let home_url = Self::str_field(&obj, "首页推荐链接");
        let base = if !home_url.is_empty() {
            home_url
        } else if let Some(first) = cats.first() {
            render_xbpq_cat_url(&Self::str_field(&obj, "分类链接"), &first.type_id, 1)
        } else {
            return Ok((cats, Vec::new()));
        };

        let (c, ins) = build_clients(is_loopback(&base), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &base, &self.site.headers)
            .await
            .unwrap_or_default();
        let arr_sel = {
            let s = Self::str_field(&obj, "首页列表数组规则");
            if s.is_empty() {
                Self::str_field(&obj, "分类列表数组规则")
            } else {
                s
            }
        };
        let items = self.parse_css_list(
            &html,
            &base,
            &arr_sel,
            &Self::str_field(&obj, "分类片单标题"),
            &Self::str_field(&obj, "分类片单图片"),
            &Self::str_field(&obj, "分类片单副标题"),
            &Self::str_field(&obj, "分类片单链接"),
            &Self::str_field(&obj, "分类片单链接加前缀"),
            &Self::str_field(&obj, "分类片单链接加后缀"),
        );
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let obj = self.load_json().await?;
        let url = render_xbpq_cat_url(&Self::str_field(&obj, "分类链接"), tid, page.max(1));
        if url.is_empty() {
            return Ok(Vec::new());
        }
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &url, &self.site.headers).await?;
        Ok(self.parse_css_list(
            &html,
            &url,
            &Self::str_field(&obj, "分类列表数组规则"),
            &Self::str_field(&obj, "分类片单标题"),
            &Self::str_field(&obj, "分类片单图片"),
            &Self::str_field(&obj, "分类片单副标题"),
            &Self::str_field(&obj, "分类片单链接"),
            &Self::str_field(&obj, "分类片单链接加前缀"),
            &Self::str_field(&obj, "分类片单链接加后缀"),
        ))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let obj = self.load_json().await?;
        let home = Self::str_field(&obj, "首页推荐链接");
        let url = resolve_href(&home, vod_id);
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &url, &self.site.headers).await?;

        let line_sel = Self::str_field(&obj, "选集线路列表数组规则");
        let line_title_sel = Self::str_field(&obj, "选集线路列表标题");
        let line_names: Vec<String> = if !line_sel.is_empty() {
            pdfa(&html, &line_sel)
                .into_iter()
                .enumerate()
                .map(|(i, n)| {
                    let t = if line_title_sel.is_empty() {
                        pdfh(&n, "Text")
                    } else {
                        pdfh(&n, &line_title_sel)
                    };
                    if t.is_empty() {
                        format!("线路 {}", i + 1)
                    } else {
                        t
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let ep_group_sel = Self::str_field(&obj, "选集列表数组规则");
        let ep_title_sel = {
            let s = Self::str_field(&obj, "选集标题");
            if s.is_empty() {
                "a&&Text".to_string()
            } else {
                s
            }
        };
        let ep_link_sel = {
            let s = Self::str_field(&obj, "选集链接");
            if s.is_empty() {
                "a&&href".to_string()
            } else {
                s
            }
        };
        let ep_pre = Self::str_field(&obj, "选集链接加前缀");
        let ep_suf = Self::str_field(&obj, "选集链接加后缀");

        let mut play_sources = Vec::new();
        let groups = if !ep_group_sel.is_empty() {
            pdfa(&html, &ep_group_sel)
        } else {
            vec![html.clone()]
        };
        for (i, grp) in groups.into_iter().enumerate() {
            let nodes = pdfa(&grp, "a");
            let episodes: Vec<Episode> = nodes
                .into_iter()
                .filter_map(|a| {
                    let ep_name = pdfh(&a, &ep_title_sel);
                    let ep_href = pdfh(&a, &ep_link_sel);
                    if ep_href.is_empty() {
                        return None;
                    }
                    let full = resolve_href(&url, &format!("{ep_pre}{ep_href}{ep_suf}"));
                    Some(Episode {
                        name: if ep_name.is_empty() {
                            "正片".to_string()
                        } else {
                            ep_name
                        },
                        url: full,
                    })
                })
                .collect();
            if !episodes.is_empty() {
                let flag = line_names
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("线路 {}", i + 1));
                play_sources.push(PlaySource { flag, episodes });
            }
        }

        let title = {
            let t = pdfh(&html, "h1&&Text");
            if t.is_empty() {
                vod_id.to_string()
            } else {
                t
            }
        };
        Ok(VodDetail {
            summary: VodSummary {
                site_key: self.site.key.clone(),
                vod_id: vod_id.to_string(),
                title,
                poster: String::new(),
                remarks: String::new(),
                year: None,
            },
            director: {
                let s = Self::str_field(&obj, "详情导演");
                (!s.is_empty())
                    .then(|| pdfh(&html, &s))
                    .filter(|v| !v.is_empty())
            },
            actors: {
                let s = Self::str_field(&obj, "详情主演");
                (!s.is_empty())
                    .then(|| pdfh(&html, &s))
                    .filter(|v| !v.is_empty())
            },
            area: None,
            content: {
                let s = Self::str_field(&obj, "详情简介");
                (!s.is_empty())
                    .then(|| pdfh(&html, &s))
                    .filter(|v| !v.is_empty())
            },
            play_sources,
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let obj = self.load_json().await?;
        let tpl = Self::str_field(&obj, "搜索链接");
        if tpl.is_empty() {
            return Ok(Vec::new());
        }
        let encoded = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect::<String>();
        let url = tpl
            .replace("{wd}", &encoded)
            .replace("**", &encoded)
            .replace("{pg}", &page.max(1).to_string());
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &url, &self.site.headers).await?;
        let arr_sel = {
            let s = Self::str_field(&obj, "搜索列表数组规则");
            if s.is_empty() {
                Self::str_field(&obj, "分类列表数组规则")
            } else {
                s
            }
        };
        let title_sel = {
            let s = Self::str_field(&obj, "搜索片单标题");
            if s.is_empty() {
                Self::str_field(&obj, "分类片单标题")
            } else {
                s
            }
        };
        let pic_sel = {
            let s = Self::str_field(&obj, "搜索片单图片");
            if s.is_empty() {
                Self::str_field(&obj, "分类片单图片")
            } else {
                s
            }
        };
        let rem_sel = {
            let s = Self::str_field(&obj, "搜索片单副标题");
            if s.is_empty() {
                Self::str_field(&obj, "分类片单副标题")
            } else {
                s
            }
        };
        let link_sel = {
            let s = Self::str_field(&obj, "搜索片单链接");
            if s.is_empty() {
                Self::str_field(&obj, "分类片单链接")
            } else {
                s
            }
        };
        Ok(self.parse_css_list(
            &html,
            &url,
            &arr_sel,
            &title_sel,
            &pic_sel,
            &rem_sel,
            &link_sel,
            &Self::str_field(&obj, "搜索片单链接加前缀"),
            &Self::str_field(&obj, "搜索片单链接加后缀"),
        ))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if looks_like_direct_stream(trimmed) {
            return Ok(PlayableStream {
                url: trimmed.to_string(),
                headers: self.site.headers.clone(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            });
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            if let Ok((c, ins)) = build_clients(is_loopback(trimmed), self.timeout, BROWSER_UA) {
                if let Ok(html) =
                    get_text_resilient(&c, ins.as_ref(), trimmed, &self.site.headers).await
                {
                    if let Some(sniffed) = extract_player_aaaa_or_media_url(&html, trimmed) {
                        let mut hdrs = self.site.headers.clone();
                        hdrs.entry("Referer".to_string())
                            .or_insert_with(|| trimmed.to_string());
                        return Ok(PlayableStream {
                            url: sniffed,
                            headers: hdrs,
                            subtitles: Vec::new(),
                            danmaku: Vec::new(),
                            is_live: false,
                        });
                    }
                }
            }
        }
        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: self.site.headers.clone(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 6. BiliSpider (`csp_Bili` / `csp_BiliGuard` / `csp_BiliYs`)
// =============================================================================

/// Native Rust Bilibili spider handling TVBox `csp_Bili*` JSON `ext` definitions
/// (e.g. 饭太硬's B站合集 / 儿童 / 演唱会 / 相声 / 戏曲 / 球类).
#[derive(Clone)]
pub struct BiliSpider {
    site: SiteConfig,
    timeout: Duration,
}

impl BiliSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        Ok(Self { site, timeout })
    }

    fn bili_headers(&self) -> HashMap<String, String> {
        let mut h = self.site.headers.clone();
        h.entry("Referer".to_string())
            .or_insert_with(|| "https://www.bilibili.com/".to_string());
        h.entry("User-Agent".to_string())
            .or_insert_with(|| BROWSER_UA.to_string());
        let global = global_cloud_credentials();
        if !global.bili_cookie.is_empty() {
            h.entry("Cookie".to_string()).or_insert(global.bili_cookie);
        } else {
            h.entry("Cookie".to_string())
                .or_insert_with(|| "buvid3=infoc; b_nut=1700000000".to_string());
        }
        h
    }

    async fn load_categories(&self) -> Vec<Category> {
        let default_cats = || {
            vec![
                ("热门电影", "热门电影"),
                ("纪录片", "纪录片"),
                ("演唱会", "演唱会"),
                ("动画", "动画"),
            ]
            .into_iter()
            .map(|(id, n)| Category {
                type_id: id.to_string(),
                type_name: n.to_string(),
                filters: Vec::new(),
            })
            .collect::<Vec<_>>()
        };

        let val = match load_json_ext(&self.site, self.timeout, "Bili").await {
            Ok(v) => v,
            Err(_) => return default_cats(),
        };
        let Some(classes) = val.get("classes").and_then(|v| v.as_array()) else {
            return default_cats();
        };
        let cats: Vec<Category> = classes
            .iter()
            .filter_map(|c| {
                let id = value_to_string(c.get("type_id"))?;
                let name = value_to_string(c.get("type_name"))?;
                Some(Category {
                    type_id: id,
                    type_name: name,
                    filters: Vec::new(),
                })
            })
            .collect();
        if cats.is_empty() {
            default_cats()
        } else {
            cats
        }
    }

    async fn search_bili(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let encoded = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect::<String>();
        let url = format!(
            "https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword={encoded}&page={}",
            page.max(1)
        );
        let (c, ins) = build_clients(false, self.timeout, BROWSER_UA)?;
        let body = get_text_resilient(&c, ins.as_ref(), &url, &self.bili_headers()).await?;
        let val: serde_json::Value = serde_json::from_str(&body).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("B站搜索响应解析失败: {e}"),
        })?;
        let results = val
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(results
            .into_iter()
            .filter_map(|it| {
                let bvid = value_to_string(it.get("bvid"))?;
                let title = strip_tags(&value_to_string(it.get("title"))?);
                let mut pic = value_to_string(it.get("pic")).unwrap_or_default();
                if pic.starts_with("//") {
                    pic = format!("https:{pic}");
                }
                let dur = value_to_string(it.get("duration")).unwrap_or_default();
                Some(VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id: bvid,
                    title,
                    poster: pic,
                    remarks: dur,
                    year: None,
                })
            })
            .collect())
    }
}

#[async_trait]
impl SpiderEngine for BiliSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let cats = self.load_categories().await;
        let items = if let Some(first) = cats.first() {
            self.search_bili(&first.type_id, 1)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        self.search_bili(tid, page).await
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let url = format!(
            "https://api.bilibili.com/x/web-interface/view?bvid={}",
            vod_id.trim()
        );
        let (c, ins) = build_clients(false, self.timeout, BROWSER_UA)?;
        let body = get_text_resilient(&c, ins.as_ref(), &url, &self.bili_headers()).await?;
        let val: serde_json::Value = serde_json::from_str(&body).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("B站详情响应解析失败: {e}"),
        })?;
        let data = val.get("data").ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "B站视频详情为空".into(),
        })?;
        let bvid = value_to_string(data.get("bvid")).unwrap_or_else(|| vod_id.to_string());
        let title = value_to_string(data.get("title")).unwrap_or_else(|| bvid.clone());
        let pic = value_to_string(data.get("pic")).unwrap_or_default();
        let desc = value_to_string(data.get("desc"));
        let author = data
            .get("owner")
            .and_then(|o| o.get("name"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        let mut episodes = Vec::new();
        if let Some(pages) = data.get("pages").and_then(|p| p.as_array()) {
            for (idx, p) in pages.iter().enumerate() {
                if let Some(cid) = value_to_string(p.get("cid")) {
                    let part =
                        value_to_string(p.get("part")).unwrap_or_else(|| format!("P{}", idx + 1));
                    episodes.push(Episode {
                        name: part,
                        url: format!("bili:{bvid}:{cid}"),
                    });
                }
            }
        }
        if episodes.is_empty() {
            if let Some(cid) = value_to_string(data.get("cid")) {
                episodes.push(Episode {
                    name: "正片".to_string(),
                    url: format!("bili:{bvid}:{cid}"),
                });
            }
        }

        Ok(VodDetail {
            summary: VodSummary {
                site_key: self.site.key.clone(),
                vod_id: bvid,
                title,
                poster: pic,
                remarks: format!("{}P", episodes.len()),
                year: None,
            },
            director: author,
            actors: None,
            area: Some("Bilibili".to_string()),
            content: desc,
            play_sources: vec![PlaySource {
                flag: "B站直连".to_string(),
                episodes,
            }],
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        self.search_bili(keyword, page).await
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let parts: Vec<&str> = url.trim().split(':').collect();
        if parts.len() == 3 && parts[0] == "bili" {
            let bvid = parts[1];
            let cid = parts[2];
            // Request progressive MP4 stream (`fnval=1&platform=html5&high_quality=1`) playable on all platforms!
            let api = format!(
                "https://api.bilibili.com/x/player/playurl?bvid={bvid}&cid={cid}&qn=80&fnval=1&platform=html5&high_quality=1"
            );
            let hdrs = self.bili_headers();
            let (c, ins) = build_clients(false, self.timeout, BROWSER_UA)?;
            let body = get_text_resilient(&c, ins.as_ref(), &api, &hdrs).await?;
            let val: serde_json::Value =
                serde_json::from_str(&body).map_err(|e| AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: format!("B站播放地址解析失败: {e}"),
                })?;
            let stream_url = val
                .get("data")
                .and_then(|d| d.get("durl"))
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .and_then(|f| f.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if stream_url.is_empty() {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "B站未返回可播 MP4 流地址（可在设置中配置 B 站 Cookie 解锁高清）"
                        .into(),
                });
            }
            let danmaku = if !cid.is_empty() {
                vec![core_model::DanmakuSource {
                    name: "B站弹幕".to_string(),
                    url: format!("https://comment.bilibili.com/{cid}.xml"),
                }]
            } else {
                Vec::new()
            };
            return Ok(PlayableStream {
                url: stream_url,
                headers: hdrs,
                subtitles: Vec::new(),
                danmaku,
                is_live: false,
            });
        }
        Ok(PlayableStream {
            url: url.trim().to_string(),
            headers: self.bili_headers(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 7. AlistSpider (`csp_Alist` / `csp_AList`) — Nested Dirs + Search + Auth
// =============================================================================

/// Native Rust client for Alist v3 HTTP JSON API (`/api/fs/list`, `/api/fs/get`, `/api/fs/search`).
#[derive(Clone)]
pub struct AlistSpider {
    site: SiteConfig,
    timeout: Duration,
}

#[derive(Debug, Clone)]
struct AlistDrive {
    name: String,
    server: String,
    start_path: String,
    token: Option<String>,
    password: String,
}

impl AlistSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        Ok(Self { site, timeout })
    }

    async fn load_drives(&self) -> Result<Vec<AlistDrive>, AppError> {
        let mut drives = Vec::new();
        match &self.site.ext {
            Some(serde_json::Value::String(s)) => {
                let t = s.trim();
                if t.starts_with("http://") || t.starts_with("https://") {
                    if t.ends_with(".json") {
                        let (c, ins) = build_clients(is_loopback(t), self.timeout, TVBOX_UA)?;
                        if let Ok(raw) =
                            get_text_resilient(&c, ins.as_ref(), t, &HashMap::new()).await
                        {
                            if let Ok(val) =
                                serde_json::from_str::<serde_json::Value>(trim_json(&raw))
                            {
                                extract_alist_drives(&val, &mut drives);
                            }
                        }
                    } else if let Ok(u) = Url::parse(t) {
                        let origin = format!(
                            "{}://{}{}",
                            u.scheme(),
                            u.host_str().unwrap_or(""),
                            u.port().map(|p| format!(":{p}")).unwrap_or_default()
                        );
                        let start_path = if u.path().is_empty() {
                            "/".to_string()
                        } else {
                            u.path().to_string()
                        };
                        drives.push(AlistDrive {
                            name: self.site.name.clone(),
                            server: origin,
                            start_path,
                            token: None,
                            password: String::new(),
                        });
                    }
                } else {
                    for seg in t.split('#') {
                        if let Some((n, u)) = seg.split_once('$') {
                            if let Ok(parsed) = Url::parse(u.trim()) {
                                let origin = format!(
                                    "{}://{}{}",
                                    parsed.scheme(),
                                    parsed.host_str().unwrap_or(""),
                                    parsed.port().map(|p| format!(":{p}")).unwrap_or_default()
                                );
                                drives.push(AlistDrive {
                                    name: n.trim().to_string(),
                                    server: origin,
                                    start_path: if parsed.path().is_empty() {
                                        "/".to_string()
                                    } else {
                                        parsed.path().to_string()
                                    },
                                    token: None,
                                    password: String::new(),
                                });
                            }
                        }
                    }
                }
            }
            Some(val) => extract_alist_drives(val, &mut drives),
            None => {}
        }
        if drives.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "Alist 站点未配置有效的服务器地址".into(),
            });
        }
        Ok(drives)
    }

    async fn fetch_dir_entries(
        &self,
        server: &str,
        path: &str,
        page: u32,
        token: Option<&str>,
        password: &str,
    ) -> Result<Vec<(String, bool, String)>, AppError> {
        let url = format!("{}/api/fs/list", server.trim_end_matches('/'));
        let (c, _) = build_clients(is_loopback(&url), self.timeout, TVBOX_UA)?;
        let mut req = c.post(&url).json(&serde_json::json!({
            "path": path,
            "password": password,
            "page": page.max(1),
            "per_page": 50
        }));
        if let Some(tok) = token.filter(|s| !s.is_empty()) {
            req = req.header("Authorization", tok);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Network(format!("Alist 请求失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Alist 响应解析失败: {e}"),
        })?;
        let content = val
            .get("data")
            .and_then(|d| d.get("content"))
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(content
            .into_iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?.trim().to_string();
                let is_dir = item
                    .get("is_dir")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let thumb = item
                    .get("thumb")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Some((name, is_dir, thumb))
            })
            .collect())
    }

    async fn list_dir(
        &self,
        drive: &AlistDrive,
        path: &str,
        page: u32,
    ) -> Result<Vec<VodSummary>, AppError> {
        let entries = self
            .fetch_dir_entries(
                &drive.server,
                path,
                page,
                drive.token.as_deref(),
                &drive.password,
            )
            .await?;
        let base_path = path.trim_end_matches('/');
        Ok(entries
            .into_iter()
            .map(|(name, is_dir, thumb)| {
                let full_path = format!("{base_path}/{name}");
                let kind = if is_dir { "dir" } else { "file" };
                let vod_id = format!("{}|{kind}|{full_path}", drive.server.trim_end_matches('/'));
                VodSummary {
                    vod_id,
                    title: name,
                    poster: thumb,
                    remarks: if is_dir {
                        "文件夹".to_string()
                    } else {
                        "Alist".to_string()
                    },
                    year: None,
                    site_key: self.site.key.clone(),
                }
            })
            .collect())
    }

    async fn get_raw_url(
        &self,
        server: &str,
        path: &str,
        token: Option<&str>,
        password: &str,
    ) -> Result<String, AppError> {
        let url = format!("{}/api/fs/get", server.trim_end_matches('/'));
        let (c, _) = build_clients(is_loopback(&url), self.timeout, TVBOX_UA)?;
        let mut req = c
            .post(&url)
            .json(&serde_json::json!({ "path": path, "password": password }));
        if let Some(tok) = token.filter(|s| !s.is_empty()) {
            req = req.header("Authorization", tok);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Network(format!("Alist 获取直链失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Alist 详情解析失败: {e}"),
        })?;
        Ok(val
            .get("data")
            .and_then(|d| d.get("raw_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string())
    }
}

#[async_trait]
impl SpiderEngine for AlistSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let drives = self.load_drives().await?;
        let cats: Vec<Category> = drives
            .iter()
            .enumerate()
            .map(|(i, d)| Category {
                type_id: i.to_string(),
                type_name: d.name.clone(),
                filters: Vec::new(),
            })
            .collect();
        let items = if let Some(first) = drives.first() {
            self.list_dir(first, &first.start_path, 1)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let drives = self.load_drives().await?;
        let idx = tid.parse::<usize>().unwrap_or(0);
        let drive = drives
            .get(idx)
            .or_else(|| drives.first())
            .ok_or_else(|| AppError::Spider {
                site_key: self.site.key.clone(),
                message: "Alist 分组不存在".into(),
            })?;
        self.list_dir(drive, &drive.start_path, page).await
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let parts: Vec<&str> = vod_id.splitn(3, '|').collect();
        let (server, is_dir, path) = if parts.len() == 3 {
            (parts[0], parts[1] == "dir", parts[2])
        } else if let Some((s, p)) = vod_id.split_once('|') {
            (s, false, p)
        } else {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "无效的 Alist 资源标识".into(),
            });
        };

        let drives = self.load_drives().await.unwrap_or_default();
        let matched_drive = drives
            .iter()
            .find(|d| d.server.trim_end_matches('/') == server.trim_end_matches('/'));
        let token = matched_drive.and_then(|d| d.token.as_deref());
        let password = matched_drive.map(|d| d.password.as_str()).unwrap_or("");
        let title = path.rsplit('/').next().unwrap_or(path).to_string();

        let episodes = if is_dir {
            // Nested folder playback: list files inside folder (and 1 subfolder level if empty)
            let entries = self
                .fetch_dir_entries(server, path, 1, token, password)
                .await?;
            let base_p = path.trim_end_matches('/');
            let mut eps = Vec::new();
            for (name, child_dir, _) in &entries {
                if !*child_dir && is_alist_video(name) {
                    eps.push(Episode {
                        name: name.clone(),
                        url: format!("alist_get|{server}|{base_p}/{name}"),
                    });
                }
            }
            if eps.is_empty() {
                for (sub_name, child_dir, _) in entries.iter().filter(|e| e.1).take(6) {
                    if *child_dir {
                        let sub_path = format!("{base_p}/{sub_name}");
                        if let Ok(sub_entries) = self
                            .fetch_dir_entries(server, &sub_path, 1, token, password)
                            .await
                        {
                            for (fn_name, f_dir, _) in sub_entries {
                                if !f_dir && is_alist_video(&fn_name) {
                                    eps.push(Episode {
                                        name: format!("{sub_name} / {fn_name}"),
                                        url: format!("alist_get|{server}|{sub_path}/{fn_name}"),
                                    });
                                }
                            }
                        }
                    }
                }
            }
            eps
        } else {
            let raw_url = self.get_raw_url(server, path, token, password).await?;
            if raw_url.is_empty() {
                Vec::new()
            } else {
                vec![Episode {
                    name: title.clone(),
                    url: raw_url,
                }]
            }
        };

        Ok(VodDetail {
            summary: VodSummary {
                site_key: self.site.key.clone(),
                vod_id: vod_id.to_string(),
                title,
                poster: String::new(),
                remarks: format!("Alist · {} 集", episodes.len()),
                year: None,
            },
            director: None,
            actors: None,
            area: Some("Alist".to_string()),
            content: Some(format!("Alist 路径：{path}")),
            play_sources: if episodes.is_empty() {
                Vec::new()
            } else {
                vec![PlaySource {
                    flag: "Alist直连".to_string(),
                    episodes,
                }]
            },
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let drives = self.load_drives().await?;
        let mut results = Vec::new();
        for drive in drives.iter().take(4) {
            let url = format!("{}/api/fs/search", drive.server.trim_end_matches('/'));
            let Ok((c, _)) = build_clients(is_loopback(&url), self.timeout, TVBOX_UA) else {
                continue;
            };
            let mut req = c.post(&url).json(&serde_json::json!({
                "parent": drive.start_path,
                "keywords": keyword,
                "scope": 0,
                "page": page.max(1),
                "per_page": 30,
                "password": drive.password
            }));
            if let Some(ref tok) = drive.token {
                req = req.header("Authorization", tok);
            }
            let Ok(resp) = req.send().await else { continue };
            let Ok(val) = resp.json::<serde_json::Value>().await else {
                continue;
            };
            if let Some(arr) = val
                .get("data")
                .and_then(|d| d.get("content"))
                .and_then(|c| c.as_array())
            {
                for item in arr {
                    let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let parent = item.get("parent").and_then(|v| v.as_str()).unwrap_or("/");
                    let is_dir = item
                        .get("is_dir")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !is_dir && !is_alist_video(name) {
                        continue;
                    }
                    let full_path = format!("{}/{name}", parent.trim_end_matches('/'));
                    let kind = if is_dir { "dir" } else { "file" };
                    results.push(VodSummary {
                        site_key: self.site.key.clone(),
                        vod_id: format!(
                            "{}|{kind}|{full_path}",
                            drive.server.trim_end_matches('/')
                        ),
                        title: name.to_string(),
                        poster: String::new(),
                        remarks: drive.name.clone(),
                        year: None,
                    });
                }
            }
        }
        Ok(results)
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let trimmed = url.trim();
        if let Some(rest) = trimmed.strip_prefix("alist_get|") {
            if let Some((server, path)) = rest.split_once('|') {
                let drives = self.load_drives().await.unwrap_or_default();
                let matched = drives
                    .iter()
                    .find(|d| d.server.trim_end_matches('/') == server.trim_end_matches('/'));
                let raw_url = self
                    .get_raw_url(
                        server,
                        path,
                        matched.and_then(|d| d.token.as_deref()),
                        matched.map(|d| d.password.as_str()).unwrap_or(""),
                    )
                    .await?;
                if !raw_url.is_empty() {
                    return Ok(PlayableStream {
                        url: raw_url,
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    });
                }
            }
        }
        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

fn is_alist_video(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "mp4" | "mkv" | "mov" | "avi" | "flv" | "ts" | "m3u8" | "webm" | "m4v"
            )
        })
}

// =============================================================================
// 8. TVBox `parses` JSON Parser Chain Resolution
// =============================================================================

/// Attempts to resolve a non-direct video webpage URL using the repo's `type = 1` JSON `parses`.
pub async fn resolve_play_via_parses(
    parses: &[ParseConfig],
    page_url: &str,
    timeout: Duration,
) -> Option<PlayableStream> {
    let trimmed = page_url.trim();
    if trimmed.is_empty() || !should_try_external_parses(trimmed) {
        return None;
    }
    resolve_play_via_parses_forced(parses, trimmed, timeout).await
}

async fn resolve_play_via_parses_forced(
    parses: &[ParseConfig],
    raw_url: &str,
    timeout: Duration,
) -> Option<PlayableStream> {
    let json_parses: Vec<&ParseConfig> = parses
        .iter()
        .filter(|p| {
            p.parse_type == 1 && (p.url.starts_with("http://") || p.url.starts_with("https://"))
        })
        .take(5)
        .collect();
    if json_parses.is_empty() {
        return None;
    }

    let encoded = url::form_urlencoded::byte_serialize(raw_url.as_bytes()).collect::<String>();
    for parser in json_parses {
        let req_url = if parser.url.ends_with('=') {
            format!("{}{encoded}", parser.url)
        } else if parser.url.contains('?') {
            format!("{}&url={encoded}", parser.url)
        } else {
            format!("{}?url={encoded}", parser.url)
        };
        let Ok((c, ins)) = build_clients(is_loopback(&req_url), timeout, TVBOX_UA) else {
            continue;
        };
        let mut req_headers = HashMap::new();
        if let Some(hdr_map) = parser
            .ext
            .as_ref()
            .and_then(|e| e.get("header").or_else(|| e.get("headers")))
            .and_then(|v| v.as_object())
        {
            for (k, v) in hdr_map {
                if let Some(vs) = v.as_str() {
                    req_headers.insert(k.clone(), vs.to_string());
                }
            }
        }
        debug!(target: "core_spider", parser = %parser.name, "Trying TVBox JSON parse endpoint");
        let Ok(body) = get_text_resilient(&c, ins.as_ref(), &req_url, &req_headers).await else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trim_json(&body)) else {
            continue;
        };
        let resolved = val
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .map(ToOwned::to_owned);
        if let Some(stream_url) = resolved {
            let mut headers = HashMap::new();
            if let Some(hdr_map) = val
                .get("header")
                .or_else(|| val.get("headers"))
                .and_then(|v| v.as_object())
            {
                for (k, v) in hdr_map {
                    if let Some(vs) = v.as_str() {
                        headers.insert(k.clone(), vs.to_string());
                    }
                }
            }
            let mut danmaku = Vec::new();
            for dkey in ["danmaku", "danmu", "dm"] {
                if let Some(s) = val.get(dkey).and_then(|v| v.as_str()).map(str::trim) {
                    if s.starts_with("http://") || s.starts_with("https://") {
                        danmaku.push(core_model::DanmakuSource {
                            name: "解析弹幕".to_string(),
                            url: s.to_string(),
                        });
                    }
                }
            }
            return Some(PlayableStream {
                url: stream_url,
                headers,
                subtitles: Vec::new(),
                danmaku,
                is_live: false,
            });
        }
    }
    warn!(target: "core_spider", "No TVBox JSON parser resolved webpage URL");
    None
}

pub fn looks_like_direct_stream(url: &str) -> bool {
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
        || path.ends_with(".mpd")
}

/// Returns `true` ONLY when `url` is a known video portal HTML page that actually needs
/// third-party TVBox `parses` extraction. Prevents leaking private cloud-drive / CDN direct
/// download URLs to third-party parse servers.
pub fn should_try_external_parses(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    if looks_like_direct_stream(&lower)
        || lower.starts_with("http://127.0.0.1:")
        || lower.starts_with("http://localhost:")
    {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    if path.ends_with(".html") || path.ends_with(".htm") || path.ends_with(".shtml") {
        return true;
    }
    if let Ok(parsed) = Url::parse(&lower) {
        if let Some(host) = parsed.host_str() {
            return host.ends_with("v.qq.com")
                || host.ends_with("iqiyi.com")
                || host.ends_with("youku.com")
                || host.ends_with("mgtv.com")
                || host.ends_with("bilibili.com")
                || host.ends_with("le.com")
                || host.ends_with("sohu.com")
                || host.ends_with("pptv.com")
                || host.ends_with("1905.com")
                || host.ends_with("ixigua.com")
                || host.ends_with("acfun.cn");
        }
    }
    false
}

// =============================================================================
// Shared Parsing, `player_aaaa` Extraction, and XBPQ Operators
// =============================================================================

async fn load_json_ext(
    site: &SiteConfig,
    timeout: Duration,
    label: &str,
) -> Result<serde_json::Value, AppError> {
    match &site.ext {
        Some(serde_json::Value::Object(_)) => Ok(site.ext.clone().unwrap()),
        Some(serde_json::Value::String(s)) => {
            let t = s.trim();
            if t.starts_with('{') {
                serde_json::from_str(t).map_err(|e| AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("{label} 内联规则 JSON 无效: {e}"),
                })
            } else if t.starts_with("http://") || t.starts_with("https://") {
                let (c, ins) = build_clients(is_loopback(t), timeout, TVBOX_UA)?;
                let raw = get_text_resilient(&c, ins.as_ref(), t, &HashMap::new()).await?;
                serde_json::from_str(trim_json(&raw)).map_err(|e| AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("{label} 远端规则 JSON 无效: {e}"),
                })
            } else if let Some(path) = t.strip_prefix("file://") {
                let raw = std::fs::read_to_string(path).map_err(|e| AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("读取本地 {label} 规则失败: {e}"),
                })?;
                serde_json::from_str(trim_json(&raw)).map_err(|e| AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("{label} 本地规则 JSON 无效: {e}"),
                })
            } else {
                Err(AppError::Spider {
                    site_key: site.key.clone(),
                    message: format!("{label} 缺少有效的 ext 规则配置"),
                })
            }
        }
        _ => Err(AppError::Spider {
            site_key: site.key.clone(),
            message: format!("{label} 缺少 ext 规则配置"),
        }),
    }
}

/// Extracts playable media URL from a MacCMS / XBPQ / XYQ HTML play page:
/// 1. `var player_aaaa = { "url": "...", "encrypt": 0|1|2 }` (decoding URL / Base64+URL!)
/// 2. Direct `.m3u8` or `.mp4` URL embedded inside script/source tags.
pub fn extract_player_aaaa_or_media_url(html: &str, base_url: &str) -> Option<String> {
    if let Some(pos) = html.find("player_aaaa") {
        let after = &html[pos..];
        if let Some(brace_start) = after.find('{') {
            let slice = &after[brace_start..];
            if let Some(json_str) = extract_balanced_json_object(slice) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) {
                    let raw_u = val.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let encrypt = val
                        .get("encrypt")
                        .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
                        .unwrap_or(0);
                    let decoded = match encrypt {
                        1 => url_decode(raw_u),
                        2 => base64_decode_bytes(raw_u)
                            .ok()
                            .and_then(|b| String::from_utf8(b).ok())
                            .map(|s| url_decode(&s))
                            .unwrap_or_else(|| raw_u.to_string()),
                        _ => raw_u.replace("\\/", "/"),
                    };
                    let clean = decoded.trim();
                    if clean.starts_with("http://") || clean.starts_with("https://") {
                        return Some(clean.to_string());
                    }
                    if clean.starts_with('/') {
                        return Some(resolve_href(base_url, clean));
                    }
                }
            }
        }
    }

    // Fallback: scan for embedded `https://...m3u8` or `https://...mp4` inside quotes
    for ext in [".m3u8", ".mp4"] {
        let lower = html.to_ascii_lowercase();
        if let Some(ext_pos) = lower.find(ext) {
            let prefix = &html[..ext_pos];
            if let Some(http_pos) = prefix
                .rfind("https://")
                .or_else(|| prefix.rfind("http://"))
                .or_else(|| prefix.rfind("https:\\/\\/"))
                .or_else(|| prefix.rfind("http:\\/\\/"))
            {
                let tail = &html[http_pos..];
                let end = tail
                    .find(['"', '\'', '<', '>', ' ', '\r', '\n'])
                    .unwrap_or(tail.len());
                let candidate = tail[..end].replace("\\/", "/");
                if candidate.starts_with("http://") || candidate.starts_with("https://") {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn extract_balanced_json_object(s: &str) -> Option<&str> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_xbpq_headers(raw: &str, defaults: &HashMap<String, String>) -> HashMap<String, String> {
    let mut headers = defaults.clone();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return headers;
    }
    if trimmed.eq_ignore_ascii_case("手机") {
        headers.insert("User-Agent".to_string(), MOBILE_UA.to_string());
        return headers;
    }
    if trimmed.eq_ignore_ascii_case("电脑") {
        headers.insert("User-Agent".to_string(), BROWSER_UA.to_string());
        return headers;
    }
    if trimmed.contains('$') {
        for pair in trimmed.split('#') {
            if let Some((k, v)) = pair.split_once('$') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() && !v.is_empty() {
                    let mapped = match v {
                        "MOBILE_UA" | "手机" => MOBILE_UA.to_string(),
                        "PC_UA" | "电脑" => BROWSER_UA.to_string(),
                        _ => v.to_string(),
                    };
                    headers.insert(k.to_string(), mapped);
                }
            }
        }
    } else {
        headers.insert("User-Agent".to_string(), trimmed.to_string());
    }
    headers
}

fn extract_alist_drives(val: &serde_json::Value, out: &mut Vec<AlistDrive>) {
    let arr = val
        .get("drives")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array());
    if let Some(list) = arr {
        for item in list {
            if let Some(server) = item.get("server").and_then(|v| v.as_str()) {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Alist")
                    .trim()
                    .to_string();
                let start_path = item
                    .get("startPage")
                    .or_else(|| item.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("/")
                    .to_string();
                let token = item
                    .get("token")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let password = item
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                out.push(AlistDrive {
                    name,
                    server: server.trim().to_string(),
                    start_path,
                    token,
                    password,
                });
            }
        }
    }
}

fn value_to_string(v: Option<&serde_json::Value>) -> Option<String> {
    match v? {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn trim_json(raw: &str) -> &str {
    let s = raw.strip_prefix('\u{FEFF}').unwrap_or(raw).trim();
    if s.starts_with('{') || s.starts_with('[') {
        return s;
    }
    if let (Some(a), Some(b)) = (s.find('{'), s.rfind('}')) {
        if a < b {
            return &s[a..=b];
        }
    }
    s
}

/// Renders XBPQ / XYQ category URLs supporting `[firstPage]` syntax (`url[first_page_url]`).
fn render_xbpq_cat_url(tpl: &str, tid: &str, page: u32) -> String {
    if tpl.is_empty() {
        return String::new();
    }
    let effective = if let Some((main_part, rest)) = tpl.split_once('[') {
        if let Some(first_page_part) = rest.strip_suffix(']') {
            if page <= 1 {
                first_page_part
            } else {
                main_part
            }
        } else {
            tpl
        }
    } else {
        tpl
    };
    effective
        .replace("{cateId}", tid)
        .replace("{catePg}", &page.to_string())
        .replace("fyclass", tid)
        .replace("fypage", &page.to_string())
        .replace("{area}", "")
        .replace("{by}", "")
        .replace("{class}", "")
        .replace("{lang}", "")
        .replace("{letter}", "")
        .replace("{year}", "")
}

/// Extracts XBPQ array blocks supporting `||` fallbacks, `[包含:x]`, and `[不包含:x]`.
fn extract_xbpq_array(src: &str, rule: &str) -> Vec<String> {
    if rule.is_empty() {
        return Vec::new();
    }
    let (core_rule, includes, excludes) = parse_xbpq_filters(rule);
    let mut blocks = Vec::new();
    for alt in core_rule.split("||") {
        let found = extract_all_between(src, alt.trim());
        if !found.is_empty() {
            blocks = found;
            break;
        }
    }
    if !includes.is_empty() {
        blocks.retain(|b| includes.iter().any(|inc| b.contains(inc.as_str())));
    }
    if !excludes.is_empty() {
        blocks.retain(|b| !excludes.iter().any(|exc| b.contains(exc.as_str())));
    }
    blocks
}

/// Extracts a single XBPQ value supporting `||` fallbacks, `+` concatenation, and `[替换:old>>new]`.
fn extract_xbpq_value(src: &str, rule: &str) -> Option<String> {
    if rule.is_empty() {
        return None;
    }
    let (core_rule, replacements) = parse_xbpq_replacements(rule);
    let mut raw_result = None;
    for alt in core_rule.split("||") {
        let alt = alt.trim();
        if alt.contains('+') && alt.contains("&&") {
            let mut combined = String::new();
            for part in alt.split('+') {
                if let Some(v) = extract_all_between(src, part.trim()).into_iter().next() {
                    combined.push_str(&v);
                }
            }
            if !combined.is_empty() {
                raw_result = Some(combined);
                break;
            }
        } else if let Some(v) = extract_all_between(src, alt).into_iter().next() {
            if !v.trim().is_empty() {
                raw_result = Some(v);
                break;
            }
        }
    }
    raw_result.map(|mut val| {
        for (old, new) in replacements {
            if !old.is_empty() {
                val = val.replace(&old, &new);
            }
        }
        val
    })
}

fn parse_xbpq_filters(rule: &str) -> (String, Vec<String>, Vec<String>) {
    let mut core = rule.to_string();
    let mut includes = Vec::new();
    let mut excludes = Vec::new();
    while let Some(start) = core.find("[不包含:") {
        if let Some(rel_end) = core[start..].find(']') {
            let content = &core[start + "[不包含:".len()..start + rel_end];
            excludes.extend(content.split('#').map(|s| s.to_string()));
            core.replace_range(start..=start + rel_end, "");
        } else {
            break;
        }
    }
    while let Some(start) = core.find("[包含:") {
        if let Some(rel_end) = core[start..].find(']') {
            let content = &core[start + "[包含:".len()..start + rel_end];
            includes.extend(content.split('#').map(|s| s.to_string()));
            core.replace_range(start..=start + rel_end, "");
        } else {
            break;
        }
    }
    (core, includes, excludes)
}

fn parse_xbpq_replacements(rule: &str) -> (String, Vec<(String, String)>) {
    let mut core = rule.to_string();
    let mut reps = Vec::new();
    while let Some(start) = core.find("[替换:") {
        if let Some(rel_end) = core[start..].find(']') {
            let content = &core[start + "[替换:".len()..start + rel_end];
            for pair in content.split('#') {
                if let Some((a, b)) = pair.split_once(">>") {
                    reps.push((a.to_string(), b.to_string()));
                }
            }
            core.replace_range(start..=start + rel_end, "");
        } else {
            break;
        }
    }
    (core, reps)
}

/// Extracts all substrings between `start&&end` in XBPQ rule notation.
fn extract_all_between(src: &str, rule: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some((start_pat, end_pat)) = rule.split_once("&&") else {
        return out;
    };
    if start_pat.is_empty() || end_pat.is_empty() {
        return out;
    }
    let mut rest = src;
    while let Some(pos) = rest.find(start_pat) {
        let after_start = &rest[pos + start_pat.len()..];
        let Some(end_pos) = after_start.find(end_pat) else {
            break;
        };
        out.push(after_start[..end_pos].to_string());
        rest = &after_start[end_pos + end_pat.len()..];
    }
    out
}

fn strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn resolve_href(base: &str, href: &str) -> String {
    let h = href.trim();
    if h.starts_with("http://") || h.starts_with("https://") {
        return h.to_string();
    }
    if h.starts_with("//") {
        return format!("https:{h}");
    }
    if let Ok(base_url) = Url::parse(base) {
        if let Ok(joined) = base_url.join(h) {
            return joined.to_string();
        }
    }
    h.to_string()
}
