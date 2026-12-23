//! Native Rust implementations of mainstream TVBox built-in `type: 3` spiders
//! (zero JVM / Android DEX JAR required) plus JSON parser (`parses`) resolution:
//!
//! - [`DoubanSpider`] (`csp_Douban`, `csp_DouDou`, `csp_DouDouGuard`, `csp_NewDouBanGuard`)
//! - [`AppYsV2Spider`] (`csp_AppYsV2`, `csp_AppYs`)
//! - [`XbpqSpider`] (`csp_XBPQ`, `csp_XYQHiker`, `csp_XYQ`)
//! - [`AlistSpider`] (`csp_Alist`, `csp_AList`)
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

use crate::cms::parse_play_sources;
use crate::SpiderEngine;

const TVBOX_UA: &str = "okhttp/3.15";
const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Recognizes native Rust-supported built-in TVBox `csp_*` spider kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCspKind {
    Douban,
    AppYsV2,
    Xbpq,
    Alist,
    WebDav,
}

/// Classifies a `type = 3` site `api` string into a supported native Rust spider, if applicable.
pub fn detect_native_csp(site: &SiteConfig) -> Option<NativeCspKind> {
    let lower = site.api.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("douban") || lower.contains("doudou") {
        return Some(NativeCspKind::Douban);
    }
    if lower == "csp_appysv2" || lower == "csp_appys" || lower.contains("appysv2") {
        // Requires a valid HTTP(S) base URL in `ext`
        if extract_ext_url(site).is_some() {
            return Some(NativeCspKind::AppYsV2);
        }
        return None;
    }
    if lower == "csp_xbpq"
        || lower == "csp_xyqhiker"
        || lower == "csp_xyq"
        || lower.contains("xbpq")
        || lower.contains("xyq")
    {
        if site.ext.is_some() {
            return Some(NativeCspKind::Xbpq);
        }
        return None;
    }
    if lower == "csp_alist" || lower.ends_with("alist") || lower.contains("alistguard") {
        if site.ext.is_some() {
            return Some(NativeCspKind::Alist);
        }
        return None;
    }
    if lower == "csp_webdav" || lower.contains("webdav") {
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
    let send = |c: &reqwest::Client| {
        let mut req = c.get(url);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        async move {
            let resp = req
                .send()
                .await
                .map_err(|e| AppError::Network(format!("Request to {url} failed: {e}")))?;
            if !resp.status().is_success() {
                return Err(AppError::Network(format!(
                    "HTTP {} for {url}",
                    resp.status()
                )));
            }
            resp.text()
                .await
                .map_err(|e| AppError::Network(format!("Read body from {url} failed: {e}")))
        }
    };

    match send(client).await {
        Ok(text) => Ok(text),
        Err(first_err) => {
            let low = first_err.to_string().to_ascii_lowercase();
            if low.contains("tls") || low.contains("ssl") || low.contains("cert") {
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

/// Native Douban Hot Movies / TV / Variety / Anime browser.
/// Matches FongMi TV's built-in Douban homepage: browses live Douban catalogs and lets the
/// user jump into aggregate search ("换源搜片") across all runnable VOD sites.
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

        let body = get_text_resilient(&self.client, self.insecure.as_ref(), &url, &headers).await?;
        let parsed: DoubanSubjectsResponse =
            serde_json::from_str(&body).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("豆瓣片单解析失败: {e}"),
            })?;

        Ok(parsed
            .subjects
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
                // Encode title + cover + rate in vod_id so detail works immediately without blocked scraping
                let vod_id = format!("douban:{}:{}:{}", s.id, s.title.trim(), s.rate.trim());
                VodSummary {
                    vod_id,
                    title: s.title.trim().to_string(),
                    poster: s.cover.trim().to_string(),
                    remarks,
                    year: None,
                    site_key: self.site.key.clone(),
                }
            })
            .collect())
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
        let items = self
            .fetch_subjects("movie|热门", 1)
            .await
            .unwrap_or_default();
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
        let parts: Vec<&str> = vod_id.splitn(4, ':').collect();
        let (title, rate) = if parts.len() >= 3 && parts[0] == "douban" {
            (parts[2].to_string(), parts.get(3).copied().unwrap_or(""))
        } else {
            (vod_id.to_string(), "")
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
                poster: String::new(),
                remarks,
                year: None,
                site_key: self.site.key.clone(),
            },
            director: None,
            actors: None,
            area: None,
            content: Some(
                "豆瓣片单仅提供热门榜单与评分信息，请点击上方「换源搜片」一键聚合检索全站可播放片源。"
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

/// Native Rust client for TVBox `csp_AppYsV2` JSON APIs (`nav`, `video`, `video_detail`, `search`).
#[derive(Clone)]
pub struct AppYsV2Spider {
    site: SiteConfig,
    api_base: String,
    client: reqwest::Client,
    insecure: Option<reqwest::Client>,
}

impl AppYsV2Spider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let api_base = extract_ext_url(&site).ok_or_else(|| AppError::Spider {
            site_key: site.key.clone(),
            message: "AppYsV2 站点缺少有效的 ext 接口地址".into(),
        })?;
        let (client, insecure) = build_clients(is_loopback(&api_base), timeout, TVBOX_UA)?;
        Ok(Self {
            site,
            api_base: api_base.trim_end_matches('/').to_string(),
            client,
            insecure,
        })
    }

    fn endpoint(&self, suffix: &str) -> String {
        if self.api_base.ends_with(".php") || self.api_base.contains('?') {
            format!("{}/{suffix}", self.api_base.trim_end_matches('/'))
        } else {
            format!("{}/{suffix}", self.api_base)
        }
    }

    fn parse_vod_list(&self, val: &serde_json::Value) -> Vec<VodSummary> {
        let arr = val
            .get("list")
            .or_else(|| val.get("data"))
            .and_then(|v| v.as_array())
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
        let url = self.endpoint("nav");
        let body =
            get_text_resilient(&self.client, self.insecure.as_ref(), &url, &HashMap::new()).await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 nav 解析失败: {e}"),
            })?;

        let cats: Vec<Category> = val
            .get("list")
            .or_else(|| val.get("data"))
            .and_then(|v| v.as_array())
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
        let url = format!("{}?tid={tid}&pg={}", self.endpoint("video"), page.max(1));
        let body =
            get_text_resilient(&self.client, self.insecure.as_ref(), &url, &HashMap::new()).await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 video 解析失败: {e}"),
            })?;
        Ok(self.parse_vod_list(&val))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let url = format!("{}?id={vod_id}", self.endpoint("video_detail"));
        let body =
            get_text_resilient(&self.client, self.insecure.as_ref(), &url, &HashMap::new()).await?;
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
                let mut parsed = parse_play_sources(&flag, raw_url);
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
        let url = format!(
            "{}?text={encoded}&pg={}",
            self.endpoint("search"),
            page.max(1)
        );
        let body =
            get_text_resilient(&self.client, self.insecure.as_ref(), &url, &HashMap::new()).await?;
        let val: serde_json::Value =
            serde_json::from_str(trim_json(&body)).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("AppYsV2 search 解析失败: {e}"),
            })?;
        Ok(self.parse_vod_list(&val))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        Ok(PlayableStream {
            url: url.trim().to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 3. XbpqSpider (`csp_XBPQ` / `csp_XYQHiker` / `csp_XYQ`)
// =============================================================================

/// Native declarative HTML-scraping engine for TVBox `csp_XBPQ` / `csp_XYQ` JSON rules.
#[derive(Clone)]
pub struct XbpqSpider {
    site: SiteConfig,
    timeout: Duration,
}

#[derive(Debug, Default, Clone)]
struct XbpqRule {
    home_url: String,
    cat_names_urls: String,
    cat_url_tpl: String,
    search_url_tpl: String,
    item_array: String,
    item_title: String,
    item_pic: String,
    item_remarks: String,
    item_link: String,
    link_prefix: String,
    link_suffix: String,
    line_array: String,
    line_title: String,
    play_array: String,
    play_list: String,
    play_prefix: String,
    play_suffix: String,
    synopsis: String,
    director: String,
    actors: String,
    headers: HashMap<String, String>,
}

impl XbpqSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        Ok(Self { site, timeout })
    }

    async fn load_rule(&self) -> Result<XbpqRule, AppError> {
        let val = match &self.site.ext {
            Some(serde_json::Value::Object(_)) => self.site.ext.clone().unwrap(),
            Some(serde_json::Value::String(s)) => {
                let t = s.trim();
                if t.starts_with('{') {
                    serde_json::from_str(t).map_err(|e| AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: format!("XBPQ 内联规则 JSON 无效: {e}"),
                    })?
                } else if t.starts_with("http://") || t.starts_with("https://") {
                    let (c, ins) = build_clients(is_loopback(t), self.timeout, TVBOX_UA)?;
                    let raw = get_text_resilient(&c, ins.as_ref(), t, &HashMap::new()).await?;
                    serde_json::from_str(trim_json(&raw)).map_err(|e| AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: format!("XBPQ 远端规则 JSON 无效: {e}"),
                    })?
                } else if let Some(path) = t.strip_prefix("file://") {
                    let raw = std::fs::read_to_string(path).map_err(|e| AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: format!("读取本地 XBPQ 规则失败: {e}"),
                    })?;
                    serde_json::from_str(trim_json(&raw)).map_err(|e| AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: format!("XBPQ 本地规则 JSON 无效: {e}"),
                    })?
                } else {
                    return Err(AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: "XBPQ 缺少有效的 ext 规则配置".into(),
                    });
                }
            }
            _ => {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "XBPQ 缺少 ext 规则配置".into(),
                });
            }
        };

        let obj = val.as_object().ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "XBPQ 规则必须为 JSON 对象".into(),
        })?;
        let get = |keys: &[&str]| -> String {
            for k in keys {
                if let Some(s) = obj.get(*k).and_then(|v| v.as_str()) {
                    if !s.trim().is_empty() {
                        return s.trim().to_string();
                    }
                }
            }
            String::new()
        };

        let mut headers = HashMap::new();
        if let Some(ua) = obj.get("请求头").and_then(|v| v.as_str()) {
            let u = ua.trim();
            if u.eq_ignore_ascii_case("手机") {
                headers.insert("User-Agent".to_string(), "Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 Chrome/120.0.0.0 Mobile Safari/537.36".to_string());
            } else if !u.is_empty() && !u.contains('$') {
                headers.insert("User-Agent".to_string(), u.to_string());
            }
        }

        Ok(XbpqRule {
            home_url: get(&["主页url", "首页推荐链接", "host"]),
            cat_names_urls: get(&["分类", "分类名称"]),
            cat_url_tpl: get(&["分类url", "分类链接"]),
            search_url_tpl: get(&["搜索url", "搜索链接"]),
            item_array: get(&["数组", "二次截取"]),
            item_title: get(&["标题"]),
            item_pic: get(&["图片"]),
            item_remarks: get(&["副标题"]),
            item_link: get(&["链接"]),
            link_prefix: get(&["链接前缀"]),
            link_suffix: get(&["链接后缀"]),
            line_array: get(&["线路数组"]),
            line_title: get(&["线路标题"]),
            play_array: get(&["播放数组"]),
            play_list: get(&["播放列表"]),
            play_prefix: get(&["播放链接前缀"]),
            play_suffix: get(&["播放链接后缀"]),
            synopsis: get(&["简介"]),
            director: get(&["导演"]),
            actors: get(&["主演"]),
            headers,
        })
    }

    fn parse_items(&self, rule: &XbpqRule, html: &str, base_url: &str) -> Vec<VodSummary> {
        let blocks = if !rule.item_array.is_empty() {
            extract_all_between(html, &rule.item_array)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        for block in blocks {
            let title = extract_first_between(&block, &rule.item_title)
                .map(|s| strip_tags(&s))
                .unwrap_or_default();
            let raw_link = extract_first_between(&block, &rule.item_link).unwrap_or_default();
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
            let poster = extract_first_between(&block, &rule.item_pic)
                .map(|p| resolve_href(base_url, p.trim()))
                .unwrap_or_default();
            let remarks = extract_first_between(&block, &rule.item_remarks)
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
        let cats: Vec<Category> = rule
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
        let html = get_text_resilient(&c, ins.as_ref(), &base, &rule.headers)
            .await
            .unwrap_or_default();
        let items = self.parse_items(&rule, &html, &base);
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
        let html = get_text_resilient(&c, ins.as_ref(), &url, &rule.headers).await?;
        Ok(self.parse_items(&rule, &html, &url))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let rule = self.load_rule().await?;
        let url = resolve_href(&rule.home_url, vod_id);
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &url, &rule.headers).await?;

        let line_names: Vec<String> = if !rule.line_array.is_empty() {
            extract_all_between(&html, &rule.line_array)
                .into_iter()
                .enumerate()
                .map(|(i, blk)| {
                    extract_first_between(&blk, &rule.line_title)
                        .map(|s| strip_tags(&s))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("线路 {}", i + 1))
                })
                .collect()
        } else {
            Vec::new()
        };

        let play_groups = if !rule.play_array.is_empty() {
            extract_all_between(&html, &rule.play_array)
        } else {
            vec![html.clone()]
        };

        let mut play_sources = Vec::new();
        for (i, group_html) in play_groups.into_iter().enumerate() {
            let link_blocks = if !rule.play_list.is_empty() {
                extract_all_between(&group_html, &rule.play_list)
            } else {
                extract_all_between(&group_html, "<a&&</a>")
            };
            let mut episodes = Vec::new();
            for lb in link_blocks {
                let ep_url = extract_first_between(&lb, "href=\"&&\"")
                    .or_else(|| extract_first_between(&lb, "href='&&'"))
                    .unwrap_or_default();
                let ep_name = extract_first_between(&lb, ">&&<")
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

        let title = extract_first_between(&html, "<h1&&</h1>")
            .or_else(|| extract_first_between(&html, "<title>&&</title>"))
            .map(|s| strip_tags(&s))
            .unwrap_or_else(|| vod_id.to_string());

        Ok(VodDetail {
            summary: VodSummary {
                vod_id: vod_id.to_string(),
                title,
                poster: extract_first_between(&html, &rule.item_pic)
                    .map(|p| resolve_href(&url, p.trim()))
                    .unwrap_or_default(),
                remarks: String::new(),
                year: None,
                site_key: self.site.key.clone(),
            },
            director: extract_first_between(&html, &rule.director).map(|s| strip_tags(&s)),
            actors: extract_first_between(&html, &rule.actors).map(|s| strip_tags(&s)),
            area: None,
            content: extract_first_between(&html, &rule.synopsis).map(|s| strip_tags(&s)),
            play_sources,
        })
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let rule = self.load_rule().await?;
        if rule.search_url_tpl.is_empty() {
            return Ok(Vec::new());
        }
        let encoded = url::form_urlencoded::byte_serialize(keyword.as_bytes()).collect::<String>();
        let url = rule
            .search_url_tpl
            .replace("{wd}", &encoded)
            .replace("{pg}", &page.max(1).to_string());
        let (c, ins) = build_clients(is_loopback(&url), self.timeout, BROWSER_UA)?;
        let html = get_text_resilient(&c, ins.as_ref(), &url, &rule.headers).await?;
        Ok(self.parse_items(&rule, &html, &url))
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        Ok(PlayableStream {
            url: url.trim().to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 4. AlistSpider (`csp_Alist` / `csp_AList`)
// =============================================================================

/// Native Rust client for Alist v3 HTTP JSON API (`/api/fs/list`, `/api/fs/get`).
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

    async fn list_dir(
        &self,
        drive: &AlistDrive,
        path: &str,
        page: u32,
    ) -> Result<Vec<VodSummary>, AppError> {
        let url = format!("{}/api/fs/list", drive.server.trim_end_matches('/'));
        let (c, _) = build_clients(is_loopback(&url), self.timeout, TVBOX_UA)?;
        let resp = c
            .post(&url)
            .json(&serde_json::json!({ "path": path, "page": page.max(1), "per_page": 50 }))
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
        let base_path = path.trim_end_matches('/');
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
                let full_path = format!("{base_path}/{name}");
                let vod_id = format!("{}|{}", drive.server.trim_end_matches('/'), full_path);
                Some(VodSummary {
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
                })
            })
            .collect())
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
        let (server, path) = vod_id.split_once('|').ok_or_else(|| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "无效的 Alist 资源标识".into(),
        })?;
        let title = path.rsplit('/').next().unwrap_or(path).to_string();
        let url = format!("{}/api/fs/get", server.trim_end_matches('/'));
        let (c, _) = build_clients(is_loopback(&url), self.timeout, TVBOX_UA)?;
        let resp = c
            .post(&url)
            .json(&serde_json::json!({ "path": path }))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("Alist 获取详情失败: {e}")))?;
        let val: serde_json::Value = resp.json().await.map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Alist 详情解析失败: {e}"),
        })?;
        let raw_url = val
            .get("data")
            .and_then(|d| d.get("raw_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let play_sources = if raw_url.is_empty() {
            Vec::new()
        } else {
            vec![PlaySource {
                flag: "Alist直连".to_string(),
                episodes: vec![Episode {
                    name: title.clone(),
                    url: raw_url,
                }],
            }]
        };
        Ok(VodDetail {
            summary: VodSummary {
                vod_id: vod_id.to_string(),
                title,
                poster: String::new(),
                remarks: "Alist".to_string(),
                year: None,
                site_key: self.site.key.clone(),
            },
            director: None,
            actors: None,
            area: None,
            content: None,
            play_sources,
        })
    }

    async fn search(&self, _keyword: &str, _page: u32) -> Result<Vec<VodSummary>, AppError> {
        Ok(Vec::new())
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        Ok(PlayableStream {
            url: url.trim().to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            is_live: false,
        })
    }
}

// =============================================================================
// 5. TVBox `parses` JSON Parser Chain Resolution
// =============================================================================

/// Attempts to resolve a non-direct video webpage URL using the repo's `type = 1` JSON `parses`.
/// Returns `Some(PlayableStream)` on the first parser that yields a valid media URL.
pub async fn resolve_play_via_parses(
    parses: &[ParseConfig],
    page_url: &str,
    timeout: Duration,
) -> Option<PlayableStream> {
    let trimmed = page_url.trim();
    if trimmed.is_empty() || !should_try_external_parses(trimmed) {
        return None;
    }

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

    let encoded = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect::<String>();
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
        debug!(target: "core_spider", parser = %parser.name, "Trying TVBox JSON parse endpoint");
        let Ok(body) = get_text_resilient(&c, ins.as_ref(), &req_url, &HashMap::new()).await else {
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
            return Some(PlayableStream {
                url: stream_url,
                headers,
                subtitles: Vec::new(),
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
/// download URLs (which often omit `.mp4`/`.m3u8` extensions) to third-party parse servers.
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
// Shared Parsing Helpers
// =============================================================================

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
                out.push(AlistDrive {
                    name,
                    server: server.trim().to_string(),
                    start_path,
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

fn render_xbpq_cat_url(tpl: &str, tid: &str, page: u32) -> String {
    if tpl.is_empty() {
        return String::new();
    }
    tpl.replace("{cateId}", tid)
        .replace("{catePg}", &page.to_string())
        .replace("{area}", "")
        .replace("{by}", "")
        .replace("{class}", "")
        .replace("{lang}", "")
        .replace("{letter}", "")
        .replace("{year}", "")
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

fn extract_first_between(src: &str, rule: &str) -> Option<String> {
    if rule.is_empty() {
        return None;
    }
    extract_all_between(src, rule).into_iter().next()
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
