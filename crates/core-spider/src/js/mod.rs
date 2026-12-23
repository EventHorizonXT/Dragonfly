//! QuickJS (`rquickjs`) sandboxed spider engine for CatVod JS and `drpy` rules.
//!
//! Each site executes in its own isolated QuickJS `Runtime` & `Context` with:
//! - Memory limit (default 32 MB)
//! - Single-call execution timeout via bytecode interrupt handler (default 8 seconds)
//! - Global bridges: `req(url, options)`, `local.get`/`local.set`, `jsp` (`scraper` CSS),
//!   and Base64 / MD5 / AES-CBC / URL encoding utilities.

pub mod crypto;
pub mod html;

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
    site_key: String,
    memory: Arc<Mutex<HashMap<String, String>>>,
    storage: Option<Storage>,
    rt_handle: tokio::runtime::Handle,
}

impl LocalKvBridge {
    fn key_for(&self, id: &str, key: &str) -> String {
        format!("spider_local::{}::{id}::{key}", self.site_key)
    }

    fn get(&self, id: &str, key: &str) -> String {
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

/// Sandboxed QuickJS spider supporting both CatVod JS and `drpy` declarative rules.
///
/// Each site owns an isolated QuickJS `Runtime` & `Context` hosted on a dedicated
/// worker thread (`std::thread`), keeping the site's initialized JS state alive
/// across calls while remaining 100% `Send + Sync` and non-blocking for Tokio.
#[derive(Clone)]
pub struct JsSpider {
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
            inline_script: Some(script_source.into()),
            config,
            storage,
            actor_tx: Arc::new(AsyncMutex::new(None)),
            local_memory: Arc::new(Mutex::new(HashMap::new())),
        }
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

    async fn resolve_script_source(&self) -> Result<String, AppError> {
        if let Some(src) = &self.inline_script {
            return Ok(src.clone());
        }

        // For drpy sites whose `api` is a generic `drpy2.min.js` wrapper and `ext` is the rule `.js` URL,
        // fetch `ext` when it looks like a rule script URL; otherwise fetch `site.api`.
        let target_url = if let Some(ext_str) = self.site.ext.as_ref().and_then(|v| v.as_str()) {
            let trimmed_ext = ext_str.trim();
            if self.site.api.contains("drpy")
                && (trimmed_ext.starts_with("http://") || trimmed_ext.starts_with("https://"))
            {
                trimmed_ext
            } else {
                self.site.api.trim()
            }
        } else {
            self.site.api.trim()
        };

        if target_url.starts_with("http://") || target_url.starts_with("https://") {
            let client = build_http_client(target_url, self.config.exec_timeout, true)?;
            let resp = client.get(target_url).send().await.map_err(|e| {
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
            return resp.text().await.map_err(|e| {
                AppError::Network(format!("Failed to read JS spider script body: {e}"))
            });
        }

        if let Some(local_path) = target_url.strip_prefix("file://") {
            return std::fs::read_to_string(local_path).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("Failed to read local JS spider '{local_path}': {e}"),
            });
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

        let script = self.resolve_script_source().await?;
        let normalized_script = normalize_es_module_script(&script);
        let site_key = self.site.key.clone();
        let ext_json = self
            .site
            .ext
            .as_ref()
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let config = self.config.clone();
        let rt_handle = tokio::runtime::Handle::current();
        let local_bridge = LocalKvBridge {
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
                    normalized_script,
                    ext_json,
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
    normalized_script: String,
    ext_json: String,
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
            install_bridges(&ctx, &site_key, &rt_handle, &local_bridge, &deadline_ms)?;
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

            let init_call = format!(
                "__omnibox_call('init', {})",
                serde_json::to_string(&vec![serde_json::Value::String(ext_json)])
                    .unwrap_or_else(|_| "[\"\"]".into())
            );
            ctx.eval::<String, _>(init_call)
                .catch(&ctx)
                .map_err(|e| AppError::Spider {
                    site_key: site_key.clone(),
                    message: format!("QuickJS spider init() failed: {e}"),
                })?;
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
                        let expr = format!("__omnibox_call({method:?}, {args_json})");
                        ctx.eval::<String, _>(expr).catch(&ctx).map_err(|e| {
                            warn!(target: "core_spider", site = %site_key, method, error = %e, "QuickJS execution error");
                            AppError::Spider {
                                site_key: site_key.clone(),
                                message: format!("JS {method}() error: {e}"),
                            }
                        })
                    })
                });
                let _ = reply.send(res);
            }
            JsCommand::Eval { code, reply } => {
                let res = run_with_deadline(&deadline_ms, config.exec_timeout, || {
                    ctx.with(|ctx| {
                        ctx.eval::<String, _>(code)
                            .catch(&ctx)
                            .map_err(|e| AppError::Spider {
                                site_key: site_key.clone(),
                                message: format!("QuickJS eval error: {e}"),
                            })
                    })
                });
                let _ = reply.send(res);
            }
        }
    }
}

#[async_trait]
impl SpiderEngine for JsSpider {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
        let home_raw = self
            .call_spider_method("home", vec![serde_json::Value::Bool(true)])
            .await?;
        let (cats, mut items) = parse_cms_json_list(&self.site.key, &home_raw)?;

        // CatVod sources often return categories in `home()` and recommended posters in `homeVod()`.
        if items.is_empty() {
            if let Ok(vod_raw) = self.call_spider_method("homeVod", Vec::new()).await {
                if let Ok((_, vod_items)) = parse_cms_json_list(&self.site.key, &vod_raw) {
                    items = vod_items;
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

        let parsed: JsPlayResponse =
            serde_json::from_str(raw.trim()).map_err(|e| AppError::Spider {
                site_key: self.site.key.clone(),
                message: format!("Invalid JS play() JSON response: {e}"),
            })?;

        let resolved_url = parsed.url.trim().to_string();
        if resolved_url.is_empty() {
            return Err(AppError::Spider {
                site_key: self.site.key.clone(),
                message: "JS play() returned empty stream URL".into(),
            });
        }

        let headers = parsed.headers.or(parsed.header).unwrap_or_default();
        let subtitles = parsed
            .subtitles
            .into_iter()
            .map(|s| SubtitleTrack {
                url: s.url,
                name: s.name.unwrap_or_else(|| "字幕".to_string()),
                lang: s.lang,
                format: s.format,
            })
            .collect();

        Ok(PlayableStream {
            url: resolved_url,
            headers,
            subtitles,
            is_live: false,
        })
    }
}

fn install_bridges<'js>(
    ctx: &rquickjs::Ctx<'js>,
    site_key: &str,
    rt_handle: &tokio::runtime::Handle,
    local_bridge: &LocalKvBridge,
    deadline_ms: &Arc<AtomicU64>,
) -> Result<(), AppError> {
    let globals = ctx.globals();

    // 1. req(url, options) -> JSON string { code, headers, content }
    let req_handle = rt_handle.clone();
    let req_deadline = Arc::clone(deadline_ms);
    let req_fn = Function::new(
        ctx.clone(),
        move |url: String, options_json: String| -> String {
            execute_js_http_req(&req_handle, &req_deadline, &url, &options_json)
        },
    )
    .map_err(|e| AppError::Spider {
        site_key: site_key.to_string(),
        message: format!("Failed to bind __omnibox_req: {e}"),
    })?;
    globals
        .set("__omnibox_req", req_fn)
        .map_err(map_js_err(site_key))?;

    // 2. local.get(id, key) / local.set(id, key, val)
    let get_bridge = local_bridge.clone();
    let local_get = Function::new(ctx.clone(), move |id: String, key: String| -> String {
        get_bridge.get(&id, &key)
    })
    .map_err(map_js_err(site_key))?;
    globals
        .set("__omnibox_local_get", local_get)
        .map_err(map_js_err(site_key))?;

    let set_bridge = local_bridge.clone();
    let local_set = Function::new(ctx.clone(), move |id: String, key: String, val: String| {
        set_bridge.set(&id, &key, &val);
    })
    .map_err(map_js_err(site_key))?;
    globals
        .set("__omnibox_local_set", local_set)
        .map_err(map_js_err(site_key))?;

    // 3. jsp / HTML CSS selector bridge (scraper)
    let pdfa_fn = Function::new(ctx.clone(), |html_src: String, parse: String| -> String {
        let items = html::pdfa(&html_src, &parse);
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
    })
    .map_err(map_js_err(site_key))?;
    globals
        .set("__omnibox_pdfa", pdfa_fn)
        .map_err(map_js_err(site_key))?;

    let pdfh_fn = Function::new(ctx.clone(), |html_src: String, parse: String| -> String {
        html::pdfh(&html_src, &parse)
    })
    .map_err(map_js_err(site_key))?;
    globals
        .set("__omnibox_pdfh", pdfh_fn)
        .map_err(map_js_err(site_key))?;

    let pd_fn = Function::new(
        ctx.clone(),
        |html_src: String, parse: String, base_url: String| -> String {
            html::pd(&html_src, &parse, &base_url)
        },
    )
    .map_err(map_js_err(site_key))?;
    globals
        .set("__omnibox_pd", pd_fn)
        .map_err(map_js_err(site_key))?;

    // 4. Crypto & encoding utilities (Base64 / MD5 / AES-CBC / URL)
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

    Ok(())
}

fn execute_js_http_req(
    rt_handle: &tokio::runtime::Handle,
    deadline_ms: &Arc<AtomicU64>,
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

    let client = match build_http_client(url, timeout, follow_redirects) {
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

    let url_owned = url.to_string();
    let body_opt = opts.body.or(opts.data);
    let headers_map = opts.headers.unwrap_or_default();

    let result = rt_handle.block_on(async move {
        let mut req = client.request(method, &url_owned);
        for (k, v) in headers_map {
            req = req.header(k, v);
        }
        if let Some(body) = body_opt {
            match body {
                serde_json::Value::String(s) => req = req.body(s),
                other => req = req.body(other.to_string()),
            }
        }
        let resp = req.send().await?;
        let code = resp.status().as_u16();
        let mut resp_headers = HashMap::new();
        for (k, v) in resp.headers() {
            if let Ok(val) = v.to_str() {
                resp_headers.insert(k.as_str().to_string(), val.to_string());
            }
        }
        let content = resp.text().await.unwrap_or_default();
        Ok::<(u16, HashMap<String, String>, String), reqwest::Error>((code, resp_headers, content))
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

/// Normalizes ES module `import` and `export default` syntax so real CatVod JS and `drpy`
/// scripts evaluate smoothly in QuickJS global script mode with built-in `cat.js`/`CryptoJS` shims.
fn normalize_es_module_script(script: &str) -> String {
    let mut lines_out = Vec::new();
    for line in script.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("import ") && trimmed.contains(" from ") {
            // Shim common CatVod JS imports (`assets://js/lib/cat.js`, `crypto-js`, etc.)
            // onto our built-in globals so scripts run cleanly without external bundle files.
            if let Some(after_imp) = trimmed.strip_prefix("import ") {
                if let Some((binding, _from)) = after_imp.split_once(" from ") {
                    let b = binding.trim();
                    if b.starts_with('{') && b.ends_with('}') {
                        lines_out.push(format!("const {b} = globalThis.__cat_lib__;"));
                        continue;
                    } else if !b.is_empty() && b != "*" && !b.contains('*') {
                        if b.to_ascii_lowercase().contains("crypto") {
                            lines_out.push(format!("const {b} = globalThis.CryptoJS;"));
                        } else {
                            lines_out.push(format!("const {b} = globalThis.__cat_lib__;"));
                        }
                        continue;
                    }
                }
            }
            lines_out.push(format!("// stripped: {trimmed}"));
            continue;
        }
        lines_out.push(line.to_string());
    }
    let mut out = lines_out.join("\n");
    if out.contains("export default") {
        out = out.replacen("export default", "globalThis.__spider__ =", 1);
    }
    if out.contains("export function ") {
        out = out.replace("export function ", "function ");
    }
    if out.contains("export const ") {
        out = out.replace("export const ", "const ");
    }
    if out.contains("export let ") {
        out = out.replace("export let ", "let ");
    }
    out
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
    #[serde(default)]
    redirect: Option<i32>,
    #[serde(default)]
    timeout: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct JsPlayResponse {
    #[serde(default)]
    url: String,
    #[serde(default)]
    header: Option<HashMap<String, String>>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    #[serde(default)]
    subtitles: Vec<JsSubtitleItem>,
}

#[derive(Debug, Deserialize)]
struct JsSubtitleItem {
    url: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    format: Option<String>,
}

/// JavaScript runtime prelude exposing CatVod & `drpy` global helpers and a unified
/// dispatcher supporting both imperative CatVod JS spiders and declarative `var rule` drpy scripts.
const JS_PRELUDE: &str = r##"
globalThis.console = { log() {}, warn() {}, error() {}, info() {}, debug() {} };
globalThis.module = { exports: {} };
globalThis.exports = globalThis.module.exports;

globalThis.req = function(url, options) {
  const raw = __omnibox_req(String(url), JSON.stringify(options || {}));
  return JSON.parse(raw);
};

globalThis.local = {
  get(id, key) { return __omnibox_local_get(String(id), String(key)); },
  set(id, key, val) { __omnibox_local_set(String(id), String(key), String(val)); },
};

globalThis.jsp = {
  pdfa(html, parse) { return JSON.parse(__omnibox_pdfa(String(html || ""), String(parse || ""))); },
  pdfh(html, parse) { return __omnibox_pdfh(String(html || ""), String(parse || "")); },
  pd(html, parse, baseUrl) { return __omnibox_pd(String(html || ""), String(parse || ""), String(baseUrl || "")); },
};
globalThis.pdfa = globalThis.jsp.pdfa;
globalThis.pdfh = globalThis.jsp.pdfh;
globalThis.pd = globalThis.jsp.pd;

globalThis.base64Encode = (s) => __omnibox_b64_enc(String(s || ""));
globalThis.base64Decode = (s) => __omnibox_b64_dec(String(s || ""));
globalThis.btoa = globalThis.base64Encode;
globalThis.atob = globalThis.base64Decode;
globalThis.md5 = (s) => __omnibox_md5(String(s || ""));
globalThis.aesCbcEncrypt = (p, k, iv) => __omnibox_aes_enc(String(p || ""), String(k || ""), String(iv || ""));
globalThis.aesCbcDecrypt = (c, k, iv) => __omnibox_aes_dec(String(c || ""), String(k || ""), String(iv || ""));
globalThis.urlEncode = (s) => __omnibox_url_enc(String(s || ""));
globalThis.urlDecode = (s) => __omnibox_url_dec(String(s || ""));
globalThis.log = (...args) => {};
globalThis.print = (...args) => {};

// Common drpy / CatVod HTTP aliases
globalThis.request = function(url, options) {
  const res = globalThis.req(url, options || {});
  return res.content || "";
};
globalThis.fetch = globalThis.request;
globalThis.getHtml = globalThis.request;
globalThis.post = function(url, options) {
  const opts = Object.assign({}, options || {}, { method: "POST" });
  return globalThis.request(url, opts);
};

// Lightweight CryptoJS & lodash (`_`) & cheerio (`load`) shims for real CatVod JS spiders
globalThis.CryptoJS = {
  enc: {
    Utf8: {
      parse: (s) => String(s || ""),
      stringify: (w) => String(w || ""),
    },
    Base64: {
      parse: (s) => globalThis.base64Decode(String(s || "")),
      stringify: (w) => globalThis.base64Encode(String(w || "")),
    },
    Hex: {
      parse: (s) => String(s || ""),
      stringify: (w) => String(w || ""),
    },
  },
  mode: { CBC: "CBC", ECB: "ECB" },
  pad: { Pkcs7: "Pkcs7", ZeroPadding: "ZeroPadding" },
  MD5: (s) => ({ toString: () => globalThis.md5(String(s || "")) }),
  AES: {
    encrypt: (plain, key, opts) => ({
      toString: () => globalThis.aesCbcEncrypt(String(plain || ""), String(key || ""), String((opts && opts.iv) || "")),
    }),
    decrypt: (cipher, key, opts) => ({
      toString: () => globalThis.aesCbcDecrypt(String(cipher || ""), String(key || ""), String((opts && opts.iv) || "")),
    }),
  },
};

globalThis._ = {
  isEmpty: (v) => v == null || (typeof v === "string" || Array.isArray(v) ? v.length === 0 : Object.keys(v).length === 0),
  isArray: Array.isArray,
  isString: (v) => typeof v === "string",
  isObject: (v) => v !== null && typeof v === "object",
  map: (arr, fn) => (Array.isArray(arr) ? arr.map(fn) : []),
  filter: (arr, fn) => (Array.isArray(arr) ? arr.filter(fn) : []),
  find: (arr, fn) => (Array.isArray(arr) ? arr.find(fn) : undefined),
  each: (arr, fn) => { if (Array.isArray(arr)) arr.forEach(fn); else if (arr && typeof arr === "object") Object.keys(arr).forEach((k) => fn(arr[k], k)); },
  forEach: (arr, fn) => globalThis._.each(arr, fn),
  uniq: (arr) => Array.from(new Set(arr || [])),
  trim: (s) => String(s || "").trim(),
  split: (s, sep) => String(s || "").split(sep),
  join: (arr, sep) => (Array.isArray(arr) ? arr.join(sep) : ""),
  cloneDeep: (v) => JSON.parse(JSON.stringify(v)),
};

globalThis.load = function(htmlStr) {
  const rootHtml = String(htmlStr || "");
  function wrapNodes(nodes) {
    const arr = Array.isArray(nodes) ? nodes : [];
    const obj = {
      length: arr.length,
      each(fn) { arr.forEach((n, i) => fn(i, n)); return obj; },
      map(fn) { return { get: () => arr.map((n, i) => fn(i, n)) }; },
      toArray() { return arr.slice(); },
      first() { return wrapNodes(arr.length ? [arr[0]] : []); },
      eq(i) { return wrapNodes(arr[i] ? [arr[i]] : []); },
      find(sel) {
        const out = [];
        arr.forEach((n) => { out.push(...jsp.pdfa(n, sel)); });
        return wrapNodes(out);
      },
      text() { return arr.length ? jsp.pdfh(arr[0], "Text") : ""; },
      attr(name) { return arr.length ? jsp.pdfh(arr[0], `*&&${name}`) : ""; },
      html() { return arr[0] || ""; },
    };
    arr.forEach((n, i) => { obj[i] = n; });
    return obj;
  }
  return function $(sel) {
    if (typeof sel !== "string") return wrapNodes([String(sel || "")]);
    return wrapNodes(jsp.pdfa(rootHtml, sel));
  };
};

globalThis.__cat_lib__ = {
  load: globalThis.load,
  _: globalThis._,
  Crypto: globalThis.CryptoJS,
  CryptoJS: globalThis.CryptoJS,
  req: globalThis.req,
  local: globalThis.local,
  jsp: globalThis.jsp,
};

function __drpyParseList(html, ruleSpec, host) {
  if (!ruleSpec) return [];
  const parts = String(ruleSpec).split(";").map(s => s.trim());
  const listSel = parts[0] || "";
  const titleSel = parts[1] || "";
  const picSel = parts[2] || "";
  const remSel = parts[3] || "";
  const linkSel = parts[4] || "";
  const nodes = jsp.pdfa(html, listSel);
  return nodes.map(node => ({
    vod_id: linkSel ? jsp.pd(node, linkSel, host) : "",
    vod_name: titleSel ? jsp.pdfh(node, titleSel) : "",
    vod_pic: picSel ? jsp.pd(node, picSel, host) : "",
    vod_remarks: remSel ? jsp.pdfh(node, remSel) : "",
  })).filter(it => it.vod_name || it.vod_id);
}

function __drpyAdapter(rule) {
  const host = String(rule.host || "").replace(/\/+$/, "");
  const headers = rule.headers || {};

  function fetchHtml(u) {
    const target = u.startsWith("http://") || u.startsWith("https://") ? u : (host + (u.startsWith("/") ? u : "/" + u));
    const res = req(target, { method: "GET", headers });
    return res.content || "";
  }

  return {
    init(_ext) { return ""; },
    home(_filter) {
      const names = String(rule.class_name || "").split("&").filter(Boolean);
      const urls = String(rule.class_url || "").split("&").filter(Boolean);
      let classes = names.map((n, i) => ({ type_id: urls[i] || n, type_name: n }));
      let homeHtml = "";
      if (classes.length === 0 && rule.class_parse) {
        homeHtml = fetchHtml(host + "/");
        const cp = String(rule.class_parse).split(";").map(s => s.trim());
        const nodes = jsp.pdfa(homeHtml, cp[0] || "");
        const reStr = cp[3] || "";
        const re = reStr ? new RegExp(reStr) : null;
        classes = nodes.map(n => {
          const name = cp[1] ? jsp.pdfh(n, cp[1]) : jsp.pdfh(n, "Text");
          let id = cp[2] ? jsp.pdfh(n, cp[2]) : "";
          if (re && id) {
            const m = id.match(re);
            if (m && m[1]) id = m[1];
          }
          return { type_id: id, type_name: name };
        }).filter(c => c.type_id && c.type_name);
      }
      let list = [];
      const recSpec = rule["推荐"] === "*" ? rule["一级"] : rule["推荐"];
      if (recSpec && recSpec !== "*") {
        if (!homeHtml) homeHtml = fetchHtml(host + "/");
        list = __drpyParseList(homeHtml, recSpec, host);
      }
      return JSON.stringify({ class: classes, list });
    },
    homeVod() { return JSON.stringify({ list: [] }); },
    category(tid, pg) {
      const tpl = String(rule.url || "/fyclass?pg=fypage")
        .replace(/fyclass/g, String(tid))
        .replace(/fypage/g, String(pg || 1));
      const html = fetchHtml(tpl);
      const list = __drpyParseList(html, rule["一级"], host);
      return JSON.stringify({ list });
    },
    detail(id) {
      const html = fetchHtml(String(id));
      const d = rule["二级"] || {};
      const title = d.title ? jsp.pdfh(html, d.title) : "";
      const img = d.img ? jsp.pd(html, d.img, host) : "";
      const content = d.content ? jsp.pdfh(html, d.content) : "";
      const tabs = d.tabs ? jsp.pdfa(html, d.tabs).map(t => jsp.pdfh(t, "Text")).filter(Boolean) : ["默认线路"];
      const lists = d.lists ? jsp.pdfa(html, d.lists) : [];
      const playUrlGroups = lists.map(groupHtml => {
        const links = jsp.pdfa(groupHtml, "a");
        return links.map(a => `${jsp.pdfh(a, "a&&Text")}$${jsp.pd(a, "a&&href", host)}`).join("#");
      });
      return JSON.stringify({
        list: [{
          vod_id: String(id),
          vod_name: title,
          vod_pic: img,
          vod_content: content,
          vod_play_from: tabs.join("$$$"),
          vod_play_url: playUrlGroups.join("$$$"),
        }]
      });
    },
    search(wd, _quick, pg) {
      const tpl = String(rule.searchUrl || "/search?wd=**&pg=fypage")
        .replace(/\*\*/g, urlEncode(String(wd)))
        .replace(/fypage/g, String(pg || 1));
      const html = fetchHtml(tpl);
      const spec = (rule["搜索"] && rule["搜索"] !== "*") ? rule["搜索"] : rule["一级"];
      const list = __drpyParseList(html, spec, host);
      return JSON.stringify({ list });
    },
    play(_flag, id) {
      return JSON.stringify({ url: String(id), header: headers });
    }
  };
}

function __omnibox_resolve_spider() {
  if (globalThis.__spider__ && typeof globalThis.__spider__ === "object") {
    return globalThis.__spider__;
  }
  if (globalThis.module && globalThis.module.exports && Object.keys(globalThis.module.exports).length > 0) {
    return globalThis.module.exports.default || globalThis.module.exports;
  }
  if (typeof globalThis.rule === "object" && globalThis.rule !== null) {
    return __drpyAdapter(globalThis.rule);
  }
  return globalThis;
}

globalThis.__omnibox_call = function(method, args) {
  const target = __omnibox_resolve_spider();
  const fn = target && target[method];
  if (typeof fn !== "function") {
    if (method === "init" || method === "homeVod") return JSON.stringify({ list: [] });
    throw new Error("Spider does not implement method: " + method);
  }
  const out = fn.apply(target, args || []);
  if (out === undefined || out === null) return "";
  return typeof out === "string" ? out : JSON.stringify(out);
};
"##;
