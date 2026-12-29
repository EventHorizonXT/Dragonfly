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

#[derive(Debug, Clone)]
struct BridgeEndpointBinding {
    bridge_gen: u64,
    authority: (String, String, u16),
    canonical_origin: String,
    pin: String,
    require_live_slot: bool,
}

fn url_authority(url: &Url) -> (String, String, u16) {
    (
        url.scheme().to_ascii_lowercase(),
        url.host_str().unwrap_or_default().to_ascii_lowercase(),
        url.port_or_known_default().unwrap_or(80),
    )
}

/// Spider implementation supporting MacCMS v10 JSON, CMS XML, legacy type=2, and TVBox T4 HTTP protocols.
#[derive(Clone)]
pub struct CmsSpider {
    site: SiteConfig,
    format: CmsFormat,
    client: reqwest::Client,
    insecure_client: Option<reqwest::Client>,
    bridge_binding: Option<BridgeEndpointBinding>,
}

impl CmsSpider {
    /// Creates a new `CmsSpider` with a default HTTP client and timeout.
    /// Automatically bypasses system proxies for loopback (`127.0.0.1` / `localhost`) endpoints.
    pub fn new(site: SiteConfig, timeout: Duration) -> Result<Self, AppError> {
        let binding = site
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("x-bridge-pin"))
            .and_then(|(_, pin)| {
                Url::parse(&site.api).ok().map(|u| BridgeEndpointBinding {
                    bridge_gen: 0,
                    authority: url_authority(&u),
                    canonical_origin: crate::normalize_remote_jar_bridge_origin(&site.api),
                    pin: pin.clone(),
                    require_live_slot: false,
                })
            });
        Self::new_internal(site, timeout, binding)
    }

    /// R4-HIG-08 + R6-HIG-02 + R7-HIG-04: Creates a LAN Android T4 bridge spider strictly bound to
    /// `(bridge_gen, expected_origin, expected_pin)` — bypasses repo `hosts` overrides, disables
    /// insecure TLS fallback, blocks cross-origin redirects, and verifies the live bridge generation
    /// before every RPC and before marking the bridge verified!
    pub fn new_bridged_t4(
        mut site: SiteConfig,
        timeout: Duration,
        bridge_gen: u64,
        expected_origin: String,
        expected_pin: String,
    ) -> Result<Self, AppError> {
        site.site_type = SiteType::WebDav;
        let parsed = Url::parse(&site.api).map_err(|e| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("Invalid bridged T4 URL '{}': {e}", site.api),
        })?;
        let binding = BridgeEndpointBinding {
            bridge_gen,
            authority: url_authority(&parsed),
            canonical_origin: expected_origin,
            pin: expected_pin,
            require_live_slot: true,
        };
        Self::new_internal(site, timeout, Some(binding))
    }

    fn new_internal(
        site: SiteConfig,
        timeout: Duration,
        bridge_binding: Option<BridgeEndpointBinding>,
    ) -> Result<Self, AppError> {
        let effective_timeout = site
            .timeout_secs
            .map(|s| Duration::from_secs(s.clamp(3, 60) as u64))
            .unwrap_or(timeout);
        let is_local = Url::parse(&site.api)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");
        // R5-HIG-01 + R6-HIG-02: When talking to a paired bridge or carrying `X-Bridge-Pin`,
        // block ALL cross-authority redirects AND disable insecure TLS cert bypass!
        let bridge_authority = bridge_binding.as_ref().map(|b| b.authority.clone());
        let make_redirect_policy = || {
            if let Some(ref allowed) = bridge_authority {
                let allowed = allowed.clone();
                reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() >= 10 {
                        attempt.error("too many redirects")
                    } else if url_authority(attempt.url()) == allowed {
                        attempt.follow()
                    } else {
                        attempt.error("blocked cross-origin redirect for bridge credentials")
                    }
                })
            } else {
                reqwest::redirect::Policy::limited(10)
            }
        };
        let mut builder = reqwest::Client::builder()
            .timeout(effective_timeout)
            .redirect(make_redirect_policy())
            .user_agent(DEFAULT_USER_AGENT);
        if is_local {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|e| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("Failed to build HTTP client: {e}"),
        })?;
        // R6-HIG-02 (P0): NEVER build `danger_accept_invalid_certs(true)` client for bridge endpoints!
        let insecure_client = if !is_local && bridge_binding.is_none() {
            reqwest::Client::builder()
                .timeout(effective_timeout)
                .redirect(make_redirect_policy())
                .danger_accept_invalid_certs(true)
                .user_agent(DEFAULT_USER_AGENT)
                .build()
                .ok()
        } else {
            None
        };
        let mut spider = Self::with_client(site, client)?;
        spider.insecure_client = insecure_client;
        spider.bridge_binding = bridge_binding;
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
            bridge_binding: None,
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
        // R6-HIG-02 (P0): NEVER apply untrusted subscription `hosts` overrides to paired LAN bridge
        // endpoints so a repo's `hosts` map cannot divert `X-Bridge-Pin` to an attacker IP!
        let (rewritten_api, orig_host) = if self.bridge_binding.is_some() {
            (self.site.api.clone(), None)
        } else {
            core_model::hosts::resolve_host_override(&self.site.api)
        };
        let mut url = Url::parse(&rewritten_api).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Invalid CMS API URL '{}': {e}", self.site.api),
        })?;
        if let Some(ref binding) = self.bridge_binding {
            if url_authority(&url) != binding.authority {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "桥接目标地址与绑定节点不一致，已拒绝发送配对凭据".into(),
                });
            }
        }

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

    /// R5-HIG-01 (P0): Extracts headers safe to propagate to media playback / CDN hosts,
    /// ALWAYS stripping LAN bridge auth headers (`X-Bridge-Pin`) so paired bridge credentials
    /// NEVER leave the paired bridge RPC endpoint!
    fn extract_media_headers(&self) -> HashMap<String, String> {
        let mut headers = self.extract_site_headers();
        headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
        headers
    }

    async fn fetch_text_with_client(
        &self,
        client: &reqwest::Client,
        url: &Url,
        orig_host: Option<&str>,
    ) -> Result<String, AppError> {
        if let Some(ref binding) = self.bridge_binding {
            // R6-HIG-02: Verify final request authority matches the exact bound bridge node.
            if url_authority(url) != binding.authority {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "桥接请求目标偏离绑定节点，已拦截".into(),
                });
            }
            // R4-HIG-08 + R7-HIG-04: Verify live bridge generation & credentials BEFORE sending!
            if binding.require_live_slot
                && !crate::is_bridge_config_matching(
                    binding.bridge_gen,
                    &binding.canonical_origin,
                    &binding.pin,
                )
            {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "局域网爬虫桥已断开或配置已变更，已取消旧请求".into(),
                });
            }
        }
        let mut req = client.get(url.clone());
        if let Some(host) = orig_host {
            req = req.header("Host", host);
        }
        for (k, v) in self.extract_site_headers() {
            if k.eq_ignore_ascii_case("x-bridge-pin") {
                if let Some(ref binding) = self.bridge_binding {
                    if url_authority(url) != binding.authority {
                        continue;
                    }
                }
            }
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
        let decoded = crate::js::crypto::decode_response_bytes(&bytes, None, ct.as_deref());
        // R7-HIG-04: Reject non-JSON or HTTP-200 business error envelopes (including string,
        // object `{"error":{"message":"..."}}`, array, bool `true`, or numeric error values!)
        if let Some(ref binding) = self.bridge_binding {
            if binding.require_live_slot {
                let val: serde_json::Value = serde_json::from_str(extract_json_slice(&decoded))
                    .map_err(|_| AppError::Spider {
                        site_key: self.site.key.clone(),
                        message: "安卓爬虫桥返回了非 JSON 内容，请确认节点地址指向 /t4".into(),
                    })?;
                if let Some(err_val) = val.get("error") {
                    let err_msg_opt: Option<String> = match err_val {
                        serde_json::Value::Null => None,
                        serde_json::Value::Bool(false) => None,
                        serde_json::Value::String(s) => {
                            let t = s.trim();
                            (!t.is_empty()).then(|| t.to_string())
                        }
                        serde_json::Value::Object(map) => {
                            let extracted = map
                                .get("message")
                                .or_else(|| map.get("msg"))
                                .or_else(|| map.get("detail"))
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned);
                            Some(
                                extracted.unwrap_or_else(|| "安卓爬虫节点返回异常状态".to_string()),
                            )
                        }
                        serde_json::Value::Array(arr) if arr.is_empty() => None,
                        _ => Some("安卓爬虫节点返回异常状态".to_string()),
                    };
                    if let Some(err_str) = err_msg_opt {
                        let guidance = if err_str.contains("订阅仓")
                            || err_str.contains("未找到站点")
                        {
                            format!("{err_str}（请先在安卓端激活对应订阅仓或选择已同步的站点）")
                        } else {
                            format!("安卓爬虫节点返回错误：{err_str}")
                        };
                        return Err(AppError::Spider {
                            site_key: self.site.key.clone(),
                            message: guidance,
                        });
                    }
                }
            }
        }
        Ok(decoded)
    }

    /// R7-HIG-04: For live LAN bridge responses, ensures the JSON payload contains the expected
    /// TVBox T4 business fields WITH STRICT VALID JSON TYPES (`class`/`list` must be arrays;
    /// `url` must be a non-empty string or non-empty array — rejecting `{"list":"不可用"}`!).
    fn validate_bridge_operation_payload(
        &self,
        body: &str,
        required_any_keys: &[&str],
    ) -> Result<(), AppError> {
        if !self
            .bridge_binding
            .as_ref()
            .is_some_and(|b| b.require_live_slot)
        {
            return Ok(());
        }
        let val: serde_json::Value =
            serde_json::from_str(extract_json_slice(body)).map_err(|_| AppError::Spider {
                site_key: self.site.key.clone(),
                message: "安卓爬虫桥返回了无效 JSON，请确认节点地址与订阅仓配置".into(),
            })?;
        let Some(obj) = val.as_object() else {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "安卓爬虫桥返回数据结构不匹配，请确认节点地址指向 /t4".into(),
            });
        };
        if let Some(c) = obj.get("class") {
            let Some(arr) = c.as_array() else {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "安卓爬虫桥返回的分类字段格式异常，请检查安卓端站点状态".into(),
                });
            };
            // R7-HIG-04: Empty `[]` is valid; a non-empty `class` array where NO entry has valid
            // `type_id` + `type_name` (e.g. `[null]` or `[{}]`) MUST be rejected!
            if !arr.is_empty() && !arr.iter().any(Self::is_valid_t4_class_entry) {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "安卓爬虫桥返回的分类项无效，请检查安卓端站点状态".into(),
                });
            }
        }
        if let Some(l) = obj.get("list") {
            let Some(arr) = l.as_array() else {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "安卓爬虫桥返回的列表字段格式异常，请检查安卓端站点状态".into(),
                });
            };
            // R7-HIG-04: Empty `[]` is a valid empty search/category result; a non-empty `list`
            // containing ONLY `null` or objects lacking valid `vod_id`/`vod_name` (e.g. `{"list":[null]}`)
            // MUST be rejected instead of silently turning into an empty list and verifying the bridge!
            if !arr.is_empty() && !arr.iter().any(Self::is_valid_t4_vod_entry) {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "安卓爬虫桥返回的影片列表项无效，请检查安卓端站点状态".into(),
                });
            }
        }
        let mut matched_valid_key = false;
        for &key in required_any_keys {
            if let Some(field) = obj.get(key) {
                let valid = match key {
                    "class" => field.as_array().is_some_and(|a| {
                        a.is_empty() || a.iter().any(Self::is_valid_t4_class_entry)
                    }),
                    "list" => field
                        .as_array()
                        .is_some_and(|a| a.is_empty() || a.iter().any(Self::is_valid_t4_vod_entry)),
                    "url" => match field {
                        serde_json::Value::String(s) => !s.trim().is_empty(),
                        serde_json::Value::Array(arr) => !arr.is_empty(),
                        _ => false,
                    },
                    _ => !field.is_null(),
                };
                if valid {
                    matched_valid_key = true;
                }
            }
        }
        if !matched_valid_key {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "安卓爬虫桥未返回有效站点数据，请确认安卓端已激活订阅仓并同步站点".into(),
            });
        }
        Ok(())
    }

    fn is_non_empty_json_scalar(val: &serde_json::Value) -> bool {
        match val {
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Number(_) => true,
            _ => false,
        }
    }

    fn is_valid_t4_class_entry(val: &serde_json::Value) -> bool {
        let Some(map) = val.as_object() else {
            return false;
        };
        map.get("type_id")
            .is_some_and(Self::is_non_empty_json_scalar)
            && map
                .get("type_name")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
    }

    fn is_valid_t4_vod_entry(val: &serde_json::Value) -> bool {
        let Some(map) = val.as_object() else {
            return false;
        };
        map.get("vod_id")
            .is_some_and(Self::is_non_empty_json_scalar)
            && map
                .get("vod_name")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
    }

    /// R7-HIG-04: Marks the active bridge generation verified ONLY after a concrete T4 operation
    /// succeeded with valid business data matching the bound `(bridge_gen, canonical_origin, pin)`.
    fn mark_bridge_verified_if_active(&self) {
        if let Some(ref binding) = self.bridge_binding {
            if binding.require_live_slot {
                crate::mark_bridge_verified(
                    binding.bridge_gen,
                    &binding.canonical_origin,
                    &binding.pin,
                );
            }
        }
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
                    Err(e)
                        if self
                            .bridge_binding
                            .as_ref()
                            .is_some_and(|b| b.require_live_slot) =>
                    {
                        return Err(e);
                    }
                    _ => self.fetch_text(&[("ac", "list".to_string())]).await?,
                };
                self.validate_bridge_operation_payload(&body, &["class", "list"])?;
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
                self.mark_bridge_verified_if_active();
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
        if self.format == CmsFormat::TvBoxT4 {
            // R7-HIG-04: Category queries strictly consume `list`, so a class-only envelope cannot verify!
            self.validate_bridge_operation_payload(&body, &["list"])?;
        }
        let (_, items) = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_list(&self.site.key, &body)?,
            CmsFormat::Xml => parse_cms_xml_list(&self.site.key, &body)?,
        };
        self.mark_bridge_verified_if_active();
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
        if self.format == CmsFormat::TvBoxT4 {
            self.validate_bridge_operation_payload(&body, &["list"])?;
        }
        let detail = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_detail(&self.site.key, &body)?,
            CmsFormat::Xml => parse_cms_xml_detail(&self.site.key, &body)?,
        };
        self.mark_bridge_verified_if_active();
        Ok(detail)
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
        if self.format == CmsFormat::TvBoxT4 {
            self.validate_bridge_operation_payload(&body, &["list"])?;
        }
        let (_, items) = match self.format {
            CmsFormat::Json | CmsFormat::TvBoxT4 => parse_cms_json_list(&self.site.key, &body)?,
            CmsFormat::Xml => parse_cms_xml_list(&self.site.key, &body)?,
        };
        self.mark_bridge_verified_if_active();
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
            let is_live_bridge = self
                .bridge_binding
                .as_ref()
                .is_some_and(|b| b.require_live_slot);
            match self
                .fetch_text(&[("play", trimmed.to_string()), ("flag", flag.to_string())])
                .await
            {
                Ok(body) => {
                    if is_live_bridge {
                        self.validate_bridge_operation_payload(&body, &["url"])?;
                    }
                    if let Ok(mut stream) =
                        parse_js_play_response(&self.site.key, extract_json_slice(&body))
                    {
                        let mut merged = self.extract_media_headers();
                        merged.extend(stream.headers);
                        // R5-HIG-01: Defense in depth — never propagate X-Bridge-Pin into playback headers
                        merged.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                        stream.headers = merged;
                        self.mark_bridge_verified_if_active();
                        return Ok(stream);
                    } else if is_live_bridge {
                        return Err(AppError::Spider {
                            site_key: self.site.key.clone(),
                            message: "安卓爬虫节点未返回有效播放地址".into(),
                        });
                    }
                }
                Err(e) if is_live_bridge => return Err(e),
                Err(_) => {}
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
                    if let Some(mut resolved) = crate::tvbox_native::resolve_play_via_parses(
                        &[parse_cfg],
                        trimmed,
                        Duration::from_secs(6),
                    )
                    .await
                    {
                        resolved
                            .headers
                            .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                        return Ok(resolved);
                    }
                    return Ok(PlayableStream {
                        url: target,
                        headers: self.extract_media_headers(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    });
                }
            }
        }

        Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: self.extract_media_headers(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn r5_hig_01_bridged_t4_sends_pin_to_bridge_but_strips_from_media_headers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let bridge_saw_pin = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&bridge_saw_pin);

        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if req.contains("x-bridge-pin:") {
                    flag.store(true, Ordering::Release);
                }
                let body = r#"{"url":"https://cdn.foreign.example/video/index.m3u8","header":{"Referer":"https://cdn.foreign.example/"}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let mut headers = HashMap::new();
        headers.insert("X-Bridge-Pin".to_string(), "secret-pin".to_string());
        headers.insert("User-Agent".to_string(), "DragonflyTest/1.0".to_string());
        let site = SiteConfig {
            key: "bridge_site".to_string(),
            name: "Bridge".to_string(),
            site_type: SiteType::WebDav,
            api: format!("http://127.0.0.1:{port}/t4?site=bridge_site"),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers,
            searchable: true,
            quick_search: true,
            filterable: false,
            weight: 0,
        };
        let spider = CmsSpider::new(site, Duration::from_secs(5)).unwrap();
        let stream = spider.resolve_play_url("HD", "ep-1").await.unwrap();
        srv.await.unwrap();

        assert!(
            bridge_saw_pin.load(Ordering::Acquire),
            "paired T4 bridge RPC must receive X-Bridge-Pin"
        );
        assert_eq!(stream.url, "https://cdn.foreign.example/video/index.m3u8");
        assert!(
            !stream
                .headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("x-bridge-pin")),
            "media stream headers must NEVER carry X-Bridge-Pin to foreign media hosts"
        );
        assert_eq!(
            stream.headers.get("Referer").map(String::as_str),
            Some("https://cdn.foreign.example/")
        );
    }

    #[tokio::test]
    async fn r5_hig_01_bridged_t4_blocks_cross_origin_redirect_with_pin() {
        let foreign_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let foreign_port = foreign_listener.local_addr().unwrap().port();
        let foreign_hit = Arc::new(AtomicBool::new(false));
        let foreign_flag = Arc::clone(&foreign_hit);

        let foreign_srv = tokio::spawn(async move {
            if let Ok(Ok((mut sock, _))) =
                tokio::time::timeout(Duration::from_millis(400), foreign_listener.accept()).await
            {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                foreign_flag.store(true, Ordering::Release);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            }
        });

        let bridge_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bridge_port = bridge_listener.local_addr().unwrap().port();
        let bridge_srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = bridge_listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{foreign_port}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let mut headers = HashMap::new();
        headers.insert("X-Bridge-Pin".to_string(), "secret-pin".to_string());
        let site = SiteConfig {
            key: "bridge_redir".to_string(),
            name: "BridgeRedir".to_string(),
            site_type: SiteType::WebDav,
            api: format!("http://127.0.0.1:{bridge_port}/t4?site=bridge_redir"),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers,
            searchable: true,
            quick_search: true,
            filterable: false,
            weight: 0,
        };
        let spider = CmsSpider::new(site, Duration::from_secs(3)).unwrap();
        let res = spider.home().await;
        let _ = bridge_srv.await;
        let _ = foreign_srv.await;

        assert!(
            res.is_err(),
            "cross-origin 302 redirect carrying X-Bridge-Pin must fail"
        );
        assert!(
            !foreign_hit.load(Ordering::Acquire),
            "foreign redirect target must NEVER receive a request carrying X-Bridge-Pin"
        );
    }

    #[tokio::test]
    async fn r6_hig_02_and_r4_hig_08_bridge_ignores_hosts_override_disables_insecure_tls_and_fences_disconnect(
    ) {
        let _guard = crate::test_bridge_lock().lock().await;
        // 1. Register a repo host override attempting to hijack `bridge-node.local` -> `127.0.0.1`
        core_model::hosts::set_host_overrides(&["bridge-node.local=10.255.255.1".to_string()]);
        let mut headers = HashMap::new();
        headers.insert("X-Bridge-Pin".to_string(), "pin-9999".to_string());
        let https_site = SiteConfig {
            key: "bridge_https".to_string(),
            name: "BridgeHttps".to_string(),
            site_type: SiteType::WebDav,
            api: "https://bridge-node.local:9978/t4?site=bridge_https".to_string(),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: headers.clone(),
            searchable: true,
            quick_search: true,
            filterable: false,
            weight: 0,
        };
        let spider = CmsSpider::new(https_site, Duration::from_secs(3)).unwrap();
        // R6-HIG-02: Insecure TLS fallback MUST be disabled for bridge endpoints carrying PIN!
        assert!(
            spider.insecure_client.is_none(),
            "R6-HIG-02: bridge endpoint with X-Bridge-Pin must NEVER enable danger_accept_invalid_certs"
        );
        // R6-HIG-02: `build_url` MUST ignore repo host overrides and preserve exact bound host!
        let (built_url, orig_host) = spider.build_url(&[("ac", "list".to_string())]).unwrap();
        assert_eq!(built_url.host_str(), Some("bridge-node.local"));
        assert!(orig_host.is_none());
        core_model::hosts::set_host_overrides(&[]);

        // 2. R4-HIG-08: A bridged T4 spider built before Disconnect MUST refuse to send after Disconnect!
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hit_after_disconnect = Arc::new(AtomicBool::new(false));
        let hit_flag = Arc::clone(&hit_after_disconnect);
        let srv = tokio::spawn(async move {
            if let Ok(Ok((mut sock, _))) =
                tokio::time::timeout(Duration::from_millis(250), listener.accept()).await
            {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                hit_flag.store(true, Ordering::Release);
            }
        });
        let base_url = format!("http://127.0.0.1:{port}/t4");
        let origin = crate::normalize_remote_jar_bridge_origin(&base_url);
        crate::set_remote_jar_bridge(Some(base_url.clone()), Some("pin-9999".to_string()));
        let bg = crate::active_bridge_gen();
        let mut bridged_site = SiteConfig {
            key: "bridge_disc".to_string(),
            name: "BridgeDisc".to_string(),
            site_type: SiteType::WebDav,
            api: format!("{base_url}?site=bridge_disc"),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers,
            searchable: true,
            quick_search: true,
            filterable: false,
            weight: 0,
        };
        bridged_site.site_type = SiteType::WebDav;
        let bridged = CmsSpider::new_bridged_t4(
            bridged_site,
            Duration::from_secs(3),
            bg,
            origin,
            "pin-9999".to_string(),
        )
        .unwrap();
        // Disconnect happens right BEFORE the already-constructed spider issues its RPC!
        crate::set_remote_jar_bridge(None, None);
        let err = bridged.home().await;
        let _ = srv.await;
        assert!(
            err.is_err(),
            "R4-HIG-08: disconnected bridged spider must abort before sending"
        );
        assert!(
            !hit_after_disconnect.load(Ordering::Acquire),
            "R4-HIG-08: disconnected bridged spider must NEVER touch network"
        );
    }

    #[tokio::test]
    async fn r7_hig_04_bridge_only_marks_verified_after_valid_json_t4_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _guard = crate::test_bridge_lock().lock().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            let responses = [
                // 1st: HTTP 200 HTML page -> NOT T4 JSON
                ("text/html", "<html><body>Not a T4 bridge</body></html>"),
                // 2nd: HTTP 200 Android bridge string error -> MUST fail & NOT verify!
                (
                    "application/json",
                    r#"{"error":"Android 节点尚未激活订阅仓"}"#,
                ),
                // 3rd: HTTP 200 object error alongside empty list (`{"error":{"message":"未就绪"},"list":[]}`) -> MUST fail & NOT verify!
                (
                    "application/json",
                    r#"{"error":{"message":"未就绪"},"list":[]}"#,
                ),
                // 4th: HTTP 200 wrong field type (`{"list":"不可用"}`) -> MUST fail & NOT verify!
                ("application/json", r#"{"list":"不可用"}"#),
                // 5th: HTTP 200 all-null list (`{"list":[null]}`) -> MUST fail & NOT verify!
                ("application/json", r#"{"list":[null]}"#),
                // 6th: HTTP 200 list item missing vod_id/vod_name (`{"list":[{}]}`) -> MUST fail & NOT verify!
                ("application/json", r#"{"list":[{}]}"#),
                // 7th: HTTP 200 category returning class-only without list -> MUST fail & NOT verify!
                (
                    "application/json",
                    r#"{"class":[{"type_id":"1","type_name":"电影"}]}"#,
                ),
                // 8th: HTTP 200 unrelated JSON object without class/list -> MUST fail & NOT verify!
                ("application/json", r#"{"status":"ok"}"#),
                // 9th: HTTP 200 legitimate empty search array (`{"list":[]}`) -> MUST succeed & verify gen1!
                ("application/json", r#"{"list":[]}"#),
                // 10th: HTTP 200 valid T4 business JSON -> still verified!
                (
                    "application/json",
                    r#"{"class":[{"type_id":"1","type_name":"电影"}],"list":[{"vod_id":"1","vod_name":"测试"}]}"#,
                ),
                // 11th: Valid T4 business JSON for reconnected gen2!
                (
                    "application/json",
                    r#"{"class":[{"type_id":"1","type_name":"电影"}],"list":[{"vod_id":"2","vod_name":"重连测试"}]}"#,
                ),
            ];
            for (ct, body) in responses {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            }
        });

        let base_url = format!("http://127.0.0.1:{port}/t4");
        let origin = crate::normalize_remote_jar_bridge_origin(&base_url);
        crate::set_remote_jar_bridge(Some(base_url.clone()), Some("pin-704".to_string()));
        let gen1 = crate::active_bridge_gen();
        assert!(
            !crate::is_active_bridge_verified(),
            "R7-HIG-04: freshly configured bridge starts unverified"
        );
        let mut headers = HashMap::new();
        headers.insert("X-Bridge-Pin".to_string(), "pin-704".to_string());
        let bridged_site = SiteConfig {
            key: "bridge_v".to_string(),
            name: "BridgeVerify".to_string(),
            site_type: SiteType::WebDav,
            api: format!("{base_url}?site=bridge_v"),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers,
            searchable: true,
            quick_search: true,
            filterable: false,
            weight: 0,
        };
        let bridged_gen1 = CmsSpider::new_bridged_t4(
            bridged_site.clone(),
            Duration::from_secs(3),
            gen1,
            origin.clone(),
            "pin-704".to_string(),
        )
        .unwrap();

        // 1. 200 HTML -> error & unverified
        assert!(bridged_gen1.home().await.is_err());
        assert!(!crate::is_active_bridge_verified());

        // 2. 200 {"error":"Android 节点尚未激活订阅仓"} -> error with repo guidance & unverified!
        let err_repo = bridged_gen1.home().await.unwrap_err().to_string();
        assert!(
            err_repo.contains("订阅仓"),
            "R7-HIG-04: bridge business error must surface guidance: {err_repo}"
        );
        assert!(
            !crate::is_active_bridge_verified(),
            "R7-HIG-04: HTTP 200 error envelope must NOT mark bridge verified"
        );

        // 3. 200 {"error":{"message":"未就绪"},"list":[]} -> object error MUST reject & stay unverified!
        let err_obj = bridged_gen1
            .search("test", 1)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err_obj.contains("未就绪"),
            "R7-HIG-04: object-shaped error must be extracted and rejected: {err_obj}"
        );
        assert!(!crate::is_active_bridge_verified());

        // 4. 200 {"list":"不可用"} -> invalid list field type MUST reject & stay unverified!
        assert!(
            bridged_gen1.search("test", 1).await.is_err(),
            "R7-HIG-04: string list field must be rejected rather than coerced to empty array"
        );
        assert!(!crate::is_active_bridge_verified());

        // 5. 200 {"list":[null]} -> invalid array elements MUST reject & stay unverified!
        assert!(
            bridged_gen1.search("test", 1).await.is_err(),
            "R7-HIG-04: list containing only null entries must NOT verify bridge"
        );
        assert!(!crate::is_active_bridge_verified());

        // 6. 200 {"list":[{}]} -> items missing vod_id/vod_name MUST reject & stay unverified!
        assert!(
            bridged_gen1.search("test", 1).await.is_err(),
            "R7-HIG-04: list items without valid vod_id & vod_name must NOT verify bridge"
        );
        assert!(!crate::is_active_bridge_verified());

        // 7. 200 category returning class-only without list -> MUST reject & stay unverified!
        assert!(
            bridged_gen1
                .category("1", 1, &HashMap::new())
                .await
                .is_err(),
            "R7-HIG-04: category response lacking list must NOT verify bridge"
        );
        assert!(!crate::is_active_bridge_verified());

        // 8. 200 {"status":"ok"} lacking T4 structure -> error & unverified!
        assert!(bridged_gen1.home().await.is_err());
        assert!(!crate::is_active_bridge_verified());

        // 9. 200 {"list":[]} legitimate empty search -> succeeds AND verifies gen1!
        let empty_ok = bridged_gen1.search("nobody", 1).await.unwrap();
        assert!(empty_ok.is_empty());
        assert!(
            crate::is_active_bridge_verified(),
            "R7-HIG-04: legitimate empty search array must mark matching bridge verified"
        );

        // 10. 200 valid T4 JSON -> succeeds & remains verified!
        assert!(bridged_gen1.home().await.is_ok());
        assert!(
            crate::is_active_bridge_verified(),
            "R7-HIG-04: valid T4 JSON payload must mark matching bridge generation verified"
        );

        // 5. Reconnecting to the EXACT SAME (origin, pin) bumps bridge_gen -> gen1 MUST NOT re-verify gen2!
        crate::set_remote_jar_bridge(Some(base_url.clone()), Some("pin-704".to_string()));
        let gen2 = crate::active_bridge_gen();
        assert_ne!(gen1, gen2);
        assert!(!crate::is_active_bridge_verified());
        // Direct late verification mark from gen1 is rejected!
        crate::mark_bridge_verified(gen1, &origin, "pin-704");
        assert!(
            !crate::is_active_bridge_verified(),
            "R7-HIG-04: stale bridge_gen1 must NEVER re-verify reconnected gen2 with same URL+PIN"
        );
        // And bridged_gen1 itself refuses to send!
        assert!(bridged_gen1.home().await.is_err());

        // Fresh gen2 spider succeeds & verifies gen2!
        let bridged_gen2 = CmsSpider::new_bridged_t4(
            bridged_site,
            Duration::from_secs(3),
            gen2,
            origin,
            "pin-704".to_string(),
        )
        .unwrap();
        assert!(bridged_gen2.home().await.is_ok());
        assert!(crate::is_active_bridge_verified());

        crate::set_remote_jar_bridge(None, None);
        assert!(!crate::is_active_bridge_verified());
        let _ = srv.await;
    }
}
