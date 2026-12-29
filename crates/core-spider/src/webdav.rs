//! WebDAV media library spider (`SiteType::WebDav` / `csp_WebDAV`) implementing `SpiderEngine`
//! via standard `PROPFIND` (Depth: 1), Basic Auth (from `ext` OR URL `user:pass@`),
//! `dav://`/`davs://`/`webdav://`/`webdavs://` normalization, anonymous-only LAN TLS fallback,
//! recursive folder playback, and automatic sibling subtitle discovery.

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use core_model::{
    AppError, Category, Episode, PlaySource, PlayableStream, SiteConfig, SubtitleTrack, VodDetail,
    VodSummary,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Method;
use tracing::{debug, warn};
use url::Url;

use crate::cms::{format_err_chain, is_tls_error_msg};
use crate::SpiderEngine;

const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "flv", "ts", "m3u8", "webm", "m4v", "rmvb", "wmv",
];
const SUBTITLE_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt"];

/// WebDAV credentials extracted from `SiteConfig.ext` or URL `user:pass@` (never logged in plaintext).
#[derive(Clone, Default)]
struct WebDavAuth {
    username: Option<String>,
    password: Option<String>,
    root_path: String,
}

impl WebDavAuth {
    fn from_site(site: &SiteConfig) -> Self {
        let mut auth = Self::default();
        if let Some(serde_json::Value::Object(map)) = &site.ext {
            auth.username = map
                .get("username")
                .or_else(|| map.get("user"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            auth.password = map
                .get("password")
                .or_else(|| map.get("pass"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            if let Some(root) = map
                .get("root")
                .or_else(|| map.get("path"))
                .and_then(|v| v.as_str())
            {
                auth.root_path = root.trim().to_string();
            }
        }
        // Fallback: extract embedded URL credentials (`dav://user:pass@nas.local/dav/`)
        if auth.username.is_none() {
            let norm = normalize_dav_scheme(&site.api);
            if let Ok(parsed) = Url::parse(&norm) {
                if !parsed.username().is_empty() {
                    auth.username = Some(percent_decode_lossy(parsed.username()));
                    if let Some(pw) = parsed.password() {
                        auth.password = Some(percent_decode_lossy(pw));
                    }
                }
            }
        }
        auth
    }

    fn auth_header_value(&self) -> Option<String> {
        let user = self.username.as_deref()?;
        let pass = self.password.as_deref().unwrap_or("");
        let token = STANDARD.encode(format!("{user}:{pass}"));
        Some(format!("Basic {token}"))
    }
}

/// WebDAV directory entry parsed from a `PROPFIND` `<multistatus>` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavEntry {
    pub href: String,
    pub display_name: String,
    pub is_collection: bool,
    pub content_length: Option<u64>,
}

/// Spider engine for browsing and streaming videos stored on a WebDAV server / NAS.
#[derive(Clone)]
pub struct WebDavSpider {
    site: SiteConfig,
    auth: WebDavAuth,
    client: reqwest::Client,
    insecure_client: Option<reqwest::Client>,
}

impl WebDavSpider {
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let auth = WebDavAuth::from_site(&site);
        let norm_api = normalize_dav_scheme(&site.api);
        let parsed_api = Url::parse(&norm_api).ok();
        let is_local = parsed_api
            .as_ref()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");
        let allowed_authority = if auth.username.is_some() {
            parsed_api.as_ref().map(url_authority)
        } else {
            None
        };
        let make_redirect_policy = || {
            if let Some(ref allowed) = allowed_authority {
                let allowed = allowed.clone();
                reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() >= 10 {
                        attempt.error("too many redirects")
                    } else if url_authority(attempt.url()) == allowed {
                        attempt.follow()
                    } else {
                        attempt.error("blocked cross-origin redirect for WebDAV credentials")
                    }
                })
            } else {
                reqwest::redirect::Policy::limited(10)
            }
        };
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(make_redirect_policy())
            .user_agent("OmniBox/0.1 (WebDAV-Spider)");
        if is_local {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|e| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("Failed to build WebDAV HTTP client: {e}"),
        })?;
        let insecure_client = if !is_local && auth.username.is_none() {
            reqwest::Client::builder()
                .timeout(timeout)
                .redirect(make_redirect_policy())
                .danger_accept_invalid_certs(true)
                .user_agent("OmniBox/0.1 (WebDAV-Spider)")
                .build()
                .ok()
        } else {
            None
        };
        let mut spider = Self::with_client(site, client);
        spider.insecure_client = insecure_client;
        Ok(spider)
    }

    pub fn with_client(site: SiteConfig, client: reqwest::Client) -> Self {
        let auth = WebDavAuth::from_site(&site);
        // `create_spider_with_timeout` may pass a shared client whose redirect policy is
        // intentionally permissive for anonymous APIs. Never reuse that policy for a
        // credentialed WebDAV site. Build a small same-authority client instead.
        let client = if auth.auth_header_value().is_some() {
            credentialed_client(&site, auth.auth_header_value().is_some(), client)
        } else {
            client
        };
        Self {
            site,
            auth,
            client,
            insecure_client: None,
        }
    }

    fn base_url(&self) -> Result<Url, AppError> {
        let mut raw = normalize_dav_scheme(&self.site.api);
        if !raw.ends_with('/') {
            raw.push('/');
        }
        let mut base = Url::parse(&raw).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid WebDAV base URL: {e}"),
        })?;
        // Strip embedded credentials from URL once extracted into Authorization header
        let _ = base.set_username("");
        let _ = base.set_password(None);
        if !self.auth.root_path.is_empty() {
            let trimmed = self.auth.root_path.trim_start_matches('/');
            let joined = base.join(trimmed).map_err(|_| AppError::Spider {
                site_key: self.site.key.clone(),
                message: "Invalid WebDAV root".into(),
            })?;
            if joined.origin() != base.origin()
                || !joined.username().is_empty()
                || joined.password().is_some()
            {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "WebDAV root must stay on the configured server".into(),
                });
            }
            base = joined;
        }
        Ok(base)
    }

    fn resolve_target_url(&self, href_or_rel: &str) -> Result<Url, AppError> {
        let trimmed = href_or_rel.trim();
        let norm = normalize_dav_scheme(trimmed);
        if norm.starts_with("http://") || norm.starts_with("https://") {
            let mut u = Url::parse(&norm).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("Invalid WebDAV URL: {e}"),
            })?;
            let _ = u.set_username("");
            let _ = u.set_password(None);
            return Ok(u);
        }
        let base = self.base_url()?;
        if trimmed.is_empty() || trimmed == "/" {
            return Ok(base);
        }
        let mut target = base.join(trimmed).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Failed to join WebDAV path: {e}"),
        })?;
        let _ = target.set_username("");
        let _ = target.set_password(None);
        Ok(target)
    }

    async fn propfind_with_client(
        &self,
        client: &reqwest::Client,
        target: &Url,
        depth: &str,
    ) -> Result<Vec<DavEntry>, AppError> {
        let method = Method::from_bytes(b"PROPFIND").map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid PROPFIND method: {e}"),
        })?;

        // Repository `hosts` entries are DNS conveniences for anonymous sources. Applying one
        // to a Basic-auth request would send the credential to a different endpoint, even when
        // the HTTP Host header is restored. Keep the configured authority byte-for-byte.
        let (rewritten, orig_host) = if self.auth.auth_header_value().is_some() {
            (target.to_string(), None)
        } else {
            core_model::hosts::resolve_host_override(target.as_str())
        };
        debug!(target: "core_spider", site = %self.site.key, path = %target.path(), "WebDAV PROPFIND");

        let mut req = client
            .request(method, &rewritten)
            .header("Depth", depth)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(
                r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:displayname/><d:resourcetype/><d:getcontentlength/></d:prop></d:propfind>"#,
            );

        if let Some(host) = orig_host {
            req = req.header("Host", host);
        }
        if let Some(auth_val) = self.auth.auth_header_value() {
            if let Ok(base) = self.base_url() {
                if url_authority(target) == url_authority(&base) {
                    req = req.header("Authorization", auth_val);
                }
            }
        }

        let resp = req.send().await.map_err(|e| {
            let chain = format_err_chain(&e.without_url());
            warn!(target: "core_spider", site = %self.site.key, error = %chain, "WebDAV PROPFIND failed");
            AppError::Network(format!("WebDAV request failed: {chain}"))
        })?;

        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("WebDAV HTTP {}", resp.status()),
            });
        }

        let xml = resp
            .text()
            .await
            .map_err(|e| AppError::Network(format!("Failed reading WebDAV XML: {e}")))?;

        let mut entries = parse_propfind_xml(&self.site.key, &xml)?;
        if depth != "0" {
            let req_path = percent_decode_lossy(target.path())
                .trim_end_matches('/')
                .to_string();
            entries.retain(|entry| {
                let ep = percent_decode_lossy(&entry.href)
                    .trim_end_matches('/')
                    .to_string();
                ep != req_path
            });
        }
        Ok(entries)
    }

    async fn propfind(&self, target: &Url) -> Result<Vec<DavEntry>, AppError> {
        match self.propfind_with_client(&self.client, target, "1").await {
            Ok(entries) => Ok(entries),
            Err(first_err) => {
                if target.query().is_none() && is_tls_error_msg(&first_err.to_string()) {
                    if let Some(ref insecure) = self.insecure_client {
                        if let Ok(entries) = self.propfind_with_client(insecure, target, "1").await
                        {
                            return Ok(entries);
                        }
                    }
                }
                Err(first_err)
            }
        }
    }

    fn entries_to_vods(&self, entries: &[DavEntry]) -> Vec<VodSummary> {
        entries
            .iter()
            .filter(|e| e.is_collection || is_video_file(&e.display_name, &e.href))
            .map(|e| {
                // Ensure folder vod_id always carries trailing `/` so detail() detects folders cleanly
                let vod_id = if e.is_collection && !e.href.ends_with('/') {
                    format!("{}/", e.href)
                } else {
                    e.href.clone()
                };
                let remarks = if e.is_collection {
                    "文件夹".to_string()
                } else {
                    format_size(e.content_length)
                };
                VodSummary {
                    site_key: self.site.key.clone(),
                    vod_id,
                    title: e.display_name.clone(),
                    poster: String::new(),
                    remarks,
                    year: None,
                }
            })
            .collect()
    }
}

#[async_trait]
impl SpiderEngine for WebDavSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let root = self.base_url()?;
        let entries = self.propfind(&root).await?;

        let categories: Vec<Category> = entries
            .iter()
            .filter(|e| e.is_collection)
            .map(|e| Category {
                type_id: if e.href.ends_with('/') {
                    e.href.clone()
                } else {
                    format!("{}/", e.href)
                },
                type_name: e.display_name.clone(),
                filters: Vec::new(),
            })
            .collect();

        let items = self.entries_to_vods(&entries);
        Ok((categories, items))
    }

    async fn category(
        &self,
        tid: &str,
        _page: u32,
        _filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let target = self.resolve_target_url(tid)?;
        let entries = self.propfind(&target).await?;
        Ok(self.entries_to_vods(&entries))
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let target = self.resolve_target_url(vod_id)?;
        let mut is_dir = vod_id.ends_with('/');
        if !is_dir && !is_video_file(&file_name_from_href(vod_id), vod_id) {
            // Confirm via PROPFIND Depth: 0 if server omits trailing slashes on collections
            if let Ok(meta) = self.propfind_with_client(&self.client, &target, "0").await {
                if meta.first().is_some_and(|e| e.is_collection) {
                    is_dir = true;
                }
            }
        }

        let (title, episodes) = if is_dir {
            let entries = self.propfind(&target).await?;
            let mut eps: Vec<Episode> = Vec::new();
            for e in &entries {
                if !e.is_collection && is_video_file(&e.display_name, &e.href) {
                    let ep_url = self
                        .resolve_target_url(&e.href)
                        .map(|u| u.to_string())
                        .unwrap_or_else(|_| e.href.clone());
                    eps.push(Episode {
                        name: e.display_name.clone(),
                        url: ep_url,
                    });
                }
            }
            // If folder only contains season subfolders, descend 1 level to collect episodes!
            if eps.is_empty() {
                for sub in entries.iter().filter(|e| e.is_collection).take(8) {
                    if let Ok(sub_url) = self.resolve_target_url(&sub.href) {
                        if let Ok(sub_entries) = self.propfind(&sub_url).await {
                            for se in sub_entries {
                                if !se.is_collection && is_video_file(&se.display_name, &se.href) {
                                    let ep_url = self
                                        .resolve_target_url(&se.href)
                                        .map(|u| u.to_string())
                                        .unwrap_or_else(|_| se.href.clone());
                                    eps.push(Episode {
                                        name: format!("{} / {}", sub.display_name, se.display_name),
                                        url: ep_url,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            eps.sort_by(|a, b| a.name.cmp(&b.name));
            (file_name_from_href(vod_id), eps)
        } else {
            let name = file_name_from_href(vod_id);
            (
                name.clone(),
                vec![Episode {
                    name,
                    url: target.to_string(),
                }],
            )
        };

        Ok(VodDetail {
            summary: VodSummary {
                site_key: self.site.key.clone(),
                vod_id: vod_id.to_string(),
                title,
                poster: String::new(),
                remarks: format!("WebDAV · {} 集", episodes.len()),
                year: None,
            },
            director: None,
            actors: None,
            area: Some("WebDAV".into()),
            content: Some(format!(
                "WebDAV 路径：{}",
                percent_decode_lossy(target.path())
            )),
            play_sources: vec![PlaySource {
                flag: "WebDAV直连".into(),
                episodes,
            }],
        })
    }

    async fn search(&self, keyword: &str, _page: u32) -> Result<Vec<VodSummary>, AppError> {
        let needle = keyword.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let root = self.base_url()?;
        let entries = self.propfind(&root).await?;
        let mut results: Vec<VodSummary> = self
            .entries_to_vods(&entries)
            .into_iter()
            .filter(|v| v.title.to_ascii_lowercase().contains(&needle))
            .collect();

        // Also search immediate child folders (1 level deep) so TV/Movie subfolders are searchable.
        for dir in entries.into_iter().filter(|e| e.is_collection).take(12) {
            if let Ok(dir_url) = self.resolve_target_url(&dir.href) {
                if let Ok(children) = self.propfind(&dir_url).await {
                    results.extend(
                        self.entries_to_vods(&children)
                            .into_iter()
                            .filter(|v| v.title.to_ascii_lowercase().contains(&needle)),
                    );
                }
            }
        }
        Ok(results)
    }

    async fn resolve_play_url(&self, _flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let target = self.resolve_target_url(url)?;
        let mut headers = HashMap::new();
        if let Some(auth) = self.auth.auth_header_value() {
            if let Ok(base) = self.base_url() {
                if url_authority(&target) == url_authority(&base) {
                    headers.insert("Authorization".to_string(), auth);
                }
            }
        }

        // Best-effort sibling subtitle discovery (same stem with .srt / .ass / .vtt).
        let mut subtitles = Vec::new();
        if let Ok(parent) = target.join("./") {
            if let Ok(siblings) = self.propfind(&parent).await {
                let video_stem = file_stem(&file_name_from_href(target.path()));
                for sib in siblings {
                    if !sib.is_collection && is_subtitle_file(&sib.display_name, &sib.href) {
                        let sib_stem = file_stem(&sib.display_name);
                        if sib_stem.starts_with(&video_stem) || video_stem.starts_with(&sib_stem) {
                            if let Ok(sub_url) = self.resolve_target_url(&sib.href) {
                                let format = file_extension(&sib.display_name);
                                subtitles.push(SubtitleTrack {
                                    url: sub_url.to_string(),
                                    name: sib.display_name,
                                    lang: None,
                                    format,
                                });
                            }
                        }
                    }
                }
            }
        }

        Ok(PlayableStream {
            url: target.to_string(),
            headers,
            subtitles,
            danmaku: Vec::new(),
            is_live: false,
        })
    }
}

/// Normalizes `dav://`, `webdav://` -> `http://` and `davs://`, `webdavs://` -> `https://`.
pub fn normalize_dav_scheme(raw: &str) -> String {
    let t = raw.trim();
    if let Some(rest) = t
        .strip_prefix("davs://")
        .or_else(|| t.strip_prefix("DAVS://"))
        .or_else(|| t.strip_prefix("webdavs://"))
        .or_else(|| t.strip_prefix("WEBDAVS://"))
    {
        return format!("https://{rest}");
    }
    if let Some(rest) = t
        .strip_prefix("dav://")
        .or_else(|| t.strip_prefix("DAV://"))
        .or_else(|| t.strip_prefix("webdav://"))
        .or_else(|| t.strip_prefix("WEBDAV://"))
    {
        return format!("http://{rest}");
    }
    t.to_string()
}

/// Parses a WebDAV `<multistatus>` XML response into a vector of [`DavEntry`].
/// Accumulates all text/entity chunks inside `<href>` and `<displayname>` so filenames
/// containing `&amp;` (e.g. `Fast & Furious.mkv`) are never truncated!
pub fn parse_propfind_xml(site_key: &str, xml: &str) -> Result<Vec<DavEntry>, AppError> {
    let mut reader = Reader::from_str(xml.trim());
    reader.config_mut().trim_text(false);

    let mut entries = Vec::new();
    let mut current: Option<DavEntry> = None;
    let mut active_tag: Option<String> = None;
    let mut in_resourcetype = false;
    let mut text_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = local_name(e.name().as_ref());
                match local.as_str() {
                    "response" => {
                        current = Some(DavEntry {
                            href: String::new(),
                            display_name: String::new(),
                            is_collection: false,
                            content_length: None,
                        });
                    }
                    "resourcetype" => in_resourcetype = true,
                    "collection" if in_resourcetype => {
                        if let Some(entry) = current.as_mut() {
                            entry.is_collection = true;
                        }
                    }
                    _ if current.is_some() => {
                        active_tag = Some(local);
                        text_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let local = local_name(e.name().as_ref());
                if local == "collection" && in_resourcetype {
                    if let Some(entry) = current.as_mut() {
                        entry.is_collection = true;
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if active_tag.is_some() {
                    let val = e
                        .unescape()
                        .map(|v| v.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(e.as_ref()).into_owned());
                    text_buf.push_str(&val);
                }
            }
            Ok(Event::CData(e)) => {
                if active_tag.is_some() {
                    text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }
            Ok(Event::End(ref e)) => {
                let local = local_name(e.name().as_ref());
                match local.as_str() {
                    "resourcetype" => in_resourcetype = false,
                    "response" => {
                        if let Some(mut entry) = current.take() {
                            if entry.display_name.is_empty() {
                                entry.display_name = file_name_from_href(&entry.href);
                            }
                            if !entry.href.is_empty() {
                                entries.push(entry);
                            }
                        }
                    }
                    _ => {
                        if let (Some(entry), Some(tag)) = (current.as_mut(), active_tag.as_deref())
                        {
                            if tag == local {
                                let val = text_buf.trim().to_string();
                                match tag {
                                    "href" => entry.href = val,
                                    "displayname" => entry.display_name = val,
                                    "getcontentlength" => {
                                        entry.content_length = val.parse::<u64>().ok()
                                    }
                                    _ => {}
                                }
                            }
                        }
                        active_tag = None;
                        text_buf.clear();
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(AppError::Spider {
                    site_key: site_key.to_string(),
                    message: format!("Malformed WebDAV XML: {err}"),
                });
            }
            _ => {}
        }
    }

    Ok(entries)
}

fn url_authority(url: &Url) -> (String, String, u16) {
    (
        url.scheme().to_ascii_lowercase(),
        url.host_str().unwrap_or_default().to_ascii_lowercase(),
        url.port_or_known_default().unwrap_or(80),
    )
}

fn credentialed_client(
    site: &SiteConfig,
    _has_auth: bool,
    fallback: reqwest::Client,
) -> reqwest::Client {
    let normalized = normalize_dav_scheme(&site.api);
    let parsed = Url::parse(&normalized).ok();
    let Some(allowed) = parsed.as_ref().map(url_authority) else {
        return fallback;
    };
    let local = parsed
        .as_ref()
        .and_then(|url| url.host_str())
        .is_some_and(|host| {
            host.eq_ignore_ascii_case("127.0.0.1")
                || host.eq_ignore_ascii_case("localhost")
                || host == "::1"
        });
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("too many redirects")
        } else if url_authority(attempt.url()) == allowed {
            attempt.follow()
        } else {
            attempt.error("blocked cross-origin redirect for WebDAV credentials")
        }
    });
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(policy)
        .user_agent("OmniBox/0.1 (WebDAV-Spider)");
    if local {
        builder = builder.no_proxy();
    }
    builder.build().unwrap_or(fallback)
}

fn local_name(raw: &[u8]) -> String {
    let full = String::from_utf8_lossy(raw);
    full.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(&full)
        .to_ascii_lowercase()
}

fn file_name_from_href(href: &str) -> String {
    let trimmed = href.trim_end_matches('/');
    let raw = trimmed.rsplit('/').next().unwrap_or(trimmed);
    percent_decode_lossy(raw)
}

fn percent_decode_lossy(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_extension(name: &str) -> Option<String> {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
}

fn file_stem(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(stem, _)| stem.to_ascii_lowercase())
        .unwrap_or_else(|| name.to_ascii_lowercase())
}

fn is_video_file(name: &str, href: &str) -> bool {
    file_extension(name)
        .or_else(|| file_extension(href))
        .is_some_and(|ext| VIDEO_EXTS.contains(&ext.as_str()))
}

fn is_subtitle_file(name: &str, href: &str) -> bool {
    file_extension(name)
        .or_else(|| file_extension(href))
        .is_some_and(|ext| SUBTITLE_EXTS.contains(&ext.as_str()))
}

fn format_size(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) if b >= 1024 * 1024 * 1024 => format!("{:.2} GB", b as f64 / 1073741824.0),
        Some(b) if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / 1048576.0),
        Some(b) if b >= 1024 => format!("{:.0} KB", b as f64 / 1024.0),
        Some(b) => format!("{b} B"),
        None => "视频".to_string(),
    }
}
