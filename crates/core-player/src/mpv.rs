//! Dynamic `libmpv` desktop backend (macOS / Windows / Linux) via stable C ABI,
//! with real `mpv_wait_event` lifecycle draining, per-load HTTP header reset,
//! deferred subtitle loading on `MPV_EVENT_FILE_LOADED`, optional native `wid` embedding,
//! plus a deterministic headless fallback backend for CI and headless UI tests.

use std::ffi::{c_char, c_double, c_int, c_ulong, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_model::{AppError, PlayableStream, SubtitleTrack};
use libloading::Library;
use tracing::{debug, info, warn};

use crate::{PlayerBackend, PlayerState};

/// Normalized audio track metadata exposed by libmpv and safe for headless UI tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrackOption {
    pub id: i32,
    pub title: String,
    pub lang: String,
    pub selected: bool,
}

// Some mpv versions expose the node array as JSON, others only supply a
// human-readable string. Query indexed properties in the latter case.
fn read_audio_tracks(get: impl Fn(&str) -> Option<String>) -> Vec<AudioTrackOption> {
    if let Some(items) =
        get("track-list").and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(&raw).ok())
    {
        return items
            .iter()
            .filter(|item| item["type"] == "audio")
            .filter_map(|item| {
                let id = i32::try_from(item["id"].as_i64()?)
                    .ok()
                    .filter(|id| *id > 0)?;
                Some(AudioTrackOption {
                    id,
                    title: item["title"].as_str().unwrap_or_default().to_owned(),
                    lang: item["lang"].as_str().unwrap_or_default().to_owned(),
                    selected: item["selected"].as_bool().unwrap_or(false),
                })
            })
            .collect();
    }
    let count = get("track-list/count")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    (0..count.min(1024))
        .filter_map(|index| {
            let field = |name| get(&format!("track-list/{index}/{name}"));
            if field("type").as_deref() != Some("audio") {
                return None;
            }
            Some(AudioTrackOption {
                id: field("id")?.parse::<i32>().ok().filter(|id| *id > 0)?,
                title: field("title").unwrap_or_default(),
                lang: field("lang").unwrap_or_default(),
                selected: matches!(field("selected").as_deref(), Some("yes" | "true" | "1")),
            })
        })
        .collect()
}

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

// API 1.108 appended playlist_entry_id after the two original integers.
#[repr(C)]
struct IdentifiedEndFile {
    end: MpvEventEndFile,
    playlist_entry_id: i64,
}

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_START_FILE: c_int = 6;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_END_FILE_REASON_EOF: c_int = 0;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

const START_FILE_ID_API: c_ulong = 0x0001_006c;
type FnClientApiVersion = unsafe extern "C" fn() -> c_ulong;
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
    _lib: Option<Library>,
    client_version: c_ulong,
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
            let client_version = lib
                .get::<FnClientApiVersion>(b"mpv_client_api_version\0")
                .map(|version| version())
                .unwrap_or(0);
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
            let wait_event = *lib
                .get::<FnMpvWaitEvent>(b"mpv_wait_event\0")
                .map_err(|e| AppError::Player(format!("Missing mpv_wait_event: {e}")))?;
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
                _lib: Some(lib),
                client_version,
                create,
                initialize,
                set_option_string,
                set_property_string,
                get_property_string,
                command,
                wait_event: Some(wait_event),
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

struct PendingLegacyLoad {
    stream: PlayableStream,
    effective_url: String,
    start_pos_ms: u64,
    start_paused: bool,
}

struct LegacyInFlight {
    obsolete: bool,
    started_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EndFileOutcome {
    RetiredEntry,
    CurrentItemEnded { error: Option<String>, is_eof: bool },
    Ignored,
}

/// Even a recent library can deliver a null START_FILE payload. Serialize
/// submissions up to START_FILE (not FILE_LOADED) so this cannot be discovered
/// too late, after two replace commands have already been coalesced.
#[derive(Default)]
struct FileEvents {
    expected: Option<i64>,
    started: bool,
    loaded: bool,
    legacy_in_flight: Option<LegacyInFlight>,
    pending_legacy_load: Option<PendingLegacyLoad>,
    retiring_entry: bool,
    eof_reported: bool,
}

impl FileEvents {
    fn enqueue(&mut self, load: PendingLegacyLoad) -> Option<PendingLegacyLoad> {
        if self.legacy_in_flight.is_some() || self.retiring_entry {
            if let Some(in_flight) = &mut self.legacy_in_flight {
                in_flight.obsolete = true;
            }
            self.pending_legacy_load = Some(load);
            None
        } else {
            Some(load)
        }
    }

    // Called only after mpv_command(loadfile) succeeds.
    fn replace(&mut self, api: c_ulong, expected: Option<i64>) {
        self.legacy_in_flight = Some(LegacyInFlight {
            obsolete: false,
            started_at: Instant::now(),
        });
        self.expected = expected.filter(|_| api >= START_FILE_ID_API);
        self.retiring_entry |= self.started;
        self.started = false;
        self.loaded = false;
        self.eof_reported = false;
    }

    fn start(&mut self, id: Option<i64>) -> bool {
        if matches!((self.expected, id), (Some(want), Some(actual)) if want != actual) {
            return false;
        }
        let Some(in_flight) = self.legacy_in_flight.take() else {
            return false;
        };
        self.expected = id.or(self.expected);
        self.retiring_entry = in_flight.obsolete;
        self.started = !in_flight.obsolete;
        self.loaded = false;
        self.started
    }

    fn take_pending(&mut self) -> Option<PendingLegacyLoad> {
        if self.legacy_in_flight.is_some() {
            return None;
        }
        self.pending_legacy_load.take()
    }

    fn expired(&self, now: Instant) -> bool {
        self.legacy_in_flight.as_ref().is_some_and(|item| {
            now.saturating_duration_since(item.started_at) >= Duration::from_millis(1500)
        })
    }

    fn aborted_before_start(&mut self) -> bool {
        if std::mem::take(&mut self.retiring_entry) {
            return true;
        }
        self.legacy_in_flight.take().is_some()
    }

    /// Classifies END_FILE before the event pump touches shared PlayerState.
    /// A normal teardown of the old item is never an error for the replacement.
    fn end_file(&mut self, entry_id: Option<i64>, reason: c_int) -> EndFileOutcome {
        if matches!((self.expected, entry_id), (Some(expected), Some(actual)) if expected != actual)
        {
            return if self.retiring_entry {
                self.retiring_entry = false;
                EndFileOutcome::RetiredEntry
            } else {
                EndFileOutcome::Ignored
            };
        }
        if self.retiring_entry && (entry_id.is_none() || self.expected.is_none()) {
            self.retiring_entry = false;
            return EndFileOutcome::RetiredEntry;
        }
        if !self.started {
            let Some(in_flight) = self.legacy_in_flight.take() else {
                return EndFileOutcome::Ignored;
            };
            self.retiring_entry = false;
            if in_flight.obsolete {
                return EndFileOutcome::RetiredEntry;
            }
        }
        self.started = false;
        self.loaded = false;
        let is_eof = reason == MPV_END_FILE_REASON_EOF;
        let error = (reason == MPV_END_FILE_REASON_ERROR).then(|| "libmpv 播放失败".to_owned());
        EndFileOutcome::CurrentItemEnded { error, is_eof }
    }

    fn loaded(&mut self) -> bool {
        self.loaded = self.started;
        self.loaded
    }

    fn observe_eof(&mut self, value: Option<&str>) -> bool {
        if !self.loaded {
            return false;
        }
        match value {
            Some("no") => self.eof_reported = false,
            Some("yes") if !self.eof_reported => {
                self.eof_reported = true;
                return true;
            }
            _ => {}
        }
        false
    }
}

struct RawMpvContext {
    desired_paused: AtomicBool,
    file: FileEvents,
    pending_subs: Vec<SubtitleTrack>,
    api: MpvApi,
    handle: *mut MpvHandle,
}

// SAFETY: Access to `RawMpvContext` is strictly serialized via `Mutex`.
unsafe impl Send for RawMpvContext {}

impl RawMpvContext {
    fn paused(&self) -> bool {
        if let Some(queued) = &self.file.pending_legacy_load {
            return queued.start_paused;
        }
        self.desired_paused.load(Ordering::Acquire)
            || self.get_property("pause").as_deref() == Some("yes")
    }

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

    fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        if !self.file.loaded {
            return Vec::new();
        }
        let mut tracks = read_audio_tracks(|key| self.get_property(key));
        if let Some(aid) = self.get_property("aid") {
            let selected = aid.parse::<i32>().ok();
            if selected.is_some() || aid == "no" {
                for track in &mut tracks {
                    track.selected = Some(track.id) == selected;
                }
            }
        }
        tracks
    }

    fn submit_load(&mut self, load: PendingLegacyLoad) -> Result<PlayerState, AppError> {
        let PendingLegacyLoad {
            stream,
            effective_url,
            start_pos_ms,
            start_paused: paused,
        } = load;
        let url = stream.url.trim();
        // Always reset previous stream's HTTP headers first so cookies/Referers NEVER leak across sites!
        let _ = self.set_property("user-agent", "okhttp/3.15");
        let _ = self.set_property("referrer", "");
        let _ = self.set_property("http-header-fields", "");

        if effective_url == url {
            if let Some(ua) = stream
                .headers
                .get("User-Agent")
                .or_else(|| stream.headers.get("user-agent"))
            {
                let _ = self.set_property("user-agent", ua);
            }
            if let Some(referer) = stream
                .headers
                .get("Referer")
                .or_else(|| stream.headers.get("referer"))
            {
                let _ = self.set_property("referrer", referer);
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
                let _ = self.set_property("http-header-fields", &extra_headers.join(","));
            }
        }

        if start_pos_ms > 0 && !stream.is_live {
            let start_secs = format!("+{:.3}", start_pos_ms as f64 / 1000.0);
            let _ = self.set_property("start", &start_secs);
        } else {
            let _ = self.set_property("start", "none");
        }

        // R5-02 + R6-01: Issue `loadfile` BEFORE unpausing so a synchronously rejected load never
        // unpauses a previously paused stream; once `loadfile` commits replacement in libmpv, a
        // non-fatal unpause error keeps the replaced stream Paused instead of misreporting failure.
        self.command(&["loadfile", &effective_url, "replace"])?;
        let expected = self
            .get_property("playlist/0/id")
            .and_then(|id| id.parse().ok());
        let version = self.api.client_version;
        self.file.replace(version, expected);

        let final_state = match self.set_property("pause", if paused { "yes" } else { "no" }) {
            Ok(()) if paused => PlayerState::Paused,
            Ok(()) => PlayerState::Buffering,
            Err(err) => {
                tracing::warn!(
                    target: "core_player",
                    error = %err,
                    "loadfile succeeded but unpause failed; keeping replaced stream paused"
                );
                PlayerState::Paused
            }
        };

        self.desired_paused
            .store(final_state == PlayerState::Paused, Ordering::Release);
        self.pending_subs = stream.subtitles;
        Ok(final_state)
    }

    fn dispatch_pending(&mut self, shared: &Mutex<PlayerState>, failure: Option<&str>) {
        let next = if let Some(load) = self.file.take_pending() {
            self.submit_load(load)
                .unwrap_or_else(|e| PlayerState::Error(e.to_string()))
        } else if let Some(msg) = failure {
            PlayerState::Error(msg.into())
        } else {
            return;
        };
        if let Ok(mut state) = shared.lock() {
            *state = next;
        }
    }

    /// Non-blocking drain of pending `mpv_wait_event(0.0)` queue.
    fn drain_events(&mut self, shared_state: &Mutex<PlayerState>) {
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
                    // Only 1.108+ defines the int64_t playlist_entry_id payload.
                    let id = (self.api.client_version >= START_FILE_ID_API && !ev.data.is_null())
                        .then(|| unsafe { *ev.data.cast::<i64>() });
                    if !self.file.start(id) {
                        self.dispatch_pending(shared_state, None);
                        continue;
                    }
                    let paused = self.paused();
                    if let Ok(mut st) = shared_state.lock() {
                        *st = if paused {
                            PlayerState::Paused
                        } else {
                            PlayerState::Buffering
                        };
                    }
                }
                MPV_EVENT_FILE_LOADED if self.file.loaded() => {
                    let is_paused = self.paused();
                    if let Ok(mut st) = shared_state.lock() {
                        *st = if is_paused {
                            PlayerState::Paused
                        } else {
                            PlayerState::Playing
                        };
                    }
                    // Attach queued external ASS/SRT subtitle tracks AFTER file is actually loaded!
                    let subs_to_add = std::mem::take(&mut self.pending_subs);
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
                    let id = (self.api.client_version >= START_FILE_ID_API)
                        .then(|| unsafe {
                            (*ev.data.cast::<IdentifiedEndFile>()).playlist_entry_id
                        })
                        .filter(|id| *id >= 0);
                    let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                    match self.file.end_file(id, end.reason) {
                        EndFileOutcome::RetiredEntry => {
                            self.dispatch_pending(shared_state, None);
                        }
                        EndFileOutcome::CurrentItemEnded { error, is_eof } => {
                            if let Ok(mut st) = shared_state.lock() {
                                if let Some(prefix) = error {
                                    let msg = self.api.err_text(end.error);
                                    *st = PlayerState::Error(format!("{prefix}: {msg}"));
                                } else if is_eof && !self.file.eof_reported {
                                    self.file.eof_reported = true;
                                    *st = PlayerState::Ended;
                                }
                            }
                            self.dispatch_pending(shared_state, None);
                        }
                        EndFileOutcome::Ignored => {}
                    }
                }
                _ => {}
            }
        }
        if self.file.expired(Instant::now()) {
            // stop is synchronous. Drain events from the cancelled item before
            // submitting another unidentified entry, never after it.
            if self.command(&["stop"]).is_err() {
                self.file = FileEvents::default();
                if let Ok(mut state) = shared_state.lock() {
                    *state = PlayerState::Error("libmpv 无法取消超时的加载".into());
                }
                return;
            }
            loop {
                let ptr = unsafe { wait_fn(self.handle, 0.0) };
                if ptr.is_null() || unsafe { (*ptr).event_id } == MPV_EVENT_NONE {
                    break;
                }
            }
            self.file.retiring_entry = false;
            self.file.aborted_before_start();
            self.dispatch_pending(shared_state, Some("libmpv 等待打开媒体超时"));
        }
        // keep-open=yes retains the last frame without unloading the file. The property
        // must return to "no" (e.g. a backward seek) before another EOF can be reported.
        if self.file.loaded {
            let eof = self.get_property("eof-reached");
            if self.file.observe_eof(eof.as_deref()) {
                if let Ok(mut state) = shared_state.lock() {
                    *state = PlayerState::Ended;
                }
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
    rollback_pause_guard: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    library_path: String,
    shared_state: Arc<Mutex<PlayerState>>,

    stop_flag: Arc<AtomicBool>,
    event_thread: Option<std::thread::JoinHandle<()>>,
    rate: f32,
    volume: u8,
    muted: bool,
    last_position_ms: u64,
    last_duration_ms: u64,
}

impl MpvPlayerBackend {
    /// The UI may impose a new pause while a synchronous loadfile command is in progress.
    pub fn set_rollback_pause_guard(&mut self, guard: impl Fn() -> bool + Send + Sync + 'static) {
        self.rollback_pause_guard = Some(Box::new(guard));
    }

    fn set_transport_paused(&self, paused: bool) -> Result<(), AppError> {
        let mut ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        // Serialize the terminal check with drain_events (context -> state).
        if let PlayerState::Error(message) = self.state() {
            return Err(AppError::Player(format!(
                "当前媒体已失败，请重新加载：{message}"
            )));
        }
        // A queued Play belongs to the next item. Pause must silence the
        // physical output now, before we can acknowledge either item as paused.
        let queued = ctx.file.pending_legacy_load.is_some();
        if paused || !queued {
            ctx.set_property("pause", if paused { "yes" } else { "no" })?;
        }
        if let Some(load) = &mut ctx.file.pending_legacy_load {
            load.start_paused = paused;
        }
        ctx.desired_paused.store(paused, Ordering::Release);
        self.set_state(if paused {
            PlayerState::Paused
        } else if queued {
            PlayerState::Buffering
        } else {
            PlayerState::Playing
        });
        Ok(())
    }

    /// Initializes a real `libmpv` instance with `hwdec=auto-safe`, event draining, and subtitle support.
    pub fn new(config: MpvConfig) -> Result<Self, AppError> {
        let (api, library_path) = MpvApi::load()?;
        Self::with_api(config, api, library_path, |task| {
            std::thread::Builder::new()
                .name("omnibox-mpv-events".into())
                .spawn(task)
        })
    }

    fn with_api(
        config: MpvConfig,
        api: MpvApi,
        library_path: String,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<std::thread::JoinHandle<()>>,
    ) -> Result<Self, AppError> {
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(AppError::Player("mpv_create() returned null".into()));
        }

        let ctx = RawMpvContext {
            desired_paused: AtomicBool::new(false),
            api,
            handle,
            file: FileEvents::default(),
            pending_subs: Vec::new(),
        };
        if ctx.api.wait_event.is_none() {
            return Err(AppError::Player("Missing mpv_wait_event".into()));
        }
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

        let stop_flag = Arc::new(AtomicBool::new(false));

        // Background event pump: prevents libmpv's internal event queue from ever overflowing
        // and attaches deferred subtitles once `MPV_EVENT_FILE_LOADED` fires.
        let pump_ctx = Arc::clone(&shared_ctx);
        let pump_state = Arc::clone(&shared_state);

        let pump_stop = Arc::clone(&stop_flag);
        let event_thread = spawn(Box::new(move || {
            while !pump_stop.load(Ordering::Relaxed) {
                if let Ok(mut guard) = pump_ctx.lock() {
                    guard.drain_events(&pump_state);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }))
        .map_err(|err| AppError::Player(format!("无法启动 libmpv 事件线程: {err}")))?;

        Ok(Self {
            ctx: shared_ctx,
            rollback_pause_guard: None,
            library_path,
            shared_state,

            stop_flag,
            event_thread: Some(event_thread),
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
        let ctx = self.ctx.lock().ok()?;
        if !ctx.file.loaded && matches!(name, "time-pos" | "duration") {
            return None;
        }
        ctx.get_property(name)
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
    fn preserves_stream_on_rejection(&self) -> bool {
        true
    }
    fn is_paused(&self) -> bool {
        self.ctx
            .lock()
            .map(|ctx| ctx.paused())
            .unwrap_or_else(|_| self.state() == PlayerState::Paused)
    }

    fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        self.ctx
            .lock()
            .map(|ctx| ctx.audio_tracks())
            .unwrap_or_default()
    }

    fn load(
        &mut self,
        stream: &PlayableStream,
        start_pos_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError> {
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

        let mut ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;

        // Freeze before loadfile, including a replacement parked behind an older
        // START_FILE. No decoder can advance while the first history write waits.
        let previous_pause = ctx.paused();
        let previous_state = self.state();
        if start_paused {
            ctx.set_property("pause", "yes")?;
        }
        ctx.desired_paused.store(start_paused, Ordering::Release);
        let request = PendingLegacyLoad {
            stream: stream.clone(),
            effective_url,
            start_pos_ms,
            start_paused,
        };
        let final_state = if let Some(load) = ctx.file.enqueue(request) {
            match ctx.submit_load(load) {
                Ok(state) => state,
                Err(err) => {
                    // loadfile did not replace the item. Undo only the transaction's
                    // pre-pause, never a real pause requested during the command.
                    let constrained = self.rollback_pause_guard.as_ref().is_some_and(|f| f());
                    let paused = previous_pause || constrained;
                    ctx.desired_paused.store(paused, Ordering::Release);
                    if start_paused != paused || constrained {
                        if let Err(restore) =
                            ctx.set_property("pause", if paused { "yes" } else { "no" })
                        {
                            ctx.desired_paused.store(start_paused, Ordering::Release);
                            self.set_state(if start_paused {
                                PlayerState::Paused
                            } else {
                                previous_state
                            });
                            return Err(AppError::Player(format!(
                                "{err}，恢复原播放状态失败：{restore}"
                            )));
                        }
                    }
                    self.set_state(
                        if constrained
                            && matches!(
                                previous_state,
                                PlayerState::Playing | PlayerState::Buffering
                            )
                        {
                            PlayerState::Paused
                        } else {
                            previous_state
                        },
                    );
                    return Err(err);
                }
            }
        } else if start_paused {
            PlayerState::Paused
        } else {
            // Do not change headers, start offset, subtitles or issue another
            // loadfile until the older submission has left the START_FILE gate.
            PlayerState::Buffering
        };
        ctx.desired_paused
            .store(final_state == PlayerState::Paused, Ordering::Release);
        self.last_duration_ms = 0;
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
        self.set_transport_paused(false)
    }

    fn pause(&mut self) -> Result<(), AppError> {
        self.set_transport_paused(true)
    }

    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        let mut ctx = self
            .ctx
            .lock()
            .map_err(|_| AppError::Player("libmpv mutex poisoned".into()))?;
        if let Some(load) = &mut ctx.file.pending_legacy_load {
            load.start_pos_ms = pos_ms;
            self.last_position_ms = pos_ms;
            return Ok(());
        }
        let leaving_end = self.state() == PlayerState::Ended
            && (self.last_duration_ms == 0 || pos_ms < self.last_duration_ms);
        if leaving_end {
            ctx.set_property("pause", "yes")?;
        }
        let secs = format!("{:.3}", pos_ms as f64 / 1000.0);
        // R10-HIG-08: Never swallow libmpv seek failures or persist an unconfirmed deferred `start`
        // seek as an arrived position — only update `last_position_ms` once libmpv confirms `seek`.
        ctx.command(&["seek", &secs, "absolute+exact"])?;
        if leaving_end {
            ctx.desired_paused.store(true, Ordering::Release);
            self.set_state(PlayerState::Paused);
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
        if !ctx.file.loaded {
            return Err(AppError::Player("音轨尚未就绪".into()));
        }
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
    pub fail_next_play: bool,
    pub fail_next_seek: bool,
    pub simulated_live_position_ms: Option<u64>,
    pub simulated_live_duration_ms: Option<u64>,
    pub audio_tracks: Vec<AudioTrackOption>,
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
            fail_next_play: false,
            fail_next_seek: false,
            simulated_live_position_ms: None,
            simulated_live_duration_ms: None,
            audio_tracks: Vec::new(),
        }
    }
}

impl PlayerBackend for HeadlessPlayerBackend {
    fn load(
        &mut self,
        stream: &PlayableStream,
        start_pos_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError> {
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
        self.state = if start_paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        };
        self.load_history.push((stream.url.clone(), start_pos_ms));
        Ok(())
    }

    fn play(&mut self) -> Result<(), AppError> {
        if std::mem::take(&mut self.fail_next_play) {
            return Err(AppError::Player("Simulated play failure".into()));
        }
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
        if self.state == PlayerState::Ended
            && self.simulated_live_duration_ms.is_none_or(|d| pos_ms < d)
        {
            self.state = PlayerState::Paused;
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
        for track in &mut self.audio_tracks {
            track.selected = track.id == track_id;
        }
        Ok(())
    }

    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError> {
        self.subtitle_track = track_id;
        Ok(())
    }

    fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        self.audio_tracks.clone()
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
        Self::from_mpv_result(MpvPlayerBackend::new(config))
    }

    pub fn from_mpv_result(result: Result<MpvPlayerBackend, AppError>) -> Self {
        match result {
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
    fn preserves_stream_on_rejection(&self) -> bool {
        self.is_mpv()
    }
    fn is_paused(&self) -> bool {
        match self {
            Self::Mpv(b) => b.is_paused(),
            Self::Headless(b) => b.is_paused(),
        }
    }

    fn load(
        &mut self,
        stream: &PlayableStream,
        start_pos_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError> {
        match self {
            Self::Mpv(b) => b.load(stream, start_pos_ms, start_paused),
            Self::Headless(b) => b.load(stream, start_pos_ms, start_paused),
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

    fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        match self {
            Self::Mpv(b) => b.audio_tracks(),
            Self::Headless(b) => b.audio_tracks(),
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

    // Exercise the real event pump without depending on the local libmpv ABI or its scheduling.
    thread_local! {
        static TRANSPORT_LOG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        static PAUSE_WRITES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        static REJECT_NEXT_LOAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static REJECT_NEXT_PAUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static DESTROYED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    unsafe extern "C" fn fake_create() -> *mut MpvHandle {
        Box::into_raw(Box::new(
            std::collections::VecDeque::<*const MpvEvent>::new(),
        ))
        .cast()
    }
    unsafe extern "C" fn fake_destroy(handle: *mut MpvHandle) {
        drop(unsafe {
            Box::from_raw(handle.cast::<std::collections::VecDeque<*const MpvEvent>>())
        });
        DESTROYED.with(|n| n.set(n.get() + 1));
    }
    unsafe extern "C" fn fake_wait(handle: *mut MpvHandle, _: f64) -> *const MpvEvent {
        let queue = unsafe { &mut *handle.cast::<std::collections::VecDeque<*const MpvEvent>>() };
        queue.pop_front().unwrap_or(ptr::null())
    }
    fn fake_api() -> MpvApi {
        unsafe extern "C" fn init(_: *mut MpvHandle) -> c_int {
            0
        }
        unsafe extern "C" fn set(
            _: *mut MpvHandle,
            key: *const c_char,
            value: *const c_char,
        ) -> c_int {
            if unsafe { std::ffi::CStr::from_ptr(key) } == c"pause" {
                let value = unsafe { std::ffi::CStr::from_ptr(value) }
                    .to_string_lossy()
                    .into_owned();
                TRANSPORT_LOG.with_borrow_mut(|log| log.push(format!("pause={value}")));
                PAUSE_WRITES.with_borrow_mut(|writes| writes.push(value));
                if REJECT_NEXT_PAUSE.replace(false) {
                    return -1;
                }
            }
            0
        }
        unsafe extern "C" fn get(_: *mut MpvHandle, _: *const c_char) -> *mut c_char {
            ptr::null_mut()
        }
        unsafe extern "C" fn command(_: *mut MpvHandle, args: *const *const c_char) -> c_int {
            if unsafe { std::ffi::CStr::from_ptr(*args) } == c"loadfile" {
                let url = unsafe { std::ffi::CStr::from_ptr(*args.add(1)) }.to_string_lossy();
                TRANSPORT_LOG.with_borrow_mut(|log| log.push(format!("loadfile={url}")));
                if REJECT_NEXT_LOAD.replace(false) {
                    return -1;
                }
            }
            0
        }
        unsafe extern "C" fn free(_: *mut c_void) {}
        unsafe extern "C" fn error(_: c_int) -> *const c_char {
            c"decoder".as_ptr()
        }
        MpvApi {
            _lib: None,
            client_version: START_FILE_ID_API,
            create: fake_create,
            initialize: init,
            set_option_string: set,
            set_property_string: set,
            get_property_string: get,
            command,
            wait_event: Some(fake_wait),
            free,
            terminate_destroy: fake_destroy,
            error_string: error,
        }
    }
    #[test]
    fn missing_wait_event_rejects_backend_and_destroys_handle() {
        let mut api = fake_api();
        api.wait_event = None;
        let before = DESTROYED.get();
        let res = MpvPlayerBackend::with_api(MpvConfig::headless(), api, String::new(), |_| {
            panic!("must not spawn")
        });
        assert!(matches!(res, Err(AppError::Player(_))));
        assert_eq!(DESTROYED.get(), before + 1);
    }
    #[test]
    fn pump_spawn_failure_destroys_initialized_handle() {
        let before = DESTROYED.get();
        let res =
            MpvPlayerBackend::with_api(MpvConfig::headless(), fake_api(), String::new(), |_| {
                Err(std::io::Error::other("thread limit"))
            });
        assert!(matches!(res, Err(AppError::Player(_))));
        assert_eq!(DESTROYED.get(), before + 1);
    }
    fn drain_one(backend: &MpvPlayerBackend, kind: c_int, id: i64, reason: c_int) {
        pump_event(&backend.ctx, &backend.shared_state, kind, id, reason);
    }

    fn pump_event(
        ctx: &Mutex<RawMpvContext>,
        shared: &Mutex<PlayerState>,
        kind: c_int,
        id: i64,
        reason: c_int,
    ) {
        let mut ctx = ctx.lock().unwrap();
        let mut payload = IdentifiedEndFile {
            end: MpvEventEndFile { reason, error: -1 },
            playlist_entry_id: id,
        };
        let data = if kind == MPV_EVENT_START_FILE {
            ptr::addr_of_mut!(payload.playlist_entry_id).cast()
        } else {
            ptr::addr_of_mut!(payload).cast()
        };
        let ev = MpvEvent {
            event_id: kind,
            error: 0,
            reply_userdata: 0,
            data,
        };
        unsafe {
            (*ctx
                .handle
                .cast::<std::collections::VecDeque<*const MpvEvent>>())
            .push_back(&ev)
        };
        ctx.drain_events(shared);
    }
    #[tokio::test]
    async fn retired_end_before_start_never_poisons_poll_or_queued_replacement() {
        for api_version in [0, START_FILE_ID_API] {
            for reason in [0, 2, MPV_END_FILE_REASON_ERROR] {
                let mut api = fake_api();
                api.client_version = api_version;
                let backend =
                    MpvPlayerBackend::with_api(MpvConfig::headless(), api, String::new(), |_| {
                        Ok(std::thread::spawn(|| {}))
                    })
                    .unwrap();
                let mut ctrl = crate::PlayerController::new(backend, None);
                ctrl.backend_mut()
                    .load(&pending("A").stream, 0, false)
                    .unwrap();
                drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 1, 0);
                drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 1, 0);
                ctrl.backend_mut()
                    .load(&pending("B").stream, 0, false)
                    .unwrap();
                drain_one(ctrl.backend_mut(), MPV_EVENT_END_FILE, 1, reason);
                assert_eq!(
                    ctrl.poll_live_backend_progress().await.2,
                    PlayerState::Buffering
                );
                drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 2, 0);
                drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 2, 0);
                assert_eq!(
                    ctrl.poll_live_backend_progress().await.2,
                    PlayerState::Playing
                );
                ctrl.backend_mut()
                    .load(&pending("C").stream, 0, false)
                    .unwrap();
                ctrl.backend_mut()
                    .load(&pending("D").stream, 0, false)
                    .unwrap();
                drain_one(ctrl.backend_mut(), MPV_EVENT_END_FILE, 2, 2);
                if reason == 2 {
                    ctrl.backend_mut()
                        .ctx
                        .lock()
                        .unwrap()
                        .file
                        .legacy_in_flight
                        .as_mut()
                        .unwrap()
                        .started_at -= Duration::from_millis(1501);
                    drain_one(ctrl.backend_mut(), MPV_EVENT_NONE, 0, 0);
                } else {
                    drain_one(ctrl.backend_mut(), MPV_EVENT_END_FILE, 3, reason);
                }
                assert_eq!(
                    ctrl.poll_live_backend_progress().await.2,
                    PlayerState::Buffering
                );
                drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 4, 0);
                drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 4, 0);
                if api_version != 0 {
                    drain_one(
                        ctrl.backend_mut(),
                        MPV_EVENT_END_FILE,
                        3,
                        MPV_END_FILE_REASON_ERROR,
                    );
                }
                assert_eq!(
                    ctrl.poll_live_backend_progress().await.2,
                    PlayerState::Playing
                );
                drain_one(
                    ctrl.backend_mut(),
                    MPV_EVENT_END_FILE,
                    4,
                    MPV_END_FILE_REASON_ERROR,
                );
                assert!(matches!(
                    ctrl.poll_live_backend_progress().await.2,
                    PlayerState::Error(_)
                ));
            }
        }
    }
    #[tokio::test]
    async fn renewal_pause_survives_start_file_before_sqlite_flush_and_loaded_poll() {
        let backend =
            MpvPlayerBackend::with_api(MpvConfig::headless(), fake_api(), String::new(), |_| {
                Ok(std::thread::spawn(|| {}))
            })
            .unwrap();
        let db = core_storage::Storage::open_in_memory().unwrap();
        let mut ctrl = crate::PlayerController::new(backend, Some(db.clone()));
        let session = crate::PlaybackSession {
            site_key: "s".into(),
            vod_id: "a".into(),
            title: "A".into(),
            poster: None,
            play_flag: "hd".into(),
            episode_index: 0,
            episode_name: "1".into(),
            intro_skip_ms: 0,
            outro_skip_ms: 0,
        };
        ctrl.load_vod(session, pending("a").stream, 47_000, 120_000)
            .await
            .unwrap();
        drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 1, 0);
        drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 1, 0);
        ctrl.reload_vod(pending("renewed").stream, 47_000, 120_000)
            .await
            .unwrap();
        ctrl.backend_mut().pause().unwrap();
        drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 2, 0);
        ctrl.flush_progress_to_storage().await.unwrap();
        assert_eq!(
            db.get_history("s", "a").await.unwrap().unwrap().position_ms,
            47_000
        );
        assert!(ctrl.is_paused());
        assert_eq!(ctrl.state(), PlayerState::Paused);
        drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 2, 0);
        assert_eq!(
            ctrl.poll_live_backend_progress().await.2,
            PlayerState::Paused
        );
        ctrl.play().unwrap();
        assert!(!ctrl.is_paused());
        assert_eq!(ctrl.state(), PlayerState::Playing);
    }

    // Hold the sole SQLite blocking thread while pumping both real event handlers.
    // This makes the normally short backend-load / initial-history gap deterministic.
    fn paused_admission_before_history(renewal: bool, autoplay: bool) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let backend = MpvPlayerBackend::with_api(
                MpvConfig::headless(),
                fake_api(),
                String::new(),
                |_| Ok(std::thread::spawn(|| {})),
            )
            .unwrap();
            let ctx = backend.ctx.clone();
            let shared = backend.shared_state.clone();
            let db = core_storage::Storage::open_in_memory().unwrap();
            let mut ctrl = crate::PlayerController::new(backend, Some(db.clone()));
            let mut session = crate::PlaybackSession {
                site_key: "s".into(),
                vod_id: "a".into(),
                title: "A".into(),
                poster: None,
                play_flag: "hd".into(),
                episode_index: 0,
                episode_name: "1".into(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            };
            ctrl.load_vod(session.clone(), pending("a").stream, 47_000, 120_000)
                .await
                .unwrap();
            drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 1, 0);
            drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 1, 0);
            ctrl.backend_mut().pause().unwrap();
            PAUSE_WRITES.with_borrow_mut(Vec::clear);
            let (release, wait) = std::sync::mpsc::channel();
            let (started, ready) = tokio::sync::oneshot::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                let _ = started.send(());
                let _ = wait.recv_timeout(Duration::from_secs(5));
            });
            ready.await.unwrap();
            {
                let mut load = std::pin::pin!(async {
                    if renewal {
                        ctrl.reload_vod_with_pause(pending("renewed").stream, 47_000, 120_000, true)
                            .await
                    } else {
                        session.episode_index = 1;
                        ctrl.load_vod_with_pause(
                            session,
                            pending("b").stream,
                            47_000,
                            120_000,
                            !autoplay,
                        )
                        .await
                    }
                });
                std::future::poll_fn(|cx| {
                    assert!(std::future::Future::poll(load.as_mut(), cx).is_pending());
                    std::task::Poll::Ready(())
                })
                .await;
                assert_eq!(*shared.lock().unwrap(), PlayerState::Paused);
                for event in [MPV_EVENT_START_FILE, MPV_EVENT_FILE_LOADED] {
                    pump_event(&ctx, &shared, event, 2, 0);
                    assert_eq!(*shared.lock().unwrap(), PlayerState::Paused);
                    assert!(ctx.lock().unwrap().paused());
                }
                PAUSE_WRITES.with_borrow(|writes| {
                    assert!(!writes.is_empty());
                    assert!(writes.iter().all(|value| value == "yes"), "{writes:?}");
                });
                release.send(()).unwrap();
                blocker.await.unwrap();
                load.await.unwrap();
            }
            PAUSE_WRITES.with_borrow(|writes| {
                assert!(!writes.is_empty());
                assert_eq!(
                    writes.iter().filter(|v| *v == "no").count(),
                    usize::from(autoplay)
                );
            });
            assert_eq!(ctrl.position_ms(), 47_000);
            assert_eq!(ctrl.is_paused(), !autoplay);
            assert_eq!(
                db.get_history("s", "a")
                    .await
                    .unwrap()
                    .unwrap()
                    .episode_index,
                i32::from(!renewal)
            );
        });
    }

    #[test]
    fn paused_renewal_never_unpauses_before_first_sqlite_write() {
        paused_admission_before_history(true, false);
    }

    #[test]
    fn paused_episode_never_unpauses_before_first_sqlite_write() {
        paused_admission_before_history(false, false);
    }

    #[test]
    fn autoplay_unpauses_only_after_first_sqlite_write_and_loaded_event() {
        paused_admission_before_history(false, true);
    }

    fn pending(url: &str) -> PendingLegacyLoad {
        PendingLegacyLoad {
            stream: PlayableStream {
                url: url.to_owned(),
                headers: HashMap::new(),
                subtitles: vec![],
                danmaku: vec![],
                is_live: false,
            },
            effective_url: url.to_owned(),
            start_pos_ms: 4700,
            start_paused: false,
        }
    }

    fn recording_backend(api_version: c_ulong) -> MpvPlayerBackend {
        let mut api = fake_api();
        api.client_version = api_version;
        let backend = MpvPlayerBackend::with_api(MpvConfig::headless(), api, String::new(), |_| {
            Ok(std::thread::spawn(|| {}))
        })
        .unwrap();
        TRANSPORT_LOG.with_borrow_mut(Vec::clear);
        PAUSE_WRITES.with_borrow_mut(Vec::clear);
        backend
    }

    fn rejected_prepaused_load(originally_paused: bool, interrupt: bool) {
        let mut backend = recording_backend(START_FILE_ID_API);
        backend
            .load(&pending("A").stream, 0, originally_paused)
            .unwrap();
        drain_one(&backend, MPV_EVENT_START_FILE, 1, 0);
        drain_one(&backend, MPV_EVENT_FILE_LOADED, 1, 0);
        let was = if originally_paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        };
        assert_eq!(backend.state(), was);
        backend.set_rollback_pause_guard(move || {
            assert!(TRANSPORT_LOG.with_borrow(|log| log.last().unwrap() == "loadfile=B"));
            interrupt
        });
        TRANSPORT_LOG.with_borrow_mut(Vec::clear);
        REJECT_NEXT_LOAD.set(true);
        assert!(backend.load(&pending("B").stream, 0, true).is_err());
        let paused = originally_paused || interrupt;
        assert_eq!(
            backend.state(),
            if paused {
                PlayerState::Paused
            } else {
                PlayerState::Playing
            }
        );
        assert_eq!(backend.is_paused(), paused);
        assert!(backend.ctx.lock().unwrap().file.loaded);
        TRANSPORT_LOG.with_borrow(|log| {
            assert_eq!(&log[..2], ["pause=yes", "loadfile=B"]);
            assert_eq!(
                log.iter().filter(|s| *s == "pause=no").count(),
                usize::from(!paused)
            );
        });
    }
    #[test]
    fn rejected_prepaused_replacement_restores_playing_item() {
        rejected_prepaused_load(false, false);
    }
    #[test]
    fn rejected_prepaused_replacement_preserves_original_pause() {
        rejected_prepaused_load(true, false);
    }
    #[test]
    fn rejected_prepaused_replacement_obeys_new_pause_during_load() {
        rejected_prepaused_load(false, true);
    }

    fn queued_live_pause(fail: bool) {
        let mut backend = recording_backend(0);
        for url in ["live-A", "live-B"] {
            let mut item = pending(url).stream;
            item.is_live = true;
            backend.load(&item, 0, false).unwrap();
        }
        TRANSPORT_LOG.with_borrow_mut(Vec::clear);
        REJECT_NEXT_PAUSE.set(fail);
        assert_eq!(backend.pause().is_err(), fail);
        assert_eq!(backend.is_paused(), !fail);
        assert_eq!(
            backend
                .ctx
                .lock()
                .unwrap()
                .desired_paused
                .load(Ordering::Acquire),
            !fail
        );
        backend.play().unwrap();
        TRANSPORT_LOG.with_borrow(|log| assert_eq!(log, &["pause=yes"]));
        drain_one(&backend, MPV_EVENT_START_FILE, 1, 0);
        TRANSPORT_LOG
            .with_borrow(|log| assert_eq!(log, &["pause=yes", "loadfile=live-B", "pause=no"]));
    }
    #[test]
    fn queued_live_pause_silences_old_handle_before_deferred_play() {
        queued_live_pause(false);
    }
    #[test]
    fn queued_live_pause_write_failure_is_not_acknowledged() {
        queued_live_pause(true);
    }

    #[test]
    fn queued_legacy_play_only_unpauses_after_replacement_loadfile() {
        let mut backend = recording_backend(0);
        backend.load(&pending("A").stream, 0, true).unwrap();
        backend.load(&pending("B").stream, 0, true).unwrap();
        backend.play().unwrap();
        assert!(!backend.is_paused());
        backend.pause().unwrap();
        assert!(backend.is_paused());
        backend.play().unwrap();
        assert_eq!(backend.state(), PlayerState::Buffering);
        TRANSPORT_LOG.with_borrow(|log| {
            assert!(
                !log.iter().any(|v| v == "loadfile=B" || v == "pause=no"),
                "{log:?}"
            );
        });
        drain_one(&backend, MPV_EVENT_START_FILE, 1, 0);
        TRANSPORT_LOG.with_borrow(|log| {
            assert_eq!(&log[log.len() - 2..], ["loadfile=B", "pause=no"]);
            assert_eq!(log.iter().filter(|v| *v == "pause=no").count(), 1);
        });
        drain_one(&backend, MPV_EVENT_END_FILE, 1, 2);
        drain_one(&backend, MPV_EVENT_START_FILE, 2, 0);
        drain_one(&backend, MPV_EVENT_FILE_LOADED, 2, 0);
        assert_eq!(backend.state(), PlayerState::Playing);
    }

    #[test]
    fn paused_load_rejects_transport_after_current_error_but_ignores_retired_error() {
        let mut backend = recording_backend(START_FILE_ID_API);
        backend.load(&pending("A").stream, 0, true).unwrap();
        drain_one(&backend, MPV_EVENT_START_FILE, 1, 0);
        backend.load(&pending("B").stream, 0, true).unwrap();
        drain_one(&backend, MPV_EVENT_END_FILE, 1, MPV_END_FILE_REASON_ERROR);
        assert_eq!(backend.state(), PlayerState::Paused);
        drain_one(&backend, MPV_EVENT_START_FILE, 2, 0);
        drain_one(&backend, MPV_EVENT_END_FILE, 2, MPV_END_FILE_REASON_ERROR);
        let error = backend.state();
        assert!(matches!(error, PlayerState::Error(_)));
        PAUSE_WRITES.with_borrow_mut(Vec::clear);
        assert!(backend.play().is_err());
        assert!(backend.pause().is_err());
        assert_eq!(backend.state(), error);
        PAUSE_WRITES.with_borrow(|writes| assert!(writes.is_empty()));
    }

    fn paused_live_submission(url: &str) {
        let mut ctrl = crate::PlayerController::new(recording_backend(START_FILE_ID_API), None);
        ctrl.load_live_with_pause(pending("A").stream, true)
            .unwrap();
        drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 1, 0);
        drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 1, 0);
        ctrl.load_live_with_pause(pending(url).stream, true)
            .unwrap();
        drain_one(ctrl.backend_mut(), MPV_EVENT_END_FILE, 1, 2);
        drain_one(ctrl.backend_mut(), MPV_EVENT_START_FILE, 2, 0);
        drain_one(ctrl.backend_mut(), MPV_EVENT_FILE_LOADED, 2, 0);
        assert!(ctrl.is_paused());
        assert_eq!(ctrl.state(), PlayerState::Paused);
        PAUSE_WRITES
            .with_borrow(|writes| assert!(!writes.is_empty() && writes.iter().all(|v| v == "yes")));
        ctrl.play().unwrap();
        assert_eq!(ctrl.state(), PlayerState::Playing);
        PAUSE_WRITES.with_borrow(|writes| assert_eq!(writes.last().unwrap(), "no"));
    }
    #[test]
    fn paused_live_channel_admission_has_no_unpause_until_play() {
        paused_live_submission("other-channel");
    }
    #[test]
    fn paused_live_backup_line_admission_has_no_unpause_until_play() {
        paused_live_submission("backup-line");
    }

    #[test]
    fn legacy_replaces_serialize_before_start_and_reject_retired_loaded() {
        for api in [0, START_FILE_ID_API - 1, START_FILE_ID_API] {
            let mut f = FileEvents::default();
            assert!(f.enqueue(pending("A")).is_some());
            f.replace(api, Some(21));
            assert!(f.enqueue(pending("B")).is_none());
            assert!(f.take_pending().is_none());
            assert!(!f.start(None));
            let second = f.take_pending().unwrap();
            assert_eq!(second.effective_url, "B");
            f.replace(api, Some(22));
            assert!(!f.loaded());
            assert!(f.aborted_before_start()); // A's END_FILE
            assert!(f.start(None));
            assert!(f.loaded());
            assert!(f.enqueue(pending("C")).is_some());
            f.replace(api, Some(23));
            assert!(!f.loaded());
            assert!(f.start(None) && f.loaded());
        }
    }

    #[test]
    fn legacy_abort_and_timeout_dispatch_only_latest_load() {
        for timeout in [false, true] {
            let mut f = FileEvents::default();
            f.replace(0, None);
            assert!(f.enqueue(pending("B")).is_none());
            assert!(f.enqueue(pending("C")).is_none());
            if timeout {
                assert!(!f.expired(Instant::now()));
                assert!(f.expired(Instant::now() + Duration::from_secs(2)));
            }
            assert!(f.aborted_before_start());
            assert!(!f.loaded());
            let request = f.take_pending().unwrap();
            assert_eq!(
                (request.effective_url.as_str(), request.start_pos_ms),
                ("C", 4700)
            );
            assert!(f.take_pending().is_none());
            f.replace(0, None);
            assert!(f.start(None) && f.loaded());
        }
    }

    #[test]
    fn keep_open_eof_fires_once_per_loaded_entry_and_rearms_after_seek() {
        let mut file = FileEvents::default();
        file.replace(START_FILE_ID_API, Some(2));
        assert!(!file.observe_eof(Some("yes")));
        assert!(!file.start(Some(1)));
        assert!(!file.loaded());
        assert!(file.start(Some(2)));
        assert!(file.loaded());
        assert!(file.observe_eof(Some("yes")));
        assert!(!file.observe_eof(None));
        assert!(!file.observe_eof(Some("yes")));
        assert!(!file.observe_eof(Some("no")));
        assert!(file.observe_eof(Some("yes")));
        file.replace(START_FILE_ID_API, Some(3));
        assert!(!file.observe_eof(Some("yes")));
    }

    #[test]
    fn late_file_loaded_requires_matching_playlist_entry() {
        let mut events = FileEvents::default();
        events.replace(START_FILE_ID_API, Some(22));
        assert!(!events.start(Some(21)));
        assert!(!events.loaded());
        assert!(events.start(Some(22)));
        assert!(!events.loaded);
        assert!(events.loaded());
        events.replace(START_FILE_ID_API, Some(23));
        assert!(!events.start(Some(22)));
        assert!(!events.loaded());
    }

    #[test]
    fn audio_tracks_filter_json_and_switch_by_id_without_reloading() {
        let raw = r#"[null,{"type":"video","id":1},{"type":"audio","id":7,"title":"国语","lang":"zh","selected":true},
            {"type":"audio","id":9},{"type":"sub","id":1},{"type":"audio","id":4294967297},{"type":"audio"}]"#;
        let mut backend = HeadlessPlayerBackend::new();
        assert!(backend.audio_tracks().is_empty());
        backend.audio_tracks = read_audio_tracks(|_| Some(raw.to_owned()));
        let mut ctrl = crate::PlayerController::new(backend, None);
        let tracks = ctrl.audio_tracks();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].title, "国语");
        assert_eq!(tracks[0].lang, "zh");
        assert!(tracks[0].selected);
        assert_eq!(tracks[1].title, "");
        ctrl.set_audio_track(9).unwrap();
        assert!(!ctrl.audio_tracks()[0].selected && ctrl.audio_tracks()[1].selected);
    }

    #[test]
    fn mpv_non_json_track_list_falls_back_to_indexed_properties() {
        assert!(read_audio_tracks(|_| None).is_empty());
        assert!(read_audio_tracks(|_| Some("invalid".into())).is_empty());
        let tracks = read_audio_tracks(|key| {
            Some(
                match key {
                    "track-list/count" => "2",
                    "track-list/0/type" => "video",
                    "track-list/1/type" => "audio",
                    "track-list/1/id" => "5",
                    "track-list/1/selected" => "yes",
                    _ => return None,
                }
                .to_string(),
            )
        });
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 5);
        assert!(tracks[0].selected);
    }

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
