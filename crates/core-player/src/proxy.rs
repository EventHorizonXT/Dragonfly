//! Embedded local HTTP/1.1 media & anti-hotlink poster proxy (`127.0.0.1`).
//!
//! Solves the cross-platform playback gaps faced by Apple `AVPlayer` (macOS/iOS),
//! Windows Media Foundation, and Android `MediaPlayer` / `ExoPlayer`:
//! 1. Injects custom `User-Agent`, `Referer`, `Cookie`, `Origin`, and `Authorization`
//!    headers that native `<video>` surfaces cannot attach directly.
//! 2. Exempts plain `http://` media streams from Apple ATS blocks via loopback proxying.
//! 3. Rewrites HLS (`.m3u8`) manifests (including nested master playlists, `#EXT-X-KEY`,
//!    and `#EXT-X-MAP`) through localhost with `application/vnd.apple.mpegurl` MIME.
//! 4. Unwraps fake PNG / JPEG / GIF / BMP disguised headers on MPEG-TS segments
//!    (matching FongMi TV / TVBox's built-in `Proxy` behavior).
//! 5. Repackages raw continuous HTTP MPEG-TS live IPTV streams into rolling in-memory
//!    live HLS (`.m3u8` + aligned 188-byte `.ts` segments) in pure Rust so `AVPlayer`
//!    and Media Foundation play raw Chinese IPTV channels with zero external dependencies.
//! 6. Serves an anti-hotlink `/img` proxy with automatic Douban/site `Referer` injection
//!    and bounded in-memory caching so real movie posters load crisply everywhere.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, warn};
use url::Url;

const DEFAULT_MEDIA_UA: &str = "okhttp/3.15";
const BROWSER_IMG_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const MAX_REGISTERED_STREAMS: usize = 128;
const MAX_IMAGE_CACHE_ENTRIES: usize = 96;
const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_LIVE_HLS_SESSIONS: usize = 8;
const LIVE_HLS_SEGMENT_BYTES: usize = 384 * 1024; // ~1.5-2s at 1.5-2Mbps, aligned to 188 bytes
const LIVE_HLS_MAX_SEGMENT_MS: u64 = 2_000;
const LIVE_HLS_RING_SIZE: usize = 6;
const LIVE_HLS_IDLE_SECS: u64 = 45;

#[derive(Debug, Clone)]
struct RegisteredStream {
    url: String,
    headers: HashMap<String, String>,
    is_live: bool,
}

#[derive(Debug, Clone)]
struct CachedImage {
    content_type: String,
    bytes: Vec<u8>,
}

struct LiveHlsRing {
    segments: VecDeque<(u64, Vec<u8>, f32)>,
    next_seq: u64,
    last_access: Instant,
    closed: bool,
}

impl LiveHlsRing {
    fn new() -> Self {
        Self {
            segments: VecDeque::with_capacity(LIVE_HLS_RING_SIZE + 1),
            next_seq: 1,
            last_access: Instant::now(),
            closed: false,
        }
    }

    fn push_segment(&mut self, data: Vec<u8>, dur_secs: f32) {
        if data.is_empty() {
            return;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.segments
            .push_back((seq, data, dur_secs.clamp(0.5, 6.0)));
        while self.segments.len() > LIVE_HLS_RING_SIZE {
            self.segments.pop_front();
        }
    }
}

struct ProxyState {
    port: u16,
    next_token: AtomicU64,
    streams: RwLock<HashMap<String, RegisteredStream>>,
    stream_order: RwLock<VecDeque<String>>,
    images: RwLock<HashMap<String, CachedImage>>,
    image_order: RwLock<VecDeque<String>>,
    image_headers: RwLock<HashMap<String, HashMap<String, String>>>,
    cloud_files: RwLock<HashMap<String, String>>,
    live_hls: AsyncMutex<HashMap<String, Arc<AsyncMutex<LiveHlsRing>>>>,
    client: reqwest::Client,
    insecure_client: reqwest::Client,
    local_client: reqwest::Client,
}

/// Handle to the running local loopback HTTP media & poster proxy.
#[derive(Clone)]
pub struct LocalMediaProxy {
    state: Arc<ProxyState>,
}

static GLOBAL_PROXY: OnceLock<LocalMediaProxy> = OnceLock::new();

impl LocalMediaProxy {
    /// Returns the process-wide singleton proxy, spawning it on the given Tokio runtime if needed.
    pub fn global_on(rt: &tokio::runtime::Runtime) -> Result<Self, String> {
        if let Some(existing) = GLOBAL_PROXY.get() {
            return Ok(existing.clone());
        }
        let started = rt.block_on(Self::start())?;
        let _ = GLOBAL_PROXY.set(started.clone());
        Ok(GLOBAL_PROXY.get().cloned().unwrap_or(started))
    }

    /// Starts a fresh loopback proxy bound to `127.0.0.1:0`.
    pub async fn start() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("bind local media proxy failed: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("read proxy local addr failed: {e}"))?
            .port();

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .map_err(|e| format!("build proxy http client failed: {e}"))?;
        let insecure_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(10))
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| format!("build proxy insecure client failed: {e}"))?;
        let local_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .map_err(|e| format!("build proxy local client failed: {e}"))?;

        let state = Arc::new(ProxyState {
            port,
            next_token: AtomicU64::new(1),
            streams: RwLock::new(HashMap::new()),
            stream_order: RwLock::new(VecDeque::new()),
            images: RwLock::new(HashMap::new()),
            image_order: RwLock::new(VecDeque::new()),
            image_headers: RwLock::new(HashMap::new()),
            cloud_files: RwLock::new(HashMap::new()),
            live_hls: AsyncMutex::new(HashMap::new()),
            client,
            insecure_client,
            local_client,
        });

        let accept_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let conn_state = Arc::clone(&accept_state);
                tokio::spawn(async move {
                    if let Err(err) = handle_connection(socket, conn_state).await {
                        debug!(target: "core_player::proxy", error = %err, "proxy connection closed");
                    }
                });
            }
        });

        Ok(Self { state })
    }

    pub fn port(&self) -> u16 {
        self.state.port
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.state.port)
    }

    /// Registers a media stream (with optional HTTP headers & live flag) and returns a
    /// localhost proxy URL ready for `AVPlayer` / `MediaFoundation` / `ExoPlayer`.
    pub fn register_stream(
        &self,
        url: &str,
        headers: HashMap<String, String>,
        is_live: bool,
    ) -> String {
        let trimmed = url.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("file://")
            || trimmed.starts_with('/')
            || trimmed.starts_with(&self.base_url())
        {
            return trimmed.to_string();
        }
        let id = self.state.next_token.fetch_add(1, Ordering::Relaxed);
        let token = format!("s{id}");
        if let Ok(mut map) = self.state.streams.write() {
            map.insert(
                token.clone(),
                RegisteredStream {
                    url: trimmed.to_string(),
                    headers,
                    is_live,
                },
            );
        }
        if let Ok(mut order) = self.state.stream_order.write() {
            order.push_back(token.clone());
            while order.len() > MAX_REGISTERED_STREAMS {
                if let Some(old) = order.pop_front() {
                    if let Ok(mut map) = self.state.streams.write() {
                        map.remove(&old);
                    }
                }
            }
        }

        // Preserve media extension hint in the path so AVPlayer recognizes HLS vs MP4 immediately!
        let path_lower = trimmed
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let file_name = if path_lower.ends_with(".m3u8") || path_lower.contains("m3u8") {
            "playlist.m3u8"
        } else if path_lower.ends_with(".mp4") {
            "video.mp4"
        } else if path_lower.ends_with(".mov") {
            "video.mov"
        } else if path_lower.ends_with(".mkv") {
            "video.mkv"
        } else if path_lower.ends_with(".flv") {
            "video.flv"
        } else if is_live && (path_lower.ends_with(".ts") || path_lower.contains("/ts")) {
            return format!("{}/live-hls/{token}/index.m3u8", self.base_url());
        } else if is_live {
            "stream.m3u8"
        } else {
            "media"
        };

        format!("{}/stream/{token}/{file_name}", self.base_url())
    }

    /// Publishes pre-configured cloud-drive credentials on `GET /file/<name>` (including
    /// `tokenm.json`, `tokentm.json`, `quark_cookie.txt`, `uc_cookie.txt`, `token.txt`,
    /// `115_cookie.txt`, and `bili_cookie.txt`) with strict 404 for empty fields.
    pub fn set_cloud_credentials(
        &self,
        quark_cookie: &str,
        uc_cookie: &str,
        ali_token: &str,
        cookie_115: &str,
        bili_cookie: &str,
    ) {
        let clean = |s: &str| {
            let trimmed = s.replace(['\r', '\n'], " ").trim().to_string();
            trimmed
                .strip_prefix("Cookie:")
                .or_else(|| trimmed.strip_prefix("cookie:"))
                .map(|r| r.trim().to_string())
                .unwrap_or(trimmed)
        };
        let q = clean(quark_cookie);
        let u = clean(uc_cookie);
        let a = clean(ali_token);
        let c115 = clean(cookie_115);
        let b = clean(bili_cookie);

        let mut map = HashMap::new();
        if !q.is_empty() {
            for k in ["quark_cookie.txt", "quark_cookie", "quark.txt"] {
                map.insert(k.to_string(), q.clone());
            }
        }
        if !u.is_empty() {
            for k in [
                "uc_cookie.txt",
                "uc_cookie",
                "uc.txt",
                "uc_token_cookie.txt",
            ] {
                map.insert(k.to_string(), u.clone());
            }
        }
        if !a.is_empty() {
            for k in ["token.txt", "ali_token.txt", "alitoken.txt"] {
                map.insert(k.to_string(), a.clone());
            }
        }
        if !c115.is_empty() {
            for k in ["115_cookie.txt", "115_cookie", "115.txt", "ali2115.txt"] {
                map.insert(k.to_string(), c115.clone());
            }
        }
        if !b.is_empty() {
            for k in ["bili_cookie.txt", "bili_cookie", "bili.txt"] {
                map.insert(k.to_string(), b.clone());
            }
        }
        let tokenm = serde_json::json!({
            "token": a,
            "open_token": "",
            "quark_cookie": q,
            "uc_cookie": u,
            "115_cookie": c115,
            "bili_cookie": b,
            "thread_limit": 32,
            "is_vip": true,
            "quark_is_vip": !q.is_empty(),
            "uc_is_vip": !u.is_empty(),
            "danmu": true
        })
        .to_string();
        map.insert("tokenm.json".to_string(), tokenm.clone());
        map.insert("tokentm.json".to_string(), tokenm);

        if let Ok(mut guard) = self.state.cloud_files.write() {
            *guard = map;
        }
    }

    /// Builds a localhost anti-hotlink image proxy URL for remote movie posters (e.g., Douban).
    /// Automatically strips TVBox `@Referer=...`, `@User-Agent=...`, `@Cookie=...`, `@Headers={...}`
    /// directives and normalizes `//` URLs.
    pub fn image_proxy_url(&self, url: &str, referer: Option<&str>) -> String {
        let (clean_url, embedded_ref, extra_headers) = split_tvbox_image_spec_full(url);
        if !(clean_url.starts_with("http://") || clean_url.starts_with("https://"))
            || clean_url.starts_with(&self.base_url())
        {
            return clean_url;
        }
        if !extra_headers.is_empty() {
            if let Ok(mut hdr_map) = self.state.image_headers.write() {
                if hdr_map.len() > 256 {
                    hdr_map.clear();
                }
                hdr_map.insert(clean_url.clone(), extra_headers);
            }
        }
        let u_b64 = URL_SAFE_NO_PAD.encode(clean_url.as_bytes());
        let inferred_ref = referer
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(embedded_ref)
            .or_else(|| infer_image_referer(&clean_url));
        if let Some(r) = inferred_ref {
            let r_b64 = URL_SAFE_NO_PAD.encode(r.as_bytes());
            format!("{}/img?u={u_b64}&ref={r_b64}", self.base_url())
        } else {
            format!("{}/img?u={u_b64}", self.base_url())
        }
    }
}

/// Splits TVBox `vod_pic` strings like `//img9.doubanio.com/a.jpg@Referer=https://movie.douban.com/`
/// into a clean fetchable URL plus optional explicit `Referer`.
pub fn split_tvbox_image_spec(raw: &str) -> (String, Option<String>) {
    let (base, r, _) = split_tvbox_image_spec_full(raw);
    (base, r)
}

fn split_tvbox_image_spec_full(raw: &str) -> (String, Option<String>, HashMap<String, String>) {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return (String::new(), None, HashMap::new());
    }
    let mut parts = trimmed.split('@');
    let mut base = parts.next().unwrap_or("").trim().to_string();
    let mut explicit_ref = None;
    let mut extra = HashMap::new();
    for seg in parts {
        if let Some((k, v)) = seg.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            if key.eq_ignore_ascii_case("referer") {
                explicit_ref = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("headers") && val.starts_with('{') {
                if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(val) {
                    for (hk, hv) in map {
                        if let Some(vs) = hv.as_str() {
                            if hk.eq_ignore_ascii_case("referer") {
                                explicit_ref = Some(vs.trim().to_string());
                            } else if !vs.trim().is_empty() {
                                extra.insert(hk, vs.trim().to_string());
                            }
                        }
                    }
                }
            } else if key.eq_ignore_ascii_case("user-agent")
                || key.eq_ignore_ascii_case("cookie")
                || key.eq_ignore_ascii_case("origin")
            {
                extra.insert(key.to_string(), val.to_string());
            }
        }
    }
    if base.starts_with("//") {
        base = format!("https:{base}");
    }
    (base, explicit_ref, extra)
}

fn build_image_mirror_candidates(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    if let Ok(parsed) = Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let low = host.to_ascii_lowercase();
            if low.ends_with(".doubanio.com") && low.starts_with("img") {
                for mirror in [
                    "img1.doubanio.com",
                    "img3.doubanio.com",
                    "img9.doubanio.com",
                ] {
                    if low != mirror {
                        let mut alt = parsed.clone();
                        if alt.set_host(Some(mirror)).is_ok() {
                            out.push(alt.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

fn infer_image_referer(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host.contains("douban") {
        return Some("https://movie.douban.com/".to_string());
    }
    if host.contains("hdslb.com") || host.contains("bilibili.com") {
        return Some("https://www.bilibili.com/".to_string());
    }
    if host.contains("sinaimg.cn") {
        return Some("https://weibo.com/".to_string());
    }
    Some(format!("{}://{}/", parsed.scheme(), host))
}

fn is_loopback_url(u: &str) -> bool {
    Url::parse(u)
        .ok()
        .and_then(|p| p.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1")
}

async fn handle_connection(mut socket: TcpStream, state: Arc<ProxyState>) -> Result<(), String> {
    let mut header_buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    loop {
        let n = socket
            .read(&mut tmp)
            .await
            .map_err(|e| format!("read request failed: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        header_buf.extend_from_slice(&tmp[..n]);
        if header_buf.windows(4).any(|w| w == b"\r\n\r\n") || header_buf.len() > 16_384 {
            break;
        }
    }

    let req_text = String::from_utf8_lossy(&header_buf);
    let mut lines = req_text.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_target = parts.next().unwrap_or("/");

    let mut req_headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            req_headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if method != "GET" && method != "HEAD" {
        return send_simple(&mut socket, "405 Method Not Allowed", "text/plain", b"").await;
    }
    let head_only = method == "HEAD";
    let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let query = parse_query(query_str);

    if path == "/health" {
        return send_simple(
            &mut socket,
            "200 OK",
            "text/plain",
            if head_only { b"" } else { b"ok" },
        )
        .await;
    }

    if path == "/img" {
        return handle_image_proxy(&mut socket, &state, &query, head_only).await;
    }

    if let Some(rel) = path.strip_prefix("/file/") {
        return handle_virtual_file(&mut socket, &state, rel, head_only).await;
    }

    if let Some(rest) = path.strip_prefix("/stream/") {
        let token = rest.split('/').next().unwrap_or("");
        return handle_stream_proxy(&mut socket, &state, token, &req_headers, head_only).await;
    }

    if path == "/seg" {
        let token = query.get("token").map(String::as_str).unwrap_or("");
        let encoded_u = query.get("u").map(String::as_str).unwrap_or("");
        let Ok(url_bytes) = URL_SAFE_NO_PAD.decode(encoded_u) else {
            return send_simple(&mut socket, "400 Bad Request", "text/plain", b"bad u").await;
        };
        let Ok(target_url) = String::from_utf8(url_bytes) else {
            return send_simple(&mut socket, "400 Bad Request", "text/plain", b"bad utf8").await;
        };
        return handle_segment_proxy(
            &mut socket,
            &state,
            token,
            &target_url,
            &req_headers,
            head_only,
        )
        .await;
    }

    if let Some(rest) = path.strip_prefix("/live-hls/") {
        let mut segs = rest.split('/');
        let token = segs.next().unwrap_or("");
        let item = segs.next().unwrap_or("");
        return handle_live_hls(&mut socket, &state, token, item, head_only).await;
    }

    send_simple(&mut socket, "404 Not Found", "text/plain", b"not found").await
}

fn parse_query(q: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(q.as_bytes())
        .into_owned()
        .collect()
}

async fn send_upstream_request(
    state: &ProxyState,
    url: &str,
    headers: &HashMap<String, String>,
    range: Option<&str>,
    default_ua: &str,
) -> Result<reqwest::Response, String> {
    let is_local = is_loopback_url(url);
    let primary = if is_local {
        &state.local_client
    } else {
        &state.client
    };

    let build = |client: &reqwest::Client| {
        let mut req = client.get(url);
        let mut has_ua = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("user-agent") {
                has_ua = true;
            }
            if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("content-length") {
                continue;
            }
            req = req.header(k.as_str(), v.as_str());
        }
        if !has_ua {
            req = req.header("User-Agent", default_ua);
        }
        if let Some(r) = range {
            req = req.header("Range", r);
        }
        req
    };

    match build(primary).send().await {
        Ok(resp) => Ok(resp),
        Err(first_err) => {
            if !is_local {
                let low = first_err.to_string().to_ascii_lowercase();
                if low.contains("tls")
                    || low.contains("ssl")
                    || low.contains("cert")
                    || low.contains("handshake")
                {
                    if let Ok(resp) = build(&state.insecure_client).send().await {
                        return Ok(resp);
                    }
                }
            }
            Err(format!("upstream request to {url} failed: {first_err}"))
        }
    }
}

async fn handle_virtual_file(
    socket: &mut TcpStream,
    state: &ProxyState,
    rel_path: &str,
    head_only: bool,
) -> Result<(), String> {
    let norm = rel_path.replace('\\', "/");
    if norm.contains("..") {
        return send_simple(socket, "400 Bad Request", "text/plain", b"bad path").await;
    }
    let base = norm.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let payload = state
        .cloud_files
        .read()
        .ok()
        .and_then(|m| m.get(&base).cloned());
    let Some(content) = payload else {
        return send_simple(socket, "404 Not Found", "text/plain", b"not found").await;
    };
    let mime = if base.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    let body = if head_only {
        &[][..]
    } else {
        content.as_bytes()
    };
    send_bytes_with_cache(
        socket,
        "200 OK",
        mime,
        content.len(),
        body,
        Some("no-cache"),
    )
    .await
}

async fn handle_image_proxy(
    socket: &mut TcpStream,
    state: &ProxyState,
    query: &HashMap<String, String>,
    head_only: bool,
) -> Result<(), String> {
    let Some(enc_u) = query.get("u") else {
        return send_simple(socket, "400 Bad Request", "text/plain", b"missing u").await;
    };
    let Ok(url_bytes) = URL_SAFE_NO_PAD.decode(enc_u) else {
        return send_simple(socket, "400 Bad Request", "text/plain", b"invalid u").await;
    };
    let Ok(target_url) = String::from_utf8(url_bytes) else {
        return send_simple(socket, "400 Bad Request", "text/plain", b"invalid utf8").await;
    };

    let cached_hit = state
        .images
        .read()
        .ok()
        .and_then(|cache| cache.get(&target_url).cloned());
    if let Some(hit) = cached_hit {
        let body = if head_only {
            &[][..]
        } else {
            hit.bytes.as_slice()
        };
        return send_bytes_with_cache(
            socket,
            "200 OK",
            &hit.content_type,
            hit.bytes.len(),
            body,
            Some("public, max-age=3600"),
        )
        .await;
    }

    let mut headers = HashMap::new();
    headers.insert(
        "Accept".to_string(),
        "image/avif,image/webp,image/apng,image/*,*/*;q=0.8".to_string(),
    );
    if let Some(extra) = state
        .image_headers
        .read()
        .ok()
        .and_then(|m| m.get(&target_url).cloned())
    {
        for (k, v) in extra {
            headers.insert(k, v);
        }
    }
    if let Some(enc_ref) = query.get("ref") {
        if let Ok(rb) = URL_SAFE_NO_PAD.decode(enc_ref) {
            if let Ok(ref_str) = String::from_utf8(rb) {
                if !ref_str.trim().is_empty() {
                    headers.insert("Referer".to_string(), ref_str);
                }
            }
        }
    }

    let candidates = build_image_mirror_candidates(&target_url);
    let mut fetched: Option<reqwest::Response> = None;
    let mut last_err = String::from("upstream image unavailable");
    for candidate in candidates {
        match send_upstream_request(state, &candidate, &headers, None, BROWSER_IMG_UA).await {
            Ok(r) if r.status().is_success() => {
                fetched = Some(r);
                break;
            }
            Ok(r) => {
                last_err = format!("upstream image {}", r.status());
            }
            Err(err) => {
                last_err = err;
            }
        }
    }
    let Some(resp) = fetched else {
        return send_simple(socket, "502 Bad Gateway", "text/plain", last_err.as_bytes()).await;
    };

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read image bytes failed: {e}"))?
        .to_vec();

    if !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES {
        if let Ok(mut cache) = state.images.write() {
            cache.insert(
                target_url.clone(),
                CachedImage {
                    content_type: content_type.clone(),
                    bytes: bytes.clone(),
                },
            );
        }
        if let Ok(mut order) = state.image_order.write() {
            order.push_back(target_url);
            while order.len() > MAX_IMAGE_CACHE_ENTRIES {
                if let Some(old) = order.pop_front() {
                    if let Ok(mut cache) = state.images.write() {
                        cache.remove(&old);
                    }
                }
            }
        }
    }

    let body = if head_only { &[][..] } else { bytes.as_slice() };
    send_bytes_with_cache(
        socket,
        "200 OK",
        &content_type,
        bytes.len(),
        body,
        Some("public, max-age=3600"),
    )
    .await
}

async fn handle_stream_proxy(
    socket: &mut TcpStream,
    state: &Arc<ProxyState>,
    token: &str,
    req_headers: &HashMap<String, String>,
    head_only: bool,
) -> Result<(), String> {
    let Some(reg) = state
        .streams
        .read()
        .ok()
        .and_then(|m| m.get(token).cloned())
    else {
        return send_simple(socket, "404 Not Found", "text/plain", b"unknown stream").await;
    };

    let range = req_headers.get("range").map(String::as_str);
    let mut resp =
        match send_upstream_request(state, &reg.url, &reg.headers, range, DEFAULT_MEDIA_UA).await {
            Ok(r) => r,
            Err(err) => {
                warn!(target: "core_player::proxy", error = %err, "stream upstream error");
                return send_simple(socket, "502 Bad Gateway", "text/plain", err.as_bytes()).await;
            }
        };

    let status = resp.status();
    let final_url = resp.url().to_string();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let content_length = resp.content_length();

    if !status.is_success() {
        return send_simple(
            socket,
            "502 Bad Gateway",
            "text/plain",
            format!("upstream HTTP {status}").as_bytes(),
        )
        .await;
    }

    let looks_m3u8 = ct.contains("mpegurl")
        || final_url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .ends_with(".m3u8");

    if looks_m3u8 {
        let body = resp
            .bytes()
            .await
            .map_err(|e| format!("read m3u8 failed: {e}"))?;
        if looks_like_m3u8_bytes(&body) {
            let rewritten = rewrite_m3u8(
                &String::from_utf8_lossy(&body),
                &final_url,
                token,
                state.port,
            );
            let out = rewritten.as_bytes();
            return send_bytes_with_cache(
                socket,
                "200 OK",
                "application/vnd.apple.mpegurl",
                out.len(),
                if head_only { b"" } else { out },
                Some("no-cache"),
            )
            .await;
        }
        // Not actually M3U8 text (some servers mislabel TS/MP4) -> send bytes directly
        let cleaned = maybe_strip_fake_image_ts_prefix(&body);
        return send_bytes_with_cache(
            socket,
            "200 OK",
            if ct.is_empty() {
                "application/octet-stream"
            } else {
                &ct
            },
            cleaned.len(),
            if head_only { b"" } else { cleaned },
            None,
        )
        .await;
    }

    // Peek first chunk to distinguish disguised M3U8 vs raw live MPEG-TS vs regular MP4/media
    let first_chunk = match resp.chunk().await {
        Ok(Some(c)) => c,
        Ok(None) => return send_simple(socket, "200 OK", "application/octet-stream", b"").await,
        Err(e) => return Err(format!("read first stream chunk failed: {e}")),
    };

    if looks_like_m3u8_bytes(&first_chunk) {
        let mut all = first_chunk.to_vec();
        while let Ok(Some(c)) = resp.chunk().await {
            if all.len() + c.len() > 8 * 1024 * 1024 {
                break;
            }
            all.extend_from_slice(&c);
        }
        let rewritten = rewrite_m3u8(
            &String::from_utf8_lossy(&all),
            &final_url,
            token,
            state.port,
        );
        let out = rewritten.as_bytes();
        return send_bytes_with_cache(
            socket,
            "200 OK",
            "application/vnd.apple.mpegurl",
            out.len(),
            if head_only { b"" } else { out },
            Some("no-cache"),
        )
        .await;
    }

    // If this is a live raw MPEG-TS stream (e.g., Chinese IPTV HTTP-TS without M3U8),
    // redirect AVPlayer/MediaFoundation to our live rolling HLS repackager!
    let is_raw_ts = reg.is_live
        && (ct.contains("mp2t")
            || final_url
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .ends_with(".ts")
            || (first_chunk.len() >= 189 && first_chunk[0] == 0x47 && first_chunk[188] == 0x47));
    if is_raw_ts {
        let location = format!(
            "http://127.0.0.1:{}/live-hls/{token}/index.m3u8",
            state.port
        );
        let hdr = format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        socket
            .write_all(hdr.as_bytes())
            .await
            .map_err(|e| format!("write redirect failed: {e}"))?;
        return Ok(());
    }

    // Stream normal media (MP4 / MOV / MKV / FLV / VOD) with full Range 206 support
    let status_line = if status.as_u16() == 206 {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let out_ct = if ct.is_empty() {
        guess_media_content_type(&final_url)
    } else {
        ct.as_str()
    };

    let mut hdr = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {out_ct}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n"
    );
    if let Some(cr) = content_range {
        hdr.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    if let Some(cl) = content_length {
        hdr.push_str(&format!("Content-Length: {cl}\r\n"));
    }
    hdr.push_str("\r\n");
    socket
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| format!("write stream header failed: {e}"))?;

    if head_only {
        return Ok(());
    }

    socket
        .write_all(&first_chunk)
        .await
        .map_err(|e| format!("write first chunk failed: {e}"))?;
    while let Ok(Some(chunk)) = resp.chunk().await {
        if socket.write_all(&chunk).await.is_err() {
            break;
        }
    }
    Ok(())
}

async fn handle_segment_proxy(
    socket: &mut TcpStream,
    state: &ProxyState,
    token: &str,
    target_url: &str,
    req_headers: &HashMap<String, String>,
    head_only: bool,
) -> Result<(), String> {
    let headers = state
        .streams
        .read()
        .ok()
        .and_then(|m| m.get(token).map(|r| r.headers.clone()))
        .unwrap_or_default();
    let range = req_headers.get("range").map(String::as_str);

    let resp =
        match send_upstream_request(state, target_url, &headers, range, DEFAULT_MEDIA_UA).await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                return send_simple(
                    socket,
                    "502 Bad Gateway",
                    "text/plain",
                    format!("upstream segment {}", r.status()).as_bytes(),
                )
                .await;
            }
            Err(err) => {
                return send_simple(socket, "502 Bad Gateway", "text/plain", err.as_bytes()).await;
            }
        };

    let status = resp.status();
    let final_url = resp.url().to_string();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read segment failed: {e}"))?;

    // Nested master->variant M3U8 playlist? Rewrite recursively!
    if looks_like_m3u8_bytes(&bytes) {
        let rewritten = rewrite_m3u8(
            &String::from_utf8_lossy(&bytes),
            &final_url,
            token,
            state.port,
        );
        let out = rewritten.as_bytes();
        return send_bytes_with_cache(
            socket,
            "200 OK",
            "application/vnd.apple.mpegurl",
            out.len(),
            if head_only { b"" } else { out },
            Some("no-cache"),
        )
        .await;
    }

    // Strip fake PNG/JPEG/GIF/BMP image header prefix disguised in TVBox TS segments!
    let cleaned = maybe_strip_fake_image_ts_prefix(&bytes);
    let was_stripped = cleaned.len() != bytes.len();
    let out_ct = if was_stripped
        || final_url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .ends_with(".ts")
    {
        "video/mp2t"
    } else if ct.is_empty() {
        "application/octet-stream"
    } else {
        ct.as_str()
    };

    let status_line = if status.as_u16() == 206 && !was_stripped {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut hdr = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {out_ct}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n",
        cleaned.len()
    );
    if let Some(cr) = content_range {
        if !was_stripped {
            hdr.push_str(&format!("Content-Range: {cr}\r\n"));
        }
    }
    hdr.push_str("\r\n");
    socket
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| format!("write seg header failed: {e}"))?;
    if !head_only {
        socket
            .write_all(cleaned)
            .await
            .map_err(|e| format!("write seg body failed: {e}"))?;
    }
    Ok(())
}

async fn handle_live_hls(
    socket: &mut TcpStream,
    state: &Arc<ProxyState>,
    token: &str,
    item: &str,
    head_only: bool,
) -> Result<(), String> {
    let Some(reg) = state
        .streams
        .read()
        .ok()
        .and_then(|m| m.get(token).cloned())
    else {
        return send_simple(socket, "404 Not Found", "text/plain", b"unknown live token").await;
    };

    let existing_ring = { state.live_hls.lock().await.get(token).cloned() };

    if let Some(seq_str) = item.strip_suffix(".ts") {
        if let Ok(seq) = seq_str.parse::<u64>() {
            if let Some(ring) = existing_ring {
                let mut guard = ring.lock().await;
                guard.last_access = Instant::now();
                let found = guard
                    .segments
                    .iter()
                    .find(|(s, _, _)| *s == seq)
                    .map(|(_, data, _)| data.clone());
                drop(guard);
                if let Some(data) = found {
                    return send_bytes_with_cache(
                        socket,
                        "200 OK",
                        "video/mp2t",
                        data.len(),
                        if head_only { b"" } else { &data },
                        Some("no-cache"),
                    )
                    .await;
                }
            }
        }
        return send_simple(socket, "404 Not Found", "text/plain", b"segment expired").await;
    }

    let ring = ensure_live_hls_session(state, token, reg).await;
    {
        let mut guard = ring.lock().await;
        guard.last_access = Instant::now();
    }

    if item == "index.m3u8" {
        // Wait up to 4 seconds for at least 1 segment to arrive from upstream HTTP-TS
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let (ready, closed) = {
                let guard = ring.lock().await;
                (!guard.segments.is_empty(), guard.closed)
            };
            if ready || closed || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }

        let guard = ring.lock().await;
        if guard.segments.is_empty() {
            return send_simple(
                socket,
                "503 Service Unavailable",
                "text/plain",
                b"live stream warming up or unreachable",
            )
            .await;
        }
        let media_seq = guard.segments.front().map(|(s, _, _)| *s).unwrap_or(1);
        let max_dur = guard
            .segments
            .iter()
            .map(|(_, _, d)| d.ceil() as u32)
            .max()
            .unwrap_or(2)
            .max(2);
        let mut playlist = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{max_dur}\n#EXT-X-MEDIA-SEQUENCE:{media_seq}\n"
        );
        for (seq, _, dur) in &guard.segments {
            playlist.push_str(&format!("#EXTINF:{dur:.3},\n{seq}.ts\n"));
        }
        drop(guard);

        let bytes = playlist.as_bytes();
        return send_bytes_with_cache(
            socket,
            "200 OK",
            "application/vnd.apple.mpegurl",
            bytes.len(),
            if head_only { b"" } else { bytes },
            Some("no-cache"),
        )
        .await;
    }

    send_simple(socket, "404 Not Found", "text/plain", b"not found").await
}

async fn ensure_live_hls_session(
    state: &Arc<ProxyState>,
    token: &str,
    reg: RegisteredStream,
) -> Arc<AsyncMutex<LiveHlsRing>> {
    let mut sessions = state.live_hls.lock().await;
    if let Some(existing) = sessions.get(token) {
        let is_closed = existing.lock().await.closed;
        if !is_closed {
            return Arc::clone(existing);
        }
    }
    if sessions.len() >= MAX_LIVE_HLS_SESSIONS {
        let oldest_key = sessions.keys().next().cloned();
        if let Some(k) = oldest_key {
            sessions.remove(&k);
        }
    }

    let ring = Arc::new(AsyncMutex::new(LiveHlsRing::new()));
    sessions.insert(token.to_string(), Arc::clone(&ring));
    drop(sessions);

    let bg_state = Arc::clone(state);
    let bg_ring = Arc::clone(&ring);
    let bg_token = token.to_string();
    tokio::spawn(async move {
        let resp =
            match send_upstream_request(&bg_state, &reg.url, &reg.headers, None, DEFAULT_MEDIA_UA)
                .await
            {
                Ok(r) if r.status().is_success() => r,
                _ => {
                    bg_ring.lock().await.closed = true;
                    return;
                }
            };

        let mut resp = resp;
        let mut pending = Vec::<u8>::with_capacity(LIVE_HLS_SEGMENT_BYTES + 65_536);
        let mut seg_started = Instant::now();

        while let Ok(Some(chunk)) = resp.chunk().await {
            {
                let guard = bg_ring.lock().await;
                if guard.last_access.elapsed() > Duration::from_secs(LIVE_HLS_IDLE_SECS) {
                    break;
                }
            }
            pending.extend_from_slice(&chunk);

            // Align to MPEG-TS 0x47 sync byte once we have enough data
            if !pending.is_empty() && pending[0] != 0x47 {
                if let Some(sync_pos) = find_ts_sync_offset(&pending) {
                    pending.drain(..sync_pos);
                }
            }

            let elapsed_ms = seg_started.elapsed().as_millis() as u64;
            if pending.len() >= LIVE_HLS_SEGMENT_BYTES
                || (elapsed_ms >= LIVE_HLS_MAX_SEGMENT_MS && pending.len() >= 188 * 16)
            {
                let aligned_len = (pending.len() / 188) * 188;
                if aligned_len >= 188 {
                    let seg: Vec<u8> = pending.drain(..aligned_len).collect();
                    let dur_secs = (elapsed_ms as f32 / 1000.0).clamp(1.0, 4.0);
                    bg_ring.lock().await.push_segment(seg, dur_secs);
                    seg_started = Instant::now();
                }
            }
        }

        // Flush final aligned chunk when stream ends (also helps finite test streams!)
        let aligned_len = (pending.len() / 188) * 188;
        if aligned_len >= 188 {
            let seg: Vec<u8> = pending.drain(..aligned_len).collect();
            let dur_secs = (seg_started.elapsed().as_millis() as f32 / 1000.0).clamp(1.0, 4.0);
            bg_ring.lock().await.push_segment(seg, dur_secs);
        }
        bg_ring.lock().await.closed = true;
        let _ = bg_token;
    });

    ring
}

fn looks_like_m3u8_bytes(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(sample);
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    trimmed.starts_with("#EXTM3U")
}

/// Rewrites all segment URLs, sub-playlist URLs, `#EXT-X-KEY`, and `#EXT-X-MAP` URIs inside
/// an HLS `.m3u8` manifest to route through our local `/seg` proxy.
pub fn rewrite_m3u8(manifest: &str, base_url: &str, token: &str, port: u16) -> String {
    let base = Url::parse(base_url).ok();
    let manifest = manifest.trim_start_matches('\u{FEFF}');
    let mut out = String::with_capacity(manifest.len() + 512);
    for raw_line in manifest.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            if trimmed.contains("URI=\"") {
                out.push_str(&rewrite_uri_attributes(line, base.as_ref(), token, port));
            } else {
                out.push_str(line);
            }
            out.push('\n');
            continue;
        }
        let abs = resolve_uri(base.as_ref(), trimmed);
        let enc = URL_SAFE_NO_PAD.encode(abs.as_bytes());
        out.push_str(&format!(
            "http://127.0.0.1:{port}/seg?token={token}&u={enc}\n"
        ));
    }
    out
}

fn rewrite_uri_attributes(line: &str, base: Option<&Url>, token: &str, port: u16) -> String {
    let mut result = String::with_capacity(line.len() + 64);
    let mut rest = line;
    while let Some(idx) = rest.find("URI=\"") {
        let prefix = &rest[..idx + 5];
        result.push_str(prefix);
        let after = &rest[idx + 5..];
        let Some(end_q) = after.find('"') else {
            result.push_str(after);
            return result;
        };
        let orig_uri = &after[..end_q];
        let abs = resolve_uri(base, orig_uri);
        let enc = URL_SAFE_NO_PAD.encode(abs.as_bytes());
        result.push_str(&format!(
            "http://127.0.0.1:{port}/seg?token={token}&u={enc}\""
        ));
        rest = &after[end_q + 1..];
    }
    result.push_str(rest);
    result
}

fn resolve_uri(base: Option<&Url>, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    if let Some(b) = base {
        if let Ok(joined) = b.join(trimmed) {
            return joined.to_string();
        }
    }
    trimmed.to_string()
}

/// Strips fake PNG / JPEG / GIF / BMP header prefixes prepended to disguised MPEG-TS segments
/// (common on Chinese TVBox VOD CDNs; FongMi TV strips these in its built-in proxy).
pub fn maybe_strip_fake_image_ts_prefix(bytes: &[u8]) -> &[u8] {
    if bytes.len() < 188 * 2 {
        return bytes;
    }
    if bytes[0] == 0x47 && bytes[188] == 0x47 {
        return bytes;
    }
    let looks_disguised = bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xFF\xD8\xFF")
        || bytes.starts_with(b"GIF8")
        || bytes.starts_with(b"BM");
    if !looks_disguised {
        return bytes;
    }
    if let Some(off) = find_ts_sync_offset(bytes) {
        return &bytes[off..];
    }
    bytes
}

fn find_ts_sync_offset(bytes: &[u8]) -> Option<usize> {
    let scan_limit = bytes.len().min(65_536);
    if scan_limit < 188 * 2 {
        return None;
    }
    let max_i = scan_limit.saturating_sub(188 * 2);
    (0..=max_i).find(|&i| {
        bytes[i] == 0x47
            && bytes[i + 188] == 0x47
            && (i + 376 >= bytes.len() || bytes[i + 376] == 0x47)
    })
}

fn guess_media_content_type(url: &str) -> &'static str {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".mp4") || path.ends_with(".m4v") {
        "video/mp4"
    } else if path.ends_with(".mov") {
        "video/quicktime"
    } else if path.ends_with(".mkv") {
        "video/x-matroska"
    } else if path.ends_with(".flv") {
        "video/x-flv"
    } else if path.ends_with(".webm") {
        "video/webm"
    } else {
        "application/octet-stream"
    }
}

async fn send_simple(
    socket: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), String> {
    send_bytes_with_cache(socket, status, content_type, body.len(), body, None).await
}

async fn send_bytes_with_cache(
    socket: &mut TcpStream,
    status: &str,
    content_type: &str,
    content_length: usize,
    body: &[u8],
    cache_control: Option<&str>,
) -> Result<(), String> {
    let mut hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {content_length}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n"
    );
    if let Some(cc) = cache_control {
        hdr.push_str(&format!("Cache-Control: {cc}\r\n"));
    }
    hdr.push_str("\r\n");
    socket
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| format!("write header failed: {e}"))?;
    if !body.is_empty() {
        socket
            .write_all(body)
            .await
            .map_err(|e| format!("write body failed: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_ts_packets(count: usize) -> Vec<u8> {
        let mut buf = vec![0u8; count * 188];
        for i in 0..count {
            buf[i * 188] = 0x47;
            buf[i * 188 + 1] = 0x40;
            buf[i * 188 + 2] = (i % 250) as u8;
        }
        buf
    }

    #[test]
    fn strip_fake_png_prefix_from_disguised_ts_segment() {
        let mut disguised = b"\x89PNG\r\n\x1a\nFAKE_PNG_HEADER_BYTES_1234567890".to_vec();
        let ts = synthetic_ts_packets(4);
        disguised.extend_from_slice(&ts);

        let cleaned = maybe_strip_fake_image_ts_prefix(&disguised);
        assert_eq!(cleaned, ts.as_slice());
        assert_eq!(cleaned[0], 0x47);
        assert_eq!(cleaned[188], 0x47);
    }

    #[tokio::test]
    async fn proxy_injects_headers_rewrites_m3u8_strips_png_ts_and_proxies_images() {
        let ts_clean = synthetic_ts_packets(4);
        let mut ts_png = b"\x89PNG\r\n\x1a\nDISGUISED_PREFIX".to_vec();
        ts_png.extend_from_slice(&ts_clean);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = listener.local_addr().unwrap();
        let ts_png_clone = ts_png.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let ts_png_data = ts_png_clone.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let lower = req.to_ascii_lowercase();
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");

                    if path == "/vod/index.m3u8" {
                        assert!(lower.contains("referer: https://vip.example.test/"));
                        assert!(lower.contains("user-agent: fongmi-ua/1.0"));
                        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:2.0,\nseg0.png\n#EXT-X-ENDLIST\n";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(body.as_bytes()).await;
                    } else if path == "/vod/key.bin" {
                        assert!(lower.contains("referer: https://vip.example.test/"));
                        let key = b"0123456789abcdef";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            key.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(key).await;
                    } else if path == "/vod/seg0.png" {
                        assert!(lower.contains("referer: https://vip.example.test/"));
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            ts_png_data.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&ts_png_data).await;
                    } else if path == "/live/raw.ts" {
                        let raw_ts = synthetic_ts_packets(32);
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            raw_ts.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&raw_ts).await;
                    } else if path == "/poster.jpg" {
                        assert!(lower.contains("referer: https://movie.douban.com/"));
                        let jpg = b"\xFF\xD8\xFF\xE0FAKEJPG";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            jpg.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(jpg).await;
                    }
                });
            }
        });

        let proxy = LocalMediaProxy::start().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. HLS M3U8 rewrite + custom headers + disguised PNG TS stripping
        let mut headers = HashMap::new();
        headers.insert(
            "Referer".to_string(),
            "https://vip.example.test/".to_string(),
        );
        headers.insert("User-Agent".to_string(), "FongMi-UA/1.0".to_string());
        let proxied_m3u8 = proxy.register_stream(
            &format!("http://{up_addr}/vod/index.m3u8"),
            headers.clone(),
            false,
        );
        let resp = client.get(&proxied_m3u8).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers()
                .get(reqwest::header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            "application/vnd.apple.mpegurl"
        );
        let m3u8_text = resp.text().await.unwrap();
        assert!(m3u8_text.contains(&format!("http://127.0.0.1:{}/seg?token=", proxy.port())));

        // Fetch rewritten key & disguised PNG TS segment through proxy
        let key_url = m3u8_text
            .lines()
            .find(|l| l.contains("#EXT-X-KEY"))
            .and_then(|l| l.split("URI=\"").nth(1))
            .and_then(|r| r.split('"').next())
            .unwrap();
        let key_bytes = client
            .get(key_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(key_bytes.as_ref(), b"0123456789abcdef");

        let seg_url = m3u8_text
            .lines()
            .find(|l| l.starts_with("http://127.0.0.1:"))
            .unwrap();
        let seg_bytes = client
            .get(seg_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(seg_bytes.as_ref(), ts_clean.as_slice());

        // 2. Raw HTTP MPEG-TS live stream -> live HLS rolling repackager
        let live_hls =
            proxy.register_stream(&format!("http://{up_addr}/live/raw.ts"), headers, true);
        assert!(live_hls.ends_with("/index.m3u8"));
        let live_m3u8 = client
            .get(&live_hls)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(live_m3u8.contains("#EXTM3U"));
        assert!(live_m3u8.contains("1.ts"));
        let ts_seg_url = live_hls.replace("index.m3u8", "1.ts");
        let ts_seg = client
            .get(&ts_seg_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(ts_seg[0], 0x47);
        assert_eq!(ts_seg.len() % 188, 0);

        // 3. Anti-hotlink image proxy with Referer
        let img_url = proxy.image_proxy_url(
            &format!("http://{up_addr}/poster.jpg"),
            Some("https://movie.douban.com/"),
        );
        let img_bytes = client
            .get(&img_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(img_bytes.as_ref(), b"\xFF\xD8\xFF\xE0FAKEJPG");
    }

    #[test]
    fn split_tvbox_image_spec_handles_at_headers_and_protocol_relative() {
        let (u1, r1) = split_tvbox_image_spec(
            "https://img9.doubanio.com/a.jpg@Referer=https://movie.douban.com/@User-Agent=Test",
        );
        assert_eq!(u1, "https://img9.doubanio.com/a.jpg");
        assert_eq!(r1.as_deref(), Some("https://movie.douban.com/"));

        let (u2, r2) = split_tvbox_image_spec("//img3.doubanio.com/b.jpg");
        assert_eq!(u2, "https://img3.doubanio.com/b.jpg");
        assert!(r2.is_none());
    }
}
