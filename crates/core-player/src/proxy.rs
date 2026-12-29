//! Embedded local HTTP/1.1 media & anti-hotlink poster proxy (`127.0.0.1`).
//!
//! Phase B4 production rebuild solving every cross-platform playback gap on
//! Apple `AVPlayer` (macOS/iOS), Windows Media Foundation, Android 4.4 `MediaPlayer`,
//! Android `ExoPlayer`, and desktop `libmpv`:
//! 1. Smart extensionless stream probing: handles Apple `AVPlayer`'s `Range: bytes=0-1`
//!    probe without misdetecting HLS `.m3u8` playlists as 2-byte binary blobs!
//! 2. Injects custom `User-Agent`, `Referer`, `Cookie`, `Origin`, `Authorization` headers,
//!    applies `core_model::hosts` DNS overrides, and walks full error chains for TLS fallback.
//! 3. Rewrites HLS `.m3u8` manifests (nested master playlists, `#EXT-X-KEY`, `#EXT-X-MAP`)
//!    with path-extension hints (`/seg/{token}/segment.ts?u=...`), skips `data:`/`skd://` URIs,
//!    and streams segments without buffering huge files into RAM.
//! 4. Unwraps fake PNG / JPEG / GIF / BMP / WebP / ICO / garbage prefixes on MPEG-TS segments.
//! 5. Repackages continuous HTTP MPEG-TS live IPTV streams into keyframe-aligned rolling HLS
//!    (parsing PAT + PMT + RAI/IDR keyframes, prepending PAT+PMT to every segment, fixed RFC 8216
//!    `#EXT-X-TARGETDURATION`, zero double-connect handoff, and true LRU task eviction with abort).
//! 6. Serves an SSRF-safe `/img` poster proxy + loopback-only `/file/*` cloud credential store.

use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tracing::{debug, warn};
use url::Url;

/// R10-HIG-01 + R12-HIG-01: Safely parses an HTTP/HTTPS URL via `url::Url::parse` (never
/// byte-slicing arbitrary UTF-8 strings) and requires a non-empty host.
pub fn parse_http_or_https_url(raw: &str) -> Option<Url> {
    let parsed = Url::parse(raw.trim()).ok()?;
    if matches!(parsed.scheme(), "http" | "https") && parsed.host().is_some() {
        Some(parsed)
    } else {
        None
    }
}

/// R10-HIG-01 + R12-HIG-01: Returns `true` iff `raw` is a syntactically valid `http://` or
/// `https://` URL (case-insensitive scheme, panic-free on arbitrary Unicode / malformed input).
pub fn is_http_or_https_url(raw: &str) -> bool {
    parse_http_or_https_url(raw).is_some()
}

/// R12-HIG-02: Returns `true` iff `parsed` targets a loopback host:
/// - IPv4 loopback (`127.0.0.0/8`, including shorthand forms canonicalized by `url::Url`),
/// - IPv6 loopback (`[::1]`) or IPv4-mapped loopback (`[::ffff:127.0.0.0/8]`),
/// - `localhost` or `*.localhost` (ASCII case-insensitive, optional trailing dot).
pub fn is_loopback_url_host(parsed: &Url) -> bool {
    match parsed.host() {
        Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
        Some(url::Host::Ipv6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(url::Host::Domain(dom)) => {
            let stripped = dom.trim_end_matches('.');
            stripped.eq_ignore_ascii_case("localhost")
                || stripped.to_ascii_lowercase().ends_with(".localhost")
        }
        None => false,
    }
}

/// R12-HIG-02: Returns `true` iff `raw` is a valid HTTP/HTTPS URL targeting any loopback host
/// (HTTP or HTTPS, any scheme case, IPv4/IPv6/localhost, with or without explicit port).
pub fn is_loopback_http_url(raw: &str) -> bool {
    parse_http_or_https_url(raw).is_some_and(|u| is_loopback_url_host(&u))
}

const DEFAULT_MEDIA_UA: &str = "okhttp/3.15";
const BROWSER_IMG_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const MAX_REGISTERED_STREAMS: usize = 128;
const MAX_IMAGE_CACHE_ENTRIES: usize = 96;
const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_LIVE_HLS_SESSIONS: usize = 8;
const LIVE_HLS_MIN_SEGMENT_BYTES: usize = 192 * 1024;
const LIVE_HLS_SOFT_SEGMENT_BYTES: usize = 512 * 1024;
const LIVE_HLS_MIN_SEGMENT_MS: u64 = 1_200;
const LIVE_HLS_MAX_SEGMENT_MS: u64 = 4_000;
const LIVE_HLS_TARGET_DURATION: u32 = 6;
const LIVE_HLS_RING_SIZE: usize = 6;
const LIVE_HLS_IDLE_SECS: u64 = 45;
const SEG_PEEK_BYTES: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetectedStreamKind {
    Hls,
    RawLiveTs,
    DirectMedia,
}

#[derive(Debug, Clone)]
struct RegisteredStream {
    url: String,
    headers: HashMap<String, String>,
    is_live: bool,
    detected_kind: Option<DetectedStreamKind>,
    /// R8-HIG-04: When set (`scheme://host:port`), this stream targets a paired Android LAN bridge
    /// `/proxy` endpoint and MUST bypass repository `hosts` overrides and block cross-authority
    /// redirects carrying playback tickets (`pt`).
    pinned_authority: Option<String>,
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
        let clamped = dur_secs.clamp(0.5, LIVE_HLS_TARGET_DURATION as f32);
        self.segments.push_back((seq, data, clamped));
        while self.segments.len() > LIVE_HLS_RING_SIZE {
            self.segments.pop_front();
        }
    }
}

struct LiveHlsSession {
    ring: Arc<AsyncMutex<LiveHlsRing>>,
    handle: JoinHandle<()>,
}

struct ProxyState {
    port: u16,
    next_token: AtomicU64,
    streams: RwLock<HashMap<String, RegisteredStream>>,
    stream_order: RwLock<VecDeque<String>>,
    images: RwLock<HashMap<String, CachedImage>>,
    image_order: RwLock<VecDeque<String>>,
    registered_images: RwLock<HashSet<String>>,
    registered_image_order: RwLock<VecDeque<String>>,
    image_headers: RwLock<HashMap<String, HashMap<String, String>>>,
    image_header_order: RwLock<VecDeque<String>>,
    cloud_files: RwLock<HashMap<String, String>>,
    live_hls: AsyncMutex<HashMap<String, LiveHlsSession>>,
    expired_tokens: RwLock<HashSet<String>>,
    ticket_expired_tx: tokio::sync::broadcast::Sender<String>,
    client: reqwest::Client,
    insecure_client: reqwest::Client,
    local_client: reqwest::Client,
    pinned_client: reqwest::Client,
    pinned_local_client: reqwest::Client,
}

/// Handle to the running local loopback HTTP media & poster proxy.
#[derive(Clone)]
pub struct LocalMediaProxy {
    state: Arc<ProxyState>,
}

static GLOBAL_PROXY: OnceLock<LocalMediaProxy> = OnceLock::new();

impl LocalMediaProxy {
    /// Returns the process-wide singleton proxy if it has already been started.
    pub fn global_if_started() -> Option<Self> {
        GLOBAL_PROXY.get().cloned()
    }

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
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(24)
            .tcp_nodelay(true)
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .map_err(|e| format!("build proxy http client failed: {e}"))?;
        let insecure_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(24)
            .tcp_nodelay(true)
            .redirect(reqwest::redirect::Policy::limited(10))
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| format!("build proxy insecure client failed: {e}"))?;
        let local_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(24)
            .tcp_nodelay(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .map_err(|e| format!("build proxy local client failed: {e}"))?;
        let pinned_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(24)
            .tcp_nodelay(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("build proxy pinned client failed: {e}"))?;
        let pinned_local_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(24)
            .tcp_nodelay(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("build proxy pinned local client failed: {e}"))?;

        let (ticket_expired_tx, _) = tokio::sync::broadcast::channel(32);
        let state = Arc::new(ProxyState {
            port,
            next_token: AtomicU64::new(1),
            streams: RwLock::new(HashMap::new()),
            stream_order: RwLock::new(VecDeque::new()),
            images: RwLock::new(HashMap::new()),
            image_order: RwLock::new(VecDeque::new()),
            registered_images: RwLock::new(HashSet::new()),
            registered_image_order: RwLock::new(VecDeque::new()),
            image_headers: RwLock::new(HashMap::new()),
            image_header_order: RwLock::new(VecDeque::new()),
            cloud_files: RwLock::new(HashMap::new()),
            live_hls: AsyncMutex::new(HashMap::new()),
            expired_tokens: RwLock::new(HashSet::new()),
            ticket_expired_tx,
            client,
            insecure_client,
            local_client,
            pinned_client,
            pinned_local_client,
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

    /// Returns the number of currently registered streams in the proxy table.
    pub fn registered_stream_count(&self) -> usize {
        self.state.streams.read().map(|m| m.len()).unwrap_or(0)
    }

    /// R12-HIG-02: Returns `true` iff `parsed` targets this exact `LocalMediaProxy` instance
    /// across any loopback host spelling (`127.0.0.0/8`, `[::1]`, `[::ffff:127.0.0.0/8]`,
    /// `localhost`, `*.localhost`) and either `http` or `https` scheme matching `self.state.port`.
    pub fn is_self_proxy_url(&self, parsed: &url::Url) -> bool {
        is_loopback_url_host(parsed) && parsed.port_or_known_default() == Some(self.state.port)
    }

    /// Registers a media stream (with optional HTTP headers & live flag) and returns a
    /// localhost proxy URL ready for `AVPlayer` / `MediaFoundation` / `ExoPlayer` / `libmpv`.
    pub fn register_stream(
        &self,
        url: &str,
        headers: HashMap<String, String>,
        is_live: bool,
    ) -> String {
        self.register_stream_with_bridge(url, headers, is_live, None)
    }

    /// R8-HIG-04 + R8-HIG-05: Registers a media stream with an optional pinned paired-bridge
    /// authority (`scheme://host:port`). Pinned streams bypass repository `hosts` overrides,
    /// block cross-authority redirects carrying playback tickets (`pt`), and surface expired
    /// bridge tickets (`401 X-Dragonfly-Ticket-Expired: 1`) for bounded 1-shot re-resolution.
    pub fn register_stream_with_bridge(
        &self,
        url: &str,
        mut headers: HashMap<String, String>,
        is_live: bool,
        pinned_bridge_authority: Option<String>,
    ) -> String {
        // R5-HIG-01 (P0): Never store or forward LAN bridge pairing credentials to media hosts
        headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
        let trimmed = url.trim();
        // R10-HIG-01 + R12-HIG-01: Parse via `url::Url` (never byte-slicing UTF-8 strings) so
        // arbitrary Unicode / malformed inputs and non-HTTP schemes (`rtsp://`, `rtmp://`,
        // `udp://`, `mms://`, `file://`, etc.) safely bypass the HTTP proxy without panicking.
        let Some(parsed) = parse_http_or_https_url(trimmed) else {
            return trimmed.to_string();
        };
        // R12-HIG-02: Never self-proxy this LocalMediaProxy instance (case-insensitive scheme,
        // HTTP/HTTPS, IPv4/IPv6/localhost) and never wrap unpinned HTTPS or portless loopback URLs;
        // legitimate local HTTP services on explicit non-self ports (e.g. JavaHost :9978 or
        // pinned local bridges) remain routable.
        if self.is_self_proxy_url(&parsed)
            || (is_loopback_url_host(&parsed)
                && pinned_bridge_authority.is_none()
                && (parsed.scheme() == "https" || parsed.port().is_none()))
        {
            return trimmed.to_string();
        }
        let id = self.state.next_token.fetch_add(1, Ordering::Relaxed);
        let token = format!("s{id}");

        let (path_part, query_part) = match trimmed.split_once('?') {
            Some((p, q)) => (p, q.split('#').next().unwrap_or("")),
            None => (trimmed.split('#').next().unwrap_or(""), ""),
        };
        let path_lower = path_part.to_ascii_lowercase();
        let query_lower = query_part.to_ascii_lowercase();
        let initial_kind = if path_lower.ends_with(".m3u8")
            || path_lower.contains("m3u8")
            || query_indicates_hls(&path_lower, &query_lower)
        {
            Some(DetectedStreamKind::Hls)
        } else if is_live && (path_lower.ends_with(".ts") || path_lower.contains("/ts")) {
            Some(DetectedStreamKind::RawLiveTs)
        } else {
            None
        };

        let normalized_pin = pinned_bridge_authority
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        if let Ok(mut map) = self.state.streams.write() {
            map.insert(
                token.clone(),
                RegisteredStream {
                    url: trimmed.to_string(),
                    headers,
                    is_live,
                    detected_kind: initial_kind,
                    pinned_authority: normalized_pin,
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
                    if let Ok(mut exp) = self.state.expired_tokens.write() {
                        exp.remove(&old);
                    }
                }
            }
        }

        let file_name = if initial_kind == Some(DetectedStreamKind::Hls) {
            "playlist.m3u8"
        } else if path_lower.ends_with(".mp4") {
            "video.mp4"
        } else if path_lower.ends_with(".mov") {
            "video.mov"
        } else if path_lower.ends_with(".mkv") {
            "video.mkv"
        } else if path_lower.ends_with(".flv") {
            "video.flv"
        } else if initial_kind == Some(DetectedStreamKind::RawLiveTs) {
            return format!("{}/live-hls/{token}/index.m3u8", self.base_url());
        } else if is_live {
            "stream.m3u8"
        } else {
            "media"
        };

        format!("{}/stream/{token}/{file_name}", self.base_url())
    }

    /// R8-HIG-05: Returns `true` (and consumes the mark) if the given local proxy URL recently
    /// encountered an upstream `401 X-Dragonfly-Ticket-Expired: 1` from its paired Android bridge.
    pub fn take_ticket_expired(&self, proxy_url: &str) -> bool {
        let Some(token) = extract_token_from_proxy_url(proxy_url) else {
            return false;
        };
        self.state
            .expired_tokens
            .write()
            .ok()
            .is_some_and(|mut set| set.remove(token))
    }

    /// R8-HIG-05: Subscribes to verified paired-bridge ticket-expiration events (emitted by ANY
    /// playback backend: Native `<video>`, FFmpeg compat remux, or `libmpv`!) carrying the stream token.
    pub fn subscribe_ticket_expired(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.state.ticket_expired_tx.subscribe()
    }

    /// R8-HIG-05: Extracts the local proxy stream token from a registered `/stream/`, `/seg/`,
    /// `/remux/`, or `/live-hls/` URL for matching ticket-expiration events.
    pub fn token_for_proxy_url(proxy_url: &str) -> Option<&str> {
        extract_token_from_proxy_url(proxy_url)
    }

    /// Locates an installed or bundled `ffmpeg` executable on desktop platforms for
    /// transparent in-window remux/audio-transcode fallback (MKV/FLV/AC3/DTS -> fMP4+AAC).
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    pub fn find_ffmpeg_binary() -> Option<std::path::PathBuf> {
        use std::path::PathBuf;
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("DRAGONFLY_FFMPEG_PATH") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                #[cfg(target_os = "macos")]
                {
                    candidates.push(dir.join("../Resources/ffmpeg"));
                    candidates.push(dir.join("../Frameworks/ffmpeg"));
                }
                #[cfg(target_os = "windows")]
                {
                    candidates.push(dir.join("ffmpeg.exe"));
                }
                candidates.push(dir.join("ffmpeg"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/opt/homebrew/bin/ffmpeg"));
            candidates.push(PathBuf::from("/usr/local/bin/ffmpeg"));
        }
        #[cfg(target_os = "linux")]
        {
            candidates.push(PathBuf::from("/usr/bin/ffmpeg"));
            candidates.push(PathBuf::from("/usr/local/bin/ffmpeg"));
        }
        if let Ok(path_var) = std::env::var("PATH") {
            let bin_name = if cfg!(target_os = "windows") {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            };
            for dir in std::env::split_paths(&path_var) {
                candidates.push(dir.join(bin_name));
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    pub fn find_ffmpeg_binary() -> Option<std::path::PathBuf> {
        None
    }

    /// Returns `true` when `ffmpeg` is available for in-window compatibility remuxing.
    pub fn has_ffmpeg() -> bool {
        Self::find_ffmpeg_binary().is_some()
    }

    /// Converts an already-registered local proxy URL (`/stream/{token}/...` or
    /// `/live-hls/{token}/...`) into its FFmpeg compatibility remux endpoint `/remux/{token}/stream.mp4`.
    pub fn remux_url_for(proxy_url: &str, start_secs: Option<u64>) -> Option<String> {
        let parsed = Url::parse(proxy_url).ok()?;
        if parsed.host_str() != Some("127.0.0.1") {
            return None;
        }
        let port = parsed.port()?;
        let path = parsed.path();
        if path.starts_with("/remux/") {
            return None;
        }
        let token = path
            .strip_prefix("/stream/")
            .or_else(|| path.strip_prefix("/live-hls/"))
            .and_then(|rest| rest.split('/').next())
            .filter(|t| !t.is_empty())?;
        let base = format!("http://127.0.0.1:{port}/remux/{token}/stream.mp4");
        match start_secs.filter(|s| *s > 1) {
            Some(ss) => Some(format!("{base}?ss={ss}")),
            None => Some(base),
        }
    }

    /// Registers any stream (including local `file://` MKV/FLV paths) specifically for
    /// in-window FFmpeg compatibility remuxing (`video copy + AAC audio -> fragmented MP4`).
    pub fn register_remux_stream(
        &self,
        url: &str,
        headers: HashMap<String, String>,
        is_live: bool,
        start_secs: Option<u64>,
    ) -> String {
        self.register_remux_stream_with_bridge(url, headers, is_live, start_secs, None)
    }

    /// R8-HIG-04: Registers a stream for FFmpeg compatibility remuxing while preserving any pinned
    /// paired-bridge authority so FFmpeg reads via our own pinned `/stream/{token}/media` endpoint
    /// instead of raw upstream URLs or repository `hosts` overrides!
    pub fn register_remux_stream_with_bridge(
        &self,
        url: &str,
        mut headers: HashMap<String, String>,
        is_live: bool,
        start_secs: Option<u64>,
        pinned_bridge_authority: Option<String>,
    ) -> String {
        // R5-HIG-01 (P0): Never store or forward LAN bridge pairing credentials to FFmpeg/media hosts
        headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let id = self.state.next_token.fetch_add(1, Ordering::Relaxed);
        let token = format!("r{id}");
        let normalized_pin = pinned_bridge_authority
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        if let Ok(mut map) = self.state.streams.write() {
            map.insert(
                token.clone(),
                RegisteredStream {
                    url: trimmed.to_string(),
                    headers,
                    is_live,
                    detected_kind: Some(DetectedStreamKind::DirectMedia),
                    pinned_authority: normalized_pin,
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
        let base = format!("{}/remux/{token}/stream.mp4", self.base_url());
        match start_secs.filter(|s| *s > 1) {
            Some(ss) => format!("{base}?ss={ss}"),
            None => base,
        }
    }

    /// Publishes pre-configured cloud-drive credentials (5 core fields, backward-compatible).
    pub fn set_cloud_credentials(
        &self,
        quark_cookie: &str,
        uc_cookie: &str,
        ali_token: &str,
        cookie_115: &str,
        bili_cookie: &str,
    ) {
        self.set_cloud_credentials_full(
            quark_cookie,
            uc_cookie,
            ali_token,
            "",
            cookie_115,
            "",
            "",
            "",
            bili_cookie,
        );
    }

    /// Publishes all 9 pre-configured cloud-drive credentials on loopback-only `GET /file/<name>`.
    #[allow(clippy::too_many_arguments)]
    pub fn set_cloud_credentials_full(
        &self,
        quark_cookie: &str,
        uc_cookie: &str,
        ali_token: &str,
        ali_open_token: &str,
        cookie_115: &str,
        baidu_cookie: &str,
        tianyi_cookie: &str,
        cookie_123: &str,
        bili_cookie: &str,
    ) {
        let clean = |s: &str| {
            let mut trimmed = s.replace(['\r', '\n'], " ").trim().to_string();
            loop {
                let low = trimmed.to_ascii_lowercase();
                if low.starts_with("cookie:") {
                    trimmed = trimmed[7..].trim().to_string();
                } else if low.starts_with("authorization:") {
                    trimmed = trimmed[14..].trim().to_string();
                } else if low.starts_with("bearer ") {
                    trimmed = trimmed[7..].trim().to_string();
                } else {
                    break;
                }
            }
            trimmed
        };
        let q = clean(quark_cookie);
        let u = clean(uc_cookie);
        let a = clean(ali_token);
        let ao = clean(ali_open_token);
        let c115 = clean(cookie_115);
        let bd = clean(baidu_cookie);
        let ty = clean(tianyi_cookie);
        let c123 = clean(cookie_123);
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
        if !ao.is_empty() {
            for k in ["open_token.txt", "ali_open_token.txt", "opentoken.txt"] {
                map.insert(k.to_string(), ao.clone());
            }
        }
        if !c115.is_empty() {
            for k in ["115_cookie.txt", "115_cookie", "115.txt", "ali2115.txt"] {
                map.insert(k.to_string(), c115.clone());
            }
        }
        if !bd.is_empty() {
            for k in ["baidu_cookie.txt", "baidu.txt"] {
                map.insert(k.to_string(), bd.clone());
            }
        }
        if !ty.is_empty() {
            for k in ["tianyi_cookie.txt", "tianyi.txt", "cloud189.txt"] {
                map.insert(k.to_string(), ty.clone());
            }
        }
        if !c123.is_empty() {
            for k in ["123_cookie.txt", "pan123.txt"] {
                map.insert(k.to_string(), c123.clone());
            }
        }
        if !b.is_empty() {
            for k in ["bili_cookie.txt", "bili_cookie", "bili.txt"] {
                map.insert(k.to_string(), b.clone());
            }
        }
        let tokenm = serde_json::json!({
            "token": a,
            "open_token": ao,
            "quark_cookie": q,
            "uc_cookie": u,
            "115_cookie": c115,
            "baidu_cookie": bd,
            "tianyi_cookie": ty,
            "123_cookie": c123,
            "bili_cookie": b,
            "thread_limit": 32,
            "vip_thread_limit": 32,
            "quark_thread_limit": 32,
            "uc_thread_limit": 32,
            "chunk_size": 2048,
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
    pub fn image_proxy_url(&self, url: &str, referer: Option<&str>) -> String {
        let (clean_url, embedded_ref, extra_headers) = split_tvbox_image_spec_full(url);
        let Some(parsed) = parse_http_or_https_url(&clean_url) else {
            return clean_url;
        };
        if self.is_self_proxy_url(&parsed) {
            return clean_url;
        }
        if let (Ok(mut allowed), Ok(mut order)) = (
            self.state.registered_images.write(),
            self.state.registered_image_order.write(),
        ) {
            if allowed.insert(clean_url.clone()) {
                order.push_back(clean_url.clone());
                while order.len() > 1024 {
                    if let Some(old) = order.pop_front() {
                        allowed.remove(&old);
                    }
                }
            }
        }
        if !extra_headers.is_empty() {
            if let (Ok(mut hdr_map), Ok(mut hdr_order)) = (
                self.state.image_headers.write(),
                self.state.image_header_order.write(),
            ) {
                if !hdr_map.contains_key(&clean_url) {
                    hdr_order.push_back(clean_url.clone());
                }
                hdr_map.insert(clean_url.clone(), extra_headers);
                while hdr_order.len() > 512 {
                    if let Some(old) = hdr_order.pop_front() {
                        hdr_map.remove(&old);
                    }
                }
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
    is_loopback_http_url(u)
}

/// Detects HLS playlists signalled via query parameters (e.g. TVBox JavaHost local proxy
/// `http://127.0.0.1:9978/proxy?do=m3u8&url=...` or `...?type=m3u8` / `...%2Em3u8`) so Apple
/// `AVPlayer` receives an explicit `.m3u8` path extension instead of extensionless `/media`.
fn query_indicates_hls(path_lower: &str, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return false;
    }
    const NON_HLS_EXTS: &[&str] = &[
        ".mp4", ".mov", ".mkv", ".flv", ".webm", ".avi", ".m4v", ".mp3", ".aac", ".m4a",
    ];
    if NON_HLS_EXTS.iter().any(|ext| path_lower.ends_with(ext)) {
        return false;
    }
    if query_lower.contains(".m3u8") || query_lower.contains("%2em3u8") {
        return true;
    }
    query_lower.split('&').any(|pair| {
        matches!(
            pair,
            "do=m3u8" | "type=m3u8" | "format=m3u8" | "ext=m3u8" | "fmt=m3u8"
        )
    })
}

fn format_reqwest_error_chain(err: &reqwest::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur: Option<&(dyn Error + 'static)> = err.source();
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

async fn handle_connection(mut socket: TcpStream, state: Arc<ProxyState>) -> Result<(), String> {
    let mut header_buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    loop {
        let read_res = tokio::time::timeout(Duration::from_secs(10), socket.read(&mut tmp)).await;
        let n = match read_res {
            Ok(Ok(0)) => return Ok(()),
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(format!("read request failed: {e}")),
            Err(_) => {
                return send_simple(&mut socket, "408 Request Timeout", "text/plain", b"timeout")
                    .await;
            }
        };
        let scan_start = header_buf.len().saturating_sub(3);
        header_buf.extend_from_slice(&tmp[..n]);
        if header_buf[scan_start..]
            .windows(4)
            .any(|w| w == b"\r\n\r\n")
        {
            break;
        }
        if header_buf.len() > 16_384 {
            return send_simple(
                &mut socket,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"headers too large",
            )
            .await;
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
        if req_headers.contains_key("origin") || req_headers.contains_key("sec-fetch-site") {
            return send_simple(
                &mut socket,
                "403 Forbidden",
                "text/plain",
                b"cross-origin blocked",
            )
            .await;
        }
        return handle_virtual_file(&mut socket, &state, rel, head_only).await;
    }

    if let Some(rest) = path.strip_prefix("/stream/") {
        let token = rest.split('/').next().unwrap_or("");
        return handle_stream_proxy(&mut socket, &state, token, &req_headers, head_only).await;
    }

    // Supports BOTH `/seg/{token}/segment.ts?u=...` (extension-hinted for AVPlayer) AND legacy `/seg?token=...&u=...`
    if path == "/seg" || path.starts_with("/seg/") {
        let token = if let Some(rest) = path.strip_prefix("/seg/") {
            rest.split('/').next().unwrap_or("")
        } else {
            query.get("token").map(String::as_str).unwrap_or("")
        };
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

    if let Some(rest) = path.strip_prefix("/remux/") {
        let token = rest.split('/').next().unwrap_or("");
        let start_secs = query.get("ss").and_then(|s| s.parse::<u64>().ok());
        return handle_ffmpeg_remux(&mut socket, &state, token, start_secs, head_only).await;
    }

    send_simple(&mut socket, "404 Not Found", "text/plain", b"not found").await
}

fn parse_query(q: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(q.as_bytes())
        .into_owned()
        .collect()
}

fn extract_token_from_proxy_url(proxy_url: &str) -> Option<&str> {
    let path = proxy_url.split(['?', '#']).next()?;
    for prefix in ["/stream/", "/seg/", "/remux/", "/live-hls/"] {
        if let Some((_, rest)) = path.split_once(prefix) {
            let tok = rest.split('/').next()?;
            if !tok.is_empty() {
                return Some(tok);
            }
        }
    }
    None
}

fn normalized_authority_str(url: &Url) -> Option<String> {
    let scheme = url.scheme().to_ascii_lowercase();
    let host = url.host_str()?.to_ascii_lowercase();
    let port = url.port_or_known_default().unwrap_or(80);
    Some(format!("{scheme}://{host}:{port}"))
}

fn url_carries_proxy_ticket(url: &Url) -> bool {
    url.query_pairs().any(|(k, _)| k == "pt")
}

fn has_upstream_credentials(headers: &HashMap<String, String>) -> bool {
    headers.keys().any(|key| {
        key.eq_ignore_ascii_case("authorization")
            || key.eq_ignore_ascii_case("proxy-authorization")
            || key.eq_ignore_ascii_case("cookie")
            || key.eq_ignore_ascii_case("set-cookie")
            || key.to_ascii_lowercase().starts_with("x-auth-")
            || key.to_ascii_lowercase().contains("token")
            || key.to_ascii_lowercase().contains("cookie")
    })
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.origin() == b.origin()
}

fn is_upstream_ticket_expired(resp: &reqwest::Response) -> bool {
    resp.status().as_u16() == 401
        && resp
            .headers()
            .get("x-dragonfly-ticket-expired")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "1")
}

fn mark_token_ticket_expired(state: &ProxyState, token: &str) {
    if let Ok(mut set) = state.expired_tokens.write() {
        set.insert(token.to_string());
    }
    let _ = state.ticket_expired_tx.send(token.to_string());
}

async fn send_ticket_expired(socket: &mut TcpStream) -> Result<(), String> {
    let resp = "HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain\r\nX-Dragonfly-Ticket-Expired: 1\r\nContent-Length: 20\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\nproxy ticket expired";
    socket
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| format!("write ticket-expired response failed: {e}"))
}

async fn send_upstream_request(
    state: &ProxyState,
    url: &str,
    headers: &HashMap<String, String>,
    range: Option<&str>,
    default_ua: &str,
) -> Result<reqwest::Response, String> {
    send_upstream_request_pinned(state, url, headers, range, default_ua, None)
        .await
        .map(|(resp, _)| resp)
}

/// R8-HIG-04 + R8-HIG-05: Executes an upstream fetch with optional pinned paired-bridge authority
/// enforcement and returns `(response, from_pinned_bridge)`. `from_pinned_bridge` is `true` ONLY
/// when the terminal HTTP response was served directly by `expected_auth` (NEVER when the bridge
/// legitimately 302-redirected to an unpinned foreign CDN without `pt`, preventing CDN 401s or
/// spoofed `X-Dragonfly-Ticket-Expired` headers from consuming bridge ticket renewal!).
async fn send_upstream_request_pinned(
    state: &ProxyState,
    url: &str,
    headers: &HashMap<String, String>,
    range: Option<&str>,
    default_ua: &str,
    pinned_authority: Option<&str>,
) -> Result<(reqwest::Response, bool), String> {
    // R8-HIG-04: Paired bridge media URLs MUST bypass repository `hosts` overrides, verify the
    // exact pinned authority, avoid insecure TLS bypass, and block cross-authority redirects
    // that carry a short-lived playback ticket (`pt`).
    let mut effective_url = url.to_string();
    if let Some(expected_auth) = pinned_authority {
        let mut current = Url::parse(&effective_url)
            .map_err(|e| format!("invalid paired bridge media URL '{url}': {e}"))?;
        let cur_auth = normalized_authority_str(&current).unwrap_or_default();
        if cur_auth != expected_auth {
            return Err(format!(
                "paired bridge media target {cur_auth} deviated from pinned authority {expected_auth}"
            ));
        }
        let mut handoff_to_cdn: Option<String> = None;
        for _hop in 0..10 {
            let cur_is_pinned =
                normalized_authority_str(&current).as_deref() == Some(expected_auth);
            if !cur_is_pinned {
                if url_carries_proxy_ticket(&current) || has_upstream_credentials(headers) {
                    return Err(
                        "blocked cross-authority redirect carrying paired bridge credentials"
                            .to_string(),
                    );
                }
                // Bridge legitimately redirected to a foreign CDN without `pt` -> hand off cleanly
                handoff_to_cdn = Some(current.to_string());
                break;
            }
            let is_local = is_loopback_url(current.as_str());
            let client = if is_local {
                &state.pinned_local_client
            } else {
                &state.pinned_client
            };
            let mut req = client.get(current.clone());
            let mut has_ua = false;
            for (k, v) in headers {
                if k.eq_ignore_ascii_case("user-agent") {
                    has_ua = true;
                }
                if k.eq_ignore_ascii_case("host")
                    || k.eq_ignore_ascii_case("content-length")
                    || k.eq_ignore_ascii_case("x-bridge-pin")
                {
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
            let resp = req.send().await.map_err(|e| {
                format!(
                    "paired bridge media request to {} failed: {}",
                    current,
                    format_reqwest_error_chain(&e)
                )
            })?;
            if resp.status().is_redirection() {
                let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                else {
                    return Ok((resp, true));
                };
                current = current
                    .join(loc)
                    .map_err(|e| format!("invalid bridge media redirect '{loc}': {e}"))?;
                continue;
            }
            return Ok((resp, true));
        }
        if let Some(cdn_url) = handoff_to_cdn {
            effective_url = cdn_url;
        } else {
            return Err("too many redirects for paired bridge media URL".to_string());
        }
    }

    let credentialed = has_upstream_credentials(headers);
    // Authenticated streams must use their actual URL. A repository hosts override can point
    // the request at a different service and would turn the following Authorization/Cookie into
    // a credential leak. The no-redirect client below also lets us enforce same-origin hops.
    if credentialed {
        let initial = Url::parse(&effective_url)
            .map_err(|_| "credentialed upstream URL is invalid".to_string())?;
        let mut current = initial.clone();
        for _hop in 0..10 {
            let is_local = is_loopback_url(current.as_str());
            let client = if is_local {
                &state.pinned_local_client
            } else {
                &state.pinned_client
            };
            let mut req = client.get(current.clone());
            let mut has_ua = false;
            for (key, value) in headers {
                if key.eq_ignore_ascii_case("user-agent") {
                    has_ua = true;
                }
                if key.eq_ignore_ascii_case("host")
                    || key.eq_ignore_ascii_case("content-length")
                    || key.eq_ignore_ascii_case("x-bridge-pin")
                {
                    continue;
                }
                req = req.header(key.as_str(), value.as_str());
            }
            if !has_ua {
                req = req.header("User-Agent", default_ua);
            }
            if let Some(r) = range {
                req = req.header("Range", r);
            }
            let resp = req
                .send()
                .await
                .map_err(|_| "credentialed upstream request failed".to_string())?;
            if !resp.status().is_redirection() {
                return Ok((resp, false));
            }
            let Some(location) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Ok((resp, false));
            };
            let next = current
                .join(location)
                .map_err(|_| "invalid credentialed upstream redirect".to_string())?;
            if !same_origin(&initial, &next) {
                return Err("blocked cross-origin redirect carrying upstream credentials".into());
            }
            current = next;
        }
        return Err("too many redirects for credentialed upstream request".into());
    }

    let (rewritten_url, orig_host) = core_model::hosts::resolve_host_override(&effective_url);
    let is_local = is_loopback_url(&rewritten_url);
    let primary = if is_local {
        &state.local_client
    } else {
        &state.client
    };

    let build = |client: &reqwest::Client| {
        let mut req = client.get(&rewritten_url);
        if let Some(ref h) = orig_host {
            req = req.header("Host", h.as_str());
        }
        let mut has_ua = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("user-agent") {
                has_ua = true;
            }
            if k.eq_ignore_ascii_case("host")
                || k.eq_ignore_ascii_case("content-length")
                || k.eq_ignore_ascii_case("x-bridge-pin")
            {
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
        Ok(resp) => Ok((resp, false)),
        Err(first_err) => {
            let chain = format_reqwest_error_chain(&first_err);
            if !is_local {
                let low = chain.to_ascii_lowercase();
                if low.contains("tls")
                    || low.contains("ssl")
                    || low.contains("cert")
                    || low.contains("handshake")
                    || low.contains("invalidpeer")
                    || low.contains("unknownissuer")
                    || low.contains("rustls")
                {
                    if let Ok(resp) = build(&state.insecure_client).send().await {
                        return Ok((resp, false));
                    }
                }
            }
            Err(format!("upstream request to {url} failed: {chain}"))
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
    let Some(parsed_target) = parse_http_or_https_url(&target_url) else {
        return send_simple(
            socket,
            "403 Forbidden",
            "text/plain",
            b"forbidden image url",
        )
        .await;
    };
    if is_loopback_url_host(&parsed_target)
        && parsed_target.port_or_known_default() == Some(state.port)
    {
        return send_simple(socket, "403 Forbidden", "text/plain", b"self-proxy blocked").await;
    }
    let is_registered = state
        .registered_images
        .read()
        .ok()
        .is_some_and(|set| set.contains(&target_url));
    if !is_registered {
        return send_simple(
            socket,
            "403 Forbidden",
            "text/plain",
            b"unregistered image url",
        )
        .await;
    }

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

/// Parses a `Range: bytes=START-END` header into `(start, Some(end))` when it's a small
/// prefix probe (e.g. Apple `AVPlayer`'s `bytes=0-1`).
fn parse_small_prefix_range(range: Option<&str>) -> Option<(usize, usize)> {
    let r = range?.trim();
    let rest = r
        .strip_prefix("bytes=")
        .or_else(|| r.strip_prefix("BYTES="))?;
    if rest.contains(',') {
        return None;
    }
    let (s, e) = rest.split_once('-')?;
    let start = s.trim().parse::<usize>().ok()?;
    let end = e.trim().parse::<usize>().ok()?;
    if start == 0 && end < 512 {
        Some((start, end))
    } else {
        None
    }
}

fn cache_detected_kind(state: &ProxyState, token: &str, kind: DetectedStreamKind) {
    if let Ok(mut map) = state.streams.write() {
        if let Some(entry) = map.get_mut(token) {
            entry.detected_kind = Some(kind);
        }
    }
}

/// Returns `true` when `url` targets a cloud-drive / netdisk CDN (Quark, UC, Aliyun, 115,
/// Baidu, Tianyi, 123, PikPak, Xunlei, etc.) that benefits from multi-threaded HTTP Range
/// concurrent chunk prefetch acceleration.
pub fn is_netdisk_acceleratable_url(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    let path = low.split(['?', '#']).next().unwrap_or(&low);
    if path.ends_with(".m3u8") || path.ends_with(".mpd") {
        return false;
    }
    if low.contains("mt=1") || low.contains("dragonfly_mt=1") {
        return true;
    }
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    host.contains("quark.cn")
        || host.contains("ucweb.com")
        || host.contains("drive.uc.cn")
        || host.contains("aliyundrive")
        || host.contains("alipan.com")
        || host.contains("115cdn")
        || host.contains("115.com")
        || host.contains("baidupcs.com")
        || host.contains("cloud.189.cn")
        || host.contains("123pan")
        || host.contains("pikpak")
        || host.contains("xunlei.com")
        || host.contains("ctfile.com")
}

/// Parses a single HTTP `Range: bytes=START-[END]` header.
fn parse_client_byte_range(range: Option<&str>) -> Option<(u64, Option<u64>)> {
    let r = range?.trim();
    let rest = r
        .strip_prefix("bytes=")
        .or_else(|| r.strip_prefix("BYTES="))?;
    if rest.contains(',') {
        return None;
    }
    let (s, e) = rest.split_once('-')?;
    let start = s.trim().parse::<u64>().ok()?;
    let end = if e.trim().is_empty() {
        None
    } else {
        Some(e.trim().parse::<u64>().ok()?)
    };
    if let Some(end_val) = end {
        if end_val < start {
            return None;
        }
    }
    Some((start, end))
}

/// Strictly parses `Content-Range: bytes <start>-<end>/<total>`.
/// Rejects malformed ranges, `*` totals, or out-of-order bounds (`start > end` or `end >= total`).
fn parse_content_range_strict(header_val: &str) -> Option<(u64, u64, u64)> {
    let trimmed = header_val.trim();
    let rest = trimmed
        .strip_prefix("bytes ")
        .or_else(|| trimmed.strip_prefix("BYTES "))
        .or_else(|| {
            let (unit, tail) = trimmed.split_once(' ')?;
            unit.eq_ignore_ascii_case("bytes").then_some(tail)
        })?
        .trim();
    let (range_part, total_str) = rest.split_once('/')?;
    let total = total_str.trim().parse::<u64>().ok()?;
    let (start_str, end_str) = range_part.trim().split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let end = end_str.trim().parse::<u64>().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some((start, end, total))
}

/// Streams a bounded HTTP range chunk and verifies its exact byte length before returning.
/// Immediately aborts if `Content-Length` or streamed bytes exceed `expected_len` (preventing
/// OOM if an upstream server ignores `Range` and sends a multi-GB body) or if truncated.
async fn read_bounded_range_chunk(
    mut resp: reqwest::Response,
    expected_len: usize,
) -> Result<Vec<u8>, String> {
    if let Some(cl) = resp.content_length() {
        if cl != expected_len as u64 {
            return Err(format!(
                "range chunk Content-Length mismatch: expected {expected_len}, got {cl}"
            ));
        }
    }
    let mut buf = Vec::with_capacity(expected_len.min(1024 * 1024));
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("range chunk read failed: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > expected_len {
            return Err(format!(
                "range chunk exceeded expected length {expected_len} bytes"
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    if buf.len() != expected_len {
        return Err(format!(
            "short range chunk: expected {expected_len} bytes, got {}",
            buf.len()
        ));
    }
    Ok(buf)
}

/// Multi-threaded sliding-window HTTP Range accelerator for cloud-drive CDNs (Quark / UC /
/// Aliyun / 115 / etc.) that throttle single-TCP throughput.
///
/// - Uses a 512 KiB initial chunk for ultra-fast time-to-first-frame, then 1 MiB concurrent chunks
///   across 4 parallel workers (max 6 chunks buffered ahead).
/// - Aborts all in-flight tasks immediately when the player disconnects or seeks.
/// - Returns `Ok(false)` cleanly when upstream doesn't support Range or the asset is `< 2 MiB`.
async fn try_stream_netdisk_multithread(
    socket: &mut TcpStream,
    state: &Arc<ProxyState>,
    token: &str,
    reg: &RegisteredStream,
    client_range: Option<&str>,
) -> Result<bool, String> {
    const MIN_ACCEL_TOTAL: u64 = 2 * 1024 * 1024;
    const FIRST_CHUNK_BYTES: u64 = 512 * 1024;
    const CHUNK_BYTES: u64 = 1024 * 1024;
    const MAX_INFLIGHT: usize = 6;
    const CONCURRENCY: usize = 4;

    let (req_start, req_end_opt) = match client_range {
        Some(r) => match parse_client_byte_range(Some(r)) {
            Some(parsed) => parsed,
            None => return Ok(false),
        },
        None => (0, None),
    };

    let first_end = match req_end_opt {
        Some(e) => e.min(req_start.saturating_add(FIRST_CHUNK_BYTES - 1)),
        None => req_start.saturating_add(FIRST_CHUNK_BYTES - 1),
    };
    let probe_hdr = format!("bytes={req_start}-{first_end}");
    let (first_resp, first_from_pinned) = match send_upstream_request_pinned(
        state,
        &reg.url,
        &reg.headers,
        Some(&probe_hdr),
        DEFAULT_MEDIA_UA,
        reg.pinned_authority.as_deref(),
    )
    .await
    {
        Ok(pair) => pair,
        Err(_) => return Ok(false),
    };

    if first_from_pinned && is_upstream_ticket_expired(&first_resp) {
        mark_token_ticket_expired(state, token);
        send_ticket_expired(socket).await?;
        return Ok(true);
    }
    if first_resp.status().as_u16() != 206 {
        return Ok(false);
    }
    let final_url = first_resp.url().to_string();
    let ct = first_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ct.contains("mpegurl") {
        return Ok(false);
    }
    let Some((probe_start, probe_end, total_size)) = first_resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range_strict)
    else {
        return Ok(false);
    };
    if total_size < MIN_ACCEL_TOTAL || req_start >= total_size {
        return Ok(false);
    }
    let expected_first_end = first_end.min(total_size - 1);
    if probe_start != req_start || probe_end != expected_first_end {
        return Ok(false);
    }
    let expected_first_len = match expected_first_end
        .saturating_sub(req_start)
        .checked_add(1)
        .and_then(|n| usize::try_from(n).ok())
    {
        Some(n) if n > 0 => n,
        _ => return Ok(false),
    };

    let first_bytes = match read_bounded_range_chunk(first_resp, expected_first_len).await {
        Ok(b) => b,
        Err(_) => return Ok(false),
    };
    if looks_like_m3u8_bytes(&first_bytes) {
        return Ok(false);
    }

    let effective_end = req_end_opt
        .map(|e| e.min(total_size - 1))
        .unwrap_or(total_size - 1);
    let total_to_send = effective_end.saturating_sub(req_start) + 1;
    let out_ct = if ct.is_empty() || ct == "application/octet-stream" {
        guess_media_content_type_from_magic(&final_url, &first_bytes)
    } else {
        ct.as_str()
    };

    let hdr = if client_range.is_some() {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: {out_ct}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {req_start}-{effective_end}/{total_size}\r\nContent-Length: {total_to_send}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {out_ct}\r\nAccept-Ranges: bytes\r\nContent-Length: {total_to_send}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        )
    };
    if socket.write_all(hdr.as_bytes()).await.is_err() {
        return Ok(true);
    }

    if socket.write_all(&first_bytes).await.is_err() {
        return Ok(true);
    }

    let mut next_offset = req_start + first_bytes.len() as u64;
    if next_offset > effective_end {
        return Ok(true);
    }

    let sem = Arc::new(tokio::sync::Semaphore::new(CONCURRENCY));
    let mut inflight: VecDeque<JoinHandle<Result<Vec<u8>, String>>> =
        VecDeque::with_capacity(MAX_INFLIGHT);

    let spawn_chunk = |start: u64, end: u64| {
        let st = Arc::clone(state);
        let tok_owned = token.to_string();
        let url = final_url.clone();
        let headers = reg.headers.clone();
        let pinned_auth = reg.pinned_authority.clone();
        let permit_sem = Arc::clone(&sem);
        let expected_total = total_size;
        tokio::spawn(async move {
            let _permit = permit_sem
                .acquire_owned()
                .await
                .map_err(|_| "semaphore closed".to_string())?;
            let expected_len = usize::try_from(end.saturating_sub(start).saturating_add(1))
                .map_err(|_| "chunk length overflow".to_string())?;
            let range_hdr = format!("bytes={start}-{end}");
            let mut last_err = String::new();
            for attempt in 0..2 {
                let effective_pin = pinned_auth.as_deref().filter(|auth| {
                    Url::parse(&url)
                        .ok()
                        .and_then(|u| normalized_authority_str(&u))
                        .as_deref()
                        == Some(*auth)
                });
                match send_upstream_request_pinned(
                    &st,
                    &url,
                    &headers,
                    Some(&range_hdr),
                    DEFAULT_MEDIA_UA,
                    effective_pin,
                )
                .await
                {
                    Ok((resp, from_pinned)) if from_pinned && is_upstream_ticket_expired(&resp) => {
                        mark_token_ticket_expired(&st, &tok_owned);
                        return Err("paired bridge playback ticket expired".to_string());
                    }
                    Ok((resp, _)) if resp.status().as_u16() == 206 => {
                        let cr = resp
                            .headers()
                            .get(reqwest::header::CONTENT_RANGE)
                            .and_then(|v| v.to_str().ok())
                            .and_then(parse_content_range_strict);
                        match cr {
                            Some((cr_start, cr_end, cr_total))
                                if cr_start == start
                                    && cr_end == end
                                    && cr_total == expected_total =>
                            {
                                match read_bounded_range_chunk(resp, expected_len).await {
                                    Ok(b) => return Ok(b),
                                    Err(e) => last_err = e,
                                }
                            }
                            other => {
                                last_err = format!(
                                    "unexpected Content-Range {other:?} for bytes={start}-{end}/{expected_total}"
                                );
                            }
                        }
                    }
                    Ok((resp, _)) => {
                        last_err = format!(
                            "range chunk rejected non-206 status HTTP {}",
                            resp.status().as_u16()
                        );
                    }
                    Err(e) => last_err = e,
                }
                if attempt == 0 {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            }
            Err(last_err)
        })
    };

    while inflight.len() < MAX_INFLIGHT && next_offset <= effective_end {
        let end = next_offset
            .saturating_add(CHUNK_BYTES - 1)
            .min(effective_end);
        inflight.push_back(spawn_chunk(next_offset, end));
        next_offset = end + 1;
    }

    while let Some(task) = inflight.pop_front() {
        // Keep the sliding window topped up as chunks complete
        while inflight.len() < MAX_INFLIGHT && next_offset <= effective_end {
            let end = next_offset
                .saturating_add(CHUNK_BYTES - 1)
                .min(effective_end);
            inflight.push_back(spawn_chunk(next_offset, end));
            next_offset = end + 1;
        }
        match task.await {
            Ok(Ok(bytes)) => {
                if socket.write_all(&bytes).await.is_err() {
                    for rem in inflight {
                        rem.abort();
                    }
                    return Ok(true);
                }
            }
            _ => {
                for rem in inflight {
                    rem.abort();
                }
                return Ok(true);
            }
        }
    }
    Ok(true)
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

    let client_range = req_headers.get("range").map(String::as_str);
    let small_probe = parse_small_prefix_range(client_range);

    // Accelerate direct cloud-drive VOD streams (Quark / UC / Aliyun / 115 / etc.) with
    // 4-worker parallel HTTP Range sliding-window prefetching!
    if !head_only
        && !reg.is_live
        && small_probe.is_none()
        && is_netdisk_acceleratable_url(&reg.url)
        && try_stream_netdisk_multithread(socket, state, token, &reg, client_range)
            .await
            .unwrap_or(false)
    {
        return Ok(());
    }

    // CRITICAL FIX FOR APPLE AVPLAYER `resource unavailable`:
    // 1. If stream is already known HLS -> NEVER forward client's `Range: bytes=0-1` to upstream!
    // 2. If stream type is unknown AND client sent a tiny probe (`Range: bytes=0-1`), widen upstream
    //    probe to `Range: bytes=0-511` so we always read enough bytes to detect `#EXTM3U` vs MP4/TS!
    let upstream_range = if reg.detected_kind == Some(DetectedStreamKind::Hls) {
        None
    } else if reg.detected_kind.is_none() && small_probe.is_some() {
        Some("bytes=0-511")
    } else {
        client_range
    };

    let (mut resp, resp_from_pinned) = match send_upstream_request_pinned(
        state,
        &reg.url,
        &reg.headers,
        upstream_range,
        DEFAULT_MEDIA_UA,
        reg.pinned_authority.as_deref(),
    )
    .await
    {
        Ok(pair) => pair,
        Err(err) => {
            warn!(target: "core_player::proxy", error = %err, "stream upstream error");
            return send_simple(socket, "502 Bad Gateway", "text/plain", err.as_bytes()).await;
        }
    };

    let status = resp.status();
    if resp_from_pinned && is_upstream_ticket_expired(&resp) {
        mark_token_ticket_expired(state, token);
        return send_ticket_expired(socket).await;
    }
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

    let looks_m3u8 = reg.detected_kind == Some(DetectedStreamKind::Hls)
        || ct.contains("mpegurl")
        || final_url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .ends_with(".m3u8");

    if looks_m3u8 {
        // If our widened `bytes=0-511` probe returned 206 partial of an M3U8, fetch full M3U8 cleanly!
        let final_pin = reg.pinned_authority.as_deref().filter(|auth| {
            Url::parse(&final_url)
                .ok()
                .and_then(|u| normalized_authority_str(&u))
                .as_deref()
                == Some(*auth)
        });
        let full_resp = if status.as_u16() == 206 {
            match send_upstream_request_pinned(
                state,
                &final_url,
                &reg.headers,
                None,
                DEFAULT_MEDIA_UA,
                final_pin,
            )
            .await
            {
                Ok((r, _)) if r.status().is_success() => r,
                Ok((r, from_pinned)) if from_pinned && is_upstream_ticket_expired(&r) => {
                    mark_token_ticket_expired(state, token);
                    return send_ticket_expired(socket).await;
                }
                _ => resp,
            }
        } else {
            resp
        };
        let body = full_resp
            .bytes()
            .await
            .map_err(|e| format!("read m3u8 failed: {e}"))?;
        if looks_like_m3u8_bytes(&body) {
            cache_detected_kind(state, token, DetectedStreamKind::Hls);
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

    // Peek initial bytes to distinguish extensionless disguised M3U8 vs raw live MPEG-TS vs direct MP4
    let mut peek = Vec::with_capacity(512);
    while peek.len() < 512 {
        match resp.chunk().await {
            Ok(Some(c)) => {
                peek.extend_from_slice(&c);
                if peek.len() >= 189 {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => return Err(format!("read first stream chunk failed: {e}")),
        }
    }
    if peek.is_empty() {
        return send_simple(socket, "200 OK", "application/octet-stream", b"").await;
    }

    if looks_like_m3u8_bytes(&peek) {
        cache_detected_kind(state, token, DetectedStreamKind::Hls);
        let all = if status.as_u16() == 206 {
            // Re-fetch full manifest without Range header!
            let final_pin = reg.pinned_authority.as_deref().filter(|auth| {
                Url::parse(&final_url)
                    .ok()
                    .and_then(|u| normalized_authority_str(&u))
                    .as_deref()
                    == Some(*auth)
            });
            match send_upstream_request_pinned(
                state,
                &final_url,
                &reg.headers,
                None,
                DEFAULT_MEDIA_UA,
                final_pin,
            )
            .await
            {
                Ok((r, _)) if r.status().is_success() => {
                    r.bytes().await.map(|b| b.to_vec()).unwrap_or(peek)
                }
                Ok((r, from_pinned)) if from_pinned && is_upstream_ticket_expired(&r) => {
                    mark_token_ticket_expired(state, token);
                    return send_ticket_expired(socket).await;
                }
                _ => peek,
            }
        } else {
            let mut buf = peek;
            while let Ok(Some(c)) = resp.chunk().await {
                if buf.len() + c.len() > 8 * 1024 * 1024 {
                    break;
                }
                buf.extend_from_slice(&c);
            }
            buf
        };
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

    // Raw live HTTP-TS stream -> hand off THIS exact upstream `resp` + `peek` to Live-HLS repackager
    // so single-use 302 IPTV tokens are NEVER opened twice!
    let is_raw_ts = reg.is_live
        && (ct.contains("mp2t")
            || final_url
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .ends_with(".ts")
            || (peek.len() >= 189 && peek[0] == 0x47 && peek[188] == 0x47));
    if is_raw_ts {
        cache_detected_kind(state, token, DetectedStreamKind::RawLiveTs);
        let _ = ensure_live_hls_session_with_initial(state, token, reg, Some((resp, peek))).await;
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

    cache_detected_kind(state, token, DetectedStreamKind::DirectMedia);

    // If we widened a client's tiny `Range: bytes=0-1` probe to `bytes=0-511`, return the EXACT
    // requested byte slice with an accurate `Content-Range: bytes 0-1/<total>`!
    if let Some((req_start, req_end)) = small_probe {
        if upstream_range == Some("bytes=0-511") {
            let total_str = content_range
                .as_deref()
                .and_then(|cr| cr.rsplit_once('/').map(|(_, t)| t.trim().to_string()))
                .or_else(|| {
                    if status.as_u16() == 200 {
                        content_length.map(|cl| cl.to_string())
                    } else {
                        None
                    }
                });
            let slice_end = (req_end + 1).min(peek.len());
            let slice = &peek[req_start.min(slice_end)..slice_end];
            let out_ct = if ct.is_empty() || ct == "application/octet-stream" {
                guess_media_content_type_from_magic(&final_url, &peek)
            } else {
                ct.as_str()
            };
            let mut hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {out_ct}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n",
                slice.len()
            );
            if let Some(total) = total_str {
                let actual_end = req_start + slice.len().saturating_sub(1);
                hdr.push_str(&format!(
                    "Content-Range: bytes {req_start}-{actual_end}/{total}\r\n"
                ));
            }
            hdr.push_str("\r\n");
            socket
                .write_all(hdr.as_bytes())
                .await
                .map_err(|e| format!("write probe header failed: {e}"))?;
            if !head_only {
                socket
                    .write_all(slice)
                    .await
                    .map_err(|e| format!("write probe body failed: {e}"))?;
            }
            return Ok(());
        }
    }

    // Stream normal media (MP4 / MOV / MKV / FLV / VOD) with full Range 206 support
    let status_line = if status.as_u16() == 206 {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let out_ct = if ct.is_empty() || ct == "application/octet-stream" {
        guess_media_content_type_from_magic(&final_url, &peek)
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
        .write_all(&peek)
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
    let Some(parsed_target) = parse_http_or_https_url(target_url) else {
        return send_simple(socket, "403 Forbidden", "text/plain", b"forbidden segment").await;
    };
    if token.is_empty()
        || (is_loopback_url_host(&parsed_target)
            && parsed_target.port_or_known_default() == Some(state.port))
    {
        return send_simple(socket, "403 Forbidden", "text/plain", b"forbidden segment").await;
    }
    let Some((headers, pinned_auth)) = state.streams.read().ok().and_then(|m| {
        m.get(token)
            .map(|r| (r.headers.clone(), r.pinned_authority.clone()))
    }) else {
        return send_simple(
            socket,
            "403 Forbidden",
            "text/plain",
            b"unknown stream token",
        )
        .await;
    };
    let range = req_headers.get("range").map(String::as_str);
    let seg_pin = pinned_auth.as_deref().filter(|auth| {
        Url::parse(target_url)
            .ok()
            .and_then(|u| normalized_authority_str(&u))
            .as_deref()
            == Some(*auth)
    });

    let mut resp = match send_upstream_request_pinned(
        state,
        target_url,
        &headers,
        range,
        DEFAULT_MEDIA_UA,
        seg_pin,
    )
    .await
    {
        Ok((r, _)) if r.status().is_success() => r,
        Ok((r, from_pinned)) if from_pinned && is_upstream_ticket_expired(&r) => {
            mark_token_ticket_expired(state, token);
            return send_ticket_expired(socket).await;
        }
        Ok((r, _)) => {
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
    let upstream_content_length = resp.content_length();

    // Bounded peek (up to 64 KiB) so huge fMP4 / BYTERANGE segments stream without OOM!
    let mut peek = Vec::with_capacity(8192);
    let mut eof = false;
    while peek.len() < SEG_PEEK_BYTES {
        match resp.chunk().await {
            Ok(Some(c)) => peek.extend_from_slice(&c),
            Ok(None) => {
                eof = true;
                break;
            }
            Err(e) => return Err(format!("read segment chunk failed: {e}")),
        }
    }

    // Nested master->variant M3U8 playlist? Buffer up to 8 MiB and rewrite recursively!
    if looks_like_m3u8_bytes(&peek) {
        let mut all = peek;
        if !eof {
            while let Ok(Some(c)) = resp.chunk().await {
                if all.len() + c.len() > 8 * 1024 * 1024 {
                    break;
                }
                all.extend_from_slice(&c);
            }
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

    // Strip fake PNG/JPEG/GIF/BMP/WebP/ICO prefix only on non-partial (non-206) responses!
    let strip_offset = if status.as_u16() == 206 {
        0
    } else {
        let cleaned = maybe_strip_fake_image_ts_prefix(&peek);
        peek.len().saturating_sub(cleaned.len())
    };
    let was_stripped = strip_offset > 0;
    let first_slice = &peek[strip_offset..];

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
    let effective_len = if eof {
        Some(first_slice.len() as u64)
    } else {
        upstream_content_length.map(|cl| cl.saturating_sub(strip_offset as u64))
    };

    let mut hdr = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {out_ct}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n"
    );
    if let Some(cl) = effective_len {
        hdr.push_str(&format!("Content-Length: {cl}\r\n"));
    }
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

    if head_only {
        return Ok(());
    }
    if !first_slice.is_empty() {
        socket
            .write_all(first_slice)
            .await
            .map_err(|e| format!("write seg first chunk failed: {e}"))?;
    }
    if !eof {
        while let Ok(Some(chunk)) = resp.chunk().await {
            if socket.write_all(&chunk).await.is_err() {
                break;
            }
        }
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

    let existing_ring = {
        state
            .live_hls
            .lock()
            .await
            .get(token)
            .map(|s| Arc::clone(&s.ring))
    };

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

    let ring = ensure_live_hls_session_with_initial(state, token, reg, None).await;
    {
        let mut guard = ring.lock().await;
        guard.last_access = Instant::now();
    }

    if item == "index.m3u8" {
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
        // Fixed RFC 8216 TARGETDURATION so AVPlayer never stalls on dynamic target duration changes!
        let mut playlist = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{LIVE_HLS_TARGET_DURATION}\n#EXT-X-MEDIA-SEQUENCE:{media_seq}\n"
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

/// Stateful 188-byte MPEG-TS packet analyzer for keyframe-aligned Live HLS repackaging:
/// caches latest PAT (`PID 0x0000`) and PMT packets, detects Random Access Indicator (RAI) /
/// H.264/HEVC IDR keyframe packet boundaries, and prepends PAT+PMT to every emitted segment!
struct TsSegmenter {
    pat_packet: Option<[u8; 188]>,
    pmt_pid: Option<u16>,
    pmt_packet: Option<[u8; 188]>,
    current_seg: Vec<u8>,
    seg_started: Instant,
}

impl TsSegmenter {
    fn new() -> Self {
        Self {
            pat_packet: None,
            pmt_pid: None,
            pmt_packet: None,
            current_seg: Vec::with_capacity(LIVE_HLS_SOFT_SEGMENT_BYTES + 32_768),
            seg_started: Instant::now(),
        }
    }

    fn feed_packet(&mut self, pkt: &[u8; 188]) -> Option<(Vec<u8>, f32)> {
        if pkt[0] != 0x47 {
            return None;
        }
        let pusi = (pkt[1] & 0x40) != 0;
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);
        let afc = (pkt[3] >> 4) & 0x03;

        // Track PAT (PID 0x0000) and discover PMT PID
        if pid == 0x0000 {
            self.pat_packet = Some(*pkt);
            if let Some(found_pmt) = parse_pmt_pid_from_pat(pkt) {
                self.pmt_pid = Some(found_pmt);
            }
        } else if Some(pid) == self.pmt_pid {
            self.pmt_packet = Some(*pkt);
        }

        let is_keyframe = is_ts_keyframe_packet(pkt, pusi, afc);
        let elapsed_ms = self.seg_started.elapsed().as_millis() as u64;

        let ready_on_keyframe = is_keyframe
            && self.current_seg.len() >= LIVE_HLS_MIN_SEGMENT_BYTES
            && elapsed_ms >= LIVE_HLS_MIN_SEGMENT_MS;
        let force_cut = self.current_seg.len() >= LIVE_HLS_SOFT_SEGMENT_BYTES
            || (elapsed_ms >= LIVE_HLS_MAX_SEGMENT_MS && self.current_seg.len() >= 188 * 16);

        let emitted = if ready_on_keyframe || force_cut {
            let data = self.take_current_segment();
            let dur = (elapsed_ms as f32 / 1000.0).clamp(1.0, LIVE_HLS_TARGET_DURATION as f32);
            self.seg_started = Instant::now();
            Some((data, dur))
        } else {
            None
        };

        if self.current_seg.is_empty() {
            // Ensure every single emitted HLS segment starts cleanly with PAT + PMT!
            if pid != 0x0000 {
                if let Some(ref pat) = self.pat_packet {
                    self.current_seg.extend_from_slice(pat);
                }
            }
            if Some(pid) != self.pmt_pid {
                if let Some(ref pmt) = self.pmt_packet {
                    self.current_seg.extend_from_slice(pmt);
                }
            }
        }
        self.current_seg.extend_from_slice(pkt);
        emitted
    }

    fn take_current_segment(&mut self) -> Vec<u8> {
        std::mem::replace(
            &mut self.current_seg,
            Vec::with_capacity(LIVE_HLS_SOFT_SEGMENT_BYTES + 32_768),
        )
    }

    fn flush(mut self) -> Option<(Vec<u8>, f32)> {
        if self.current_seg.len() < 188 {
            return None;
        }
        let dur = (self.seg_started.elapsed().as_millis() as f32 / 1000.0)
            .clamp(1.0, LIVE_HLS_TARGET_DURATION as f32);
        Some((self.take_current_segment(), dur))
    }
}

fn parse_pmt_pid_from_pat(pkt: &[u8; 188]) -> Option<u16> {
    let afc = (pkt[3] >> 4) & 0x03;
    let mut off = 4usize;
    if afc == 2 || afc == 0 {
        return None;
    }
    if afc == 3 {
        let afl = pkt[4] as usize;
        off = 5 + afl;
    }
    if off >= 188 {
        return None;
    }
    let pointer = pkt[off] as usize;
    let sec = off + 1 + pointer;
    if sec + 12 >= 188 || pkt[sec] != 0x00 {
        return None;
    }
    let sec_len =
        ((((pkt[sec + 1] & 0x0F) as usize) << 8) | (pkt[sec + 2] as usize)).min(188 - sec - 3);
    let mut i = sec + 8;
    let end = (sec + 3 + sec_len).saturating_sub(4).min(188);
    while i + 4 <= end {
        let prog_num = ((pkt[i] as u16) << 8) | (pkt[i + 1] as u16);
        let pmt_pid = (((pkt[i + 2] & 0x1F) as u16) << 8) | (pkt[i + 3] as u16);
        if prog_num != 0 {
            return Some(pmt_pid);
        }
        i += 4;
    }
    None
}

fn is_ts_keyframe_packet(pkt: &[u8; 188], pusi: bool, afc: u8) -> bool {
    // 1. Check MPEG-TS Adaptation Field Random Access Indicator (RAI, bit 0x40 of flags byte)
    if afc == 2 || afc == 3 {
        let afl = pkt[4] as usize;
        if afl >= 1 && (pkt[5] & 0x40) != 0 {
            return true;
        }
    }
    if !pusi || (afc != 1 && afc != 3) {
        return false;
    }
    // 2. Scan payload for H.264 IDR (NAL type 5) or HEVC IDR/CRA (NAL type 19..=21) start codes
    let payload_off = if afc == 3 { 5 + (pkt[4] as usize) } else { 4 };
    if payload_off + 8 >= 188 {
        return false;
    }
    let payload = &pkt[payload_off..];
    for w in payload.windows(5) {
        if w[0] == 0x00 && w[1] == 0x00 && w[2] == 0x01 {
            let nal_h264 = w[3] & 0x1F;
            let nal_hevc = (w[3] >> 1) & 0x3F;
            if nal_h264 == 5 || (19..=21).contains(&nal_hevc) {
                return true;
            }
        }
    }
    false
}

async fn handle_ffmpeg_remux(
    socket: &mut TcpStream,
    state: &Arc<ProxyState>,
    token: &str,
    start_secs: Option<u64>,
    head_only: bool,
) -> Result<(), String> {
    let reg = {
        let map = state.streams.read().map_err(|_| "streams lock poisoned")?;
        map.get(token).cloned()
    };
    let Some(reg) = reg else {
        return send_simple(socket, "404 Not Found", "text/plain", b"unknown token").await;
    };

    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let _ = (reg, start_secs, head_only);
        return send_simple(
            socket,
            "501 Not Implemented",
            "text/plain",
            b"ffmpeg remux unavailable on mobile",
        )
        .await;
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let Some(ffmpeg_bin) = LocalMediaProxy::find_ffmpeg_binary() else {
            return send_simple(
                socket,
                "503 Service Unavailable",
                "text/plain",
                b"ffmpeg not found",
            )
            .await;
        };

        if head_only {
            let hdr = "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
            socket
                .write_all(hdr.as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }

        // R8-HIG-04 + R8-HIG-05: For pinned paired-bridge streams, NEVER hand the raw upstream URL
        // or repo `hosts`-rewritten URL to FFmpeg! Route FFmpeg through our OWN local pinned
        // `/stream/{token}/media` endpoint so host-bypass, redirect blocking, AND 401 ticket-expiry
        // detection apply identically to FFmpeg compat remux!
        // Credentialed streams must also enter the local proxy. Passing a raw URL and
        // `-headers` to FFmpeg would restore its permissive redirect/TLS behavior and bypass
        // the same-origin checks above. Anonymous streams retain the direct fast path.
        let use_local_pinned_stream =
            reg.pinned_authority.is_some() || has_upstream_credentials(&reg.headers);
        let input_src = if let Some(stripped) = reg.url.strip_prefix("file://") {
            url::Url::parse(&reg.url)
                .ok()
                .and_then(|u| u.to_file_path().ok())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| stripped.to_string())
        } else if use_local_pinned_stream {
            format!("http://127.0.0.1:{}/stream/{token}/media", state.port)
        } else {
            let (rewritten, _) = core_model::hosts::resolve_host_override(&reg.url);
            rewritten
        };

        let mut cmd = tokio::process::Command::new(&ffmpeg_bin);
        cmd.kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .args(["-nostdin", "-hide_banner", "-loglevel", "error"]);

        let is_http = input_src.starts_with("http://") || input_src.starts_with("https://");
        if is_http && !use_local_pinned_stream {
            cmd.args([
                "-reconnect",
                "1",
                "-reconnect_streamed",
                "1",
                "-reconnect_delay_max",
                "3",
            ]);
            let mut hdr_block = String::new();
            let mut has_ua = false;
            for (k, v) in &reg.headers {
                let ck = k.replace(['\r', '\n'], "").trim().to_string();
                let cv = v.replace(['\r', '\n'], "").trim().to_string();
                if ck.is_empty() || cv.is_empty() || ck.eq_ignore_ascii_case("x-bridge-pin") {
                    continue;
                }
                if ck.eq_ignore_ascii_case("user-agent") {
                    has_ua = true;
                }
                hdr_block.push_str(&ck);
                hdr_block.push_str(": ");
                hdr_block.push_str(&cv);
                hdr_block.push_str("\r\n");
            }
            if !has_ua {
                hdr_block.push_str("User-Agent: ");
                hdr_block.push_str(DEFAULT_MEDIA_UA);
                hdr_block.push_str("\r\n");
            }
            if !hdr_block.is_empty() {
                cmd.args(["-headers", &hdr_block]);
            }
        }

        if let Some(ss) = start_secs.filter(|s| *s > 1 && !reg.is_live) {
            cmd.args(["-ss", &ss.to_string()]);
        }

        cmd.args([
            "-i",
            &input_src,
            "-map",
            "0:v:0?",
            "-map",
            "0:a:0?",
            "-sn",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-ac",
            "2",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "pipe:1",
        ]);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn ffmpeg remux failed: {e}"))?;
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            return send_simple(
                socket,
                "500 Internal Server Error",
                "text/plain",
                b"no stdout",
            )
            .await;
        };

        // Read first non-empty chunk before committing 200 OK so broken inputs fail cleanly!
        let mut first_buf = vec![0u8; 32 * 1024];
        let first_n = tokio::time::timeout(Duration::from_secs(12), stdout.read(&mut first_buf))
            .await
            .map_err(|_| "ffmpeg remux startup timeout".to_string())
            .and_then(|r| r.map_err(|e| e.to_string()))?;
        if first_n == 0 {
            let _ = child.kill().await;
            return send_simple(
                socket,
                "502 Bad Gateway",
                "text/plain",
                b"ffmpeg remux produced empty output",
            )
            .await;
        }

        let resp_hdr = "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
        socket
            .write_all(resp_hdr.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        write_http_chunk(socket, &first_buf[..first_n]).await?;

        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if write_http_chunk(socket, &buf[..n]).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
        let _ = child.kill().await;
        Ok(())
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
async fn write_http_chunk(socket: &mut TcpStream, data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    let prefix = format!("{:x}\r\n", data.len());
    socket
        .write_all(prefix.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    socket.write_all(data).await.map_err(|e| e.to_string())?;
    socket.write_all(b"\r\n").await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn ensure_live_hls_session_with_initial(
    state: &Arc<ProxyState>,
    token: &str,
    reg: RegisteredStream,
    initial_upstream: Option<(reqwest::Response, Vec<u8>)>,
) -> Arc<AsyncMutex<LiveHlsRing>> {
    let mut sessions = state.live_hls.lock().await;
    if let Some(existing) = sessions.get(token) {
        let is_closed = existing.ring.lock().await.closed;
        if !is_closed {
            return Arc::clone(&existing.ring);
        }
        if let Some(old) = sessions.remove(token) {
            old.handle.abort();
        }
    }

    // True LRU eviction: evict the session with the oldest `last_access` and `.abort()` its task!
    while sessions.len() >= MAX_LIVE_HLS_SESSIONS {
        let mut oldest_key: Option<String> = None;
        let mut oldest_time = Instant::now();
        for (k, sess) in sessions.iter() {
            let acc = sess.ring.lock().await.last_access;
            if oldest_key.is_none() || acc < oldest_time {
                oldest_time = acc;
                oldest_key = Some(k.clone());
            }
        }
        if let Some(k) = oldest_key {
            if let Some(evicted) = sessions.remove(&k) {
                evicted.handle.abort();
            }
        } else {
            break;
        }
    }

    let ring = Arc::new(AsyncMutex::new(LiveHlsRing::new()));
    let bg_state = Arc::clone(state);
    let bg_ring = Arc::clone(&ring);
    let bg_token = token.to_string();

    let handle = tokio::spawn(async move {
        let (mut resp, mut pending) = match initial_upstream {
            Some((r, seed)) => (r, seed),
            None => {
                // R8-HIG-04 + R8-HIG-05: Preserve `pinned_authority` when rebuilding a Live TS session!
                match send_upstream_request_pinned(
                    &bg_state,
                    &reg.url,
                    &reg.headers,
                    None,
                    DEFAULT_MEDIA_UA,
                    reg.pinned_authority.as_deref(),
                )
                .await
                {
                    Ok((r, _)) if r.status().is_success() => (r, Vec::with_capacity(65_536)),
                    Ok((r, from_pinned)) if from_pinned && is_upstream_ticket_expired(&r) => {
                        mark_token_ticket_expired(&bg_state, &bg_token);
                        bg_ring.lock().await.closed = true;
                        return;
                    }
                    _ => {
                        bg_ring.lock().await.closed = true;
                        return;
                    }
                }
            }
        };

        let mut segmenter = TsSegmenter::new();

        // Drain any initial seeded bytes first
        drain_pending_ts(&mut pending, &mut segmenter, &bg_ring).await;

        while let Ok(Some(chunk)) = resp.chunk().await {
            {
                let guard = bg_ring.lock().await;
                if guard.last_access.elapsed() > Duration::from_secs(LIVE_HLS_IDLE_SECS) {
                    break;
                }
            }
            pending.extend_from_slice(&chunk);
            drain_pending_ts(&mut pending, &mut segmenter, &bg_ring).await;
        }

        if let Some((seg, dur)) = segmenter.flush() {
            bg_ring.lock().await.push_segment(seg, dur);
        }
        bg_ring.lock().await.closed = true;
    });

    sessions.insert(
        token.to_string(),
        LiveHlsSession {
            ring: Arc::clone(&ring),
            handle,
        },
    );
    ring
}

async fn drain_pending_ts(
    pending: &mut Vec<u8>,
    segmenter: &mut TsSegmenter,
    ring: &Arc<AsyncMutex<LiveHlsRing>>,
) {
    if !pending.is_empty() && pending[0] != 0x47 {
        if let Some(sync_pos) = find_ts_sync_offset(pending) {
            pending.drain(..sync_pos);
        } else if pending.len() > 65_536 {
            pending.clear();
            return;
        }
    }
    let aligned_pkts = pending.len() / 188;
    if aligned_pkts == 0 {
        return;
    }
    let consume_bytes = aligned_pkts * 188;
    let drained: Vec<u8> = pending.drain(..consume_bytes).collect();
    for pkt in drained.as_chunks::<188>().0 {
        if let Some((seg, dur)) = segmenter.feed_packet(pkt) {
            ring.lock().await.push_segment(seg, dur);
        }
    }
}

fn looks_like_m3u8_bytes(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(sample);
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    trimmed.starts_with("#EXTM3U")
}

/// Rewrites all segment URLs, sub-playlist URLs, `#EXT-X-KEY`, and `#EXT-X-MAP` URIs inside
/// an HLS `.m3u8` manifest to route through `/seg/{token}/<hint>?u=<b64>` (preserving extension
/// hints for `AVPlayer` while skipping `data:` and `skd://` URIs).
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
        let hint = infer_seg_hint_filename(&abs);
        let enc = URL_SAFE_NO_PAD.encode(abs.as_bytes());
        out.push_str(&format!(
            "http://127.0.0.1:{port}/seg/{token}/{hint}?u={enc}\n"
        ));
    }
    out
}

fn infer_seg_hint_filename(abs_url: &str) -> &'static str {
    let path = abs_url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        "variant.m3u8"
    } else if path.ends_with(".m4s") {
        "chunk.m4s"
    } else if path.ends_with(".mp4") {
        "init.mp4"
    } else if path.ends_with(".key") {
        "stream.key"
    } else {
        "segment.ts"
    }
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
        let lower_u = orig_uri.trim().to_ascii_lowercase();
        // Never proxy inline `data:` keys or FairPlay `skd://` DRM URIs!
        if lower_u.starts_with("data:") || lower_u.starts_with("skd://") {
            result.push_str(orig_uri);
            result.push('"');
        } else {
            let abs = resolve_uri(base, orig_uri);
            let hint = infer_seg_hint_filename(&abs);
            let enc = URL_SAFE_NO_PAD.encode(abs.as_bytes());
            result.push_str(&format!(
                "http://127.0.0.1:{port}/seg/{token}/{hint}?u={enc}\""
            ));
        }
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

/// Strips fake PNG / JPEG / GIF / BMP / WebP / ICO or garbage header prefixes prepended
/// to disguised MPEG-TS segments (common on Chinese TVBox VOD CDNs).
pub fn maybe_strip_fake_image_ts_prefix(bytes: &[u8]) -> &[u8] {
    if bytes.len() < 188 * 2 {
        return bytes;
    }
    if bytes[0] == 0x47 && bytes[188] == 0x47 {
        return bytes;
    }
    // Never strip valid non-TS media containers (MP4 ftyp, MKV/WebM EBML, FLV, Ogg, HLS)
    if bytes.len() >= 8 && &bytes[4..8] == b"ftyp"
        || bytes.starts_with(b"\x1A\x45\xDF\xA3")
        || bytes.starts_with(b"FLV")
        || bytes.starts_with(b"OggS")
        || looks_like_m3u8_bytes(bytes)
    {
        return bytes;
    }
    let looks_disguised = bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xFF\xD8\xFF")
        || bytes.starts_with(b"GIF8")
        || bytes.starts_with(b"BM")
        || (bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"\x00\x00\x01\x00");
    if looks_disguised {
        if let Some(off) = find_ts_sync_offset(bytes) {
            return &bytes[off..];
        }
        return bytes;
    }
    // Also detect arbitrary short garbage prefixes (<= 4 KiB) followed by a strict triple-0x47 TS sync!
    let quick_limit = bytes.len().min(4096 + 377);
    if quick_limit >= 377 {
        let max_i = (quick_limit - 377).min(4096);
        if let Some(off) = (1..=max_i)
            .find(|&i| bytes[i] == 0x47 && bytes[i + 188] == 0x47 && bytes[i + 376] == 0x47)
        {
            return &bytes[off..];
        }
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

fn guess_media_content_type_from_magic(url: &str, magic: &[u8]) -> &'static str {
    if magic.len() >= 8 && &magic[4..8] == b"ftyp" {
        return "video/mp4";
    }
    if magic.starts_with(b"\x1A\x45\xDF\xA3") {
        return "video/x-matroska";
    }
    if magic.starts_with(b"FLV") {
        return "video/x-flv";
    }
    if magic.len() >= 189 && magic[0] == 0x47 && magic[188] == 0x47 {
        return "video/mp2t";
    }
    guess_media_content_type(url)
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
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {content_length}\r\nConnection: close\r\n"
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

        // Also verify WebP disguised prefix stripping!
        let mut webp_disguised = b"RIFF\x24\x00\x00\x00WEBPVP8 ".to_vec();
        webp_disguised.extend_from_slice(&ts);
        let cleaned_webp = maybe_strip_fake_image_ts_prefix(&webp_disguised);
        assert_eq!(cleaned_webp, ts.as_slice());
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
                        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:4.0,\nseg0.png\n#EXT-X-ENDLIST\n";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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
        assert!(m3u8_text.contains(&format!("http://127.0.0.1:{}/seg/", proxy.port())));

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
        assert!(live_m3u8.contains("#EXT-X-TARGETDURATION:6"));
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

    #[tokio::test]
    async fn avplayer_range_0_1_probe_on_extensionless_hls_and_mp4_works_cleanly() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let has_range = req.to_ascii_lowercase().contains("range: bytes=0-511");

                    if path == "/cdn/play_hls" {
                        let body = b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXTINF:4.0,\nchunk.ts\n#EXT-X-ENDLIST\n";
                        if has_range {
                            let slice = &body[..body.len().min(512)];
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                slice.len() - 1,
                                body.len(),
                                slice.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                            let _ = stream.write_all(slice).await;
                        } else {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                            let _ = stream.write_all(body).await;
                        }
                    } else if path == "/cdn/play_mp4" {
                        let mut mp4 = vec![0u8; 1024];
                        mp4[0..8].copy_from_slice(b"\x00\x00\x00\x18ftyp");
                        let slice = &mp4[0..512];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-511/1024\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(slice).await;
                    }
                });
            }
        });

        let proxy = LocalMediaProxy::start().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Extensionless HLS probed by AVPlayer with `Range: bytes=0-1` -> MUST return rewritten 200 M3U8!
        let hls_url = proxy.register_stream(
            &format!("http://{up_addr}/cdn/play_hls"),
            HashMap::new(),
            false,
        );
        assert!(hls_url.ends_with("/media"));
        let r_hls = client
            .get(&hls_url)
            .header("Range", "bytes=0-1")
            .send()
            .await
            .unwrap();
        assert_eq!(r_hls.status(), 200);
        assert_eq!(
            r_hls
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            "application/vnd.apple.mpegurl"
        );
        let text = r_hls.text().await.unwrap();
        assert!(text.starts_with("#EXTM3U"));
        assert!(text.contains("/seg/"));

        // 2. Extensionless MP4 probed by AVPlayer with `Range: bytes=0-1` -> MUST return exact 2-byte 206!
        let mp4_url = proxy.register_stream(
            &format!("http://{up_addr}/cdn/play_mp4"),
            HashMap::new(),
            false,
        );
        let r_mp4 = client
            .get(&mp4_url)
            .header("Range", "bytes=0-1")
            .send()
            .await
            .unwrap();
        assert_eq!(r_mp4.status(), 206);
        assert_eq!(
            r_mp4
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .unwrap()
                .to_str()
                .unwrap(),
            "bytes 0-1/1024"
        );
        let bytes = r_mp4.bytes().await.unwrap();
        assert_eq!(bytes.as_ref(), b"\x00\x00");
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

    #[tokio::test]
    async fn proxy_blocks_cross_origin_cookie_theft_and_unregistered_ssrf() {
        let proxy = LocalMediaProxy::start().await.unwrap();
        proxy.set_cloud_credentials("__pus=secret123", "", "", "", "");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let bad_file = client
            .get(format!("{}/file/tokenm.json", proxy.base_url()))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_file.status(), 403);

        let ok_file = client
            .get(format!("{}/file/tokenm.json", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_file.status(), 200);
        assert!(ok_file
            .headers()
            .get("access-control-allow-origin")
            .is_none());

        let enc_ssrf = URL_SAFE_NO_PAD.encode(b"http://169.254.169.254/latest/meta-data/");
        let ssrf_img = client
            .get(format!("{}/img?u={enc_ssrf}", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(ssrf_img.status(), 403);

        let ssrf_seg = client
            .get(format!(
                "{}/seg?token=fake999&u={enc_ssrf}",
                proxy.base_url()
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ssrf_seg.status(), 403);

        // Even with a valid registered stream token, /seg and /img must block self-proxy requests
        // (including localhost and IPv6 loopback aliases) to prevent exfiltrating /file/*.
        let valid_stream =
            proxy.register_stream("https://example.com/live.m3u8", HashMap::new(), false);
        let valid_token = LocalMediaProxy::token_for_proxy_url(&valid_stream).unwrap();
        for self_target in [
            format!("http://127.0.0.1:{}/file/tokenm.json", proxy.port()),
            format!("http://localhost:{}/file/tokenm.json", proxy.port()),
            format!("http://[::1]:{}/file/tokenm.json", proxy.port()),
        ] {
            let enc_self = URL_SAFE_NO_PAD.encode(self_target.as_bytes());
            let self_seg = client
                .get(format!(
                    "{}/seg/{valid_token}/segment.ts?u={enc_self}",
                    proxy.base_url()
                ))
                .send()
                .await
                .unwrap();
            assert_eq!(self_seg.status(), 403, "expected 403 for {self_target}");
            assert_eq!(proxy.image_proxy_url(&self_target, None), self_target);
        }
    }

    #[test]
    fn remux_url_rewrites_stream_and_live_hls_without_double_wrapping() {
        assert_eq!(
            LocalMediaProxy::remux_url_for("http://127.0.0.1:41234/stream/s7/video.mkv", None)
                .as_deref(),
            Some("http://127.0.0.1:41234/remux/s7/stream.mp4")
        );
        assert_eq!(
            LocalMediaProxy::remux_url_for("http://127.0.0.1:41234/stream/s7/video.mkv", Some(42))
                .as_deref(),
            Some("http://127.0.0.1:41234/remux/s7/stream.mp4?ss=42")
        );
        assert_eq!(
            LocalMediaProxy::remux_url_for("http://127.0.0.1:41234/live-hls/s9/index.m3u8", None)
                .as_deref(),
            Some("http://127.0.0.1:41234/remux/s9/stream.mp4")
        );
        assert!(
            LocalMediaProxy::remux_url_for("http://127.0.0.1:41234/remux/s7/stream.mp4", None)
                .is_none()
        );
        assert!(LocalMediaProxy::remux_url_for("https://example.com/a.mkv", None).is_none());
    }

    #[tokio::test]
    async fn remux_endpoint_streams_valid_fmp4_when_ffmpeg_available() {
        let proxy = LocalMediaProxy::start().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let not_found = client
            .get(format!("{}/remux/missing/stream.mp4", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(not_found.status(), 404);

        let Some(ffmpeg_bin) = LocalMediaProxy::find_ffmpeg_binary() else {
            return;
        };

        let tmp_mkv =
            std::env::temp_dir().join(format!("dragonfly_remux_test_{}.mkv", std::process::id()));
        let generated = std::process::Command::new(&ffmpeg_bin)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x64:d=0.4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.4",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "ac3",
                tmp_mkv.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            generated.status.success(),
            "failed generating synthetic ac3 mkv"
        );

        let remux_url = proxy.register_remux_stream(
            &format!("file://{}", tmp_mkv.display()),
            HashMap::new(),
            false,
            None,
        );
        let head = client.head(&remux_url).send().await.unwrap();
        assert_eq!(head.status(), 200);

        let resp = client.get(&remux_url).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = resp.bytes().await.unwrap();
        let _ = std::fs::remove_file(&tmp_mkv);
        assert!(
            body.len() > 64 && body.windows(4).any(|w| w == b"ftyp"),
            "expected valid fragmented MP4 stream starting with ftyp, got {} bytes",
            body.len()
        );
    }

    #[tokio::test]
    async fn netdisk_multithread_range_proxy_assembles_exact_bytes_and_supports_seek() {
        assert!(is_netdisk_acceleratable_url(
            "https://dl-pc-zb.quark.cn/download/video.mkv?auth=1"
        ));
        assert!(is_netdisk_acceleratable_url(
            "https://bj29.cn-beijing.data.alipan.com/video.mp4"
        ));
        assert!(!is_netdisk_acceleratable_url(
            "https://cdn.example.com/hls/index.m3u8"
        ));

        // Build a deterministic 2.4 MiB payload with MP4 magic prefix so total >= 2 MiB triggers MT path
        let total = 2_500_000usize;
        let mut payload = vec![0u8; total];
        payload[4..8].copy_from_slice(b"ftyp");
        for (i, b) in payload.iter_mut().enumerate().skip(8) {
            *b = ((i * 31 + 7) & 0xFF) as u8;
        }
        let payload = Arc::new(payload);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_port = listener.local_addr().unwrap().port();
        let data_srv = Arc::clone(&payload);
        let range_hits = Arc::new(AtomicU64::new(0));
        let range_hits_srv = Arc::clone(&range_hits);

        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let data = Arc::clone(&data_srv);
                let hits = Arc::clone(&range_hits_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let range_line = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()));
                    if let Some((start, end_opt)) = parse_client_byte_range(range_line.as_deref()) {
                        hits.fetch_add(1, Ordering::Relaxed);
                        let st = (start as usize).min(data.len().saturating_sub(1));
                        let en = end_opt
                            .map(|e| (e as usize).min(data.len() - 1))
                            .unwrap_or(data.len() - 1);
                        let slice = &data[st..=en];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {st}-{en}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(),
                            slice.len()
                        );
                        let _ = s.write_all(hdr.as_bytes()).await;
                        let _ = s.write_all(slice).await;
                    }
                });
            }
        });

        let proxy = LocalMediaProxy::start().await.unwrap();
        let proxy_url = proxy.register_stream(
            &format!("http://127.0.0.1:{origin_port}/video.mp4?mt=1"),
            HashMap::new(),
            false,
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let full = client
            .get(&proxy_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(full.len(), payload.len());
        assert_eq!(full.as_ref(), payload.as_slice());
        assert!(
            range_hits.load(Ordering::Relaxed) >= 3,
            "expected multi-chunk range requests, got {}",
            range_hits.load(Ordering::Relaxed)
        );

        // Seek into middle of stream
        let seek_resp = client
            .get(&proxy_url)
            .header("Range", "bytes=1200000-1899999")
            .send()
            .await
            .unwrap();
        assert_eq!(seek_resp.status(), 206);
        let slice = seek_resp.bytes().await.unwrap();
        assert_eq!(slice.as_ref(), &payload[1_200_000..=1_899_999]);
    }

    #[tokio::test]
    async fn register_stream_detects_query_hls_proxy_urls_as_m3u8() {
        let proxy = LocalMediaProxy::start().await.unwrap();

        let javahost_m3u8 = proxy.register_stream(
            "http://127.0.0.1:9978/proxy?do=m3u8&url=https%3A%2F%2Fcdn.example.com%2Fstream%2F123",
            HashMap::new(),
            false,
        );
        assert!(
            javahost_m3u8.ends_with("/playlist.m3u8"),
            "JavaHost do=m3u8 proxy URL must end with /playlist.m3u8 for iOS AVPlayer, got {javahost_m3u8}"
        );

        let encoded_dot_m3u8 = proxy.register_stream(
            "https://proxy.example.com/play?src=https%3A%2F%2Fcdn.example.com%2Fmaster%2Em3u8",
            HashMap::new(),
            false,
        );
        assert!(
            encoded_dot_m3u8.ends_with("/playlist.m3u8"),
            "percent-encoded %2Em3u8 query URL must end with /playlist.m3u8, got {encoded_dot_m3u8}"
        );

        let mixed_case_query = proxy.register_stream(
            "http://127.0.0.1:9978/proxy?DO=M3U8&src=https%3A%2F%2Fcdn.example.com%2Fstream%2Fabc",
            HashMap::new(),
            false,
        );
        assert!(
            mixed_case_query.ends_with("/playlist.m3u8"),
            "mixed-case DO=M3U8 query must end with /playlist.m3u8, got {mixed_case_query}"
        );

        let literal_dot_m3u8 = proxy.register_stream(
            "https://proxy.example.com/play?src=https%3A%2F%2Fcdn.example.com%2Fmaster.m3u8",
            HashMap::new(),
            false,
        );
        assert!(
            literal_dot_m3u8.ends_with("/playlist.m3u8"),
            "query-encoded .m3u8 URL must end with /playlist.m3u8, got {literal_dot_m3u8}"
        );

        for (raw_url, expected_suffix) in [
            (
                "https://cdn.example.com/movie.mp4?ref=m3u8&do=m3u8",
                "/video.mp4",
            ),
            ("https://cdn.example.com/movie.mkv?type=m3u8", "/video.mkv"),
            (
                "https://cdn.example.com/movie.flv?src=master%2em3u8",
                "/video.flv",
            ),
        ] {
            let direct = proxy.register_stream(raw_url, HashMap::new(), false);
            assert!(
                direct.ends_with(expected_suffix),
                "explicit media path {raw_url} must end with {expected_suffix}, got {direct}"
            );
        }
    }

    #[test]
    fn strict_content_range_parser_rejects_shifted_and_malformed_headers() {
        assert_eq!(
            parse_content_range_strict("bytes 0-524287/4194304"),
            Some((0, 524287, 4_194_304))
        );
        assert_eq!(
            parse_content_range_strict("BYTES 100-199/1000"),
            Some((100, 199, 1000))
        );
        assert_eq!(parse_content_range_strict("bytes */1000"), None);
        assert_eq!(parse_content_range_strict("bytes 0-100/*"), None);
        assert_eq!(parse_content_range_strict("bytes 200-100/1000"), None);
        assert_eq!(parse_content_range_strict("bytes 0-1000/1000"), None);
        assert_eq!(parse_content_range_strict("items 0-10/100"), None);
    }

    #[tokio::test]
    async fn multithread_proxy_rejects_ignored_shifted_and_short_ranges_without_corrupting() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn spawn_mock_range_upstream(mode: &'static str, total_size: usize) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let req_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let payload: Arc<Vec<u8>> =
                Arc::new((0..total_size).map(|i| (i % 251) as u8).collect());

            tokio::spawn(async move {
                loop {
                    let Ok((mut s, _)) = listener.accept().await else {
                        break;
                    };
                    let idx = req_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let data = Arc::clone(&payload);
                    tokio::spawn(async move {
                        let mut req_buf = vec![0u8; 4096];
                        let n = s.read(&mut req_buf).await.unwrap_or(0);
                        let req_str = String::from_utf8_lossy(&req_buf[..n]);
                        let range_line = req_str
                            .lines()
                            .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                            .and_then(|l| l.split_once(':'))
                            .map(|(_, v)| v.trim().to_string());
                        let (start, end) = match parse_client_byte_range(range_line.as_deref()) {
                            Some((st, Some(en))) => {
                                (st as usize, (en as usize).min(total_size - 1))
                            }
                            Some((st, None)) => (st as usize, total_size - 1),
                            None => (0, total_size - 1),
                        };

                        if mode == "probe_shifted" && idx == 0 {
                            // Shifted Content-Range on probe -> accelerator must fall back cleanly to single-stream!
                            let body = &data[start..=end];
                            let shifted_start = start + 1;
                            let shifted_end = (end + 1).min(total_size - 1);
                            let h = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes {shifted_start}-{shifted_end}/{total_size}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = s.write_all(h.as_bytes()).await;
                            let _ = s.write_all(body).await;
                            return;
                        }
                        if mode == "chunk2_ignores_range_200" && idx >= 1 {
                            // Upstream ignores Range on chunk 2 and returns 200 OK with full file!
                            let h = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {total_size}\r\nConnection: close\r\n\r\n"
                            );
                            let _ = s.write_all(h.as_bytes()).await;
                            let _ = s.write_all(&data).await;
                            return;
                        }
                        if mode == "chunk2_short_body" && idx >= 1 {
                            // Upstream claims 206 with valid range but truncates the body early!
                            let body = &data[start..=end];
                            let short_len = body.len() / 2;
                            let h = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes {start}-{end}/{total_size}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = s.write_all(h.as_bytes()).await;
                            let _ = s.write_all(&body[..short_len]).await;
                            return;
                        }

                        // Normal valid 206 / 200 response
                        let body = &data[start..=end];
                        let h = if range_line.is_some() {
                            format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes {start}-{end}/{total_size}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                        };
                        let _ = s.write_all(h.as_bytes()).await;
                        let _ = s.write_all(body).await;
                    });
                }
            });
            format!("http://127.0.0.1:{port}/video.mp4?mt=1")
        }

        let total = 2 * 1024 * 1024 + 4096; // > 2 MiB so multithread accelerator engages
        let proxy = LocalMediaProxy::start().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Shifted probe Content-Range falls back BEFORE committing headers -> full valid body!
        let u_shifted = spawn_mock_range_upstream("probe_shifted", total).await;
        let reg_shifted = proxy.register_stream(&u_shifted, HashMap::new(), false);
        let resp = client.get(&reg_shifted).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        let body = resp.bytes().await.unwrap();
        assert_eq!(body.len(), total);

        // 2. Chunk 2 returns HTTP 200 (ignoring Range) -> MUST abort without splicing full file at offset 512 KiB!
        let u_200 = spawn_mock_range_upstream("chunk2_ignores_range_200", total).await;
        let reg_200 = proxy.register_stream(&u_200, HashMap::new(), false);
        let resp_200 = client.get(&reg_200).send().await.unwrap();
        let err_or_short = resp_200.bytes().await;
        match err_or_short {
            Err(_) => {} // Connection cleanly aborted before corrupting stream
            Ok(b) => assert!(
                b.len() < total,
                "must NOT splice full 200 OK body into chunk 2 (got {} bytes)",
                b.len()
            ),
        }

        // 3. Chunk 2 returns truncated short body -> MUST abort without delivering short/corrupted slice!
        let u_short = spawn_mock_range_upstream("chunk2_short_body", total).await;
        let reg_short = proxy.register_stream(&u_short, HashMap::new(), false);
        let resp_short = client.get(&reg_short).send().await.unwrap();
        match resp_short.bytes().await {
            Err(_) => {}
            Ok(b) => assert!(
                b.len() < total,
                "must NOT deliver truncated chunk 2 as complete stream (got {} bytes)",
                b.len()
            ),
        }
    }

    #[tokio::test]
    async fn r5_hig_01_local_media_proxy_strips_bridge_pin_from_upstream_media_requests() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        let leaked_pin = Arc::new(AtomicBool::new(false));
        let saw_referer = Arc::new(AtomicBool::new(false));
        let leaked_c = Arc::clone(&leaked_pin);
        let ref_c = Arc::clone(&saw_referer);

        let srv = tokio::spawn(async move {
            if let Ok((mut s, _)) = upstream.accept().await {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if req.contains("x-bridge-pin") {
                    leaked_c.store(true, Ordering::Release);
                }
                if req.contains("referer: https://media.example/") {
                    ref_c.store(true, Ordering::Release);
                }
                let body = b"ok-video-bytes";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
                let _ = s.write_all(body).await;
            }
        });

        let proxy = LocalMediaProxy::start().await.unwrap();
        let mut headers = HashMap::new();
        headers.insert("X-Bridge-Pin".to_string(), "never-leak".to_string());
        headers.insert("Referer".to_string(), "https://media.example/".to_string());
        let proxied = proxy.register_stream(
            &format!("http://127.0.0.1:{up_port}/movie.mp4"),
            headers,
            false,
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let resp = client.get(&proxied).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        let _ = resp.bytes().await.unwrap();
        srv.await.unwrap();

        assert!(
            !leaked_pin.load(Ordering::Acquire),
            "LocalMediaProxy must NEVER forward X-Bridge-Pin to upstream media hosts"
        );
        assert!(saw_referer.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn r8_hig_04_and_05_paired_bridge_bypasses_hosts_blocks_ticket_redirect_and_surfaces_expiry(
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Spawn 3 local listeners:
        // 1) Paired bridge media endpoint (serves valid bytes, cross-origin ticket redirect, and 401 expired)
        // 2) Hijacked / foreign host (must NEVER receive paired bridge requests or `pt` redirects,
        //    but SHOULD receive ordinary non-bridge CDN requests rewritten by repo `hosts`!)
        let bridge_srv_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bridge_port = bridge_srv_listener.local_addr().unwrap().port();
        let foreign_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let foreign_port = foreign_listener.local_addr().unwrap().port();

        let bridge_hit = Arc::new(AtomicBool::new(false));
        let foreign_saw_ticket = Arc::new(AtomicBool::new(false));
        let foreign_saw_cdn = Arc::new(AtomicBool::new(false));

        let b_hit = Arc::clone(&bridge_hit);
        let bridge_task = tokio::spawn(async move {
            for _ in 0..7 {
                if let Ok((mut s, _)) = bridge_srv_listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    b_hit.store(true, Ordering::Release);
                    if req.contains("case=expired") {
                        let resp = "HTTP/1.1 401 Unauthorized\r\nX-Dragonfly-Ticket-Expired: 1\r\nContent-Type: text/plain\r\nContent-Length: 20\r\nConnection: close\r\n\r\nproxy ticket expired";
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if req.contains("case=hls_206_then_expired") {
                        if req.to_ascii_lowercase().contains("range:") {
                            let body = b"#EXTM3U\n#EXT-X-VERSION:3\n";
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Range: bytes 0-{}/100\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len() - 1,
                                body.len()
                            );
                            let _ = s.write_all(resp.as_bytes()).await;
                            let _ = s.write_all(body).await;
                        } else {
                            let resp = "HTTP/1.1 401 Unauthorized\r\nX-Dragonfly-Ticket-Expired: 1\r\nContent-Type: text/plain\r\nContent-Length: 20\r\nConnection: close\r\n\r\nproxy ticket expired";
                            let _ = s.write_all(resp.as_bytes()).await;
                        }
                    } else if req.contains("case=redirect_ticket") {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{foreign_port}/leak?pt=secret_tok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if req.contains("case=redirect_cdn_spoof_401") {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{foreign_port}/cdn-spoof-401\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if req.contains("case=redirect_cdn_plain_401") {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{foreign_port}/cdn-plain-401\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let body = b"paired-bridge-bytes";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                        let _ = s.write_all(body).await;
                    }
                }
            }
        });

        let f_ticket = Arc::clone(&foreign_saw_ticket);
        let f_cdn = Arc::clone(&foreign_saw_cdn);
        let foreign_task = tokio::spawn(async move {
            for _ in 0..3 {
                if let Ok(Ok((mut s, _))) =
                    tokio::time::timeout(Duration::from_secs(2), foreign_listener.accept()).await
                {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    if req.contains("pt=") {
                        f_ticket.store(true, Ordering::Release);
                    }
                    if req.contains("/cdn-spoof-401") {
                        let resp = "HTTP/1.1 401 Unauthorized\r\nX-Dragonfly-Ticket-Expired: 1\r\nContent-Type: text/plain\r\nContent-Length: 10\r\nConnection: close\r\n\r\nspoofed401";
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if req.contains("/cdn-plain-401") {
                        let resp = "HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain\r\nContent-Length: 8\r\nConnection: close\r\n\r\nplain401";
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        if req.contains("/cdn-video.mp4") {
                            f_cdn.store(true, Ordering::Release);
                        }
                        let body = b"ordinary-cdn-bytes";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                        let _ = s.write_all(body).await;
                    }
                }
            }
        });

        // Register repo hosts overrides: try hijacking `localhost` -> `10.255.255.1` (without
        // interfering with parallel `127.0.0.1` tests!) AND map ordinary `cdn.override.test` -> `127.0.0.1`!
        core_model::hosts::set_host_overrides(&[
            "localhost=10.255.255.1".to_string(),
            "cdn.override.test=127.0.0.1".to_string(),
        ]);

        let proxy = LocalMediaProxy::start().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let pinned_auth = format!("http://localhost:{bridge_port}");

        // 1. Paired bridge media URL MUST bypass `localhost=10.255.255.1` and hit real bridge!
        let proxied_ok = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=valid_tok&case=ok"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_ok = client.get(&proxied_ok).send().await.unwrap();
        assert_eq!(r_ok.status().as_u16(), 200);
        assert_eq!(r_ok.bytes().await.unwrap().as_ref(), b"paired-bridge-bytes");
        assert!(bridge_hit.load(Ordering::Acquire));

        // 2. Cross-authority redirect carrying `pt=` MUST be blocked without contacting foreign host!
        let proxied_redir = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=valid_tok&case=redirect_ticket"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_redir = client.get(&proxied_redir).send().await.unwrap();
        assert_eq!(r_redir.status().as_u16(), 502);

        // 3. R8-HIG-05: Upstream `401 X-Dragonfly-Ticket-Expired: 1` surfaces 401 + broadcasts token!
        let mut exp_rx = proxy.subscribe_ticket_expired();
        let proxied_exp = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=old_tok&case=expired"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_exp = client.get(&proxied_exp).send().await.unwrap();
        assert_eq!(r_exp.status().as_u16(), 401);
        assert_eq!(
            r_exp
                .headers()
                .get("x-dragonfly-ticket-expired")
                .and_then(|v| v.to_str().ok()),
            Some("1")
        );
        let bcast_tok = exp_rx
            .try_recv()
            .expect("broadcast must emit expired token");
        assert_eq!(
            Some(bcast_tok.as_str()),
            LocalMediaProxy::token_for_proxy_url(&proxied_exp)
        );
        assert!(proxy.take_ticket_expired(&proxied_exp));
        assert!(!proxy.take_ticket_expired(&proxied_exp));

        // 3b. R8-HIG-05: HLS 206 probe followed by full manifest re-fetch returning 401 expired MUST
        // surface 401 + broadcast expiry (NEVER fall back to truncated 206 manifest bytes)!
        let proxied_hls_exp = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=old_tok&case=hls_206_then_expired"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_hls_exp = client
            .get(&proxied_hls_exp)
            .header("Range", "bytes=0-1")
            .send()
            .await
            .unwrap();
        assert_eq!(r_hls_exp.status().as_u16(), 401);
        assert!(proxy.take_ticket_expired(&proxied_hls_exp));
        let _ = exp_rx.try_recv();

        // 3c. R8-HIG-04: register_remux_stream_with_bridge retains pinned_authority!
        let remux_u = proxy.register_remux_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=valid_tok&case=ok"),
            HashMap::new(),
            false,
            Some(10),
            Some(pinned_auth.clone()),
        );
        let remux_tok = LocalMediaProxy::token_for_proxy_url(&remux_u).unwrap();
        assert_eq!(
            proxy
                .state
                .streams
                .read()
                .unwrap()
                .get(remux_tok)
                .and_then(|r| r.pinned_authority.as_deref()),
            Some(pinned_auth.as_str())
        );

        // 3d. R8-HIG-05: Paired bridge 302-redirecting (without `pt`) to a foreign CDN returning
        // EITHER a spoofed `401 X-Dragonfly-Ticket-Expired: 1` OR plain `401` MUST NOT mark or
        // broadcast paired-bridge ticket expiration!
        let proxied_spoof = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=valid_tok&case=redirect_cdn_spoof_401"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_spoof = client.get(&proxied_spoof).send().await.unwrap();
        assert_eq!(r_spoof.status().as_u16(), 502);
        assert!(
            !proxy.take_ticket_expired(&proxied_spoof),
            "R8-HIG-05: foreign CDN spoofed 401 header MUST NOT mark paired bridge ticket expired"
        );
        assert!(
            exp_rx.try_recv().is_err(),
            "R8-HIG-05: foreign CDN spoofed 401 MUST NOT broadcast ticket expiry"
        );

        let proxied_plain401 = proxy.register_stream_with_bridge(
            &format!("{pinned_auth}/proxy?do=quark&pt=valid_tok&case=redirect_cdn_plain_401"),
            HashMap::new(),
            false,
            Some(pinned_auth.clone()),
        );
        let r_plain401 = client.get(&proxied_plain401).send().await.unwrap();
        assert_eq!(r_plain401.status().as_u16(), 502);
        assert!(!proxy.take_ticket_expired(&proxied_plain401));
        assert!(exp_rx.try_recv().is_err());

        // 4. Ordinary non-bridge CDN stream STILL honors repo `hosts` override (`cdn.override.test` -> `127.0.0.1`)!
        let proxied_cdn = proxy.register_stream(
            &format!("http://cdn.override.test:{foreign_port}/cdn-video.mp4"),
            HashMap::new(),
            false,
        );
        let r_cdn = client.get(&proxied_cdn).send().await.unwrap();
        assert_eq!(r_cdn.status().as_u16(), 200);
        assert_eq!(r_cdn.bytes().await.unwrap().as_ref(), b"ordinary-cdn-bytes");

        core_model::hosts::set_host_overrides(&[]);
        let _ = bridge_task.await;
        let _ = foreign_task.await;
        assert!(
            !foreign_saw_ticket.load(Ordering::Acquire),
            "R8-HIG-04: foreign host must NEVER receive redirected playback ticket"
        );
        assert!(
            foreign_saw_cdn.load(Ordering::Acquire),
            "R8-HIG-04: ordinary non-bridge CDN must continue honoring repo hosts override"
        );
    }
}
