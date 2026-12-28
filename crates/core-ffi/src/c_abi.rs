//! C-ABI foreign function exports for HarmonyOS / iOS / Android native hosts.
//!
//! Every exported function catches Rust panics, returns a NUL-terminated UTF-8 JSON
//! envelope (`{"ok":true,"data":...}` or `{"ok":false,"error":"..."}`), and callers
//! release returned strings via [`omnibox_free_string`].

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, OnceLock, RwLock};

use serde::Serialize;
use tokio::runtime::Runtime;

use crate::service::OmniBoxCore;

/// Streaming callback signature for [`omnibox_search_stream`].
/// `event_json` is a borrowed UTF-8 JSON string valid for the duration of the callback.
pub type SearchEventCallback = extern "C" fn(event_json: *const c_char, user_data: *mut c_void);

struct SendUserData(*mut c_void);
// SAFETY: Caller guarantees `user_data` pointer remains valid for the synchronous duration of `omnibox_search_stream`.
unsafe impl Send for SendUserData {}
unsafe impl Sync for SendUserData {}

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("initialize core-ffi Tokio runtime")
    })
}

fn core_slot() -> &'static RwLock<Option<Arc<OmniBoxCore>>> {
    static CORE: OnceLock<RwLock<Option<Arc<OmniBoxCore>>>> = OnceLock::new();
    CORE.get_or_init(|| RwLock::new(None))
}

fn get_core() -> Result<Arc<OmniBoxCore>, String> {
    core_slot()
        .read()
        .map_err(|_| "core-ffi state lock poisoned".to_string())?
        .clone()
        .ok_or_else(|| "OmniBoxCore not initialized; call omnibox_init_app() first".to_string())
}

#[derive(Serialize)]
struct FfiOk<T: Serialize> {
    ok: bool,
    data: T,
}

#[derive(Serialize)]
struct FfiErr {
    ok: bool,
    error: String,
}

fn into_c_json<T: Serialize>(res: Result<T, String>) -> *mut c_char {
    let json = match res {
        Ok(data) => serde_json::to_string(&FfiOk { ok: true, data })
            .unwrap_or_else(|e| format!(r#"{{"ok":false,"error":"serialization error: {e}"}}"#)),
        Err(error) => serde_json::to_string(&FfiErr { ok: false, error })
            .unwrap_or_else(|_| r#"{"ok":false,"error":"unknown error"}"#.to_string()),
    };
    let sanitized = json.replace('\0', "");
    CString::new(sanitized)
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"nul error"}"#).unwrap())
        .into_raw()
}

unsafe fn read_c_str(ptr: *const c_char, name: &str) -> Result<String, String> {
    if ptr.is_null() {
        return Err(format!("Null pointer passed for '{name}'"));
    }
    // SAFETY: Caller provides a valid NUL-terminated C string.
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map(ToOwned::to_owned)
        .map_err(|e| format!("Invalid UTF-8 in '{name}': {e}"))
}

fn ffi_guard<T: Serialize>(f: impl FnOnce() -> Result<T, String>) -> *mut c_char {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => into_c_json(res),
        Err(_) => into_c_json::<()>(Err("Panic caught at FFI boundary".to_string())),
    }
}

/// Frees a JSON string previously allocated and returned by any `omnibox_*` FFI function.
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by this library and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn omnibox_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: Reclaims the CString allocated via `CString::into_raw`.
        drop(unsafe { CString::from_raw(ptr) });
    }
}

/// Initializes the OmniBox core engine with `data_dir`.
///
/// # Safety
/// `data_dir` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_init_app(data_dir: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let dir = unsafe { read_c_str(data_dir, "data_dir") }?;
        let (core, info) = runtime()
            .block_on(OmniBoxCore::init_app(dir))
            .map_err(|e| e.to_string())?;
        let mut slot = core_slot()
            .write()
            .map_err(|_| "core-ffi state lock poisoned".to_string())?;
        *slot = Some(Arc::new(core));
        Ok(info)
    })
}

/// Fetches, parses, persists, and activates a TVBox / CatVod subscription URL.
///
/// # Safety
/// `url` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_sync_repo(url: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let url_str = unsafe { read_c_str(url, "url") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.sync_repo(&url_str))
            .map_err(|e| e.to_string())
    })
}

/// Fetches, parses, persists, and activates a subscription URL with an optional custom name.
///
/// # Safety
/// `url` must be a valid NUL-terminated UTF-8 string; `custom_name` may be null or UTF-8.
#[no_mangle]
pub unsafe extern "C" fn omnibox_sync_repo_named(
    url: *const c_char,
    custom_name: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let url_str = unsafe { read_c_str(url, "url") }?;
        let name_opt = if custom_name.is_null() {
            None
        } else {
            let s = unsafe { read_c_str(custom_name, "custom_name") }?;
            if s.trim().is_empty() {
                None
            } else {
                Some(s)
            }
        };
        let core = get_core()?;
        runtime()
            .block_on(core.sync_repo_with_name(&url_str, name_opt.as_deref()))
            .map_err(|e| e.to_string())
    })
}

/// Activates a saved repository by its ID.
///
/// # Safety
/// `repo_id` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_activate_repo(repo_id: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let id = unsafe { read_c_str(repo_id, "repo_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.activate_repo(&id))
            .map_err(|e| e.to_string())
    })
}

/// Renames a saved repository by its ID.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_rename_repo(
    repo_id: *const c_char,
    new_name: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let id = unsafe { read_c_str(repo_id, "repo_id") }?;
        let name = unsafe { read_c_str(new_name, "new_name") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.rename_repo(&id, &name))
            .map_err(|e| e.to_string())
    })
}

/// Deletes a saved repository by its ID and returns the updated state snapshot.
///
/// # Safety
/// `repo_id` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_delete_repo(repo_id: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let id = unsafe { read_c_str(repo_id, "repo_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.delete_repo(&id))
            .map_err(|e| e.to_string())
    })
}

/// Fetches home categories and featured VOD cards for `site_key`.
///
/// # Safety
/// `site_key` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_home(site_key: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let key = unsafe { read_c_str(site_key, "site_key") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.get_home(&key))
            .map_err(|e| e.to_string())
    })
}

/// Executes concurrent aggregate search and delivers each `SearchEvent` as JSON to `callback`.
///
/// # Safety
/// `keyword` must be a valid NUL-terminated UTF-8 string; `user_data` must remain valid until return.
#[no_mangle]
pub unsafe extern "C" fn omnibox_search_stream(
    keyword: *const c_char,
    page: u32,
    callback: Option<SearchEventCallback>,
    user_data: *mut c_void,
) -> *mut c_char {
    ffi_guard(|| {
        let kw = unsafe { read_c_str(keyword, "keyword") }?;
        let core = get_core()?;
        let wrapped_ud = Arc::new(SendUserData(user_data));

        runtime()
            .block_on(core.search_stream(&kw, page, move |ev| {
                if let Some(cb) = callback {
                    if let Ok(json) = serde_json::to_string(&ev) {
                        if let Ok(c_str) = CString::new(json.replace('\0', "")) {
                            cb(c_str.as_ptr(), wrapped_ud.0);
                        }
                    }
                }
            }))
            .map_err(|e| e.to_string())
    })
}

/// Fetches VOD detail & play sources for `(site_key, vod_id)`.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_detail(
    site_key: *const c_char,
    vod_id: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let key = unsafe { read_c_str(site_key, "site_key") }?;
        let vid = unsafe { read_c_str(vod_id, "vod_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.get_detail(&key, &vid))
            .map_err(|e| e.to_string())
    })
}

/// Resolves an episode URL into a playable stream with headers & subtitles.
///
/// # Safety
/// All three arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_resolve_play(
    site_key: *const c_char,
    flag: *const c_char,
    url: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let key = unsafe { read_c_str(site_key, "site_key") }?;
        let f = unsafe { read_c_str(flag, "flag") }?;
        let u = unsafe { read_c_str(url, "url") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.resolve_play(&key, &f, &u))
            .map_err(|e| e.to_string())
    })
}

/// Saves a `WatchHistory` JSON record into SQLite.
///
/// # Safety
/// `history_json` must be a valid NUL-terminated UTF-8 JSON string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_save_history(history_json: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let json = unsafe { read_c_str(history_json, "history_json") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.save_history(&json))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Lists watch history ordered by `updated_at DESC`.
#[no_mangle]
pub extern "C" fn omnibox_list_history(limit: u32, offset: u32) -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.list_history(limit as usize, offset as usize))
            .map_err(|e| e.to_string())
    })
}

/// Executes bidirectional WebDAV LWW sync using JSON config.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_sync_webdav(
    config_json: *const c_char,
    device_id: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let cfg = unsafe { read_c_str(config_json, "config_json") }?;
        let dev = unsafe { read_c_str(device_id, "device_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.sync_webdav(&cfg, &dev))
            .map_err(|e| e.to_string())
    })
}

/// Returns active repository config (sites + live sources) and stored repo records.
#[no_mangle]
pub extern "C" fn omnibox_get_state() -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.get_state())
            .map_err(|e| e.to_string())
    })
}

/// Fetches paginated category VOD items for `(site_key, tid, page)`.
///
/// # Safety
/// Both string arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_category(
    site_key: *const c_char,
    tid: *const c_char,
    page: u32,
) -> *mut c_char {
    ffi_guard(|| {
        let key = unsafe { read_c_str(site_key, "site_key") }?;
        let cat = unsafe { read_c_str(tid, "tid") }?;
        let core = get_core()?;
        let empty = std::collections::HashMap::new();
        runtime()
            .block_on(core.get_category(&key, &cat, page, &empty))
            .map_err(|e| e.to_string())
    })
}

/// Executes concurrent aggregate search and returns all results as one JSON payload.
///
/// # Safety
/// `keyword` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_search_json(keyword: *const c_char, page: u32) -> *mut c_char {
    ffi_guard(|| {
        let kw = unsafe { read_c_str(keyword, "keyword") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.search_collect(&kw, page))
            .map_err(|e| e.to_string())
    })
}

/// Lists saved favorites ordered by `created_at DESC`.
#[no_mangle]
pub extern "C" fn omnibox_list_favorites(limit: u32, offset: u32) -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.list_favorites(limit as usize, offset as usize))
            .map_err(|e| e.to_string())
    })
}

/// Toggles a `FavoriteItem` JSON record in SQLite (`true` = favorited, `false` = removed).
///
/// # Safety
/// `favorite_json` must be a valid NUL-terminated UTF-8 JSON string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_toggle_favorite(favorite_json: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let json = unsafe { read_c_str(favorite_json, "favorite_json") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.toggle_favorite(&json))
            .map_err(|e| e.to_string())
    })
}

/// Fetches and parses a remote IPTV M3U or TVBox TXT playlist into channel groups.
///
/// # Safety
/// `url` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_load_live(url: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let u = unsafe { read_c_str(url, "url") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.load_live_playlist(&u))
            .map_err(|e| e.to_string())
    })
}

/// Persists the preferred Home Site key for a repository.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_set_home_site(
    repo_id: *const c_char,
    site_key: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let rid = unsafe { read_c_str(repo_id, "repo_id") }?;
        let sk = unsafe { read_c_str(site_key, "site_key") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.set_home_site(&rid, &sk))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Reads an arbitrary KV setting from SQLite.
///
/// # Safety
/// `key` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_kv(key: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let k = unsafe { read_c_str(key, "key") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.get_kv(&k))
            .map_err(|e| e.to_string())
    })
}

/// Persists an arbitrary KV setting into SQLite.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_set_kv(key: *const c_char, value: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let k = unsafe { read_c_str(key, "key") }?;
        let v = unsafe { read_c_str(value, "value") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.set_kv(&k, &v))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Atomically persists a JSON object of `{ "key": "value", ... }` pairs in a single SQLite
/// transaction (encrypting `cloud_*` secrets at rest and hot-syncing cloud credentials once).
///
/// # Safety
/// `entries_json` must be a valid NUL-terminated UTF-8 JSON object string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_set_kv_batch(entries_json: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let raw = unsafe { read_c_str(entries_json, "entries_json") }?;
        let map: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&raw).map_err(|e| format!("invalid entries_json object: {e}"))?;
        let pairs: Vec<(String, String)> = map.into_iter().collect();
        let core = get_core()?;
        runtime()
            .block_on(core.set_kv_batch(&pairs))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Registers a media stream in the embedded Rust loopback proxy (injecting custom HTTP headers,
/// rewriting HLS `.m3u8` + stripping disguised PNG TS prefixes + live HTTP-TS -> HLS).
///
/// # Safety
/// `url` and `headers_json` (may be null) must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_proxy_stream(
    url: *const c_char,
    headers_json: *const c_char,
    is_live: bool,
) -> *mut c_char {
    ffi_guard(|| {
        let u = unsafe { read_c_str(url, "url") }?;
        let trimmed = u.trim();
        // R10-HIG-01 + R12-HIG-01/02: Reject arbitrary non-HTTP/Unicode/malformed strings and
        // ALL loopback HTTP/HTTPS variants (any case, IPv4/IPv6/localhost, with or without port)
        // at the direct FFI boundary so no duplicate/self-proxy token is ever allocated!
        if !core_player::is_http_or_https_url(trimmed)
            || core_player::is_loopback_http_url(trimmed)
        {
            return Ok(trimmed.to_string());
        }
        let headers: std::collections::HashMap<String, String> = if headers_json.is_null() {
            std::collections::HashMap::new()
        } else {
            let raw = unsafe { read_c_str(headers_json, "headers_json") }?;
            serde_json::from_str(&raw).unwrap_or_default()
        };
        let proxy = core_player::LocalMediaProxy::global_on(runtime())?;
        Ok(proxy.register_stream(trimmed, headers, is_live))
    })
}

/// Builds a loopback anti-hotlink image proxy URL (with modern TLS & Douban mirrors, essential for Android 4.4).
///
/// # Safety
/// `url` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_proxy_image(url: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let u = unsafe { read_c_str(url, "url") }?;
        let proxy = core_player::LocalMediaProxy::global_on(runtime())?;
        Ok(proxy.image_proxy_url(&u, None))
    })
}

/// Fetches paginated category VOD items with optional TVBox filter map JSON.
///
/// # Safety
/// `site_key`, `tid`, and optional `filters_json` must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_category_filtered(
    site_key: *const c_char,
    tid: *const c_char,
    page: u32,
    filters_json: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let key = unsafe { read_c_str(site_key, "site_key") }?;
        let cat = unsafe { read_c_str(tid, "tid") }?;
        let filters: std::collections::HashMap<String, String> = if filters_json.is_null() {
            std::collections::HashMap::new()
        } else {
            let raw = unsafe { read_c_str(filters_json, "filters_json") }?;
            serde_json::from_str(&raw).unwrap_or_default()
        };
        let core = get_core()?;
        runtime()
            .block_on(core.get_category(&key, &cat, page, &filters))
            .map_err(|e| e.to_string())
    })
}

/// Deletes a single watch history item.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_delete_history(
    site_key: *const c_char,
    vod_id: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let sk = unsafe { read_c_str(site_key, "site_key") }?;
        let vid = unsafe { read_c_str(vod_id, "vod_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.delete_history(&sk, &vid))
            .map_err(|e| e.to_string())
    })
}

/// Clears all watch history entries.
#[no_mangle]
pub extern "C" fn omnibox_clear_history() -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.clear_history())
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Fetches a single watch history record by `(site_key, vod_id)`.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_history(
    site_key: *const c_char,
    vod_id: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let sk = unsafe { read_c_str(site_key, "site_key") }?;
        let vid = unsafe { read_c_str(vod_id, "vod_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.get_history(&sk, &vid))
            .map_err(|e| e.to_string())
    })
}

/// Checks whether `(site_key, vod_id)` is currently favorited.
///
/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_is_favorite(
    site_key: *const c_char,
    vod_id: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let sk = unsafe { read_c_str(site_key, "site_key") }?;
        let vid = unsafe { read_c_str(vod_id, "vod_id") }?;
        let core = get_core()?;
        runtime()
            .block_on(core.is_favorite(&sk, &vid))
            .map_err(|e| e.to_string())
    })
}

/// Returns `{"current": ..., "next": ...}` EPG programmes for a live channel.
///
/// # Safety
/// `channel_name` must be valid UTF-8; `date_ymd` may be null (defaults to today).
#[no_mangle]
pub unsafe extern "C" fn omnibox_get_epg_current_next(
    channel_name: *const c_char,
    date_ymd: *const c_char,
    now_ts: i64,
) -> *mut c_char {
    ffi_guard(|| {
        let ch = unsafe { read_c_str(channel_name, "channel_name") }?;
        let date = if date_ymd.is_null() {
            None
        } else {
            Some(unsafe { read_c_str(date_ymd, "date_ymd") }?)
        };
        let ts_opt = (now_ts > 0).then_some(now_ts);
        let core = get_core()?;
        let (current, next) =
            runtime().block_on(core.get_epg_current_next(&ch, date.as_deref(), ts_opt));
        Ok(serde_json::json!({ "current": current, "next": next }))
    })
}

/// Probes a JSON array of live stream URLs with optional HTTP headers JSON.
///
/// # Safety
/// `urls_json` must be a valid UTF-8 JSON string array; `headers_json` may be null.
#[no_mangle]
pub unsafe extern "C" fn omnibox_probe_live_urls(
    urls_json: *const c_char,
    headers_json: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let urls_raw = unsafe { read_c_str(urls_json, "urls_json") }?;
        let urls: Vec<String> =
            serde_json::from_str(&urls_raw).map_err(|e| format!("Invalid urls_json array: {e}"))?;
        let headers: std::collections::HashMap<String, String> = if headers_json.is_null() {
            std::collections::HashMap::new()
        } else {
            let raw = unsafe { read_c_str(headers_json, "headers_json") }?;
            serde_json::from_str(&raw).unwrap_or_default()
        };
        let core = get_core()?;
        Ok(runtime().block_on(core.probe_live_urls(&urls, &headers)))
    })
}

/// Configures or clears the Android LAN T4 Spider Bridge URL + optional PIN.
///
/// # Safety
/// `url` and `pin` may be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn omnibox_set_remote_jar_bridge(
    url: *const c_char,
    pin: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let url_opt = if url.is_null() {
            None
        } else {
            Some(unsafe { read_c_str(url, "url") }?)
        };
        let pin_opt = if pin.is_null() {
            None
        } else {
            Some(unsafe { read_c_str(pin, "pin") }?)
        };
        let core = get_core()?;
        runtime()
            .block_on(core.set_remote_jar_bridge(url_opt.as_deref(), pin_opt.as_deref()))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Lists all per-site visibility/weight rules.
#[no_mangle]
pub extern "C" fn omnibox_list_site_rules() -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.list_site_rules())
            .map_err(|e| e.to_string())
    })
}

/// Upserts a `SiteRule` JSON record.
///
/// # Safety
/// `rule_json` must be a valid NUL-terminated UTF-8 JSON string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_upsert_site_rule(rule_json: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let raw = unsafe { read_c_str(rule_json, "rule_json") }?;
        let rule: core_model::SiteRule =
            serde_json::from_str(&raw).map_err(|e| format!("Invalid SiteRule JSON: {e}"))?;
        let core = get_core()?;
        runtime()
            .block_on(core.upsert_site_rule(rule))
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// Returns recent redacted log lines for diagnostics export.
#[no_mangle]
pub extern "C" fn omnibox_export_logs(limit: u32) -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        core.export_logs(limit as usize).map_err(|e| e.to_string())
    })
}

/// Loads persisted in-app update preferences (`UpdatePreferences` JSON).
#[no_mangle]
pub extern "C" fn omnibox_update_get_prefs() -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.get_update_preferences())
            .map_err(|e| e.to_string())
    })
}

/// Persists in-app update preferences from `prefs_json` and returns the saved `UpdatePreferences`.
///
/// # Safety
/// `prefs_json` must be a valid NUL-terminated UTF-8 JSON string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_update_set_prefs(prefs_json: *const c_char) -> *mut c_char {
    ffi_guard(|| {
        let raw = unsafe { read_c_str(prefs_json, "prefs_json") }?;
        let prefs: core_model::UpdatePreferences = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid UpdatePreferences JSON: {e}"))?;
        let core = get_core()?;
        runtime()
            .block_on(core.set_update_preferences(prefs))
            .map_err(|e| e.to_string())
    })
}

/// Checks for a newer Dragonfly release for `(current_version, build_code, platform)`.
///
/// - `build_code == 0` is treated as `None`.
/// - `route_override` may be null or empty to use the saved user preference.
///
/// # Safety
/// `current_version` and `platform` must be valid NUL-terminated UTF-8 strings;
/// `route_override` may be null or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_update_check(
    current_version: *const c_char,
    build_code: u64,
    platform: *const c_char,
    route_override: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let ver = unsafe { read_c_str(current_version, "current_version") }?;
        let plat_raw = unsafe { read_c_str(platform, "platform") }?;
        let plat: core_model::UpdatePlatform = plat_raw
            .parse()
            .map_err(|e: core_model::AppError| e.to_string())?;
        let route_opt = if route_override.is_null() {
            None
        } else {
            let s = unsafe { read_c_str(route_override, "route_override") }?;
            if s.trim().is_empty() {
                None
            } else {
                Some(
                    s.parse::<core_model::UpdateDownloadRoute>()
                        .map_err(|e| e.to_string())?,
                )
            }
        };
        let build_opt = (build_code > 0).then_some(build_code);
        let core = get_core()?;
        runtime()
            .block_on(core.check_update(&ver, build_opt, plat, route_opt))
            .map_err(|e| e.to_string())
    })
}

/// Starts a background verified installer download and returns initial `UpdateDownloadProgress`.
///
/// `route_override` may be null or empty to use the saved user preference.
///
/// # Safety
/// `asset_json` and `dest_dir` must be valid NUL-terminated UTF-8 strings;
/// `route_override` may be null or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn omnibox_update_start_download(
    asset_json: *const c_char,
    dest_dir: *const c_char,
    route_override: *const c_char,
) -> *mut c_char {
    ffi_guard(|| {
        let raw_asset = unsafe { read_c_str(asset_json, "asset_json") }?;
        let asset: core_model::UpdateAsset = serde_json::from_str(&raw_asset)
            .map_err(|e| format!("Invalid UpdateAsset JSON: {e}"))?;
        let dest = unsafe { read_c_str(dest_dir, "dest_dir") }?;
        let route_opt = if route_override.is_null() {
            None
        } else {
            let s = unsafe { read_c_str(route_override, "route_override") }?;
            if s.trim().is_empty() {
                None
            } else {
                Some(
                    s.parse::<core_model::UpdateDownloadRoute>()
                        .map_err(|e| e.to_string())?,
                )
            }
        };
        let core = get_core()?;
        runtime()
            .block_on(core.start_update_download(asset, dest, route_opt))
            .map_err(|e| e.to_string())
    })
}

/// Polls the live `UpdateDownloadProgress` JSON snapshot for `task_id`.
#[no_mangle]
pub extern "C" fn omnibox_update_poll_download(task_id: u64) -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.poll_update_download(task_id))
            .map_err(|e| e.to_string())
    })
}

/// Cancels an active update download task and returns the updated `UpdateDownloadProgress` JSON.
#[no_mangle]
pub extern "C" fn omnibox_update_cancel_download(task_id: u64) -> *mut c_char {
    ffi_guard(|| {
        let core = get_core()?;
        runtime()
            .block_on(core.cancel_update_download(task_id))
            .map_err(|e| e.to_string())
    })
}
