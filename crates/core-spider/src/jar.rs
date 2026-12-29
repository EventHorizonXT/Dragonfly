//! Native cross-platform TVBox / 影视仓 / 蜂蜜影视 JAR/DEX spider engine (`JarSpider`).
//!
//! Runs `type=3` `csp_*` Android DEX/JAR spiders (including ARM64/ARM32 `.so` guard-protected
//! spiders such as `libftyguard.so` / `libDexNative.so` / `FishGuard`) locally with zero setup:
//! - On macOS / Windows / Linux: communicates with a persistent `dragonfly-javahost.jar` worker
//!   process over multiplexed NDJSON stdin/stdout (using bundled compact `jlink` JRE or system JVM).
//! - On iOS / iPadOS (`target_os = "ios"`): calls the exact same `DragonflyJavaHostBridge.handleJson`
//!   in-process via JNI on a statically linked OpenJDK Mobile Zero VM + libffi + Unicorn TCI
//!   (zero JIT, zero W^X, zero child process, zero Android LAN bridge!).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::path::Path;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::sync::Arc;

use async_trait::async_trait;
use core_model::{
    AppError, Category, DanmakuSource, PlayableStream, SiteConfig, SubtitleTrack, VodDetail,
    VodSummary,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cms::{parse_cms_json_detail, parse_cms_json_list};
use crate::netdisk::global_cloud_credentials;
use crate::SpiderEngine;

/// NetDisk QR authorization prompt intercepted from a JAR spider's `AlertDialog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingJarQr {
    pub id: String,
    pub title: String,
    pub message: String,
    pub data_uri: String,
    pub image_url: String,
}

fn active_spider_jar_slot() -> &'static RwLock<Option<String>> {
    static SLOT: OnceLock<RwLock<Option<String>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn runtime_dirs_slot() -> &'static RwLock<(PathBuf, PathBuf)> {
    static SLOT: OnceLock<RwLock<(PathBuf, PathBuf)>> = OnceLock::new();
    SLOT.get_or_init(|| {
        let base = default_runtime_base_dir();
        RwLock::new((base.join("cache"), base.join("data")))
    })
}

fn pending_qr_slot() -> &'static RwLock<Option<PendingJarQr>> {
    static SLOT: OnceLock<RwLock<Option<PendingJarQr>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

#[derive(Default)]
struct JarQrScopeState {
    qr: Option<PendingJarQr>,
    req_ids: Vec<String>,
}

tokio::task_local! {
    static REQUEST_JAR_QR_SCOPE: std::sync::Mutex<JarQrScopeState>;
}

/// R2-HIG-05: Executes an async spider call inside an isolated per-request JAR QR attribution scope.
/// Only a QR payload emitted by RPC responses inside `fut` is returned alongside `T`; unrelated
/// concurrent requests never steal or overwrite each other's QR retry targets.
pub async fn with_jar_qr_scope<F, T>(fut: F) -> (T, Option<PendingJarQr>)
where
    F: std::future::Future<Output = T>,
{
    let (out, qr, _ids) = with_jar_qr_scope_tracked(fut).await;
    (out, qr)
}

/// R2-HIG-05: Same as `with_jar_qr_scope`, also returning the JavaHost `req_ids` invoked inside
/// `fut` so callers can perform bounded delayed-QR polling (or explicit cancellation cleanup)
/// when a JAR spider posts a delayed `Handler.postDelayed` QR dialog after the RPC returns.
pub async fn with_jar_qr_scope_tracked<F, T>(fut: F) -> (T, Option<PendingJarQr>, Vec<String>)
where
    F: std::future::Future<Output = T>,
{
    REQUEST_JAR_QR_SCOPE
        .scope(
            std::sync::Mutex::new(JarQrScopeState::default()),
            async move {
                let out = fut.await;
                let (qr, ids) = REQUEST_JAR_QR_SCOPE
                    .try_with(|slot| {
                        slot.lock()
                            .ok()
                            .map(|mut g| (g.qr.take(), std::mem::take(&mut g.req_ids)))
                    })
                    .ok()
                    .flatten()
                    .unwrap_or((None, Vec::new()));
                (out, qr, ids)
            },
        )
        .await
}

/// Polls JavaHost for a delayed QR prompt strictly attributed to `target_req_id` (R2-HIG-05).
pub async fn poll_jar_qr_for_request(target_req_id: &str) -> Option<PendingJarQr> {
    if target_req_id.trim().is_empty() || !is_local_jar_runtime_available() {
        return None;
    }
    let req = json!({
        "cmd": "poll_qr",
        "target_req_id": target_req_id,
    });
    let data = call_java_host(req, Duration::from_secs(2)).await.ok()?;
    parse_qr_from_data(&data)
}

/// Explicitly cancels & cleans up a JavaHost delayed-QR window when the originating UI request is
/// superseded, closed, or times out (R2-HIG-05).
pub async fn cancel_jar_qr_request(target_req_id: &str) {
    if target_req_id.trim().is_empty() || !is_local_jar_runtime_available() {
        return;
    }
    let req = json!({
        "cmd": "cancel_qr",
        "target_req_id": target_req_id,
    });
    let _ = call_java_host(req, Duration::from_secs(2)).await;
}

fn default_runtime_base_dir() -> PathBuf {
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("Dragonfly").join("javahost");
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home);
        #[cfg(target_os = "macos")]
        {
            return p.join("Library/Caches/dev.dragonfly.app/javahost");
        }
        #[cfg(target_os = "ios")]
        {
            return p.join("Library/Caches/dev.dragonfly.app/javahost");
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            return p.join(".cache/dragonfly/javahost");
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("Dragonfly").join("javahost");
    }
    std::env::temp_dir().join("dragonfly-javahost")
}

/// Sets (or clears) the active repository-level `spider` JAR spec (e.g. `https://...jpg;md5;...`).
pub fn set_active_spider_jar(spec: Option<String>) {
    let cleaned = spec.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Ok(mut guard) = active_spider_jar_slot().write() {
        *guard = cleaned;
    }
}

/// Returns the active repository-level `spider` JAR spec, if any.
pub fn active_spider_jar() -> Option<String> {
    active_spider_jar_slot().read().ok().and_then(|g| g.clone())
}

/// Resolves the effective JAR spec for `site` (preferring per-site `site.jar`, falling back to active repo `spider_jar`).
pub fn effective_jar_for_site(site: &SiteConfig) -> Option<String> {
    site.jar
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(active_spider_jar)
}

/// Configures persistent cache and data directories used by the local JavaHost runtime.
pub fn set_jar_runtime_dirs(cache_dir: PathBuf, data_dir: PathBuf) {
    if let Ok(mut guard) = runtime_dirs_slot().write() {
        *guard = (cache_dir, data_dir);
    }
}

/// Returns `(cache_dir, data_dir)` used by JavaHost.
pub fn jar_runtime_dirs() -> (PathBuf, PathBuf) {
    runtime_dirs_slot()
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| {
            let b = default_runtime_base_dir();
            (b.join("cache"), b.join("data"))
        })
}

/// Returns the latest captured NetDisk QR authorization prompt from a JAR spider, if any.
pub fn pending_jar_qr() -> Option<PendingJarQr> {
    pending_qr_slot().read().ok().and_then(|g| g.clone())
}

/// Clears any pending NetDisk QR authorization prompt (locally and on JavaHost).
pub fn clear_pending_jar_qr() {
    if let Ok(mut guard) = pending_qr_slot().write() {
        *guard = None;
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        desktop_host::clear_qr_best_effort();
    }
    #[cfg(all(target_os = "ios", ios_embedded_jvm))]
    {
        // Never eagerly boot Zero VM or spawn unbounded blocking helper threads (H01)
        crate::ios_jvm::enqueue_best_effort(
            r#"{"id":"clear_qr","cmd":"clear_qr"}"#.to_string(),
            Duration::from_secs(5),
        );
    }
}

/// Pushes updated cloud drive credentials (Quark / UC / Aliyun / 115 / Bili) into the live JavaHost.
pub fn sync_jar_cloud_credentials() {
    let payload = build_configure_payload();
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        desktop_host::configure_if_running(payload);
    }
    #[cfg(all(target_os = "ios", ios_embedded_jvm))]
    {
        // Coalesce repeated cloud credential updates into the bounded iOS JVM worker without
        // spawning unbounded helper threads (H01).
        crate::ios_jvm::enqueue_coalesced_configure(payload.to_string());
    }
    #[cfg(any(target_os = "android", all(target_os = "ios", not(ios_embedded_jvm))))]
    {
        let _ = payload;
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn build_configure_payload_json() -> String {
    build_configure_payload().to_string()
}

fn build_configure_payload() -> Value {
    let (cache_dir, data_dir) = jar_runtime_dirs();
    let creds = global_cloud_credentials();
    json!({
        "id": next_req_id(),
        "cmd": "configure",
        "cache_dir": cache_dir.to_string_lossy(),
        "data_dir": data_dir.to_string_lossy(),
        "cloud": {
            "quark_cookie": creds.quark_cookie,
            "uc_cookie": creds.uc_cookie,
            "ali_token": creds.ali_token,
            "cookie_115": creds.cookie_115,
            "bili_cookie": creds.bili_cookie,
        }
    })
}

fn next_req_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!("df-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

fn parse_qr_from_data(data: &Value) -> Option<PendingJarQr> {
    let qr = data.get("qr").and_then(Value::as_object)?;
    let id = qr
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let data_uri = qr
        .get("data_uri")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let image_url = qr
        .get("image_url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if data_uri.is_empty() && image_url.is_empty() {
        return None;
    }
    Some(PendingJarQr {
        id,
        title: qr
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("扫码登录网盘")
            .to_string(),
        message: qr
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("请使用对应网盘 App 扫描下方二维码完成授权")
            .to_string(),
        data_uri,
        image_url,
    })
}

#[cfg(any(test, not(target_os = "android")))]
fn capture_qr_from_response(data: &Value) {
    if let Some(scope_id) = data
        .get("scope_req_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let _ = REQUEST_JAR_QR_SCOPE.try_with(|slot| {
            if let Ok(mut guard) = slot.lock() {
                guard.req_ids.push(scope_id.to_string());
            }
        });
    }
    if let Some(prompt) = parse_qr_from_data(data) {
        let _ = REQUEST_JAR_QR_SCOPE.try_with(|slot| {
            if let Ok(mut guard) = slot.lock() {
                guard.qr = Some(prompt.clone());
            }
        });
        if let Ok(mut guard) = pending_qr_slot().write() {
            *guard = Some(prompt);
        }
    }
}

/// Returns `true` when this platform has a usable local JavaHost runtime (bundled/system JRE +
/// `dragonfly-javahost.jar` on Desktop, or statically linked OpenJDK Mobile Zero VM on iOS).
pub fn is_local_jar_runtime_available() -> bool {
    #[cfg(target_os = "ios")]
    {
        crate::ios_jvm::is_available()
    }
    #[cfg(target_os = "android")]
    {
        false
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        desktop_host::resolve_runtime_paths().is_some()
    }
}

/// Human-readable status string describing the active local JAR runtime (for Settings diagnostics).
pub fn local_jar_runtime_summary() -> String {
    #[cfg(target_os = "ios")]
    {
        if crate::ios_jvm::is_available() {
            "内置 OpenJDK Zero VM + Unicorn TCI（iOS 本地原生直跑 JAR，无需桥接）".to_string()
        } else {
            "iOS 嵌入式 Zero VM 资源未打包".to_string()
        }
    }
    #[cfg(target_os = "android")]
    {
        "Android 原生 ART / DexClassLoader".to_string()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        match desktop_host::resolve_runtime_paths() {
            Some((java, _jar)) => format!(
                "内置 JavaHost 原生直跑 JAR（{}）",
                java.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "java".to_string())
            ),
            None => "未检测到 JavaHost 运行时".to_string(),
        }
    }
}

#[cfg(target_os = "android")]
async fn call_java_host(_req: Value, _timeout: Duration) -> Result<Value, AppError> {
    Err(AppError::Spider {
        site_key: "jar".to_string(),
        message: "Android uses native ART DexClassLoader".to_string(),
    })
}

#[cfg(not(target_os = "android"))]
async fn call_java_host(mut req: Value, timeout: Duration) -> Result<Value, AppError> {
    let req_id = next_req_id();
    if let Some(obj) = req.as_object_mut() {
        obj.insert("id".to_string(), Value::String(req_id.clone()));
    }

    #[cfg(target_os = "ios")]
    let resp_str = {
        let effective_timeout = if crate::ios_jvm::is_initialized() {
            timeout
        } else {
            timeout.max(Duration::from_secs(90))
        };
        crate::ios_jvm::call_handle_json_async(req.to_string(), effective_timeout).await?
    };

    #[cfg(not(target_os = "ios"))]
    let resp_str = desktop_host::send_request(&req_id, &req.to_string(), timeout).await?;

    let resp: Value = serde_json::from_str(&resp_str).map_err(|e| AppError::Spider {
        site_key: "jar".to_string(),
        message: format!("Invalid JavaHost JSON response: {e}"),
    })?;

    if !resp.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        let err_msg = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("JAR spider execution failed");
        return Err(AppError::Spider {
            site_key: "jar".to_string(),
            message: err_msg.to_string(),
        });
    }

    let data = resp.get("data").cloned().unwrap_or(Value::Null);
    capture_qr_from_response(&data);
    Ok(data)
}

/// Local cross-platform TVBox / 影视仓 / 蜂蜜影视 JAR/DEX spider backed by `JavaHost`.
pub struct JarSpider {
    site: SiteConfig,
    jar_url: String,
    timeout: Duration,
}

impl JarSpider {
    pub fn new(site: SiteConfig, jar_url: String, timeout: Duration) -> Result<Self, AppError> {
        let trimmed = jar_url.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::Spider {
                site_key: site.key,
                message: "缺少 spider JAR 地址".to_string(),
            });
        }
        let min_timeout = if cfg!(target_os = "ios") {
            Duration::from_secs(45)
        } else {
            Duration::from_secs(30)
        };
        Ok(Self {
            site,
            jar_url: trimmed,
            timeout: timeout.max(min_timeout),
        })
    }

    fn ext_string(&self) -> String {
        match &self.site.ext {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        }
    }

    fn base_req(&self, cmd: &str) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        map.insert("cmd".to_string(), Value::String(cmd.to_string()));
        map.insert("jar_url".to_string(), Value::String(self.jar_url.clone()));
        map.insert("site_key".to_string(), Value::String(self.site.key.clone()));
        map.insert("api".to_string(), Value::String(self.site.api.clone()));
        map.insert("ext".to_string(), Value::String(self.ext_string()));
        map
    }
}

#[async_trait]
impl SpiderEngine for JarSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let mut req = self.base_req("home");
        req.insert("filter".to_string(), Value::Bool(true));
        // Allow extra time on first cold archive load (download + guard decrypt + on-demand dex2jar;
        // iOS Zero VM + Unicorn TCI pure-interpreter cold boot needs generous headroom).
        let min_home_timeout = if cfg!(target_os = "ios") {
            Duration::from_secs(90)
        } else {
            Duration::from_secs(60)
        };
        let data = call_java_host(Value::Object(req), self.timeout.max(min_home_timeout))
            .await
            .map_err(|e| remap_site_err(&self.site.key, e))?;
        let raw = data
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        parse_cms_json_list(&self.site.key, raw)
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let mut req = self.base_req("category");
        req.insert("tid".to_string(), Value::String(tid.to_string()));
        req.insert("pg".to_string(), Value::String(page.max(1).to_string()));
        req.insert("filter".to_string(), Value::Bool(!filters.is_empty()));
        let mut f_obj = serde_json::Map::new();
        for (k, v) in filters {
            f_obj.insert(k.clone(), Value::String(v.clone()));
        }
        req.insert("filters".to_string(), Value::Object(f_obj));

        let data = call_java_host(Value::Object(req), self.timeout)
            .await
            .map_err(|e| remap_site_err(&self.site.key, e))?;
        let raw = data
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        let (_, items) = parse_cms_json_list(&self.site.key, raw)?;
        Ok(items)
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let mut req = self.base_req("detail");
        req.insert("ids".to_string(), json!([vod_id]));

        let data = call_java_host(Value::Object(req), self.timeout)
            .await
            .map_err(|e| remap_site_err(&self.site.key, e))?;
        let raw = data
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "JAR 爬虫未返回影片详情".to_string(),
            });
        }
        parse_cms_json_detail(&self.site.key, raw)
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let mut req = self.base_req("search");
        req.insert("keyword".to_string(), Value::String(keyword.to_string()));
        req.insert("quick".to_string(), Value::Bool(false));
        req.insert("pg".to_string(), Value::String(page.max(1).to_string()));

        let data = call_java_host(Value::Object(req), self.timeout)
            .await
            .map_err(|e| remap_site_err(&self.site.key, e))?;
        let raw = data
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        let (_, items) = parse_cms_json_list(&self.site.key, raw)?;
        Ok(items)
    }

    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let mut req = self.base_req("player");
        req.insert("flag".to_string(), Value::String(flag.to_string()));
        req.insert("play_id".to_string(), Value::String(url.to_string()));
        req.insert("vip_flags".to_string(), json!([]));

        let data = call_java_host(Value::Object(req), self.timeout)
            .await
            .map_err(|e| remap_site_err(&self.site.key, e))?;
        let proxy_base = data
            .get("proxy_base")
            .and_then(Value::as_str)
            .unwrap_or("http://127.0.0.1:9978");
        let raw = data
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "JAR 爬虫未返回可播放地址".to_string(),
            });
        }
        parse_jar_player_response(&self.site.key, raw, proxy_base)
    }
}

fn remap_site_err(site_key: &str, err: AppError) -> AppError {
    match err {
        AppError::Spider { message, .. } => AppError::Spider {
            site_key: site_key.to_string(),
            message,
        },
        other => other,
    }
}

/// Parses a TVBox / 影视仓 / 蜂蜜影视 `playerContent()` JSON payload into a `PlayableStream`.
/// Supports string `url`, multi-quality alternating array `url: ["4K", "http://...", "1080P", "http://..."]`,
/// `proxy://` rewriting via `proxy_base`, object/stringified `header`, and `subs` / `subt` subtitles.
pub fn parse_jar_player_response(
    site_key: &str,
    raw: &str,
    proxy_base: &str,
) -> Result<PlayableStream, AppError> {
    let v: Value = serde_json::from_str(raw).map_err(|e| AppError::Spider {
        site_key: site_key.to_string(),
        message: format!("播放结果 JSON 解析失败: {e}"),
    })?;

    let raw_url = extract_best_play_url(v.get("url")).ok_or_else(|| AppError::Spider {
        site_key: site_key.to_string(),
        message: "JAR 爬虫返回的播放地址为空".to_string(),
    })?;
    let resolved_url = normalize_jar_proxy_url(&raw_url, proxy_base);

    let mut headers = HashMap::new();
    if let Some(hdr) = v.get("header") {
        match hdr {
            Value::Object(map) => {
                for (k, val) in map {
                    if let Some(s) = val.as_str() {
                        headers.insert(k.clone(), s.to_string());
                    }
                }
            }
            Value::String(s) if s.trim_start().starts_with('{') => {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(s) {
                    for (k, val) in map {
                        if let Some(vs) = val.as_str() {
                            headers.insert(k, vs.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut subtitles = Vec::new();
    if let Some(subs) = v.get("subs").and_then(Value::as_array) {
        for (idx, sub) in subs.iter().enumerate() {
            if let Some(sub_url) = sub.get("url").and_then(Value::as_str) {
                let clean = normalize_jar_proxy_url(sub_url.trim(), proxy_base);
                if !clean.is_empty() {
                    let name = sub
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| format!("外挂字幕 {}", idx + 1));
                    let lang = sub
                        .get("lang")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    let format = sub
                        .get("format")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    subtitles.push(SubtitleTrack {
                        url: clean,
                        name,
                        lang,
                        format,
                    });
                }
            }
        }
    }
    if let Some(subt) = v
        .get("subt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let clean = normalize_jar_proxy_url(subt, proxy_base);
        if !subtitles.iter().any(|t| t.url == clean) {
            subtitles.push(SubtitleTrack {
                url: clean,
                name: "外挂字幕".to_string(),
                lang: None,
                format: None,
            });
        }
    }

    let mut danmaku = Vec::new();
    for dkey in ["danmaku", "danmu", "dm"] {
        if let Some(dv) = v.get(dkey) {
            extract_danmaku_from_value(dv, proxy_base, &mut danmaku);
        }
    }

    Ok(PlayableStream {
        url: resolved_url,
        headers,
        subtitles,
        danmaku,
        is_live: false,
    })
}

fn extract_danmaku_from_value(v: &Value, proxy_base: &str, out: &mut Vec<DanmakuSource>) {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.starts_with("http://")
                || trimmed.starts_with("https://")
                || trimmed.starts_with("proxy://")
            {
                let clean = normalize_jar_proxy_url(trimmed, proxy_base);
                if (clean.starts_with("http://") || clean.starts_with("https://"))
                    && !out.iter().any(|d| d.url == clean)
                {
                    out.push(DanmakuSource {
                        name: format!("弹幕源 {}", out.len() + 1),
                        url: clean,
                    });
                }
            }
        }
        Value::Object(obj) => {
            if let Some(u) = obj.get("url").and_then(Value::as_str).map(str::trim) {
                if u.starts_with("http://")
                    || u.starts_with("https://")
                    || u.starts_with("proxy://")
                {
                    let clean = normalize_jar_proxy_url(u, proxy_base);
                    if (clean.starts_with("http://") || clean.starts_with("https://"))
                        && !out.iter().any(|d| d.url == clean)
                    {
                        let name = obj
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| format!("弹幕源 {}", out.len() + 1));
                        out.push(DanmakuSource { name, url: clean });
                    }
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                extract_danmaku_from_value(item, proxy_base, out);
            }
        }
        _ => {}
    }
}

fn extract_best_play_url(url_val: Option<&Value>) -> Option<String> {
    match url_val? {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Array(arr) => {
            // FongMi / TVBox alternating `[label, url, label, url]` or plain `[url, ...]`
            for item in arr {
                if let Some(s) = item.as_str() {
                    let t = s.trim();
                    if t.starts_with("http://")
                        || t.starts_with("https://")
                        || t.starts_with("proxy://")
                        || t.starts_with("rtmp://")
                        || t.starts_with("rtsp://")
                        || t.starts_with("file://")
                    {
                        return Some(t.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn normalize_jar_proxy_url(raw: &str, proxy_base: &str) -> String {
    let trimmed = raw.trim();
    let base = proxy_base.trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("proxy://") {
        let q = rest.strip_prefix('?').unwrap_or(rest);
        return format!("{base}/proxy?{q}");
    }
    if let Some(rest) = trimmed.strip_prefix("http://127.0.0.1:-1/") {
        return format!("{base}/{rest}");
    }
    trimmed.to_string()
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod desktop_host {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::Mutex;
    use tokio::sync::oneshot;

    struct RunningProcess {
        child: Child,
        stdin: ChildStdin,
        pending: Arc<Mutex<HashMap<String, oneshot::Sender<String>>>>,
    }

    struct HostManager {
        proc: Mutex<Option<RunningProcess>>,
    }

    fn manager() -> &'static HostManager {
        static MGR: OnceLock<HostManager> = OnceLock::new();
        MGR.get_or_init(|| HostManager {
            proc: Mutex::new(None),
        })
    }

    /// Finds `(java_binary, dragonfly-javahost.jar)` from bundle resources, env vars, or dev tree.
    pub fn resolve_runtime_paths() -> Option<(PathBuf, PathBuf)> {
        let jar = find_javahost_jar()?;
        let java = find_java_binary(&jar)?;
        Some((java, jar))
    }

    fn find_javahost_jar() -> Option<PathBuf> {
        if let Ok(env_jar) = std::env::var("DRAGONFLY_JAVAHOST_JAR") {
            let p = PathBuf::from(env_jar);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidates = [
                    dir.join("runtime/dragonfly-javahost.jar"),
                    dir.join("nsh/runtime/dragonfly-javahost.jar"),
                    dir.join("../Resources/runtime/dragonfly-javahost.jar"),
                    dir.join("../Resources/nsh/runtime/dragonfly-javahost.jar"),
                    dir.join("../runtime/dragonfly-javahost.jar"),
                ];
                for c in candidates {
                    if c.is_file() {
                        return Some(c);
                    }
                }
            }
        }
        // Workspace dev fallback
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/java-host/build/libs/dragonfly-javahost.jar");
        if dev.is_file() {
            return Some(dev);
        }
        if let Ok(cwd) = std::env::current_dir() {
            let rel = cwd.join("runtime/java-host/build/libs/dragonfly-javahost.jar");
            if rel.is_file() {
                return Some(rel);
            }
        }
        None
    }

    fn find_java_binary(jar_path: &Path) -> Option<PathBuf> {
        let bin_name = if cfg!(windows) { "java.exe" } else { "java" };

        if let Ok(env_bin) = std::env::var("DRAGONFLY_JAVA_BIN") {
            let p = PathBuf::from(env_bin);
            if p.is_file() {
                return Some(p);
            }
        }
        // 1. Prefer bundled compact jlink JRE sitting alongside dragonfly-javahost.jar ("点击即用"!)
        if let Some(rt_dir) = jar_path.parent() {
            let bundled = rt_dir.join("jre").join("bin").join(bin_name);
            if bundled.is_file() {
                return Some(bundled);
            }
        }
        // 2. JAVA_HOME
        if let Ok(jh) = std::env::var("JAVA_HOME") {
            let p = PathBuf::from(jh).join("bin").join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
        // 3. macOS installed JVMs (Zulu / Temurin / Oracle / Homebrew OpenJDK)
        #[cfg(target_os = "macos")]
        {
            if let Ok(entries) = std::fs::read_dir("/Library/Java/JavaVirtualMachines") {
                let mut jvms: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path().join("Contents/Home/bin/java"))
                    .filter(|p| p.is_file())
                    .collect();
                jvms.sort();
                jvms.reverse();
                if let Some(best) = jvms.into_iter().next() {
                    return Some(best);
                }
            }
            for brew_p in [
                "/opt/homebrew/opt/openjdk@21/bin/java",
                "/opt/homebrew/opt/openjdk@17/bin/java",
                "/opt/homebrew/opt/openjdk/bin/java",
            ] {
                let p = PathBuf::from(brew_p);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        // 4. PATH lookup
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let p = dir.join(bin_name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn ensure_spawned() -> Result<(), AppError> {
        let mgr = manager();
        let mut guard = mgr.proc.lock().map_err(|_| AppError::Spider {
            site_key: "jar".to_string(),
            message: "JavaHost lock poisoned".to_string(),
        })?;

        if let Some(rp) = guard.as_mut() {
            if matches!(rp.child.try_wait(), Ok(None)) {
                return Ok(());
            }
            *guard = None;
        }

        let (java_bin, jar_path) = resolve_runtime_paths().ok_or_else(|| AppError::Spider {
            site_key: "jar".to_string(),
            message: "未找到本地 JavaHost 运行时（dragonfly-javahost.jar / JRE）".to_string(),
        })?;

        let mut cmd = Command::new(&java_bin);
        cmd.arg("-Xmx512m")
            .arg("-XX:+IgnoreUnrecognizedVMOptions")
            .arg("-XX:+UnlockDiagnosticVMOptions")
            .arg("-XX:-BytecodeVerificationLocal")
            .arg("-XX:-BytecodeVerificationRemote")
            .arg("-Djava.awt.headless=true")
            .arg("-jar")
            .arg(&jar_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| AppError::Spider {
            site_key: "jar".to_string(),
            message: format!("启动本地 JavaHost 失败: {e}"),
        })?;

        let mut stdin = child.stdin.take().ok_or_else(|| AppError::Spider {
            site_key: "jar".to_string(),
            message: "JavaHost stdin unavailable".to_string(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| AppError::Spider {
            site_key: "jar".to_string(),
            message: "JavaHost stdout unavailable".to_string(),
        })?;

        // Push initial configure payload immediately
        let cfg_line = build_configure_payload().to_string();
        let _ = writeln!(stdin, "{cfg_line}");
        let _ = stdin.flush();

        // Dedicated per-process pending map so an exiting reader from a dead subprocess
        // can NEVER clear in-flight waiters belonging to a newly respawned subprocess!
        let proc_pending: Arc<Mutex<HashMap<String, oneshot::Sender<String>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = Arc::clone(&proc_pending);
        std::thread::Builder::new()
            .name("dragonfly-javahost-reader".to_string())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line_res in reader.lines() {
                    let Ok(line) = line_res else {
                        break;
                    };
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                        if let Some(id) = v.get("id").and_then(Value::as_str) {
                            let tx = reader_pending.lock().ok().and_then(|mut m| m.remove(id));
                            if let Some(sender) = tx {
                                let _ = sender.send(trimmed.to_string());
                            }
                        }
                    }
                }
                // Wake any remaining waiters for THIS dead subprocess only
                if let Ok(mut m) = reader_pending.lock() {
                    m.clear();
                }
            })
            .ok();

        *guard = Some(RunningProcess {
            child,
            stdin,
            pending: proc_pending,
        });
        Ok(())
    }

    pub fn configure_if_running(payload: Value) {
        let mgr = manager();
        if let Ok(mut guard) = mgr.proc.lock() {
            if let Some(rp) = guard.as_mut() {
                if matches!(rp.child.try_wait(), Ok(None)) {
                    let _ = writeln!(rp.stdin, "{payload}");
                    let _ = rp.stdin.flush();
                }
            }
        }
    }

    pub fn clear_qr_best_effort() {
        configure_if_running(json!({ "id": next_req_id(), "cmd": "clear_qr" }));
    }

    pub async fn send_request(
        req_id: &str,
        req_line: &str,
        timeout: Duration,
    ) -> Result<String, AppError> {
        ensure_spawned()?;
        let mgr = manager();
        let (tx, rx) = oneshot::channel();

        // Register waiter on the exact active process instance and write request under proc lock
        let (proc_pending, write_res) = {
            let mut guard = mgr.proc.lock().map_err(|_| AppError::Spider {
                site_key: "jar".to_string(),
                message: "JavaHost proc lock poisoned".to_string(),
            })?;
            if let Some(rp) = guard.as_mut() {
                let pending = Arc::clone(&rp.pending);
                {
                    let mut map = pending.lock().map_err(|_| AppError::Spider {
                        site_key: "jar".to_string(),
                        message: "JavaHost pending lock poisoned".to_string(),
                    })?;
                    map.insert(req_id.to_string(), tx);
                }
                let res = writeln!(rp.stdin, "{req_line}").and_then(|()| rp.stdin.flush());
                if res.is_err() {
                    *guard = None;
                }
                (Some(pending), res)
            } else {
                (
                    None,
                    Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "JavaHost not running",
                    )),
                )
            }
        };

        if let Err(e) = write_res {
            if let Some(ref pending) = proc_pending {
                if let Ok(mut map) = pending.lock() {
                    map.remove(req_id);
                }
            }
            return Err(AppError::Spider {
                site_key: "jar".to_string(),
                message: format!("发送 JavaHost 请求失败: {e}"),
            });
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => Err(AppError::Spider {
                site_key: "jar".to_string(),
                message: "JavaHost 工作进程异常退出".to_string(),
            }),
            Err(_) => {
                if let Some(ref pending) = proc_pending {
                    if let Ok(mut map) = pending.lock() {
                        map.remove(req_id);
                    }
                }
                Err(AppError::Spider {
                    site_key: "jar".to_string(),
                    message: format!("JAR 爬虫请求超时（{}s）", timeout.as_secs()),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bili_array_play_url_and_rewrites_proxy() {
        let raw = r#"{
            "parse": 0,
            "jx": 0,
            "url": ["清晰 480P", "proxy://do=bili&aid=123&cid=456", "流畅 360P", "http://127.0.0.1:9978/proxy?do=bili&qn=16"],
            "header": "{\"User-Agent\":\"BiliTest/1.0\",\"Referer\":\"https://www.bilibili.com\"}",
            "subs": [{"url": "proxy://do=sub&id=1", "name": "中文字幕", "lang": "zh", "format": "srt"}],
            "subt": "https://example.com/extra.ass"
        }"#;
        let stream = parse_jar_player_response("bili", raw, "http://127.0.0.1:9978").unwrap();
        assert_eq!(
            stream.url,
            "http://127.0.0.1:9978/proxy?do=bili&aid=123&cid=456"
        );
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("BiliTest/1.0")
        );
        assert_eq!(stream.subtitles.len(), 2);
        assert_eq!(
            stream.subtitles[0].url,
            "http://127.0.0.1:9978/proxy?do=sub&id=1"
        );
        assert_eq!(stream.subtitles[0].name, "中文字幕");
        assert_eq!(stream.subtitles[1].url, "https://example.com/extra.ass");
    }

    #[tokio::test]
    #[ignore = "Hits live FanTaiYing & WangErXiao TVBox/YingshiCang/FongMi JAR repos through Rust JarSpider -> JavaHost"]
    async fn live_rust_jar_spider_runs_fantaiying_and_wangerxiao_end_to_end() {
        assert!(
            is_local_jar_runtime_available(),
            "local JavaHost runtime must be detected"
        );
        let client = reqwest::Client::builder()
            .user_agent("okhttp/3.15")
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();

        // 1. Live FanTaiYing (libftyguard.so ARM64 native guard)
        let fty_jar = "https://xiuxiu-pro-new.meitudata.com/posters/29274aabc93ee5a8d371441eeecc9245.jpg;md5;f78e7f35f6e342f27de9e855799248bd".to_string();
        set_active_spider_jar(Some(fty_jar.clone()));
        let fty_site = SiteConfig {
            key: "粤迷".to_string(),
            name: "粤迷港剧".to_string(),
            site_type: core_model::SiteType::Js,
            api: "csp_MaiDuiDuiGuard".to_string(),
            ext: Some(Value::String(String::new())),
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: HashMap::new(),
            searchable: true,
            quick_search: true,
            filterable: true,
            weight: 0,
        };
        assert!(crate::is_site_runnable(&fty_site));
        let spider = crate::create_spider(fty_site, client.clone()).unwrap();
        let (cats, _) = spider.home().await.expect("FTY home()");
        assert!(!cats.is_empty(), "FTY MaiDuiDuiGuard returned categories");
        let items = spider
            .category(&cats[0].type_id, 1, &HashMap::new())
            .await
            .expect("FTY category()");
        assert!(!items.is_empty(), "FTY MaiDuiDuiGuard returned VOD list");
        let detail = spider.detail(&items[0].vod_id).await.expect("FTY detail()");
        assert!(
            !detail.play_sources.is_empty(),
            "FTY MaiDuiDuiGuard returned play sources"
        );
        println!(
            "[LIVE RUST JAR] FTY MaiDuiDuiGuard PASS: cats={}, items={}, first={} ({} eps)",
            cats.len(),
            items.len(),
            detail.summary.title,
            detail.play_sources[0].episodes.len()
        );

        // 2. Live WangErXiao (libDexNative.so ARM64 native guard + R8 DEX)
        let wex_jar = "http://oss4liview.moji.com/thd_file/2026/12/24/8c3038c1f362ca21a4420512ef464c4d.jpg;md5;d9a7b9f8074eb7fac55ac64a5f045227".to_string();
        set_active_spider_jar(Some(wex_jar));
        let wex_site = SiteConfig {
            key: "韩剧".to_string(),
            name: "韩剧秒播".to_string(),
            site_type: core_model::SiteType::Js,
            api: "csp_WexAiHanXiaoQuanGuard".to_string(),
            ext: Some(Value::String(String::new())),
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: HashMap::new(),
            searchable: true,
            quick_search: true,
            filterable: true,
            weight: 0,
        };
        assert!(crate::is_site_runnable(&wex_site));
        let wex_spider = crate::create_spider(wex_site, client).unwrap();
        let (wcats, witems) = wex_spider.home().await.expect("WEX home()");
        assert!(!wcats.is_empty() && !witems.is_empty());
        let wdetail = wex_spider
            .detail(&witems[0].vod_id)
            .await
            .expect("WEX detail()");
        assert!(!wdetail.play_sources.is_empty());
        let ep = &wdetail.play_sources[0].episodes[0];
        let stream = wex_spider
            .resolve_play_url(&wdetail.play_sources[0].flag, &ep.url)
            .await
            .expect("WEX player()");
        assert!(
            stream.url.starts_with("http://") || stream.url.starts_with("https://"),
            "WEX playable stream URL: {}",
            stream.url
        );
        println!(
            "[LIVE RUST JAR] WEX HanXiaoQuanGuard PASS: cats={}, items={}, detail={}, stream={}",
            wcats.len(),
            witems.len(),
            wdetail.summary.title,
            &stream.url[..stream.url.len().min(80)]
        );
        set_active_spider_jar(None);
    }

    #[tokio::test]
    async fn with_jar_qr_scope_isolates_concurrent_requests() {
        let play_fut = with_jar_qr_scope(async {
            capture_qr_from_response(&json!({
                "qr": {
                    "id": "qr-play-ep3",
                    "title": "夸克授权",
                    "message": "扫码播放第3集",
                    "data_uri": "data:image/png;base64,AAAA",
                    "image_url": "http://127.0.0.1:9978/qr/qr-play-ep3.png"
                }
            }));
            "play-done"
        });
        let home_fut = with_jar_qr_scope(async {
            tokio::task::yield_now().await;
            capture_qr_from_response(&json!({"raw": "{}"}));
            "home-done"
        });
        let ((p_res, p_qr), (h_res, h_qr)) = tokio::join!(play_fut, home_fut);
        assert_eq!(p_res, "play-done");
        assert_eq!(h_res, "home-done");
        assert_eq!(p_qr.as_ref().map(|q| q.id.as_str()), Some("qr-play-ep3"));
        assert!(
            h_qr.is_none(),
            "Concurrent home call must NOT claim play call's global QR"
        );
        clear_pending_jar_qr();
    }
}
