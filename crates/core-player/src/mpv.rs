//! Dynamic `libmpv` desktop backend (macOS / Windows / Linux) via stable C ABI,
//! plus a deterministic headless fallback backend for CI and headless UI tests.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::Mutex;

use core_model::{AppError, PlayableStream};
use libloading::Library;
use tracing::{debug, info, warn};

use crate::{PlayerBackend, PlayerState};

#[repr(C)]
struct MpvHandle {
    _private: [u8; 0],
}

type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(ctx: *mut MpvHandle) -> c_int;
type FnMpvSetOptionString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvGetPropertyString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char) -> *mut c_char;
type FnMpvCommand = unsafe extern "C" fn(ctx: *mut MpvHandle, args: *const *const c_char) -> c_int;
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
                free,
                terminate_destroy,
                error_string,
            })
        }
    }

    fn err_text(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string returns a static NUL-terminated string.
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
// `libmpv` explicitly supports calling API functions from different threads when synchronized.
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
}

impl Drop for RawMpvContext {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: Valid handle created by `mpv_create` and destroyed once on Drop.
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
}

impl Default for MpvConfig {
    fn default() -> Self {
        Self {
            hwdec: "auto-safe".to_string(),
            vo: "gpu".to_string(),
            ao: String::new(),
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
        }
    }
}

/// Real `libmpv` player backend targeting macOS, Windows, and Linux.
pub struct MpvPlayerBackend {
    ctx: Mutex<RawMpvContext>,
    library_path: String,
    state: PlayerState,
    rate: f32,
    volume: u8,
    muted: bool,
    last_position_ms: u64,
    last_duration_ms: u64,
}

impl MpvPlayerBackend {
    /// Initializes a real `libmpv` instance with `hwdec=auto-safe` and subtitle support.
    pub fn new(config: MpvConfig) -> Result<Self, AppError> {
        let (api, library_path) = MpvApi::load()?;
        // SAFETY: Standard libmpv lifecycle.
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

        Ok(Self {
            ctx: Mutex::new(ctx),
            library_path,
            state: PlayerState::Idle,
            rate: 1.0,
            volume: 100,
            muted: false,
            last_position_ms: 0,
            last_duration_ms: 0,
        })
    }

    /// Returns the resolved `libmpv` dynamic library path.
    pub fn library_path(&self) -> &str {
        &self.library_path
    }

    /// Reads a string property directly from `libmpv` (useful for diagnostics & tests).
    pub fn get_property(&self, name: &str) -> Option<String> {
        self.ctx.lock().ok()?.get_property(name)
    }

    /// Queries the latest playback position in milliseconds from `libmpv`.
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

    /// Queries the media duration in milliseconds from `libmpv`.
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

    /// Sets volume (`0..=100`).
    pub fn set_volume(&mut self, volume: u8) -> Result<(), AppError> {
        let clamped = volume.min(100);
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("volume", &clamped.to_string())?;
        self.volume = clamped;
        Ok(())
    }

    /// Toggles mute state.
    pub fn set_muted(&mut self, muted: bool) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("mute", if muted { "yes" } else { "no" })?;
        self.muted = muted;
        Ok(())
    }
}

impl PlayerBackend for MpvPlayerBackend {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError> {
        let url = stream.url.trim();
        if url.is_empty() {
            return Err(AppError::Player("Cannot load empty stream URL".into()));
        }

        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;

        // Configure HTTP headers (User-Agent, Referer, custom headers) without logging secrets.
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
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        if !extra_headers.is_empty() {
            let _ = ctx.set_property("http-header-fields", &extra_headers.join(","));
        }

        if start_pos_ms > 0 && !stream.is_live {
            let start_secs = format!("+{:.3}", start_pos_ms as f64 / 1000.0);
            let _ = ctx.set_property("start", &start_secs);
        } else {
            let _ = ctx.set_property("start", "none");
        }

        ctx.set_property("pause", "no")?;
        ctx.command(&["loadfile", url, "replace"])?;

        // Attach external ASS/SRT subtitle tracks.
        for sub in &stream.subtitles {
            if !sub.url.trim().is_empty() {
                if let Err(err) = ctx.command(&["sub-add", sub.url.trim(), "auto", &sub.name]) {
                    warn!(target: "core_player", error = %err, "Failed to attach subtitle track");
                }
            }
        }

        self.last_position_ms = start_pos_ms;
        self.state = PlayerState::Playing;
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
        self.state = PlayerState::Playing;
        Ok(())
    }

    fn pause(&mut self) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        ctx.set_property("pause", "yes")?;
        self.state = PlayerState::Paused;
        Ok(())
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        let ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        let secs = format!("{:.3}", pos_ms as f64 / 1000.0);
        // If no file is actively loaded yet, ignore MPV_ERROR_COMMAND cleanly after updating position.
        if let Err(err) = ctx.command(&["seek", &secs, "absolute"]) {
            debug!(target: "core_player", pos_ms, error = %err, "libmpv seek deferred/failed");
            if matches!(self.state, PlayerState::Playing | PlayerState::Paused) {
                let _ = ctx.set_property("start", &format!("+{secs}"));
            }
        }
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

    fn state(&self) -> PlayerState {
        self.state.clone()
    }
}

/// Pure-Rust deterministic backend used in headless tests or when `libmpv` is absent.
#[derive(Debug, Default)]
pub struct HeadlessPlayerBackend {
    pub current_stream: Option<PlayableStream>,
    pub position_ms: u64,
    pub rate: f32,
    pub audio_track: i32,
    pub subtitle_track: i32,
    pub state: PlayerState,
    pub load_history: Vec<(String, u64)>,
    pub fail_next_loads: usize,
}

impl HeadlessPlayerBackend {
    pub fn new() -> Self {
        Self {
            current_stream: None,
            position_ms: 0,
            rate: 1.0,
            audio_track: 1,
            subtitle_track: -1,
            state: PlayerState::Idle,
            load_history: Vec::new(),
            fail_next_loads: 0,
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
        self.state = PlayerState::Paused;
        Ok(())
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        self.position_ms = pos_ms;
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

    /// Returns a human-readable backend label (`"libmpv"` or `"headless"`).
    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Mpv(_) => "libmpv",
            Self::Headless(_) => "headless",
        }
    }

    /// Returns true if backed by real `libmpv`.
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
