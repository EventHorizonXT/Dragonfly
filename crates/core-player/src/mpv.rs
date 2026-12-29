//! Dynamic `libmpv` desktop backend (macOS / Windows / Linux) via stable C ABI,
//! with real `mpv_wait_event` lifecycle draining, per-load HTTP header reset,
//! deferred subtitle loading on `MPV_EVENT_FILE_LOADED`, optional native `wid` embedding,
//! plus a deterministic headless fallback backend for CI and headless UI tests.

use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_model::{AppError, PlayableStream, SubtitleTrack};
use libloading::Library;
use tracing::{debug, info, warn};

use crate::{PlayerBackend, PlayerState};

#[repr(C)]
struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
}

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_START_FILE: c_int = 6;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_END_FILE_REASON_EOF: c_int = 0;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(ctx: *mut MpvHandle) -> c_int;
type FnMpvSetOptionString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvGetPropertyString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char) -> *mut c_char;
type FnMpvCommand = unsafe extern "C" fn(ctx: *mut MpvHandle, args: *const *const c_char) -> c_int;
type FnMpvWaitEvent =
    unsafe extern "C" fn(ctx: *mut MpvHandle, timeout: c_double) -> *const MpvEvent;
type FnMpvFree = unsafe extern "C" fn(data: *mut c_void);
type FnMpvTerminateDestroy = unsafe extern "C" fn(ctx: *mut MpvHandle);
type FnMpvErrorString = unsafe extern "C" fn(error: c_int) -> *const c_char;

struct MpvApi {
    _lib: Library,
    create: FnMpvCreate,
    initialize: FnMpvInitialize,
    set_option_string: FnMpvSetOptionString,
    set_property_string: FnMpvSetPropertyString,
    get_property_string: FnMpvGetPropertyString,
    command: FnMpvCommand,
    wait_event: Option<FnMpvWaitEvent>,
    free: FnMpvFree,
    terminate_destroy: FnMpvTerminateDestroy,
    error_string: FnMpvErrorString,
}

impl MpvApi {
    fn load() -> Result<(Self, String), AppError> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("OMNIBOX_LIBMPV_PATH") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }

        // Check bundled library alongside executable first!
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let _ = dir;
                #[cfg(target_os = "macos")]
                {
                    candidates.push(dir.join("../Frameworks/libmpv.2.dylib"));
                    candidates.push(dir.join("libmpv.2.dylib"));
                }
                #[cfg(target_os = "windows")]
                {
                    candidates.push(dir.join("libmpv-2.dll"));
                    candidates.push(dir.join("mpv-2.dll"));
                }
                #[cfg(target_os = "linux")]
                {
                    candidates.push(dir.join("libmpv.so.2"));
                    candidates.push(dir.join("lib/libmpv.so.2"));
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            candidates.extend([
                PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"),
                PathBuf::from("/opt/homebrew/lib/libmpv.dylib"),
                PathBuf::from("/usr/local/lib/libmpv.2.dylib"),
                PathBuf::from("/usr/local/lib/libmpv.dylib"),
                PathBuf::from("libmpv.2.dylib"),
                PathBuf::from("libmpv.dylib"),
            ]);
        }
        #[cfg(target_os = "linux")]
        {
            candidates.extend([
                PathBuf::from("libmpv.so.2"),
                PathBuf::from("libmpv.so.1"),
                PathBuf::from("libmpv.so"),
            ]);
        }
        #[cfg(target_os = "windows")]
        {
            candidates.extend([PathBuf::from("libmpv-2.dll"), PathBuf::from("mpv-2.dll")]);
        }

        let mut last_err = String::from("no libmpv candidates checked");
        for path in candidates {
            // SAFETY: Loading the standard libmpv shared library on the host OS.
            match unsafe { Library::new(&path) } {
                Ok(lib) => {
                    let api = Self::bind(lib)?;
                    return Ok((api, path.display().to_string()));
                }
                Err(err) => {
                    last_err = format!("{}: {err}", path.display());
                }
            }
        }

        Err(AppError::Player(format!(
            "Unable to load libmpv dynamic library (last error: {last_err})"
        )))
    }

    fn bind(lib: Library) -> Result<Self, AppError> {
        // SAFETY: All symbols follow the official stable libmpv C API (<mpv/client.h>).
        unsafe {
            let create = *lib
                .get::<FnMpvCreate>(b"mpv_create\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_create: {e}")))?;
            let initialize = *lib
                .get::<FnMpvInitialize>(b"mpv_initialize\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_initialize: {e}")))?;
            let set_option_string = *lib
                .get::<FnMpvSetOptionString>(b"mpv_set_option_string\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_set_option_string: {e}")))?;
            let set_property_string = *lib
                .get::<FnMpvSetPropertyString>(b"mpv_set_property_string\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_set_property_string: {e}")))?;
            let get_property_string = *lib
                .get::<FnMpvGetPropertyString>(b"mpv_get_property_string\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_get_property_string: {e}")))?;
            let command = *lib
                .get::<FnMpvCommand>(b"mpv_command\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_command: {e}")))?;
            let wait_event = lib
                .get::<FnMpvWaitEvent>(b"mpv_wait_event\0")
                .ok()
                .map(|s| *s);
            let free = *lib
                .get::<FnMpvFree>(b"mpv_free\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_free: {e}")))?;
            let terminate_destroy = *lib
                .get::<FnMpvTerminateDestroy>(b"mpv_terminate_destroy\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_terminate_destroy: {e}")))?;
            let error_string = *lib
                .get::<FnMpvErrorString>(b"mpv_error_string\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_error_string: {e}")))?;

            Ok(Self {
                _lib: lib,
                create,
                initialize,
                set_option_string,
                set_property_string,
                get_property_string,
                command,
                wait_event,
                free,
                terminate_destroy,
                error_string,
            })
        }
    }

    fn err_text(&self, code: c_int) -> String {
        let ptr = unsafe { (self.error_string)(code) };
        if ptr.is_null() {
            return format!("mpv error code {code}");
        }
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

struct RawMpvContext {
    api: MpvApi,
    handle: *mut MpvHandle,
}

// SAFETY: Access to `RawMpvContext` is strictly serialized via `Mutex`.
unsafe impl Send for RawMpvContext {}

impl RawMpvContext {
    fn set_option(&self, name: &str, value: &str) -> Result<(), AppError> {
        let c_name = to_cstr(name)?;
        let c_val = to_cstr(value)?;
        let rc =
            unsafe { (self.api.set_option_string)(self.handle, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < 0 {
            return Err(AppError::Player(format!(
                "mpv_set_option_string({name}={value}) failed: {}",
                self.api.err_text(rc)
            )));
        }
        Ok(())
    }

    fn set_property(&self, name: &str, value: &str) -> Result<(), AppError> {
        let c_name = to_cstr(name)?;
        let c_val = to_cstr(value)?;
        let rc =
            unsafe { (self.api.set_property_string)(self.handle, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < 0 {
            return Err(AppError::Player(format!(
                "mpv_set_property_string({name}={value}) failed: {}",
                self.api.err_text(rc)
            )));
        }
        Ok(())
    }

    fn get_property(&self, name: &str) -> Option<String> {
        let c_name = to_cstr(name).ok()?;
        let ptr = unsafe { (self.api.get_property_string)(self.handle, c_name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        let val = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { (self.api.free)(ptr.cast::<c_void>()) };
        Some(val)
    }

    fn command(&self, args: &[&str]) -> Result<(), AppError> {
        let c_args: Vec<CString> = args
            .iter()
            .map(|a| to_cstr(a))
            .collect::<Result<Vec<_>, _>>()?;
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let rc = unsafe { (self.api.command)(self.handle, ptrs.as_ptr()) };
        if rc < 0 {
            return Err(AppError::Player(format!(
                "mpv_command({args:?}) failed: {}",
                self.api.err_text(rc)
            )));
        }
        Ok(())
    }

    /// Non-blocking drain of pending `mpv_wait_event(0.0)` queue.
    fn drain_events(
        &self,
        shared_state: &Mutex<PlayerState>,
        pending_subs: &Mutex<Vec<SubtitleTrack>>,
    ) {
        let Some(wait_fn) = self.api.wait_event else {
            return;
        };
        for _ in 0..32 {
            let ev_ptr = unsafe { wait_fn(self.handle, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev = unsafe { &*ev_ptr };
            match ev.event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_SHUTDOWN => {
                    if let Ok(mut st) = shared_state.lock() {
                        *st = PlayerState::Idle;
                    }
                    break;
                }
                MPV_EVENT_START_FILE => {
                    if let Ok(mut st) = shared_state.lock() {
                        *st = PlayerState::Buffering;
                    }
                }
                MPV_EVENT_FILE_LOADED => {
                    let is_paused = self
                        .get_property("pause")
                        .map(|v| v == "yes")
                        .unwrap_or(false);
                    if let Ok(mut st) = shared_state.lock() {
                        *st = if is_paused {
                            PlayerState::Paused
                        } else {
                            PlayerState::Playing
                        };
                    }
                    // Attach queued external ASS/SRT subtitle tracks AFTER file is actually loaded!
                    let subs_to_add = pending_subs
                        .lock()
                        .map(|mut q| std::mem::take(&mut *q))
                        .unwrap_or_default();
                    for sub in subs_to_add {
                        if !sub.url.trim().is_empty() {
                            if let Err(err) =
                                self.command(&["sub-add", sub.url.trim(), "auto", &sub.name])
                            {
                                warn!(target: "core_player", error = %err, "Failed to attach deferred subtitle");
                            }
                        }
                    }
                }
                MPV_EVENT_END_FILE if !ev.data.is_null() => {
                    let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                    if let Ok(mut st) = shared_state.lock() {
                        if end.reason == MPV_END_FILE_REASON_ERROR {
                            let msg = self.api.err_text(end.error);
                            *st = PlayerState::Error(format!("libmpv 播放失败: {msg}"));
                        } else if end.reason == MPV_END_FILE_REASON_EOF {
                            *st = PlayerState::Ended;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for RawMpvContext {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.terminate_destroy)(self.handle) };
            self.handle = ptr::null_mut();
        }
    }
}

/// Configuration options when initializing [`MpvPlayerBackend`].
#[derive(Debug, Clone)]
pub struct MpvConfig {
    /// Hardware decoding strategy (`auto-safe` per SPEC Section 5.4).
    pub hwdec: String,
    /// Video output driver (`null` for headless tests, `gpu`/`libmpv` for desktop playback).
    pub vo: String,
    /// Audio output driver (`null` for headless tests, empty string for platform default).
    pub ao: String,
    /// Optional native window handle (`HWND` / `NSView*` / X11 `Window`) for embedded playback.
    pub wid: Option<i64>,
}

impl Default for MpvConfig {
    fn default() -> Self {
        Self {
            hwdec: "auto-safe".to_string(),
            vo: "gpu".to_string(),
            ao: String::new(),
            wid: None,
        }
    }
}

impl MpvConfig {
    /// Headless libmpv config (`vo=null`, `ao=null`) for automated verification without display/audio.
    pub fn headless() -> Self {
        Self {
            hwdec: "auto-safe".to_string(),
            vo: "null".to_string(),
            ao: "null".to_string(),
            wid: None,
        }
    }
}

/// Real `libmpv` player backend targeting macOS, Windows, and Linux.
pub struct MpvPlayerBackend {
    ctx: Arc<Mutex<RawMpvContext>>,
    library_path: String,
    shared_state: Arc<Mutex<PlayerState>>,
    pending_subs: Arc<Mutex<Vec<SubtitleTrack>>>,
    stop_flag: Arc<AtomicBool>,
    event_thread: Option<std::thread::JoinHandle<()>>,
    rate: f32,
    volume: u8,
    muted: bool,
    last_position_ms: u64,
    last_duration_ms: u64,
}

impl MpvPlayerBackend {
    /// Initializes a real `libmpv` instance with `hwdec=auto-safe`, event draining, and subtitle support.
    pub fn new(config: MpvConfig) -> Result<Self, AppError> {
        let (api, library_path) = MpvApi::load()?;
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(AppError::Player("mpv_create() returned null".into()));
        }

        let ctx = RawMpvContext { api, handle };
        ctx.set_option("hwdec", &config.hwdec)?;
        ctx.set_option("keep-open", "yes")?;
        ctx.set_option("sub-auto", "fuzzy")?;
        ctx.set_option("input-default-bindings", "no")?;
        ctx.set_option("input-vo-keyboard", "no")?;
        ctx.set_option("tls-verify", "no")?;
        ctx.set_option("network-timeout", "15")?;
        if let Some(wid) = config.wid {
            ctx.set_option("wid", &wid.to_string())?;
        }
        if !config.vo.is_empty() {
            ctx.set_option("vo", &config.vo)?;
        }
        if !config.ao.is_empty() {
            ctx.set_option("ao", &config.ao)?;
        }

        let rc = unsafe { (ctx.api.initialize)(ctx.handle) };
        if rc < 0 {
            return Err(AppError::Player(format!(
                "mpv_initialize() failed: {}",
                ctx.api.err_text(rc)
            )));
        }

        info!(target: "core_player", lib = %library_path, hwdec = %config.hwdec, "Initialized libmpv backend");

        let shared_ctx = Arc::new(Mutex::new(ctx));
        let shared_state = Arc::new(Mutex::new(PlayerState::Idle));
        let pending_subs = Arc::new(Mutex::new(Vec::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        // Background event pump: prevents libmpv's internal event queue from ever overflowing
        // and attaches deferred subtitles once `MPV_EVENT_FILE_LOADED` fires.
        let pump_ctx = Arc::clone(&shared_ctx);
        let pump_state = Arc::clone(&shared_state);
        let pump_subs = Arc::clone(&pending_subs);
        let pump_stop = Arc::clone(&stop_flag);
        let event_thread = std::thread::Builder::new()
            .name("omnibox-mpv-events".into())
            .spawn(move || {
                while !pump_stop.load(Ordering::Relaxed) {
                    if let Ok(guard) = pump_ctx.lock() {
                        guard.drain_events(&pump_state, &pump_subs);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
            .ok();

        Ok(Self {
            ctx: shared_ctx,
            library_path,
            shared_state,
            pending_subs,
            stop_flag,
            event_thread,
            rate: 1.0,
            volume: 100,
            muted: false,
            last_position_ms: 0,
            last_duration_ms: 0,
        })
    }

    pub fn library_path(&self) -> &str {
        &self.library_path
    }

    pub fn get_property(&self, name: &str) -> Option<String> {
        self.ctx.lock().ok()?.get_property(name)
    }

    pub fn position_ms(&mut self) -> u64 {
        if let Some(val) = self.get_property("time-pos") {
            if let Ok(secs) = val.parse::<f64>() {
                if secs.is_finite() && secs >= 0.0 {
                    self.last_position_ms = (secs * 1000.0) as u64;
                }
            }
        }
        self.last_position_ms
    }

    pub fn duration_ms(&mut self) -> u64 {
        if let Some(val) = self.get_property("duration") {
            if let Ok(secs) = val.parse::<f64>() {
                if secs.is_finite() && secs >= 0.0 {
                    self.last_duration_ms = (secs * 1000.0) as u64;
                }
            }
        }
        self.last_duration_ms
    }

    fn set_state(&self, st: PlayerState) {
        if let Ok(mut guard) = self.shared_state.lock() {
            *guard = st;
        }
    }
}

impl Drop for MpvPlayerBackend {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.event_thread.take() {
            let _ = handle.join();
        }
    }
}

/// R10-HIG-01 + R12-HIG-01/02: Resolves the effective URL passed to libmpv.
/// ONLY non-loopback HTTP/HTTPS streams carrying custom headers are registered with
/// `LocalMediaProxy`; arbitrary malformed/Unicode inputs, non-HTTP protocols (`rtsp://`,
/// `rtmp://`, `udp://`, `mms://`, `file://`, etc.), and ALL loopback HTTP/HTTPS URLs
/// (HTTP/HTTPS, any case, IPv4/IPv6/localhost, with or without port) bypass the HTTP proxy.
fn resolve_mpv_effective_url_with<F>(stream: &PlayableStream, register_http_proxy: F) -> String
where
    F: FnOnce(&str, std::collections::HashMap<String, String>, bool) -> String,
{
    let url = stream.url.trim();
    if !stream.headers.is_empty()
        && crate::proxy::is_http_or_https_url(url)
        && !crate::proxy::is_loopback_http_url(url)
    {
        register_http_proxy(url, stream.headers.clone(), stream.is_live)
    } else {
        url.to_string()
    }
}

impl PlayerBackend for MpvPlayerBackend {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError> {
        let url = stream.url.trim();
        if url.is_empty() {
            return Err(AppError::Player("Cannot load empty stream URL".into()));
        }

        // Route ONLY HTTP/HTTPS streams carrying custom headers through LocalMediaProxy if running,
        // so headers with commas (Cookie/User-Agent) AND fake-PNG TS unwrapping work reliably while
        // non-HTTP protocols (`rtsp://`, `rtmp://`, `udp://`, etc.) always pass natively to libmpv!
        let effective_url = resolve_mpv_effective_url_with(stream, |u, headers, is_live| {
            if let Some(proxy) = crate::LocalMediaProxy::global_if_started() {
                proxy.register_stream(u, headers, is_live)
            } else {
                u.to_string()
            }
        });

        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;

        // Always reset previous stream's HTTP headers first so cookies/Referers NEVER leak across sites!
        let _ = ctx.set_property("user-agent", "okhttp/3.15");
        let _ = ctx.set_property("referrer", "");
        let _ = ctx.set_property("http-header-fields", "");

        if effective_url == url {
            if let Some(ua) = stream
                .headers
                .get("User-Agent")
                .or_else(|| stream.headers.get("user-agent"))
            {
                let _ = ctx.set_property("user-agent", ua);
            }
            if let Some(referer) = stream
                .headers
                .get("Referer")
                .or_else(|| stream.headers.get("referer"))
            {
                let _ = ctx.set_property("referrer", referer);
            }
            let extra_headers: Vec<String> = stream
                .headers
                .iter()
                .filter(|(k, _)| {
                    !k.eq_ignore_ascii_case("user-agent") && !k.eq_ignore_ascii_case("referer")
                })
                .map(|(k, v)| format!("{k}: {}", v.replace(',', ";")))
                .collect();
            if !extra_headers.is_empty() {
                let _ = ctx.set_property("http-header-fields", &extra_headers.join(","));
            }
        }

        if start_pos_ms > 0 && !stream.is_live {
            let start_secs = format!("+{:.3}", start_pos_ms as f64 / 1000.0);
            let _ = ctx.set_property("start", &start_secs);
        } else {
            let _ = ctx.set_property("start", "none");
        }

        // Queue subtitles so the event thread attaches them right after `MPV_EVENT_FILE_LOADED`
        if let Ok(mut subs) = self.pending_subs.lock() {
            *subs = stream.subtitles.clone();
        }

        // R5-02 + R6-01: Issue `loadfile` BEFORE unpausing so a synchronously rejected load never
        // unpauses a previously paused stream; once `loadfile` commits replacement in libmpv, a
        // non-fatal unpause error keeps the replaced stream Paused instead of misreporting failure.
        ctx.command(&["loadfile", &effective_url, "replace"])?;
        let final_state = match ctx.set_property("pause", "no") {
            Ok(()) => PlayerState::Playing,
            Err(err) => {
                tracing::warn!(
                    target: "core_player",
                    error = %err,
                    "loadfile succeeded but unpause failed; keeping replaced stream paused"
                );
                PlayerState::Paused
            }
        };

        self.last_position_ms = start_pos_ms;
        self.set_state(final_state);
        debug!(
            target: "core_player",
            is_live = stream.is_live,
            start_pos_ms,
            subtitles = stream.subtitles.len(),
            "Loaded stream into libmpv"
        );
        Ok(())
    }

    fn play(&mut self) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("pause", "no")?;
        self.set_state(PlayerState::Playing);
        Ok(())
    }

    fn pause(&mut self) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("pause", "yes")?;
        self.set_state(PlayerState::Paused);
        Ok(())
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        let secs = format!("{:.3}", pos_ms as f64 / 1000.0);
        // R10-HIG-08: Never swallow libmpv seek failures or persist an unconfirmed deferred `start`
        // seek as an arrived position — only update `last_position_ms` once libmpv confirms `seek`.
        ctx.command(&["seek", &secs, "absolute"])?;
        self.last_position_ms = pos_ms;
        Ok(())
    }

    fn set_rate(&mut self, rate: f32) -> Result<(), AppError> {
        if !(0.25..=4.0).contains(&rate) {
            return Err(AppError::Player(format!(
                "Playback rate {rate} out of supported range [0.25, 4.0]"
            )));
        }
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("speed", &format!("{rate:.2}"))?;
        self.rate = rate;
        Ok(())
    }

    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        let val = if track_id < 0 {
            "no".to_string()
        } else {
            track_id.to_string()
        };
        ctx.set_property("aid", &val)?;
        Ok(())
    }

    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        let val = if track_id < 0 {
            "no".to_string()
        } else {
            track_id.to_string()
        };
        ctx.set_property("sid", &val)?;
        Ok(())
    }

    fn set_volume(&mut self, volume: u8) -> Result<(), AppError> {
        let clamped = volume.min(100);
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("volume", &clamped.to_string())?;
        self.volume = clamped;
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("mute", if muted { "yes" } else { "no" })?;
        self.muted = muted;
        Ok(())
    }

    fn live_position_ms(&mut self) -> Option<u64> {
        let val = self.get_property("time-pos")?;
        let secs = val.parse::<f64>().ok()?;
        if secs.is_finite() && secs >= 0.0 {
            let ms = (secs * 1000.0) as u64;
            self.last_position_ms = ms;
            Some(ms)
        } else {
            None
        }
    }

    fn live_duration_ms(&mut self) -> Option<u64> {
        let val = self.get_property("duration")?;
        let secs = val.parse::<f64>().ok()?;
        if secs.is_finite() && secs >= 0.0 {
            let ms = (secs * 1000.0) as u64;
            self.last_duration_ms = ms;
            Some(ms)
        } else {
            None
        }
    }

    fn state(&self) -> PlayerState {
        self.shared_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(PlayerState::Idle)
    }
}

/// Pure-Rust deterministic backend used in headless tests or when `libmpv` is absent.
#[derive(Debug, Default)]
pub struct HeadlessPlayerBackend {
    pub current_stream: Option<PlayableStream>,
    pub position_ms: u64,
    pub rate: f32,
    pub volume: u8,
    pub muted: bool,
    pub audio_track: i32,
    pub subtitle_track: i32,
    pub state: PlayerState,
    pub load_history: Vec<(String, u64)>,
    pub fail_next_loads: usize,
    pub fail_next_pause: bool,
    pub fail_next_seek: bool,
    pub simulated_live_position_ms: Option<u64>,
    pub simulated_live_duration_ms: Option<u64>,
}

impl HeadlessPlayerBackend {
    pub fn new() -> Self {
        Self {
            current_stream: None,
            position_ms: 0,
            rate: 1.0,
            volume: 100,
            muted: false,
            audio_track: 1,
            subtitle_track: -1,
            state: PlayerState::Idle,
            load_history: Vec::new(),
            fail_next_loads: 0,
            fail_next_pause: false,
            fail_next_seek: false,
            simulated_live_position_ms: None,
            simulated_live_duration_ms: None,
        }
    }
}

impl PlayerBackend for HeadlessPlayerBackend {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError> {
        if stream.url.trim().is_empty() {
            return Err(AppError::Player("Cannot load empty stream URL".into()));
        }
        if self.fail_next_loads > 0 {
            self.fail_next_loads -= 1;
            self.state = PlayerState::Error("Simulated stream disconnect".into());
            return Err(AppError::Player("Simulated stream disconnect".into()));
        }
        self.current_stream = Some(stream.clone());
        self.position_ms = start_pos_ms;
        self.state = PlayerState::Playing;
        self.load_history.push((stream.url.clone(), start_pos_ms));
        Ok(())
    }

    fn play(&mut self) -> Result<(), AppError> {
        self.state = PlayerState::Playing;
        Ok(())
    }

    fn pause(&mut self) -> Result<(), AppError> {
        if self.fail_next_pause {
            self.fail_next_pause = false;
            return Err(AppError::Player("Simulated pause failure".into()));
        }
        self.state = PlayerState::Paused;
        Ok(())
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        if self.fail_next_seek {
            self.fail_next_seek = false;
            return Err(AppError::Player("Simulated seek failure".into()));
        }
        self.position_ms = pos_ms;
        if self.simulated_live_position_ms.is_some() {
            self.simulated_live_position_ms = Some(pos_ms);
        }
        Ok(())
    }

    fn set_rate(&mut self, rate: f32) -> Result<(), AppError> {
        if !(0.25..=4.0).contains(&rate) {
            return Err(AppError::Player(format!("Unsupported rate {rate}")));
        }
        self.rate = rate;
        Ok(())
    }

    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError> {
        self.audio_track = track_id;
        Ok(())
    }

    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError> {
        self.subtitle_track = track_id;
        Ok(())
    }

    fn set_volume(&mut self, volume: u8) -> Result<(), AppError> {
        self.volume = volume.min(100);
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), AppError> {
        self.muted = muted;
        Ok(())
    }

    fn live_position_ms(&mut self) -> Option<u64> {
        self.simulated_live_position_ms
    }

    fn live_duration_ms(&mut self) -> Option<u64> {
        self.simulated_live_duration_ms
    }

    fn state(&self) -> PlayerState {
        self.state.clone()
    }
}

/// Auto-selecting desktop backend: prefers real `libmpv`, falls back to headless backend.
pub enum DesktopPlayerBackend {
    Mpv(MpvPlayerBackend),
    Headless(HeadlessPlayerBackend),
}

impl DesktopPlayerBackend {
    /// Tries to initialize real `libmpv`, falling back cleanly to [`HeadlessPlayerBackend`].
    pub fn auto(config: MpvConfig) -> Self {
        match MpvPlayerBackend::new(config) {
            Ok(mpv) => Self::Mpv(mpv),
            Err(err) => {
                warn!(target: "core_player", error = %err, "libmpv unavailable; using headless fallback backend");
                Self::Headless(HeadlessPlayerBackend::new())
            }
        }
    }

    /// Creates a deterministic headless controller backend (used when native embedded `<video>`
    /// drives playback directly, e.g. macOS/iOS AVPlayer via LocalMediaProxy).
    pub fn headless_controller() -> Self {
        Self::Headless(HeadlessPlayerBackend::new())
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Mpv(_) => "libmpv",
            Self::Headless(_) => "headless",
        }
    }

    pub fn is_mpv(&self) -> bool {
        matches!(self, Self::Mpv(_))
    }
}

impl PlayerBackend for DesktopPlayerBackend {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.load(stream, start_pos_ms),
            Self::Headless(b) => b.load(stream, start_pos_ms),
        }
    }

    fn play(&mut self) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.play(),
            Self::Headless(b) => b.play(),
        }
    }

    fn pause(&mut self) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.pause(),
            Self::Headless(b) => b.pause(),
        }
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.seek(pos_ms),
            Self::Headless(b) => b.seek(pos_ms),
        }
    }

    fn set_rate(&mut self, rate: f32) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.set_rate(rate),
            Self::Headless(b) => b.set_rate(rate),
        }
    }

    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.set_audio_track(track_id),
            Self::Headless(b) => b.set_audio_track(track_id),
        }
    }

    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.set_subtitle_track(track_id),
            Self::Headless(b) => b.set_subtitle_track(track_id),
        }
    }

    fn set_volume(&mut self, volume: u8) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.set_volume(volume),
            Self::Headless(b) => b.set_volume(volume),
        }
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.set_muted(muted),
            Self::Headless(b) => b.set_muted(muted),
        }
    }

    fn live_position_ms(&mut self) -> Option<u64> {
        match self {
            Self::Mpv(b) => b.live_position_ms(),
            Self::Headless(b) => b.live_position_ms(),
        }
    }

    fn live_duration_ms(&mut self) -> Option<u64> {
        match self {
            Self::Mpv(b) => b.live_duration_ms(),
            Self::Headless(b) => b.live_duration_ms(),
        }
    }

    fn state(&self) -> PlayerState {
        match self {
            Self::Mpv(b) => b.state(),
            Self::Headless(b) => b.state(),
        }
    }
}

fn to_cstr(s: &str) -> Result<CString, AppError> {
    CString::new(s).map_err(|_| AppError::Player(format!("String contains interior NUL byte: {s}")))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test]
    async fn r10_hig_01_mpv_and_proxy_bypass_non_http_protocols_even_with_headers() {
        let proxy = crate::LocalMediaProxy::start().await.expect("start proxy");
        let port = proxy.port();
        let mut headers = HashMap::new();
        headers.insert("User-Agent".to_string(), "VLC/3.0".to_string());
        headers.insert(
            "Referer".to_string(),
            "https://iptv.example.com/".to_string(),
        );
        headers.insert("Cookie".to_string(), "sid=abc".to_string());

        let proxy_calls = AtomicUsize::new(0);
        // R10-HIG-01 + R12-HIG-01 (multibyte Unicode/emoji/malformed) + R12-HIG-02 (all loopback variants)
        let bypass_urls = vec![
            // Non-HTTP protocols
            "rtsp://10.0.0.5:554/live/ch1".to_string(),
            "rtmp://10.0.0.5:1935/live/ch2".to_string(),
            "RTSP://10.0.0.5:554/live/upper".to_string(),
            "RTMP://10.0.0.5:1935/live/upper".to_string(),
            "udp://239.0.0.1:1234".to_string(),
            "mms://10.0.0.5/live".to_string(),
            "file:///tmp/movie.mp4".to_string(),
            // R12-HIG-01: Multibyte UTF-8 / emoji / whitespace / malformed strings must NEVER panic!
            "😀😀http://cdn.example/live".to_string(),
            "中文协议头://example.com/a".to_string(),
            "   ".to_string(),
            "".to_string(),
            "http://".to_string(),
            "https://".to_string(),
            "javascript:alert(1)".to_string(),
            // R12-HIG-02: Self-proxy & loopback variants (HTTP/HTTPS, uppercase, IPv4/IPv6/localhost, with & without port)
            format!("http://127.0.0.1:{port}/stream/s1/playlist.m3u8"),
            format!("HTTP://127.0.0.1:{port}/stream/s2/playlist.m3u8"),
            format!("https://127.0.0.1:{port}/stream/s3/playlist.m3u8"),
            format!("HTTPS://127.0.0.1:{port}/stream/s4/playlist.m3u8"),
            format!("http://[::1]:{port}/stream/s5/playlist.m3u8"),
            format!("HTTP://[::1]:{port}/stream/s6/playlist.m3u8"),
            format!("https://[::1]:{port}/stream/s7/playlist.m3u8"),
            format!("http://localhost:{port}/stream/s8/playlist.m3u8"),
            format!("HTTPS://LOCALHOST:{port}/stream/s9/playlist.m3u8"),
            format!("http://[::ffff:127.0.0.1]:{port}/stream/s10/playlist.m3u8"),
            "https://127.0.0.1/stream/x".to_string(),
            "HTTPS://127.0.0.1:8443/stream/x".to_string(),
            "https://[::1]/stream/x".to_string(),
            "HTTPS://[::1]:8443/stream/x".to_string(),
            "https://localhost/stream/x".to_string(),
            "HTTPS://LOCALHOST:8443/stream/x".to_string(),
            "http://127.0.0.1/stream/x".to_string(),
            "HTTP://127.0.0.2/stream/x".to_string(),
            "http://[::1]/stream/x".to_string(),
            "http://localhost/stream/x".to_string(),
            "http://sub.localhost/stream/x".to_string(),
            "http://127.0.0.1:19999/stream/other".to_string(),
            "HTTP://[::1]:19999/stream/other".to_string(),
        ];

        for raw in &bypass_urls {
            let stream = PlayableStream {
                url: raw.clone(),
                headers: headers.clone(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: true,
            };
            let effective = resolve_mpv_effective_url_with(&stream, |u, h, live| {
                proxy_calls.fetch_add(1, Ordering::SeqCst);
                proxy.register_stream(u, h, live)
            });
            assert_eq!(
                effective,
                raw.trim(),
                "R10-HIG-01/R12-HIG-01/02: mpv must bypass proxy cleanly without panic for: {raw}"
            );
            // Direct LocalMediaProxy::register_stream defense-in-depth (excludes explicit non-self plain-HTTP ports like :19999)
            let is_explicit_non_self_http =
                crate::proxy::parse_http_or_https_url(raw).is_some_and(|u| {
                    crate::proxy::is_loopback_url_host(&u)
                        && u.scheme() == "http"
                        && u.port().is_some()
                        && u.port() != Some(port)
                });
            if !is_explicit_non_self_http {
                let count_before = proxy.registered_stream_count();
                let direct = proxy.register_stream(raw, headers.clone(), true);
                assert_eq!(
                    direct,
                    raw.trim(),
                    "R12-HIG-01/02: LocalMediaProxy::register_stream must bypass: {raw}"
                );
                assert_eq!(
                    proxy.registered_stream_count(),
                    count_before,
                    "R12-HIG-02: bypassed URL must NOT allocate a proxy token: {raw}"
                );
            }
        }
        assert_eq!(
            proxy_calls.load(Ordering::SeqCst),
            0,
            "R10-HIG-01/R12-HIG-02: mpv register_stream must NEVER be called for non-HTTP/invalid/loopback URLs"
        );
        assert_eq!(
            proxy.registered_stream_count(),
            0,
            "R12-HIG-02: zero proxy tokens should be allocated across all bypassed cases"
        );

        // Positive control: External HTTP/HTTPS stream carrying headers DOES route through LocalMediaProxy!
        let http_stream = PlayableStream {
            url: "https://cdn.example.com/live/ch1.m3u8".to_string(),
            headers,
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live: true,
        };
        let proxied = resolve_mpv_effective_url_with(&http_stream, |u, h, live| {
            proxy_calls.fetch_add(1, Ordering::SeqCst);
            proxy.register_stream(u, h, live)
        });
        assert_eq!(proxy_calls.load(Ordering::SeqCst), 1);
        assert_eq!(proxy.registered_stream_count(), 1);
        assert!(
            proxied.starts_with(&proxy.base_url()),
            "HTTP/HTTPS stream with headers must route via LocalMediaProxy, got {proxied}"
        );
    }
}
