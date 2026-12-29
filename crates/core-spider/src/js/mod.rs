//! QuickJS (`rquickjs`) sandboxed spider engine for CatVodOpen (async ES modules) and DrPy2 rules.
//!
//! Each site executes in its own isolated QuickJS `Runtime` & `Context` with:
//! - Memory limit (default 32 MB) & stack limit (1 MB)
//! - Single-call execution timeout via bytecode interrupt handler + microtask deadline guard
//! - Full Async/Promise microtask draining (`ctx.execute_pending_job()`)
//! - Full ES module normalizer (`import * as`, `import cheerio`, `export function __jsEvalReturn()`,
//!   `export async function`, `export default`, `export { ... }`)
//! - Complete global bridges: `req(url, options)` (form/multipart/buffer/GBK/multi-Set-Cookie/hosts),
//!   `local.get`/`local.set`/`local.delete`, `jsp`/`cheerio` (`scraper` CSS + root attr),
//!   full `CryptoJS` (AES-CBC/ECB, PKCS7/Zero/NoPadding, MD5/SHA1/SHA256/SHA512/HMAC), `dayjs`, `_`,
//!   and a full DrPy2 adapter (`模板` templates, `js:`/`$js.toString()`, `json:`, `double`,
//!   `[firstPage]`, `;post`, `:eq(#id)`, `lazy`).

pub mod crypto;
pub mod html;
mod permissions;
pub use permissions::JsPermissions;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use core_model::{
    AppError, Category, PlayableStream, SiteConfig, SubtitleTrack, VodDetail, VodSummary,
};
use core_storage::Storage;
use reqwest::Method;
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde::Deserialize;
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tracing::{debug, warn};
use url::Url;

use crate::cms::{parse_cms_json_detail, parse_cms_json_list};
use crate::SpiderEngine;

/// Default QuickJS memory cap per site (SPEC Section 5.2: 32 MB).
pub const DEFAULT_JS_MEMORY_LIMIT: usize = 32 * 1024 * 1024;
/// Default QuickJS single-call execution timeout (SPEC Section 5.2: 8 seconds).
pub const DEFAULT_JS_EXEC_TIMEOUT: Duration = Duration::from_secs(8);
const DEFAULT_JS_STACK_LIMIT: usize = 1024 * 1024;

/// Sandbox limits for a single [`JsSpider`] instance.
#[derive(Debug, Clone)]
pub struct JsSandboxConfig {
    pub memory_limit_bytes: usize,
    pub exec_timeout: Duration,
}

impl Default for JsSandboxConfig {
    fn default() -> Self {
        Self {
            memory_limit_bytes: DEFAULT_JS_MEMORY_LIMIT,
            exec_timeout: DEFAULT_JS_EXEC_TIMEOUT,
        }
    }
}

/// Site-scoped local KV bridge shared between QuickJS and optional SQLite `Storage`.
#[derive(Clone)]
struct LocalKvBridge {
    permissions: JsPermissions,
    site_key: String,
    memory: Arc<Mutex<HashMap<String, String>>>,
    storage: Option<Storage>,
    rt_handle: tokio::runtime::Handle,
}

impl LocalKvBridge {
    fn key_for(&self, id: &str, key: &str) -> String {
        // Preserve unambiguous legacy keys (including literal "%3A"). Never interpret
        // a legacy delimiter as part of a site name, or read another site's old key.
        if ![&self.site_key, id, key].iter().any(|s| s.contains(':')) {
            return format!("spider_local::{}::{id}::{key}", self.site_key);
        }
        format!(
            "spider_local_v2::{}:{}{}:{id}{key}",
            self.site_key.len(),
            self.site_key,
            id.len()
        )
    }

    fn get(&self, id: &str, key: &str) -> String {
        if !self.permissions.local_read {
            return String::new();
        }
        let full_key = self.key_for(id, key);
        if let Ok(guard) = self.memory.lock() {
            if let Some(val) = guard.get(&full_key) {
                return val.clone();
            }
        }
        if let Some(storage) = &self.storage {
            let storage = storage.clone();
            let k = full_key.clone();
            if let Ok(Some(val)) = self.rt_handle.block_on(storage.get_kv(&k)) {
                if let Ok(mut guard) = self.memory.lock() {
                    guard.insert(full_key, val.clone());
                }
                return val;
            }
        }
        String::new()
    }

    fn set(&self, id: &str, key: &str, value: &str) {
        if !self.permissions.local_write {
            return;
        }
        let full_key = self.key_for(id, key);
        if let Ok(mut guard) = self.memory.lock() {
            guard.insert(full_key.clone(), value.to_string());
        }
        if let Some(storage) = &self.storage {
            let storage = storage.clone();
            let val = value.to_string();
            let _ = self.rt_handle.block_on(storage.set_kv(full_key, val));
        }
    }

    fn delete(&self, id: &str, key: &str) {
        if !self.permissions.local_delete {
            return;
        }
        let full_key = self.key_for(id, key);
        if let Ok(mut guard) = self.memory.lock() {
            guard.remove(&full_key);
        }
        if let Some(storage) = &self.storage {
            let storage = storage.clone();
            let _ = self.rt_handle.block_on(storage.delete_kv(&full_key));
        }
    }
}

enum JsCommand {
    Call {
        method: &'static str,
        args_json: String,
        reply: oneshot::Sender<Result<String, AppError>>,
    },
    Eval {
        code: String,
        reply: oneshot::Sender<Result<String, AppError>>,
    },
}

/// Sandboxed QuickJS spider supporting both async CatVodOpen JS and full DrPy2 rules.
///
/// Each site owns an isolated QuickJS `Runtime` & `Context` hosted on a dedicated
/// worker thread (`std::thread`), keeping the site's initialized JS state alive
/// across calls while remaining 100% `Send + Sync` and non-blocking for Tokio.
#[derive(Clone)]
pub struct JsSpider {
    host_permissions: JsPermissions,
    site: SiteConfig,
    inline_script: Option<String>,
    config: JsSandboxConfig,
    storage: Option<Storage>,
    actor_tx: Arc<AsyncMutex<Option<std_mpsc::Sender<JsCommand>>>>,
    local_memory: Arc<Mutex<HashMap<String, String>>>,
}

impl JsSpider {
    /// Creates a `JsSpider` that fetches its JS source from `site.api` (or `site.ext` if `drpy`).
    pub fn new(site: SiteConfig, config: JsSandboxConfig, storage: Option<Storage>) -> Self {
        Self {
            site,
            host_permissions: JsPermissions::LEGACY,
            inline_script: None,
            config,
            storage,
            actor_tx: Arc::new(AsyncMutex::new(None)),
            local_memory: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Creates a `JsSpider` directly from an in-memory JS source string (ideal for fixtures/tests).
    pub fn from_source(
        site: SiteConfig,
        script_source: impl Into<String>,
        config: JsSandboxConfig,
        storage: Option<Storage>,
    ) -> Self {
        Self {
            site,
            host_permissions: JsPermissions::LEGACY,
            inline_script: Some(script_source.into()),
            config,
            storage,
            actor_tx: Arc::new(AsyncMutex::new(None)),
            local_memory: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Tighten host permissions, even for legacy sites. A running clone must never
    /// supply its already initialized, more privileged actor to the restricted copy.
    pub fn with_permission_limit(mut self, limit: JsPermissions) -> Self {
        self.host_permissions = self.host_permissions.restricted_by(limit);
        self.actor_tx = Arc::new(AsyncMutex::new(None));
        self
    }

    /// Evaluates a raw JS expression inside this spider's isolated sandbox (useful for diagnostics/tests).
    pub async fn eval_script_for_test(&self, code: String) -> Result<String, AppError> {
        let tx = self.ensure_actor().await?;
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(JsCommand::Eval {
            code,
            reply: reply_tx,
        })
        .map_err(|_| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "QuickJS sandbox worker closed".into(),
        })?;
        reply_rx.await.map_err(|_| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "QuickJS sandbox worker dropped reply".into(),
        })?
    }

    async fn resolve_script_source(&self, permissions: JsPermissions) -> Result<String, AppError> {
        if let Some(src) = &self.inline_script {
            return Ok(src.clone());
        }

        // For drpy sites whose `api` is a generic `drpy2.min.js` wrapper and `ext` is the rule `.js` URL/file,
        // fetch `ext` directly so our built-in DrPy2 engine executes the rule cleanly.
        let target_url = if let Some(ext_str) = self.site.ext.as_ref().and_then(|v| v.as_str()) {
            let trimmed_ext = ext_str.trim();
            let api_lower = self.site.api.to_ascii_lowercase();
            let ext_is_url_or_file = trimmed_ext.starts_with("http://")
                || trimmed_ext.starts_with("https://")
                || trimmed_ext.starts_with("file://");
            if api_lower.contains("drpy") && ext_is_url_or_file {
                // Strip optional `?type=url&params=...` suffix before fetching the rule JS itself
                trimmed_ext
                    .split_once('?')
                    .filter(|(base, _)| base.to_ascii_lowercase().ends_with(".js"))
                    .map(|(base, _)| base)
                    .unwrap_or(trimmed_ext)
            } else {
                self.site.api.trim()
            }
        } else {
            self.site.api.trim()
        };

        if target_url.starts_with("http://") || target_url.starts_with("https://") {
            if !permissions.network {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "QuickJS 缺少 network 权限".into(),
                });
            }
            let (rewritten_url, orig_host) = core_model::hosts::resolve_host_override(target_url);
            let client = build_http_client(&rewritten_url, self.config.exec_timeout, true)?;
            let mut req = client.get(&rewritten_url);
            if let Some(h) = orig_host {
                req = req.header("Host", h);
            }
            for (k, v) in &self.site.headers {
                req = req.header(k, v);
            }
            let resp = req.send().await.map_err(|e| {
                AppError::Network(format!(
                    "Failed to fetch JS spider script '{target_url}': {e}"
                ))
            })?;
            if !resp.status().is_success() {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: format!(
                        "HTTP {} fetching JS spider script '{target_url}'",
                        resp.status()
                    ),
                });
            }
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let bytes = resp.bytes().await.map_err(|e| {
                AppError::Network(format!("Failed to read JS spider script body: {e}"))
            })?;
            return Ok(crypto::decode_response_bytes(&bytes, None, ct.as_deref()));
        }

        if let Some(local_path) = target_url.strip_prefix("file://") {
            if !permissions.file_source {
                return Err(AppError::Spider {
                    site_key: self.site.key.clone(),
                    message: "QuickJS 缺少 source.file 权限".into(),
                });
            }
            let resolved_path = Url::parse(target_url)
                .ok()
                .and_then(|u| u.to_file_path().ok())
                .unwrap_or_else(|| std::path::PathBuf::from(local_path));
            let bytes = std::fs::read(&resolved_path).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!(
                    "Failed to read local JS spider '{}': {e}",
                    resolved_path.display()
                ),
            })?;
            return Ok(crypto::decode_response_bytes(&bytes, None, None));
        }

        Err(AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Unsupported JS spider script location: '{target_url}'"),
        })
    }

    async fn ensure_actor(&self) -> Result<std_mpsc::Sender<JsCommand>, AppError> {
        let mut guard = self.actor_tx.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }

        let permissions = JsPermissions::for_site(&self.site)?.restricted_by(self.host_permissions);
        let script = self.resolve_script_source(permissions).await?;
        let normalized_script = normalize_es_module_script(&script);
        let site_key = self.site.key.clone();
        let site_type_code = self.site.site_type.as_code();
        let ext_value = self
            .site
            .ext
            .clone()
            .unwrap_or_else(|| serde_json::Value::String(String::new()));
        let default_headers = self.site.headers.clone();
        let config = self.config.clone();
        let rt_handle = tokio::runtime::Handle::current();
        let local_bridge = LocalKvBridge {
            permissions,
            site_key: site_key.clone(),
            memory: Arc::clone(&self.local_memory),
            storage: self.storage.clone(),
            rt_handle: rt_handle.clone(),
        };

        let (cmd_tx, cmd_rx) = std_mpsc::channel::<JsCommand>();
        let (init_tx, init_rx) = oneshot::channel::<Result<(), AppError>>();
        let thread_site_key = site_key.clone();

        std::thread::Builder::new()
            .name(format!("omnibox-js-{thread_site_key}"))
            .spawn(move || {
                run_js_actor(
                    thread_site_key,
                    site_type_code,
                    normalized_script,
                    ext_value,
                    default_headers,
                    config,
                    rt_handle,
                    local_bridge,
                    cmd_rx,
                    init_tx,
                );
            })
            .map_err(|e| AppError::Spider {
                site_key: site_key.clone(),
                message: format!("Failed to spawn QuickJS sandbox thread: {e}"),
            })?;

        init_rx.await.map_err(|_| AppError::Spider {
            site_key: site_key.clone(),
            message: "QuickJS sandbox thread exited during initialization".into(),
        })??;

        *guard = Some(cmd_tx.clone());
        Ok(cmd_tx)
    }

    async fn call_spider_method(
        &self,
        method: &'static str,
        args: Vec<serde_json::Value>,
    ) -> Result<String, AppError> {
        let tx = self.ensure_actor().await?;
        let args_json = serde_json::to_string(&args).map_err(|e| AppError::Spider {
            site_key: self.site.key.clone(),
            message: format!("Failed to serialize JS args: {e}"),
        })?;
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(JsCommand::Call {
            method,
            args_json,
            reply: reply_tx,
        })
        .map_err(|_| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "QuickJS sandbox worker closed".into(),
        })?;

        reply_rx.await.map_err(|_| AppError::Spider {
            site_key: self.site.key.clone(),
            message: "QuickJS sandbox worker dropped reply".into(),
        })?
    }
}

#[allow(clippy::too_many_arguments)]
fn run_js_actor(
    site_key: String,
    site_type_code: i32,
    normalized_script: String,
    ext_value: serde_json::Value,
    default_headers: HashMap<String, String>,
    config: JsSandboxConfig,
    rt_handle: tokio::runtime::Handle,
    local_bridge: LocalKvBridge,
    cmd_rx: std_mpsc::Receiver<JsCommand>,
    init_tx: oneshot::Sender<Result<(), AppError>>,
) {
    let rt = match Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            let _ = init_tx.send(Err(AppError::Spider {
                site_key,
                message: format!("Failed to create QuickJS runtime: {e}"),
            }));
            return;
        }
    };
    rt.set_memory_limit(config.memory_limit_bytes);
    rt.set_max_stack_size(DEFAULT_JS_STACK_LIMIT);

    let deadline_ms = Arc::new(AtomicU64::new(0));
    let interrupt_deadline = Arc::clone(&deadline_ms);
    rt.set_interrupt_handler(Some(Box::new(move || {
        let d = interrupt_deadline.load(Ordering::Relaxed);
        d != 0 && now_epoch_ms() >= d
    })));

    let ctx = match Context::full(&rt) {
        Ok(c) => c,
        Err(e) => {
            let _ = init_tx.send(Err(AppError::Spider {
                site_key,
                message: format!("Failed to create QuickJS context: {e}"),
            }));
            return;
        }
    };

    let init_res = run_with_deadline(&deadline_ms, config.exec_timeout, || {
        ctx.with(|ctx| {
            install_bridges(
                &ctx,
                &site_key,
                &rt_handle,
                &local_bridge,
                &default_headers,
                &deadline_ms,
            )?;
            ctx.eval::<(), _>(JS_PRELUDE)
                .catch(&ctx)
                .map_err(|e| AppError::Spider {
                    site_key: site_key.clone(),
                    message: format!("QuickJS prelude failed: {e}"),
                })?;
            ctx.eval::<(), _>(normalized_script.as_str())
                .catch(&ctx)
                .map_err(|e| AppError::Spider {
                    site_key: site_key.clone(),
                    message: format!("Failed loading spider script: {e}"),
                })?;

            let cfg_json = serde_json::json!({
                "skey": site_key,
                "stype": site_type_code,
                "ext": ext_value,
            })
            .to_string();
            let setup_expr = format!("globalThis.__omnibox_init_cfg = {cfg_json};");
            ctx.eval::<(), _>(setup_expr)
                .catch(&ctx)
                .map_err(|e| AppError::Spider {
                    site_key: site_key.clone(),
                    message: format!("Failed setting init cfg: {e}"),
                })?;

            invoke_method_with_microtasks(
                &ctx,
                &site_key,
                "init",
                "[__omnibox_make_init_arg()]",
                &deadline_ms,
            )?;
            Ok(())
        })
    });

    if let Err(err) = init_res {
        let _ = init_tx.send(Err(err));
        return;
    }

    debug!(
        target: "core_spider",
        site = %site_key,
        mem_limit = config.memory_limit_bytes,
        timeout_ms = config.exec_timeout.as_millis() as u64,
        "Initialized isolated QuickJS spider sandbox"
    );
    let _ = init_tx.send(Ok(()));

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            JsCommand::Call {
                method,
                args_json,
                reply,
            } => {
                let res = run_with_deadline(&deadline_ms, config.exec_timeout, || {
                    ctx.with(|ctx| {
                        invoke_method_with_microtasks(
                            &ctx,
                            &site_key,
                            method,
                            &args_json,
                            &deadline_ms,
                        )
                    })
                });
                let _ = reply.send(res);
            }
            JsCommand::Eval { code, reply } => {
                let res = run_with_deadline(&deadline_ms, config.exec_timeout, || {
                    ctx.with(|ctx| {
                        let out = ctx.eval::<String, _>(code).catch(&ctx).map_err(|e| {
                            AppError::Spider {
                                site_key: site_key.clone(),
                                message: format!("QuickJS eval error: {e}"),
                            }
                        })?;
                        while ctx.execute_pending_job() {
                            let d = deadline_ms.load(Ordering::Relaxed);
                            if d != 0 && now_epoch_ms() >= d {
                                break;
                            }
                        }
                        Ok(out)
                    })
                });
                let _ = reply.send(res);
            }
        }
    }
}

/// Calls `__omnibox_invoke(method, args)` and drains QuickJS Promise microtasks until completion
/// or execution deadline. Supports both synchronous functions and `async` functions returning Promises.
fn invoke_method_with_microtasks<'js>(
    ctx: &rquickjs::Ctx<'js>,
    site_key: &str,
    method: &str,
    args_expr: &str,
    deadline_ms: &Arc<AtomicU64>,
) -> Result<String, AppError> {
    let invoke_expr = format!("__omnibox_invoke({method:?}, {args_expr})");
    ctx.eval::<(), _>(invoke_expr).catch(ctx).map_err(|e| {
        warn!(target: "core_spider", site = %site_key, method, error = %e, "QuickJS invoke error");
        AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("JS {method}() error: {e}"),
        }
    })?;

    while ctx.execute_pending_job() {
        let d = deadline_ms.load(Ordering::Relaxed);
        if d != 0 && now_epoch_ms() >= d {
            return Err(AppError::Spider {
                site_key: site_key.to_string(),
                message: format!("JS {method}() async execution timed out"),
            });
        }
    }

    let globals = ctx.globals();
    let done: bool = globals.get("__omnibox_done").unwrap_or(false);
    let err_msg: String = globals.get("__omnibox_err").unwrap_or_default();
    if !err_msg.is_empty() {
        warn!(target: "core_spider", site = %site_key, method, error = %err_msg, "QuickJS spider threw error");
        return Err(AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("JS {method}() error: {err_msg}"),
        });
    }
    if !done {
        return Err(AppError::Spider {
            site_key: site_key.to_string(),
            message: format!("JS {method}() returned an unresolved Promise"),
        });
    }
    let res: String = globals.get("__omnibox_res").unwrap_or_default();
    Ok(res)
}

#[async_trait]
impl SpiderEngine for JsSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let home_raw = self
            .call_spider_method("home", vec![serde_json::Value::Bool(true)])
            .await?;
        let (cats, mut items) = parse_cms_json_list(&self.site.key, &home_raw)?;

        // CatVod sources often return categories in `home()` and recommended posters in `homeVod()` / `homeVideo()`.
        if items.is_empty() {
            for vod_method in ["homeVod", "homeVideo"] {
                if let Ok(vod_raw) = self.call_spider_method(vod_method, Vec::new()).await {
                    if let Ok((_, vod_items)) = parse_cms_json_list(&self.site.key, &vod_raw) {
                        if !vod_items.is_empty() {
                            items = vod_items;
                            break;
                        }
                    }
                }
            }
        }
        Ok((cats, items))
    }

    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError> {
        let filter_val =
            serde_json::to_value(filters).unwrap_or(serde_json::Value::Object(Default::default()));
        let raw = self
            .call_spider_method(
                "category",
                vec![
                    serde_json::Value::String(tid.to_string()),
                    serde_json::Value::String(page.max(1).to_string()),
                    serde_json::Value::Bool(!filters.is_empty()),
                    filter_val,
                ],
            )
            .await?;
        let (_, items) = parse_cms_json_list(&self.site.key, &raw)?;
        Ok(items)
    }

    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError> {
        let raw = self
            .call_spider_method(
                "detail",
                vec![serde_json::Value::String(vod_id.to_string())],
            )
            .await?;
        parse_cms_json_detail(&self.site.key, &raw)
    }

    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError> {
        let raw = self
            .call_spider_method(
                "search",
                vec![
                    serde_json::Value::String(keyword.to_string()),
                    serde_json::Value::Bool(false),
                    serde_json::Value::String(page.max(1).to_string()),
                ],
            )
            .await?;
        let (_, items) = parse_cms_json_list(&self.site.key, &raw)?;
        Ok(items)
    }

    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError> {
        let raw = self
            .call_spider_method(
                "play",
                vec![
                    serde_json::Value::String(flag.to_string()),
                    serde_json::Value::String(url.to_string()),
                    serde_json::Value::Array(Vec::new()),
                ],
            )
            .await?;

        parse_js_play_response(&self.site.key, &raw)
    }
}

/// Parses CatVodOpen / DrPy2 `play()` JSON responses supporting:
/// - `url` as String OR alternating quality array `["1080P", "https://...", "720P", "https://..."]`
/// - `header` / `headers` as JSON object OR stringified JSON object
/// - `subtitles` AND `subs` arrays (or single string URL)
pub fn parse_js_play_response(site_key: &str, raw: &str) -> Result<PlayableStream, AppError> {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(PlayableStream {
            url: trimmed.to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: false,
        });
    }

    let val: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| AppError::Spider {
        site_key: site_key.to_string(),
        message: format!("Invalid JS play() JSON response: {e}"),
    })?;

    let resolved_url = extract_play_url_from_value(val.get("url")).unwrap_or_default();
    if resolved_url.is_empty() {
        return Err(AppError::Spider {
            site_key: site_key.to_string(),
            message: "JS play() returned empty stream URL".into(),
        });
    }

    let mut headers = HashMap::new();
    for hkey in ["headers", "header"] {
        if let Some(hv) = val.get(hkey) {
            extract_headers_from_value(hv, &mut headers);
        }
    }

    let mut subtitles = Vec::new();
    for skey in ["subtitles", "subs", "subt"] {
        if let Some(sv) = val.get(skey) {
            extract_subtitles_from_value(sv, &mut subtitles);
        }
    }

    let mut danmaku = Vec::new();
    for dkey in ["danmaku", "danmu", "dm"] {
        if let Some(dv) = val.get(dkey) {
            extract_danmaku_from_js_value(dv, &mut danmaku);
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

fn extract_danmaku_from_js_value(v: &serde_json::Value, out: &mut Vec<core_model::DanmakuSource>) {
    // QuickJS spiders do not run a local `proxy://` HTTP host, so only concrete HTTP(S) danmaku
    // URLs are accepted here (prevents raw `proxy://` from being misread as a local file path, M09).
    match v {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if (t.starts_with("http://") || t.starts_with("https://"))
                && !out.iter().any(|d| d.url == t)
            {
                out.push(core_model::DanmakuSource {
                    name: format!("弹幕源 {}", out.len() + 1),
                    url: t.to_string(),
                });
            }
        }
        serde_json::Value::Object(obj) => {
            if let Some(u) = obj.get("url").and_then(|x| x.as_str()).map(str::trim) {
                if (u.starts_with("http://") || u.starts_with("https://"))
                    && !out.iter().any(|d| d.url == u)
                {
                    let name = obj
                        .get("name")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| format!("弹幕源 {}", out.len() + 1));
                    out.push(core_model::DanmakuSource {
                        name,
                        url: u.to_string(),
                    });
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                extract_danmaku_from_js_value(item, out);
            }
        }
        _ => {}
    }
}

fn extract_play_url_from_value(v: Option<&serde_json::Value>) -> Option<String> {
    let v = v?;
    match v {
        serde_json::Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        serde_json::Value::Array(arr) => {
            // TVBox/CatVodOpen multi-quality format: ["蓝光", "https://...", "超清", "https://..."]
            // Pick the first entry that looks like a URL (or index 1 in label/url pairs).
            for item in arr {
                if let Some(s) = item.as_str() {
                    let t = s.trim();
                    if t.starts_with("http://")
                        || t.starts_with("https://")
                        || t.starts_with("rtmp://")
                        || t.starts_with("rtsp://")
                        || t.starts_with("proxy://")
                    {
                        return Some(t.to_string());
                    }
                }
            }
            arr.get(1)
                .or_else(|| arr.first())
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        }
        _ => None,
    }
}

fn extract_headers_from_value(v: &serde_json::Value, out: &mut HashMap<String, String>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, val) in map {
                if let Some(s) = val.as_str() {
                    out.insert(k.clone(), s.to_string());
                } else if !val.is_null() {
                    out.insert(k.clone(), val.to_string());
                }
            }
        }
        serde_json::Value::String(raw) => {
            let t = raw.trim();
            if t.starts_with('{') {
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(t) {
                    extract_headers_from_value(&parsed, out);
                }
            }
        }
        _ => {}
    }
}

fn extract_subtitles_from_value(v: &serde_json::Value, out: &mut Vec<SubtitleTrack>) {
    match v {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                out.push(SubtitleTrack {
                    url: t.to_string(),
                    name: "外挂字幕".to_string(),
                    lang: None,
                    format: None,
                });
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(SubtitleTrack {
                            url: t.to_string(),
                            name: "外挂字幕".to_string(),
                            lang: None,
                            format: None,
                        });
                    }
                } else if let Some(obj) = item.as_object() {
                    let url = obj
                        .get("url")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .unwrap_or("");
                    if !url.is_empty() {
                        out.push(SubtitleTrack {
                            url: url.to_string(),
                            name: obj
                                .get("name")
                                .and_then(|x| x.as_str())
                                .unwrap_or("字幕")
                                .to_string(),
                            lang: obj
                                .get("lang")
                                .and_then(|x| x.as_str())
                                .map(ToOwned::to_owned),
                            format: obj
                                .get("format")
                                .and_then(|x| x.as_str())
                                .map(ToOwned::to_owned),
                        });
                    }
                }
            }
        }
        _ => {}
    }
}

fn install_bridges<'js>(
    ctx: &rquickjs::Ctx<'js>,
    site_key: &str,
    rt_handle: &tokio::runtime::Handle,
    local_bridge: &LocalKvBridge,
    default_headers: &HashMap<String, String>,
    deadline_ms: &Arc<AtomicU64>,
) -> Result<(), AppError> {
    let globals = ctx.globals();

    // 1. req(url, options) -> JSON string { code, headers, content }
    let network = local_bridge.permissions.network;
    let req_handle = rt_handle.clone();
    let req_deadline = Arc::clone(deadline_ms);
    let req_defaults = default_headers.clone();
    let req_fn = Function::new(
        ctx.clone(),
        move |url: String, options_json: String| -> String {
            if !network {
                return r#"{"code":0,"headers":{},"content":"","error":"network permission denied"}"#.into();
            }
            execute_js_http_req(
                &req_handle,
                &req_deadline,
                &req_defaults,
                &url,
                &options_json,
            )
        },
    )
    .map_err(|e| AppError::Spider {
        site_key: site_key.to_string(),
        message: format!("Failed to bind __omnibox_req: {e}"),
    })?;
    globals
        .set("__omnibox_req", req_fn)
        .map_err(map_js_err(site_key))?;

    // 2. local.get / local.set / local.delete
    let get_bridge = local_bridge.clone();
    globals
        .set(
            "__omnibox_local_get",
            Function::new(ctx.clone(), move |id: String, key: String| -> String {
                get_bridge.get(&id, &key)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;

    let set_bridge = local_bridge.clone();
    globals
        .set(
            "__omnibox_local_set",
            Function::new(ctx.clone(), move |id: String, key: String, val: String| {
                set_bridge.set(&id, &key, &val);
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;

    let del_bridge = local_bridge.clone();
    globals
        .set(
            "__omnibox_local_delete",
            Function::new(ctx.clone(), move |id: String, key: String| {
                del_bridge.delete(&id, &key);
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;

    // 3. jsp / Cheerio HTML CSS selector bridge (scraper)
    globals
        .set(
            "__omnibox_pdfa",
            Function::new(ctx.clone(), |html_src: String, parse: String| -> String {
                let items = html::pdfa(&html_src, &parse);
                serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_pdfh",
            Function::new(ctx.clone(), |html_src: String, parse: String| -> String {
                html::pdfh(&html_src, &parse)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_pd",
            Function::new(
                ctx.clone(),
                |html_src: String, parse: String, base_url: String| -> String {
                    html::pd(&html_src, &parse, &base_url)
                },
            )
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_attr",
            Function::new(ctx.clone(), |elem_html: String, attr: String| -> String {
                html::extract_root_attr(&elem_html, &attr)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_text",
            Function::new(ctx.clone(), |elem_html: String| -> String {
                html::extract_root_text(&elem_html)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_inner_html",
            Function::new(ctx.clone(), |elem_html: String| -> String {
                html::extract_root_inner_html(&elem_html)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_children",
            Function::new(ctx.clone(), |elem_html: String, sel: String| -> String {
                let kids = html::element_children(&elem_html, &sel);
                serde_json::to_string(&kids).unwrap_or_else(|_| "[]".into())
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_matches",
            Function::new(ctx.clone(), |elem_html: String, sel: String| -> bool {
                html::element_matches(&elem_html, &sel)
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;

    // 4. Full CryptoJS & encoding bridge
    globals
        .set(
            "__omnibox_b64_enc",
            Function::new(ctx.clone(), |s: String| crypto::base64_encode(&s))
                .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_b64_dec",
            Function::new(ctx.clone(), |s: String| {
                crypto::base64_decode(&s).unwrap_or_default()
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_convert_enc",
            Function::new(
                ctx.clone(),
                |data: String, from_enc: String, to_enc: String| -> String {
                    crypto::parse_encoded_bytes(&data, &from_enc)
                        .map(|bytes| crypto::format_encoded_bytes(&bytes, &to_enc))
                        .unwrap_or_default()
                },
            )
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_hash",
            Function::new(ctx.clone(), |algo: String, data_hex: String| -> String {
                let bytes = crypto::hex_decode(&data_hex).unwrap_or_default();
                crypto::hex_encode(&crypto::hash_bytes(&algo, &bytes))
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_hmac",
            Function::new(
                ctx.clone(),
                |algo: String, data_hex: String, key_hex: String| -> String {
                    let data = crypto::hex_decode(&data_hex).unwrap_or_default();
                    let key = crypto::hex_decode(&key_hex).unwrap_or_default();
                    crypto::hmac_bytes(&algo, &data, &key)
                        .map(|out| crypto::hex_encode(&out))
                        .unwrap_or_default()
                },
            )
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_aes_encrypt_hex",
            Function::new(
                ctx.clone(),
                |data_hex: String,
                 key_hex: String,
                 iv_hex: String,
                 mode: String,
                 padding: String|
                 -> String {
                    let data = crypto::hex_decode(&data_hex).unwrap_or_default();
                    let key = crypto::hex_decode(&key_hex).unwrap_or_default();
                    let iv = crypto::hex_decode(&iv_hex).unwrap_or_default();
                    crypto::aes_encrypt_bytes(&data, &key, &iv, &mode, &padding)
                        .map(|out| crypto::hex_encode(&out))
                        .unwrap_or_default()
                },
            )
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_aes_decrypt_hex",
            Function::new(
                ctx.clone(),
                |cipher_hex: String,
                 key_hex: String,
                 iv_hex: String,
                 mode: String,
                 padding: String|
                 -> String {
                    let cipher = crypto::hex_decode(&cipher_hex).unwrap_or_default();
                    let key = crypto::hex_decode(&key_hex).unwrap_or_default();
                    let iv = crypto::hex_decode(&iv_hex).unwrap_or_default();
                    crypto::aes_decrypt_bytes(&cipher, &key, &iv, &mode, &padding)
                        .map(|out| crypto::hex_encode(&out))
                        .unwrap_or_default()
                },
            )
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_md5",
            Function::new(ctx.clone(), |s: String| crypto::md5_hex(&s))
                .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_aes_enc",
            Function::new(ctx.clone(), |plain: String, key: String, iv: String| {
                crypto::aes_cbc_encrypt_b64(&plain, &key, &iv).unwrap_or_default()
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_aes_dec",
            Function::new(ctx.clone(), |cipher: String, key: String, iv: String| {
                crypto::aes_cbc_decrypt_b64(&cipher, &key, &iv).unwrap_or_default()
            })
            .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_url_enc",
            Function::new(ctx.clone(), |s: String| crypto::url_encode(&s))
                .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_url_dec",
            Function::new(ctx.clone(), |s: String| crypto::url_decode(&s))
                .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;
    globals
        .set(
            "__omnibox_gbk_enc",
            Function::new(ctx.clone(), |s: String| crypto::gbk_url_encode(&s))
                .map_err(map_js_err(site_key))?,
        )
        .map_err(map_js_err(site_key))?;

    Ok(())
}

fn execute_js_http_req(
    rt_handle: &tokio::runtime::Handle,
    deadline_ms: &Arc<AtomicU64>,
    default_headers: &HashMap<String, String>,
    url: &str,
    options_json: &str,
) -> String {
    let opts: JsReqOptions = serde_json::from_str(options_json).unwrap_or_default();
    let follow_redirects = opts.redirect.unwrap_or(1) != 0;

    let remaining_ms = {
        let d = deadline_ms.load(Ordering::Relaxed);
        let now = now_epoch_ms();
        if d > now {
            (d - now).min(opts.timeout.unwrap_or(8_000))
        } else {
            opts.timeout.unwrap_or(5_000)
        }
    };
    let timeout = Duration::from_millis(remaining_ms.max(100));

    let (rewritten_url, orig_host) = core_model::hosts::resolve_host_override(url);

    let client = match build_http_client(&rewritten_url, timeout, follow_redirects) {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({
                "code": 0,
                "headers": {},
                "content": "",
                "error": e.to_string()
            })
            .to_string();
        }
    };

    let method = opts
        .method
        .as_deref()
        .and_then(|m| Method::from_bytes(m.trim().to_ascii_uppercase().as_bytes()).ok())
        .unwrap_or(Method::GET);

    let body_opt = opts.body.or(opts.data);
    let post_type = opts
        .post_type
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let buffer_mode = opts.buffer.unwrap_or(0);
    let explicit_encoding = opts.encoding.clone();

    let mut headers_map = default_headers.clone();
    if let Some(h) = opts.headers {
        for (k, v) in h {
            headers_map.insert(k, v);
        }
    }

    let result = rt_handle.block_on(async move {
        let mut req = client.request(method, &rewritten_url);
        if let Some(host) = orig_host {
            req = req.header("Host", host);
        }
        let mut has_content_type = false;
        for (k, v) in headers_map {
            if k.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            req = req.header(k, v);
        }

        if let Some(body) = body_opt {
            match post_type.as_str() {
                "form" => {
                    if !has_content_type {
                        req = req.header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        );
                    }
                    let encoded = match body {
                        serde_json::Value::String(s) => s,
                        serde_json::Value::Object(map) => {
                            let pairs: Vec<(String, String)> = map
                                .into_iter()
                                .map(|(k, v)| {
                                    let val = match v {
                                        serde_json::Value::String(s) => s,
                                        other => other.to_string(),
                                    };
                                    (k, val)
                                })
                                .collect();
                            url::form_urlencoded::Serializer::new(String::new())
                                .extend_pairs(pairs)
                                .finish()
                        }
                        other => other.to_string(),
                    };
                    req = req.body(encoded);
                }
                "form-data" => {
                    let boundary = "----DragonflyFormBoundary7MA4YWxkTrZu0gW";
                    if !has_content_type {
                        req = req.header(
                            reqwest::header::CONTENT_TYPE,
                            format!("multipart/form-data; boundary={boundary}"),
                        );
                    }
                    let mut payload = String::new();
                    if let serde_json::Value::Object(map) = body {
                        for (k, v) in map {
                            let val = match v {
                                serde_json::Value::String(s) => s,
                                other => other.to_string(),
                            };
                            payload.push_str(&format!(
                                "--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{val}\r\n"
                            ));
                        }
                        payload.push_str(&format!("--{boundary}--\r\n"));
                    } else if let serde_json::Value::String(s) = body {
                        payload = s;
                    }
                    req = req.body(payload);
                }
                _ => match body {
                    serde_json::Value::String(s) => req = req.body(s),
                    other => {
                        if !has_content_type {
                            req = req.header(reqwest::header::CONTENT_TYPE, "application/json");
                        }
                        req = req.body(other.to_string());
                    }
                },
            }
        }

        let resp = req.send().await?;
        let code = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        // Preserve multi-value headers (especially `set-cookie`) as JSON arrays!
        let mut resp_headers: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        for (k, v) in resp.headers() {
            let Ok(val) = v.to_str() else { continue };
            let key = k.as_str().to_ascii_lowercase();
            match resp_headers.get_mut(&key) {
                Some(serde_json::Value::Array(arr)) => {
                    arr.push(serde_json::Value::String(val.to_string()));
                }
                Some(existing) => {
                    let prev = existing.clone();
                    *existing = serde_json::Value::Array(vec![
                        prev,
                        serde_json::Value::String(val.to_string()),
                    ]);
                }
                None => {
                    resp_headers.insert(key, serde_json::Value::String(val.to_string()));
                }
            }
        }

        let bytes = resp.bytes().await.unwrap_or_default();
        let content = if buffer_mode == 1 || buffer_mode == 2 {
            crypto::base64_encode_bytes(&bytes)
        } else {
            crypto::decode_response_bytes(
                &bytes,
                explicit_encoding.as_deref(),
                content_type.as_deref(),
            )
        };
        Ok::<(u16, serde_json::Value, String), reqwest::Error>((
            code,
            serde_json::Value::Object(resp_headers),
            content,
        ))
    });

    match result {
        Ok((code, headers, content)) => serde_json::json!({
            "code": code,
            "headers": headers,
            "content": content
        })
        .to_string(),
        Err(err) => serde_json::json!({
            "code": 0,
            "headers": {},
            "content": "",
            "error": err.to_string()
        })
        .to_string(),
    }
}

fn build_http_client(
    url: &str,
    timeout: Duration,
    follow_redirects: bool,
) -> Result<reqwest::Client, AppError> {
    let is_local = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1");

    let policy = if follow_redirects {
        reqwest::redirect::Policy::limited(10)
    } else {
        reqwest::redirect::Policy::none()
    };

    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(policy)
        .user_agent("okhttp/3.15");
    if is_local {
        builder = builder.no_proxy();
    } else {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder
        .build()
        .map_err(|e| AppError::Network(format!("QuickJS HTTP client build failed: {e}")))
}

fn run_with_deadline<F, T>(
    deadline_ms: &Arc<AtomicU64>,
    timeout: Duration,
    f: F,
) -> Result<T, AppError>
where
    F: FnOnce() -> Result<T, AppError>,
{
    struct ResetGuard(Arc<AtomicU64>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            self.0.store(0, Ordering::Relaxed);
        }
    }

    let deadline = now_epoch_ms().saturating_add(timeout.as_millis() as u64);
    deadline_ms.store(deadline, Ordering::Relaxed);
    let _guard = ResetGuard(Arc::clone(deadline_ms));
    f()
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn map_js_err(site_key: &str) -> impl Fn(rquickjs::Error) -> AppError + '_ {
    move |e| AppError::Spider {
        site_key: site_key.to_string(),
        message: format!("QuickJS bridge error: {e}"),
    }
}

/// Normalizes ES module `import` and `export` syntax (CatVodOpen / FongMi / DrPy2) so scripts
/// execute cleanly in QuickJS global mode with built-in `cat.js`, `cheerio`, `CryptoJS`, and `dayjs` shims.
pub fn normalize_es_module_script(script: &str) -> String {
    let mut lines_out = Vec::new();
    let mut named_export_lines = Vec::new();

    for line in script.lines() {
        let trimmed = line.trim();

        // 1. ES module `import ...`
        if trimmed.starts_with("import ") {
            if let Some(after_imp) = trimmed.strip_prefix("import ") {
                if let Some((binding, from_part)) = after_imp.split_once(" from ") {
                    let b = binding.trim();
                    let from_lower = from_part.to_ascii_lowercase();
                    // `import * as CryptoJS from '...'`
                    if let Some(alias) = b.strip_prefix("* as ").or_else(|| b.strip_prefix("*as "))
                    {
                        let alias = alias.trim();
                        let rhs = resolve_import_rhs(alias, &from_lower);
                        lines_out.push(format!("const {alias} = {rhs};"));
                        continue;
                    }
                    // `import { load, _ } from '...'`
                    if b.starts_with('{') && b.ends_with('}') {
                        let fixed = b.replace(" as ", ": ");
                        let rhs = resolve_import_rhs("", &from_lower);
                        lines_out.push(format!("const {fixed} = {rhs};"));
                        continue;
                    }
                    // `import cheerio, { load } from '...'`
                    if let Some((def_name, rest)) = b.split_once(',') {
                        let def_name = def_name.trim();
                        let rest = rest.trim().replace(" as ", ": ");
                        let rhs = resolve_import_rhs(def_name, &from_lower);
                        lines_out.push(format!("const {def_name} = {rhs};"));
                        if rest.starts_with('{') && rest.ends_with('}') {
                            lines_out.push(format!("const {rest} = globalThis.__cat_lib__;"));
                        }
                        continue;
                    }
                    // `import cheerio from '...'`
                    if !b.is_empty() && !b.contains('*') {
                        let rhs = resolve_import_rhs(b, &from_lower);
                        lines_out.push(format!("const {b} = {rhs};"));
                        continue;
                    }
                }
            }
            // Side-effect import (`import 'assets://...'`)
            lines_out.push(format!("// stripped: {trimmed}"));
            continue;
        }

        // 2. `export { init, home, ... };`
        if trimmed.starts_with("export {") || trimmed.starts_with("export{") {
            if let Some(start) = trimmed.find('{') {
                if let Some(end) = trimmed.rfind('}') {
                    let body = &trimmed[start + 1..end];
                    for entry in body.split(',') {
                        let item = entry.trim();
                        if item.is_empty() {
                            continue;
                        }
                        let (local, exported) = item
                            .split_once(" as ")
                            .map(|(l, e)| (l.trim(), e.trim()))
                            .unwrap_or((item, item));
                        named_export_lines.push(format!(
                            "if (typeof {local} !== 'undefined') globalThis.__named_exports__[{exported:?}] = {local};"
                        ));
                    }
                    continue;
                }
            }
        }

        // 3. `export function __jsEvalReturn()` / `export async function foo()` / `export function foo()`
        if let Some(rest) = trimmed.strip_prefix("export async function ") {
            if let Some(fn_name) = extract_js_ident(rest) {
                named_export_lines.push(format!(
                    "globalThis.__named_exports__[{fn_name:?}] = {fn_name};"
                ));
                if fn_name == "__jsEvalReturn" {
                    named_export_lines.push("globalThis.__jsEvalReturn = __jsEvalReturn;".into());
                }
            }
            lines_out.push(line.replacen("export async function ", "async function ", 1));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("export function ") {
            if let Some(fn_name) = extract_js_ident(rest) {
                named_export_lines.push(format!(
                    "globalThis.__named_exports__[{fn_name:?}] = {fn_name};"
                ));
                if fn_name == "__jsEvalReturn" {
                    named_export_lines.push("globalThis.__jsEvalReturn = __jsEvalReturn;".into());
                }
            }
            lines_out.push(line.replacen("export function ", "function ", 1));
            continue;
        }
        if trimmed.starts_with("export default") {
            lines_out.push(line.replacen("export default", "globalThis.__spider__ =", 1));
            continue;
        }
        if trimmed.starts_with("export const ") {
            lines_out.push(line.replacen("export const ", "const ", 1));
            continue;
        }
        if trimmed.starts_with("export let ") {
            lines_out.push(line.replacen("export let ", "let ", 1));
            continue;
        }
        if trimmed.starts_with("export var ") {
            lines_out.push(line.replacen("export var ", "var ", 1));
            continue;
        }

        lines_out.push(line.to_string());
    }

    if !named_export_lines.is_empty() {
        lines_out.push(String::new());
        lines_out.extend(named_export_lines);
    }
    lines_out.join("\n")
}

fn resolve_import_rhs(alias: &str, from_lower: &str) -> &'static str {
    let alias_lower = alias.to_ascii_lowercase();
    if from_lower.contains("crypto") || alias_lower.contains("crypto") {
        "globalThis.CryptoJS"
    } else if from_lower.contains("cheerio") || alias_lower == "cheerio" {
        "globalThis.cheerio"
    } else if from_lower.contains("dayjs") || alias_lower == "dayjs" {
        "globalThis.dayjs"
    } else if from_lower.contains("lodash") || alias == "_" {
        "globalThis._"
    } else {
        "globalThis.__cat_lib__"
    }
}

fn extract_js_ident(s: &str) -> Option<&str> {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(s.len());
    let ident = &s[..end];
    (!ident.is_empty()).then_some(ident)
}

#[derive(Debug, Default, Deserialize)]
struct JsReqOptions {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    #[serde(default)]
    body: Option<serde_json::Value>,
    #[serde(default)]
    data: Option<serde_json::Value>,
    #[serde(default, rename = "postType", alias = "post_type")]
    post_type: Option<String>,
    #[serde(default)]
    redirect: Option<i32>,
    #[serde(default)]
    timeout: Option<u64>,
    #[serde(default)]
    buffer: Option<i32>,
    #[serde(default)]
    encoding: Option<String>,
}

/// JavaScript runtime prelude exposing CatVodOpen & DrPy2 global helpers, full `CryptoJS`,
/// full `cheerio`, `dayjs`, `_`, async-capable dispatcher, and complete DrPy2 template & `js:` engine.
const JS_PRELUDE: &str = r##"
globalThis.console = { log() {}, warn() {}, error() {}, info() {}, debug() {} };
globalThis.module = { exports: {} };
globalThis.exports = globalThis.module.exports;
globalThis.__named_exports__ = {};
globalThis.__spider_instance__ = null;

globalThis.MOBILE_UA = "Mozilla/5.0 (Linux; Android 11; Pixel 5) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";
globalThis.PC_UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
globalThis.UC_UA = "Mozilla/5.0 (Linux; U; Android 9; zh-CN; MI 9) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/78.0.3904.108 UCBrowser/13.4.0.1306 Mobile Safari/537.36";
globalThis.IOS_UA = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
globalThis.RULE_CK = "cookie";
globalThis.VIP_LIST = ["iqiyi.com", "v.qq.com", "youku.com", "mgtv.com", "bilibili.com", "le.com", "sohu.com", "pptv.com"];

function __wrapCaseInsensitiveHeaders(obj) {
  const raw = obj && typeof obj === "object" ? obj : {};
  return new Proxy(raw, {
    get(target, prop) {
      if (typeof prop !== "string") return target[prop];
      if (prop in target) return target[prop];
      const low = prop.toLowerCase();
      if (low in target) return target[low];
      for (const k of Object.keys(target)) {
        if (k.toLowerCase() === low) return target[k];
      }
      return undefined;
    },
    has(target, prop) {
      if (typeof prop !== "string") return prop in target;
      const low = prop.toLowerCase();
      return Object.keys(target).some((k) => k.toLowerCase() === low);
    },
  });
}

globalThis.req = function(url, options) {
  const raw = __omnibox_req(String(url || ""), JSON.stringify(options || {}));
  const parsed = JSON.parse(raw);
  parsed.headers = __wrapCaseInsensitiveHeaders(parsed.headers);
  return parsed;
};

globalThis.local = {
  get(id, key) { return __omnibox_local_get(String(id || ""), String(key || "")); },
  set(id, key, val) { __omnibox_local_set(String(id || ""), String(key || ""), String(val == null ? "" : val)); },
  delete(id, key) { __omnibox_local_delete(String(id || ""), String(key || "")); },
};

globalThis.jsp = {
  pdfa(html, parse) { return JSON.parse(__omnibox_pdfa(String(html || ""), String(parse || ""))); },
  pdfh(html, parse) { return __omnibox_pdfh(String(html || ""), String(parse || "")); },
  pd(html, parse, baseUrl) { return __omnibox_pd(String(html || ""), String(parse || ""), String(baseUrl || globalThis.MY_URL || globalThis.HOST || "")); },
};
globalThis.pdfa = globalThis.jsp.pdfa;
globalThis.pdfh = globalThis.jsp.pdfh;
globalThis.pd = globalThis.jsp.pd;
globalThis.parseDomForArray = globalThis.jsp.pdfa;
globalThis.parseDomForHtml = globalThis.jsp.pdfh;
globalThis.parseDom = globalThis.jsp.pd;

globalThis.base64Encode = (s) => __omnibox_b64_enc(String(s == null ? "" : s));
globalThis.base64Decode = (s) => __omnibox_b64_dec(String(s == null ? "" : s));
globalThis.btoa = globalThis.base64Encode;
globalThis.atob = globalThis.base64Decode;
globalThis.md5 = (s) => __omnibox_md5(String(s == null ? "" : s));
globalThis.md5X = globalThis.md5;
globalThis.aesCbcEncrypt = (p, k, iv) => __omnibox_aes_enc(String(p || ""), String(k || ""), String(iv || ""));
globalThis.aesCbcDecrypt = (c, k, iv) => __omnibox_aes_dec(String(c || ""), String(k || ""), String(iv || ""));
globalThis.urlEncode = (s) => __omnibox_url_enc(String(s == null ? "" : s));
globalThis.urlDecode = (s) => __omnibox_url_dec(String(s == null ? "" : s));
globalThis.gbkEncode = (s) => __omnibox_gbk_enc(String(s == null ? "" : s));
globalThis.log = (..._args) => {};
globalThis.print = (..._args) => {};

globalThis.urljoin = function(base, rel) {
  const b = String(base || "").trim();
  const r = String(rel || "").trim();
  if (!r) return b;
  if (/^https?:\/\//i.test(r)) return r;
  if (r.startsWith("//")) {
    const scheme = (b.match(/^(https?:)/i) || ["https:"])[0];
    return scheme + r;
  }
  const m = b.match(/^(https?:\/\/[^\/]+)(\/.*)?$/i);
  if (!m) return r;
  const origin = m[1];
  if (r.startsWith("/")) return origin + r;
  const dir = (m[2] || "/").replace(/[^\/]*$/, "");
  return origin + dir + r;
};
globalThis.urljoin2 = globalThis.urljoin;
globalThis.joinUrl = globalThis.urljoin;

globalThis.buildUrl = function(url, params) {
  let out = String(url || "");
  if (!params || typeof params !== "object") return out;
  const qs = Object.keys(params)
    .map((k) => encodeURIComponent(k) + "=" + encodeURIComponent(String(params[k])))
    .join("&");
  if (!qs) return out;
  return out + (out.includes("?") ? "&" : "?") + qs;
};

globalThis.request = function(url, options) {
  const res = globalThis.req(url, options || {});
  return res.content || "";
};
globalThis.fetch = globalThis.request;
globalThis.getHtml = globalThis.request;
globalThis.getCode = globalThis.request;
globalThis.post = function(url, options) {
  const opts = Object.assign({}, options || {}, { method: "POST" });
  return globalThis.request(url, opts);
};

// Full CryptoJS shim backed by Rust crypto primitives (WordArray = { __wa: true, hex })
function __makeWordArray(hexStr) {
  const h = String(hexStr || "").toLowerCase();
  return {
    __wa: true,
    hex: h,
    sigBytes: Math.floor(h.length / 2),
    toString(encoder) {
      if (encoder && typeof encoder.stringify === "function") {
        return encoder.stringify(this);
      }
      return h;
    },
  };
}
function __toHexBytes(val, defaultEnc) {
  if (val && typeof val === "object") {
    if (val.__wa) return val.hex;
    if (val.ciphertext && val.ciphertext.__wa) return val.ciphertext.hex;
  }
  const s = String(val == null ? "" : val);
  return __omnibox_convert_enc(s, defaultEnc || "utf8", "hex");
}

const __EncUtf8 = {
  parse: (s) => __makeWordArray(__omnibox_convert_enc(String(s == null ? "" : s), "utf8", "hex")),
  stringify: (w) => __omnibox_convert_enc(__toHexBytes(w, "hex"), "hex", "utf8"),
};
const __EncHex = {
  parse: (s) => __makeWordArray(String(s == null ? "" : s).replace(/\s+/g, "")),
  stringify: (w) => __toHexBytes(w, "hex"),
};
const __EncBase64 = {
  parse: (s) => __makeWordArray(__omnibox_convert_enc(String(s == null ? "" : s), "base64", "hex")),
  stringify: (w) => __omnibox_convert_enc(__toHexBytes(w, "hex"), "hex", "base64"),
};
const __EncLatin1 = {
  parse: (s) => __makeWordArray(__omnibox_convert_enc(String(s == null ? "" : s), "latin1", "hex")),
  stringify: (w) => __omnibox_convert_enc(__toHexBytes(w, "hex"), "hex", "latin1"),
};

globalThis.CryptoJS = {
  enc: {
    Utf8: __EncUtf8,
    Hex: __EncHex,
    Base64: __EncBase64,
    Latin1: __EncLatin1,
  },
  mode: { CBC: "CBC", ECB: "ECB" },
  pad: { Pkcs7: "Pkcs7", ZeroPadding: "ZeroPadding", NoPadding: "NoPadding" },
  format: {
    OpenSSL: { stringify: (cp) => __EncBase64.stringify(cp.ciphertext || cp) },
    Hex: { stringify: (cp) => __EncHex.stringify(cp.ciphertext || cp) },
  },
  MD5: (msg) => __makeWordArray(__omnibox_hash("md5", __toHexBytes(msg, "utf8"))),
  SHA1: (msg) => __makeWordArray(__omnibox_hash("sha1", __toHexBytes(msg, "utf8"))),
  SHA256: (msg) => __makeWordArray(__omnibox_hash("sha256", __toHexBytes(msg, "utf8"))),
  SHA512: (msg) => __makeWordArray(__omnibox_hash("sha512", __toHexBytes(msg, "utf8"))),
  HmacMD5: (msg, key) => __makeWordArray(__omnibox_hmac("md5", __toHexBytes(msg, "utf8"), __toHexBytes(key, "utf8"))),
  HmacSHA1: (msg, key) => __makeWordArray(__omnibox_hmac("sha1", __toHexBytes(msg, "utf8"), __toHexBytes(key, "utf8"))),
  HmacSHA256: (msg, key) => __makeWordArray(__omnibox_hmac("sha256", __toHexBytes(msg, "utf8"), __toHexBytes(key, "utf8"))),
  HmacSHA512: (msg, key) => __makeWordArray(__omnibox_hmac("sha512", __toHexBytes(msg, "utf8"), __toHexBytes(key, "utf8"))),
  AES: {
    encrypt(plain, key, opts) {
      const o = opts || {};
      const mode = String(o.mode || "CBC");
      const pad = String(o.padding || "Pkcs7");
      const ivHex = o.iv ? __toHexBytes(o.iv, "utf8") : "";
      const outHex = __omnibox_aes_encrypt_hex(
        __toHexBytes(plain, "utf8"),
        __toHexBytes(key, "utf8"),
        ivHex,
        mode,
        pad
      );
      const ct = __makeWordArray(outHex);
      return {
        ciphertext: ct,
        toString(fmt) {
          if (fmt && typeof fmt.stringify === "function") return fmt.stringify(this);
          return __EncBase64.stringify(ct);
        },
      };
    },
    decrypt(cipher, key, opts) {
      const o = opts || {};
      const mode = String(o.mode || "CBC");
      const pad = String(o.padding || "Pkcs7");
      const ivHex = o.iv ? __toHexBytes(o.iv, "utf8") : "";
      const cipherHex = (cipher && typeof cipher === "object")
        ? __toHexBytes(cipher, "hex")
        : __omnibox_convert_enc(String(cipher == null ? "" : cipher), "base64", "hex");
      const outHex = __omnibox_aes_decrypt_hex(
        cipherHex,
        __toHexBytes(key, "utf8"),
        ivHex,
        mode,
        pad
      );
      return __makeWordArray(outHex);
    },
  },
};

globalThis.aesX = function(mode, encrypt, input, inBase64, key, iv, outBase64) {
  const m = String(mode || "AES/CBC/PKCS7").toUpperCase();
  const aesMode = m.includes("ECB") ? "ECB" : "CBC";
  const aesPad = m.includes("ZERO") ? "ZeroPadding" : (m.includes("NOPAD") ? "NoPadding" : "Pkcs7");
  const kHex = __toHexBytes(key, "utf8");
  const ivHex = iv ? __toHexBytes(iv, "utf8") : "";
  const inHex = inBase64 ? __omnibox_convert_enc(String(input || ""), "base64", "hex") : __toHexBytes(input, "utf8");
  const outHex = encrypt
    ? __omnibox_aes_encrypt_hex(inHex, kHex, ivHex, aesMode, aesPad)
    : __omnibox_aes_decrypt_hex(inHex, kHex, ivHex, aesMode, aesPad);
  return outBase64 ? __omnibox_convert_enc(outHex, "hex", "base64") : __omnibox_convert_enc(outHex, "hex", "utf8");
};

// Lightweight dayjs shim used by CatVodOpen spiders
globalThis.dayjs = function(input) {
  const d = input == null ? new Date() : (input instanceof Date ? input : new Date(input));
  const pad2 = (n) => String(n).padStart(2, "0");
  return {
    valueOf: () => d.getTime(),
    unix: () => Math.floor(d.getTime() / 1000),
    format(fmt) {
      const f = String(fmt || "YYYY-MM-DD HH:mm:ss");
      return f
        .replace(/YYYY/g, String(d.getFullYear()))
        .replace(/MM/g, pad2(d.getMonth() + 1))
        .replace(/DD/g, pad2(d.getDate()))
        .replace(/HH/g, pad2(d.getHours()))
        .replace(/mm/g, pad2(d.getMinutes()))
        .replace(/ss/g, pad2(d.getSeconds()));
    },
  };
};

// Lodash (`_`) shim
globalThis._ = {
  isEmpty: (v) => v == null || (typeof v === "string" || Array.isArray(v) ? v.length === 0 : (typeof v === "object" ? Object.keys(v).length === 0 : false)),
  isArray: Array.isArray,
  isString: (v) => typeof v === "string",
  isNumber: (v) => typeof v === "number",
  isObject: (v) => v !== null && typeof v === "object",
  isUndefined: (v) => v === undefined,
  map: (arr, fn) => (Array.isArray(arr) ? arr.map(fn) : []),
  filter: (arr, fn) => (Array.isArray(arr) ? arr.filter(fn) : []),
  find: (arr, fn) => (Array.isArray(arr) ? arr.find(fn) : undefined),
  each: (arr, fn) => {
    if (Array.isArray(arr)) arr.forEach(fn);
    else if (arr && typeof arr === "object") Object.keys(arr).forEach((k) => fn(arr[k], k));
  },
  forEach: (arr, fn) => globalThis._.each(arr, fn),
  uniq: (arr) => Array.from(new Set(arr || [])),
  uniqBy: (arr, iter) => {
    const seen = new Set();
    const fn = typeof iter === "function" ? iter : (x) => x && x[iter];
    return (arr || []).filter((x) => {
      const k = fn(x);
      if (seen.has(k)) return false;
      seen.add(k);
      return true;
    });
  },
  keys: (o) => (o && typeof o === "object" ? Object.keys(o) : []),
  values: (o) => (o && typeof o === "object" ? Object.values(o) : []),
  trim: (s) => String(s == null ? "" : s).trim(),
  split: (s, sep) => String(s == null ? "" : s).split(sep),
  join: (arr, sep) => (Array.isArray(arr) ? arr.join(sep) : ""),
  cloneDeep: (v) => JSON.parse(JSON.stringify(v)),
  merge: (target, ...srcs) => Object.assign(target || {}, ...srcs),
};

// Real Cheerio-compatible `load(html)` shim:
// Elements are wrapped as `{ __omnibox_node: true, html }` objects so `$(el)` works cleanly
// inside `.each((i, el) => ...)` and `.attr(name)` reads directly from the element root!
globalThis.load = function(htmlStr) {
  const rootHtml = String(htmlStr || "");
  function toNodeObj(n) {
    if (n && typeof n === "object" && n.__omnibox_node) return n;
    return { __omnibox_node: true, html: String(n || "") };
  }
  function wrapNodes(rawNodes) {
    const arr = (Array.isArray(rawNodes) ? rawNodes : []).map(toNodeObj);
    const obj = {
      __omnibox_cheerio: true,
      length: arr.length,
      each(fn) {
        for (let i = 0; i < arr.length; i++) {
          if (fn.call(arr[i], i, arr[i]) === false) break;
        }
        return obj;
      },
      map(fn) {
        const mapped = arr.map((n, i) => fn.call(n, i, n));
        return { get: () => mapped, toArray: () => mapped };
      },
      toArray() { return arr.slice(); },
      get(i) { return i === undefined ? arr.slice() : arr[i < 0 ? arr.length + i : i]; },
      first() { return wrapNodes(arr.length ? [arr[0]] : []); },
      last() { return wrapNodes(arr.length ? [arr[arr.length - 1]] : []); },
      eq(i) {
        const idx = i < 0 ? arr.length + i : i;
        return wrapNodes(arr[idx] ? [arr[idx]] : []);
      },
      slice(start, end) { return wrapNodes(arr.slice(start, end)); },
      find(sel) {
        const out = [];
        arr.forEach((n) => { out.push(...jsp.pdfa(n.html, String(sel || ""))); });
        return wrapNodes(out);
      },
      children(sel) {
        const out = [];
        arr.forEach((n) => {
          const kids = JSON.parse(__omnibox_children(n.html, String(sel || "")));
          out.push(...kids);
        });
        return wrapNodes(out);
      },
      filter(selOrFn) {
        if (typeof selOrFn === "function") {
          return wrapNodes(arr.filter((n, i) => selOrFn.call(n, i, n)));
        }
        const s = String(selOrFn || "");
        return wrapNodes(arr.filter((n) => __omnibox_matches(n.html, s)));
      },
      not(selOrFn) {
        if (typeof selOrFn === "function") {
          return wrapNodes(arr.filter((n, i) => !selOrFn.call(n, i, n)));
        }
        const s = String(selOrFn || "");
        return wrapNodes(arr.filter((n) => !__omnibox_matches(n.html, s)));
      },
      is(sel) {
        return arr.some((n) => __omnibox_matches(n.html, String(sel || "")));
      },
      hasClass(cls) {
        if (!arr.length) return false;
        const classes = __omnibox_attr(arr[0].html, "class").split(/\s+/).filter(Boolean);
        return classes.includes(String(cls || "").trim());
      },
      text() {
        return arr.map((n) => __omnibox_text(n.html)).filter(Boolean).join(" ");
      },
      attr(name) {
        if (!arr.length) return undefined;
        const v = __omnibox_attr(arr[0].html, String(name || ""));
        return v === "" ? undefined : v;
      },
      data(key) {
        if (!arr.length) return undefined;
        const v = __omnibox_attr(arr[0].html, "data-" + String(key || ""));
        return v === "" ? undefined : v;
      },
      val() {
        return obj.attr("value") || obj.text();
      },
      html() {
        return arr.length ? __omnibox_inner_html(arr[0].html) : "";
      },
    };
    arr.forEach((n, i) => { obj[i] = n; });
    return obj;
  }
  const $ = function(sel, context) {
    if (sel == null) return wrapNodes([]);
    if (typeof sel === "object") {
      if (sel.__omnibox_cheerio) return sel;
      if (sel.__omnibox_node) return wrapNodes([sel]);
      return wrapNodes([]);
    }
    const base = context
      ? (context.__omnibox_node ? context.html : (context.__omnibox_cheerio ? (context[0] ? context[0].html : "") : String(context)))
      : rootHtml;
    return wrapNodes(jsp.pdfa(base, String(sel)));
  };
  $.html = () => rootHtml;
  $.text = () => __omnibox_text(rootHtml);
  $.root = () => wrapNodes([rootHtml]);
  return $;
};
globalThis.cheerio = { load: globalThis.load };

globalThis.__cat_lib__ = {
  load: globalThis.load,
  cheerio: globalThis.cheerio,
  _: globalThis._,
  Crypto: globalThis.CryptoJS,
  CryptoJS: globalThis.CryptoJS,
  dayjs: globalThis.dayjs,
  req: globalThis.req,
  local: globalThis.local,
  jsp: globalThis.jsp,
  pdfa: globalThis.pdfa,
  pdfh: globalThis.pdfh,
  pd: globalThis.pd,
};

// DrPy2 `$js.toString(() => { ... })` helper
globalThis.$js = {
  toString(fn) {
    const src = String(fn || "").trim();
    const bodyMatch = src.match(/^[^\{]*\{([\s\S]*)\}$/);
    return "js:" + (bodyMatch ? bodyMatch[1] : src);
  },
};

// Built-in DrPy2 `muban` templates (`rule["模板"]`)
globalThis.__drpyTemplates = {
  mxpro: {
    class_parse: ".navbar-items li:gt(0):lt(8);a&&Text;a&&href;/(\\d+).html",
    double: true,
    推荐: ".tab-list.active;a.module-poster-item.module-item;.module-poster-item-title&&Text;.lazyload&&data-original;.module-item-note&&Text;a&&href",
    一级: "body a.module-poster-item.module-item;a&&title;.lazyload&&data-original;.module-item-note&&Text;a&&href",
    二级: {
      title: "h1&&Text;.module-info-tag&&Text",
      img: ".lazyload&&data-original||src",
      desc: ".module-info-item:eq(1)&&Text;.module-info-item:eq(2)&&Text;.module-info-item:eq(3)&&Text",
      content: ".module-info-introduction&&Text",
      tabs: ".module-tab-item",
      lists: ".module-play-list:eq(#id) a",
    },
    搜索: "body .module-item;.module-card-item-title&&Text;.lazyload&&data-original;.module-item-note&&Text;a&&href;.module-info-item-content&&Text",
  },
  mxone5: {
    class_parse: ".nav-menu-items&&li;a&&Text;a&&href;.*/(.*?).html",
    double: true,
    推荐: ".module-list;.module-items&&.module-item;a&&title;img&&data-src||src;.module-item-text&&Text;a&&href",
    一级: ".module-items .module-item;a&&title;img&&data-src||src;.module-item-text&&Text;a&&href",
    二级: {
      title: "h1&&Text;.tag-link&&Text",
      img: ".module-item-pic&&img&&data-src||src",
      desc: ".video-info-items:eq(0)&&Text;.video-info-items:eq(1)&&Text;.video-info-items:eq(2)&&Text",
      content: ".vod_content&&Text",
      tabs: ".module-tab-item",
      lists: ".module-player-list:eq(#id)&&.scroll-content&&a",
    },
    搜索: ".module-items .module-search-item;a&&title;img&&data-src||src;.video-serial&&Text;a&&href",
  },
  首图: {
    class_parse: ".myui-header__menu li.hidden-sm:gt(0):lt(6);a&&Text;a&&href;/(\\d+).html",
    double: true,
    推荐: "ul.myui-vodlist.clearfix;li;a&&title;a&&data-original;.pic-text&&Text;a&&href",
    一级: ".myui-vodlist li;a&&title;a&&data-original;.pic-text&&Text;a&&href",
    二级: {
      title: ".myui-content__detail .title&&Text;.myui-content__detail p:eq(-2)&&Text",
      img: ".myui-content__thumb .lazyload&&data-original||src",
      desc: ".myui-content__detail p:eq(0)&&Text;.myui-content__detail p:eq(1)&&Text;.myui-content__detail p:eq(2)&&Text",
      content: ".content&&Text",
      tabs: ".nav-tabs:eq(0) li",
      lists: ".myui-content__list:eq(#id) li",
    },
    搜索: "#searchList li;a&&title;.lazyload&&data-original;.text-muted&&Text;a&&href;.text-muted:eq(-1)&&Text",
  },
  首图2: {
    class_parse: ".stui-header__menu li:gt(0):lt(7);a&&Text;a&&href;.*/(.*?).html",
    double: true,
    推荐: "ul.stui-vodlist.clearfix;li;a&&title;.lazyload&&data-original;.pic-text&&Text;a&&href",
    一级: ".stui-vodlist li;a&&title;.lazyload&&data-original;.pic-text&&Text;a&&href",
    二级: {
      title: ".stui-content__detail .title&&Text;.stui-content__detail p:eq(-2)&&Text",
      img: ".stui-content__thumb .lazyload&&data-original||src",
      desc: ".stui-content__detail p:eq(0)&&Text;.stui-content__detail p:eq(1)&&Text;.stui-content__detail p:eq(2)&&Text",
      content: ".detail&&Text",
      tabs: ".stui-pannel__head h3",
      lists: ".stui-content__playlist:eq(#id) li",
    },
    搜索: "ul.stui-vodlist__media:eq(0) li;a&&title;.lazyload&&data-original;.pic-text&&Text;a&&href",
  },
  短视: {
    class_parse: ".nav-menu-items&&li;a&&Text;a&&href;.*/(.*?).html",
    double: true,
    推荐: ".public-list-box;a&&title;.lazy&&data-src||src;.public-list-prb&&Text;a&&href",
    一级: ".public-list-box;a&&title;.lazy&&data-src||src;.public-list-prb&&Text;a&&href",
    二级: {
      title: ".slide-info-title&&Text;.slide-info:eq(2)--strong&&Text",
      img: ".detail-pic&&img&&data-src||src",
      desc: ".slide-info-remarks&&Text;.slide-info-remarks:eq(1)&&Text;.slide-info-remarks:eq(2)&&Text",
      content: "#height_limit&&Text",
      tabs: ".anthology-tab a",
      lists: ".anthology-list-play:eq(#id) li",
    },
    搜索: ".public-list-box;.thumb-txt&&Text;.lazy&&data-src||src;.public-list-prb&&Text;a&&href",
  },
  短视2: {
    class_parse: ".nav-menu-items&&li;a&&Text;a&&href;.*/(.*?).html",
    double: false,
    推荐: ".public-list-exp;a&&title;img&&data-src||src;.ft2&&Text;a&&href",
    一级: ".public-list-exp;a&&title;img&&data-src||src;.ft2&&Text;a&&href",
    二级: {
      title: ".slide-info-title&&Text",
      img: ".detail-pic&&img&&data-src||src",
      content: "#height_limit&&Text",
      tabs: ".anthology-tab a",
      lists: ".anthology-list-play:eq(#id) li",
    },
    搜索: ".public-list-box;.thumb-txt&&Text;img&&data-src||src;.public-list-prb&&Text;a&&href",
  },
  vfed: {
    class_parse: ".fed-pops-navbar&&ul.fed-part-rows&&a;a&&Text;a&&href;.*/(.*?).html",
    double: true,
    推荐: "ul.fed-list-info.fed-part-rows;li;a.fed-list-title&&Text;a&&data-original;.fed-list-remarks&&Text;a&&href",
    一级: ".fed-list-info li;a.fed-list-title&&Text;a&&data-original;.fed-list-remarks&&Text;a&&href",
    二级: {
      title: "h1.fed-part-eone&&Text;.fed-deta-content&&ul&&li--span&&Text",
      img: ".fed-list-info&&a&&data-original",
      content: ".fed-conv-text&&Text",
      tabs: ".fed-drop-btns",
      lists: ".fed-play-item:eq(#id)&&ul:eq(1)&&li",
    },
    搜索: ".fed-deta-info;h1&&Text;.lazyload&&data-original;.fed-list-remarks&&Text;a&&href",
  },
  海螺2: {
    class_parse: ".nav_list&&li;a&&Text;a&&href;/(\\d+).html",
    double: true,
    推荐: ".vodlist;.vodlist_item;a&&title;a&&data-original;.pic_text&&Text;a&&href",
    一级: ".vodlist_item;a&&title;a&&data-original;.pic_text&&Text;a&&href",
    二级: {
      title: "h2&&Text;.content_detail:eq(1)&&li&&a:eq(2)&&Text",
      img: ".vodlist_thumb&&data-original",
      content: ".content_desc&&span&&Text",
      tabs: ".play_source_tab&&a",
      lists: ".content_playlist:eq(#id) li",
    },
    搜索: ".vodlist_item;a&&title;a&&data-original;.pic_text&&Text;a&&href",
  },
  海螺3: {
    class_parse: ".hl-nav li:gt(0);a&&Text;a&&href;/(\\d+).html",
    double: true,
    推荐: ".hl-vod-list;li;a&&title;a&&data-original;.hl-pic-text&&Text;a&&href",
    一级: ".hl-vod-list li;a&&title;a&&data-original;.hl-pic-text&&Text;a&&href",
    二级: {
      title: ".hl-dc-title&&Text;.hl-col-xs-12&&em&&.hl-text-muted:eq(-2)&&Text",
      img: ".hl-lazy&&data-original",
      content: ".hl-content-text&&Text",
      tabs: ".hl-plays-from a",
      lists: ".hl-plays-list:eq(#id) li",
    },
    搜索: ".hl-list-item;a&&title;a&&data-original;.hl-pic-text&&Text;a&&href",
  },
  自动: {
    class_parse: "ul.navbar-nav li:gt(0),ul.nav li:gt(0);a&&Text;a&&href;.*/(.*?).html",
    double: false,
    推荐: ".vodlist li,.module-item,.stui-vodlist li;a&&title;img&&data-original||data-src||src;.pic-text||.module-item-note&&Text;a&&href",
    一级: ".vodlist li,.module-item,.stui-vodlist li;a&&title;img&&data-original||data-src||src;.pic-text||.module-item-note&&Text;a&&href",
    二级: {
      title: "h1&&Text",
      img: "img.lazyload&&data-original||data-src||src",
      content: ".content||.detail||.vod_content&&Text",
      tabs: ".nav-tabs li,.module-tab-item",
      lists: ".myui-content__list:eq(#id) li,.module-play-list:eq(#id) a",
    },
    搜索: ".module-search-item,#searchList li;a&&title;img&&data-original||data-src||src;.pic-text||.video-serial&&Text;a&&href",
  },
};

function __drpyApplyImgReplace(url, rule) {
  let u = String(url || "");
  const rep = rule["图片替换"] || rule.img_replace;
  if (rep && typeof rep === "string" && rep.includes("=>")) {
    const [from, to] = rep.split("=>");
    if (from) u = u.split(from).join(to || "");
  }
  return u;
}

function __drpyResolvePathJson(obj, pathStr) {
  if (!obj || !pathStr) return undefined;
  const parts = String(pathStr).split(".").filter(Boolean);
  let cur = obj;
  for (const p of parts) {
    if (cur == null) return undefined;
    cur = cur[p];
  }
  return cur;
}

function __drpyParseJsonList(rawText, ruleSpec, host, rule) {
  let data;
  try { data = JSON.parse(rawText); } catch (_e) { return []; }
  const spec = String(ruleSpec).replace(/^json:/i, "").trim();
  const parts = spec.split(";").map((s) => s.trim());
  const listPath = parts[0] || "list";
  const titleKey = parts[1] || "vod_name";
  const picKey = parts[2] || "vod_pic";
  const remKey = parts[3] || "vod_remarks";
  const idKey = parts[4] || "vod_id";
  const arr = listPath === "*" || listPath === "" ? (Array.isArray(data) ? data : (data.list || data.data || [])) : __drpyResolvePathJson(data, listPath);
  if (!Array.isArray(arr)) return [];
  return arr.map((it) => {
    const idVal = __drpyResolvePathJson(it, idKey);
    const picVal = __drpyResolvePathJson(it, picKey);
    return {
      vod_id: idVal == null ? "" : String(idVal),
      vod_name: String(__drpyResolvePathJson(it, titleKey) || ""),
      vod_pic: __drpyApplyImgReplace(picVal ? urljoin(host + "/", String(picVal)) : "", rule),
      vod_remarks: String(__drpyResolvePathJson(it, remKey) || ""),
    };
  }).filter((it) => it.vod_name || it.vod_id);
}

function __drpyParseList(html, ruleSpec, host, rule, isDouble) {
  if (!ruleSpec) return [];
  const specStr = String(ruleSpec).trim();
  if (/^json:/i.test(specStr)) {
    return __drpyParseJsonList(html, specStr, host, rule);
  }
  const parts = specStr.split(";").map((s) => s.trim());
  let nodes = [];
  let offset = 0;
  if (isDouble && parts.length >= 6) {
    const groups = jsp.pdfa(html, parts[0] || "");
    groups.forEach((g) => { nodes.push(...jsp.pdfa(g, parts[1] || "")); });
    offset = 1;
  } else {
    nodes = jsp.pdfa(html, parts[0] || "");
  }
  const titleSel = parts[1 + offset] || "";
  const picSel = parts[2 + offset] || "";
  const remSel = parts[3 + offset] || "";
  const linkSel = parts[4 + offset] || "";
  return nodes.map((node) => {
    const idRaw = linkSel ? jsp.pd(node, linkSel, host + "/") : "";
    const picRaw = picSel ? jsp.pd(node, picSel, host + "/") : "";
    return {
      vod_id: idRaw,
      vod_name: titleSel ? jsp.pdfh(node, titleSel) : "",
      vod_pic: __drpyApplyImgReplace(picRaw, rule),
      vod_remarks: remSel ? jsp.pdfh(node, remSel) : "",
    };
  }).filter((it) => it.vod_name || it.vod_id);
}

function __drpyExpandUrl(tpl, tid, pg, wd) {
  let s = String(tpl || "");
  const pageNum = Number(pg || 1);
  // `[firstPage]` syntax: `/list/fyclass-fypage.html[/list/fyclass.html]`
  const bracket = s.match(/^(.*)\[([^\]]+)\]$/);
  if (bracket) {
    s = pageNum <= 1 ? bracket[2] : bracket[1];
  }
  if (tid !== undefined && tid !== null) s = s.replace(/fyclass/g, String(tid));
  s = s.replace(/fypage/g, String(pageNum));
  if (wd !== undefined && wd !== null) s = s.replace(/\*\*/g, urlEncode(String(wd)));
  return s;
}

function __drpyNormalizeList(rawList, host, rule) {
  if (!Array.isArray(rawList)) return [];
  return rawList.map((it) => {
    if (!it || typeof it !== "object") return null;
    const rawId = it.vod_id !== undefined ? it.vod_id : (it.url !== undefined ? it.url : "");
    const rawName = it.vod_name !== undefined ? it.vod_name : (it.title !== undefined ? it.title : "");
    const rawPic = it.vod_pic !== undefined ? it.vod_pic : (it.img !== undefined ? it.img : (it.pic_url || ""));
    const rawRem = it.vod_remarks !== undefined ? it.vod_remarks : (it.desc !== undefined ? it.desc : "");
    const picStr = rawPic ? String(rawPic) : "";
    const resolvedPic = picStr ? __drpyApplyImgReplace(urljoin(host + "/", picStr), rule) : "";
    return {
      vod_id: rawId == null ? "" : String(rawId),
      vod_name: rawName == null ? "" : String(rawName),
      vod_pic: resolvedPic,
      vod_remarks: rawRem == null ? "" : String(rawRem),
    };
  }).filter((it) => it && (it.vod_name || it.vod_id));
}

function __drpyExpandHeaders(rawHeaders) {
  const out = { "User-Agent": globalThis.MOBILE_UA };
  if (!rawHeaders || typeof rawHeaders !== "object") return out;
  for (const [k, v] of Object.entries(rawHeaders)) {
    const val = String(v == null ? "" : v);
    if (val === "MOBILE_UA") out[k] = globalThis.MOBILE_UA;
    else if (val === "PC_UA") out[k] = globalThis.PC_UA;
    else if (val === "UC_UA") out[k] = globalThis.UC_UA;
    else if (val === "IOS_UA") out[k] = globalThis.IOS_UA;
    else out[k] = val;
  }
  return out;
}

function __drpyExpandFilterUrl(tpl, rule, tid, extend) {
  let s = String(tpl || "");
  if (!s.includes("fyfilter")) return s;
  const defMap = (rule.filter_def && typeof rule.filter_def === "object")
    ? (rule.filter_def[String(tid)] || {})
    : {};
  const fl = Object.assign({}, defMap, extend || {});
  let filterPart = String(rule.filter_url || "");
  if (filterPart) {
    filterPart = filterPart.replace(/\{\{\s*fl\.([a-zA-Z0-9_]+)\s*\}\}/g, (_, k) =>
      fl[k] !== undefined && fl[k] !== null ? String(fl[k]) : ""
    );
  } else {
    filterPart = Object.values(fl).filter(Boolean).join("-");
  }
  return s.replace(/fyfilter/g, filterPart);
}

function __drpyEvalJsBlock(codeStr, env) {
  const code = String(codeStr || "").replace(/^js:/i, "");
  const keys = Object.keys(env);
  const vals = keys.map((k) => env[k]);
  let resultList = null;
  const setResult = (x) => { resultList = x; return x; };
  // Declare outer fallbacks with `var` and evaluate user code inside a nested lexical block
  // so scripts declaring `let d = [];`, `let VODS = [];`, or `let VOD = {};` never collide.
  const fn = new Function(
    ...keys,
    "setResult",
    "setResult2",
    "var VODS = []; var VOD = {}; var d = []; var __out = {};\n{\n" +
      code +
      "\n__out = { input: typeof input !== 'undefined' ? input : undefined, HOST: typeof HOST !== 'undefined' ? HOST : undefined, VODS: typeof VODS !== 'undefined' ? VODS : [], VOD: typeof VOD !== 'undefined' ? VOD : {}, d: typeof d !== 'undefined' ? d : [] };\n}\nreturn __out;"
  );
  const res = fn(...vals, setResult, setResult);
  if (resultList !== null) res.setResult = resultList;
  return res;
}

function __drpyAdapter(rawRule) {
  // Merge built-in `模板` template if specified
  const tplName = rawRule["模板"] || rawRule.template;
  const baseTpl = (tplName && globalThis.__drpyTemplates[tplName]) ? globalThis.__drpyTemplates[tplName] : {};
  const rule = Object.assign({}, baseTpl, rawRule);
  if (baseTpl["二级"] && rawRule["二级"] && typeof rawRule["二级"] === "object") {
    rule["二级"] = Object.assign({}, baseTpl["二级"], rawRule["二级"]);
  }

  let host = String(rule.host || "").replace(/\/+$/, "");
  const headers = __drpyExpandHeaders(rule.headers);
  const encoding = rule["编码"] || rule.encoding || undefined;

  function resolveFullUrl(u) {
    const s = String(u || "");
    if (!s) return host + "/";
    if (/^https?:\/\//i.test(s)) return s;
    return host + (s.startsWith("/") ? s : "/" + s);
  }

  function fetchWithRule(u, extraOpts) {
    const rawU = String(u || "");
    // Support DrPy `;post;body` URL syntax
    let target = rawU;
    let opts = Object.assign({ method: "GET", headers: Object.assign({}, headers), encoding }, extraOpts || {});
    if (rawU.includes(";post")) {
      const segs = rawU.split(";");
      target = segs[0];
      opts.method = "POST";
      if (segs[2]) {
        opts.body = segs[2];
        opts.postType = "form";
      }
    }
    target = /^https?:\/\//i.test(target) ? target : (host + (target.startsWith("/") ? target : "/" + target));
    globalThis.MY_URL = target;
    globalThis.HOST = host;
    const res = req(target, opts);
    return res.content || "";
  }

  function makeEnv(extra) {
    return Object.assign({
      HOST: host,
      MY_URL: globalThis.MY_URL || host,
      rule,
      rule_fetch_params: { headers, encoding },
      fetch_params: { headers, encoding },
      input: "",
      html: "",
      MY_CATE: "",
      MY_PAGE: 1,
      KEY: "",
      MY_FLAG: "",
    }, extra || {});
  }

  return {
    init(cfg) {
      globalThis.HOST = host;
      const extVal = (cfg && typeof cfg === "object" && "ext" in cfg) ? cfg.ext : cfg;
      if (rule.hostJs) {
        const out = __drpyEvalJsBlock(rule.hostJs, makeEnv({ input: host, MY_URL: host }));
        if (typeof out.HOST === "string" && out.HOST.trim()) {
          host = out.HOST.trim().replace(/\/+$/, "");
          rule.host = host;
          globalThis.HOST = host;
        }
      }
      if (rule["预处理"]) {
        __drpyEvalJsBlock(rule["预处理"], makeEnv({ input: extVal || "" }));
        if (rule.host && String(rule.host).trim()) {
          host = String(rule.host).replace(/\/+$/, "");
          globalThis.HOST = host;
        }
      }
      return "";
    },
    home(_filter) {
      const names = String(rule.class_name || "").split("&").filter(Boolean);
      const urls = String(rule.class_url || "").split("&").filter(Boolean);
      let classes = names.map((n, i) => ({ type_id: urls[i] || n, type_name: n }));
      let homeHtml = "";
      const homeUrl = rule.homeUrl ? __drpyExpandUrl(rule.homeUrl, "", 1, "") : (host + "/");
      if (classes.length === 0 && rule.class_parse) {
        homeHtml = fetchWithRule(homeUrl);
        const cp = String(rule.class_parse).split(";").map((s) => s.trim());
        const nodes = jsp.pdfa(homeHtml, cp[0] || "");
        const reStr = cp[3] || "";
        const re = reStr ? new RegExp(reStr) : null;
        const excludeStr = String(rule.class_exclude || rule.cate_exclude || "");
        const excludeRe = excludeStr ? new RegExp(excludeStr) : null;
        classes = nodes.map((n) => {
          const name = cp[1] ? jsp.pdfh(n, cp[1]) : jsp.pdfh(n, "Text");
          let id = cp[2] ? jsp.pdfh(n, cp[2]) : "";
          if (re && id) {
            const m = id.match(re);
            if (m && m[1]) id = m[1];
          }
          return { type_id: id, type_name: name };
        }).filter((c) => c.type_id && c.type_name && (!excludeRe || !excludeRe.test(c.type_name)));
      }

      let list = [];
      const recSpec = rule["推荐"] === "*" ? rule["一级"] : rule["推荐"];
      const fullHomeUrl = resolveFullUrl(homeUrl);
      if (recSpec && recSpec !== "*") {
        if (typeof recSpec === "string" && recSpec.trim().startsWith("js:")) {
          const out = __drpyEvalJsBlock(recSpec, makeEnv({ input: fullHomeUrl, MY_URL: fullHomeUrl }));
          list = __drpyNormalizeList(
            (out.setResult || (out.VODS.length ? out.VODS : out.d)) || [],
            host,
            rule
          );
        } else {
          if (!homeHtml) homeHtml = fetchWithRule(homeUrl);
          list = __drpyParseList(homeHtml, recSpec, host, rule, Boolean(rule.double));
        }
      }
      return JSON.stringify({ class: classes, list });
    },
    homeVod() { return JSON.stringify({ list: [] }); },
    category(tid, pg, _filter, extend) {
      const target = __drpyExpandFilterUrl(
        __drpyExpandUrl(rule.url || "/fyclass?pg=fypage", tid, pg, ""),
        rule,
        tid,
        extend
      );
      const spec = rule["一级"];
      let list = [];
      if (typeof spec === "string" && spec.trim().startsWith("js:")) {
        const fullUrl = resolveFullUrl(target);
        const out = __drpyEvalJsBlock(spec, makeEnv({
          input: fullUrl,
          MY_URL: fullUrl,
          MY_CATE: String(tid),
          MY_PAGE: Number(pg || 1),
          MY_FL: extend || {},
        }));
        list = __drpyNormalizeList(
          (out.setResult || (out.VODS.length ? out.VODS : out.d)) || [],
          host,
          rule
        );
      } else {
        const html = fetchWithRule(target);
        list = __drpyParseList(html, spec, host, rule, false);
      }
      return JSON.stringify({ list });
    },
    detail(id) {
      let target = String(id || "");
      if (rule.detailUrl && !/^https?:\/\//i.test(target)) {
        target = String(rule.detailUrl).replace(/fyid/g, target);
      }
      const d = rule["二级"];
      if (d === "*") {
        const fullUrl = resolveFullUrl(target);
        return JSON.stringify({
          list: [{
            vod_id: String(id),
            vod_name: String(id),
            vod_play_from: String(rule.title || "默认线路"),
            vod_play_url: `立即播放$${fullUrl}`,
          }],
        });
      }
      if (typeof d === "string" && d.trim().startsWith("js:")) {
        const fullUrl = resolveFullUrl(target);
        const out = __drpyEvalJsBlock(d, makeEnv({ input: fullUrl, MY_URL: fullUrl }));
        const vod = Object.assign({ vod_id: String(id) }, out.VOD || {});
        return JSON.stringify({ list: [vod] });
      }
      const html = fetchWithRule(target);
      const spec = (d && typeof d === "object") ? d : {};
      const titleParts = String(spec.title || "").split(";");
      const title = titleParts[0] ? jsp.pdfh(html, titleParts[0]) : "";
      const img = __drpyApplyImgReplace(spec.img ? jsp.pd(html, spec.img, host + "/") : "", rule);
      const content = spec.content ? jsp.pdfh(html, spec.content) : "";

      let tabs = spec.tabs
        ? jsp.pdfa(html, spec.tabs).map((t) => jsp.pdfh(t, "Text")).filter(Boolean)
        : ["默认线路"];
      if (tabs.length === 0) tabs = ["默认线路"];

      const playUrlGroups = [];
      const listsRule = String(spec.lists || "");
      if (listsRule.includes("#id")) {
        // Real DrPy2 tab-indexed list selection (e.g. `.module-play-list:eq(#id) a`)
        for (let i = 0; i < tabs.length; i++) {
          const resolvedSel = listsRule.replace(/#id/g, String(i));
          const nodes = jsp.pdfa(html, resolvedSel);
          const eps = nodes.map((node) => {
            const epName = jsp.pdfh(node, "a&&Text") || jsp.pdfh(node, "Text");
            const epHref = jsp.pd(node, "a&&href", host + "/") || jsp.pd(node, "href", host + "/");
            return epHref ? `${epName || "正片"}$${epHref}` : "";
          }).filter(Boolean);
          playUrlGroups.push(eps.join("#"));
        }
      } else if (listsRule) {
        const groups = jsp.pdfa(html, listsRule);
        groups.forEach((groupHtml) => {
          const links = jsp.pdfa(groupHtml, "a");
          const eps = (links.length ? links : [groupHtml]).map((a) => {
            const epName = jsp.pdfh(a, "a&&Text") || jsp.pdfh(a, "Text");
            const epHref = jsp.pd(a, "a&&href", host + "/") || jsp.pd(a, "href", host + "/");
            return epHref ? `${epName || "正片"}$${epHref}` : "";
          }).filter(Boolean);
          playUrlGroups.push(eps.join("#"));
        });
      }

      // Apply optional `tab_exclude` / `tab_remove`
      const tabEx = rule.tab_exclude ? new RegExp(rule.tab_exclude) : null;
      const tabRemove = Array.isArray(rule.tab_remove) ? rule.tab_remove : [];
      const finalTabs = [];
      const finalUrls = [];
      for (let i = 0; i < Math.min(tabs.length, playUrlGroups.length); i++) {
        let tName = tabs[i];
        if (tabEx && tabEx.test(tName)) continue;
        if (tabRemove.includes(tName)) continue;
        if (rule.tab_rename && rule.tab_rename[tName]) tName = rule.tab_rename[tName];
        if (playUrlGroups[i]) {
          finalTabs.push(tName);
          finalUrls.push(playUrlGroups[i]);
        }
      }

      return JSON.stringify({
        list: [{
          vod_id: String(id),
          vod_name: title,
          vod_pic: img,
          vod_content: content,
          vod_play_from: (finalTabs.length ? finalTabs : tabs).join("$$$"),
          vod_play_url: (finalUrls.length ? finalUrls : playUrlGroups).join("$$$"),
        }],
      });
    },
    search(wd, _quick, pg) {
      const target = __drpyExpandUrl(rule.searchUrl || "/search?wd=**&pg=fypage", "", pg, wd);
      const spec = (rule["搜索"] && rule["搜索"] !== "*") ? rule["搜索"] : rule["一级"];
      let list = [];
      if (typeof spec === "string" && spec.trim().startsWith("js:")) {
        const fullUrl = resolveFullUrl(target);
        const out = __drpyEvalJsBlock(spec, makeEnv({
          input: fullUrl,
          MY_URL: fullUrl,
          KEY: String(wd),
          MY_PAGE: Number(pg || 1),
        }));
        list = __drpyNormalizeList(
          (out.setResult || (out.VODS.length ? out.VODS : out.d)) || [],
          host,
          rule
        );
      } else {
        const html = fetchWithRule(target);
        list = __drpyParseList(html, spec, host, rule, false);
      }
      return JSON.stringify({ list });
    },
    play(flag, id) {
      let playInput = String(id || "");
      let playHeader = Object.assign({}, headers);
      if (rule.lazy) {
        const out = __drpyEvalJsBlock(rule.lazy, makeEnv({
          input: playInput,
          MY_URL: playInput,
          MY_FLAG: String(flag || ""),
        }));
        if (out.input && typeof out.input === "object" && out.input.url) {
          return JSON.stringify({
            url: out.input.url,
            header: Object.assign(playHeader, out.input.header || {}),
            parse: out.input.parse || 0,
            jx: out.input.jx || 0,
          });
        }
        if (typeof out.input === "string" && out.input.trim()) {
          playInput = out.input.trim();
        }
      }
      return JSON.stringify({ url: playInput, header: playHeader });
    },
  };
}

globalThis.__omnibox_make_init_arg = function() {
  const cfg = globalThis.__omnibox_init_cfg || { skey: "", stype: 3, ext: "" };
  const extStr = typeof cfg.ext === "string" ? cfg.ext : JSON.stringify(cfg.ext || "");
  return {
    skey: cfg.skey || "",
    stype: cfg.stype || 3,
    ext: cfg.ext,
    toString() { return extStr; },
    valueOf() { return extStr; },
  };
};

function __omnibox_resolve_spider() {
  if (globalThis.__spider_instance__) return globalThis.__spider_instance__;
  if (typeof globalThis.__jsEvalReturn === "function") {
    const inst = globalThis.__jsEvalReturn();
    if (inst && typeof inst === "object") {
      globalThis.__spider_instance__ = inst;
      return inst;
    }
  }
  if (globalThis.__spider__ && typeof globalThis.__spider__ === "object") {
    globalThis.__spider_instance__ = globalThis.__spider__;
    return globalThis.__spider_instance__;
  }
  if (globalThis.__named_exports__ && Object.keys(globalThis.__named_exports__).length > 0) {
    if (typeof globalThis.__named_exports__.__jsEvalReturn === "function") {
      const inst = globalThis.__named_exports__.__jsEvalReturn();
      if (inst && typeof inst === "object") {
        globalThis.__spider_instance__ = inst;
        return inst;
      }
    }
    if (typeof globalThis.__named_exports__.home === "function" || typeof globalThis.__named_exports__.init === "function") {
      globalThis.__spider_instance__ = globalThis.__named_exports__;
      return globalThis.__spider_instance__;
    }
  }
  if (globalThis.module && globalThis.module.exports && Object.keys(globalThis.module.exports).length > 0) {
    globalThis.__spider_instance__ = globalThis.module.exports.default || globalThis.module.exports;
    return globalThis.__spider_instance__;
  }
  if (typeof globalThis.rule === "object" && globalThis.rule !== null) {
    globalThis.__spider_instance__ = __drpyAdapter(globalThis.rule);
    return globalThis.__spider_instance__;
  }
  return globalThis;
}

globalThis.__omnibox_done = false;
globalThis.__omnibox_res = "";
globalThis.__omnibox_err = "";

globalThis.__omnibox_invoke = function(method, args) {
  globalThis.__omnibox_done = false;
  globalThis.__omnibox_res = "";
  globalThis.__omnibox_err = "";
  try {
    const target = __omnibox_resolve_spider();
    const fn = target && target[method];
    if (typeof fn !== "function") {
      if (method === "init" || method === "homeVod" || method === "homeVideo") {
        globalThis.__omnibox_res = JSON.stringify({ list: [] });
        globalThis.__omnibox_done = true;
        return;
      }
      throw new Error("Spider does not implement method: " + method);
    }
    const out = fn.apply(target, args || []);
    if (out && typeof out.then === "function") {
      out.then(
        (val) => {
          globalThis.__omnibox_res = val == null ? "" : (typeof val === "string" ? val : JSON.stringify(val));
          globalThis.__omnibox_done = true;
        },
        (err) => {
          globalThis.__omnibox_err = String((err && err.stack) || (err && err.message) || err || "Promise rejected");
          globalThis.__omnibox_done = true;
        }
      );
    } else {
      globalThis.__omnibox_res = out == null ? "" : (typeof out === "string" ? out : JSON.stringify(out));
      globalThis.__omnibox_done = true;
    }
  } catch (err) {
    globalThis.__omnibox_err = String((err && err.stack) || (err && err.message) || err || "Unknown JS error");
    globalThis.__omnibox_done = true;
  }
};
"##;
