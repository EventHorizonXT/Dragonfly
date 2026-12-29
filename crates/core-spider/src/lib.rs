//! Data source engine for OmniBox.
//!
//! Supports:
//! - Apple CMS v10 JSON & CMS XML (`CmsSpider`)
//! - Sandboxed QuickJS CatVod / `drpy` JS scripts (`JsSpider`)
//! - WebDAV media libraries (`WebDavSpider`)
//! - Cloud drive / NetDisk providers (`NetDiskSpider`: Quark / Aliyun Drive)
//! - Concurrent streaming aggregate search (`AggregateSearcher`)

pub mod cloud_qr;
pub mod cms;
#[cfg(target_os = "ios")]
pub mod ios_jvm;
pub mod jar;
pub mod js;
pub mod netdisk;
pub mod search;
pub mod tvbox_native;
pub mod webdav;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use core_model::{AppError, Category, PlayableStream, SiteConfig, SiteType, VodDetail, VodSummary};
use core_storage::Storage;

pub use cloud_qr::{
    poll_cloud_qr_login, start_cloud_qr_login, CloudQrPollResult, CloudQrProvider, CloudQrSession,
};
pub use cms::{
    parse_cms_json_detail, parse_cms_json_list, parse_cms_xml_detail, parse_cms_xml_list,
    parse_play_sources, CmsFormat, CmsSpider,
};
pub use jar::{
    active_spider_jar, cancel_jar_qr_request, clear_pending_jar_qr, effective_jar_for_site,
    is_local_jar_runtime_available, jar_runtime_dirs, local_jar_runtime_summary,
    parse_jar_player_response, pending_jar_qr, poll_jar_qr_for_request, set_active_spider_jar,
    set_jar_runtime_dirs, sync_jar_cloud_credentials, with_jar_qr_scope, with_jar_qr_scope_tracked,
    JarSpider, PendingJarQr,
};
pub use js::{
    JsPermissions, JsSandboxConfig, JsSpider, DEFAULT_JS_EXEC_TIMEOUT, DEFAULT_JS_MEMORY_LIMIT,
};
pub use netdisk::{
    global_cloud_credentials, resolve_quark_uc_share_detail, sanitize_header_secret,
    set_global_cloud_credentials, CloudDriveCredentials, NetDiskProvider, NetDiskSpider,
};
pub use search::{AggregateSearchConfig, AggregateSearcher, SearchTarget};
pub use tvbox_native::{
    detect_native_csp, extract_player_aaaa_or_media_url, looks_like_direct_stream,
    resolve_play_via_parses, should_try_external_parses, AlistSpider, AppGetSpider, AppYsV2Spider,
    BiliSpider, DoubanSpider, NativeCspKind, XbpqSpider, XyqHikerSpider,
};
pub use webdav::{normalize_dav_scheme, parse_propfind_xml, DavEntry, WebDavSpider};

/// Optional LAN Android T4 Spider Bridge URL (`http://<android-lan-ip>:9978/t4`) so non-Android
/// hosts (macOS / Windows / Linux / iOS) can transparently execute Android-only `csp_*Guard` JAR sites
/// hosted by a Dragonfly Android phone/TV on the same Wi-Fi network.
#[derive(Debug, Clone, Default)]
pub struct RemoteJarBridgeConfig {
    pub bridge_gen: u64,
    pub base_url: String,
    pub pin: String,
}

fn bridge_gen_seq() -> &'static std::sync::atomic::AtomicU64 {
    static SEQ: OnceLock<std::sync::atomic::AtomicU64> = OnceLock::new();
    SEQ.get_or_init(|| std::sync::atomic::AtomicU64::new(0))
}

fn remote_bridge_slot() -> &'static RwLock<Option<RemoteJarBridgeConfig>> {
    static SLOT: OnceLock<RwLock<Option<RemoteJarBridgeConfig>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn verified_bridge_slot() -> &'static RwLock<Option<(u64, String, String)>> {
    static SLOT: OnceLock<RwLock<Option<(u64, String, String)>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

/// R4-HIG-01 + R5-HIG-04: Parses, validates, and canonicalizes a LAN Android T4 bridge URL into
/// `(canonical_url, canonical_origin)` where `canonical_origin` is `scheme://host:port/trimmed-path[?query]`.
/// - Case-insensitively normalizes `HTTP://` / `HTTPS://` (never prepending `http://` onto `HTTPS://`!)
/// - Rejects empty input, whitespace/control chars, unsupported schemes (`ftp://`, `file://`, etc.),
///   missing/invalid hosts, or embedded userinfo credentials.
pub fn parse_and_normalize_bridge_url(raw: &str) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请先填写安卓节点地址".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("安卓节点地址包含空白或非法字符，请检查后重试".to_string());
    }
    let had_explicit_scheme = trimmed.contains("://");
    let candidate = if let Some((scheme_raw, rest)) = trimmed.split_once("://") {
        let scheme_low = scheme_raw.to_ascii_lowercase();
        if scheme_low != "http" && scheme_low != "https" {
            return Err("安卓节点地址仅支持 http:// 或 https:// 协议".to_string());
        }
        if rest.is_empty() || rest.starts_with('/') {
            return Err("安卓节点地址格式无效，请填写如 http://192.168.1.8:9978".to_string());
        }
        format!("{scheme_low}://{rest}")
    } else {
        if !trimmed.starts_with('[') {
            if let Some((before_colon, after_colon)) = trimmed.split_once(':') {
                let port_token = after_colon.split(['/', '?', '#']).next().unwrap_or("");
                if before_colon.is_empty()
                    || before_colon.contains('/')
                    || port_token.is_empty()
                    || port_token.parse::<u16>().is_err()
                {
                    return Err(
                        "安卓节点地址格式无效，请填写 http:// 或 https:// 开头的有效地址"
                            .to_string(),
                    );
                }
            }
        }
        format!("http://{trimmed}")
    };

    let parsed = url::Url::parse(&candidate)
        .map_err(|_| "安卓节点地址格式无效，请检查主机名与端口".to_string())?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("安卓节点地址仅支持 http:// 或 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("安卓节点地址不支持内嵌账号密码，请使用安全配对码（PIN）".to_string());
    }
    let host = parsed
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "安卓节点地址缺少有效主机名或 IP".to_string())?;
    let host_low = host.to_ascii_lowercase();
    if !had_explicit_scheme
        && parsed.port().is_none()
        && host_low != "localhost"
        && !host_low.contains('.')
        && !host_low.starts_with('[')
    {
        return Err(
            "安卓节点地址格式无效，请填写完整 IP 或域名（如 http://192.168.1.8:9978）".to_string(),
        );
    }
    let port = parsed.port_or_known_default().unwrap_or(80);
    let raw_path = parsed.path().trim_end_matches('/');
    // R6-HIG-04: Bare Android bridge root URLs (`http://192.168.1.8:9978` or `/`) point to the
    // LAN push HTML page rather than `/t4`; normalize empty/root paths to `/t4` while preserving
    // any explicit non-root custom path (e.g. `/t4`, `/custom/t4`, `/api`).
    let path = if raw_path.is_empty() { "/t4" } else { raw_path };

    let mut canonical_url = if parsed.port().is_some() {
        format!("{scheme}://{host_low}:{port}{path}")
    } else {
        format!("{scheme}://{host_low}{path}")
    };
    let mut canonical_origin = format!("{scheme}://{host_low}:{port}{path}");
    if let Some(q) = parsed.query() {
        if !q.is_empty() {
            canonical_url.push('?');
            canonical_url.push_str(q);
            canonical_origin.push('?');
            canonical_origin.push_str(q);
        }
    }
    Ok((canonical_url, canonical_origin))
}

/// R4-HIG-01: Canonicalizes a LAN Android T4 bridge URL into a normalized node identity
/// (`scheme://host:port/trimmed-path`) so saved PIN credentials stay strictly bound to one node
/// and are NEVER forwarded across different hosts, ports, schemes, or paths.
pub fn normalize_remote_jar_bridge_origin(raw: &str) -> String {
    parse_and_normalize_bridge_url(raw)
        .map(|(_, origin)| origin)
        .unwrap_or_default()
}

/// Configures (or clears when empty) the LAN Android T4 Spider Bridge endpoint, bumping a strictly
/// monotonic `bridge_gen` and clearing any prior live-verification mark so even reconnecting to
/// the same `(origin, pin)` cannot be falsely verified by a late response from an earlier session (R7-HIG-04).
pub fn set_remote_jar_bridge(base_url: Option<String>, pin: Option<String>) {
    let next_gen = bridge_gen_seq()
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
        .wrapping_add(1);
    let parsed = base_url
        .and_then(|s| parse_and_normalize_bridge_url(&s).ok())
        .map(|(u, _)| RemoteJarBridgeConfig {
            bridge_gen: next_gen,
            base_url: u,
            pin: pin.unwrap_or_default().trim().to_string(),
        });
    if let Ok(mut guard) = remote_bridge_slot().write() {
        *guard = parsed;
    }
    if let Ok(mut vguard) = verified_bridge_slot().write() {
        *vguard = None;
    }
}

/// R7-HIG-04: Returns the current active bridge generation (`0` when disconnected).
pub fn active_bridge_gen() -> u64 {
    remote_jar_bridge().map(|b| b.bridge_gen).unwrap_or(0)
}

/// R7-HIG-04: Records that a live bridged T4 business operation succeeded against
/// `(bridge_gen, origin, pin)` while that exact connection generation is still active.
pub fn mark_bridge_verified(bridge_gen: u64, origin: &str, pin: &str) {
    if is_bridge_config_matching(bridge_gen, origin, pin) {
        if let Ok(mut vguard) = verified_bridge_slot().write() {
            *vguard = Some((bridge_gen, origin.to_string(), pin.to_string()));
        }
    }
}

/// R7-HIG-04: Returns `true` ONLY when the currently configured bridge generation has succeeded on
/// at least one real T4 business operation matching its active `(bridge_gen, origin, pin)`.
pub fn is_active_bridge_verified() -> bool {
    let Some(live) = remote_jar_bridge() else {
        return false;
    };
    let live_origin = normalize_remote_jar_bridge_origin(&live.base_url);
    verified_bridge_slot()
        .read()
        .ok()
        .and_then(|g| g.clone())
        .is_some_and(|(g, o, p)| g == live.bridge_gen && o == live_origin && p == live.pin)
}

/// Returns the currently configured LAN Android T4 Spider Bridge, if any.
pub fn remote_jar_bridge() -> Option<RemoteJarBridgeConfig> {
    remote_bridge_slot().read().ok().and_then(|g| g.clone())
}

/// R4-HIG-08 + R6-HIG-02 + R7-HIG-04: Verifies the live global bridge slot is STILL active and
/// matches the exact `(bridge_gen, canonical_origin, pin)` bound at construction time.
pub fn is_bridge_config_matching(
    expected_bridge_gen: u64,
    expected_origin: &str,
    expected_pin: &str,
) -> bool {
    let Some(live) = remote_jar_bridge() else {
        return false;
    };
    live.bridge_gen == expected_bridge_gen
        && normalize_remote_jar_bridge_origin(&live.base_url) == expected_origin
        && live.pin == expected_pin
}

/// R8-HIG-04: If `raw_url` targets the currently paired Android LAN bridge's `/proxy` media
/// endpoint, returns its pinned authority (`scheme://host:port`) so `LocalMediaProxy` bypasses
/// repository `hosts` overrides and blocks cross-authority redirects carrying playback tickets.
pub fn paired_bridge_proxy_authority_for_url(raw_url: &str) -> Option<String> {
    let live = remote_jar_bridge()?;
    let bridge_url = url::Url::parse(&live.base_url).ok()?;
    let stream_url = url::Url::parse(raw_url.trim()).ok()?;
    let b_scheme = bridge_url.scheme().to_ascii_lowercase();
    let s_scheme = stream_url.scheme().to_ascii_lowercase();
    let b_host = bridge_url.host_str()?.to_ascii_lowercase();
    let s_host = stream_url.host_str()?.to_ascii_lowercase();
    let b_port = bridge_url.port_or_known_default().unwrap_or(80);
    let s_port = stream_url.port_or_known_default().unwrap_or(80);
    if b_scheme != s_scheme || b_host != s_host || b_port != s_port {
        return None;
    }
    let path = stream_url.path().trim_end_matches('/');
    if path.eq_ignore_ascii_case("/proxy") || path.to_ascii_lowercase().starts_with("/proxy/") {
        Some(format!("{s_scheme}://{s_host}:{s_port}"))
    } else {
        None
    }
}

/// R8-HIG-04 + R10-HIG-03: Classifies a resolved media stream URL against the paired Android
/// bridge context captured when resolution began:
/// - If the URL targets the expected/live paired bridge `/proxy` endpoint (or carries a bridge
///   `pt=` ticket on `/proxy` / the expected bridge origin), verifies that the exact paired bridge
///   session is STILL live and unchanged; refuses silent downgrade to unpinned media if
///   disconnected or re-paired mid-flight.
/// - If the URL is a clean external CDN URL (not targeting `/proxy` or the paired bridge),
///   returns `Ok(None)` so legitimate bridge-to-CDN renewals are not pinned to a stale authority.
pub fn classify_resolved_stream_bridge_pin(
    url: &str,
    expected_bridge_origin: Option<&str>,
    expected_bridge_gen: u64,
    live_bridge_gen: u64,
    runtime_connected: bool,
) -> Result<Option<String>, String> {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return Ok(None);
    };
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Ok(None);
    }
    let Some(host) = parsed.host_str() else {
        return Ok(None);
    };
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let url_auth = format!("{scheme}://{}:{}", host.to_ascii_lowercase(), port);
    let path = parsed.path().trim_end_matches('/');
    let is_proxy_path =
        path.eq_ignore_ascii_case("/proxy") || path.to_ascii_lowercase().starts_with("/proxy/");
    let carries_ticket = parsed
        .query_pairs()
        .any(|(k, _)| k.eq_ignore_ascii_case("pt"));
    let expected_auth = expected_bridge_origin.and_then(|o| {
        let u = url::Url::parse(o.trim()).ok()?;
        let s = u.scheme().to_ascii_lowercase();
        let h = u.host_str()?.to_ascii_lowercase();
        let p = u
            .port_or_known_default()
            .unwrap_or(if s == "https" { 443 } else { 80 });
        Some(format!("{s}://{h}:{p}"))
    });
    let same_expected_origin = expected_auth.as_deref() == Some(url_auth.as_str());
    let targets_expected_bridge = same_expected_origin && (is_proxy_path || carries_ticket);
    let matches_current_bridge = paired_bridge_proxy_authority_for_url(url).is_some();
    let foreign_bridge_proxy_ticket = expected_auth.is_some() && is_proxy_path && carries_ticket;

    if targets_expected_bridge || matches_current_bridge || foreign_bridge_proxy_ticket {
        let still_bound = runtime_connected
            && expected_bridge_gen > 0
            && live_bridge_gen == expected_bridge_gen
            && same_expected_origin;
        if !still_bound {
            return Err(
                "局域网安卓爬虫桥已断开或配对已变更，已取消取流，请重新连接后再试".to_string(),
            );
        }
        return Ok(Some(url_auth));
    }
    Ok(None)
}

fn build_bridged_t4_site(site: &SiteConfig, bridge: &RemoteJarBridgeConfig) -> SiteConfig {
    let mut bridged = site.clone();
    let sep = if bridge.base_url.contains('?') {
        '&'
    } else {
        '?'
    };
    let enc_key: String = url::form_urlencoded::byte_serialize(site.key.as_bytes()).collect();
    bridged.api = format!("{}{sep}site={enc_key}", bridge.base_url);
    bridged.site_type = SiteType::WebDav;
    bridged.ext = None;
    if !bridge.pin.is_empty() {
        bridged
            .headers
            .insert("X-Bridge-Pin".to_string(), bridge.pin.clone());
    }
    bridged
}

/// Unified spider engine contract shared across CMS, QuickJS, WebDAV, and NetDisk sources.
#[async_trait]
pub trait SpiderEngine: Send + Sync {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError>;
    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError>;
    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError>;
    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError>;
    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError>;
}

/// Returns `true` if a `SiteType::WebDav` (`type = 4`) entry is an actual WebDAV server
/// rather than a TVBox T4 remote HTTP JSON spider API.
pub fn is_webdav_site(site: &SiteConfig) -> bool {
    if site.site_type != SiteType::WebDav {
        return false;
    }
    let api_lower = site.api.trim().to_ascii_lowercase();
    if api_lower.starts_with("dav://")
        || api_lower.starts_with("davs://")
        || api_lower.starts_with("webdav://")
        || api_lower.starts_with("webdavs://")
        || api_lower.contains("/dav")
    {
        return true;
    }
    if let Some(serde_json::Value::Object(map)) = &site.ext {
        if map.contains_key("username")
            || map.contains_key("password")
            || map.contains_key("webdav")
        {
            return true;
        }
    }
    false
}

/// Returns `true` if `site` is a DEX/JAR spider (`csp_*` or `.jar`) that does not use a pure
/// native Rust fallback (or requires its JAR guard when available).
pub fn is_android_only_jar_site(site: &SiteConfig) -> bool {
    if site.site_type != SiteType::Js {
        return false;
    }
    let api_lower = site.api.trim().to_ascii_lowercase();
    if !(api_lower.starts_with("csp_") || api_lower.contains(".jar")) {
        return false;
    }
    if detect_native_csp(site).is_some() {
        return false;
    }
    true
}

/// Resilient spider wrapper that falls back to `fallback` whenever `primary` fails or returns empty.
struct FallbackSpider {
    primary: Arc<dyn SpiderEngine>,
    fallback: Arc<dyn SpiderEngine>,
}

#[async_trait]
impl SpiderEngine for FallbackSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        match self.primary.home().await {
            Ok((cats, items)) if !cats.is_empty() || !items.is_empty() => Ok((cats, items)),
            first => match self.fallback.home().await {
                Ok((cats, items)) if !cats.is_empty() || !items.is_empty() => Ok((cats, items)),
                _ => first,
            },
        }
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        match self.primary.category(tid, page, filters).await {
            Ok(items) if !items.is_empty() => Ok(items),
            first => match self.fallback.category(tid, page, filters).await {
                Ok(items) if !items.is_empty() => Ok(items),
                _ => first,
            },
        }
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        match self.primary.detail(vod_id).await {
            Ok(d) => Ok(d),
            Err(first_err) => match self.fallback.detail(vod_id).await {
                Ok(d) => Ok(d),
                Err(_) => Err(first_err),
            },
        }
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        match self.primary.search(keyword, page).await {
            Ok(items) if !items.is_empty() => Ok(items),
            first => match self.fallback.search(keyword, page).await {
                Ok(items) if !items.is_empty() => Ok(items),
                _ => first,
            },
        }
    }

    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        match self.primary.resolve_play_url(flag, url).await {
            Ok(s) => Ok(s),
            Err(first_err) => match self.fallback.resolve_play_url(flag, url).await {
                Ok(s) => Ok(s),
                Err(_) => Err(first_err),
            },
        }
    }
}

/// Returns `true` when `site` should run through the local cross-platform `JarSpider` runtime.
pub fn should_run_via_local_jar(site: &SiteConfig) -> bool {
    if site.site_type != SiteType::Js || !is_local_jar_runtime_available() {
        return false;
    }
    let api_lower = site.api.trim().to_ascii_lowercase();
    let api_path = api_lower
        .split(['?', '#', ';'])
        .next()
        .unwrap_or(&api_lower);
    let is_jar_api = api_lower.starts_with("csp_") || api_path.ends_with(".jar");
    if !is_jar_api || effective_jar_for_site(site).is_none() {
        return false;
    }
    // Pure catalog Douban sites (`csp_DouDouGuard` / `片单`) load in ~0.3s via native Rust
    // `DoubanSpider` (with `JarSpider` fallback) instead of stalling cold app launch on JVM + Unicorn.
    // All other non-native `csp_*` and guarded sites (`csp_BiliGuard`, `csp_WoGGGuard`, etc.) run
    // via local JavaHost, with native Rust fallback whenever available!
    match detect_native_csp(site) {
        None => true,
        Some(NativeCspKind::Douban) => false,
        Some(_) => api_lower.ends_with("guard"),
    }
}

/// Returns `true` if `site` should participate in aggregate search (skips catalog-only Douban sites).
pub fn is_searchable_for_aggregate(site: &SiteConfig) -> bool {
    if !site.searchable || !is_site_runnable(site) {
        return false;
    }
    if matches!(detect_native_csp(site), Some(NativeCspKind::Douban)) {
        return false;
    }
    true
}

/// Explicit QuickJS manifests cannot silently fall back to a different, unrestricted engine.
fn validate_js_manifest(site: &SiteConfig) -> Result<(), AppError> {
    if site.site_type != SiteType::Js
        || site.ext.as_ref().and_then(|v| v.get("dragonfly")).is_none()
    {
        return Ok(());
    }
    let permissions = JsPermissions::for_site(site)?;
    let api = site.api.trim();
    let message = if is_android_only_jar_site(site) || detect_native_csp(site).is_some() {
        "QuickJS 权限声明不适用于 JAR 或原生站点"
    } else if api.starts_with("file://") && !permissions.file_source {
        "QuickJS 缺少 source.file 权限"
    } else if !permissions.network && (api.starts_with("http://") || api.starts_with("https://")) {
        "QuickJS 缺少 network 权限"
    } else {
        return Ok(());
    };
    Err(AppError::Spider {
        site_key: site.key.clone(),
        message: message.into(),
    })
}

/// Returns `true` if Dragonfly's native Rust / QuickJS engine (or configured LAN Android T4 Bridge)
/// can execute this site directly.
pub fn is_site_runnable(site: &SiteConfig) -> bool {
    validate_js_manifest(site).is_ok() && has_runnable_engine(site)
}

fn has_runnable_engine(site: &SiteConfig) -> bool {
    let api = site.api.trim();
    if api.is_empty() {
        return false;
    }
    let api_lower = api.to_ascii_lowercase();
    let api_path = api_lower
        .split(['?', '#', ';'])
        .next()
        .unwrap_or(&api_lower);

    match site.site_type {
        SiteType::Xml | SiteType::Json | SiteType::Unknown(2) => {
            api_lower.starts_with("http://") || api_lower.starts_with("https://")
        }
        SiteType::Js => {
            if detect_native_csp(site).is_some() {
                return true;
            }
            // Reject Python scripts, JAR bundles, and Android `assets://` scripts (except drpy with HTTP/file ext)
            if api_path.ends_with(".py") {
                return false;
            }
            if api_lower.starts_with("csp_") || api_path.ends_with(".jar") {
                return (is_local_jar_runtime_available()
                    && effective_jar_for_site(site).is_some())
                    || remote_jar_bridge().is_some();
            }
            if api_lower.starts_with("assets://") {
                if api_lower.contains("drpy") {
                    if let Some(ext_s) = site.ext.as_ref().and_then(|v| v.as_str()) {
                        let ext_l = ext_s.trim().to_ascii_lowercase();
                        return ext_l.starts_with("http://")
                            || ext_l.starts_with("https://")
                            || ext_l.starts_with("file://");
                    }
                }
                return false;
            }
            api_lower.starts_with("http://")
                || api_lower.starts_with("https://")
                || api_lower.starts_with("file://")
                || api_lower.starts_with("inline://")
        }
        SiteType::WebDav => {
            api_lower.starts_with("http://")
                || api_lower.starts_with("https://")
                || api_lower.starts_with("dav://")
                || api_lower.starts_with("davs://")
                || api_lower.starts_with("webdav://")
                || api_lower.starts_with("webdavs://")
        }
        SiteType::NetDisk => api_lower.starts_with("http://") || api_lower.starts_with("https://"),
        SiteType::Unknown(_) => false,
    }
}

/// Builds a `SpiderEngine` instance with a caller-supplied `reqwest::Client`.
pub fn create_spider(
    site: SiteConfig,
    client: reqwest::Client,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    validate_js_manifest(&site)?;
    if !has_runnable_engine(&site) {
        return Err(AppError::Spider {
            site_key: site.key,
            message: format!(
                "站点「{}」使用安卓专用 DEX/JAR 爬虫（{}），请在设置中连接局域网 Android 爬虫节点或切换至原生/JS/T4 站点",
                site.name, site.api
            ),
        });
    }
    match site.site_type {
        SiteType::Xml | SiteType::Json | SiteType::Unknown(2) => {
            Ok(Arc::new(CmsSpider::with_client(site, client)?))
        }
        SiteType::Js => {
            if should_run_via_local_jar(&site) {
                if let Some(jar_url) = effective_jar_for_site(&site) {
                    let jar_engine: Arc<dyn SpiderEngine> = Arc::new(JarSpider::new(
                        site.clone(),
                        jar_url,
                        Duration::from_secs(30),
                    )?);
                    if let Some(kind) = detect_native_csp(&site) {
                        if let Ok(native_engine) =
                            create_native_csp_spider(kind, site, Duration::from_secs(10))
                        {
                            return Ok(Arc::new(FallbackSpider {
                                primary: jar_engine,
                                fallback: native_engine,
                            }));
                        }
                    }
                    return Ok(jar_engine);
                }
            }
            if let Some(kind) = detect_native_csp(&site) {
                let native_engine =
                    create_native_csp_spider(kind, site.clone(), Duration::from_secs(10))?;
                if kind == NativeCspKind::Douban && is_local_jar_runtime_available() {
                    if let Some(jar_url) = effective_jar_for_site(&site) {
                        if let Ok(jar_engine) =
                            JarSpider::new(site, jar_url, Duration::from_secs(30))
                        {
                            return Ok(Arc::new(FallbackSpider {
                                primary: native_engine,
                                fallback: Arc::new(jar_engine),
                            }));
                        }
                    }
                }
                return Ok(native_engine);
            }
            if is_android_only_jar_site(&site) {
                if let Some(bridge) = remote_jar_bridge() {
                    let bridged = build_bridged_t4_site(&site, &bridge);
                    return Ok(Arc::new(CmsSpider::with_client(bridged, client)?));
                }
            }
            Ok(Arc::new(JsSpider::new(
                site,
                JsSandboxConfig::default(),
                None,
            )))
        }
        SiteType::WebDav => {
            if is_webdav_site(&site) {
                Ok(Arc::new(WebDavSpider::with_client(site, client)))
            } else {
                Ok(Arc::new(CmsSpider::with_client(site, client)?))
            }
        }
        SiteType::NetDisk => Ok(Arc::new(NetDiskSpider::with_client(site, client))),
        other => Err(AppError::Spider {
            site_key: site.key,
            message: format!("Unsupported spider site type {other:?}"),
        }),
    }
}

fn create_native_csp_spider(
    kind: NativeCspKind,
    mut site: SiteConfig,
    timeout: Duration,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    match kind {
        NativeCspKind::Douban => Ok(Arc::new(DoubanSpider::new(site, timeout)?)),
        NativeCspKind::AppYsV2 => Ok(Arc::new(AppYsV2Spider::new(site, timeout)?)),
        NativeCspKind::AppGet => Ok(Arc::new(AppGetSpider::new(site, timeout)?)),
        NativeCspKind::Xbpq => Ok(Arc::new(XbpqSpider::new(site, timeout)?)),
        NativeCspKind::XyqHiker => Ok(Arc::new(XyqHikerSpider::new(site, timeout)?)),
        NativeCspKind::Bili => Ok(Arc::new(BiliSpider::new(site, timeout)?)),
        NativeCspKind::Alist => Ok(Arc::new(AlistSpider::new(site, timeout)?)),
        NativeCspKind::WebDav => {
            if let Some(url) = site.ext.as_ref().and_then(|v| {
                v.as_str().map(ToOwned::to_owned).or_else(|| {
                    v.get("url")
                        .or_else(|| v.get("server"))
                        .and_then(|u| u.as_str())
                        .map(ToOwned::to_owned)
                })
            }) {
                site.api = url;
            }
            Ok(Arc::new(WebDavSpider::new(site, timeout)?))
        }
    }
}

/// Builds a `SpiderEngine` with a managed HTTP client and timeout (no `reqwest` needed in UI layer).
pub fn create_spider_with_timeout(
    site: SiteConfig,
    timeout: Duration,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    create_spider_with_storage(site, timeout, None)
}

/// Builds a `SpiderEngine` with managed HTTP timeout and optional SQLite `Storage`
/// (used by QuickJS `local.get` / `local.set` persistence).
pub fn create_spider_with_storage(
    site: SiteConfig,
    timeout: Duration,
    storage: Option<Storage>,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    validate_js_manifest(&site)?;
    if !has_runnable_engine(&site) {
        return Err(AppError::Spider {
            site_key: site.key,
            message: format!(
                "站点「{}」使用安卓专用 DEX/JAR 爬虫（{}），请在设置中连接局域网 Android 爬虫节点或切换至原生/JS/T4 站点",
                site.name, site.api
            ),
        });
    }
    match site.site_type {
        SiteType::Xml | SiteType::Json | SiteType::Unknown(2) => {
            Ok(Arc::new(CmsSpider::new(site, timeout)?))
        }
        SiteType::Js => {
            if should_run_via_local_jar(&site) {
                if let Some(jar_url) = effective_jar_for_site(&site) {
                    let jar_engine: Arc<dyn SpiderEngine> =
                        Arc::new(JarSpider::new(site.clone(), jar_url, timeout)?);
                    if let Some(kind) = detect_native_csp(&site) {
                        if let Ok(native_engine) = create_native_csp_spider(kind, site, timeout) {
                            return Ok(Arc::new(FallbackSpider {
                                primary: jar_engine,
                                fallback: native_engine,
                            }));
                        }
                    }
                    return Ok(jar_engine);
                }
            }
            if let Some(kind) = detect_native_csp(&site) {
                let native_engine = create_native_csp_spider(kind, site.clone(), timeout)?;
                if kind == NativeCspKind::Douban && is_local_jar_runtime_available() {
                    if let Some(jar_url) = effective_jar_for_site(&site) {
                        if let Ok(jar_engine) = JarSpider::new(site, jar_url, timeout) {
                            return Ok(Arc::new(FallbackSpider {
                                primary: native_engine,
                                fallback: Arc::new(jar_engine),
                            }));
                        }
                    }
                }
                return Ok(native_engine);
            }
            if is_android_only_jar_site(&site) {
                if let Some(bridge) = remote_jar_bridge() {
                    let bridged = build_bridged_t4_site(&site, &bridge);
                    let expected_origin = normalize_remote_jar_bridge_origin(&bridge.base_url);
                    return Ok(Arc::new(CmsSpider::new_bridged_t4(
                        bridged,
                        timeout,
                        bridge.bridge_gen,
                        expected_origin,
                        bridge.pin,
                    )?));
                }
            }
            Ok(Arc::new(JsSpider::new(
                site,
                JsSandboxConfig {
                    exec_timeout: timeout,
                    ..JsSandboxConfig::default()
                },
                storage,
            )))
        }
        SiteType::WebDav => {
            if is_webdav_site(&site) {
                Ok(Arc::new(WebDavSpider::new(site, timeout)?))
            } else {
                Ok(Arc::new(CmsSpider::new(site, timeout)?))
            }
        }
        SiteType::NetDisk => Ok(Arc::new(NetDiskSpider::new(site, timeout)?)),
        other => Err(AppError::Spider {
            site_key: site.key,
            message: format!("Unsupported spider site type {other:?}"),
        }),
    }
}

#[cfg(test)]
pub(crate) fn test_bridge_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use core_model::{
        AppError, Category, PlayableStream, SearchEvent, SiteConfig, SiteType, VodDetail,
        VodSummary,
    };
    use core_storage::Storage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn fixture(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"))
    }

    fn test_site(key: &str, site_type: SiteType, api: &str, searchable: bool) -> SiteConfig {
        SiteConfig {
            key: key.to_string(),
            name: format!("Site {key}"),
            site_type,
            api: api.to_string(),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: HashMap::new(),
            searchable,
            quick_search: searchable,
            filterable: true,
            weight: 0,
        }
    }

    #[tokio::test]
    async fn quickjs_manifest_rejects_invalid_declarations_before_loading() {
        for manifest in [
            serde_json::json!(null),
            serde_json::json!({"version": 2, "permissions": []}),
            serde_json::json!({"version": 1, "permissions": ["filesystem"]}),
            serde_json::json!({"version": 1, "permissions": [], "extra": true}),
            serde_json::json!({"version": 1}),
        ] {
            let mut site = test_site("bad", SiteType::Js, "inline://bad.js", true);
            site.ext = Some(serde_json::json!({"dragonfly": manifest}));
            assert!(!is_site_runnable(&site));
            assert!(create_spider(site.clone(), reqwest::Client::new()).is_err());
            let spider = JsSpider::from_source(site, "throw 42;", JsSandboxConfig::default(), None);
            let error = spider.eval_script_for_test("''".into()).await.unwrap_err();
            assert!(error.to_string().contains("声明不兼容"));
        }
    }

    #[tokio::test]
    async fn quickjs_permissions_apply_at_native_bridges_and_host_can_restrict_a_clone() {
        let storage = Storage::open_in_memory().unwrap();
        let mut site = test_site("caps", SiteType::Js, "inline://caps.js", true);
        site.ext = Some(
            serde_json::json!({"dragonfly":{"version":1, "permissions":["local.read","local.write"]}}),
        );
        assert!(is_site_runnable(&site));
        let spider = JsSpider::from_source(
            site.clone(),
            "var rule = {};",
            JsSandboxConfig::default(),
            Some(storage.clone()),
        );
        let eval = r#"__omnibox_local_set("i","k","kept"); __omnibox_local_delete("i","k"); local.get("i","k")"#;
        assert_eq!(
            spider.eval_script_for_test(eval.into()).await.unwrap(),
            "kept"
        );
        let denied = r#"JSON.parse(__omnibox_req("https://example.invalid/","{}")).error"#;
        assert_eq!(
            spider.eval_script_for_test(denied.into()).await.unwrap(),
            "network permission denied"
        );
        let mut remote_site = site.clone();
        remote_site.api = "https://example.invalid/rule.js".into();
        assert!(!is_site_runnable(&remote_site));
        let remote = JsSpider::new(remote_site, JsSandboxConfig::default(), None);
        assert!(remote
            .eval_script_for_test("''".into())
            .await
            .unwrap_err()
            .to_string()
            .contains("缺少 network 权限"));
        let mut delete_site = site.clone();
        delete_site.ext = Some(
            serde_json::json!({"dragonfly":{"version":1,"permissions":["local.read","local.write","local.delete"]}}),
        );
        let delete_spider = JsSpider::from_source(
            delete_site,
            "var rule = {};",
            JsSandboxConfig::default(),
            Some(storage.clone()),
        );
        assert_eq!(delete_spider
            .eval_script_for_test(r#"local.set("i","gone","1"); local.delete("i","gone"); __omnibox_local_get("i","gone")"#.into())
            .await
            .unwrap(), "");
        assert!(storage
            .get_kv("spider_local::caps::i::gone")
            .await
            .unwrap()
            .is_none());
        let restricted = spider
            .clone()
            .with_permission_limit(JsPermissions::default())
            .with_permission_limit(JsPermissions::LEGACY);
        assert_eq!(
            restricted
                .eval_script_for_test(
                    r#"local.set("i","k","bad"); __omnibox_local_get("i","k")"#.into()
                )
                .await
                .unwrap(),
            ""
        );
        assert_eq!(
            storage
                .get_kv("spider_local::caps::i::k")
                .await
                .unwrap()
                .as_deref(),
            Some("kept")
        );
        site.api = "file:///example.js".into();
        assert!(!is_site_runnable(&site));
        site.api = "csp_Test".into();
        assert!(!is_site_runnable(&site));
    }

    #[tokio::test]
    async fn quickjs_local_keys_keep_legacy_percent_literals_isolated() {
        let storage = Storage::open_in_memory().unwrap();
        let legacy = "spider_local::a%3Ab::i::k";
        storage.set_kv(legacy, "original").await.unwrap();
        let spider = |site_key| {
            JsSpider::from_source(
                test_site(site_key, SiteType::Js, "inline://caps.js", true),
                "var rule = {};",
                JsSandboxConfig::default(),
                Some(storage.clone()),
            )
        };
        let read = r#"local.get("i","k")"#;
        let other = spider("a:b");
        assert_eq!(other.eval_script_for_test(read.into()).await.unwrap(), "");
        other
            .eval_script_for_test(r#"local.set("i","k","other"); "" "#.into())
            .await
            .unwrap();
        assert_eq!(
            spider("a:b")
                .eval_script_for_test(read.into())
                .await
                .unwrap(),
            "other"
        );
        other
            .eval_script_for_test(r#"__omnibox_local_delete("i","k"); "" "#.into())
            .await
            .unwrap();
        assert_eq!(
            spider("a:b")
                .eval_script_for_test(read.into())
                .await
                .unwrap(),
            ""
        );
        assert_eq!(
            spider("a%3Ab")
                .eval_script_for_test(read.into())
                .await
                .unwrap(),
            "original"
        );
    }

    #[test]
    fn parse_cms_json_fixtures() {
        let home_raw = fixture("cms_v10_home.json");
        let (cats, items) = parse_cms_json_list("cms_json", &home_raw).expect("parse home json");
        assert_eq!(cats.len(), 3);
        assert_eq!(cats[0].type_id, "1");
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(cats[2].type_id, "3");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].vod_id, "1001");
        assert_eq!(items[0].title, "流浪地球2");
        assert_eq!(items[0].remarks, "4K HDR");
        assert_eq!(items[1].vod_id, "1002");

        let detail_raw = fixture("cms_v10_detail.json");
        let detail = parse_cms_json_detail("cms_json", &detail_raw).expect("parse detail json");
        assert_eq!(detail.summary.vod_id, "1002");
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.director.as_deref(), Some("杨磊"));
        assert_eq!(detail.area.as_deref(), Some("中国大陆"));
        assert_eq!(
            detail.content.as_deref(),
            Some("2007年，地球基础科学出现了异常的扰动，科学界人心惶惶。")
        );
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "蓝光直连");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "第01集");
        assert_eq!(
            detail.play_sources[0].episodes[0].url,
            "https://cdn.example.com/santi/01.m3u8"
        );
        assert_eq!(detail.play_sources[1].flag, "极速M3U8");
        assert_eq!(detail.play_sources[1].episodes.len(), 2);
        assert_eq!(detail.play_sources[1].episodes[1].name, "第2集");
    }

    #[test]
    fn parse_cms_xml_fixtures() {
        let home_raw = fixture("cms_xml_home.xml");
        let (cats, items) = parse_cms_xml_list("cms_xml", &home_raw).expect("parse home xml");
        assert_eq!(cats.len(), 3);
        assert_eq!(cats[0].type_id, "1");
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(cats[2].type_id, "4");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].vod_id, "2001");
        assert_eq!(items[0].title, "星际穿越");
        assert_eq!(items[0].remarks, "IMAX 4K");
        assert_eq!(items[0].year.as_deref(), Some("2014"));

        let detail_raw = fixture("cms_xml_detail.xml");
        let detail = parse_cms_xml_detail("cms_xml", &detail_raw).expect("parse detail xml");
        assert_eq!(detail.summary.vod_id, "2001");
        assert_eq!(detail.director.as_deref(), Some("克里斯托弗·诺兰"));
        assert_eq!(detail.actors.as_deref(), Some("马修·麦康纳,安妮·海瑟薇"));
        assert_eq!(detail.area.as_deref(), Some("美国"));
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "m3u8");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "正片");
        assert_eq!(detail.play_sources[1].flag, "mp4");
        assert_eq!(detail.play_sources[1].episodes.len(), 1);
    }

    #[tokio::test]
    async fn cms_json_and_xml_end_to_end_over_mock_http() {
        let json_home = fixture("cms_v10_home.json");
        let json_detail = fixture("cms_v10_detail.json");
        let xml_home = fixture("cms_xml_home.xml");
        let xml_detail = fixture("cms_xml_detail.xml");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (content_type, body): (&str, &str) = if path.starts_with("/json") {
                    if path.contains("ids=") || path.contains("wd=") {
                        ("application/json; charset=utf-8", &json_detail)
                    } else {
                        ("application/json; charset=utf-8", &json_home)
                    }
                } else if path.contains("ids=") {
                    ("application/xml; charset=utf-8", &xml_detail)
                } else {
                    ("application/xml; charset=utf-8", &xml_home)
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();

        let mut json_site = test_site(
            "json_hd",
            SiteType::Json,
            &format!("http://{addr}/json"),
            true,
        );
        json_site.ext = Some(serde_json::json!({
            "headers": { "Referer": "https://ref.example.com/" }
        }));
        let json_spider = create_spider(json_site, client.clone()).unwrap();

        let (cats, home_vods) = json_spider.home().await.unwrap();
        assert_eq!(cats.len(), 3);
        assert_eq!(home_vods.len(), 2);

        let mut filters = HashMap::new();
        filters.insert("year".to_string(), "2023".to_string());
        let cat_vods = json_spider.category("1", 1, &filters).await.unwrap();
        assert_eq!(cat_vods.len(), 2);

        let detail = json_spider.detail("1002").await.unwrap();
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.play_sources.len(), 2);

        let searched = json_spider.search("三体", 1).await.unwrap();
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].title, "三体");

        let playable = json_spider
            .resolve_play_url(
                &detail.play_sources[0].flag,
                &detail.play_sources[0].episodes[0].url,
            )
            .await
            .unwrap();
        assert_eq!(playable.url, "https://cdn.example.com/santi/01.m3u8");
        assert_eq!(
            playable.headers.get("Referer").map(String::as_str),
            Some("https://ref.example.com/")
        );
        assert!(!playable.is_live);

        let xml_site = test_site("xml_hd", SiteType::Xml, &format!("http://{addr}/xml"), true);
        let xml_spider = create_spider(xml_site, client).unwrap();
        let (xml_cats, xml_vods) = xml_spider.home().await.unwrap();
        assert_eq!(xml_cats.len(), 3);
        assert_eq!(xml_vods.len(), 2);

        let xml_detail = xml_spider.detail("2001").await.unwrap();
        assert_eq!(xml_detail.summary.title, "星际穿越");
        assert_eq!(xml_detail.play_sources.len(), 2);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_catvod_spider_runs_home_category_detail_search_and_aes_play() {
        let home_json = fixture("cms_v10_home.json");
        let detail_json = fixture("cms_v10_detail.json");
        let script = fixture("spider_catvod_demo.js");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_token = js::crypto::md5_hex("omnibox-catvod");

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let body = if path.starts_with("/api/home") {
                    assert!(
                        req.to_ascii_lowercase()
                            .contains(&format!("x-token: {expected_token}")),
                        "expected MD5 token from local.get() in header"
                    );
                    home_json.as_str()
                } else if path.starts_with("/api/cat") {
                    home_json.as_str()
                } else {
                    detail_json.as_str()
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let storage = Storage::open_in_memory().unwrap();
        let mut site = test_site("catvod_js", SiteType::Js, "inline://catvod.js", true);
        site.ext = Some(serde_json::Value::String(format!("http://{addr}")));

        let spider = JsSpider::from_source(
            site,
            script,
            JsSandboxConfig::default(),
            Some(storage.clone()),
        );

        let (cats, vods) = spider.home().await.expect("CatVod JS home()");
        assert_eq!(cats.len(), 3);
        assert_eq!(vods.len(), 2);
        assert_eq!(vods[0].title, "流浪地球2");

        // Verify local.set persisted into SQLite kv_settings
        assert_eq!(
            storage
                .get_kv("spider_local::catvod_js::catvod_demo::boot_token")
                .await
                .unwrap()
                .as_deref(),
            Some(js::crypto::md5_hex("omnibox-catvod").as_str())
        );

        let cat_items = spider.category("1", 1, &HashMap::new()).await.unwrap();
        assert_eq!(cat_items.len(), 2);

        let detail = spider.detail("1002").await.unwrap();
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.play_sources.len(), 2);

        let searched = spider.search("三体", 1).await.unwrap();
        assert_eq!(searched.len(), 1);

        // Encrypt a URL with AES-128-CBC and verify JS play() decrypts it via bridge
        let plain_url = "https://cdn.example.com/decrypted/ep01.m3u8";
        let enc =
            js::crypto::aes_cbc_encrypt_b64(plain_url, "1234567890123456", "abcdef1234567890")
                .unwrap();
        let stream = spider
            .resolve_play_url("蓝光直连", &format!("aes:{enc}"))
            .await
            .expect("CatVod JS play()");
        assert_eq!(stream.url, plain_url);
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("OmniBox-CatVod/1.0")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_drpy_rule_spider_scrapes_html_across_full_flow() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let list_html = r#"<!doctype html><html><body>
          <div class="vod-card">
            <a class="title" href="/vod/9001">沙丘2</a>
            <img src="/img/9001.jpg" />
            <span class="badge">4K 杜比</span>
          </div>
          <div class="vod-card">
            <a class="title" href="/vod/9002">奥本海默</a>
            <img src="/img/9002.jpg" />
            <span class="badge">蓝光原盘</span>
          </div>
        </body></html>"#;

        let detail_html = r#"<!doctype html><html><body>
          <h1 class="vod-title">沙丘2</h1>
          <img class="poster" src="/img/9001.jpg" />
          <p class="synopsis">保罗·厄崔迪与弗雷曼人联手展开复仇之战。</p>
          <ul class="source-tabs"><li>蓝光线路</li><li>备用线路</li></ul>
          <div class="episode-group">
            <a href="https://cdn.example.com/dune2/hd.m3u8">正片4K</a>
            <a href="https://cdn.example.com/dune2/trailer.m3u8">预告片</a>
          </div>
          <div class="episode-group">
            <a href="https://bak.example.com/dune2/1080p.mp4">1080P</a>
          </div>
        </body></html>"#;

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let body = if path.starts_with("/vod/") {
                    detail_html
                } else {
                    list_html
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let raw_script =
            fixture("spider_drpy_demo.js").replace("__DRPY_HOST__", &format!("http://{addr}"));
        let site = test_site("drpy_demo", SiteType::Js, "inline://drpy.js", true);
        let spider = JsSpider::from_source(site, raw_script, JsSandboxConfig::default(), None);

        let (cats, home_items) = spider.home().await.expect("drpy home()");
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(home_items.len(), 2);
        assert_eq!(home_items[0].title, "沙丘2");
        assert_eq!(home_items[0].vod_id, format!("http://{addr}/vod/9001"));
        assert_eq!(home_items[0].poster, format!("http://{addr}/img/9001.jpg"));

        let cat_items = spider.category("movie", 1, &HashMap::new()).await.unwrap();
        assert_eq!(cat_items.len(), 2);

        let detail = spider.detail(&home_items[0].vod_id).await.unwrap();
        assert_eq!(detail.summary.title, "沙丘2");
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "蓝光线路");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "正片4K");

        let searched = spider.search("沙丘", 1).await.unwrap();
        assert_eq!(searched.len(), 2);

        let stream = spider
            .resolve_play_url("蓝光线路", &detail.play_sources[0].episodes[0].url)
            .await
            .unwrap();
        assert_eq!(stream.url, "https://cdn.example.com/dune2/hd.m3u8");
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("OmniBox-Drpy/1.0")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_sandbox_safely_terminates_infinite_loop_oom_and_exceptions() {
        // 1. Infinite loop must be interrupted cleanly within timeout without crashing host process
        let loop_site = test_site("evil_loop", SiteType::Js, "inline://loop.js", true);
        let loop_spider = JsSpider::from_source(
            loop_site,
            "export default { home() { while (true) {} } };",
            JsSandboxConfig {
                memory_limit_bytes: 8 * 1024 * 1024,
                exec_timeout: Duration::from_millis(120),
            },
            None,
        );
        let started = Instant::now();
        let err = loop_spider.home().await.unwrap_err();
        let elapsed = started.elapsed();
        assert!(matches!(err, AppError::Spider { ref site_key, .. } if site_key == "evil_loop"));
        assert!(
            elapsed < Duration::from_secs(2),
            "infinite loop should terminate promptly, took {elapsed:?}"
        );

        // 2. Uncaught runtime exception returns AppError::Spider cleanly
        let throw_site = test_site("evil_throw", SiteType::Js, "inline://throw.js", true);
        let throw_spider = JsSpider::from_source(
            throw_site,
            "export default { home() { throw new Error('script boom'); } };",
            JsSandboxConfig::default(),
            None,
        );
        let err = throw_spider.home().await.unwrap_err();
        assert!(err.to_string().contains("evil_throw"));

        // 3. Memory exhaustion hits QuickJS memory cap cleanly without aborting process
        let oom_site = test_site("evil_oom", SiteType::Js, "inline://oom.js", true);
        let oom_spider = JsSpider::from_source(
            oom_site,
            "export default { home() { const a = []; while (true) { a.push('x'.repeat(256 * 1024)); } } };",
            JsSandboxConfig {
                memory_limit_bytes: 4 * 1024 * 1024,
                exec_timeout: Duration::from_secs(2),
            },
            None,
        );
        assert!(oom_spider.home().await.is_err());
    }

    #[tokio::test]
    async fn webdav_spider_browses_folders_discovers_subtitles_and_attaches_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let root_xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/</D:href>
            <D:propstat><D:prop><D:displayname>dav</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/</D:href>
            <D:propstat><D:prop><D:displayname>Movies</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Demo.mkv</D:href>
            <D:propstat><D:prop><D:displayname>Demo.mkv</D:displayname><D:resourcetype/><D:getcontentlength>2147483648</D:getcontentlength></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Demo.zh.srt</D:href>
            <D:propstat><D:prop><D:displayname>Demo.zh.srt</D:displayname><D:resourcetype/></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;

        let movies_xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/Movies/</D:href>
            <D:propstat><D:prop><D:displayname>Movies</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/Interstellar.4K.mkv</D:href>
            <D:propstat><D:prop><D:displayname>Interstellar.4K.mkv</D:displayname><D:resourcetype/><D:getcontentlength>4294967296</D:getcontentlength></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.contains("PROPFIND"));
                assert!(req.to_ascii_lowercase().contains("authorization: basic "));
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path.contains("Movies") {
                    movies_xml
                } else {
                    root_xml
                };
                let header = format!(
                    "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let mut site = test_site(
            "nas_dav",
            SiteType::WebDav,
            &format!("http://{addr}/dav/"),
            true,
        );
        site.ext = Some(serde_json::json!({ "username": "alice", "password": "secret" }));
        let spider = create_spider_with_timeout(site, Duration::from_secs(5)).unwrap();

        let (cats, items) = spider.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].type_name, "Movies");
        assert_eq!(items.len(), 2); // Movies dir + Demo.mkv (excludes .srt)

        let movies = spider
            .category("/dav/Movies/", 1, &HashMap::new())
            .await
            .unwrap();
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].title, "Interstellar.4K.mkv");

        let detail = spider.detail("/dav/Movies/").await.unwrap();
        assert_eq!(detail.play_sources[0].episodes.len(), 1);

        let playable = spider
            .resolve_play_url("WebDAV直连", "/dav/Demo.mkv")
            .await
            .unwrap();
        assert!(playable.headers.contains_key("Authorization"));
        assert_eq!(playable.subtitles.len(), 1);
        assert_eq!(playable.subtitles[0].name, "Demo.zh.srt");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn netdisk_spider_handles_quark_listing_detail_and_play_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path.contains("action=list") {
                    r#"{"folders":[{"id":"f1","name":"4K收藏"}],"files":[{"id":"v1","name":"流浪地球2.4K.mkv","remarks":"4K原盘"}]}"#
                } else if path.contains("action=detail") {
                    r#"{"title":"流浪地球2","items":[{"name":"4K HDR正片","file_id":"fid_1001"}]}"#
                } else {
                    r#"{"url":"https://dl.quark.example.com/1001.mkv","headers":{"X-Drive":"Quark"}}"#
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let mut site = test_site(
            "quark_4k",
            SiteType::NetDisk,
            &format!("http://{addr}/quark"),
            true,
        );
        site.ext = Some(serde_json::json!({ "provider": "quark", "cookie": "mock=1" }));
        let spider = create_spider_with_timeout(site, Duration::from_secs(5)).unwrap();

        let (cats, files) = spider.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(files.len(), 1);
        let detail = spider.detail("v1").await.unwrap();
        assert_eq!(detail.play_sources[0].flag, "夸克原画");
        let stream = spider
            .resolve_play_url("夸克原画", "fid_1001")
            .await
            .unwrap();
        assert_eq!(stream.url, "https://dl.quark.example.com/1001.mkv");
        assert_eq!(
            stream.headers.get("Referer").map(String::as_str),
            Some("https://pan.quark.cn/")
        );

        server.await.unwrap();
    }

    struct MockSpider {
        site_key: String,
        delay: Duration,
        fail: bool,
    }

    #[async_trait]
    impl SpiderEngine for MockSpider {
        async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
            Ok((Vec::new(), Vec::new()))
        }

        async fn category(
            &self,
            _tid: &str,
            _page: u32,
            _filters: &HashMap<String, String>,
        ) -> Result<Vec<VodSummary>, AppError> {
            Ok(Vec::new())
        }

        async fn detail(&self, _vod_id: &str) -> Result<VodDetail, AppError> {
            Err(AppError::Spider {
                site_key: self.site_key.clone(),
                message: "unused".into(),
            })
        }

        async fn search(&self, keyword: &str, _page: u32) -> Result<Vec<VodSummary>, AppError> {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            if self.fail {
                return Err(AppError::Spider {
                    site_key: self.site_key.clone(),
                    message: "upstream 502".into(),
                });
            }
            Ok(vec![VodSummary {
                site_key: self.site_key.clone(),
                vod_id: format!("{}_1", self.site_key),
                title: format!("{keyword} - {}", self.site_key),
                poster: String::new(),
                remarks: "HD".into(),
                year: Some("2025".into()),
            }])
        }

        async fn resolve_play_url(
            &self,
            _flag: &str,
            url: &str,
        ) -> Result<PlayableStream, AppError> {
            Ok(PlayableStream {
                url: url.to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            })
        }
    }

    #[tokio::test]
    async fn aggregate_search_streams_fast_sites_and_circuit_breaks_slow_sites() {
        let targets = vec![
            SearchTarget {
                site: test_site("fast_site", SiteType::Json, "https://fast.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "fast_site".into(),
                    delay: Duration::from_millis(20),
                    fail: false,
                }),
            },
            SearchTarget {
                site: test_site("hung_site", SiteType::Json, "https://hung.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "hung_site".into(),
                    delay: Duration::from_secs(10),
                    fail: false,
                }),
            },
            SearchTarget {
                site: test_site("error_site", SiteType::Xml, "https://err.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "error_site".into(),
                    delay: Duration::from_millis(10),
                    fail: true,
                }),
            },
            SearchTarget {
                site: test_site("skipped_site", SiteType::Json, "https://skip.test", false),
                engine: Arc::new(MockSpider {
                    site_key: "skipped_site".into(),
                    delay: Duration::ZERO,
                    fail: false,
                }),
            },
        ];

        let searcher = AggregateSearcher::new(
            targets,
            AggregateSearchConfig {
                site_timeout: Duration::from_millis(150),
                max_concurrency: 4,
                channel_buffer: 16,
            },
        );

        let started = Instant::now();
        let mut rx = searcher.search_stream("三体", 1);

        let mut events = Vec::new();
        let mut fast_arrival = None;
        while let Some(ev) = rx.recv().await {
            if let SearchEvent::SiteResults { ref site_key, .. } = ev {
                if site_key == "fast_site" {
                    fast_arrival = Some(started.elapsed());
                }
            }
            events.push(ev);
        }
        let total_elapsed = started.elapsed();

        let fast_arrival = fast_arrival.expect("fast_site result received");
        assert!(fast_arrival < Duration::from_millis(120));
        assert!(total_elapsed < Duration::from_secs(1));

        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteResults { site_key, items, .. }
                if site_key == "fast_site" && items.len() == 1
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteTimeout { site_key, .. } if site_key == "hung_site"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteError { site_key, .. } if site_key == "error_site"
        )));
        assert!(!events.iter().any(|e| match e {
            SearchEvent::SiteResults { site_key, .. }
            | SearchEvent::SiteTimeout { site_key, .. }
            | SearchEvent::SiteError { site_key, .. } => site_key == "skipped_site",
            SearchEvent::Completed { .. } => false,
        }));
        assert_eq!(
            events.last(),
            Some(&SearchEvent::Completed {
                total_sites: 3,
                succeeded_sites: 1,
                timed_out_sites: 1,
                failed_sites: 1,
            })
        );
    }

    #[tokio::test]
    async fn spider_error_paths_return_structured_errors() {
        assert!(parse_cms_json_list("bad", "not json").is_err());
        assert!(parse_cms_json_detail("bad", r#"{"list":[]}"#).is_err());
        assert!(parse_cms_xml_detail("bad", "<rss><list></list></rss>").is_err());
        assert!(parse_cms_xml_list("bad", "<rss><video></rss>").is_err());

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let unknown_site = test_site("jar_legacy", SiteType::Unknown(99), "https://x.test", true);
        assert!(create_spider(unknown_site, client.clone()).is_err());

        let cms_site = test_site("cms", SiteType::Json, "https://cms.test/vod", true);
        let spider = create_spider(cms_site, client).unwrap();
        assert!(spider.resolve_play_url("m3u8", "   ").await.is_err());
    }

    #[tokio::test]
    async fn site_runnability_null_safe_cms_and_t4_http_spider_work() {
        let _bridge_guard = crate::test_bridge_lock().lock().await;
        set_remote_jar_bridge(None, None);
        // 1. Distinguish Android-only DEX JAR `csp_*Guard` from native Rust `csp_Douban`/`csp_XBPQ`/`csp_AppYsV2`, QuickJS, T4, and WebDAV
        let csp_jar = test_site("WoGG", SiteType::Js, "csp_WoGGGuard", true);
        assert!(!is_site_runnable(&csp_jar));

        let douban_native = test_site("Douban", SiteType::Js, "csp_Douban", true);
        assert!(is_site_runnable(&douban_native));

        let mut xbpq_site = test_site("xbpq_demo", SiteType::Js, "csp_XBPQ", true);
        xbpq_site.ext = Some(serde_json::json!({"主页url": "http://127.0.0.1/"}));
        assert!(is_site_runnable(&xbpq_site));

        let real_js = test_site(
            "drpy_ok",
            SiteType::Js,
            "https://example.com/drpy2.min.js",
            true,
        );
        assert!(is_site_runnable(&real_js));

        let t4_site = test_site("t4_vod", SiteType::WebDav, "https://t4.test/spider", true);
        assert!(is_site_runnable(&t4_site));
        assert!(!is_webdav_site(&t4_site));

        let dav_site = test_site("nas", SiteType::WebDav, "https://nas.test/dav/", true);
        assert!(is_site_runnable(&dav_site));
        assert!(is_webdav_site(&dav_site));

        // 2. Null-safe CMS JSON with leading PHP warning
        let messy_json = "Warning: deprecated\n{\"class\":[{\"type_id\":1,\"type_name\":\"电影\"}],\"list\":[{\"vod_id\":42,\"vod_name\":\"测试片\",\"vod_pic\":null,\"vod_remarks\":null,\"vod_year\":null}]}";
        let (cats, items) = parse_cms_json_list("messy", messy_json).expect("null-safe cms json");
        assert_eq!(cats.len(), 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "测试片");
        assert_eq!(items[0].poster, "");

        // 3. TVBox type=4 remote HTTP spider end-to-end (dispatched as T4, not WebDAV PROPFIND!)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                assert!(
                    first_line.starts_with("GET "),
                    "T4 must use GET, got {first_line}"
                );
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.contains("play=") {
                    r#"{"url":"https://stream.t4.test/final.m3u8","header":{"Referer":"https://t4.test/"}}"#
                } else if path.contains("ids=") {
                    r#"{"list":[{"vod_id":"99","vod_name":"T4大片","vod_pic":"https://img.t4.test/99.jpg","vod_play_from":"T4直连","vod_play_url":"正片$ep_token_99"}]}"#
                } else {
                    r#"{"class":[{"type_id":"1","type_name":"电影"}],"list":[{"vod_id":"99","vod_name":"T4大片","vod_pic":"https://img.t4.test/99.jpg","vod_remarks":"4K"}]}"#
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let t4 = test_site(
            "t4_demo",
            SiteType::WebDav,
            &format!("http://{addr}/t4"),
            true,
        );
        let engine = create_spider_with_timeout(t4, Duration::from_secs(5)).unwrap();
        let (cats, vods) = engine.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(vods[0].title, "T4大片");
        let detail = engine.detail("99").await.unwrap();
        assert_eq!(detail.play_sources[0].episodes[0].url, "ep_token_99");
        let playable = engine
            .resolve_play_url("T4直连", "ep_token_99")
            .await
            .unwrap();
        assert_eq!(playable.url, "https://stream.t4.test/final.m3u8");
        assert_eq!(
            playable.headers.get("Referer").map(String::as_str),
            Some("https://t4.test/")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn native_tvbox_spiders_xbpq_appysv2_parses_and_catvod_imports_work() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (ct, body) = if path.starts_with("/appys/nav") {
                    (
                        "application/json",
                        r#"{"list":[{"type_id":1,"type_name":"电影"}]}"#,
                    )
                } else if path.starts_with("/appys/video_detail") {
                    (
                        "application/json",
                        r#"{"data":{"vod_id":7,"vod_name":"流浪地球","vod_pic":"https://img.test/7.jpg","vod_play_from":"蓝光","vod_play_url":"正片$https://cdn.test/7.m3u8"}}"#,
                    )
                } else if path.starts_with("/appys/video") {
                    (
                        "application/json",
                        r#"{"list":[{"vod_id":7,"vod_name":"流浪地球","vod_pic":"https://img.test/7.jpg","vod_remarks":"4K"}]}"#,
                    )
                } else if path.starts_with("/xbpq/home") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><div class="card"><a href="/xbpq/vod/1" title="黑客帝国">黑客帝国</a><img src="/pic/1.jpg"/><span>HD</span></div></body></html>"#,
                    )
                } else if path.starts_with("/xbpq/vod/1") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><h1>黑客帝国</h1><div class="line"><span>极速线</span></div><div class="eps"><a href="https://cdn.test/matrix.m3u8">正片</a></div></body></html>"#,
                    )
                } else {
                    (
                        "application/json",
                        r#"{"url":"https://parsed.test/real.m3u8","header":{"Referer":"https://parsed.test/"}}"#,
                    )
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        // 1. AppYsV2 native spider
        let mut appys = test_site("appys", SiteType::Js, "csp_AppYsV2", true);
        appys.ext = Some(serde_json::Value::String(format!("http://{addr}/appys")));
        let appys_engine = create_spider_with_timeout(appys, Duration::from_secs(5)).unwrap();
        let (cats, items) = appys_engine.home().await.unwrap();
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(items[0].title, "流浪地球");
        let det = appys_engine.detail("7").await.unwrap();
        assert_eq!(
            det.play_sources[0].episodes[0].url,
            "https://cdn.test/7.m3u8"
        );

        // 2. XBPQ native spider
        let mut xbpq = test_site("xbpq", SiteType::Js, "csp_XBPQ", true);
        xbpq.ext = Some(serde_json::json!({
            "主页url": format!("http://{addr}/xbpq/home"),
            "分类": "电影$1#剧集$2",
            "数组": "<div class=\"card\">&&</div>",
            "标题": "title=\"&&\"",
            "图片": "src=\"&&\"",
            "副标题": "<span>&&</span>",
            "链接": "href=\"&&\"",
            "线路数组": "<div class=\"line\">&&</div>",
            "线路标题": "<span>&&</span>",
            "播放数组": "<div class=\"eps\">&&</div>",
            "播放列表": "<a&&</a>"
        }));
        let xbpq_engine = create_spider_with_timeout(xbpq, Duration::from_secs(5)).unwrap();
        let (xcats, xitems) = xbpq_engine.home().await.unwrap();
        assert_eq!(xcats.len(), 2);
        assert_eq!(xitems[0].title, "黑客帝国");
        let xdet = xbpq_engine.detail(&xitems[0].vod_id).await.unwrap();
        assert_eq!(xdet.play_sources[0].flag, "极速线");
        assert_eq!(
            xdet.play_sources[0].episodes[0].url,
            "https://cdn.test/matrix.m3u8"
        );

        // 3. TVBox JSON `parses` resolution
        let parses = vec![core_model::ParseConfig {
            name: "JSON解析".into(),
            parse_type: 1,
            url: format!("http://{addr}/parse?url="),
            ext: None,
        }];
        let resolved = resolve_play_via_parses(
            &parses,
            "https://v.qq.com/x/cover/demo.html",
            Duration::from_secs(5),
        )
        .await
        .expect("JSON parser resolves webpage URL");
        assert_eq!(resolved.url, "https://parsed.test/real.m3u8");

        // 4. CatVod JS script with `import { load, _ } from 'assets://js/lib/cat.js'`
        let cat_script = r#"
            import { load, _ } from 'assets://js/lib/cat.js';
            export default {
                init() {},
                home() {
                    const $ = load('<ul><li class="m">三体</li></ul>');
                    const title = _.trim($('li.m').text());
                    return JSON.stringify({
                        class: [{ type_id: '1', type_name: '科幻' }],
                        list: [{ vod_id: '1', vod_name: title, vod_pic: '', vod_remarks: 'JS' }]
                    });
                }
            };
        "#;
        let cat_site = test_site("cat_imp", SiteType::Js, "inline://cat_imp.js", true);
        let cat_spider =
            JsSpider::from_source(cat_site, cat_script, JsSandboxConfig::default(), None);
        let (ccats, citems) = cat_spider.home().await.expect("CatVod JS with ES import");
        assert_eq!(ccats[0].type_name, "科幻");
        assert_eq!(citems[0].title, "三体");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn phase_b2_async_catvodopen_cheerio_cryptojs_and_drpy2_templates_work() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (ct, body) = if path.starts_with("/cat/home") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><ul class="cards"><li class="card" data-id="m42"><a href="/play/42" title="奥本海默"><img data-original="https://img.test/opp.jpg" src="/fallback.jpg"/></a><h1 class="t">奥本海默<span>HD</span></h1></li></ul></body></html>"#,
                    )
                } else if path.starts_with("/drpy/detail/101") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><h1>沙丘2</h1><img class="lazyload" data-original="https://img.test/dune2.jpg"/><div class="module-info-introduction">史诗科幻</div><div class="module-tab-item">极速线</div><div class="module-tab-item">4K线</div><div class="module-play-list"><a href="/p/101-1">第01集</a><a href="/p/101-2">第02集</a></div><div class="module-play-list"><a href="/p/101-4k">4K正片</a></div></body></html>"#,
                    )
                } else if path.starts_with("/drpy/api/list") {
                    (
                        "application/json",
                        r#"{"data":{"items":[{"id":"101","name":"沙丘2","pic":"https://img.test/dune2.jpg","note":"4K"}]}}"#,
                    )
                } else {
                    ("application/json", r#"{"ok":true,"echo":"form-received"}"#)
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        // 1. Modern async CatVodOpen spider using `export function __jsEvalReturn()`,
        //    `import * as CryptoJS`, `import cheerio`, `async home()`, `$(el).attr()`,
        //    AES-ECB + Hex + SHA256 + HMAC-SHA256 + multi-Set-Cookie + play() array + JSON-string header!
        let async_cat_script = format!(
            r#"
            import * as CryptoJS from 'assets://js/lib/crypto-js.js';
            import cheerio from 'assets://js/lib/cheerio.min.js';
            import dayjs from 'assets://js/lib/dayjs.min.js';

            let siteExt = '';
            async function init(cfg) {{
                siteExt = typeof cfg === 'object' ? cfg.ext : String(cfg);
            }}
            async function home(filter) {{
                const res = await req('http://{addr}/cat/home', {{ method: 'GET' }});
                const cookies = res.headers['Set-Cookie'];
                if (!Array.isArray(cookies) || cookies.length !== 2) {{
                    throw new Error('multi Set-Cookie lost: ' + JSON.stringify(cookies));
                }}
                const $ = cheerio.load(res.content);
                const items = [];
                $('li.card').each((i, el) => {{
                    const id = $(el).attr('data-id');
                    const a = $(el).find('a');
                    const title = a.attr('title');
                    const pic = jsp.pdfh(el.html, 'img&&data-original||src');
                    const cleanTitle = jsp.pdfh(el.html, 'h1.t--span&&Text');
                    items.push({{ vod_id: id, vod_name: cleanTitle || title, vod_pic: pic, vod_remarks: siteExt + '|' + dayjs().format('YYYY') }});
                }});
                return JSON.stringify({{ class: [{{ type_id: '1', type_name: '电影' }}], list: items }});
            }}
            async function play(flag, id) {{
                const key = CryptoJS.enc.Utf8.parse('1234567890abcdef');
                const enc = CryptoJS.AES.encrypt('https://stream.test/opp.m3u8', key, {{ mode: CryptoJS.mode.ECB, padding: CryptoJS.pad.Pkcs7 }});
                const hexCt = enc.ciphertext.toString(CryptoJS.enc.Hex);
                const dec = CryptoJS.AES.decrypt({{ ciphertext: CryptoJS.enc.Hex.parse(hexCt) }}, key, {{ mode: CryptoJS.mode.ECB, padding: CryptoJS.pad.Pkcs7 }}).toString(CryptoJS.enc.Utf8);
                const sig = CryptoJS.HmacSHA256(dec, 'secret').toString(CryptoJS.enc.Hex);
                const sha = CryptoJS.SHA256('ok').toString(CryptoJS.enc.Hex);
                return JSON.stringify({{
                    url: ['4K', dec, '1080P', 'https://stream.test/720.m3u8'],
                    header: JSON.stringify({{ 'X-Sig': sig.slice(0, 8), 'X-Sha': sha.slice(0, 8) }}),
                    subs: [{{ url: 'https://sub.test/zh.srt', name: '中文字幕' }}]
                }});
            }}
            export function __jsEvalReturn() {{
                return {{ init, home, play }};
            }}
        "#
        );

        let mut async_site = test_site("cat_async", SiteType::Js, "inline://cat_async.js", true);
        async_site.ext = Some(serde_json::Value::String("ext_ok".into()));
        let async_spider = JsSpider::from_source(
            async_site,
            async_cat_script,
            JsSandboxConfig::default(),
            None,
        );
        let (cats, items) = async_spider.home().await.expect("async CatVodOpen home()");
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].vod_id, "m42");
        assert_eq!(items[0].title, "奥本海默");
        assert_eq!(items[0].poster, "https://img.test/opp.jpg");
        assert!(items[0].remarks.starts_with("ext_ok|"));

        let stream = async_spider
            .resolve_play_url("4K", "m42")
            .await
            .expect("async CatVodOpen play()");
        assert_eq!(stream.url, "https://stream.test/opp.m3u8");
        assert_eq!(stream.headers.get("X-Sig").map(String::len), Some(8));
        assert_eq!(stream.headers.get("X-Sha").map(String::len), Some(8));
        assert_eq!(stream.subtitles.len(), 1);
        assert_eq!(stream.subtitles[0].url, "https://sub.test/zh.srt");

        // 2. DrPy2 spider using `模板: 'mxpro'`, `json:` list rule, `:eq(#id)` tab-indexed detail,
        //    and `$js.toString()` `lazy` playback resolver!
        let drpy2_script = format!(
            r#"
            var rule = {{
                title: 'DrPy2实测',
                模板: 'mxpro',
                host: 'http://{addr}',
                class_name: '科幻',
                class_url: 'scifi',
                url: '/drpy/api/list?c=fyclass&p=fypage',
                detailUrl: '/drpy/detail/fyid',
                一级: 'json:data.items;name;pic;note;id',
                lazy: $js.toString(() => {{
                    input = {{ url: 'https://cdn.test/resolved' + input + '.m3u8', header: {{ 'Referer': HOST }} }};
                }}),
            }};
        "#
        );
        let drpy2_site = test_site("drpy2_tpl", SiteType::Js, "inline://drpy2_tpl.js", true);
        let drpy2_spider =
            JsSpider::from_source(drpy2_site, drpy2_script, JsSandboxConfig::default(), None);

        let cat_items = drpy2_spider
            .category("scifi", 1, &HashMap::new())
            .await
            .expect("DrPy2 json: category()");
        assert_eq!(cat_items.len(), 1);
        assert_eq!(cat_items[0].vod_id, "101");
        assert_eq!(cat_items[0].title, "沙丘2");

        let detail = drpy2_spider
            .detail("101")
            .await
            .expect("DrPy2 mxpro template :eq(#id) detail()");
        assert_eq!(detail.summary.title, "沙丘2");
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "极速线");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[1].flag, "4K线");
        assert_eq!(detail.play_sources[1].episodes.len(), 1);

        let lazy_stream = drpy2_spider
            .resolve_play_url("4K线", "/p/101-4k")
            .await
            .expect("DrPy2 $js.toString lazy play()");
        assert_eq!(lazy_stream.url, "https://cdn.test/resolved/p/101-4k.m3u8");
        assert_eq!(
            lazy_stream.headers.get("Referer").map(String::as_str),
            Some(format!("http://{addr}").as_str())
        );

        // 3. url_decode preserves `+` and empty query values
        assert_eq!(
            crate::js::crypto::url_decode("a=1+2&b=&c=%E4%B8%AD%E6%96%87"),
            "a=1+2&b=&c=中文"
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn phase_b3_native_spiders_xyq_xbpq_player_aaaa_appget_webdav_netdisk_and_bridge() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let aes_key = "1234567890abcdef";
        let appget_plain = r#"{"type_list":[{"type_id":"1","type_name":"4K电影"}],"recommend_list":[{"vod_id":"9","vod_name":"星际穿越","vod_pic":"https://img.test/9.jpg","vod_remarks":"4K"}]}"#;
        let appget_enc =
            crate::js::crypto::aes_cbc_encrypt_b64(appget_plain, aes_key, aes_key).unwrap();
        let appget_body = serde_json::json!({ "data": appget_enc }).to_string();

        let server = tokio::spawn(async move {
            for _ in 0..5 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (ct, body) = if path.starts_with("/xbpq/play/1") {
                    // Encrypt=2 (Base64 + URL encoded m3u8 inside player_aaaa!)
                    let url_enc = crate::js::crypto::url_encode("https://cdn.test/secret.m3u8");
                    let b64 = crate::js::crypto::base64_encode(&url_enc);
                    (
                        "text/html; charset=utf-8",
                        format!(
                            r#"<html><script>var player_aaaa={{"flag":"play","encrypt":2,"url":"{b64}"}}</script></html>"#
                        ),
                    )
                } else if path.starts_with("/xyq/home") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><ul class="xyq-list"><li><a href="/xyq/vod/88" title="盗梦空间"><img data-original="https://img.test/88.jpg"/></a><span class="rem">蓝光</span></li></ul></body></html>"#
                            .to_string(),
                    )
                } else if path.starts_with("/api.php/getappapi/initV119") {
                    ("application/json", appget_body.clone())
                } else if path.starts_with("/t4") && path.contains("site=csp_TestGuard") {
                    (
                        "application/json",
                        r#"{"class":[{"type_id":"1","type_name":"桥接电影"}],"filters":{"1":[{"key":"year","name":"年份","value":[{"n":"2026","v":"2026"}]}]},"list":[{"vod_id":"b1","vod_name":"局域网桥接片","vod_pic":"https://img.test/b1.jpg","vod_remarks":"4K"}]}"#
                            .to_string(),
                    )
                } else {
                    (
                        "application/xml",
                        r#"<?xml version="1.0" encoding="utf-8"?><rss><list><video><id>1</id><name>Fast & Furious</name><pic>https://a.test/1.jpg?a=1&b=2</pic><des><p>Action <b>movie</b></p></des></video></list></rss>"#
                            .to_string(),
                    )
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        // 1. Strict `detect_native_csp`: JS URL containing "douban" must NOT be hijacked into DoubanSpider!
        let js_douban_site = test_site(
            "js_db",
            SiteType::Js,
            "https://cdn.test/js/douban_custom.js",
            true,
        );
        assert_eq!(detect_native_csp(&js_douban_site), None);
        assert!(is_site_runnable(&js_douban_site));

        // 2. Python script `.py` is NOT runnable
        let py_site = test_site("py_1", SiteType::Js, "https://cdn.test/spider.py", true);
        assert!(!is_site_runnable(&py_site));

        // 3. XBPQ `resolve_play_url` extracts `var player_aaaa` with `encrypt=2` (Base64 + URL encoded)
        let mut xbpq_site = test_site("xbpq_p", SiteType::Js, "csp_XBPQ", true);
        xbpq_site.ext = Some(serde_json::json!({ "主页url": format!("http://{addr}/xbpq") }));
        let xbpq = create_spider_with_timeout(xbpq_site, Duration::from_secs(5)).unwrap();
        let xstream = xbpq
            .resolve_play_url("线路1", &format!("http://{addr}/xbpq/play/1"))
            .await
            .unwrap();
        assert_eq!(xstream.url, "https://cdn.test/secret.m3u8");

        // 4. Dedicated XyqHikerSpider (CSS/Jsoup engine)
        let mut xyq_site = test_site("xyq_1", SiteType::Js, "csp_XYQHiker", true);
        xyq_site.ext = Some(serde_json::json!({
            "首页推荐链接": format!("http://{addr}/xyq/home"),
            "分类名称": "电影&剧集",
            "分类名称替换词": "1&2",
            "分类列表数组规则": "ul.xyq-list&&li",
            "分类片单标题": "a&&title",
            "分类片单图片": "img&&data-original||src",
            "分类片单副标题": ".rem&&Text",
            "分类片单链接": "a&&href"
        }));
        assert_eq!(detect_native_csp(&xyq_site), Some(NativeCspKind::XyqHiker));
        let xyq = create_spider_with_timeout(xyq_site, Duration::from_secs(5)).unwrap();
        let (xyq_cats, xyq_items) = xyq.home().await.unwrap();
        assert_eq!(xyq_cats.len(), 2);
        assert_eq!(xyq_items[0].title, "盗梦空间");
        assert_eq!(xyq_items[0].poster, "https://img.test/88.jpg");

        // 5. AppGetSpider AES-128-CBC envelope decryption
        let mut appget_site = test_site("appget_1", SiteType::Js, "csp_AppGet", true);
        appget_site.ext = Some(serde_json::json!({
            "url": format!("http://{addr}"),
            "dataKey": aes_key,
            "dataIv": aes_key
        }));
        let appget = create_spider_with_timeout(appget_site, Duration::from_secs(5)).unwrap();
        let (ag_cats, ag_items) = appget.home().await.unwrap();
        assert_eq!(ag_cats[0].type_name, "4K电影");
        assert_eq!(ag_items[0].title, "星际穿越");

        // 6. Android LAN T4 Spider Bridge transparently executes `csp_TestGuard` + parses T4 `filters`!
        let _bridge_guard = crate::test_bridge_lock().lock().await;
        set_remote_jar_bridge(None, None);
        let guard_site = test_site("csp_TestGuard", SiteType::Js, "csp_TestGuard", true);
        assert!(is_android_only_jar_site(&guard_site));
        assert!(!is_site_runnable(&guard_site));
        set_remote_jar_bridge(Some(format!("http://{addr}/t4")), Some("1234".into()));
        assert!(is_site_runnable(&guard_site));
        let bridged = create_spider_with_timeout(guard_site, Duration::from_secs(5)).unwrap();
        let (b_cats, b_items) = bridged.home().await.unwrap();
        set_remote_jar_bridge(None, None);
        assert_eq!(b_cats[0].type_name, "桥接电影");
        assert_eq!(b_cats[0].filters.len(), 1);
        assert_eq!(b_cats[0].filters[0].key, "year");
        assert_eq!(b_items[0].title, "局域网桥接片");

        // 7. CMS XML with bare `&` and nested `<p><b>` inside `<des>` + query param dedup
        let xml_site = test_site(
            "xml_bare_amp",
            SiteType::Xml,
            &format!("http://{addr}/xml?ac=videolist"),
            true,
        );
        let xml_sp = create_spider_with_timeout(xml_site, Duration::from_secs(5)).unwrap();
        let det = xml_sp.detail("1").await.unwrap();
        assert_eq!(det.summary.title, "Fast & Furious");
        assert_eq!(det.summary.poster, "https://a.test/1.jpg?a=1&b=2");
        assert_eq!(det.content.as_deref(), Some("Action movie"));

        // 8. WebDAV `dav://` normalization & `&amp;` multi-chunk XML parsing
        assert_eq!(
            normalize_dav_scheme("davs://user:pass@nas.local/dav"),
            "https://user:pass@nas.local/dav"
        );
        let dav_xml = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/Fast%20%26%20Furious.mkv</d:href><d:propstat><d:prop><d:displayname>Fast &amp; Furious.mkv</d:displayname><d:getcontentlength>1024</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>"#;
        let entries = parse_propfind_xml("dav", dav_xml).unwrap();
        assert_eq!(entries[0].display_name, "Fast & Furious.mkv");

        // 9. NetDisk `sanitize_header_secret` strips Authorization: Bearer
        assert_eq!(
            sanitize_header_secret("Authorization: Bearer tok_abc123\n"),
            "tok_abc123"
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn fallback_spider_recovers_on_error_or_empty_and_routes_douban_guard_natively() {
        struct MockSpider {
            fail: bool,
            empty: bool,
            tag: &'static str,
        }

        #[async_trait]
        impl SpiderEngine for MockSpider {
            async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
                if self.fail {
                    return Err(AppError::Spider {
                        site_key: "mock".into(),
                        message: format!("{} failed", self.tag),
                    });
                }
                if self.empty {
                    return Ok((Vec::new(), Vec::new()));
                }
                Ok((
                    vec![Category {
                        type_id: "1".into(),
                        type_name: self.tag.into(),
                        filters: Vec::new(),
                    }],
                    vec![VodSummary {
                        vod_id: format!("id-{}", self.tag),
                        title: format!("title-{}", self.tag),
                        poster: String::new(),
                        remarks: String::new(),
                        year: None,
                        site_key: "mock".into(),
                    }],
                ))
            }

            async fn category(
                &self,
                _tid: &str,
                _page: u32,
                _filters: &HashMap<String, String>,
            ) -> Result<Vec<VodSummary>, AppError> {
                if self.fail {
                    return Err(AppError::Spider {
                        site_key: "mock".into(),
                        message: format!("{} cat failed", self.tag),
                    });
                }
                if self.empty {
                    return Ok(Vec::new());
                }
                Ok(vec![VodSummary {
                    vod_id: format!("cat-{}", self.tag),
                    title: self.tag.into(),
                    poster: String::new(),
                    remarks: String::new(),
                    year: None,
                    site_key: "mock".into(),
                }])
            }

            async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
                if self.fail {
                    return Err(AppError::Spider {
                        site_key: "mock".into(),
                        message: format!("{} detail failed", self.tag),
                    });
                }
                Ok(VodDetail {
                    summary: VodSummary {
                        vod_id: vod_id.into(),
                        title: self.tag.into(),
                        poster: String::new(),
                        remarks: String::new(),
                        year: None,
                        site_key: "mock".into(),
                    },
                    director: None,
                    actors: None,
                    area: None,
                    content: None,
                    play_sources: Vec::new(),
                })
            }

            async fn search(
                &self,
                _keyword: &str,
                _page: u32,
            ) -> Result<Vec<VodSummary>, AppError> {
                if self.fail {
                    return Err(AppError::Spider {
                        site_key: "mock".into(),
                        message: format!("{} search failed", self.tag),
                    });
                }
                if self.empty {
                    return Ok(Vec::new());
                }
                Ok(vec![VodSummary {
                    vod_id: format!("s-{}", self.tag),
                    title: self.tag.into(),
                    poster: String::new(),
                    remarks: String::new(),
                    year: None,
                    site_key: "mock".into(),
                }])
            }

            async fn resolve_play_url(
                &self,
                _flag: &str,
                _url: &str,
            ) -> Result<PlayableStream, AppError> {
                if self.fail {
                    return Err(AppError::Spider {
                        site_key: "mock".into(),
                        message: format!("{} play failed", self.tag),
                    });
                }
                Ok(PlayableStream {
                    url: format!("https://{}.test/index.m3u8", self.tag),
                    headers: HashMap::new(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: false,
                })
            }
        }

        // Primary fails -> fallback takes over seamlessly
        let err_fallback = FallbackSpider {
            primary: Arc::new(MockSpider {
                fail: true,
                empty: false,
                tag: "primary",
            }),
            fallback: Arc::new(MockSpider {
                fail: false,
                empty: false,
                tag: "backup",
            }),
        };
        let (cats, items) = err_fallback.home().await.unwrap();
        assert_eq!(cats[0].type_name, "backup");
        assert_eq!(items[0].title, "title-backup");
        assert_eq!(
            err_fallback
                .category("1", 1, &HashMap::new())
                .await
                .unwrap()[0]
                .title,
            "backup"
        );
        assert_eq!(
            err_fallback.detail("v1").await.unwrap().summary.title,
            "backup"
        );
        assert_eq!(
            err_fallback.search("q", 1).await.unwrap()[0].title,
            "backup"
        );
        assert_eq!(
            err_fallback.resolve_play_url("f", "u").await.unwrap().url,
            "https://backup.test/index.m3u8"
        );

        // Primary returns empty home/category/search -> fallback populates non-empty catalog
        let empty_fallback = FallbackSpider {
            primary: Arc::new(MockSpider {
                fail: false,
                empty: true,
                tag: "empty_primary",
            }),
            fallback: Arc::new(MockSpider {
                fail: false,
                empty: false,
                tag: "backup",
            }),
        };
        let (cats2, items2) = empty_fallback.home().await.unwrap();
        assert_eq!(cats2[0].type_name, "backup");
        assert_eq!(items2[0].title, "title-backup");

        // Douban Guard (`csp_DouDouGuard`) MUST prefer fast native Rust primary, NOT local JAR primary
        let mut douban_guard = test_site("豆", SiteType::Js, "csp_DouDouGuard", false);
        douban_guard.jar = Some("https://cdn.test/fan.jar".into());
        assert_eq!(
            detect_native_csp(&douban_guard),
            Some(NativeCspKind::Douban)
        );
        assert!(
            !should_run_via_local_jar(&douban_guard),
            "csp_DouDouGuard must use fast native Rust DoubanSpider as primary (with JarSpider fallback)"
        );
    }

    #[tokio::test]
    async fn webdav_prevents_cross_origin_basic_auth_leak() {
        let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();

        let other_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other_addr = other_listener.local_addr().unwrap();

        let origin_server = tokio::spawn(async move {
            let (mut stream, _) = origin_listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(
                req.contains("authorization: basic "),
                "expected Basic auth on same-origin request"
            );
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{other_addr}/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });

        let other_server = tokio::spawn(async move {
            let (mut stream, _) = other_listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(
                !req.contains("authorization:"),
                "Authorization header must NEVER be sent to a cross-origin target!"
            );
            let body = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"></d:multistatus>"#;
            let resp = format!(
                "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });

        let mut site = test_site(
            "dav_sec",
            SiteType::WebDav,
            &format!("http://{origin_addr}/dav/"),
            false,
        );
        site.ext = Some(serde_json::json!({
            "username": "alice",
            "password": "secret"
        }));

        let mut invalid_root = site.clone();
        invalid_root.ext.as_mut().unwrap()["root"] =
            serde_json::json!(format!("http://{other_addr}/"));
        let invalid = WebDavSpider::new(invalid_root, Duration::from_secs(1)).unwrap();
        assert!(invalid
            .home()
            .await
            .unwrap_err()
            .to_string()
            .contains("configured server"));

        let spider = WebDavSpider::new(site, Duration::from_secs(5)).unwrap();

        // 1. Cross-origin redirect from origin server must be blocked.
        let redir_err = spider.home().await.unwrap_err();
        assert!(
            redir_err
                .to_string()
                .contains("blocked cross-origin redirect"),
            "unexpected redirect error: {redir_err}"
        );

        // 2. Cross-origin play URL must NOT receive Authorization header.
        let stream = spider
            .resolve_play_url("WebDAV直连", &format!("http://{other_addr}/movie.mp4"))
            .await
            .unwrap();
        assert!(
            !stream.headers.contains_key("Authorization"),
            "Authorization must not be attached to cross-origin play URL"
        );

        origin_server.await.unwrap();
        other_server.await.unwrap();
    }
}
