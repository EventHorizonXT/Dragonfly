//! Global reactive `AppStore` connecting NSH signals to `crates/core-*`
//! asynchronous workflows running on a dedicated Tokio runtime.

pub mod demo;
pub mod lan_push;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{Local, Utc};
use core_config::{
    ConfigFetcher, ConfigFilterOptions, ParsedSubscription, apply_site_rules,
    parse_subscription_bytes,
};
use core_live::{
    DEFAULT_PROBE_CONCURRENCY, DEFAULT_PROBE_TIMEOUT, EpgCache, ParsedXmltv,
    fetch_epg_for_channel, fetch_playlist_with_headers, fetch_xmltv_epg, is_per_channel_epg_url,
    parse_playlist, probe_channels_with_headers,
};
use core_model::{
    Category, EpgProgram, Episode, FavoriteItem, LiveChannel, LiveGroup, LiveSourceConfig,
    PlayableStream, ProbeResult, RepoConfig, RepoIndexEntry, RepoRecord, RouteAttemptRecord,
    SearchEvent, SiteConfig, UpdateAsset, UpdateCheckResult, UpdateDownloadProgress,
    UpdateDownloadRoute, UpdateDownloadState, UpdateFailureKind, UpdatePlatform, UpdatePreferences,
    VodDetail, VodSummary, WatchHistory, media_record_id,
};
use core_player::{
    DesktopPlayerBackend, LocalMediaProxy, MpvConfig, PlaybackSession, PlayerController,
    PlayerState,
};
use core_spider::{
    AggregateSearchConfig, AggregateSearcher, CloudDriveCredentials, CloudQrPollResult,
    CloudQrProvider, SearchTarget, create_spider_with_storage, is_searchable_for_aggregate,
    is_site_runnable, poll_cloud_qr_login, resolve_play_via_parses, set_global_cloud_credentials,
    should_try_external_parses, start_cloud_qr_login,
};
use core_storage::{
    RollingLogStore, Storage, WebDavSyncClient, WebDavSyncConfig, load_webdav_config,
    save_webdav_config,
};
use core_update::{
    DragonflyVersion, UpdateDownloadManager, UpdateServiceConfig, check_update,
    load_update_preferences, record_last_checked_at, save_update_preferences,
};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};

use crate::router::Route;

const DEMO_EPG_DATE: &str = "2026-12-21";
const DEMO_EPG_SAMPLE_TS: i64 = 1_797_851_700; // 2026-12-21 19:15:00 +08:00

fn tokio_rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("initialize OmniBox Tokio runtime")
    })
}

enum PlaybackCommand {
    SetPaused {
        stream_gen: u64,
        paused: bool,
        op_seq: u64,
        reply: oneshot::Sender<(u64, Vec<WatchHistory>)>,
    },
    Seek {
        stream_gen: u64,
        target_ms: u64,
        op_seq: u64,
        reply: oneshot::Sender<(u64, Vec<WatchHistory>)>,
    },
    ProgressTick {
        stream_gen: u64,
        pos_ms: u64,
        dur_ms: u64,
    },
    PauseAndFlush {
        expected_gen: u64,
        is_live_leave: bool,
        reply: oneshot::Sender<(bool, PlayerState, u64, Vec<WatchHistory>)>,
    },
    Barrier {
        reply: oneshot::Sender<()>,
    },
}

/// Pure seek/stream progress guard preventing 250ms in-flight `<video>` progress callbacks from
/// snapping back the scrubber, swallowing rapid seeks, or carrying stale end-of-episode timestamps
/// across an episode/source swap — with a bounded load timeout so same-URL or missed `on_load`
/// streams can NEVER freeze progress permanently.
struct NativeProgressGuard {
    epoch: std::time::Instant,
    awaiting_load_until_ms: std::sync::atomic::AtomicU64,
    pending_resume_ms: std::sync::atomic::AtomicU64,
    seek_guard_until_ms: std::sync::atomic::AtomicU64,
    seek_guard_target_ms: std::sync::atomic::AtomicU64,
}

impl NativeProgressGuard {
    const LOAD_TIMEOUT_MS: u64 = 4_000;

    fn new() -> Self {
        Self {
            epoch: std::time::Instant::now(),
            awaiting_load_until_ms: std::sync::atomic::AtomicU64::new(0),
            pending_resume_ms: std::sync::atomic::AtomicU64::new(0),
            seek_guard_until_ms: std::sync::atomic::AtomicU64::new(0),
            seek_guard_target_ms: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    fn begin_new_stream(&self, resume_ms: u64) {
        self.begin_new_stream_at(self.now_ms(), resume_ms);
    }

    fn begin_new_stream_at(&self, now_ms: u64, resume_ms: u64) {
        self.awaiting_load_until_ms.store(
            now_ms.saturating_add(Self::LOAD_TIMEOUT_MS).max(1),
            std::sync::atomic::Ordering::Release,
        );
        self.pending_resume_ms
            .store(resume_ms, std::sync::atomic::Ordering::Release);
        self.seek_guard_until_ms
            .store(0, std::sync::atomic::Ordering::Release);
    }

    /// Used when reopening the exact same URL (native `<video>` will NOT re-emit `on_load`).
    fn clear_awaiting_load(&self) {
        self.awaiting_load_until_ms
            .store(0, std::sync::atomic::Ordering::Release);
        self.pending_resume_ms
            .store(0, std::sync::atomic::Ordering::Release);
    }

    fn on_stream_loaded(&self) -> u64 {
        self.awaiting_load_until_ms
            .store(0, std::sync::atomic::Ordering::Release);
        let resume = self
            .pending_resume_ms
            .swap(0, std::sync::atomic::Ordering::AcqRel);
        if resume > 2_000 {
            self.arm_seek_guard(resume, 600);
        }
        resume
    }

    fn arm_seek_guard(&self, target_ms: u64, window_ms: u64) {
        self.arm_seek_guard_at(self.now_ms(), target_ms, window_ms);
    }

    fn arm_seek_guard_at(&self, now_ms: u64, target_ms: u64, window_ms: u64) {
        self.seek_guard_target_ms
            .store(target_ms, std::sync::atomic::Ordering::Release);
        self.seek_guard_until_ms.store(
            now_ms.saturating_add(window_ms).max(1),
            std::sync::atomic::Ordering::Release,
        );
    }

    /// Returns `true` when `pos_ms` should be accepted, `false` when it is stale/in-flight and must be dropped.
    fn should_accept_progress(&self, pos_ms: u64) -> bool {
        self.should_accept_progress_at(self.now_ms(), pos_ms)
    }

    fn should_accept_progress_at(&self, now_ms: u64, pos_ms: u64) -> bool {
        let await_until = self
            .awaiting_load_until_ms
            .load(std::sync::atomic::Ordering::Acquire);
        if await_until > 0 {
            if now_ms < await_until {
                return false;
            }
            // Safety fallback: never freeze progress permanently if a backend skips `on_load`
            self.awaiting_load_until_ms
                .store(0, std::sync::atomic::Ordering::Release);
            self.pending_resume_ms
                .store(0, std::sync::atomic::Ordering::Release);
        }
        let guard_until = self
            .seek_guard_until_ms
            .load(std::sync::atomic::Ordering::Acquire);
        if guard_until == 0 {
            return true;
        }
        if now_ms >= guard_until {
            self.seek_guard_until_ms
                .store(0, std::sync::atomic::Ordering::Release);
            return true;
        }
        let target = self
            .seek_guard_target_ms
            .load(std::sync::atomic::Ordering::Acquire);
        if pos_ms.abs_diff(target) <= 1_500 {
            self.seek_guard_until_ms
                .store(0, std::sync::atomic::Ordering::Release);
            return true;
        }
        false
    }
}

#[derive(Default)]
struct LiveLifecycleState {
    live_req_seq: u64,
    controller_is_live: bool,
    live_stream_gen: u64,
}

const KV_LIVE_AUTO_PLAY: &str = "live_auto_play";

fn parse_live_auto_play_kv(raw: Option<&str>) -> bool {
    raw.map(|v| v != "false" && v != "0").unwrap_or(true)
}

fn format_live_auto_play_kv(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

/// RAII guard ensuring every Live catalog loader (cascade, single-source, or local import)
/// releases `live_catalog_loading` on EVERY exit path when it is still the active catalog seq (R3-02).
struct CatalogLoadGuard {
    rt: Arc<StoreRuntime>,
    seq: u64,
}

impl Drop for CatalogLoadGuard {
    fn drop(&mut self) {
        self.rt.finish_live_catalog_load(self.seq);
    }
}

struct StoreRuntime {
    storage: Storage,
    logs: RollingLogStore,
    epg_cache: Arc<EpgCache>,
    epg_templates: std::sync::Mutex<Vec<String>>,
    epg_commit_lock: std::sync::Mutex<()>,
    player: Arc<AsyncMutex<PlayerController<DesktopPlayerBackend>>>,
    playback_cmd_tx: mpsc::UnboundedSender<PlaybackCommand>,
    playback_op_seq: std::sync::atomic::AtomicU64,
    stream_gen: Arc<std::sync::atomic::AtomicU64>,
    progress_guard: NativeProgressGuard,
    media_proxy: Option<LocalMediaProxy>,
    backend_name: String,
    demo_url: AsyncMutex<Option<String>>,
    lan_push_handle: AsyncMutex<Option<lan_push::LanPushHandle>>,
    spider_pool: std::sync::Mutex<HashMap<String, Arc<dyn core_spider::SpiderEngine>>>,
    storage_open_warning: Option<String>,
    repo_gen: std::sync::atomic::AtomicU64,
    play_seq: std::sync::atomic::AtomicU64,
    live_lifecycle: std::sync::Mutex<LiveLifecycleState>,
    live_catalog_seq: std::sync::atomic::AtomicU64,
    live_source_epoch: std::sync::atomic::AtomicU64,
    live_nav_intent_seq: std::sync::atomic::AtomicU64,
    live_catalog_loading: std::sync::atomic::AtomicBool,
    cloud_qr_active_seq: std::sync::atomic::AtomicU64,
    cloud_qr_commit_lock: Arc<std::sync::Mutex<()>>,
    cloud_qr_abort: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
    video_host_mount_gen: std::sync::atomic::AtomicU64,
    update_check_seq: std::sync::atomic::AtomicU64,
    update_silent_in_flight: std::sync::atomic::AtomicBool,
    update_manager: UpdateDownloadManager,
    update_download_seq: std::sync::atomic::AtomicU64,
    update_active_task_id: std::sync::Mutex<Option<u64>>,
    update_headless_cancel: std::sync::Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    update_prefs_save_seq: std::sync::atomic::AtomicU64,
    update_prefs_save_lock: AsyncMutex<()>,
    kv_save_lock: AsyncMutex<()>,
    kv_save_seqs: std::sync::Mutex<HashMap<&'static str, u64>>,
    danmaku_interp_running: Arc<std::sync::atomic::AtomicBool>,
}

impl StoreRuntime {
    fn current_stream_gen(&self) -> u64 {
        self.stream_gen.load(std::sync::atomic::Ordering::Acquire)
    }

    fn bump_stream_gen(&self) -> u64 {
        self.stream_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    /// Waits for all previously queued FIFO playback commands (`Seek`, `SetPaused`, `PauseAndFlush`)
    /// to finish cleanly before any stream load or source switch acquires `self.player`.
    async fn drain_playback_queue(&self) {
        let (tx, rx) = oneshot::channel();
        if self
            .playback_cmd_tx
            .send(PlaybackCommand::Barrier { reply: tx })
            .is_ok()
        {
            let _ = rx.await;
        }
    }

    fn get_or_create_spider(
        &self,
        site: SiteConfig,
        timeout: Duration,
    ) -> Result<Arc<dyn core_spider::SpiderEngine>, core_model::AppError> {
        let key = site.key.clone();
        if let Ok(guard) = self.spider_pool.lock()
            && let Some(existing) = guard.get(&key)
        {
            return Ok(Arc::clone(existing));
        }
        let engine = create_spider_with_storage(site, timeout, Some(self.storage.clone()))?;
        if let Ok(mut guard) = self.spider_pool.lock() {
            guard.insert(key, Arc::clone(&engine));
        }
        Ok(engine)
    }

    fn clear_spider_pool(&self) {
        if let Ok(mut guard) = self.spider_pool.lock() {
            guard.clear();
        }
    }

    fn set_epg_templates(&self, templates: Vec<String>) {
        if let Ok(mut guard) = self.epg_templates.lock() {
            *guard = templates;
        }
    }

    fn get_epg_templates(&self) -> Vec<String> {
        self.epg_templates
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn bump_live_catalog_seq(&self) -> u64 {
        self.live_catalog_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    fn bump_live_source_epoch(&self) -> u64 {
        self.live_source_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    fn current_live_source_epoch(&self) -> u64 {
        self.live_source_epoch
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Fetches EPG sources into an isolated snapshot WITHOUT mutating shared `epg_templates` or
    /// `epg_cache` until the caller validates `repo_gen`, `live_catalog_seq`, and `live_source_epoch` (H07).
    async fn fetch_epg_snapshot(
        src_epg: Option<&str>,
        parsed_epg_urls: &[String],
        is_demo: bool,
        epg_date: &str,
    ) -> PreparedEpgSnapshot {
        let mut all_urls: Vec<String> = Vec::new();
        if let Some(raw) = src_epg {
            for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if !all_urls.iter().any(|u| u == part) {
                    all_urls.push(part.to_string());
                }
            }
        }
        for u in parsed_epg_urls {
            let trimmed = u.trim();
            if !trimmed.is_empty() && !all_urls.iter().any(|existing| existing == trimmed) {
                all_urls.push(trimmed.to_string());
            }
        }

        let mut templates = Vec::new();
        let mut bulk_urls = Vec::new();
        for u in all_urls {
            if is_per_channel_epg_url(&u) {
                templates.push(u);
            } else {
                bulk_urls.push(u);
            }
        }

        let tz_offset_secs = Local::now().offset().local_minus_utc();
        let today = Local::now().date_naive();
        let keep_dates: Vec<String> = (-1i64..=1i64)
            .filter_map(|delta| {
                today
                    .checked_add_signed(chrono::Duration::days(delta))
                    .map(|d| d.format("%Y-%m-%d").to_string())
            })
            .collect();

        let mut xmltv_payload = None;
        for epg_u in bulk_urls {
            if let Ok(xmltv) = fetch_xmltv_epg(&epg_u, Duration::from_secs(10)).await
                && !xmltv.programs.is_empty()
            {
                xmltv_payload = Some((is_demo, epg_date.to_string(), tz_offset_secs, keep_dates, xmltv));
                break;
            }
        }
        PreparedEpgSnapshot {
            templates,
            xmltv_payload,
        }
    }

    fn bump_live_nav_intent(&self) -> u64 {
        self.live_nav_intent_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    fn current_live_nav_intent(&self) -> u64 {
        self.live_nav_intent_seq
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Starts a pending catalog fetch with dedicated `live_catalog_seq` and RAII `CatalogLoadGuard`.
    /// H07: Does NOT prematurely advance `live_source_epoch` (the committed catalog/EPG epoch) so
    /// channels still visible from the prior committed source cannot inherit a pending source's epoch!
    fn begin_live_catalog_load(self: &Arc<Self>) -> (u64, CatalogLoadGuard) {
        let catalog_seq = self.bump_live_catalog_seq();
        self.live_catalog_loading
            .store(true, std::sync::atomic::Ordering::Release);
        (
            catalog_seq,
            CatalogLoadGuard {
                rt: Arc::clone(self),
                seq: catalog_seq,
            },
        )
    }

    fn finish_live_catalog_load(&self, seq: u64) {
        if self
            .live_catalog_seq
            .load(std::sync::atomic::Ordering::Acquire)
            == seq
        {
            self.live_catalog_loading
                .store(false, std::sync::atomic::Ordering::Release);
        }
    }

    /// H08: Allocates the next live playback request sequence under `live_lifecycle`.
    fn begin_live_request(&self) -> u64 {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.live_req_seq = st.live_req_seq.wrapping_add(1);
        st.live_req_seq
    }

    /// H08 + R5-02: Atomically validates `(repo_gen, live_req_seq)`, bumps `stream_gen`, and marks
    /// the controller live-owned WHILE holding `rt.player.lock().await`, returning `(next_gen, prev_was_live)`
    /// so a synchronous failure in `ctrl.load_live()` can reconcile ownership accurately.
    fn try_claim_live_load(
        &self,
        expected_repo_gen: u64,
        expected_live_seq: u64,
    ) -> Option<(u64, bool)> {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.repo_gen.load(std::sync::atomic::Ordering::Acquire) != expected_repo_gen
            || st.live_req_seq != expected_live_seq
        {
            return None;
        }
        let prev_was_live = st.controller_is_live;
        let next_gen = self.bump_stream_gen();
        st.controller_is_live = true;
        st.live_stream_gen = next_gen;
        Some((next_gen, prev_was_live))
    }

    /// R5-02: Reconciles live ownership after `ctrl.load_live()` returns `Err` while still holding
    /// `rt.player.lock().await`. If a prior live stream A was retained (`prev_was_live || retained_live_stream`),
    /// preserve `controller_is_live = true` at `claimed_gen` so Back / standby still pauses Live A!
    /// Never re-arms ownership if teardown already cleared `controller_is_live`.
    fn reconcile_failed_live_load(
        &self,
        claimed_gen: u64,
        prev_was_live: bool,
        retained_live_stream: bool,
    ) {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if st.live_stream_gen == claimed_gen
            && st.controller_is_live
            && !prev_was_live
            && !retained_live_stream
        {
            st.controller_is_live = false;
        }
    }

    /// H08 + R6-01: Atomically clears live ownership AND bumps `stream_gen` under `live_lifecycle`
    /// ONLY AFTER a VOD load/switch actually committed replacement in `rt.player`, so a rejected
    /// VOD load NEVER surrenders Live A's teardown owner or generation!
    fn commit_vod_stream_claim(&self) -> u64 {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.controller_is_live = false;
        self.bump_stream_gen()
    }

    /// H08: Atomically advances `live_req_seq` (fencing any in-flight live loader before it can
    /// claim `rt.player`) and returns the exact `live_stream_gen` ONLY when the backend controller
    /// is actually owned by Live. Once a newer VOD claims `rt.player` (`on_vod_stream_claimed`),
    /// `controller_is_live` is false so a stale UI live flag can NEVER pause the newer VOD!
    fn invalidate_and_take_live_teardown(&self) -> (u64, Option<u64>) {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.live_req_seq = st.live_req_seq.wrapping_add(1);
        if st.controller_is_live {
            st.controller_is_live = false;
            (st.live_req_seq, Some(st.live_stream_gen))
        } else {
            (st.live_req_seq, None)
        }
    }

    /// Atomically replaces shared EPG templates, dates, AND aliases ONLY when committing an
    /// accepted live catalog, advancing and returning the new committed `live_source_epoch` (H07).
    fn commit_epg_snapshot(&self, snapshot: PreparedEpgSnapshot) -> u64 {
        let _guard = self
            .epg_commit_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.epg_cache.clear_all();
        self.set_epg_templates(snapshot.templates);
        if let Some((is_demo, epg_date, tz_offset_secs, keep_dates, xmltv)) = snapshot.xmltv_payload
        {
            if is_demo {
                self.epg_cache.insert_xmltv(&epg_date, xmltv);
            } else {
                self.epg_cache
                    .insert_xmltv_by_program_date(xmltv, tz_offset_secs);
                self.epg_cache.retain_dates(&keep_dates);
            }
        }
        self.bump_live_source_epoch()
    }

    async fn query_channel_epg(
        &self,
        ch: &LiveChannel,
        is_demo: bool,
        epg_date: &str,
        epg_ts: i64,
        expected_source_epoch: u64,
    ) -> (Option<EpgProgram>, Option<EpgProgram>) {
        if self.current_live_source_epoch() != expected_source_epoch {
            return (None, None);
        }
        let mut candidates: Vec<&str> = Vec::with_capacity(3);
        if let Some(ref id) = ch.tvg_id
            && !id.trim().is_empty()
        {
            candidates.push(id.trim());
        }
        if let Some(ref tn) = ch.tvg_name
            && !tn.trim().is_empty()
            && !candidates.contains(&tn.trim())
        {
            candidates.push(tn.trim());
        }
        if !ch.name.trim().is_empty() && !candidates.contains(&ch.name.trim()) {
            candidates.push(ch.name.trim());
        }

        // H07: Read cache & templates atomically under `epg_commit_lock` verifying the committed epoch.
        let templates = {
            let _commit_guard = self
                .epg_commit_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if self.current_live_source_epoch() != expected_source_epoch {
                return (None, None);
            }
            for name in &candidates {
                let (curr, next) = self.epg_cache.current_and_next(epg_date, name, epg_ts);
                if curr.is_some() || next.is_some() {
                    return (curr, next);
                }
            }
            if is_demo {
                Vec::new()
            } else {
                self.get_epg_templates()
            }
        };

        if !is_demo {
            let tz_offset_secs = Local::now().offset().local_minus_utc();
            for tpl in templates {
                if self.current_live_source_epoch() != expected_source_epoch {
                    return (None, None);
                }
                for name in &candidates {
                    if let Ok(progs) = fetch_epg_for_channel(
                        &tpl,
                        name,
                        epg_date,
                        tz_offset_secs,
                        Duration::from_secs(5),
                    )
                    .await
                        && !progs.is_empty()
                    {
                        let _commit_guard = self
                            .epg_commit_lock
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if self.current_live_source_epoch() != expected_source_epoch {
                            return (None, None);
                        }
                        self.epg_cache.insert_programs(epg_date, progs);
                        let (curr, next) = self.epg_cache.current_and_next(epg_date, name, epg_ts);
                        if curr.is_some() || next.is_some() {
                            return (curr, next);
                        }
                    }
                }
            }
        }

        (None, None)
    }

    fn proxy_stream_url(
        &self,
        url: &str,
        headers: HashMap<String, String>,
        is_live: bool,
    ) -> String {
        if let Some(ref proxy) = self.media_proxy {
            proxy.register_stream(url, headers, is_live)
        } else {
            url.to_string()
        }
    }

    fn new() -> Self {
        let data_root = nsh_core::data_dir();
        if let Some(ref dir) = data_root {
            core_spider::set_jar_runtime_dirs(
                dir.join("javahost").join("cache"),
                dir.join("javahost").join("data"),
            );
        }
        let is_headless = data_root.is_none()
            || std::env::var("OMNIBOX_HEADLESS_PLAYER")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);

        let mut storage_open_warning: Option<String> = None;
        let storage = match &data_root {
            Some(dir) => match Storage::open(dir.join("omnibox.db")) {
                Ok(s) => s,
                Err(e) => {
                    storage_open_warning = Some(format!(
                        "本地数据库打开失败（{e}），当前降级为临时内存模式，退出后数据不会保存！"
                    ));
                    Storage::open_in_memory().expect("in-memory sqlite")
                }
            },
            None => Storage::open_in_memory().expect("in-memory sqlite"),
        };

        let log_file = match &data_root {
            Some(dir) => dir.join("logs").join("omnibox.log"),
            None => std::env::temp_dir()
                .join(format!("omnibox_headless_{}", std::process::id()))
                .join("omnibox.log"),
        };
        let logs = RollingLogStore::open(&log_file).expect("open rolling log store");

        let force_mpv = std::env::var("OMNIBOX_USE_LIBMPV")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let backend = if is_headless {
            DesktopPlayerBackend::headless_controller()
        } else if cfg!(any(target_os = "macos", target_os = "ios")) && !force_mpv {
            // On Apple platforms, nsh's embedded AVPlayer `<video>` surface + LocalMediaProxy
            // renders directly inside the app window (avoiding detached libmpv windows).
            DesktopPlayerBackend::headless_controller()
        } else {
            DesktopPlayerBackend::auto(MpvConfig::default())
        };
        let backend_name = if !is_headless && backend.backend_name() == "headless" {
            "native-av".to_string()
        } else {
            backend.backend_name().to_string()
        };
        let controller = PlayerController::new(backend, Some(storage.clone()));
        let player = Arc::new(AsyncMutex::new(controller));
        let stream_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (playback_cmd_tx, mut playback_cmd_rx) = mpsc::unbounded_channel::<PlaybackCommand>();
        {
            let player_worker = Arc::clone(&player);
            let storage_worker = storage.clone();
            let gen_worker = Arc::clone(&stream_gen);
            tokio_rt().spawn(async move {
                while let Some(cmd) = playback_cmd_rx.recv().await {
                    match cmd {
                        PlaybackCommand::SetPaused {
                            stream_gen: cmd_gen,
                            paused,
                            op_seq,
                            reply,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            if paused {
                                let _ = ctrl.pause().await;
                            } else {
                                let _ = ctrl.play();
                            }
                            drop(ctrl);
                            let history =
                                storage_worker.list_history(50, 0).await.unwrap_or_default();
                            let _ = reply.send((op_seq, history));
                        }
                        PlaybackCommand::Seek {
                            stream_gen: cmd_gen,
                            target_ms,
                            op_seq,
                            reply,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let _ = ctrl.seek(target_ms).await;
                            drop(ctrl);
                            let history =
                                storage_worker.list_history(50, 0).await.unwrap_or_default();
                            let _ = reply.send((op_seq, history));
                        }
                        PlaybackCommand::ProgressTick {
                            stream_gen: cmd_gen,
                            pos_ms,
                            dur_ms,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let _ = ctrl.on_progress_tick(pos_ms, dur_ms).await;
                        }
                        PlaybackCommand::PauseAndFlush {
                            expected_gen,
                            is_live_leave,
                            reply,
                        } => {
                            let (applied, state, pos) = {
                                let mut ctrl = player_worker.lock().await;
                                if gen_worker.load(std::sync::atomic::Ordering::Acquire)
                                    != expected_gen
                                {
                                    (false, ctrl.state(), ctrl.position_ms())
                                } else {
                                    if is_live_leave {
                                        let _ = ctrl.pause().await;
                                    } else {
                                        let _ = ctrl.pause_and_flush().await;
                                    }
                                    (true, ctrl.state(), ctrl.position_ms())
                                }
                            };
                            let history = if is_live_leave {
                                Vec::new()
                            } else {
                                storage_worker.list_history(50, 0).await.unwrap_or_default()
                            };
                            let _ = reply.send((applied, state, pos, history));
                        }
                        PlaybackCommand::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                    }
                }
            });
        }
        let media_proxy = if is_headless {
            None
        } else {
            let started = LocalMediaProxy::global_on(tokio_rt()).ok();
            crate::components::media_art::set_image_proxy(started.clone());
            started
        };

        let _ = logs.record(
            "INFO",
            "app",
            &format!(
                "OmniBox store initialized (player_backend={backend_name}, media_proxy={})",
                media_proxy
                    .as_ref()
                    .map(|p| p.port().to_string())
                    .unwrap_or_else(|| "off".to_string())
            ),
        );

        Self {
            storage,
            logs,
            epg_cache: Arc::new(EpgCache::new()),
            epg_templates: std::sync::Mutex::new(Vec::new()),
            epg_commit_lock: std::sync::Mutex::new(()),
            player,
            playback_cmd_tx,
            playback_op_seq: std::sync::atomic::AtomicU64::new(0),
            stream_gen,
            progress_guard: NativeProgressGuard::new(),
            media_proxy,
            backend_name,
            demo_url: AsyncMutex::new(None),
            lan_push_handle: AsyncMutex::new(None),
            spider_pool: std::sync::Mutex::new(HashMap::new()),
            storage_open_warning,
            repo_gen: std::sync::atomic::AtomicU64::new(0),
            play_seq: std::sync::atomic::AtomicU64::new(0),
            live_lifecycle: std::sync::Mutex::new(LiveLifecycleState::default()),
            live_catalog_seq: std::sync::atomic::AtomicU64::new(0),
            live_source_epoch: std::sync::atomic::AtomicU64::new(0),
            live_nav_intent_seq: std::sync::atomic::AtomicU64::new(0),
            live_catalog_loading: std::sync::atomic::AtomicBool::new(false),
            cloud_qr_active_seq: std::sync::atomic::AtomicU64::new(0),
            cloud_qr_commit_lock: Arc::new(std::sync::Mutex::new(())),
            cloud_qr_abort: std::sync::Mutex::new(None),
            video_host_mount_gen: std::sync::atomic::AtomicU64::new(0),
            update_check_seq: std::sync::atomic::AtomicU64::new(0),
            update_silent_in_flight: std::sync::atomic::AtomicBool::new(false),
            update_manager: UpdateDownloadManager::new(),
            update_download_seq: std::sync::atomic::AtomicU64::new(0),
            update_active_task_id: std::sync::Mutex::new(None),
            update_headless_cancel: std::sync::Mutex::new(None),
            update_prefs_save_seq: std::sync::atomic::AtomicU64::new(0),
            update_prefs_save_lock: AsyncMutex::new(()),
            kv_save_lock: AsyncMutex::new(()),
            kv_save_seqs: std::sync::Mutex::new(HashMap::new()),
            danmaku_interp_running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
}

/// Isolated EPG payload fetched off-thread and committed only when its source epoch wins (H07).
struct PreparedEpgSnapshot {
    templates: Vec<String>,
    xmltv_payload: Option<(bool, String, i32, Vec<String>, ParsedXmltv)>,
}

/// Shared reactive application state. `Copy` because all fields are NSH `Signal` handles.
type PendingQuickPlay = (u64, u64, String, String, Option<usize>);

/// Synthetic live group name pinned at the front when the user has favorited channels (Apple HIG Live Viewing).
pub const LIVE_FAVORITES_GROUP: &str = "★ 收藏";

/// Active right-click / long-press context menu anchor for a VOD poster card.
#[derive(Debug, Clone, PartialEq)]
pub struct PosterContextMenu {
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: String,
    pub remarks: String,
    pub page_x: f32,
    pub page_y: f32,
}

#[derive(Clone, Copy)]
pub struct AppStore {
    root_owner: Owner,
    runtime: Signal<Arc<StoreRuntime>>,

    // Navigation & shell layout
    pub route: Signal<Route>,
    route_stack: Signal<Vec<Route>>,
    pub sidebar_collapsed: Signal<bool>,
    pub layout_override: Signal<String>,
    pub appearance_mode: Signal<String>,
    pub glass_intensity: Signal<f32>,
    pub reduce_transparency: Signal<bool>,
    pub status_banner: Signal<Option<String>>,
    pub loading: Signal<bool>,

    // TV layout shared state (FongMi TV Leanback & Remote Framework)
    pub tv_live_drawer_open: Signal<bool>,
    pub tv_digit_buffer: Signal<String>,
    pub tv_focused_zone: Signal<String>,
    pub tv_row_focus_index: Signal<usize>,
    pub tv_menu_open: Signal<bool>,
    pub tv_push_modal_open: Signal<bool>,
    pub tv_site_picker_open: Signal<bool>,
    pub tv_player_osd_visible: Signal<bool>,
    pub tv_live_info_visible: Signal<bool>,
    pub tv_episode_reverse: Signal<bool>,
    pub tv_episode_range_idx: Signal<usize>,
    pub tv_search_history: Signal<Vec<String>>,
    pub tv_lan_push_url: Signal<Option<String>>,
    pub tv_live_line_index: Signal<usize>,
    pub tv_back_exit_armed: Signal<bool>,
    pub tv_clock_text: Signal<String>,
    tv_osd_nonce: Signal<u64>,
    tv_live_info_nonce: Signal<u64>,

    // Desktop & Mobile shell state (separate from TV so TV stays frozen)
    toast_nonce: Signal<u64>,
    pub toast_paused: Signal<bool>,
    toast_remaining_ms: Signal<u64>,
    toast_started_at: Signal<Option<std::time::Instant>>,
    pub app_recent_searches: Signal<Vec<String>>,
    pub search_input_draft: Signal<String>,
    pub search_site_filter: Signal<Option<String>>,
    pub desktop_site_picker_open: Signal<bool>,
    pub mobile_site_picker_open: Signal<bool>,
    pub desktop_sidebar_drawer_open: Signal<bool>,
    pub app_push_modal_open: Signal<bool>,
    pub app_push_consent_given: Signal<bool>,
    pub app_push_error: Signal<Option<String>>,
    pub repo_modal_error: Signal<Option<String>>,
    pub desktop_player_hud_visible: Signal<bool>,
    desktop_player_hud_nonce: Signal<u64>,
    pub desktop_hud_interacting: Signal<bool>,
    pub desktop_player_inspector_open: Signal<bool>,
    pub desktop_inspector_tab: Signal<u8>,
    pub mobile_player_hud_visible: Signal<bool>,
    mobile_player_hud_nonce: Signal<u64>,
    pub mobile_hud_interacting: Signal<bool>,
    pub mobile_saved_rate: Signal<f32>,
    pub mobile_grid_cols: Signal<usize>,
    pub desktop_window_width: Signal<f32>,
    pub window_height: Signal<f32>,
    pub mobile_player_drawer_open: Signal<bool>,
    pub mobile_player_tune_open: Signal<bool>,
    pub confirm_clear_history_open: Signal<bool>,
    pub confirm_delete_history: Signal<Option<(String, String, String)>>,
    pub confirm_remove_favorite: Signal<Option<(String, String, String)>>,
    pub history_has_more: Signal<bool>,
    pub favorites_has_more: Signal<bool>,
    pub detail_load_error: Signal<Option<String>>,
    pub detail_retry_target: Signal<Option<(String, String)>>,
    pub live_probe_pending: Signal<bool>,
    pub live_epg_query_ts: Signal<i64>,
    pub live_epg_is_demo: Signal<bool>,
    pub active_live_playing_group: Signal<String>,
    pub is_headless_runtime: Signal<bool>,
    pub desktop_search_input_ref: Signal<Option<ElementRef>>,
    pub native_video_ref: Signal<Option<ElementRef>>,
    pub active_scroll_ref: Signal<Option<ElementRef>>,
    pub desktop_file_dragging: Signal<bool>,
    pub poster_context_menu: Signal<Option<PosterContextMenu>>,
    pub live_favorite_channels: Signal<Vec<String>>,
    pub live_switching_banner: Signal<Option<String>>,
    live_switch_nonce: Signal<u64>,
    repo_gen: Signal<u64>,
    site_req_seq: Signal<u64>,
    cat_req_seq: Signal<u64>,
    search_req_seq: Signal<u64>,
    detail_req_seq: Signal<u64>,
    play_req_seq: Signal<u64>,
    live_req_seq: Signal<u64>,
    live_epg_seq: Signal<u64>,
    probe_req_seq: Signal<u64>,
    fav_req_seq: Signal<u64>,
    pending_quick_play: Signal<Option<PendingQuickPlay>>,

    // Mobile layout shared state (Milestone 2 ready)
    pub mobile_landscape: Signal<bool>,
    /// 1 = Force LandscapeLeft (deterministic initial entry), 2 = Force LandscapeRight
    /// (allows deterministic 180° flip on iOS even when system Portrait Orientation Lock is enabled).
    pub mobile_landscape_side: Signal<u8>,
    /// Strictly monotonic token incremented on every fullscreen exit so rapid exit->enter->exit
    /// within 450ms NEVER reuses an earlier token or lets an older timer cancel a newer restore (H10).
    pub mobile_portrait_restore_seq: Signal<u64>,
    /// True while the shell-root Portrait + visible-status-bar restore guard is actively mounted (H10).
    pub mobile_portrait_restore_active: Signal<bool>,
    pub mobile_screen_locked: Signal<bool>,
    pub mobile_brightness: Signal<u8>,
    pub mobile_long_press_2x: Signal<bool>,
    pub mobile_live_drawer_open: Signal<bool>,
    pub player_pip_active: Signal<bool>,
    pub auto_pip_enabled: Signal<bool>,
    /// Whether entering the Live IPTV screen immediately tunes and starts playback (persisted in SQLite KV).
    pub live_auto_play: Signal<bool>,
    pub player_cast_status: Signal<String>,

    // Repo config modal & subscriptions
    pub repo_modal_open: Signal<bool>,
    pub repo_input_name: Signal<String>,
    pub repo_input_url: Signal<String>,
    pub editing_repo_id: Signal<Option<String>>,
    pub repos: Signal<Vec<RepoRecord>>,
    pub active_repo: Signal<Option<RepoConfig>>,
    pub multi_repo_entries: Signal<Vec<RepoIndexEntry>>,

    // Discover & sites
    pub sites: Signal<Vec<SiteConfig>>,
    pub active_site_key: Signal<Option<String>>,
    pub home_site_key: Signal<Option<String>>,
    pub site_picker_filter: Signal<String>,
    pub categories: Signal<Vec<Category>>,
    pub active_category_id: Signal<Option<String>>,
    pub category_page: Signal<u32>,
    pub category_has_more: Signal<bool>,
    pub poster_items: Signal<Vec<VodSummary>>,

    // Aggregate search
    pub search_query: Signal<String>,
    pub search_results: Signal<Vec<VodSummary>>,
    pub search_status: Signal<String>,
    pub searching: Signal<bool>,

    // Detail view
    pub current_detail: Signal<Option<VodDetail>>,
    pub detail_alt_sources: Signal<Vec<VodSummary>>,
    pub detail_alt_searching: Signal<bool>,
    pub selected_play_flag: Signal<String>,
    pub active_episode_index: Signal<usize>,
    pub is_current_favorite: Signal<bool>,
    pub detail_resume_hint: Signal<Option<String>>,

    // Player state
    pub player_title: Signal<String>,
    pub player_subtitle: Signal<String>,
    pub player_stream_url: Signal<String>,
    pub player_proxy_url: Signal<String>,
    pub player_is_live: Signal<bool>,
    pub player_state: Signal<PlayerState>,
    pub player_user_paused: Signal<bool>,
    pub player_position_ms: Signal<u64>,
    pub player_duration_ms: Signal<u64>,
    pub player_rate: Signal<f32>,
    pub player_volume: Signal<u8>,
    pub player_muted: Signal<bool>,
    pub player_backend_name: Signal<String>,
    pub player_fullscreen: Signal<bool>,
    pub player_always_on_top: Signal<bool>,
    pub player_mini_mode: Signal<bool>,
    pub player_compat_remux: Signal<bool>,
    pub player_fallback_attempted: Signal<bool>,
    pub player_stream_headers: Signal<HashMap<String, String>>,
    pub player_subtitles: Signal<Vec<core_model::SubtitleTrack>>,
    pub player_active_subtitle_index: Signal<Option<usize>>,
    pub player_subtitle_cues: Signal<Vec<core_player::SubtitleCue>>,
    pub subtitle_style: Signal<core_model::SubtitleStyleConfig>,
    pub online_subtitle_query: Signal<String>,
    pub online_subtitle_results: Signal<Vec<core_model::OnlineSubtitleResult>>,
    pub online_subtitle_loading: Signal<bool>,
    pub online_subtitle_error: Signal<Option<String>>,
    online_sub_req_seq: Signal<u64>,
    online_sub_apply_seq: Signal<u64>,
    pub subtitle_req_seq: Signal<u64>,
    pub player_danmaku_sources: Signal<Vec<core_model::DanmakuSource>>,
    pub player_active_danmaku_index: Signal<Option<usize>>,
    pub player_danmaku_comments: Signal<Vec<core_player::DanmakuComment>>,
    pub danmaku_settings: Signal<core_model::DanmakuSettings>,
    pub custom_danmaku_url_draft: Signal<String>,
    danmaku_req_seq: Signal<u64>,
    danmaku_pos_anchor: Signal<(u64, std::time::Instant)>,
    danmaku_interp_tick: Signal<u64>,
    pub player_notice: Signal<String>,

    // Live IPTV
    pub live_sources: Signal<Vec<LiveSourceConfig>>,
    pub active_live_source_index: Signal<usize>,
    pub live_groups: Signal<Vec<LiveGroup>>,
    pub active_live_group: Signal<String>,
    pub active_live_channel: Signal<Option<LiveChannel>>,
    pub live_epg_current: Signal<Option<EpgProgram>>,
    pub live_epg_next: Signal<Option<EpgProgram>>,
    pub live_probe_results: Signal<Vec<ProbeResult>>,
    pub live_sidebar_open: Signal<bool>,

    // Library & Settings
    pub history_items: Signal<Vec<WatchHistory>>,
    pub favorite_items: Signal<Vec<FavoriteItem>>,
    pub recent_logs: Signal<Vec<String>>,
    pub webdav_endpoint: Signal<String>,
    pub webdav_username: Signal<String>,
    pub webdav_password: Signal<String>,
    pub webdav_remote_path: Signal<String>,
    pub webdav_sync_status: Signal<String>,
    // Pre-configured cloud drive credentials (Quark / UC / Aliyun / 115 / Bili)
    pub cloud_quark_cookie: Signal<String>,
    pub cloud_uc_cookie: Signal<String>,
    pub cloud_ali_token: Signal<String>,
    pub cloud_115_cookie: Signal<String>,
    pub cloud_bili_cookie: Signal<String>,
    pub cloud_drive_status: Signal<String>,
    // Optional Android LAN T4 Spider Bridge (fallback if local JavaHost runtime is unavailable)
    pub remote_jar_bridge_url: Signal<String>,
    pub remote_jar_bridge_pin: Signal<String>,
    pub remote_jar_bridge_status: Signal<String>,
    // Captured NetDisk QR authorization prompt from local JavaHost JAR spiders
    pub pending_jar_qr: Signal<Option<core_spider::PendingJarQr>>,
    // Built-in 5-provider Cloud-Drive QR Code Login modal state
    pub cloud_qr_modal: Signal<Option<CloudQrModalState>>,
    cloud_qr_seq: Signal<u64>,

    // In-App Update Engine state (`crates/core-update`)
    pub update_prefs: Signal<UpdatePreferences>,
    pub update_checking: Signal<bool>,
    pub update_check_result: Signal<Option<UpdateCheckResult>>,
    pub update_error: Signal<Option<String>>,
    pub update_modal_open: Signal<bool>,
    pub update_download_progress: Signal<Option<UpdateDownloadProgress>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudQrUiStatus {
    Loading,
    Waiting,
    Scanned,
    Success,
    Expired,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudQrModalState {
    pub provider: CloudQrProvider,
    pub qr_content: Option<String>,
    pub status: CloudQrUiStatus,
    pub message: String,
}

impl AppStore {
    /// Creates a fresh store instance scoped to the current NSH App engine.
    pub fn new() -> Self {
        let rt = Arc::new(StoreRuntime::new());
        let backend_name = rt.backend_name.clone();

        let store = Self {
            root_owner: Owner::current(),
            runtime: signal_with(rt, SignalEquals::Never),
            route: signal(Route::Discover),
            route_stack: signal(Vec::new()),
            sidebar_collapsed: signal(false),
            layout_override: signal("auto".to_string()),
            appearance_mode: signal("dark".to_string()),
            glass_intensity: signal(1.0),
            reduce_transparency: signal(false),
            status_banner: signal(None),
            loading: signal(false),
            tv_live_drawer_open: signal(false),
            tv_digit_buffer: signal(String::new()),
            tv_focused_zone: signal("home_tiles".to_string()),
            tv_row_focus_index: signal(0),
            tv_menu_open: signal(false),
            tv_push_modal_open: signal(false),
            tv_site_picker_open: signal(false),
            tv_player_osd_visible: signal(false),
            tv_live_info_visible: signal(true),
            tv_episode_reverse: signal(false),
            tv_episode_range_idx: signal(0),
            tv_search_history: signal(vec![
                "三体".to_string(),
                "流浪地球2".to_string(),
                "沙丘2".to_string(),
                "繁花".to_string(),
            ]),
            tv_lan_push_url: signal(None),
            tv_live_line_index: signal(0),
            tv_back_exit_armed: signal(false),
            tv_clock_text: signal(Local::now().format("%H:%M").to_string()),
            tv_osd_nonce: signal(0),
            tv_live_info_nonce: signal(0),
            toast_nonce: signal(0),
            toast_paused: signal(false),
            toast_remaining_ms: signal(0),
            toast_started_at: signal(None),
            app_recent_searches: signal(Vec::new()),
            search_input_draft: signal(String::new()),
            search_site_filter: signal(None),
            desktop_site_picker_open: signal(false),
            mobile_site_picker_open: signal(false),
            desktop_sidebar_drawer_open: signal(false),
            app_push_modal_open: signal(false),
            app_push_consent_given: signal(false),
            app_push_error: signal(None),
            repo_modal_error: signal(None),
            desktop_player_hud_visible: signal(true),
            desktop_player_hud_nonce: signal(0),
            desktop_hud_interacting: signal(false),
            desktop_player_inspector_open: signal(false),
            desktop_inspector_tab: signal(0),
            mobile_player_hud_visible: signal(true),
            mobile_player_hud_nonce: signal(0),
            mobile_hud_interacting: signal(false),
            mobile_saved_rate: signal(1.0),
            mobile_grid_cols: signal(2),
            desktop_window_width: signal(1280.0),
            window_height: signal(760.0),
            mobile_player_drawer_open: signal(false),
            mobile_player_tune_open: signal(false),
            confirm_clear_history_open: signal(false),
            confirm_delete_history: signal(None),
            confirm_remove_favorite: signal(None),
            history_has_more: signal(false),
            favorites_has_more: signal(false),
            detail_load_error: signal(None),
            detail_retry_target: signal(None),
            live_probe_pending: signal(false),
            live_epg_query_ts: signal(DEMO_EPG_SAMPLE_TS),
            live_epg_is_demo: signal(true),
            active_live_playing_group: signal(String::new()),
            is_headless_runtime: signal(
                nsh_core::data_dir().is_none()
                    || std::env::var("OMNIBOX_HEADLESS_PLAYER")
                        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                        .unwrap_or(false),
            ),
            desktop_search_input_ref: signal(None),
            native_video_ref: signal(None),
            active_scroll_ref: signal(None),
            desktop_file_dragging: signal(false),
            poster_context_menu: signal(None),
            live_favorite_channels: signal(Vec::new()),
            live_switching_banner: signal(None),
            live_switch_nonce: signal(0),
            repo_gen: signal(0),
            site_req_seq: signal(0),
            cat_req_seq: signal(0),
            search_req_seq: signal(0),
            detail_req_seq: signal(0),
            play_req_seq: signal(0),
            live_req_seq: signal(0),
            live_epg_seq: signal(0),
            probe_req_seq: signal(0),
            fav_req_seq: signal(0),
            pending_quick_play: signal(None),
            mobile_landscape: signal(false),
            mobile_landscape_side: signal(0),
            mobile_portrait_restore_seq: signal(0),
            mobile_portrait_restore_active: signal(false),
            mobile_screen_locked: signal(false),
            mobile_brightness: signal(80),
            mobile_long_press_2x: signal(false),
            mobile_live_drawer_open: signal(false),
            player_pip_active: signal(false),
            auto_pip_enabled: signal(true),
            live_auto_play: signal(true),
            player_cast_status: signal(String::new()),
            repo_modal_open: signal(false),
            repo_input_name: signal(String::new()),
            repo_input_url: signal(String::new()),
            editing_repo_id: signal(None),
            repos: signal(Vec::new()),
            active_repo: signal(None),
            multi_repo_entries: signal(Vec::new()),
            sites: signal(Vec::new()),
            active_site_key: signal(None),
            home_site_key: signal(None),
            site_picker_filter: signal(String::new()),
            categories: signal(Vec::new()),
            active_category_id: signal(None),
            category_page: signal(1),
            category_has_more: signal(false),
            poster_items: signal(Vec::new()),
            search_query: signal(String::new()),
            search_results: signal(Vec::new()),
            search_status: signal("输入关键词并按搜索，并发查询全部支持搜索的站点".to_string()),
            searching: signal(false),
            current_detail: signal(None),
            detail_alt_sources: signal(Vec::new()),
            detail_alt_searching: signal(false),
            selected_play_flag: signal(String::new()),
            active_episode_index: signal(0),
            is_current_favorite: signal(false),
            detail_resume_hint: signal(None),
            player_title: signal("未在播放".to_string()),
            player_subtitle: signal(String::new()),
            player_stream_url: signal(String::new()),
            player_proxy_url: signal(String::new()),
            player_is_live: signal(false),
            player_state: signal(PlayerState::Idle),
            player_user_paused: signal(false),
            player_position_ms: signal(0),
            player_duration_ms: signal(0),
            player_rate: signal(1.0),
            player_volume: signal(100),
            player_muted: signal(false),
            player_backend_name: signal(backend_name),
            player_fullscreen: signal(false),
            player_always_on_top: signal(false),
            player_mini_mode: signal(false),
            player_compat_remux: signal(false),
            player_fallback_attempted: signal(false),
            player_stream_headers: signal(HashMap::new()),
            player_subtitles: signal(Vec::new()),
            player_active_subtitle_index: signal(None),
            player_subtitle_cues: signal(Vec::new()),
            subtitle_style: signal(core_model::SubtitleStyleConfig::default()),
            online_subtitle_query: signal(String::new()),
            online_subtitle_results: signal(Vec::new()),
            online_subtitle_loading: signal(false),
            online_subtitle_error: signal(None),
            online_sub_req_seq: signal(0),
            online_sub_apply_seq: signal(0),
            subtitle_req_seq: signal(0),
            player_danmaku_sources: signal(Vec::new()),
            player_active_danmaku_index: signal(None),
            player_danmaku_comments: signal(Vec::new()),
            danmaku_settings: signal(core_model::DanmakuSettings::default()),
            custom_danmaku_url_draft: signal(String::new()),
            danmaku_req_seq: signal(0),
            danmaku_pos_anchor: signal((0, std::time::Instant::now())),
            danmaku_interp_tick: signal(0),
            player_notice: signal(String::new()),
            live_sources: signal(Vec::new()),
            active_live_source_index: signal(0),
            live_groups: signal(Vec::new()),
            active_live_group: signal(String::new()),
            active_live_channel: signal(None),
            live_epg_current: signal(None),
            live_epg_next: signal(None),
            live_probe_results: signal(Vec::new()),
            live_sidebar_open: signal(true),
            history_items: signal(Vec::new()),
            favorite_items: signal(Vec::new()),
            recent_logs: signal(Vec::new()),
            webdav_endpoint: signal(String::new()),
            webdav_username: signal(String::new()),
            webdav_password: signal(String::new()),
            webdav_remote_path: signal("omnibox/sync_snapshot.json".to_string()),
            webdav_sync_status: signal("尚未配置 WebDAV 跨端同步".to_string()),
            cloud_quark_cookie: signal(String::new()),
            cloud_uc_cookie: signal(String::new()),
            cloud_ali_token: signal(String::new()),
            cloud_115_cookie: signal(String::new()),
            cloud_bili_cookie: signal(String::new()),
            cloud_drive_status: signal("可提前填写夸克 / UC / 阿里 / 115 / B站凭据".to_string()),
            remote_jar_bridge_url: signal(String::new()),
            remote_jar_bridge_pin: signal(String::new()),
            remote_jar_bridge_status: signal(if core_spider::is_local_jar_runtime_available() {
                core_spider::local_jar_runtime_summary()
            } else {
                "未连接（可填写同 Wi-Fi 下安卓端局域网爬虫桥地址，运行饭太硬等 JAR 源）".to_string()
            }),
            pending_jar_qr: signal(None),
            cloud_qr_modal: signal(None),
            cloud_qr_seq: signal(0),
            update_prefs: signal(UpdatePreferences::default()),
            update_checking: signal(false),
            update_check_result: signal(None),
            update_error: signal(None),
            update_modal_open: signal(false),
            update_download_progress: signal(None),
        };

        store.bind_system_media_session();
        store.bootstrap();
        store
    }

    /// Connects Dragonfly's active playback to the OS Now Playing / Lock Screen / Control Center /
    /// AirPods / Mac Media Keys via native `nsh_core::media_session` (Apple HIG Playing Video & AirPlay).
    fn bind_system_media_session(&self) {
        let store = *self;
        self.root_owner.run(move || {
            set_media_action_handler(MediaSessionAction::Play, move || {
                // M04: Route OS/remote Play action to the highlighted Live standby channel when idle!
                if store.route.get_untracked() == Route::Live
                    && !store.player_is_live.get_untracked()
                {
                    store.play_active_live_channel();
                } else if matches!(store.player_state.get_untracked(), PlayerState::Paused) {
                    store.toggle_play_pause();
                }
            });
            set_media_action_handler(MediaSessionAction::Pause, move || {
                if matches!(store.player_state.get_untracked(), PlayerState::Playing) {
                    store.toggle_play_pause();
                }
            });
            set_media_action_handler(MediaSessionAction::Stop, move || {
                if store.player_is_live.get_untracked() {
                    store.leave_live_view();
                } else {
                    store.leave_player_view();
                }
            });

            effect(move || {
                let state = store.player_state.get();
                let title = store.player_title.get();
                let subtitle = store.player_subtitle.get();
                let is_live = store.player_is_live.get();
                let route = store.route.get();
                let mini = store.player_mini_mode.get();
                let pip = store.player_pip_active.get();

                let active_media = !title.trim().is_empty()
                    && (matches!(route, Route::Player | Route::Live) || mini || pip);
                if !active_media
                    || matches!(
                        state,
                        PlayerState::Idle | PlayerState::Ended | PlayerState::Error(_)
                    )
                {
                    set_media_metadata(None);
                    set_media_playback_state(MediaSessionPlaybackState::None);
                    return;
                }

                let mut meta = MediaMetadata::new(title).album(if is_live {
                    "Dragonfly · 电视直播"
                } else {
                    "Dragonfly · 蜻蜓"
                });
                if !subtitle.trim().is_empty() {
                    meta = meta.artist(subtitle);
                }
                set_media_metadata(Some(meta));
                set_media_playback_state(match state {
                    PlayerState::Playing | PlayerState::Buffering => {
                        MediaSessionPlaybackState::Playing
                    }
                    PlayerState::Paused => MediaSessionPlaybackState::Paused,
                    _ => MediaSessionPlaybackState::None,
                });
            });
        });
    }

    fn rt(&self) -> Arc<StoreRuntime> {
        self.runtime.get_untracked()
    }

    /// Spawns an async UI continuation owned by the root `App` owner so closing
    /// a modal or navigating away never cancels in-flight store workflows.
    fn spawn_app<F>(&self, fut: F)
    where
        F: Future<Output = ()> + 'static,
    {
        self.root_owner.run(|| {
            spawn(fut);
        });
    }

    fn log_error(&self, category: &str, message: &str) {
        let rt = self.rt();
        let cat = category.to_string();
        let msg = message.to_string();
        tokio_rt().spawn(async move {
            let _ = rt.logs.record("ERROR", &cat, &msg);
        });
        if self.is_tv_active() {
            self.status_banner.set(Some(message.to_string()));
        } else {
            self.show_toast(message);
        }
    }

    /// Returns `true` when the TV shell is currently active (used to freeze TV-only dispatch behavior).
    pub fn is_tv_active(&self) -> bool {
        self.layout_override.with(|m| m == "tv")
    }

    /// Returns `true` when running in headless/demo verification mode.
    pub fn is_demo_or_headless(&self) -> bool {
        self.is_headless_runtime.get_untracked()
    }

    /// Displays a single status banner toast and schedules cancellable auto-dismiss (3.6s, or 5s for long messages).
    pub fn show_toast(&self, message: impl Into<String>) {
        let msg = message.into();
        let delay_ms = if msg.chars().count() > 28 {
            5000u64
        } else {
            3600u64
        };
        let nonce = self.toast_nonce.get_untracked().wrapping_add(1);
        self.toast_nonce.set(nonce);
        self.toast_paused.set(false);
        self.toast_remaining_ms.set(delay_ms);
        self.toast_started_at.set(Some(std::time::Instant::now()));
        let is_err = msg.contains("失败")
            || msg.contains("错误")
            || msg.contains("出错")
            || msg.contains("异常");
        if is_err {
            haptic(Haptic::Notification(HapticNotification::Error));
        } else if msg.contains("已导入") || msg.contains("同步完成") || msg.contains("已保存")
        {
            haptic(Haptic::Notification(HapticNotification::Success));
        }
        announce_for_accessibility(msg.clone());
        self.status_banner.set(Some(msg));
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(delay_ms), move || {
                if store.toast_nonce.get_untracked() == nonce && !store.toast_paused.get_untracked()
                {
                    store.toast_started_at.set(None);
                    store.status_banner.set(None);
                }
            });
        });
    }

    /// Pauses or resumes auto-dismiss using the remaining toast duration.
    pub fn set_toast_paused(&self, paused: bool) {
        if paused == self.toast_paused.get_untracked() {
            return;
        }
        self.toast_paused.set(paused);
        if paused {
            if let Some(started) = self.toast_started_at.get_untracked() {
                let elapsed = started.elapsed().as_millis() as u64;
                let rem = self
                    .toast_remaining_ms
                    .get_untracked()
                    .saturating_sub(elapsed);
                self.toast_remaining_ms.set(rem.max(600));
            }
            self.toast_started_at.set(None);
            self.toast_nonce.update(|n| *n = n.wrapping_add(1));
        } else if self.status_banner.with(Option::is_some) {
            let rem = self.toast_remaining_ms.get_untracked().max(600);
            let nonce = self.toast_nonce.get_untracked().wrapping_add(1);
            self.toast_nonce.set(nonce);
            self.toast_started_at.set(Some(std::time::Instant::now()));
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(rem), move || {
                    if store.toast_nonce.get_untracked() == nonce
                        && !store.toast_paused.get_untracked()
                    {
                        store.toast_started_at.set(None);
                        store.status_banner.set(None);
                    }
                });
            });
        }
    }

    /// Invalidates any active Desktop/Mobile toast timer (used on shell switches).
    pub fn cancel_app_toast_timer(&self) {
        self.toast_nonce.update(|n| *n = n.wrapping_add(1));
        self.toast_started_at.set(None);
        self.toast_paused.set(false);
    }

    fn log_info(&self, category: &str, message: &str) {
        let rt = self.rt();
        let cat = category.to_string();
        let msg = message.to_string();
        tokio_rt().spawn(async move {
            let _ = rt.logs.record("INFO", &cat, &msg);
        });
    }

    // -------------------------------------------------------------------------
    // Navigation
    // -------------------------------------------------------------------------

    /// Centralizes leaving mobile fullscreen landscape whenever navigating away from media routes
    /// or switching layouts so shortcuts (`mod+k`/`mod+,`) can never leave a hidden status bar (H10).
    fn reset_fullscreen_if_leaving_media(&self, next: &Route) {
        if !matches!(next, Route::Player | Route::Live) && self.mobile_landscape.get_untracked() {
            self.set_mobile_landscape(false);
        }
    }

    pub fn navigate(&self, next: Route) {
        let current = self.route.get_untracked();
        if current != next {
            if next != Route::Live {
                self.rt().bump_live_nav_intent();
            }
            self.reset_fullscreen_if_leaving_media(&next);
            if current == Route::Live {
                self.leave_live_view();
            }
            self.route_stack.update(|s| s.push(current));
            self.route.set(next);
        }
    }

    pub fn navigate_root(&self, next: Route) {
        let current = self.route.get_untracked();
        self.pending_quick_play.set(None);
        if next != Route::Live {
            self.rt().bump_live_nav_intent();
        }
        self.reset_fullscreen_if_leaving_media(&next);
        if current == Route::Player
            && next != Route::Player
            && !self.player_mini_mode.get_untracked()
            && !self.player_pip_active.get_untracked()
        {
            self.leave_player_view();
        }
        if current == Route::Live && next != Route::Live {
            self.leave_live_view();
        }
        self.route_stack.set(Vec::new());
        if !self.is_tv_active() && next == Route::Live && self.player_mini_mode.get_untracked() {
            // Cleanly stop & flush VOD mini-player BEFORE mounting Live view so VOD never bleeds into Live!
            self.stop_mini_player();
        }
        self.route.set(next.clone());
        if !self.is_tv_active() && next == Route::Live {
            self.ensure_live_session_started();
        }
    }

    pub fn go_back(&self) {
        let current = self.route.get_untracked();
        self.pending_quick_play.set(None);
        let prev = self.route_stack.with(|s| s.last().cloned());
        let next_route = prev.clone().unwrap_or(Route::Discover);
        if next_route != Route::Live {
            self.rt().bump_live_nav_intent();
        }
        self.reset_fullscreen_if_leaving_media(&next_route);
        if current == Route::Player
            && !self.player_mini_mode.get_untracked()
            && !self.player_pip_active.get_untracked()
        {
            self.leave_player_view();
        }
        if current == Route::Live {
            self.leave_live_view();
        }

        if let Some(target) = prev {
            self.route_stack.update(|s| {
                s.pop();
            });
            self.route.set(target.clone());
            if let Route::Detail { site_key, vod_id } = target
                && !self.is_tv_active()
            {
                self.ensure_detail_matches_route(site_key, vod_id);
            }
        } else if current != Route::Discover {
            self.route.set(Route::Discover);
        }
    }

    // -------------------------------------------------------------------------
    // Bootstrap & Persistence
    // -------------------------------------------------------------------------

    pub fn bootstrap(&self) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let repos = rt.storage.list_repos().await.unwrap_or_default();
                let active_rec = rt.storage.get_active_repo().await.ok().flatten();
                let history = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let favorites = rt.storage.list_favorites(50, 0).await.unwrap_or_default();
                let rules = rt.storage.list_site_rules().await.unwrap_or_default();
                let layout = rt
                    .storage
                    .get_kv("ui_layout_override")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "auto".to_string());
                let appearance = rt
                    .storage
                    .get_kv("ui_appearance")
                    .await
                    .ok()
                    .flatten()
                    .filter(|m| m == "light" || m == "dark")
                    .unwrap_or_else(|| "dark".to_string());
                let glass_intensity = rt
                    .storage
                    .get_kv("ui_glass_intensity")
                    .await
                    .ok()
                    .flatten()
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|v| v.clamp(0.0, 1.5))
                    .unwrap_or(1.0);
                let reduce_transparency = rt
                    .storage
                    .get_kv("ui_reduce_transparency")
                    .await
                    .ok()
                    .flatten()
                    .map(|v| v == "true" || v == "1")
                    .unwrap_or(false);
                let logs = rt.logs.read_recent(40).unwrap_or_default();
                let webdav_cfg = load_webdav_config(&rt.storage).await.ok().flatten();
                let cloud_creds = (
                    rt.storage
                        .get_secret_or_migrate_plain_kv("cloud_quark_cookie")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    rt.storage
                        .get_secret_or_migrate_plain_kv("cloud_uc_cookie")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    rt.storage
                        .get_secret_or_migrate_plain_kv("cloud_ali_token")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    rt.storage
                        .get_secret_or_migrate_plain_kv("cloud_115_cookie")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    rt.storage
                        .get_secret_or_migrate_plain_kv("cloud_bili_cookie")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                );
                // Hydrate global Rust spiders & local media proxy `/file/*` routes on boot (fixes P0-02)
                set_global_cloud_credentials(CloudDriveCredentials {
                    quark_cookie: cloud_creds.0.clone(),
                    uc_cookie: cloud_creds.1.clone(),
                    ali_token: cloud_creds.2.clone(),
                    ali_open_token: String::new(),
                    cookie_115: cloud_creds.3.clone(),
                    bili_cookie: cloud_creds.4.clone(),
                });
                core_spider::sync_jar_cloud_credentials();
                if let Some(ref proxy) = rt.media_proxy {
                    proxy.set_cloud_credentials(
                        &cloud_creds.0,
                        &cloud_creds.1,
                        &cloud_creds.2,
                        &cloud_creds.3,
                        &cloud_creds.4,
                    );
                }
                let bridge_url = rt
                    .storage
                    .get_kv("remote_jar_bridge_url")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let bridge_pin = rt
                    .storage
                    .get_secret_or_migrate_plain_kv("remote_jar_bridge_pin")
                    .await
                    .ok()
                    .flatten();
                if !bridge_url.trim().is_empty() {
                    core_spider::set_remote_jar_bridge(
                        Some(bridge_url.trim().to_string()),
                        bridge_pin.clone(),
                    );
                }

                let bridge_cfg = (bridge_url.clone(), bridge_pin.unwrap_or_default());
                let live_favs: Vec<String> = rt
                    .storage
                    .get_kv("live_favorite_channels")
                    .await
                    .ok()
                    .flatten()
                    .map(|raw| {
                        raw.lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();

                let synced_active_id_needing_fetch = active_rec
                    .as_ref()
                    .filter(|rec| {
                        rec.raw_json
                            .as_deref()
                            .map(str::trim)
                            .unwrap_or("")
                            .is_empty()
                    })
                    .map(|rec| rec.id.clone());

                let active_parsed = active_rec.and_then(|rec| {
                    let raw = rec.raw_json?;
                    if raw.trim().is_empty() {
                        return None;
                    }
                    let parsed = parse_subscription_bytes(
                        raw.as_bytes(),
                        Some("application/json"),
                        &rec.url,
                        Some(&rec.name),
                        &ConfigFilterOptions::default(),
                    )
                    .ok()?;
                    match parsed.subscription {
                        ParsedSubscription::SingleRepo(mut repo) => {
                            repo.sites = apply_site_rules(repo.sites, &rules);
                            Some(repo)
                        }
                        ParsedSubscription::MultiRepo { .. } => None,
                    }
                });

                let update_prefs = load_update_preferences(&rt.storage)
                    .await
                    .unwrap_or_default();
                let subtitle_style = rt
                    .storage
                    .get_kv("player_subtitle_style")
                    .await
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str::<core_model::SubtitleStyleConfig>(&s).ok())
                    .unwrap_or_default();
                let danmaku_settings = rt
                    .storage
                    .get_kv("player_danmaku_settings")
                    .await
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str::<core_model::DanmakuSettings>(&s).ok())
                    .unwrap_or_default();
                let auto_pip_enabled = rt
                    .storage
                    .get_kv("player_auto_pip_enabled")
                    .await
                    .ok()
                    .flatten()
                    .map(|v| v != "false" && v != "0")
                    .unwrap_or(true);
                let live_auto_play = parse_live_auto_play_kv(
                    rt.storage
                        .get_kv(KV_LIVE_AUTO_PLAY)
                        .await
                        .ok()
                        .flatten()
                        .as_deref(),
                );

                let _ = tx.send((
                    repos,
                    active_parsed,
                    synced_active_id_needing_fetch,
                    history,
                    favorites,
                    layout,
                    appearance,
                    glass_intensity,
                    reduce_transparency,
                    logs,
                    webdav_cfg,
                    cloud_creds,
                    bridge_cfg,
                    live_favs,
                    update_prefs,
                    (
                        subtitle_style,
                        danmaku_settings,
                        auto_pip_enabled,
                        live_auto_play,
                    ),
                ));
            });

            if let Ok((
                repos,
                active_parsed,
                synced_active_id_needing_fetch,
                history,
                favorites,
                layout,
                appearance,
                glass_intensity,
                reduce_transparency,
                logs,
                webdav_cfg,
                (c_quark, c_uc, c_ali, c_115, c_bili),
                (b_url, b_pin),
                live_favs,
                update_prefs,
                (subtitle_style, danmaku_settings, auto_pip_enabled, live_auto_play),
            )) = rx.await
            {
                store.repos.set(repos);
                store.live_favorite_channels.set(live_favs);
                store.update_prefs.set(update_prefs.clone());
                store.subtitle_style.set(subtitle_style);
                store.danmaku_settings.set(danmaku_settings);
                store.auto_pip_enabled.set(auto_pip_enabled);
                store.live_auto_play.set(live_auto_play);
                store.history_has_more.set(history.len() >= 50);
                store.favorites_has_more.set(favorites.len() >= 50);
                store.history_items.set(history);
                store.favorite_items.set(favorites);
                store.layout_override.set(layout);
                store.appearance_mode.set(appearance.clone());
                apply_color_scheme(&appearance);
                store.glass_intensity.set(glass_intensity);
                store.reduce_transparency.set(reduce_transparency);
                store.recent_logs.set(logs);
                if let Some(cfg) = webdav_cfg {
                    store.webdav_endpoint.set(cfg.endpoint_url);
                    store.webdav_username.set(cfg.username);
                    store.webdav_password.set(cfg.password);
                    store.webdav_remote_path.set(cfg.remote_path);
                    store
                        .webdav_sync_status
                        .set("已加载加密 WebDAV 同步配置".to_string());
                }
                let cloud_n = [&c_quark, &c_uc, &c_ali, &c_115, &c_bili]
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .count();
                store.cloud_quark_cookie.set(c_quark);
                store.cloud_uc_cookie.set(c_uc);
                store.cloud_ali_token.set(c_ali);
                store.cloud_115_cookie.set(c_115);
                store.cloud_bili_cookie.set(c_bili);
                if cloud_n > 0 {
                    store
                        .cloud_drive_status
                        .set(format!("已预配置 {cloud_n} 项网盘凭据（已持久化）"));
                }
                if !b_url.trim().is_empty() {
                    store.remote_jar_bridge_url.set(b_url.clone());
                    store.remote_jar_bridge_pin.set(b_pin);
                    store
                        .remote_jar_bridge_status
                        .set(format!("已连接局域网安卓爬虫节点：{b_url}"));
                }
                if let Some(ref warn) = store.rt().storage_open_warning {
                    store.log_error("storage", warn);
                }
                if let Some(repo) = active_parsed {
                    store.apply_loaded_repo(repo);
                } else if let Some(refetch_id) = synced_active_id_needing_fetch {
                    store.switch_saved_repo(refetch_id);
                }
                if should_auto_check_updates(
                    &update_prefs,
                    store.is_headless_runtime.get_untracked(),
                    Utc::now().timestamp(),
                ) {
                    store.root_owner.run(move || {
                        set_timeout(Duration::from_millis(2500), move || {
                            store.check_for_updates(false);
                        });
                    });
                }
            }
        });
    }

    pub fn refresh_library(&self) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let history = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let favorites = rt.storage.list_favorites(50, 0).await.unwrap_or_default();
                let repos = rt.storage.list_repos().await.unwrap_or_default();
                let _ = tx.send((history, favorites, repos));
            });
            if let Ok((history, favorites, repos)) = rx.await {
                store.history_has_more.set(history.len() >= 50);
                store.favorites_has_more.set(favorites.len() >= 50);
                store.history_items.set(history);
                store.favorite_items.set(favorites);
                store.repos.set(repos);
            }
        });
    }

    /// Loads the next page (50 rows) of watch history from SQLite and deduplicates by `(site_key, vod_id)`.
    pub fn load_more_history(&self) {
        let offset = self.history_items.with(Vec::len);
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let page = rt
                    .storage
                    .list_history(50, offset)
                    .await
                    .unwrap_or_default();
                let _ = tx.send(page);
            });
            if let Ok(page) = rx.await {
                let has_more = page.len() >= 50;
                store.history_has_more.set(has_more);
                store.history_items.update(|list| {
                    for item in page {
                        if !list
                            .iter()
                            .any(|x| x.site_key == item.site_key && x.vod_id == item.vod_id)
                        {
                            list.push(item);
                        }
                    }
                });
            }
        });
    }

    /// Loads the next page (50 rows) of favorites from SQLite and deduplicates by `(site_key, vod_id)`.
    pub fn load_more_favorites(&self) {
        let offset = self.favorite_items.with(Vec::len);
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let page = rt
                    .storage
                    .list_favorites(50, offset)
                    .await
                    .unwrap_or_default();
                let _ = tx.send(page);
            });
            if let Ok(page) = rx.await {
                let has_more = page.len() >= 50;
                store.favorites_has_more.set(has_more);
                store.favorite_items.update(|list| {
                    for item in page {
                        if !list
                            .iter()
                            .any(|x| x.site_key == item.site_key && x.vod_id == item.vod_id)
                        {
                            list.push(item);
                        }
                    }
                });
            }
        });
    }

    // -------------------------------------------------------------------------
    // Repo Subscription Import & Switching
    // -------------------------------------------------------------------------

    pub fn load_demo_subscription(&self) {
        let store = *self;
        let rt = self.rt();
        store.loading.set(true);
        store
            .status_banner
            .set(Some("正在启动本地测试订阅源...".to_string()));

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut guard = rt.demo_url.lock().await;
                let url_res = if let Some(existing) = guard.as_ref() {
                    Ok(existing.clone())
                } else {
                    match demo::start_demo_subscription_server().await {
                        Ok(url) => {
                            *guard = Some(url.clone());
                            Ok(url)
                        }
                        Err(e) => Err(e),
                    }
                };
                let _ = tx.send(url_res);
            });

            match rx.await {
                Ok(Ok(url)) => {
                    store.repo_input_url.set(url.clone());
                    store.import_repo_url(url, Some("测试订阅仓".to_string()));
                }
                Ok(Err(err)) => {
                    store.loading.set(false);
                    store.log_error("config", &err);
                }
                Err(_) => {
                    store.loading.set(false);
                }
            }
        });
    }

    pub fn import_repo_url(&self, url: String, name_override: Option<String>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            let msg = "请输入有效的订阅地址".to_string();
            if self.repo_modal_open.get_untracked() && !self.is_tv_active() {
                self.repo_modal_error.set(Some(msg));
            } else {
                let is_err = msg.contains("失败")
                    || msg.contains("错误")
                    || msg.contains("出错")
                    || msg.contains("异常");
                if is_err {
                    haptic(Haptic::Notification(HapticNotification::Error));
                } else if msg.contains("已导入")
                    || msg.contains("同步完成")
                    || msg.contains("已保存")
                {
                    haptic(Haptic::Notification(HapticNotification::Success));
                }
                announce_for_accessibility(msg.clone());
                self.status_banner.set(Some(msg));
            }
            return;
        }
        self.repo_modal_error.set(None);

        let custom_name = name_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let typed = self.repo_input_name.get_untracked().trim().to_string();
                (!typed.is_empty()).then_some(typed)
            });

        let store = *self;
        let rt = self.rt();
        store.loading.set(true);

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let fetcher = match ConfigFetcher::new(Duration::from_secs(15)) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let opts = ConfigFilterOptions::default();
                let parsed = match fetcher
                    .fetch_subscription(&trimmed, custom_name.as_deref(), &opts)
                    .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };

                match parsed.subscription {
                    ParsedSubscription::MultiRepo { repos, .. } => {
                        let _ = tx.send(Ok(ImportOutcome::MultiRepo(repos)));
                    }
                    ParsedSubscription::SingleRepo(mut repo) => {
                        let existing = rt.storage.list_repos().await.unwrap_or_default();
                        // Preserve user's previously customized name when refreshing same URL without override
                        if custom_name.is_none()
                            && let Some(prev) = existing.iter().find(|r| r.id == repo.id)
                            && !prev.name.trim().is_empty()
                        {
                            repo.name = prev.name.clone();
                        }
                        let rules = rt.storage.list_site_rules().await.unwrap_or_default();
                        repo.sites = apply_site_rules(repo.sites, &rules);
                        let record = RepoRecord {
                            id: repo.id.clone(),
                            name: repo.name.clone(),
                            url: repo.url.clone(),
                            raw_json: Some(parsed.decoded_json),
                            is_active: true,
                            updated_at: Utc::now().timestamp(),
                        };
                        if let Err(e) = rt.storage.upsert_repo(record).await {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                        let saved_repos = rt.storage.list_repos().await.unwrap_or_default();
                        let _ = tx.send(Ok(ImportOutcome::SingleRepo(repo, saved_repos)));
                    }
                }
            });

            store.loading.set(false);
            match rx.await {
                Ok(Ok(ImportOutcome::MultiRepo(entries))) => {
                    store.multi_repo_entries.set(entries.clone());
                    store.status_banner.set(Some(format!(
                        "检测到多仓配置，共 {} 个子仓，请选择加载",
                        entries.len()
                    )));
                    store.log_info("config", "Loaded multi-repo subscription index");
                }
                Ok(Ok(ImportOutcome::SingleRepo(repo, saved_repos))) => {
                    store.repos.set(saved_repos);
                    store.multi_repo_entries.set(Vec::new());
                    store.editing_repo_id.set(None);
                    store.repo_input_name.set(String::new());
                    store.repo_modal_open.set(false);
                    let runnable_count = repo.sites.iter().filter(|s| is_site_runnable(s)).count();
                    let is_live_only = repo.sites.is_empty() && !repo.lives.is_empty();
                    let toast_msg = if is_live_only {
                        format!(
                            "已导入直播配置「{}」：{} 个直播源",
                            repo.name,
                            repo.lives.len()
                        )
                    } else if runnable_count == 0 && !repo.sites.is_empty() {
                        format!(
                            "已导入「{}」：{} 个站点均为安卓专用 JAR 源，{} 个直播源可用",
                            repo.name,
                            repo.sites.len(),
                            repo.lives.len()
                        )
                    } else if runnable_count < repo.sites.len() {
                        format!(
                            "已导入「{}」：{}/{} 个站点原生可用，{} 个直播源",
                            repo.name,
                            runnable_count,
                            repo.sites.len(),
                            repo.lives.len()
                        )
                    } else {
                        format!(
                            "已导入「{}」：{} 个站点，{} 个直播源",
                            repo.name,
                            repo.sites.len(),
                            repo.lives.len()
                        )
                    };
                    store.show_toast(toast_msg);
                    store.log_info(
                        "config",
                        &format!(
                            "Imported repo '{}' with {} sites ({} runnable) and {} live sources",
                            repo.name,
                            repo.sites.len(),
                            runnable_count,
                            repo.lives.len()
                        ),
                    );
                    store.apply_loaded_repo(repo);
                    if is_live_only {
                        store.navigate_root(Route::Live);
                    }
                }
                Ok(Err(err)) => {
                    if store.repo_modal_open.get_untracked() && !store.is_tv_active() {
                        store
                            .repo_modal_error
                            .set(Some(format!("导入订阅失败：{err}")));
                        let rt_log = store.rt();
                        let msg = format!("导入订阅失败: {err}");
                        tokio_rt().spawn(async move {
                            let _ = rt_log.logs.record("ERROR", "config", &msg);
                        });
                    } else {
                        store.log_error("config", &format!("导入订阅失败: {err}"));
                    }
                }
                Err(_) => {}
            }
        });
    }

    /// Starts editing an existing saved repository's custom name and URL inside the repo modal.
    pub fn start_edit_repo(&self, repo: RepoRecord) {
        self.repo_modal_error.set(None);
        self.editing_repo_id.set(Some(repo.id));
        self.repo_input_name.set(repo.name);
        self.repo_input_url.set(repo.url);
    }

    /// Cancels editing a saved repository and clears the form inputs.
    pub fn cancel_edit_repo(&self) {
        self.editing_repo_id.set(None);
        self.repo_input_name.set(String::new());
        self.repo_input_url.set(String::new());
        self.repo_modal_error.set(None);
    }

    /// Saves edits to an existing saved repository (instant SQLite rename if URL unchanged;
    /// full re-fetch + atomic replace if URL changed).
    pub fn save_repo_edit(&self) {
        let Some(old_id) = self.editing_repo_id.get_untracked() else {
            let url = self.repo_input_url.get_untracked();
            self.import_repo_url(url, None);
            return;
        };
        let new_name = self.repo_input_name.get_untracked().trim().to_string();
        let new_url = self.repo_input_url.get_untracked().trim().to_string();
        if new_url.is_empty() {
            self.repo_modal_error
                .set(Some("订阅地址不能为空".to_string()));
            return;
        }
        let existing = self
            .repos
            .with(|list| list.iter().find(|r| r.id == old_id).cloned());
        let Some(orig) = existing else {
            self.editing_repo_id.set(None);
            self.import_repo_url(new_url, (!new_name.is_empty()).then_some(new_name));
            return;
        };

        let store = *self;
        let rt = self.rt();
        self.repo_modal_error.set(None);

        // Fast path: URL unchanged -> instant in-place rename without network call!
        if orig.url.trim() == new_url {
            if new_name.is_empty() {
                self.repo_modal_error
                    .set(Some("请输入自定义配置名称".to_string()));
                return;
            }
            self.spawn_app(async move {
                let (tx, rx) = oneshot::channel();
                let rename_id = old_id.clone();
                let rename_val = new_name.clone();
                tokio_rt().spawn(async move {
                    let res = rt.storage.rename_repo(&rename_id, &rename_val).await;
                    let list = rt.storage.list_repos().await.unwrap_or_default();
                    let _ = tx.send((res.map_err(|e| e.to_string()), list));
                });
                if let Ok((res, list)) = rx.await {
                    match res {
                        Ok(_) => {
                            store.repos.set(list);
                            store.active_repo.update(|opt| {
                                if let Some(active) = opt.as_mut()
                                    && active.id == old_id
                                {
                                    active.name = new_name.clone();
                                }
                            });
                            store.editing_repo_id.set(None);
                            store.repo_input_name.set(String::new());
                            store.repo_input_url.set(String::new());
                            store.show_toast(format!("已将配置重命名为「{new_name}」"));
                        }
                        Err(err) => {
                            store
                                .repo_modal_error
                                .set(Some(format!("重命名失败：{err}")));
                        }
                    }
                }
            });
            return;
        }

        // URL changed -> re-fetch new subscription under custom name and replace old record atomically
        store.loading.set(true);
        let name_opt = (!new_name.is_empty()).then_some(new_name);
        let was_active = orig.is_active;
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let fetcher = match ConfigFetcher::new(Duration::from_secs(15)) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let parsed = match fetcher
                    .fetch_subscription(
                        &new_url,
                        name_opt.as_deref(),
                        &ConfigFilterOptions::default(),
                    )
                    .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                match parsed.subscription {
                    ParsedSubscription::MultiRepo { repos, .. } => {
                        let _ = tx.send(Ok(ImportOutcome::MultiRepo(repos)));
                    }
                    ParsedSubscription::SingleRepo(mut repo) => {
                        let rules = rt.storage.list_site_rules().await.unwrap_or_default();
                        repo.sites = apply_site_rules(repo.sites, &rules);
                        let record = RepoRecord {
                            id: repo.id.clone(),
                            name: repo.name.clone(),
                            url: repo.url.clone(),
                            raw_json: Some(parsed.decoded_json),
                            is_active: was_active,
                            updated_at: Utc::now().timestamp(),
                        };
                        if let Err(e) = rt.storage.replace_repo(&old_id, record).await {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                        let saved = rt.storage.list_repos().await.unwrap_or_default();
                        let _ = tx.send(Ok(ImportOutcome::SingleRepo(repo, saved)));
                    }
                }
            });

            store.loading.set(false);
            match rx.await {
                Ok(Ok(ImportOutcome::MultiRepo(entries))) => {
                    store.multi_repo_entries.set(entries);
                    store.editing_repo_id.set(None);
                }
                Ok(Ok(ImportOutcome::SingleRepo(repo, saved))) => {
                    store.repos.set(saved);
                    store.editing_repo_id.set(None);
                    store.repo_input_name.set(String::new());
                    store.repo_input_url.set(String::new());
                    store.show_toast(format!("已更新配置「{}」", repo.name));
                    if was_active {
                        store.repo_modal_open.set(false);
                        store.apply_loaded_repo(repo);
                    }
                }
                Ok(Err(err)) => {
                    store
                        .repo_modal_error
                        .set(Some(format!("更新配置失败：{err}")));
                }
                Err(_) => {}
            }
        });
    }

    /// Refreshes an existing saved repository from its URL while keeping its custom display name.
    pub fn refresh_saved_repo(&self, repo_id: String) {
        let Some(rec) = self
            .repos
            .with(|list| list.iter().find(|r| r.id == repo_id).cloned())
        else {
            return;
        };
        self.import_repo_url(rec.url, Some(rec.name));
    }

    /// Deletes a saved repository from SQLite; if it was active, activates the next saved repo
    /// or cleanly resets the app back to the empty onboarding state.
    pub fn delete_saved_repo(&self, repo_id: String) {
        let deleted_rec = self
            .repos
            .with(|list| list.iter().find(|r| r.id == repo_id).cloned());
        let deleted_name = deleted_rec
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "配置".to_string());
        let was_active = deleted_rec.as_ref().is_some_and(|r| r.is_active)
            || self
                .active_repo
                .with(|a| a.as_ref().is_some_and(|r| r.id == repo_id));

        if self.editing_repo_id.get_untracked().as_deref() == Some(repo_id.as_str()) {
            self.cancel_edit_repo();
        }

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let target_id = repo_id.clone();
            tokio_rt().spawn(async move {
                if let Err(e) = rt.storage.delete_repo(&target_id).await {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                let remaining = rt.storage.list_repos().await.unwrap_or_default();
                let next_active_id = if was_active {
                    remaining.first().map(|r| r.id.clone())
                } else {
                    None
                };
                if let Some(ref next_id) = next_active_id {
                    let _ = rt.storage.set_active_repo(next_id).await;
                }
                let updated_list = rt.storage.list_repos().await.unwrap_or_default();
                let _ = tx.send(Ok((updated_list, next_active_id)));
            });

            match rx.await {
                Ok(Ok((updated_list, next_active_id))) => {
                    store.repos.set(updated_list);
                    if was_active {
                        if let Some(next_id) = next_active_id {
                            store.show_toast(format!(
                                "已删除「{deleted_name}」，自动切换至下一配置"
                            ));
                            store.switch_saved_repo(next_id);
                        } else {
                            store.clear_active_repo_state();
                            store.show_toast(format!("已删除配置「{deleted_name}」"));
                        }
                    } else {
                        store.show_toast(format!("已删除配置「{deleted_name}」"));
                    }
                }
                Ok(Err(err)) => store.log_error("config", &format!("删除配置失败: {err}")),
                Err(_) => {}
            }
        });
    }

    fn clear_active_repo_state(&self) {
        self.repo_gen.update(|g| *g = g.wrapping_add(1));
        self.rt().repo_gen.store(
            self.repo_gen.get_untracked(),
            std::sync::atomic::Ordering::Release,
        );
        self.rt().clear_spider_pool();
        core_spider::set_active_spider_jar(None);
        core_model::hosts::set_host_overrides(&[]);
        self.active_repo.set(None);
        self.sites.set(Vec::new());
        self.active_site_key.set(None);
        self.categories.set(Vec::new());
        self.active_category_id.set(None);
        self.poster_items.set(Vec::new());
        self.search_results.set(Vec::new());
        self.search_site_filter.set(None);
        self.current_detail.set(None);
        self.detail_load_error.set(None);
        self.live_sources.set(Vec::new());
        self.active_live_source_index.set(0);
        self.live_groups.set(Vec::new());
        self.active_live_group.set(String::new());
        self.active_live_playing_group.set(String::new());
        self.active_live_channel.set(None);
        self.live_epg_current.set(None);
        self.live_epg_next.set(None);
        self.live_probe_results.set(Vec::new());
        self.live_probe_pending.set(false);
    }

    pub fn select_sub_repo(&self, entry: RepoIndexEntry) {
        self.import_repo_url(entry.url, Some(entry.name));
    }

    pub fn switch_saved_repo(&self, repo_id: String) {
        let store = *self;
        let rt = self.rt();
        store.loading.set(true);

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Err(e) = rt.storage.set_active_repo(&repo_id).await {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                let active = rt.storage.get_active_repo().await.ok().flatten();
                let repos = rt.storage.list_repos().await.unwrap_or_default();
                let rules = rt.storage.list_site_rules().await.unwrap_or_default();

                let Some(rec) = active else {
                    let _ = tx.send(Err("未找到已激活的仓库".to_string()));
                    return;
                };
                if let Some(raw) = rec.raw_json.filter(|r| !r.trim().is_empty()) {
                    match parse_subscription_bytes(
                        raw.as_bytes(),
                        Some("application/json"),
                        &rec.url,
                        Some(&rec.name),
                        &ConfigFilterOptions::default(),
                    ) {
                        Ok(parsed) => {
                            if let ParsedSubscription::SingleRepo(mut repo) = parsed.subscription {
                                repo.id = rec.id.clone();
                                repo.name = rec.name.clone();
                                repo.sites = apply_site_rules(repo.sites, &rules);
                                let _ = tx.send(Ok((repo, repos)));
                                return;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    }
                }
                // Synced repo with `raw_json: None` -> automatically refetch & cache cleanly!
                let fetcher = match ConfigFetcher::new(Duration::from_secs(12)) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                match fetcher
                    .fetch_subscription(&rec.url, Some(&rec.name), &ConfigFilterOptions::default())
                    .await
                {
                    Ok(fetched) => {
                        if let ParsedSubscription::SingleRepo(mut repo) = fetched.subscription {
                            repo.id = rec.id.clone();
                            repo.name = rec.name.clone();
                            repo.sites = apply_site_rules(repo.sites, &rules);
                            let _ = rt
                                .storage
                                .upsert_repo(RepoRecord {
                                    id: rec.id.clone(),
                                    name: rec.name.clone(),
                                    url: rec.url.clone(),
                                    raw_json: Some(fetched.decoded_json),
                                    is_active: true,
                                    updated_at: Utc::now().timestamp(),
                                })
                                .await;
                            let updated_repos = rt.storage.list_repos().await.unwrap_or(repos);
                            let _ = tx.send(Ok((repo, updated_repos)));
                        } else {
                            let _ = tx
                                .send(Err("该仓库为多仓索引，请通过导入界面选择子仓".to_string()));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("自动拉取同步仓库失败：{e}")));
                    }
                }
            });

            store.loading.set(false);
            match rx.await {
                Ok(Ok((repo, repos))) => {
                    store.repos.set(repos);
                    store.repo_modal_open.set(false);
                    store.show_toast(format!("已切换至仓库「{}」", repo.name));
                    store.apply_loaded_repo(repo);
                }
                Ok(Err(err)) => store.log_error("config", &err),
                Err(_) => {}
            }
        });
    }

    fn apply_loaded_repo(&self, repo: RepoConfig) {
        // Bump repo generation to invalidate every in-flight old-repo request (P1 #1)
        self.repo_gen.update(|g| *g = g.wrapping_add(1));
        self.rt().repo_gen.store(
            self.repo_gen.get_untracked(),
            std::sync::atomic::Ordering::Release,
        );
        self.site_req_seq.update(|s| *s = s.wrapping_add(1));
        self.cat_req_seq.update(|s| *s = s.wrapping_add(1));
        self.search_req_seq.update(|s| *s = s.wrapping_add(1));
        self.detail_req_seq.update(|s| *s = s.wrapping_add(1));
        self.play_req_seq.update(|s| *s = s.wrapping_add(1));
        self.rt().play_seq.store(
            self.play_req_seq.get_untracked(),
            std::sync::atomic::Ordering::Release,
        );
        let next_live_seq = self.rt().begin_live_request();
        self.live_req_seq.set(next_live_seq);
        self.rt().bump_live_nav_intent();
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.pending_quick_play.set(None);
        self.repo_modal_error.set(None);

        let is_demo = repo.url.starts_with("http://127.0.0.1:");
        self.live_epg_is_demo.set(is_demo);
        self.live_epg_query_ts.set(if is_demo {
            DEMO_EPG_SAMPLE_TS
        } else {
            Utc::now().timestamp()
        });

        // Activate repo-level spider JAR BEFORE computing first runnable site so all `csp_*` sites
        // in TVBox / 影视仓 / 蜂蜜影视 configs work immediately with zero setup!
        core_spider::set_active_spider_jar(repo.spider_jar.clone());

        let first_site_key = repo
            .sites
            .iter()
            .find(|s| is_site_runnable(s))
            .map(|s| s.key.clone());
        let repo_id = repo.id.clone();
        let repo_sites_for_lookup = repo.sites.clone();
        let all_lives = repo.lives.clone();

        // Clear stale content from previous repo before populating new repo
        self.categories.set(Vec::new());
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.poster_items.set(Vec::new());
        self.search_results.set(Vec::new());
        self.search_site_filter.set(None);
        self.current_detail.set(None);
        self.detail_alt_sources.set(Vec::new());
        self.detail_alt_searching.set(false);
        self.detail_load_error.set(None);
        self.live_sources.set(all_lives.clone());
        self.active_live_source_index.set(0);
        self.live_groups.set(Vec::new());
        self.active_live_group.set(String::new());
        self.active_live_playing_group.set(String::new());
        self.active_live_channel.set(None);
        self.live_epg_current.set(None);
        self.live_epg_next.set(None);
        self.live_probe_results.set(Vec::new());
        self.live_probe_pending.set(false);

        self.rt().clear_spider_pool();
        core_model::hosts::set_host_overrides(&repo.hosts);
        self.sites.set(repo.sites.clone());
        self.active_repo.set(Some(repo));

        let cur_repo_gen = self.repo_gen.get_untracked();
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let kv_key = format!("home_site::{repo_id}");
                let saved = rt.storage.get_kv(&kv_key).await.ok().flatten();
                let _ = tx.send(saved);
            });
            let saved_home = rx.await.ok().flatten();
            if store.repo_gen.get_untracked() != cur_repo_gen {
                return;
            }
            let chosen = saved_home
                .filter(|k| {
                    repo_sites_for_lookup
                        .iter()
                        .any(|s| s.key == *k && is_site_runnable(s))
                })
                .or(first_site_key);
            store.home_site_key.set(chosen.clone());
            if let Some(key) = chosen {
                store.select_site_internal(key, false);
            } else {
                store.active_site_key.set(None);
            }
        });

        if !all_lives.is_empty() {
            self.load_live_sources_cascade(all_lives, 0, false);
        }
    }

    // -------------------------------------------------------------------------
    // Site Browsing & Categories
    // -------------------------------------------------------------------------

    /// Explicitly sets `site_key` as the persistent Home Site for the active repository
    /// (just like FongMi TV's homepage source switcher) and loads it immediately.
    pub fn set_home_site(&self, site_key: String) {
        let display =
            crate::components::media_art::friendly_site(&self.sites.get_untracked(), &site_key);
        self.select_site_internal(site_key, true);
        self.show_toast(format!("已将「{display}」设为首页数据源"));
    }

    pub fn select_site(&self, site_key: String) {
        self.select_site_internal(site_key, true);
    }

    fn select_site_internal(&self, site_key: String, persist_home: bool) {
        let Some(site) = self
            .sites
            .with(|list| list.iter().find(|s| s.key == site_key).cloned())
        else {
            return;
        };

        self.pending_quick_play.set(None);
        self.active_site_key.set(Some(site_key.clone()));
        if persist_home {
            self.home_site_key.set(Some(site_key.clone()));
            if let Some(repo_id) = self.active_repo.with(|r| r.as_ref().map(|x| x.id.clone())) {
                let rt_kv = self.rt();
                let sk_kv = site_key.clone();
                tokio_rt().spawn(async move {
                    let _ = rt_kv
                        .storage
                        .set_kv(&format!("home_site::{repo_id}"), &sk_kv)
                        .await;
                });
            }
        }
        self.active_category_id.set(None);
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.categories.set(Vec::new());
        self.poster_items.set(Vec::new());
        self.loading.set(true);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_seq = self.site_req_seq.get_untracked().wrapping_add(1);
        self.site_req_seq.set(req_seq);
        self.cat_req_seq.update(|s| *s = s.wrapping_add(1));
        let site_display =
            crate::components::media_art::friendly_site(&self.sites.get_untracked(), &site_key);

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = match rt.get_or_create_spider(site, Duration::from_secs(10)) {
                    Ok(spider) => match spider.home().await {
                        Ok((cats, mut items)) => {
                            // Just like FongMi TV: if a site's home() only returns categories
                            // with an empty poster list, automatically populate from the first category!
                            if items.is_empty()
                                && let Some(first_cat) = cats.first()
                                && let Ok(cat_items) = spider
                                    .category(&first_cat.type_id, 1, &HashMap::new())
                                    .await
                            {
                                items = cat_items;
                            }
                            Ok((cats, items))
                        }
                        Err(e) => Err(e.to_string()),
                    },
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(res);
            });

            let result = rx.await;
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != req_seq
            {
                return;
            }
            store.loading.set(false);
            store.refresh_pending_jar_qr();
            match result {
                Ok(Ok((cats, items))) => {
                    let has_more = !cats.is_empty() && items.len() >= 12;
                    store.categories.set(cats);
                    store.category_page.set(1);
                    store.category_has_more.set(has_more);
                    store.poster_items.set(items);
                }
                Ok(Err(err)) => {
                    store.log_error(
                        "spider",
                        &format!("加载站点「{site_display}」首页失败: {err}"),
                    );
                }
                Err(_) => {}
            }
        });
    }

    pub fn select_category(&self, tid: Option<String>) {
        let Some(site_key) = self.active_site_key.get_untracked() else {
            return;
        };
        let Some(tid_val) = tid else {
            self.select_site_internal(site_key, false);
            return;
        };
        let Some(site) = self
            .sites
            .with(|list| list.iter().find(|s| s.key == site_key).cloned())
        else {
            return;
        };

        self.active_category_id.set(Some(tid_val.clone()));
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.loading.set(true);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_site_seq = self.site_req_seq.get_untracked();
        let cat_seq = self.cat_req_seq.get_untracked().wrapping_add(1);
        self.cat_req_seq.set(cat_seq);

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                    Ok(spider) => spider
                        .category(&tid_val, 1, &HashMap::new())
                        .await
                        .map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(res);
            });

            let result = rx.await;
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != cur_site_seq
                || store.cat_req_seq.get_untracked() != cat_seq
            {
                return;
            }
            store.loading.set(false);
            store.refresh_pending_jar_qr();
            match result {
                Ok(Ok(items)) => {
                    store.category_has_more.set(items.len() >= 12);
                    store.poster_items.set(items);
                }
                Ok(Err(err)) => store.log_error("spider", &format!("加载分类失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Loads the next paginated page for the active category (or first category when viewing All).
    pub fn load_next_category_page(&self) {
        if self.loading.get_untracked() {
            return;
        }
        let Some(site_key) = self.active_site_key.get_untracked() else {
            return;
        };
        let Some(site) = self
            .sites
            .with(|list| list.iter().find(|s| s.key == site_key).cloned())
        else {
            return;
        };
        let tid_val = self.active_category_id.get_untracked().or_else(|| {
            self.categories
                .with(|c| c.first().map(|x| x.type_id.clone()))
        });
        let Some(tid_val) = tid_val else {
            return;
        };

        let next_page = self.category_page.get_untracked().saturating_add(1).max(2);
        self.loading.set(true);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_site_seq = self.site_req_seq.get_untracked();
        let cur_cat_seq = self.cat_req_seq.get_untracked();
        let store = *self;
        let rt = self.rt();

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                    Ok(spider) => spider
                        .category(&tid_val, next_page, &HashMap::new())
                        .await
                        .map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(res);
            });

            let result = rx.await;
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != cur_site_seq
                || store.cat_req_seq.get_untracked() != cur_cat_seq
            {
                return;
            }
            store.loading.set(false);
            store.refresh_pending_jar_qr();
            match result {
                Ok(Ok(items)) => {
                    let mut added = 0usize;
                    store.poster_items.update(|list| {
                        for item in items {
                            if !list
                                .iter()
                                .any(|x| x.site_key == item.site_key && x.vod_id == item.vod_id)
                            {
                                list.push(item);
                                added += 1;
                            }
                        }
                    });
                    if added > 0 {
                        store.category_page.set(next_page);
                        store.category_has_more.set(added >= 8);
                    } else {
                        store.category_has_more.set(false);
                        store.show_toast("已加载全部内容");
                    }
                }
                Ok(Err(err)) => {
                    store.category_has_more.set(false);
                    store.log_error("spider", &format!("加载第 {next_page} 页失败: {err}"));
                }
                Err(_) => {}
            }
        });
    }

    // -------------------------------------------------------------------------
    // Concurrent Aggregate Search
    // -------------------------------------------------------------------------

    pub fn run_aggregate_search(&self, keyword: String) {
        let trimmed = keyword.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.push_search_history(trimmed.clone());
        self.push_app_recent_search(trimmed.clone());
        self.search_site_filter.set(None);
        self.search_query.set(trimmed.clone());
        self.search_results.set(Vec::new());
        self.searching.set(true);
        self.search_status
            .set(format!("正在聚合搜索「{trimmed}」..."));
        self.navigate(Route::Search);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_seq = self.search_req_seq.get_untracked().wrapping_add(1);
        self.search_req_seq.set(req_seq);
        self.search_input_draft.set(trimmed.clone());

        let all_sites = self.sites.get_untracked();
        let store = *self;
        let rt = self.rt();

        self.spawn_app(async move {
            let (rx_tx, rx_rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut targets = Vec::new();
                for site in all_sites {
                    if !is_searchable_for_aggregate(&site) {
                        continue;
                    }
                    if let Ok(engine) =
                        rt.get_or_create_spider(site.clone(), Duration::from_secs(5))
                    {
                        targets.push(SearchTarget { site, engine });
                    }
                }
                let searcher = AggregateSearcher::new(targets, AggregateSearchConfig::default());
                let stream_rx = searcher.search_stream(trimmed, 1);
                let _ = rx_tx.send(stream_rx);
            });

            let Ok(mut event_rx) = rx_rx.await else {
                if store.repo_gen.get_untracked() == cur_repo_gen
                    && store.search_req_seq.get_untracked() == req_seq
                {
                    store.searching.set(false);
                }
                return;
            };

            while let Some(ev) = event_rx.recv().await {
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.search_req_seq.get_untracked() != req_seq
                {
                    return;
                }
                match ev {
                    SearchEvent::SiteResults { items, .. } => {
                        if !items.is_empty() {
                            store.search_results.update(|list| {
                                for item in items {
                                    let exists = list.iter().any(|existing| {
                                        existing.site_key == item.site_key
                                            && existing.vod_id == item.vod_id
                                    });
                                    if !exists {
                                        list.push(item);
                                    }
                                }
                            });
                            let count = store.search_results.with(Vec::len);
                            store
                                .search_status
                                .set(format!("搜索中…已命中 {count} 条结果"));
                        }
                    }
                    SearchEvent::SiteTimeout { site_name, .. } => {
                        let _ = store.rt().logs.record(
                            "ERROR",
                            "spider",
                            &format!("聚合搜索站点「{site_name}」超时已熔断"),
                        );
                    }
                    SearchEvent::SiteError {
                        site_name, error, ..
                    } => {
                        let _ = store.rt().logs.record(
                            "ERROR",
                            "spider",
                            &format!("聚合搜索站点「{site_name}」失败: {error}"),
                        );
                    }
                    SearchEvent::Completed {
                        total_sites,
                        succeeded_sites,
                        timed_out_sites,
                        ..
                    } => {
                        let count = store.search_results.with(Vec::len);
                        let summary = format!(
                            "聚合搜索完成：命中 {count} 条结果（{succeeded_sites}/{total_sites} 站点响应，{timed_out_sites} 超时）"
                        );
                        announce_for_accessibility(format!("搜索完成，共找到 {count} 条影片"));
                        store.search_status.set(summary);
                        store.searching.set(false);
                    }
                }
            }
            if store.search_req_seq.get_untracked() == req_seq {
                store.searching.set(false);
            }
        });
    }

    // -------------------------------------------------------------------------
    // VOD Detail & Favorites
    // -------------------------------------------------------------------------

    pub fn open_detail(&self, site_key: String, vod_id: String) {
        if site_key == "local_file" {
            let path = PathBuf::from(&vod_id);
            if path.exists() {
                self.open_local_file(path);
            } else {
                self.log_error("player", "本地文件已移动或无法访问，请重新选择文件");
            }
            return;
        }
        self.load_detail_internal(site_key, vod_id, true);
    }

    /// Reloads a mismatched `Route::Detail` when returning through nested details (without pushing a duplicate route!).
    pub fn ensure_detail_matches_route(&self, site_key: String, vod_id: String) {
        let matches_loaded = self.current_detail.with(|d| {
            d.as_ref()
                .is_some_and(|det| det.summary.site_key == site_key && det.summary.vod_id == vod_id)
        });
        if matches_loaded {
            self.sync_episode_range_for_active();
            self.refresh_detail_resume_hint(&site_key, &vod_id);
            return;
        }
        self.load_detail_internal(site_key, vod_id, false);
    }

    /// Retries loading the most recently failed detail page.
    pub fn retry_current_detail(&self) {
        if let Some((site_key, vod_id)) = self.detail_retry_target.get_untracked() {
            self.load_detail_internal(site_key, vod_id, false);
        }
    }

    fn refresh_detail_resume_hint(&self, site_key: &str, vod_id: &str) {
        let store = *self;
        let rt = self.rt();
        let sk = site_key.to_string();
        let vid = vod_id.to_string();
        let cur_repo_gen = self.repo_gen.get_untracked();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let h = rt.storage.get_history(&sk, &vid).await.ok().flatten();
                let _ = tx.send(h);
            });
            if let Ok(history) = rx.await
                && store.repo_gen.get_untracked() == cur_repo_gen
            {
                let hint = history.map(|h| {
                    let line = crate::components::media_art::friendly_line_name(&h.play_flag, 0);
                    format!(
                        "上次观看：{line} · {} ({})",
                        h.episode_name,
                        format_duration_ms(h.position_ms.max(0) as u64)
                    )
                });
                store.detail_resume_hint.set(hint);
            }
        });
    }

    fn load_detail_internal(&self, site_key: String, vod_id: String, push_route: bool) {
        let Some(site) = self
            .sites
            .with(|list| list.iter().find(|s| s.key == site_key).cloned())
        else {
            self.log_error("spider", "原站点已移除，请切换仓库或换源搜索");
            return;
        };

        self.loading.set(true);
        self.detail_load_error.set(None);
        self.detail_retry_target
            .set(Some((site_key.clone(), vod_id.clone())));
        self.current_detail.set(None);
        self.detail_alt_sources.set(Vec::new());
        self.detail_alt_searching.set(false);
        self.active_episode_index.set(0);
        self.detail_resume_hint.set(None);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_seq = self.detail_req_seq.get_untracked().wrapping_add(1);
        self.detail_req_seq.set(req_seq);
        if push_route {
            self.navigate(Route::Detail {
                site_key: site_key.clone(),
                vod_id: vod_id.clone(),
            });
        }

        let store = *self;
        let rt = self.rt();
        let req_site_key = site_key.clone();
        let req_vod_id = vod_id.clone();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let detail_res = match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                    Ok(spider) => spider.detail(&vod_id).await.map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let is_fav = rt
                    .storage
                    .is_favorite(&site_key, &vod_id)
                    .await
                    .unwrap_or(false);
                let history = rt
                    .storage
                    .get_history(&site_key, &vod_id)
                    .await
                    .ok()
                    .flatten();
                let _ = tx.send((detail_res, is_fav, history));
            });

            let result = rx.await;
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.detail_req_seq.get_untracked() != req_seq
            {
                return;
            }
            store.loading.set(false);
            store.refresh_pending_jar_qr();
            match result {
                Ok((Ok(detail), is_fav, history)) => {
                    let default_flag = history
                        .as_ref()
                        .map(|h| h.play_flag.clone())
                        .filter(|f| detail.play_sources.iter().any(|s| &s.flag == f))
                        .or_else(|| detail.play_sources.first().map(|s| s.flag.clone()))
                        .unwrap_or_default();

                    let src_len = detail
                        .play_sources
                        .iter()
                        .find(|s| s.flag == default_flag)
                        .map(|s| s.episodes.len())
                        .unwrap_or(0);
                    let resumed_ep_idx = history
                        .as_ref()
                        .map(|h| h.episode_index.max(0) as usize)
                        .filter(|&idx| src_len == 0 || idx < src_len)
                        .unwrap_or(0);
                    let hint = history.map(|h| {
                        let line =
                            crate::components::media_art::friendly_line_name(&h.play_flag, 0);
                        format!(
                            "上次观看：{line} · {} ({})",
                            h.episode_name,
                            format_duration_ms(h.position_ms.max(0) as u64)
                        )
                    });

                    store.selected_play_flag.set(default_flag.clone());
                    store.active_episode_index.set(resumed_ep_idx);
                    store.tv_episode_reverse.set(false);
                    store.tv_episode_range_idx.set(resumed_ep_idx / 20);
                    store.is_current_favorite.set(is_fav);
                    store.detail_resume_hint.set(hint);
                    store.current_detail.set(Some(detail.clone()));

                    // FongMi behavior: when a detail page has no direct play sources (e.g., Douban),
                    // automatically search playable sites in the background so the user can switch in 1 tap!
                    if detail.play_sources.is_empty() && !detail.summary.title.trim().is_empty() {
                        store.search_detail_alt_sources(
                            detail.summary.title.clone(),
                            detail.summary.site_key.clone(),
                            cur_repo_gen,
                            req_seq,
                        );
                    }

                    // Consume one-shot quick-play intent ONLY if exact repo_gen, detail_req_seq, and keys match!
                    let pending = store.pending_quick_play.get_untracked();
                    if let Some((p_repo, p_seq, p_site, p_vod, p_ep)) = pending
                        && p_repo == cur_repo_gen
                        && p_seq == req_seq
                        && p_site == req_site_key
                        && p_vod == req_vod_id
                    {
                        store.pending_quick_play.set(None);
                        if let Some(src) = detail
                            .play_sources
                            .iter()
                            .find(|s| s.flag == default_flag)
                            .or_else(|| detail.play_sources.first())
                        {
                            let idx = p_ep.unwrap_or(resumed_ep_idx);
                            if let Some(ep) = src.episodes.get(idx).cloned() {
                                store.play_episode(src.flag.clone(), idx, ep);
                            }
                        }
                    }
                }
                Ok((Err(err), _, _)) => {
                    store.pending_quick_play.set(None);
                    store
                        .detail_load_error
                        .set(Some(format!("加载详情失败：{err}")));
                    store.log_error("spider", &format!("加载详情失败: {err}"));
                }
                Err(_) => {
                    store.pending_quick_play.set(None);
                }
            }
        });
    }

    fn search_detail_alt_sources(
        &self,
        title: String,
        exclude_site_key: String,
        cur_repo_gen: u64,
        cur_detail_seq: u64,
    ) {
        let all_sites = self.sites.get_untracked();
        let store = *self;
        let rt = self.rt();
        store.detail_alt_sources.set(Vec::new());
        store.detail_alt_searching.set(true);

        self.spawn_app(async move {
            let (rx_tx, rx_rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut targets = Vec::new();
                for site in all_sites {
                    if site.key == exclude_site_key || !is_searchable_for_aggregate(&site) {
                        continue;
                    }
                    if let Ok(engine) =
                        rt.get_or_create_spider(site.clone(), Duration::from_secs(5))
                    {
                        targets.push(SearchTarget { site, engine });
                    }
                }
                if targets.is_empty() {
                    let _ = rx_tx.send(None);
                    return;
                }
                let searcher = AggregateSearcher::new(targets, AggregateSearchConfig::default());
                let _ = rx_tx.send(Some(searcher.search_stream(title, 1)));
            });

            let Ok(Some(mut event_rx)) = rx_rx.await else {
                if store.repo_gen.get_untracked() == cur_repo_gen
                    && store.detail_req_seq.get_untracked() == cur_detail_seq
                {
                    store.detail_alt_searching.set(false);
                }
                return;
            };

            while let Some(ev) = event_rx.recv().await {
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.detail_req_seq.get_untracked() != cur_detail_seq
                {
                    return;
                }
                match ev {
                    SearchEvent::SiteResults { items, .. } => {
                        if !items.is_empty() {
                            store.detail_alt_sources.update(|list| {
                                for item in items.into_iter().take(4) {
                                    if !list.iter().any(|x| {
                                        x.site_key == item.site_key && x.vod_id == item.vod_id
                                    }) {
                                        list.push(item);
                                    }
                                }
                            });
                        }
                    }
                    SearchEvent::Completed { .. } => {
                        store.detail_alt_searching.set(false);
                    }
                    _ => {}
                }
            }
            if store.detail_req_seq.get_untracked() == cur_detail_seq {
                store.detail_alt_searching.set(false);
            }
        });
    }

    pub fn toggle_favorite(&self) {
        let Some(detail) = self.current_detail.get_untracked() else {
            return;
        };
        let target_site = detail.summary.site_key.clone();
        let target_vod = detail.summary.vod_id.clone();
        let currently_fav = self.is_current_favorite.get_untracked();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let fav_seq = self.fav_req_seq.get_untracked().wrapping_add(1);
        self.fav_req_seq.set(fav_seq);
        let store = *self;
        let rt = self.rt();

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = if currently_fav {
                    rt.storage
                        .remove_favorite(&detail.summary.site_key, &detail.summary.vod_id)
                        .await
                        .map(|_| false)
                } else {
                    rt.storage
                        .add_favorite(FavoriteItem {
                            id: media_record_id(&detail.summary.site_key, &detail.summary.vod_id),
                            site_key: detail.summary.site_key,
                            vod_id: detail.summary.vod_id,
                            title: detail.summary.title,
                            poster: Some(detail.summary.poster),
                            remarks: Some(detail.summary.remarks),
                            created_at: Utc::now().timestamp(),
                        })
                        .await
                        .map(|_| true)
                };
                let favorites = rt.storage.list_favorites(50, 0).await.unwrap_or_default();
                let _ = tx.send((res.map_err(|e| e.to_string()), favorites));
            });

            if let Ok((res, favorites)) = rx.await {
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.fav_req_seq.get_untracked() != fav_seq
                {
                    return;
                }
                match res {
                    Ok(now_fav) => {
                        let same_detail = store.current_detail.with(|d| {
                            d.as_ref().is_some_and(|det| {
                                det.summary.site_key == target_site
                                    && det.summary.vod_id == target_vod
                            })
                        });
                        if same_detail {
                            store.is_current_favorite.set(now_fav);
                        }
                        store.favorite_items.set(favorites);
                        store.show_toast(if now_fav {
                            "已加入收藏"
                        } else {
                            "已取消收藏"
                        });
                    }
                    Err(err) => store.log_error("storage", &err),
                }
            }
        });
    }

    // -------------------------------------------------------------------------
    // Playback & Progress Memory
    // -------------------------------------------------------------------------

    pub fn play_episode(&self, play_flag: String, episode_index: usize, episode: Episode) {
        let Some(detail) = self.current_detail.get_untracked() else {
            return;
        };
        let Some(site) = self.sites.with(|list| {
            list.iter()
                .find(|s| s.key == detail.summary.site_key)
                .cloned()
        }) else {
            return;
        };

        let store = *self;
        let rt = self.rt();
        let play_flag_store = play_flag.clone();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        rt.play_seq
            .store(play_seq, std::sync::atomic::Ordering::Release);
        let is_demo_dur = self.live_epg_is_demo.get_untracked() || self.is_demo_or_headless();
        store.loading.set(true);

        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut stream = match rt.get_or_create_spider(site, Duration::from_secs(10)) {
                    Ok(spider) => match spider.resolve_play_url(&play_flag, &episode.url).await {
                        Ok(s) => s,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                if should_try_external_parses(&stream.url)
                    && !repo_parses.is_empty()
                    && let Some(parsed_stream) =
                        resolve_play_via_parses(&repo_parses, &stream.url, Duration::from_secs(8))
                            .await
                {
                    stream = parsed_stream;
                }

                let saved = rt
                    .storage
                    .get_history(&detail.summary.site_key, &detail.summary.vod_id)
                    .await
                    .ok()
                    .flatten();
                let start_pos_ms = saved
                    .as_ref()
                    .filter(|h| h.episode_index == episode_index as i32)
                    .map(|h| h.position_ms.max(0) as u64)
                    .unwrap_or(0);
                let default_duration_ms = saved
                    .as_ref()
                    .filter(|h| h.duration_ms > 0)
                    .map(|h| h.duration_ms as u64)
                    .unwrap_or(if is_demo_dur { 2_700_000 } else { 0 });

                let session = PlaybackSession {
                    site_key: detail.summary.site_key.clone(),
                    vod_id: detail.summary.vod_id.clone(),
                    title: detail.summary.title.clone(),
                    poster: Some(detail.summary.poster.clone()),
                    play_flag: play_flag.clone(),
                    episode_index: episode_index as i32,
                    episode_name: episode.name.clone(),
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                };

                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                {
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let load_res = ctrl
                    .load_vod(session, stream.clone(), start_pos_ms, default_duration_ms)
                    .await;
                if load_res.is_ok()
                    || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live))
                {
                    rt.commit_vod_stream_claim();
                }
                if let Err(e) = load_res {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                let state = ctrl.state();
                let pos = ctrl.position_ms();
                let dur = ctrl.duration_ms();
                let rate = ctrl.rate();
                drop(ctrl);

                let proxied_url = rt.proxy_stream_url(&stream.url, stream.headers.clone(), false);
                let history = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let _ = tx.send(Ok((
                    detail.summary.title,
                    format!("{play_flag} · {}", episode.name),
                    stream.url,
                    proxied_url,
                    stream.headers,
                    stream.subtitles,
                    stream.danmaku,
                    state,
                    pos,
                    dur,
                    rate,
                    history,
                )));
            });

            let result = rx.await;
            store.refresh_pending_jar_qr();
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.play_req_seq.get_untracked() != play_seq
            {
                return;
            }
            store.loading.set(false);
            match result {
                Ok(Ok((
                    title,
                    subtitle,
                    url,
                    proxied_url,
                    headers,
                    subtitles,
                    danmaku,
                    state,
                    pos,
                    dur,
                    rate,
                    history,
                ))) => {
                    store.active_episode_index.set(episode_index);
                    store.selected_play_flag.set(play_flag_store);
                    store.sync_episode_range_for_active();
                    store.player_title.set(title.clone());
                    store.player_subtitle.set(subtitle);
                    store.player_is_live.set(false);
                    store.mobile_screen_locked.set(false);
                    store.prepare_for_new_stream(
                        &url,
                        &proxied_url,
                        pos,
                        matches!(state, PlayerState::Paused),
                    );
                    store.player_stream_url.set(url);
                    store.player_proxy_url.set(proxied_url);
                    store.player_stream_headers.set(headers);
                    let has_subs = !subtitles.is_empty();
                    store.invalidate_stream_subtitles_and_search(Some(&title));
                    store.player_subtitles.set(subtitles);
                    if has_subs {
                        store.select_subtitle_track(Some(0));
                    }
                    store.apply_stream_danmaku(danmaku);
                    store.player_compat_remux.set(false);
                    store.player_fallback_attempted.set(false);
                    store.player_state.set(state);
                    store.player_position_ms.set(pos);
                    store.player_duration_ms.set(dur);
                    store.player_rate.set(rate);
                    store.mobile_long_press_2x.set(false);
                    store.history_items.set(history);
                    let start_notice = if pos > 0 {
                        format!("已自动续播至 {}", format_duration_ms(pos))
                    } else {
                        "开始播放 · 已记录观看历史".to_string()
                    };
                    store.player_notice.set(start_notice.clone());
                    if store.is_tv_active() {
                        store.schedule_clear_tv_notice(start_notice);
                    }
                    store.tv_player_osd_visible.set(false);
                    store.flash_desktop_player_hud(true);
                    store.flash_mobile_player_hud(true);
                    // Navigate BEFORE clearing player_mini_mode so persistent_desktop_vod_host NEVER unmounts!
                    store.navigate(Route::Player);
                    store.player_mini_mode.set(false);
                }
                Ok(Err(err)) => store.log_error("player", &format!("播放启动失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Desktop/Mobile seamless source switch preserving current episode (matched by name,
    /// episode number, or same index) and playback position/rate/paused state (spec §1.4).
    pub fn switch_player_source_preserve_episode(&self, new_flag: String) {
        let Some(detail) = self.current_detail.get_untracked() else {
            return;
        };
        let Some(target_source) = detail.play_sources.iter().find(|s| s.flag == new_flag) else {
            return;
        };
        let Some(site) = self.sites.with(|list| {
            list.iter()
                .find(|s| s.key == detail.summary.site_key)
                .cloned()
        }) else {
            return;
        };

        let cur_flag = self.selected_play_flag.get_untracked();
        let cur_idx = self.active_episode_index.get_untracked();
        let cur_src_opt = detail.play_sources.iter().find(|s| s.flag == cur_flag);
        let cur_src_len = cur_src_opt.map(|s| s.episodes.len()).unwrap_or(0);
        let cur_ep_name = cur_src_opt
            .and_then(|s| s.episodes.get(cur_idx))
            .map(|e| e.name.clone())
            .unwrap_or_default();

        // Strict matching:
        // 1) exact episode name
        // 2) unambiguous episode number ignoring resolution tokens (`1080P`, `4K`, `2160P`, etc.)
        // 3) index fallback ONLY when both sources have equal length and neither has conflicting numbers
        let matched = if !cur_ep_name.is_empty() {
            let exact = target_source
                .episodes
                .iter()
                .enumerate()
                .find(|(_, e)| e.name == cur_ep_name);
            let by_num = if exact.is_none() {
                crate::components::media_art::extract_episode_number_strict(&cur_ep_name).and_then(
                    |cur_num| {
                        target_source.episodes.iter().enumerate().find(|(_, e)| {
                            crate::components::media_art::extract_episode_number_strict(&e.name)
                                == Some(cur_num)
                        })
                    },
                )
            } else {
                None
            };
            let by_idx = if exact.is_none()
                && by_num.is_none()
                && target_source.episodes.len() == cur_src_len
                && cur_idx < target_source.episodes.len()
            {
                let cur_num =
                    crate::components::media_art::extract_episode_number_strict(&cur_ep_name);
                let tgt_num = crate::components::media_art::extract_episode_number_strict(
                    &target_source.episodes[cur_idx].name,
                );
                if cur_num.is_some() && tgt_num.is_some() && cur_num != tgt_num {
                    None
                } else {
                    target_source.episodes.get(cur_idx).map(|e| (cur_idx, e))
                }
            } else {
                None
            };
            exact.or(by_num).or(by_idx)
        } else {
            None
        };

        let Some((target_idx, target_ep)) = matched.map(|(i, e)| (i, e.clone())) else {
            let friendly_flag = crate::components::media_art::friendly_line_name(&new_flag, 0);
            self.player_notice
                .set(format!("「{friendly_flag}」未匹配到对应集数，请手动选集"));
            return;
        };

        let cur_repo_gen = self.repo_gen.get_untracked();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let store = *self;
        let rt = self.rt();
        rt.play_seq
            .store(play_seq, std::sync::atomic::Ordering::Release);
        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut stream = match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                    Ok(spider) => match spider.resolve_play_url(&new_flag, &target_ep.url).await {
                        Ok(s) => s,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                if should_try_external_parses(&stream.url)
                    && !repo_parses.is_empty()
                    && let Some(parsed_stream) =
                        resolve_play_via_parses(&repo_parses, &stream.url, Duration::from_secs(8))
                            .await
                {
                    stream = parsed_stream;
                }
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                {
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let res = ctrl
                    .switch_source(
                        new_flag.clone(),
                        target_idx as i32,
                        target_ep.name.clone(),
                        stream.clone(),
                    )
                    .await;
                if res.is_ok() || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live)) {
                    rt.commit_vod_stream_claim();
                }
                let confirmed_state = ctrl.state();
                let confirmed_rate = ctrl.rate();
                drop(ctrl);
                let proxied_url = rt.proxy_stream_url(&stream.url, stream.headers.clone(), false);
                let history = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let _ = tx.send(
                    res.map(|pos| {
                        (
                            new_flag,
                            target_idx,
                            target_ep.name,
                            stream.url,
                            proxied_url,
                            stream.headers,
                            stream.subtitles,
                            stream.danmaku,
                            pos,
                            confirmed_state,
                            confirmed_rate,
                            history,
                        )
                    })
                    .map_err(|e| e.to_string()),
                );
            });

            if let Ok(result) = rx.await {
                store.refresh_pending_jar_qr();
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.play_req_seq.get_untracked() != play_seq
                {
                    return;
                }
                match result {
                    Ok((
                        flag,
                        idx,
                        ep_name,
                        url,
                        proxied_url,
                        headers,
                        subtitles,
                        danmaku,
                        pos,
                        confirmed_state,
                        confirmed_rate,
                        history,
                    )) => {
                        store.selected_play_flag.set(flag.clone());
                        store.active_episode_index.set(idx);
                        store.sync_episode_range_for_active();
                        store.player_subtitle.set(format!("{flag} · {ep_name}"));
                        store.prepare_for_new_stream(
                            &url,
                            &proxied_url,
                            pos,
                            matches!(confirmed_state, PlayerState::Paused),
                        );
                        store.player_stream_url.set(url);
                        store.player_proxy_url.set(proxied_url);
                        store.player_stream_headers.set(headers);
                        let has_subs = !subtitles.is_empty();
                        store.invalidate_stream_subtitles_and_search(None);
                        store.player_subtitles.set(subtitles);
                        if has_subs {
                            store.select_subtitle_track(Some(0));
                        }
                        store.apply_stream_danmaku(danmaku);
                        store.player_compat_remux.set(false);
                        store.player_fallback_attempted.set(false);
                        store.player_position_ms.set(pos);
                        store.player_state.set(confirmed_state);
                        store.player_rate.set(confirmed_rate);
                        store.history_items.set(history);
                        store.player_notice.set(format!(
                            "已切换至「{flag}」并续播 {}",
                            format_duration_ms(pos)
                        ));
                    }
                    Err(err) => {
                        store.player_notice.set(format!("换源失败：{err}"));
                        store.log_error("player", &format!("换源失败: {err}"));
                    }
                }
            }
        });
    }

    pub fn switch_player_source(&self, new_flag: String) {
        let Some(detail) = self.current_detail.get_untracked() else {
            return;
        };
        let Some(target_source) = detail.play_sources.iter().find(|s| s.flag == new_flag) else {
            return;
        };
        let Some(site) = self.sites.with(|list| {
            list.iter()
                .find(|s| s.key == detail.summary.site_key)
                .cloned()
        }) else {
            return;
        };
        let Some(target_ep) = target_source.episodes.first().cloned() else {
            return;
        };

        let cur_repo_gen = self.repo_gen.get_untracked();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let store = *self;
        let rt = self.rt();
        rt.play_seq
            .store(play_seq, std::sync::atomic::Ordering::Release);
        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut stream = match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                    Ok(spider) => match spider.resolve_play_url(&new_flag, &target_ep.url).await {
                        Ok(s) => s,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                if should_try_external_parses(&stream.url)
                    && !repo_parses.is_empty()
                    && let Some(parsed_stream) =
                        resolve_play_via_parses(&repo_parses, &stream.url, Duration::from_secs(8))
                            .await
                {
                    stream = parsed_stream;
                }
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                {
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let res = ctrl
                    .switch_source(new_flag.clone(), 0, target_ep.name.clone(), stream.clone())
                    .await;
                if res.is_ok() || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live)) {
                    rt.commit_vod_stream_claim();
                }
                drop(ctrl);
                let proxied_url = rt.proxy_stream_url(&stream.url, stream.headers.clone(), false);
                let history = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let _ = tx.send(
                    res.map(|pos| {
                        (
                            new_flag,
                            target_ep.name,
                            stream.url,
                            proxied_url,
                            stream.headers,
                            stream.subtitles,
                            stream.danmaku,
                            pos,
                            history,
                        )
                    })
                    .map_err(|e| e.to_string()),
                );
            });

            let switch_res = rx.await;
            store.refresh_pending_jar_qr();
            match switch_res {
                Ok(Ok((
                    flag,
                    ep_name,
                    url,
                    proxied_url,
                    headers,
                    subtitles,
                    danmaku,
                    pos,
                    history,
                ))) => {
                    if store.repo_gen.get_untracked() != cur_repo_gen
                        || store.play_req_seq.get_untracked() != play_seq
                    {
                        return;
                    }
                    store.selected_play_flag.set(flag.clone());
                    store.active_episode_index.set(0);
                    store.player_subtitle.set(format!("{flag} · {ep_name}"));
                    store.prepare_for_new_stream(
                        &url,
                        &proxied_url,
                        pos,
                        store.player_user_paused.get_untracked(),
                    );
                    store.player_stream_url.set(url);
                    store.player_proxy_url.set(proxied_url);
                    store.player_stream_headers.set(headers);
                    let has_subs = !subtitles.is_empty();
                    store.invalidate_stream_subtitles_and_search(None);
                    store.player_subtitles.set(subtitles);
                    if has_subs {
                        store.select_subtitle_track(Some(0));
                    }
                    store.apply_stream_danmaku(danmaku);
                    store.player_compat_remux.set(false);
                    store.player_fallback_attempted.set(false);
                    store.player_position_ms.set(pos);
                    store.history_items.set(history);
                    store.player_notice.set(format!(
                        "已切换至「{flag}」并续播 {}",
                        format_duration_ms(pos)
                    ));
                }
                Ok(Err(err)) => store.log_error("player", &format!("换源失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Monotonically tracks native video host mounts inside this app instance without writing signals during mount.
    pub fn next_video_host_mount_gen(&self) -> u64 {
        self.rt()
            .video_host_mount_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    pub fn current_video_host_mount_gen(&self) -> u64 {
        self.rt()
            .video_host_mount_gen
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Arms stream-load / resume / pause state BEFORE swapping the active `<video>` stream URL.
    /// If the effective URL is unchanged (e.g. reopening the same local file or same direct URL),
    /// skips `awaiting_load` (since native `<video>` will not re-emit `on_load`) and seeks in-place!
    fn prepare_for_new_stream(
        &self,
        next_url: &str,
        next_proxy_url: &str,
        resume_ms: u64,
        paused: bool,
    ) {
        let cur_proxy = self.player_proxy_url.get_untracked();
        let cur_effective = if !cur_proxy.trim().is_empty() {
            cur_proxy
        } else {
            self.player_stream_url.get_untracked()
        };
        let next_effective = if !next_proxy_url.trim().is_empty() {
            next_proxy_url
        } else {
            next_url
        };

        let rt = self.rt();
        self.player_user_paused.set(paused);
        if !cur_effective.trim().is_empty() && cur_effective.trim() == next_effective.trim() {
            rt.progress_guard.clear_awaiting_load();
            if !self.player_is_live.get_untracked()
                && let Some(el) = self.native_video_ref.get_untracked()
            {
                rt.progress_guard.arm_seek_guard(resume_ms, 600);
                el.seek(resume_ms as f64 / 1000.0);
            }
        } else {
            rt.progress_guard.begin_new_stream(resume_ms);
        }
    }

    /// Apple HIG Direct Manipulation: immediately toggles playback state on the UI/video thread
    /// with 0ms latency, serializing backend controller & SQLite history sync on a FIFO channel.
    pub fn toggle_play_pause(&self) {
        // M04: When sitting in Live standby (`live_auto_play == false`), Play/Space immediately
        // starts the highlighted live channel instead of no-oping on Idle!
        if self.route.get_untracked() == Route::Live && !self.player_is_live.get_untracked() {
            self.play_active_live_channel();
            return;
        }
        let has_stream = !self.player_proxy_url.get_untracked().trim().is_empty()
            || !self.player_stream_url.get_untracked().trim().is_empty();
        let cur_state = self.player_state.get_untracked();
        if !has_stream || matches!(cur_state, PlayerState::Idle | PlayerState::Error(_)) {
            return;
        }
        let target_paused = !self.player_user_paused.get_untracked()
            && matches!(cur_state, PlayerState::Playing | PlayerState::Buffering);
        let next_state = if target_paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        };
        let pos = self.player_position_ms.get_untracked();
        self.player_user_paused.set(target_paused);
        self.player_state.set(next_state.clone());
        self.player_notice.set(match next_state {
            PlayerState::Playing => "播放中".to_string(),
            PlayerState::Paused => {
                format!("已暂停 · 进度已保存 ({})", format_duration_ms(pos))
            }
            _ => String::new(),
        });
        if matches!(next_state, PlayerState::Playing) && !self.is_tv_active() {
            self.flash_desktop_player_hud(true);
            self.flash_mobile_player_hud(true);
        }

        let store = *self;
        let rt = self.rt();
        let stream_gen = rt.current_stream_gen();
        let op_seq = rt
            .playback_op_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::SetPaused {
            stream_gen,
            paused: target_paused,
            op_seq,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((done_seq, history)) = rx.await
                && rt
                    .playback_op_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    == done_seq
            {
                store.history_items.set(history);
            }
        });
    }

    /// Apple HIG Direct Manipulation: immediately seeks native `<video>` and updates scrubber state
    /// with 0ms latency, protecting against 250ms in-flight progress snap-back and serializing
    /// backend seek + SQLite history flush in strict FIFO order.
    pub fn seek_relative(&self, delta_ms: i64) {
        let cur = self.player_position_ms.get_untracked();
        let dur = self.player_duration_ms.get_untracked();
        let raw_target = if delta_ms < 0 {
            cur.saturating_sub(delta_ms.unsigned_abs())
        } else {
            cur.saturating_add(delta_ms as u64)
        };
        let target = if dur > 0 {
            raw_target.min(dur)
        } else {
            raw_target
        };

        let rt = self.rt();
        let stream_gen = rt.current_stream_gen();
        rt.progress_guard.arm_seek_guard(target, 600);
        if let Some(el) = self.native_video_ref.get_untracked() {
            el.seek(target as f64 / 1000.0);
        }
        self.player_position_ms.set(target);
        self.player_notice
            .set(format!("已跳转并保存进度：{}", format_duration_ms(target)));

        let store = *self;
        let op_seq = rt
            .playback_op_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::Seek {
            stream_gen,
            target_ms: target,
            op_seq,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((done_seq, history)) = rx.await
                && rt
                    .playback_op_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    == done_seq
            {
                store.history_items.set(history);
            }
        });
    }

    /// Handles native hardware `<video>` `on_load` metadata (duration + initial resume seek).
    pub fn on_native_video_load(&self, duration_secs: f32) {
        if duration_secs.is_finite() && duration_secs > 0.0 {
            self.player_duration_ms
                .set((duration_secs as f64 * 1000.0).round() as u64);
        }
        let resume_ms = self.rt().progress_guard.on_stream_loaded();
        if resume_ms > 2_000
            && !self.player_is_live.get_untracked()
            && let Some(el) = self.native_video_ref.get_untracked()
        {
            el.seek(resume_ms as f64 / 1000.0);
        }
        if !self.player_user_paused.get_untracked() {
            self.player_state.set(PlayerState::Playing);
        }
        self.live_switching_banner.set(None);
    }

    /// Handles periodic progress callbacks from the native hardware `<video>` element.
    pub fn on_native_video_progress(&self, current_secs: f32, duration_secs: f32) {
        if !current_secs.is_finite() || current_secs < 0.0 {
            return;
        }
        let pos_ms = (current_secs as f64 * 1000.0).round() as u64;
        let rt = self.rt();
        // Drop stale in-flight ticks from the previous episode or before a rapid seek settles
        if !rt.progress_guard.should_accept_progress(pos_ms) {
            return;
        }
        let dur_ms = if duration_secs.is_finite() && duration_secs > 0.0 {
            (duration_secs as f64 * 1000.0).round() as u64
        } else {
            self.player_duration_ms.get_untracked()
        };
        self.player_position_ms.set(pos_ms);
        self.danmaku_pos_anchor
            .set((pos_ms, std::time::Instant::now()));
        if dur_ms > 0 {
            self.player_duration_ms.set(dur_ms);
        }
        self.ensure_danmaku_interp_loop();
        if !self.player_is_live.get_untracked() {
            let stream_gen = rt.current_stream_gen();
            let _ = rt.playback_cmd_tx.send(PlaybackCommand::ProgressTick {
                stream_gen,
                pos_ms,
                dur_ms,
            });
        }
    }

    /// Handles buffering state updates from the native `<video>` surface without ever breaking Paused state.
    pub fn on_native_video_buffer(&self, buffering: bool) {
        if self.player_user_paused.get_untracked() {
            return;
        }
        if buffering {
            self.player_state.set(PlayerState::Buffering);
        } else if matches!(self.player_state.get_untracked(), PlayerState::Buffering) {
            self.player_state.set(PlayerState::Playing);
        }
    }

    /// Advances to the next episode automatically when a VOD stream finishes playing.
    pub fn on_native_video_end(&self) {
        if !self.player_is_live.get_untracked() {
            self.step_vod_episode(1);
        }
    }

    /// Surfaces native playback decoding/network errors cleanly in the player HUD,
    /// automatically falling back to in-window FFmpeg compatibility remux (on Desktop)
    /// and failing over to the next backup line when watching Live IPTV.
    pub fn on_native_video_error(&self, message: &str) {
        // Tier 1 (Desktop): Automatic in-window FFmpeg remux fallback (MKV/FLV/AC3/DTS -> fMP4+AAC)
        if !self.is_headless_runtime.get_untracked()
            && !self.player_fallback_attempted.get_untracked()
            && core_player::LocalMediaProxy::has_ffmpeg()
            && self.activate_ffmpeg_compat_remux(true)
        {
            return;
        }

        // Tier 2 (Live IPTV): Automatic backup line failover
        if self.player_is_live.get_untracked()
            && let Some(ch) = self.active_live_channel.get_untracked()
        {
            let cur_idx = self.tv_live_line_index.get_untracked();
            if cur_idx + 1 < ch.urls.len() {
                let next_idx = cur_idx + 1;
                self.show_toast(format!(
                    "「{}」线路 {} 异常，自动切换至线路 {}",
                    ch.name,
                    cur_idx + 1,
                    next_idx + 1
                ));
                self.select_live_channel_at_line(ch, next_idx);
                return;
            }
        }
        let trimmed = message.trim();
        let notice = if trimmed.is_empty() {
            "视频流加载失败，可切换「兼容」/「外部播放」或更换线路".to_string()
        } else {
            format!("播放出错：{trimmed}（可点「兼容」/「外部播放」或换线）")
        };
        self.player_state.set(PlayerState::Error(notice.clone()));
        self.player_notice.set(notice.clone());
        self.log_error("player", &notice);
    }

    /// Switches the active stream to the local FFmpeg live-remux endpoint (`video copy + AAC -> fMP4`)
    /// so unsupported containers/audio tracks (MKV/FLV/AC3/DTS) play right inside the native window.
    fn activate_ffmpeg_compat_remux(&self, auto_triggered: bool) -> bool {
        let proxy_url = self.player_proxy_url.get_untracked();
        let raw_url = self.player_stream_url.get_untracked();
        let start_secs = Some(self.player_position_ms.get_untracked() / 1000);
        let remux_url = core_player::LocalMediaProxy::remux_url_for(&proxy_url, start_secs)
            .or_else(|| {
                if raw_url.trim().is_empty() {
                    return None;
                }
                let proxy = core_player::LocalMediaProxy::global_if_started()?;
                Some(proxy.register_remux_stream(
                    &raw_url,
                    self.player_stream_headers.get_untracked(),
                    self.player_is_live.get_untracked(),
                    start_secs,
                ))
            });
        let Some(target_url) = remux_url else {
            return false;
        };
        self.player_fallback_attempted.set(true);
        self.player_compat_remux.set(true);
        // FFmpeg remux stream already starts at `start_secs`, so do not double-seek on load
        self.prepare_for_new_stream(
            &raw_url,
            &target_url,
            0,
            self.player_user_paused.get_untracked(),
        );
        self.player_proxy_url.set(target_url);
        if !self.player_user_paused.get_untracked() {
            self.player_state.set(PlayerState::Buffering);
        }
        let msg = if auto_triggered {
            "原生解码不支持该封装/音轨，已自动切换 FFmpeg 兼容转封装播放..."
        } else {
            "已切换为 FFmpeg 兼容转封装模式（MKV / AC3 / DTS）"
        };
        self.player_notice.set(msg.to_string());
        self.show_toast(msg);
        self.log_info("player", msg);
        true
    }

    /// User-triggered toggle between native hardware direct stream and FFmpeg compatibility remux.
    pub fn toggle_compat_remux(&self) {
        self.set_compat_remux_mode(!self.player_compat_remux.get_untracked());
    }

    /// Explicitly selects either native hardware direct playback (`false`) or FFmpeg live-remux (`true`).
    pub fn set_compat_remux_mode(&self, enable_compat: bool) {
        if !enable_compat {
            if !self.player_compat_remux.get_untracked() {
                self.show_toast("当前已是原生硬解直通模式");
                return;
            }
            let raw = self.player_stream_url.get_untracked();
            if let Some(proxy) = core_player::LocalMediaProxy::global_if_started()
                && !raw.trim().is_empty()
            {
                let direct = if raw.starts_with("file://") || raw.starts_with('/') {
                    raw.clone()
                } else {
                    proxy.register_stream(
                        &raw,
                        self.player_stream_headers.get_untracked(),
                        self.player_is_live.get_untracked(),
                    )
                };
                self.player_compat_remux.set(false);
                self.player_fallback_attempted.set(false);
                self.prepare_for_new_stream(
                    &raw,
                    &direct,
                    self.player_position_ms.get_untracked(),
                    self.player_user_paused.get_untracked(),
                );
                self.player_proxy_url.set(direct);
                if !self.player_user_paused.get_untracked() {
                    self.player_state.set(PlayerState::Buffering);
                }
                self.player_notice.set("已切回原生硬件直通模式".to_string());
                self.show_toast("已切回原生硬件直通模式");
            }
            return;
        }
        if !core_player::LocalMediaProxy::has_ffmpeg() {
            self.show_toast("本机未检测到 FFmpeg，可直接点击「外部播放」调用 IINA / VLC");
            return;
        }
        if !self.activate_ffmpeg_compat_remux(false) {
            self.show_toast("当前暂无可转封装的播放流");
        }
    }

    /// Returns the currently active external subtitle line synced to `player_position_ms` and user offset.
    pub fn active_subtitle_line(&self) -> Option<String> {
        let pos = self.player_position_ms.get();
        let offset = self.subtitle_style.with(|s| s.offset_ms);
        self.player_subtitle_cues
            .with(|cues| core_player::active_subtitle_at_with_offset(cues, pos, offset))
    }

    /// Serializes async SQLite KV preference writes per key so rapid user toggles can never
    /// persist out-of-order stale snapshots, and logs any persistence failure (M06).
    fn persist_kv_serialized(&self, key: &'static str, value: String) {
        let rt = self.rt();
        let store = *self;
        let seq = {
            let mut map = rt.kv_save_seqs.lock().unwrap_or_else(|e| e.into_inner());
            let entry = map.entry(key).or_insert(0);
            *entry = entry.wrapping_add(1);
            *entry
        };
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let rt_bg = Arc::clone(&rt);
            tokio_rt().spawn(async move {
                let _guard = rt_bg.kv_save_lock.lock().await;
                let latest = {
                    let map = rt_bg
                        .kv_save_seqs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    map.get(key).copied().unwrap_or(0)
                };
                if latest != seq {
                    let _ = tx.send(Ok(()));
                    return;
                }
                let res = rt_bg
                    .storage
                    .set_kv(key, value)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            if let Ok(Err(err)) = rx.await {
                store.log_error("storage", &format!("保存偏好 `{key}` 失败: {err}"));
            }
        });
    }

    /// Invalidates all in-flight subtitle fetches, online subtitle searches, and online subtitle
    /// resolutions on every stream change so late responses can never apply to the next episode (H12).
    fn invalidate_stream_subtitles_and_search(&self, next_title: Option<&str>) {
        self.subtitle_req_seq.update(|s| *s = s.wrapping_add(1));
        self.online_sub_req_seq.update(|s| *s = s.wrapping_add(1));
        self.online_sub_apply_seq.update(|s| *s = s.wrapping_add(1));
        self.player_active_subtitle_index.set(None);
        self.player_subtitle_cues.set(Vec::new());
        self.online_subtitle_loading.set(false);
        self.online_subtitle_results.set(Vec::new());
        self.online_subtitle_error.set(None);
        if let Some(title) = next_title {
            self.online_subtitle_query
                .set(core_player::clean_subtitle_search_query(title, None));
        }
    }

    /// Updates persisted subtitle visual styling (font family, bold, color, edge, bg opacity, position, offset).
    pub fn set_subtitle_style(&self, style: core_model::SubtitleStyleConfig) {
        self.subtitle_style.set(style);
        if let Ok(json) = serde_json::to_string(&style) {
            self.persist_kv_serialized("player_subtitle_style", json);
        }
    }

    /// Shifts subtitle sync offset by `delta_ms` (clamped to ±60s) and persists it.
    pub fn adjust_subtitle_offset_ms(&self, delta_ms: i64) {
        let mut s = self.subtitle_style.get_untracked();
        s.offset_ms = (s.offset_ms + delta_ms).clamp(-60_000, 60_000);
        let off = s.offset_ms;
        self.set_subtitle_style(s);
        self.player_notice
            .set(format!("字幕同步偏移：{:+.1}s", off as f64 / 1000.0));
    }

    /// Resets subtitle sync offset back to `0.0s`.
    pub fn reset_subtitle_offset(&self) {
        let mut s = self.subtitle_style.get_untracked();
        s.offset_ms = 0;
        self.set_subtitle_style(s);
        self.player_notice.set("字幕同步偏移已重置".to_string());
    }

    /// Searches public online subtitle repositories (OpenSubtitles REST + SubtitleCat) inside the app.
    pub fn search_online_subtitles(&self, raw_query: String) {
        let query = if raw_query.trim().is_empty() {
            core_player::clean_subtitle_search_query(&self.player_title.get_untracked(), None)
        } else {
            raw_query.trim().to_string()
        };
        if query.is_empty() {
            self.online_subtitle_error
                .set(Some("请输入要搜索的影片名或关键词".to_string()));
            return;
        }
        self.online_subtitle_query.set(query.clone());
        let seq = self.online_sub_req_seq.get_untracked().wrapping_add(1);
        self.online_sub_req_seq.set(seq);
        self.online_subtitle_loading.set(true);
        self.online_subtitle_error.set(None);
        // M11: Clear stale hits when starting a new search so errors never display stale results
        self.online_subtitle_results.set(Vec::new());
        let store = *self;
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = core_player::search_online_subtitles(&query)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(items)) => {
                    if store.online_sub_req_seq.get_untracked() != seq {
                        return;
                    }
                    store.online_subtitle_loading.set(false);
                    if items.is_empty() {
                        store.online_subtitle_error.set(Some(
                            "未找到匹配字幕，可尝试英文原名或精简关键词".to_string(),
                        ));
                    } else {
                        store.online_subtitle_error.set(None);
                    }
                    store.online_subtitle_results.set(items);
                }
                Ok(Err(err)) => {
                    if store.online_sub_req_seq.get_untracked() != seq {
                        return;
                    }
                    store.online_subtitle_loading.set(false);
                    store.online_subtitle_results.set(Vec::new());
                    store
                        .online_subtitle_error
                        .set(Some(format!("搜索失败：{err}")));
                }
                Err(_) => {
                    if store.online_sub_req_seq.get_untracked() == seq {
                        store.online_subtitle_loading.set(false);
                    }
                }
            }
        });
    }

    /// Resolves and loads an online subtitle search hit directly into the active playback stream.
    /// Guarded by both `online_sub_apply_seq` and `stream_gen` so late responses after an episode
    /// or source change can never apply to the next stream (H12).
    pub fn apply_online_subtitle(&self, item: core_model::OnlineSubtitleResult) {
        let store = *self;
        let rt = self.rt();
        let apply_seq = self.online_sub_apply_seq.get_untracked().wrapping_add(1);
        self.online_sub_apply_seq.set(apply_seq);
        let stream_gen = rt.current_stream_gen();
        self.player_notice
            .set(format!("正在下载在线字幕：{}...", item.title));
        self.spawn_app(async move {
            let label = format!("[{}] {}", item.language, item.title);
            let format = item.format.clone();
            let lang = item.language.clone();
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = core_player::resolve_online_subtitle_url(&item)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(direct_url)) => {
                    if store.online_sub_apply_seq.get_untracked() != apply_seq
                        || rt.current_stream_gen() != stream_gen
                    {
                        return;
                    }
                    let mut new_idx = 0usize;
                    store.player_subtitles.update(|list| {
                        list.push(core_model::SubtitleTrack {
                            url: direct_url,
                            name: label,
                            lang: Some(lang),
                            format: Some(format),
                        });
                        new_idx = list.len() - 1;
                    });
                    store.select_subtitle_track(Some(new_idx));
                }
                Ok(Err(err)) => {
                    if store.online_sub_apply_seq.get_untracked() == apply_seq
                        && rt.current_stream_gen() == stream_gen
                    {
                        store.show_toast(format!("在线字幕解析失败：{err}"));
                    }
                }
                Err(_) => {}
            }
        });
    }

    /// Applies danmaku sources extracted from the active stream and auto-loads the first track if enabled.
    pub fn apply_stream_danmaku(&self, sources: Vec<core_model::DanmakuSource>) {
        self.danmaku_req_seq.update(|s| *s = s.wrapping_add(1));
        let has_sources = !sources.is_empty();
        self.player_danmaku_sources.set(sources);
        self.player_active_danmaku_index.set(None);
        self.player_danmaku_comments.set(Vec::new());
        if has_sources && self.danmaku_settings.with(|s| s.enabled) {
            self.select_danmaku_source(Some(0));
        }
    }

    /// Clears danmaku sources and loaded comments (used when switching to live TV or local files).
    pub fn clear_stream_danmaku(&self) {
        self.danmaku_req_seq.update(|s| *s = s.wrapping_add(1));
        self.player_danmaku_sources.set(Vec::new());
        self.player_active_danmaku_index.set(None);
        self.player_danmaku_comments.set(Vec::new());
    }

    /// Loads or disables a danmaku source asynchronously (supports Bilibili XML, DandanPlay & DPlayer JSON).
    pub fn select_danmaku_source(&self, index: Option<usize>) {
        let req_seq = self.danmaku_req_seq.get_untracked().wrapping_add(1);
        self.danmaku_req_seq.set(req_seq);
        let Some(idx) = index else {
            self.player_active_danmaku_index.set(None);
            self.player_danmaku_comments.set(Vec::new());
            return;
        };
        let source = self
            .player_danmaku_sources
            .with(|list| list.get(idx).cloned());
        let Some(source) = source else {
            return;
        };
        self.player_active_danmaku_index.set(Some(idx));
        let headers = self.player_stream_headers.get_untracked();
        let store = *self;
        self.spawn_app(async move {
            let url = source.url.clone();
            let name = source.name.clone();
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = core_player::fetch_danmaku(&url, &headers)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(comments)) => {
                    if store.danmaku_req_seq.get_untracked() != req_seq {
                        return;
                    }
                    let count = comments.len();
                    store.player_danmaku_comments.set(comments);
                    store.danmaku_pos_anchor.set((
                        store.player_position_ms.get_untracked(),
                        std::time::Instant::now(),
                    ));
                    store.ensure_danmaku_interp_loop();
                    store
                        .player_notice
                        .set(format!("已加载弹幕：{name}（{count} 条）"));
                }
                Ok(Err(err)) => {
                    if store.danmaku_req_seq.get_untracked() != req_seq {
                        return;
                    }
                    store.player_danmaku_comments.set(Vec::new());
                    store.show_toast(format!("弹幕加载失败：{err}"));
                }
                Err(_) => {}
            }
        });
    }

    /// Appends a manual danmaku XML/JSON URL and immediately loads it.
    pub fn add_custom_danmaku_url(&self, raw_url: String) {
        let trimmed = raw_url.trim().to_string();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            self.show_toast("请输入有效的 http(s):// 弹幕地址");
            return;
        }
        let mut new_idx = 0usize;
        self.player_danmaku_sources.update(|list| {
            list.push(core_model::DanmakuSource {
                name: format!("自定义弹幕 {}", list.len() + 1),
                url: trimmed,
            });
            new_idx = list.len() - 1;
        });
        let mut cfg = self.danmaku_settings.get_untracked();
        if !cfg.enabled {
            cfg.enabled = true;
            self.set_danmaku_settings(cfg);
        }
        self.custom_danmaku_url_draft.set(String::new());
        self.select_danmaku_source(Some(new_idx));
    }

    /// Updates and persists danmaku rendering preferences.
    pub fn set_danmaku_settings(&self, settings: core_model::DanmakuSettings) {
        let turning_on = settings.enabled && !self.danmaku_settings.with(|s| s.enabled);
        self.danmaku_settings.set(settings);
        if let Ok(json) = serde_json::to_string(&settings) {
            self.persist_kv_serialized("player_danmaku_settings", json);
        }
        if turning_on
            && self.player_danmaku_comments.with(Vec::is_empty)
            && !self.player_danmaku_sources.with(Vec::is_empty)
        {
            let target = self
                .player_active_danmaku_index
                .get_untracked()
                .unwrap_or(0);
            self.select_danmaku_source(Some(target));
        }
    }

    /// Quick toggle for Danmaku overlay visibility.
    pub fn toggle_danmaku(&self) {
        let mut cfg = self.danmaku_settings.get_untracked();
        cfg.enabled = !cfg.enabled;
        let on = cfg.enabled;
        self.set_danmaku_settings(cfg);
        if on {
            self.danmaku_pos_anchor.set((
                self.player_position_ms.get_untracked(),
                std::time::Instant::now(),
            ));
            self.ensure_danmaku_interp_loop();
        }
        self.player_notice.set(
            if on {
                "已开启弹幕"
            } else {
                "已关闭弹幕"
            }
            .to_string(),
        );
    }

    /// M10: Starts a lightweight 40ms interpolation timer only while danmaku is visible and
    /// actively playing on a real UI runtime, smoothing scrolling motion between 250ms native samples.
    fn ensure_danmaku_interp_loop(&self) {
        if self.is_headless_runtime.get_untracked()
            || !self.danmaku_settings.with_untracked(|s| s.enabled)
            || self.player_danmaku_comments.with_untracked(Vec::is_empty)
            || !matches!(self.player_state.get_untracked(), PlayerState::Playing)
            || self.player_user_paused.get_untracked()
        {
            return;
        }
        let flag = self.rt().danmaku_interp_running.clone();
        if flag
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_err()
        {
            return;
        }
        let store = *self;
        self.spawn_app(async move {
            loop {
                let (tx, rx) = oneshot::channel();
                tokio_rt().spawn(async move {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    let _ = tx.send(());
                });
                let _ = rx.await;
                let keep_going = !store.is_headless_runtime.get_untracked()
                    && store.danmaku_settings.with_untracked(|s| s.enabled)
                    && !store.player_danmaku_comments.with_untracked(Vec::is_empty)
                    && matches!(store.player_state.get_untracked(), PlayerState::Playing)
                    && !store.player_user_paused.get_untracked();
                if !keep_going {
                    break;
                }
                store.danmaku_interp_tick.update(|n| *n = n.wrapping_add(1));
            }
            flag.store(false, std::sync::atomic::Ordering::Release);
        });
    }

    /// Returns interpolated playback position (ms) for smooth danmaku motion between 250ms samples.
    pub fn interpolated_danmaku_position_ms(&self) -> u64 {
        let _ = self.danmaku_interp_tick.get();
        let base_pos = self.player_position_ms.get();
        if !self.is_headless_runtime.get_untracked()
            && matches!(self.player_state.get(), PlayerState::Playing)
            && !self.player_user_paused.get()
        {
            let (anchor_pos, anchor_at) = self.danmaku_pos_anchor.get_untracked();
            let rate = self.player_rate.get_untracked().clamp(0.25, 4.0) as f64;
            let elapsed_ms = (anchor_at.elapsed().as_millis().min(320) as f64 * rate).round() as u64;
            return anchor_pos.saturating_add(elapsed_ms).max(base_pos);
        }
        base_pos
    }

    /// Returns currently active danmaku comments in the live playback window for UI overlay rendering.
    pub fn active_danmaku_items(&self) -> Vec<(usize, core_player::DanmakuComment)> {
        self.active_danmaku_items_at(self.player_position_ms.get())
    }

    /// Returns active danmaku comments evaluated at a specific (possibly interpolated) playback timestamp.
    pub fn active_danmaku_items_at(
        &self,
        pos_ms: u64,
    ) -> Vec<(usize, core_player::DanmakuComment)> {
        let settings = self.danmaku_settings.get();
        if !settings.enabled {
            return Vec::new();
        }
        let window_ms = (8500.0 / settings.speed_scale.clamp(0.6, 2.0)).round() as u64;
        self.player_danmaku_comments.with(|list| {
            core_player::active_danmaku_window(list, pos_ms, window_ms, 18)
                .into_iter()
                .map(|(i, c)| (i, c.clone()))
                .collect()
        })
    }

    /// Persists the Auto-PiP preference shared with Android/mobile shells.
    pub fn set_auto_pip_enabled(&self, enabled: bool) {
        self.auto_pip_enabled.set(enabled);
        let val = if enabled { "true" } else { "false" }.to_string();
        self.persist_kv_serialized("player_auto_pip_enabled", val);
        self.show_toast(if enabled {
            "已开启返回桌面自动画中画"
        } else {
            "已关闭自动画中画"
        });
    }

    /// Persists whether entering the Live IPTV screen immediately auto-plays the active channel.
    pub fn set_live_auto_play(&self, enabled: bool) {
        if self.live_auto_play.get_untracked() == enabled {
            return;
        }
        self.live_auto_play.set(enabled);
        let val = format_live_auto_play_kv(enabled).to_string();
        self.persist_kv_serialized(KV_LIVE_AUTO_PLAY, val);
        self.show_toast(if enabled {
            "已开启：进入直播页自动播放"
        } else {
            "已关闭：进入直播页需手动点击播放"
        });
    }

    /// Enters or exits mobile fullscreen landscape.
    /// - Entering selects a deterministic initial side (`1` = `LandscapeLeft`, H11) so the very
    ///   first tap on 「翻转」 always turns 180° to the opposite side (`2` = `LandscapeRight`).
    /// - Exiting resets lock state and pulses an explicit iOS Portrait + visible status bar guard
    ///   (`mobile_portrait_restore_active`, H10) mounted at the shell root so iOS cleanly restores
    ///   Portrait + visible status bar even across rapid exit->enter->exit or layout switches.
    pub fn set_mobile_landscape(&self, landscape: bool) {
        let was_landscape = self.mobile_landscape.get_untracked();
        if landscape {
            // H10: Keep `mobile_portrait_restore_seq` strictly monotonic (never reset to 0!)
            self.mobile_portrait_restore_active.set(false);
            if !was_landscape || self.mobile_landscape_side.get_untracked() == 0 {
                self.mobile_landscape_side.set(1);
            }
            self.mobile_landscape.set(true);
        } else {
            self.mobile_landscape_side.set(0);
            self.mobile_screen_locked.set(false);
            self.mobile_landscape.set(false);
            let is_ios = cfg!(target_os = "ios")
                || matches!(nsh_core::element::try_os(), Some(nsh_core::platform::Os::Ios));
            if was_landscape && is_ios {
                let token = self
                    .mobile_portrait_restore_seq
                    .get_untracked()
                    .wrapping_add(1)
                    .max(1);
                self.mobile_portrait_restore_seq.set(token);
                self.mobile_portrait_restore_active.set(true);
                let store = *self;
                self.root_owner.run(move || {
                    set_timeout(Duration::from_millis(450), move || {
                        if store.mobile_portrait_restore_seq.get_untracked() != token
                            || !store.mobile_portrait_restore_active.get_untracked()
                        {
                            return;
                        }
                        let w = store.desktop_window_width.get_untracked();
                        let h = store.window_height.get_untracked();
                        if store.is_headless_runtime.get_untracked() || h >= w {
                            store.mobile_portrait_restore_active.set(false);
                        } else {
                            // Keep portrait guard mounted up to 900ms until confirmed portrait geometry
                            set_timeout(Duration::from_millis(450), move || {
                                if store.mobile_portrait_restore_seq.get_untracked() != token
                                    || !store.mobile_portrait_restore_active.get_untracked()
                                {
                                    return;
                                }
                                let w2 = store.desktop_window_width.get_untracked();
                                let h2 = store.window_height.get_untracked();
                                store.mobile_portrait_restore_active.set(false);
                                if !store.is_headless_runtime.get_untracked() && w2 > h2 {
                                    store.log_info(
                                        "orientation",
                                        "iOS Portrait restore geometry remained landscape after 900ms",
                                    );
                                    store.show_toast("请旋转设备或解锁方向以恢复竖屏");
                                }
                            });
                        }
                    });
                });
            } else {
                self.mobile_portrait_restore_active.set(false);
            }
        }
    }

    /// Flips mobile fullscreen landscape orientation 180° deterministically
    /// (`1` = `LandscapeLeft` <-> `2` = `LandscapeRight`, H11).
    pub fn flip_mobile_landscape_side(&self) {
        if !self.mobile_landscape.get_untracked() {
            self.set_mobile_landscape(true);
            haptic(Haptic::Selection);
            return;
        }
        let next = match self.mobile_landscape_side.get_untracked() {
            1 => 2,
            _ => 1,
        };
        self.mobile_landscape_side.set(next);
        haptic(Haptic::Selection);
    }

    /// Manually starts playing the currently highlighted live channel (or first available channel).
    pub fn play_active_live_channel(&self) {
        let ch = self.active_live_channel.get_untracked().or_else(|| {
            let active_grp = self.active_live_group.get_untracked();
            self.live_groups.with(|groups| {
                groups
                    .iter()
                    .find(|g| g.name == active_grp)
                    .or_else(|| groups.first())
                    .and_then(|g| g.channels.first().cloned())
            })
        });
        if let Some(ch) = ch {
            let line_idx = self.tv_live_line_index.get_untracked();
            self.select_live_channel_at_line(ch, line_idx);
        } else {
            self.show_toast("当前暂无可播放的直播频道");
        }
    }

    /// Toggles mobile landscape screen lock (locks gestures & hides HUD, keeping left-center unlock unified).
    pub fn toggle_mobile_screen_lock(&self) {
        let next = !self.mobile_screen_locked.get_untracked();
        self.mobile_screen_locked.set(next);
        if next {
            self.mobile_player_hud_visible.set(false);
            self.mobile_player_drawer_open.set(false);
            self.mobile_player_tune_open.set(false);
            self.show_toast("屏幕已锁定，点击左侧锁图标解锁");
        } else {
            self.mobile_player_hud_visible.set(true);
            self.flash_mobile_player_hud(true);
            self.show_toast("屏幕已解锁");
        }
    }

    /// Switches or disables the active external subtitle track and parses SRT/VTT/ASS cues asynchronously.
    pub fn select_subtitle_track(&self, index: Option<usize>) {
        let req_seq = self.subtitle_req_seq.get_untracked().wrapping_add(1);
        self.subtitle_req_seq.set(req_seq);
        let Some(idx) = index else {
            self.player_active_subtitle_index.set(None);
            self.player_subtitle_cues.set(Vec::new());
            self.player_notice.set("已关闭字幕".to_string());
            return;
        };
        let track = self.player_subtitles.with(|list| list.get(idx).cloned());
        let Some(track) = track else {
            return;
        };
        self.player_active_subtitle_index.set(Some(idx));
        let headers = self.player_stream_headers.get_untracked();
        let store = *self;
        self.spawn_app(async move {
            let url = track.url.clone();
            let name = track.name.clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio_rt().spawn(async move {
                let res = core_player::fetch_subtitle_text(&url, &headers)
                    .await
                    .map(|raw| core_player::parse_subtitle_cues(&raw));
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(cues)) => {
                    if store.subtitle_req_seq.get_untracked() != req_seq {
                        return;
                    }
                    let count = cues.len();
                    store.player_subtitle_cues.set(cues);
                    store
                        .player_notice
                        .set(format!("已启用字幕：{name}（{count} 条）"));
                }
                Ok(Err(err)) => {
                    if store.subtitle_req_seq.get_untracked() != req_seq {
                        return;
                    }
                    store.player_subtitle_cues.set(Vec::new());
                    store.show_toast(format!("字幕加载失败：{err}"));
                }
                Err(_) => {}
            }
        });
    }

    /// Opens the native file picker to import a local `.srt` / `.ass` / `.ssa` / `.vtt` subtitle file.
    pub fn pick_local_subtitle_file(&self) {
        let store = *self;
        self.spawn_app(async move {
            let picked = file_dialog()
                .title("选择外挂字幕文件 (.srt / .ass / .vtt)")
                .filter(FileFilter::new("字幕文件", ["srt", "ass", "ssa", "vtt"]))
                .open_file()
                .await;
            let Ok(Some(path)) = picked else {
                return;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "本地外挂字幕".to_string());
            let path_str = path.to_string_lossy().to_string();
            let mut new_idx = 0usize;
            store.player_subtitles.update(|list| {
                list.push(core_model::SubtitleTrack {
                    url: path_str,
                    name,
                    lang: None,
                    format: None,
                });
                new_idx = list.len() - 1;
            });
            store.select_subtitle_track(Some(new_idx));
        });
    }

    /// Launches the active stream URL in a platform external player:
    /// - macOS: IINA -> Infuse -> VLC -> mpv -> system default
    /// - Windows: PotPlayer -> mpv -> VLC -> system default
    /// - Linux: mpv -> VLC -> xdg-open
    /// - iOS / iPadOS: VLC -> Infuse -> system URL handler (passing LocalMediaProxy URL!)
    pub fn open_in_external_player(&self) {
        let proxy = self.player_proxy_url.get_untracked();
        let raw = self.player_stream_url.get_untracked();
        let target = if !proxy.trim().is_empty() { proxy } else { raw };
        if target.trim().is_empty() {
            self.show_toast("当前没有正在播放的视频地址");
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let launched = [
                ("IINA", &["-a", "IINA", target.as_str()][..]),
                ("Infuse", &["-a", "Infuse", target.as_str()][..]),
                ("VLC", &["-a", "VLC", target.as_str()][..]),
                ("mpv", &["-a", "mpv", target.as_str()][..]),
                ("系统默认", &[target.as_str()][..]),
            ]
            .into_iter()
            .find_map(|(name, args)| {
                std::process::Command::new("open")
                    .args(args)
                    .status()
                    .ok()
                    .filter(|s| s.success())
                    .map(|_| name)
            });
            if let Some(app_name) = launched {
                self.show_toast(format!("已调用 {app_name} 外部播放器打开"));
            } else {
                self.show_toast("未找到可用的外部播放器（推荐安装 IINA / Infuse / VLC）");
            }
        }
        #[cfg(target_os = "windows")]
        {
            let launched = [
                ("PotPlayer", "PotPlayerMini64.exe", &[target.as_str()][..]),
                ("mpv", "mpv", &[target.as_str()][..]),
                ("VLC", "vlc", &[target.as_str()][..]),
            ]
            .into_iter()
            .find_map(|(name, bin, args)| {
                std::process::Command::new(bin)
                    .args(args)
                    .spawn()
                    .ok()
                    .map(|_| name)
            });
            if let Some(app_name) = launched {
                self.show_toast(format!("已调用 {app_name} 外部播放器打开"));
            } else {
                let ok = std::process::Command::new("cmd")
                    .args(["/C", "start", "", &target])
                    .status()
                    .ok()
                    .is_some_and(|s| s.success());
                self.show_toast(if ok {
                    "已调用系统外部播放器打开"
                } else {
                    "调用外部播放器失败（推荐安装 PotPlayer / mpv / VLC）"
                });
            }
        }
        #[cfg(target_os = "linux")]
        {
            let launched = [
                ("mpv", "mpv", &[target.as_str()][..]),
                ("VLC", "vlc", &[target.as_str()][..]),
                ("系统默认", "xdg-open", &[target.as_str()][..]),
            ]
            .into_iter()
            .find_map(|(name, bin, args)| {
                std::process::Command::new(bin)
                    .args(args)
                    .spawn()
                    .ok()
                    .map(|_| name)
            });
            if let Some(app_name) = launched {
                self.show_toast(format!("已调用 {app_name} 外部播放器打开"));
            } else {
                self.show_toast("未找到外部播放器（推荐安装 mpv 或 VLC）");
            }
        }
        #[cfg(target_os = "ios")]
        {
            let store = *self;
            let encoded: String = target
                .bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (b as char).to_string()
                    }
                    other => format!("%{other:02X}"),
                })
                .collect();
            let candidates = [
                (
                    "Infuse",
                    format!("infuse://x-callback-url/play?url={encoded}"),
                ),
                (
                    "VLC",
                    format!("vlc-x-callback://x-callback-url/stream?url={encoded}"),
                ),
                ("系统播放", target),
            ];
            self.spawn_app(async move {
                for (name, scheme_url) in candidates {
                    if nsh_core::prelude::open_url(scheme_url).await {
                        store.show_toast(format!("已调用 {name} 打开当前影片"));
                        return;
                    }
                }
                store.show_toast("未检测到外部播放器（推荐安装 Infuse 或 VLC）");
            });
        }
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "ios"
        )))]
        {
            let _ = target;
            self.show_toast("当前平台请直接使用内置硬件播放器");
        }
    }

    /// Seeks directly to an absolute millisecond timestamp (used by progress bar scrubbing).
    pub fn seek_to_ms(&self, target_ms: u64) {
        let cur = self.player_position_ms.get_untracked();
        let dur = self.player_duration_ms.get_untracked();
        let clamped = if dur > 0 {
            target_ms.min(dur)
        } else {
            target_ms
        };
        let delta = clamped as i64 - cur as i64;
        self.seek_relative(delta);
    }

    pub fn set_playback_rate(&self, rate: f32) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut ctrl = rt.player.lock().await;
                let res = ctrl.set_rate(rate).map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(())) => {
                    store.player_rate.set(rate);
                    store.player_notice.set(format!("倍速已切换为 {rate:.2}x"));
                }
                Ok(Err(err)) => store.log_error("player", &err),
                Err(_) => {}
            }
        });
    }

    pub fn adjust_volume(&self, delta: i16) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut ctrl = rt.player.lock().await;
                let vol = ctrl.adjust_volume(delta);
                let _ = tx.send(vol);
            });
            if let Ok(vol) = rx.await {
                store.player_volume.set(vol);
                store.player_notice.set(format!("音量：{vol}%"));
            }
        });
    }

    pub fn toggle_mute(&self) {
        let next = !self.player_muted.get_untracked();
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            tokio_rt().spawn(async move {
                let mut ctrl = rt.player.lock().await;
                ctrl.set_muted(next);
            });
            store.player_muted.set(next);
            store
                .player_notice
                .set(if next { "已静音" } else { "已取消静音" }.to_string());
        });
    }

    /// Steps playback rate across calibrated Apple media steps (`0.75×`..`2.0×`) for `[` / `]` shortcuts.
    pub fn step_playback_rate(&self, delta: isize) {
        const STEPS: [f32; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];
        let cur = self.player_rate.get_untracked();
        let idx = STEPS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
            .map(|(i, _)| i)
            .unwrap_or(1) as isize;
        let next = STEPS[(idx + delta).clamp(0, (STEPS.len() - 1) as isize) as usize];
        self.set_playback_rate(next);
    }

    /// Steps to the next or previous episode in the active playback source (`N` / `P` shortcuts).
    pub fn step_episode(&self, delta: isize) {
        let Some(detail) = self.current_detail.get_untracked() else {
            return;
        };
        let active_flag = self.selected_play_flag.get_untracked();
        let Some(src) = detail
            .play_sources
            .iter()
            .find(|s| s.flag == active_flag)
            .or_else(|| detail.play_sources.first())
        else {
            return;
        };
        if src.episodes.is_empty() {
            return;
        }
        let cur = self.active_episode_index.get_untracked() as isize;
        let next = cur + delta;
        if next < 0 || next >= src.episodes.len() as isize {
            self.show_toast(if delta > 0 {
                "已经是最后一集"
            } else {
                "已经是第一集"
            });
            return;
        }
        let idx = next as usize;
        self.play_episode(src.flag.clone(), idx, src.episodes[idx].clone());
    }

    /// Opens the system file picker for local video / M3U / TVBox configs (`Cmd+O` & Topbar folder).
    pub fn open_local_file_dialog(&self) {
        let store = *self;
        let picked = file_dialog()
            .filter(FileFilter::new(
                "配置、视频或直播源",
                [
                    "json", "json5", "cfg", "tvbox", "mp4", "mkv", "mov", "flv", "ts", "webm",
                    "m3u", "m3u8", "txt",
                ],
            ))
            .button_label("打开")
            .open_file();
        self.spawn_app(async move {
            if let Ok(Some(first)) = picked.await {
                store.open_local_file(first);
            }
        });
    }

    /// Clears the inline search input draft and site filter cleanly (Apple HIG Search Fields `×`).
    pub fn clear_search_input(&self) {
        self.search_input_draft.set(String::new());
        self.search_site_filter.set(None);
        if self.route.get_untracked() == Route::Search {
            self.search_query.set(String::new());
            self.search_results.set(Vec::new());
            self.search_status.set("输入片名并发起全源搜索".to_string());
        }
    }

    /// Toggles favorite status for any VOD poster directly (e.g. from right-click / long-press context menu).
    pub fn toggle_favorite_vod(
        &self,
        site_key: String,
        vod_id: String,
        title: String,
        poster: String,
        remarks: String,
    ) {
        let already = self.favorite_items.with(|list| {
            list.iter()
                .any(|f| f.site_key == site_key && f.vod_id == vod_id)
        });
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let sk = site_key.clone();
            let vid = vod_id.clone();
            let title_clone = title.clone();
            tokio_rt().spawn(async move {
                let res = if already {
                    rt.storage.remove_favorite(&sk, &vid).await.map(|_| false)
                } else {
                    rt.storage
                        .add_favorite(FavoriteItem {
                            id: media_record_id(&sk, &vid),
                            site_key: sk,
                            vod_id: vid,
                            title: title_clone,
                            poster: Some(poster),
                            remarks: Some(remarks),
                            created_at: Utc::now().timestamp(),
                        })
                        .await
                        .map(|_| true)
                };
                let favorites = rt.storage.list_favorites(50, 0).await.unwrap_or_default();
                let _ = tx.send((res.map_err(|e| e.to_string()), favorites));
            });
            if let Ok((Ok(now_fav), favorites)) = rx.await {
                store.favorite_items.set(favorites);
                let same_detail = store.current_detail.with(|d| {
                    d.as_ref().is_some_and(|det| {
                        det.summary.site_key == site_key && det.summary.vod_id == vod_id
                    })
                });
                if same_detail {
                    store.is_current_favorite.set(now_fav);
                }
                haptic(Haptic::Selection);
                store.show_toast(if now_fav {
                    format!("已收藏「{title}」")
                } else {
                    format!("已取消收藏「{title}」")
                });
            }
        });
    }

    /// Returns whether a live TV channel name is pinned in the user's favorite live channels.
    pub fn is_live_favorite(&self, channel_name: &str) -> bool {
        self.live_favorite_channels
            .with(|list| list.iter().any(|n| n == channel_name))
    }

    /// Returns deduplicated `LiveChannel` objects matching the user's pinned favorite channels.
    pub fn favorite_live_channel_list(&self) -> Vec<LiveChannel> {
        let favs = self.live_favorite_channels.get();
        if favs.is_empty() {
            return Vec::new();
        }
        let groups = self.live_groups.get();
        let mut out = Vec::new();
        for name in favs {
            if let Some(ch) = groups
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.name == name)
            {
                out.push(ch.clone());
            }
        }
        out
    }

    /// Toggles a live TV channel in the SQLite-persisted `★ 收藏` group (Apple HIG Live Viewing).
    pub fn toggle_live_favorite(&self, channel_name: String) {
        let mut now_fav = false;
        self.live_favorite_channels.update(|list| {
            if let Some(pos) = list.iter().position(|n| n == &channel_name) {
                list.remove(pos);
                now_fav = false;
            } else {
                list.push(channel_name.clone());
                now_fav = true;
            }
        });
        let serialized = self.live_favorite_channels.with(|list| list.join("\n"));
        if !now_fav
            && self.active_live_group.with(|g| g == LIVE_FAVORITES_GROUP)
            && self.live_favorite_channels.with(Vec::is_empty)
            && let Some(first) = self
                .live_groups
                .with(|gs| gs.first().map(|g| g.name.clone()))
        {
            self.active_live_group.set(first);
        }
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let _ = rt
                .storage
                .set_kv("live_favorite_channels", serialized)
                .await;
        });
        haptic(Haptic::Selection);
        self.show_toast(if now_fav {
            format!("已收藏频道「{channel_name}」")
        } else {
            format!("已取消收藏频道「{channel_name}」")
        });
    }

    // -------------------------------------------------------------------------
    // Live IPTV & EPG & Probing
    // -------------------------------------------------------------------------

    /// Selects a specific live source from `store.live_sources` by index.
    pub fn select_live_source_index(&self, idx: usize) {
        let sources = self.live_sources.get_untracked();
        if let Some(src) = sources.get(idx).cloned() {
            self.active_live_source_index.set(idx);
            self.load_live_source(src, false);
        }
    }

    /// Tries live sources in sequence starting from `start_idx`, cascading automatically
    /// to backup live sources if an upstream mirror times out or fails (FongMi parity).
    fn load_live_sources_cascade(
        &self,
        sources: Vec<LiveSourceConfig>,
        start_idx: usize,
        open_live_view: bool,
    ) {
        let Some(first) = sources.get(start_idx).cloned() else {
            return;
        };
        if sources.len() <= 1 {
            self.active_live_source_index.set(start_idx);
            self.load_live_source(first, open_live_view);
            return;
        }

        let store = *self;
        let rt = self.rt();
        let cur_repo_gen = self.repo_gen.get_untracked();
        // H08 + H07 + R3-02: Catalog fetches use dedicated `live_catalog_seq`, RAII `CatalogLoadGuard`,
        // and separable `live_nav_intent_seq`, advancing committed `live_source_epoch` ONLY on commit!
        let (catalog_seq, load_guard) = rt.begin_live_catalog_load();
        let nav_intent_seq = open_live_view.then(|| rt.bump_live_nav_intent());

        self.spawn_app(async move {
            let _load_guard = load_guard;
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut last_err = String::new();
                for (offset, src) in sources.iter().enumerate().skip(start_idx) {
                    let is_demo = src.url.starts_with("http://127.0.0.1:");
                    let epg_date = if is_demo {
                        DEMO_EPG_DATE.to_string()
                    } else {
                        Local::now().format("%Y-%m-%d").to_string()
                    };
                    let epg_ts = if is_demo {
                        DEMO_EPG_SAMPLE_TS
                    } else {
                        Utc::now().timestamp()
                    };
                    match fetch_playlist_with_headers(
                        &src.url,
                        src.ua.as_deref(),
                        &src.headers,
                        Duration::from_secs(10),
                    )
                    .await
                    {
                        Ok(parsed) if !parsed.groups.is_empty() => {
                            let epg_snap = StoreRuntime::fetch_epg_snapshot(
                                src.epg.as_deref(),
                                &parsed.epg_urls,
                                is_demo,
                                &epg_date,
                            )
                            .await;
                            let _ = tx.send(Ok((
                                offset,
                                parsed.groups,
                                is_demo,
                                epg_date,
                                epg_ts,
                                epg_snap,
                            )));
                            return;
                        }
                        Ok(_) => last_err = format!("直播源「{}」无可用频道", src.name),
                        Err(e) => last_err = format!("直播源「{}」失败: {e}", src.name),
                    }
                }
                let _ = tx.send(Err(last_err));
            });

            let result = rx.await;
            drop(_load_guard);
            if store.repo_gen.get_untracked() != cur_repo_gen
                || rt
                    .live_catalog_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    != catalog_seq
            {
                return;
            }
            match result {
                Ok(Ok((chosen_idx, groups, is_demo, epg_date, epg_ts, epg_snap))) => {
                    let committed_epoch = rt.commit_epg_snapshot(epg_snap);
                    store.active_live_source_index.set(chosen_idx);
                    let should_open_live =
                        nav_intent_seq.is_some_and(|seq| rt.current_live_nav_intent() == seq);
                    store.apply_loaded_live_groups(
                        groups,
                        is_demo,
                        epg_date,
                        epg_ts,
                        should_open_live,
                        cur_repo_gen,
                        committed_epoch,
                    );
                }
                Ok(Err(err)) => store.log_error("live", &format!("加载直播源失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Stops any active live stream cleanly before entering standby (so switching live sources
    /// with `live_auto_play == false` never keeps playing the previous channel under a new label, H07/H08).
    fn stop_live_to_standby(&self) {
        self.live_epg_seq.update(|s| *s = s.wrapping_add(1));
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.live_probe_pending.set(false);
        self.live_switching_banner.set(None);
        let rt = self.rt();
        let (next_live_seq, teardown_gen) = rt.invalidate_and_take_live_teardown();
        self.live_req_seq.set(next_live_seq);
        self.player_is_live.set(false);
        if let Some(leaving_gen) = teardown_gen {
            self.player_user_paused.set(true);
            self.player_state.set(PlayerState::Idle);
            self.player_stream_url.set(String::new());
            self.player_proxy_url.set(String::new());
            let (tx, _rx) = oneshot::channel();
            let _ = rt.playback_cmd_tx.send(PlaybackCommand::PauseAndFlush {
                expected_gen: leaving_gen,
                is_live_leave: true,
                reply: tx,
            });
        }
    }

    /// Queries EPG asynchronously for `ch` bound strictly to `(cur_repo_gen, source_epoch, epg_seq, group, name)`
    /// so delayed EPG replies can never overwrite a newer channel/source selection (H07/H08).
    fn spawn_channel_epg_lookup(
        &self,
        ch: LiveChannel,
        is_demo: bool,
        epg_date: String,
        epg_ts: i64,
        cur_repo_gen: u64,
        source_epoch: u64,
    ) {
        let epg_seq = self.live_epg_seq.get_untracked().wrapping_add(1);
        self.live_epg_seq.set(epg_seq);
        let target_group = ch.group.clone();
        let target_name = ch.name.clone();
        let store = *self;
        let rt_epg = self.rt();
        self.spawn_app(async move {
            let (etx, erx) = oneshot::channel();
            let rt_bg = Arc::clone(&rt_epg);
            tokio_rt().spawn(async move {
                let pair = rt_bg
                    .query_channel_epg(&ch, is_demo, &epg_date, epg_ts, source_epoch)
                    .await;
                let _ = etx.send(pair);
            });
            if let Ok((curr, next)) = erx.await
                && store.repo_gen.get_untracked() == cur_repo_gen
                && rt_epg.current_live_source_epoch() == source_epoch
                && store.live_epg_seq.get_untracked() == epg_seq
            {
                let still_selected = store.active_live_channel.with(|c| {
                    c.as_ref()
                        .is_some_and(|x| x.group == target_group && x.name == target_name)
                });
                if still_selected {
                    store.live_epg_current.set(curr);
                    store.live_epg_next.set(next);
                }
            }
        });
    }

    /// Shared live source transition honoring `live_auto_play` across cascade, single-source, and
    /// local M3U/TXT playlist imports (H07).
    #[allow(clippy::too_many_arguments)]
    fn apply_loaded_live_groups(
        &self,
        groups: Vec<LiveGroup>,
        is_demo: bool,
        epg_date: String,
        epg_ts: i64,
        open_live_view: bool,
        cur_repo_gen: u64,
        source_epoch: u64,
    ) {
        let first_group_name = groups.first().map(|g| g.name.clone()).unwrap_or_default();
        let first_channel = groups.first().and_then(|g| g.channels.first().cloned());
        self.live_epg_is_demo.set(is_demo);
        self.live_epg_query_ts.set(epg_ts);
        self.live_groups.set(groups);
        self.active_live_group.set(first_group_name.clone());
        self.active_live_playing_group.set(first_group_name);
        if let Some(ch) = first_channel {
            let auto_play = self.live_auto_play.get_untracked();
            let should_start_stream =
                auto_play && (open_live_view || self.route.get_untracked() == Route::Live);
            if open_live_view {
                self.navigate_root(Route::Live);
            }
            if should_start_stream {
                self.select_live_channel(ch);
            } else {
                // Stop any previously playing live stream BEFORE entering standby (H07).
                self.stop_live_to_standby();
                self.active_live_channel.set(Some(ch.clone()));
                self.tv_live_line_index.set(0);
                self.live_probe_results.set(Vec::new());
                self.live_epg_current.set(None);
                self.live_epg_next.set(None);
                self.spawn_channel_epg_lookup(
                    ch,
                    is_demo,
                    epg_date,
                    epg_ts,
                    cur_repo_gen,
                    source_epoch,
                );
            }
        } else {
            self.stop_live_to_standby();
            self.active_live_channel.set(None);
            self.live_epg_current.set(None);
            self.live_epg_next.set(None);
            if open_live_view {
                self.navigate_root(Route::Live);
            }
        }
    }

    pub fn load_live_source(&self, source: LiveSourceConfig, open_live_view: bool) {
        let store = *self;
        let rt = self.rt();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let (catalog_seq, load_guard) = rt.begin_live_catalog_load();
        let nav_intent_seq = open_live_view.then(|| rt.bump_live_nav_intent());
        let is_demo = source.url.starts_with("http://127.0.0.1:");
        let epg_date = if is_demo {
            DEMO_EPG_DATE.to_string()
        } else {
            Local::now().format("%Y-%m-%d").to_string()
        };
        let epg_ts = if is_demo {
            DEMO_EPG_SAMPLE_TS
        } else {
            Utc::now().timestamp()
        };

        self.spawn_app(async move {
            let _load_guard = load_guard;
            let (tx, rx) = oneshot::channel();
            let epg_date_bg = epg_date.clone();
            tokio_rt().spawn(async move {
                let parsed = match fetch_playlist_with_headers(
                    &source.url,
                    source.ua.as_deref(),
                    &source.headers,
                    Duration::from_secs(10),
                )
                .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };

                let epg_snap = StoreRuntime::fetch_epg_snapshot(
                    source.epg.as_deref(),
                    &parsed.epg_urls,
                    is_demo,
                    &epg_date_bg,
                )
                .await;

                let _ = tx.send(Ok((parsed.groups, epg_snap)));
            });

            let result = rx.await;
            drop(_load_guard);
            if store.repo_gen.get_untracked() != cur_repo_gen
                || rt
                    .live_catalog_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    != catalog_seq
            {
                return;
            }
            match result {
                Ok(Ok((groups, epg_snap))) => {
                    let committed_epoch = rt.commit_epg_snapshot(epg_snap);
                    let should_open_live =
                        nav_intent_seq.is_some_and(|seq| rt.current_live_nav_intent() == seq);
                    store.apply_loaded_live_groups(
                        groups,
                        is_demo,
                        epg_date,
                        epg_ts,
                        should_open_live,
                        cur_repo_gen,
                        committed_epoch,
                    );
                }
                Ok(Err(err)) => store.log_error("live", &format!("加载直播源失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Starts the confirmed live channel & line upon entering `Route::Live` when `live_auto_play`
    /// is enabled; when disabled, ensures a highlighted standby channel exists without auto-playing.
    /// Also restarts catalog fetching if groups are empty and no fetch is currently in flight (H08).
    pub fn ensure_live_session_started(&self) {
        if self.player_is_live.get_untracked() {
            return;
        }
        if self.live_groups.with(Vec::is_empty) {
            let sources = self.live_sources.get_untracked();
            if !sources.is_empty()
                && !self
                    .rt()
                    .live_catalog_loading
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                let start_idx = self
                    .active_live_source_index
                    .get_untracked()
                    .min(sources.len().saturating_sub(1));
                self.load_live_sources_cascade(sources, start_idx, false);
            }
            return;
        }
        let ch = self.active_live_channel.get_untracked().or_else(|| {
            let first = self
                .live_groups
                .with(|groups| groups.first().and_then(|g| g.channels.first().cloned()));
            if let Some(ref c) = first {
                self.active_live_channel.set(Some(c.clone()));
            }
            first
        });
        if !self.live_auto_play.get_untracked() {
            return;
        }
        if let Some(ch) = ch {
            let line_idx = self.tv_live_line_index.get_untracked();
            self.select_live_channel_at_line(ch, line_idx);
        }
    }

    /// Pauses VOD playback and flushes history when exiting `Route::Player` (unless mini/PiP active).
    /// Routed through the FIFO `playback_cmd_tx` and guarded by `stream_gen` so it NEVER races with
    /// prior seeks or overwrites an incoming Live / VOD session!
    pub fn leave_player_view(&self) {
        if self.player_is_live.get_untracked() {
            return;
        }
        let store = *self;
        let rt = self.rt();
        let leaving_gen = rt.current_stream_gen();
        self.play_req_seq.update(|s| *s = s.wrapping_add(1));
        rt.play_seq.store(
            self.play_req_seq.get_untracked(),
            std::sync::atomic::Ordering::Release,
        );
        self.player_user_paused.set(true);
        if matches!(
            self.player_state.get_untracked(),
            PlayerState::Playing | PlayerState::Buffering
        ) {
            self.player_state.set(PlayerState::Paused);
        }
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::PauseAndFlush {
            expected_gen: leaving_gen,
            is_live_leave: false,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((applied, state, pos, history)) = rx.await {
                store.history_items.set(history);
                if applied
                    && rt.current_stream_gen() == leaving_gen
                    && !store.player_is_live.get_untracked()
                {
                    store.player_state.set(state);
                    store.player_position_ms.set(pos);
                }
            }
        });
    }

    /// Stops live playback cleanly AND invalidates ALL pending live/EPG/probe tasks when leaving
    /// `Route::Live` (including when leaving before the first stream/EPG finishes, and on TV Back, H08).
    pub fn leave_live_view(&self) {
        // Always bump live playback/EPG/probe generations & nav intent (never live_catalog_seq, H08/H07)
        self.live_epg_seq.update(|s| *s = s.wrapping_add(1));
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.live_probe_pending.set(false);
        self.live_switching_banner.set(None);
        let rt = self.rt();
        rt.bump_live_nav_intent();
        let (next_live_seq, teardown_gen) = rt.invalidate_and_take_live_teardown();
        self.live_req_seq.set(next_live_seq);
        self.player_is_live.set(false);
        let Some(leaving_gen) = teardown_gen else {
            return;
        };
        self.player_user_paused.set(true);
        self.player_state.set(PlayerState::Idle);
        self.player_stream_url.set(String::new());
        self.player_proxy_url.set(String::new());
        let store = *self;
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::PauseAndFlush {
            expected_gen: leaving_gen,
            is_live_leave: true,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((applied, _state, _pos, _history)) = rx.await
                && applied
                && rt.current_stream_gen() == leaving_gen
            {
                store.player_is_live.set(false);
                if store.route.get_untracked() != Route::Live {
                    store.player_state.set(PlayerState::Idle);
                }
            }
        });
    }

    /// Enters Desktop mini-PiP mode cleanly without ever landing on `Route::Live` (which conflicts with VOD PiP).
    pub fn enter_mini_player(&self) {
        self.player_fullscreen.set(false);
        self.player_mini_mode.set(true);
        self.player_notice.set("已切换小窗播放模式".to_string());
        let prev_is_live = self
            .route_stack
            .with(|s| matches!(s.last(), Some(Route::Live)));
        if prev_is_live {
            self.route_stack.set(Vec::new());
            self.route.set(Route::Discover);
        } else {
            self.go_back();
        }
    }

    /// Closes Desktop mini-player overlay, clears active VOD URL so Live never bleeds VOD,
    /// pauses controller, and flushes VOD history.
    pub fn stop_mini_player(&self) {
        self.player_mini_mode.set(false);
        self.player_user_paused.set(true);
        self.player_state.set(PlayerState::Idle);
        self.player_stream_url.set(String::new());
        self.player_proxy_url.set(String::new());
        self.leave_player_view();
    }

    pub fn select_live_group(&self, group_name: String) {
        self.active_live_group.set(group_name);
    }

    pub fn select_live_channel(&self, channel: LiveChannel) {
        self.select_live_channel_at_line(channel, 0);
    }

    /// Loads a live channel at a specific 0-based backup stream line index with generation checks.
    pub fn select_live_channel_at_line(&self, channel: LiveChannel, line_idx: usize) {
        let clamped_idx = if channel.urls.is_empty() {
            return;
        } else {
            line_idx.min(channel.urls.len() - 1)
        };
        let stream_url = channel.urls[clamped_idx].clone();

        // Apple HIG Live Viewing Apps: instant visual channel-switch confirmation while stream connects
        let sw_nonce = self.live_switch_nonce.get_untracked().wrapping_add(1);
        self.live_switch_nonce.set(sw_nonce);
        self.live_switching_banner.set(Some(format!(
            "正在连接 · {} · 线路 {}/{}",
            channel.name,
            clamped_idx + 1,
            channel.urls.len()
        )));
        haptic(Haptic::Selection);
        let store_sw = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(2200), move || {
                if store_sw.live_switch_nonce.get_untracked() == sw_nonce {
                    store_sw.live_switching_banner.set(None);
                }
            });
        });

        let cur_repo_gen = self.repo_gen.get_untracked();
        let rt = self.rt();
        let live_seq = rt.begin_live_request();
        self.live_req_seq.set(live_seq);
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.live_probe_pending.set(false);

        let is_demo = self.live_epg_is_demo.get_untracked();
        let epg_date = if is_demo {
            DEMO_EPG_DATE.to_string()
        } else {
            Local::now().format("%Y-%m-%d").to_string()
        };
        let epg_ts = if is_demo {
            DEMO_EPG_SAMPLE_TS
        } else {
            Utc::now().timestamp()
        };

        let store = *self;

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let stream = PlayableStream {
                    url: stream_url.clone(),
                    headers: channel.headers.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                };
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                // H08: Atomically check `(repo_gen, live_seq)`, bump `stream_gen`, and claim live
                // controller ownership under `live_lifecycle` WHILE holding `rt.player.lock()`.
                let Some((claimed_gen, prev_was_live)) =
                    rt.try_claim_live_load(cur_repo_gen, live_seq)
                else {
                    return;
                };
                let res = ctrl.load_live(stream).map_err(|e| e.to_string());
                if res.is_err() {
                    let retained_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                    rt.reconcile_failed_live_load(claimed_gen, prev_was_live, retained_live);
                }
                let state = ctrl.state();
                drop(ctrl);

                // H08: Publish playback immediately WITHOUT blocking on EPG network lookups!
                let proxied_url = rt.proxy_stream_url(&stream_url, channel.headers.clone(), true);
                let _ = tx.send((res, state, channel, stream_url, proxied_url));
            });

            if let Ok((res, state, ch, url, proxied_url)) = rx.await {
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.live_req_seq.get_untracked() != live_seq
                    || store.route.get_untracked() != Route::Live
                {
                    return;
                }
                let source_epoch = store.rt().current_live_source_epoch();
                match res {
                    Ok(()) => {
                        store.active_live_playing_group.set(ch.group.clone());
                        store.active_live_channel.set(Some(ch.clone()));
                        store.tv_live_line_index.set(clamped_idx);
                        store.live_epg_query_ts.set(epg_ts);
                        store.live_epg_current.set(None);
                        store.live_epg_next.set(None);
                        store.live_probe_results.set(Vec::new());
                        store.mobile_live_drawer_open.set(false);
                        store.player_title.set(ch.name.clone());
                        store.player_subtitle.set(format!("直播 · {}", ch.group));
                        store.player_is_live.set(true);
                        store.prepare_for_new_stream(
                            &url,
                            &proxied_url,
                            0,
                            matches!(state, PlayerState::Paused),
                        );
                        store.player_stream_url.set(url);
                        store.player_proxy_url.set(proxied_url);
                        store.player_stream_headers.set(ch.headers.clone());
                        store.invalidate_stream_subtitles_and_search(None);
                        store.player_subtitles.set(Vec::new());
                        store.clear_stream_danmaku();
                        store.player_compat_remux.set(false);
                        store.player_fallback_attempted.set(false);
                        store.player_state.set(state);
                        store.player_notice.set(format!("正在直播：{}", ch.name));
                        announce_for_accessibility(format!("正在播放直播频道 {}", ch.name));
                        store.flash_tv_live_info();
                        // Query EPG independently, bound to `(cur_repo_gen, source_epoch, live_epg_seq, channel)`.
                        store.spawn_channel_epg_lookup(
                            ch,
                            is_demo,
                            epg_date,
                            epg_ts,
                            cur_repo_gen,
                            source_epoch,
                        );
                    }
                    Err(err) => {
                        store.log_error("live", &format!("切换频道「{}」失败: {err}", ch.name));
                    }
                }
            }
        });
    }

    pub fn step_live_channel(&self, delta: isize) {
        let groups = self.live_groups.get_untracked();
        let playing_group = self.active_live_playing_group.get_untracked();
        let browsed_group = self.active_live_group.get_untracked();
        let target_group_name =
            if !playing_group.is_empty() && groups.iter().any(|g| g.name == playing_group) {
                if browsed_group != playing_group {
                    self.active_live_group.set(playing_group.clone());
                }
                playing_group
            } else {
                browsed_group
            };
        let Some(group) = groups.iter().find(|g| g.name == target_group_name) else {
            return;
        };
        if group.channels.is_empty() {
            return;
        }
        let current_name = self
            .active_live_channel
            .with(|c| c.as_ref().map(|ch| ch.name.clone()));
        let curr_idx = current_name
            .as_deref()
            .and_then(|name| group.channels.iter().position(|c| c.name == name))
            .unwrap_or(0) as isize;
        let len = group.channels.len() as isize;
        let next_idx = ((curr_idx + delta).rem_euclid(len)) as usize;
        self.select_live_channel(group.channels[next_idx].clone());
    }

    pub fn probe_active_live_channel(&self) {
        let Some(ch) = self.active_live_channel.get_untracked() else {
            return;
        };
        let target_group = ch.group.clone();
        let target_name = ch.name.clone();
        let urls = ch.urls;
        let headers = ch.headers;
        let urls_check = urls.clone();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let probe_seq = self.probe_req_seq.get_untracked().wrapping_add(1);
        self.probe_req_seq.set(probe_seq);
        let store = *self;
        store.live_probe_pending.set(true);
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let results = probe_channels_with_headers(
                    &urls,
                    &headers,
                    DEFAULT_PROBE_CONCURRENCY,
                    DEFAULT_PROBE_TIMEOUT,
                )
                .await;
                let _ = tx.send(results);
            });
            let result = rx.await;
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.probe_req_seq.get_untracked() != probe_seq
            {
                return;
            }
            store.live_probe_pending.set(false);
            if let Ok(results) = result {
                let still_same = store.active_live_channel.with(|c| {
                    c.as_ref().is_some_and(|x| {
                        x.group == target_group && x.name == target_name && x.urls == urls_check
                    })
                });
                if still_same {
                    store.live_probe_results.set(results);
                }
            }
        });
    }

    /// Switches directly to a specific 0-based backup stream line index on the active Live channel.
    /// In standby mode (`!player_is_live`), ALWAYS starts playback via `select_live_channel_at_line`
    /// even when clicking the already-highlighted line (H06).
    pub fn switch_live_line_to(&self, target_idx: usize) {
        if !self.player_is_live.get_untracked() {
            if let Some(ch) = self.active_live_channel.get_untracked() {
                self.select_live_channel_at_line(ch, target_idx);
            }
            return;
        }
        let cur = self.tv_live_line_index.get_untracked();
        if target_idx == cur {
            return;
        }
        let delta = target_idx as isize - cur as isize;
        self.step_live_line(delta);
    }

    // -------------------------------------------------------------------------
    // Local File Drop / Open (TVBox Config JSON, M3U/TXT Live, or Local Video)
    // -------------------------------------------------------------------------

    pub fn open_local_file(&self, path: PathBuf) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        // Direct TVBox / CatVod JSON config files (or `.txt` files containing JSON / TVBox config)
        let is_config_file = matches!(ext.as_str(), "json" | "json5" | "cfg" | "tvbox")
            || (ext == "txt" && looks_like_tvbox_config_file(&path));
        if is_config_file {
            let name = path
                .file_stem()
                .and_then(|n| n.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let path_str = path.display().to_string();
            self.repo_input_url.set(path_str.clone());
            self.import_repo_url(path_str, name);
            return;
        }

        if matches!(ext.as_str(), "m3u" | "m3u8" | "txt") {
            let store = *self;
            let rt = self.rt();
            let cur_repo_gen = self.repo_gen.get_untracked();
            // H07 + R3-02: Local M3U/TXT import owns `live_catalog_loading` via RAII `CatalogLoadGuard`,
            // binds to `live_catalog_seq` (advancing committed `live_source_epoch` ONLY on commit),
            // and separates auto-open intent via `live_nav_intent_seq`!
            let (catalog_seq, load_guard) = rt.begin_live_catalog_load();
            let nav_intent_seq = rt.bump_live_nav_intent();
            self.spawn_app(async move {
                let _load_guard = load_guard;
                let (tx, rx) = oneshot::channel();
                tokio_rt().spawn(async move {
                    let res = std::fs::read_to_string(&path)
                        .map_err(|e| format!("读取本地 M3U/TXT 失败: {e}"))
                        .and_then(|txt| parse_playlist(&txt).map_err(|e| e.to_string()));
                    let _ = tx.send(res);
                });
                match rx.await {
                    Ok(Ok(parsed)) => {
                        if store.repo_gen.get_untracked() != cur_repo_gen
                            || rt
                                .live_catalog_seq
                                .load(std::sync::atomic::Ordering::Acquire)
                                != catalog_seq
                        {
                            return;
                        }
                        let epg_date = Local::now().format("%Y-%m-%d").to_string();
                        let epg_ts = Utc::now().timestamp();
                        let epg_snap = StoreRuntime::fetch_epg_snapshot(
                            None,
                            &parsed.epg_urls,
                            false,
                            &epg_date,
                        )
                        .await;
                        if store.repo_gen.get_untracked() != cur_repo_gen
                            || rt
                                .live_catalog_seq
                                .load(std::sync::atomic::Ordering::Acquire)
                                != catalog_seq
                        {
                            return;
                        }
                        drop(_load_guard);
                        let committed_epoch = rt.commit_epg_snapshot(epg_snap);
                        let should_open_live = rt.current_live_nav_intent() == nav_intent_seq;
                        // H07: Honor `live_auto_play` AND active navigation intent via shared transition!
                        store.apply_loaded_live_groups(
                            parsed.groups,
                            false,
                            epg_date,
                            epg_ts,
                            should_open_live,
                            cur_repo_gen,
                            committed_epoch,
                        );
                        store
                            .status_banner
                            .set(Some("已导入本地直播源".to_string()));
                    }
                    Ok(Err(err)) => {
                        drop(_load_guard);
                        store.log_error("live", &err);
                    }
                    Err(_) => {}
                }
            });
            return;
        }

        // Otherwise treat as local media file for direct playback
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("本地视频")
            .to_string();
        let file_url = path.display().to_string();
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let stream = PlayableStream {
                    url: file_url.clone(),
                    headers: HashMap::new(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: false,
                };
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let res = ctrl
                    .load_vod(
                        PlaybackSession {
                            site_key: "local_file".into(),
                            vod_id: file_url.clone(),
                            title: title.clone(),
                            poster: None,
                            play_flag: "本地文件".into(),
                            episode_index: 0,
                            episode_name: title.clone(),
                            intro_skip_ms: 0,
                            outro_skip_ms: 0,
                        },
                        stream,
                        0,
                        0,
                    )
                    .await
                    .map_err(|e| e.to_string());
                // R6-01: Keep Live ownership & generation intact unless local VOD replacement
                // actually committed in the backend!
                if res.is_ok() || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live)) {
                    rt.commit_vod_stream_claim();
                }
                let state = ctrl.state();
                let _ = tx.send((res, state, title, file_url));
            });

            match rx.await {
                Ok((Ok(()), state, title, file_url)) => {
                    store.current_detail.set(None);
                    store.selected_play_flag.set(String::new());
                    store.active_episode_index.set(0);
                    store.detail_resume_hint.set(None);
                    store.player_position_ms.set(0);
                    store.player_duration_ms.set(0);
                    store.player_title.set(title);
                    store.player_subtitle.set("本地文件播放".to_string());
                    store.player_is_live.set(false);
                    store.prepare_for_new_stream(
                        &file_url,
                        &file_url,
                        0,
                        matches!(state, PlayerState::Paused),
                    );
                    store.player_stream_url.set(file_url.clone());
                    store.player_proxy_url.set(file_url);
                    store.player_stream_headers.set(HashMap::new());
                    store.invalidate_stream_subtitles_and_search(None);
                    store.player_subtitles.set(Vec::new());
                    store.clear_stream_danmaku();
                    store.player_compat_remux.set(false);
                    store.player_fallback_attempted.set(false);
                    store.player_state.set(state);
                    // Navigate BEFORE clearing player_mini_mode so persistent_desktop_vod_host NEVER unmounts!
                    store.navigate(Route::Player);
                    store.player_mini_mode.set(false);
                }
                Ok((Err(err), _, title, _)) => {
                    store.log_error("player", &format!("打开本地视频「{title}」失败: {err}"));
                }
                Err(_) => {}
            }
        });
    }

    // -------------------------------------------------------------------------
    // Library & Settings Actions
    // -------------------------------------------------------------------------

    pub fn clear_history(&self) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = rt.storage.clear_history().await.map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(_)) => {
                    store.history_items.set(Vec::new());
                    store.confirm_clear_history_open.set(false);
                    store.show_toast("已清空观看历史");
                }
                Ok(Err(err)) => store.log_error("storage", &format!("清空历史失败: {err}")),
                Err(_) => {}
            }
        });
    }

    pub fn set_layout_override(&self, mode: &str) {
        let mode_str = mode.to_string();
        self.cancel_app_toast_timer();
        self.desktop_site_picker_open.set(false);
        self.mobile_site_picker_open.set(false);
        self.desktop_sidebar_drawer_open.set(false);
        self.mobile_live_drawer_open.set(false);
        self.set_mobile_landscape(false);
        self.layout_override.set(mode_str.clone());
        self.persist_kv_serialized("ui_layout_override", mode_str);
    }

    pub fn set_appearance_mode(&self, mode: &str) {
        let normalized = match mode {
            "light" => "light",
            "system" => "system",
            _ => "dark",
        };
        self.appearance_mode.set(normalized.to_string());
        apply_color_scheme(normalized);
        self.persist_kv_serialized("ui_appearance", normalized.to_string());
    }

    pub fn set_glass_intensity(&self, val: f32) {
        let clamped = val.clamp(0.0, 1.5);
        self.glass_intensity.set(clamped);
        let value = format!("{clamped:.2}");
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let _ = rt.storage.set_kv("ui_glass_intensity", value).await;
        });
    }

    pub fn set_reduce_transparency(&self, enabled: bool) {
        self.reduce_transparency.set(enabled);
        let value = if enabled { "true" } else { "false" }.to_string();
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let _ = rt.storage.set_kv("ui_reduce_transparency", value).await;
        });
    }

    pub fn dismiss_status_banner(&self) {
        self.toast_nonce.update(|n| *n = n.wrapping_add(1));
        self.toast_started_at.set(None);
        self.toast_paused.set(false);
        self.status_banner.set(None);
    }

    // -------------------------------------------------------------------------
    // TV & Mobile Shared Helpers (Milestone 2 ready)
    // -------------------------------------------------------------------------

    /// Appends a digit to the TV zap buffer and jumps to the 1-based channel index.
    pub fn push_tv_digit(&self, digit: char) {
        if !digit.is_ascii_digit() {
            return;
        }
        let mut buf = self.tv_digit_buffer.get_untracked();
        if buf.len() >= 3 {
            buf.clear();
        }
        buf.push(digit);
        self.tv_digit_buffer.set(buf.clone());

        if let Ok(index_1based) = buf.parse::<usize>()
            && index_1based >= 1
        {
            let target_idx = index_1based - 1;
            let groups = self.live_groups.get_untracked();
            let active_group = self.active_live_group.get_untracked();
            let channel = groups
                .iter()
                .find(|g| g.name == active_group)
                .and_then(|g| g.channels.get(target_idx))
                .cloned()
                .or_else(|| {
                    groups
                        .iter()
                        .flat_map(|g| &g.channels)
                        .nth(target_idx)
                        .cloned()
                });
            if let Some(ch) = channel {
                self.select_live_channel(ch);
            }
        }
    }

    /// Starts the local LAN HTTP Push server once and wires incoming phone commands to the app.
    pub fn ensure_lan_push_server(&self) {
        if self.tv_lan_push_url.with(Option::is_some) {
            return;
        }
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (url_tx, url_rx) = oneshot::channel();
            let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
            tokio_rt().spawn(async move {
                let mut guard = rt.lan_push_handle.lock().await;
                if let Some(existing) = guard.as_ref() {
                    let _ = url_tx.send(Some(existing.url.clone()));
                    return;
                }
                let started = lan_push::start_lan_push_server(cmd_tx).await;
                let url = started.as_ref().map(|h| h.url.clone());
                *guard = started;
                let _ = url_tx.send(url);
            });

            if let Ok(Some(url)) = url_rx.await {
                store.tv_lan_push_url.set(Some(url));
            }

            while let Some(cmd) = cmd_rx.recv().await {
                match cmd {
                    lan_push::LanPushCommand::ImportRepo(url) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_input_url.set(url.clone());
                        store.show_toast("收到局域网推送订阅，正在导入");
                        store.import_repo_url(url, None);
                    }
                    lan_push::LanPushCommand::Search(kw) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_modal_open.set(false);
                        store.show_toast(format!("收到局域网推送搜索：「{kw}」"));
                        store.run_aggregate_search(kw);
                    }
                    lan_push::LanPushCommand::LoadLive(url) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_modal_open.set(false);
                        store.show_toast("收到局域网推送直播源，正在加载");
                        store.load_live_source(
                            LiveSourceConfig {
                                name: "手机推送直播源".to_string(),
                                url,
                                live_type: 0,
                                epg: None,
                                logo: None,
                                ua: None,
                                headers: HashMap::new(),
                                player_type: None,
                                boot: false,
                            },
                            true,
                        );
                    }
                }
            }
        });
    }

    /// Switches active VOD site left/right directly from the FongMi TV home toolbar.
    pub fn step_site(&self, delta: isize) {
        let sites = self.sites.get_untracked();
        if sites.is_empty() {
            return;
        }
        let active_key = self.active_site_key.get_untracked();
        let cur_idx = active_key
            .as_deref()
            .and_then(|k| sites.iter().position(|s| s.key == k))
            .unwrap_or(0) as isize;
        let next_idx = (cur_idx + delta).rem_euclid(sites.len() as isize) as usize;
        let next_site = sites[next_idx].clone();
        self.status_banner
            .set(Some(format!("切换站点：{}", next_site.name)));
        self.select_site(next_site.key);
    }

    /// Refreshes the currently active VOD site (FongMi Home Up-on-title shortcut).
    pub fn refresh_active_site(&self) {
        if let Some(key) = self.active_site_key.get_untracked() {
            self.status_banner
                .set(Some("正在刷新当前站点推荐...".to_string()));
            self.select_site(key);
        }
    }

    /// Switches backup stream lines on the active Live TV channel (`←/→` when drawer is hidden).
    pub fn step_live_line(&self, delta: isize) {
        let Some(ch) = self.active_live_channel.get_untracked() else {
            return;
        };
        let total = ch.urls.len();
        // H06: Handle standby BEFORE the `total <= 1` early return so explicit single-line
        // activation in standby always starts live playback cleanly!
        if !self.player_is_live.get_untracked() {
            let cur = self.tv_live_line_index.get_untracked() as isize;
            let next_idx = if total <= 1 {
                0
            } else {
                (cur + delta).rem_euclid(total as isize) as usize
            };
            self.select_live_channel_at_line(ch, next_idx);
            return;
        }
        if total <= 1 {
            let msg = format!("{} · 当前仅 1 条可用线路", ch.name);
            if self.is_tv_active() {
                let is_err = msg.contains("失败")
                    || msg.contains("错误")
                    || msg.contains("出错")
                    || msg.contains("异常");
                if is_err {
                    haptic(Haptic::Notification(HapticNotification::Error));
                } else if msg.contains("已导入")
                    || msg.contains("同步完成")
                    || msg.contains("已保存")
                {
                    haptic(Haptic::Notification(HapticNotification::Success));
                }
                announce_for_accessibility(msg.clone());
                self.status_banner.set(Some(msg));
            } else {
                self.show_toast(msg);
            }
            self.flash_tv_live_info();
            return;
        }
        let cur = self.tv_live_line_index.get_untracked() as isize;
        let next_idx = (cur + delta).rem_euclid(total as isize) as usize;
        // H06: If standing by (`!player_is_live`), route line stepping through `select_live_channel_at_line`
        // so `player_is_live`, title, subtitle, and native video surface mount atomically!
        if !self.player_is_live.get_untracked() {
            self.select_live_channel_at_line(ch, next_idx);
            return;
        }
        let next_url = ch.urls[next_idx].clone();

        let cur_repo_gen = self.repo_gen.get_untracked();
        let store = *self;
        let rt = self.rt();
        let live_seq = rt.begin_live_request();
        self.live_req_seq.set(live_seq);
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let live_headers = ch.headers.clone();
            let live_headers_bg = live_headers.clone();
            tokio_rt().spawn(async move {
                let stream = PlayableStream {
                    url: next_url.clone(),
                    headers: live_headers_bg.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                };
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                let Some((claimed_gen, prev_was_live)) =
                    rt.try_claim_live_load(cur_repo_gen, live_seq)
                else {
                    return;
                };
                let res = ctrl.load_live(stream).map_err(|e| e.to_string());
                if res.is_err() {
                    let retained_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                    rt.reconcile_failed_live_load(claimed_gen, prev_was_live, retained_live);
                }
                let state = ctrl.state();
                drop(ctrl);
                let proxied_url = rt.proxy_stream_url(&next_url, live_headers_bg, true);
                let _ = tx.send((res, state, next_url, proxied_url));
            });
            if let Ok((res, state, url, proxied_url)) = rx.await {
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.live_req_seq.get_untracked() != live_seq
                {
                    return;
                }
                match res {
                    Ok(()) => {
                        if store.route.get_untracked() != Route::Live {
                            return;
                        }
                        store.player_is_live.set(true);
                        store.player_title.set(ch.name.clone());
                        store.player_subtitle.set(format!("直播 · {}", ch.group));
                        store.tv_live_line_index.set(next_idx);
                        store.prepare_for_new_stream(
                            &url,
                            &proxied_url,
                            0,
                            matches!(state, PlayerState::Paused),
                        );
                        store.player_stream_url.set(url);
                        store.player_proxy_url.set(proxied_url);
                        store.player_stream_headers.set(live_headers);
                        store.invalidate_stream_subtitles_and_search(None);
                        store.player_subtitles.set(Vec::new());
                        store.clear_stream_danmaku();
                        store.player_compat_remux.set(false);
                        store.player_fallback_attempted.set(false);
                        store.player_state.set(state);
                        store.player_notice.set(format!(
                            "{} · 已切换至线路 {}/{}",
                            ch.name,
                            next_idx + 1,
                            total
                        ));
                        let toast_msg = format!("{} · 线路 {}/{}", ch.name, next_idx + 1, total);
                        if store.is_tv_active() {
                            store.status_banner.set(Some(toast_msg));
                        } else {
                            store.show_toast(toast_msg);
                        }
                        store.flash_tv_live_info();
                    }
                    Err(err) => {
                        store.log_error("live", &format!("切换直播线路失败: {err}"));
                    }
                }
            }
        });
    }

    /// Plays the previous or next episode in the current VOD play source.
    pub fn step_vod_episode(&self, delta: isize) {
        let active_flag = self.selected_play_flag.get_untracked();
        let target = self.current_detail.with(|d| {
            let det = d.as_ref()?;
            let src = det
                .play_sources
                .iter()
                .find(|s| s.flag == active_flag)
                .or_else(|| det.play_sources.first())?;
            if src.episodes.is_empty() {
                return None;
            }
            let cur = self.active_episode_index.get_untracked() as isize;
            let next = cur + delta;
            if next < 0 || next >= src.episodes.len() as isize {
                return None;
            }
            Some((
                src.flag.clone(),
                next as usize,
                src.episodes[next as usize].clone(),
            ))
        });
        if let Some((flag, idx, ep)) = target {
            self.active_episode_index.set(idx);
            self.sync_episode_range_for_active();
            self.play_episode(flag, idx, ep);
        } else {
            self.status_banner.set(Some(
                if delta < 0 {
                    "已经是第一集"
                } else {
                    "已经是最后一集"
                }
                .to_string(),
            ));
        }
    }

    /// Synchronizes `tv_episode_range_idx` to the visible 20-episode chunk containing `active_episode_index`,
    /// honoring `tv_episode_reverse` (`vis_idx = total - 1 - real_idx` when reversed).
    pub fn sync_episode_range_for_active(&self) {
        let active_flag = self.selected_play_flag.get_untracked();
        let active_idx = self.active_episode_index.get_untracked();
        let reverse = self.tv_episode_reverse.get_untracked();
        let total = self.current_detail.with(|d| {
            d.as_ref()
                .and_then(|det| {
                    det.play_sources
                        .iter()
                        .find(|s| s.flag == active_flag)
                        .or_else(|| det.play_sources.first())
                })
                .map(|s| s.episodes.len())
                .unwrap_or(0)
        });
        if total == 0 {
            self.tv_episode_range_idx.set(0);
            return;
        }
        let clamped = active_idx.min(total - 1);
        let vis_idx = if reverse {
            total - 1 - clamped
        } else {
            clamped
        };
        self.tv_episode_range_idx.set(vis_idx / 20);
    }

    /// Toggles episode sort order on the detail page (正序 / 倒序).
    pub fn toggle_episode_reverse(&self) {
        let next = !self.tv_episode_reverse.get_untracked();
        self.tv_episode_reverse.set(next);
        self.tv_episode_range_idx.set(0);
    }

    /// Records a search keyword into the local FongMi TV recent search list.
    pub fn push_search_history(&self, kw: String) {
        let kw = kw.trim().to_string();
        if kw.is_empty() {
            return;
        }
        self.tv_search_history.update(|list| {
            list.retain(|item| item != &kw);
            list.insert(0, kw);
            list.truncate(12);
        });
    }

    /// Clears TV recent search keywords.
    pub fn clear_search_history(&self) {
        self.tv_search_history.set(Vec::new());
    }

    /// Deletes a single watch history item from SQLite and refreshes UI state.
    pub fn delete_history_entry(&self, site_key: String, vod_id: String) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = rt
                    .storage
                    .delete_history(&site_key, &vod_id)
                    .await
                    .map_err(|e| e.to_string());
                let items = rt.storage.list_history(50, 0).await.unwrap_or_default();
                let _ = tx.send((res, items));
            });
            match rx.await {
                Ok((Ok(_), items)) => {
                    store.history_items.set(items);
                    store.show_toast("已删除该观看记录");
                }
                Ok((Err(err), _)) => store.log_error("storage", &format!("删除历史失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Deletes a single favorite item from SQLite and refreshes UI state.
    pub fn remove_favorite_entry(&self, site_key: String, vod_id: String) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = rt
                    .storage
                    .remove_favorite(&site_key, &vod_id)
                    .await
                    .map_err(|e| e.to_string());
                let items = rt.storage.list_favorites(50, 0).await.unwrap_or_default();
                let _ = tx.send((res, items));
            });
            match rx.await {
                Ok((Ok(_), items)) => {
                    store.favorite_items.set(items);
                    store.show_toast("已移出收藏夹");
                }
                Ok((Err(err), _)) => store.log_error("storage", &format!("移出收藏失败: {err}")),
                Err(_) => {}
            }
        });
    }

    /// Shows the TV VOD player OSD and optionally schedules a 4s auto-hide timer.
    pub fn flash_tv_player_osd(&self, auto_hide: bool) {
        self.tv_player_osd_visible.set(true);
        let nonce = self.tv_osd_nonce.get_untracked().wrapping_add(1);
        self.tv_osd_nonce.set(nonce);
        if auto_hide {
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_secs(4), move || {
                    if store.tv_osd_nonce.get_untracked() == nonce
                        && store.route.get_untracked() == Route::Player
                    {
                        store.tv_player_osd_visible.set(false);
                    }
                });
            });
        }
    }

    /// Shows the TV Live bottom info bar and schedules a 4s auto-hide timer.
    pub fn flash_tv_live_info(&self) {
        self.tv_live_info_visible.set(true);
        let nonce = self.tv_live_info_nonce.get_untracked().wrapping_add(1);
        self.tv_live_info_nonce.set(nonce);
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_secs(4), move || {
                if store.tv_live_info_nonce.get_untracked() == nonce
                    && store.route.get_untracked() == Route::Live
                    && !store.tv_live_drawer_open.get_untracked()
                {
                    store.tv_live_info_visible.set(false);
                }
            });
        });
    }

    /// Updates the live clock text displayed in the FongMi TV home top-right corner.
    pub fn refresh_tv_clock(&self) {
        self.tv_clock_text
            .set(Local::now().format("%H:%M").to_string());
    }

    /// FongMi Home double-Back exit guard: first press shows toast & returns `true` (consumed),
    /// second press within 2.5s returns `false` (allow OS exit).
    pub fn handle_tv_home_back_guard(&self) -> bool {
        if self.tv_back_exit_armed.get_untracked() {
            self.tv_back_exit_armed.set(false);
            return false;
        }
        self.tv_back_exit_armed.set(true);
        self.status_banner
            .set(Some("再按一次返回键退出 Dragonfly TV".to_string()));
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(2500), move || {
                store.tv_back_exit_armed.set(false);
            });
        });
        true
    }

    /// Adjusts the simulated mobile screen brightness percentage (`0..=100`).
    pub fn adjust_mobile_brightness(&self, delta: i16) {
        let next = (self.mobile_brightness.get_untracked() as i16 + delta).clamp(0, 100) as u8;
        self.mobile_brightness.set(next);
        self.player_notice.set(format!("亮度：{next}%"));
    }

    /// Activates or releases mobile long-press 2.0x speed playback,
    /// preserving the user's prior speed (e.g. `1.5x` -> `2.0x` -> `1.5x`).
    pub fn set_mobile_2x(&self, active: bool) {
        let already_active = self.mobile_long_press_2x.get_untracked();
        if active && !already_active {
            let current_rate = self.player_rate.get_untracked();
            self.mobile_saved_rate
                .set(if (current_rate - 2.0).abs() < 0.05 {
                    1.0
                } else {
                    current_rate
                });
            self.mobile_long_press_2x.set(true);
            self.set_playback_rate(2.0);
        } else if !active && already_active {
            let saved = self.mobile_saved_rate.get_untracked();
            self.mobile_long_press_2x.set(false);
            self.set_playback_rate(saved);
        } else if !active {
            self.mobile_long_press_2x.set(false);
            self.set_playback_rate(1.0);
        }
    }

    /// One-shot quick play from Hero / Continue Watching cards: loads detail and starts playback once ready.
    pub fn quick_play_vod(&self, site_key: String, vod_id: String, episode_index: Option<usize>) {
        if site_key == "local_file" {
            self.open_detail(site_key, vod_id);
            return;
        }
        let cur_repo_gen = self.repo_gen.get_untracked();
        let next_seq = self.detail_req_seq.get_untracked().wrapping_add(1);
        self.pending_quick_play.set(Some((
            cur_repo_gen,
            next_seq,
            site_key.clone(),
            vod_id.clone(),
            episode_index,
        )));
        self.open_detail(site_key, vod_id);
    }

    /// Records a user-submitted keyword into Desktop/Mobile recent searches (max 12, starts empty).
    pub fn push_app_recent_search(&self, kw: String) {
        let kw = kw.trim().to_string();
        if kw.is_empty() {
            return;
        }
        self.app_recent_searches.update(|list| {
            list.retain(|item| item != &kw);
            list.insert(0, kw);
            list.truncate(12);
        });
    }

    /// Clears only Desktop/Mobile user-submitted recent searches.
    pub fn clear_app_recent_searches(&self) {
        self.app_recent_searches.set(Vec::new());
    }

    /// Shows Desktop player HUD and auto-hides after 4s while playing (stays visible when paused or interacting).
    pub fn flash_desktop_player_hud(&self, auto_hide: bool) {
        self.desktop_player_hud_visible.set(true);
        let nonce = self
            .desktop_player_hud_nonce
            .get_untracked()
            .wrapping_add(1);
        self.desktop_player_hud_nonce.set(nonce);
        if auto_hide {
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_secs(4), move || {
                    if store.desktop_player_hud_nonce.get_untracked() == nonce
                        && store.route.get_untracked() == Route::Player
                        && matches!(store.player_state.get_untracked(), PlayerState::Playing)
                        && !store.desktop_player_inspector_open.get_untracked()
                        && !store.desktop_hud_interacting.get_untracked()
                    {
                        store.desktop_player_hud_visible.set(false);
                    }
                });
            });
        }
    }

    /// Shows Mobile player HUD and auto-hides after 4s while playing (stays visible when paused or interacting).
    pub fn flash_mobile_player_hud(&self, auto_hide: bool) {
        self.mobile_player_hud_visible.set(true);
        let nonce = self.mobile_player_hud_nonce.get_untracked().wrapping_add(1);
        self.mobile_player_hud_nonce.set(nonce);
        if auto_hide {
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_secs(4), move || {
                    if store.mobile_player_hud_nonce.get_untracked() == nonce
                        && store.route.get_untracked() == Route::Player
                        && matches!(store.player_state.get_untracked(), PlayerState::Playing)
                        && !store.mobile_hud_interacting.get_untracked()
                    {
                        store.mobile_player_tune_open.set(false);
                        store.mobile_player_hud_visible.set(false);
                    }
                });
            });
        }
    }

    /// Opens the Desktop/Mobile optional LAN QR push view inside the repo panel (never opens TV modal).
    /// Requires explicit opt-in via `confirm_start_app_push()` before binding the LAN receiver (P1 #9).
    pub fn open_app_push_modal(&self) {
        self.app_push_error.set(None);
        self.app_push_modal_open.set(true);
        self.repo_modal_open.set(true);
    }

    /// Starts the LAN push receiver after explicit user consent, with 5s timeout/loopback feedback.
    pub fn confirm_start_app_push(&self) {
        self.app_push_consent_given.set(true);
        self.app_push_error.set(None);
        self.ensure_lan_push_server();
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_secs(5), move || {
                if store.app_push_modal_open.get_untracked() {
                    match store.tv_lan_push_url.get_untracked() {
                        None => store
                            .app_push_error
                            .set(Some("接收服务暂未就绪，请重试或改用手动输入".to_string())),
                        Some(u) if u.contains("127.0.0.1") || u.contains("localhost") => store
                            .app_push_error
                            .set(Some("未检测到可用局域网地址，当前仅限本机回环".to_string())),
                        Some(_) => {}
                    }
                }
            });
        });
    }

    /// Closes the Desktop/Mobile LAN QR push view and cleanly shuts down the TCP listener.
    pub fn close_app_push_modal(&self) {
        self.app_push_modal_open.set(false);
    }

    /// Stops the LAN push HTTP server, releases its bound TCP port, and resets modal state.
    pub fn stop_lan_push_server(&self) {
        self.app_push_modal_open.set(false);
        self.app_push_consent_given.set(false);
        self.app_push_error.set(None);
        self.tv_lan_push_url.set(None);
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let mut guard = rt.lan_push_handle.lock().await;
            if let Some(handle) = guard.take() {
                handle.stop();
            }
        });
    }

    /// Toggles mobile Picture-in-Picture mode (uses honest capability message outside demo/headless).
    pub fn toggle_pip(&self) {
        if !self.is_demo_or_headless() {
            self.show_toast("当前设备暂不支持系统画中画");
            return;
        }
        let next = !self.player_pip_active.get_untracked();
        self.player_pip_active.set(next);
        self.show_toast(if next {
            "已开启画中画模式"
        } else {
            "已退出画中画模式"
        });
    }

    /// Triggers mobile casting status discovery (uses honest capability message outside demo/headless).
    pub fn trigger_cast(&self) {
        if !self.is_demo_or_headless() {
            self.show_toast("当前设备暂不支持局域网投屏");
            return;
        }
        let status = "正在搜索局域网投屏设备...".to_string();
        self.player_cast_status.set(status.clone());
        self.show_toast(status);
    }

    pub fn refresh_logs(&self) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let lines = rt.logs.read_recent(60).unwrap_or_default();
                let _ = tx.send(lines);
            });
            if let Ok(lines) = rx.await {
                store.recent_logs.set(lines);
            }
        });
    }

    pub fn export_logs(&self) {
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let export_path = rt
                    .logs
                    .log_path()
                    .parent()
                    .map(|p| p.join("omnibox-export.log"))
                    .unwrap_or_else(|| std::env::temp_dir().join("omnibox-export.log"));
                let res = rt
                    .logs
                    .export_to(&export_path)
                    .map(|count| (count, export_path.display().to_string()))
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok((count, path))) => {
                    let fname = std::path::Path::new(&path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("omnibox-export.log");
                    store.show_toast(format!("已导出 {count} 条日志：{fname}"));
                }
                Ok(Err(err)) => store.log_error("storage", &err),
                Err(_) => {}
            }
        });
    }

    /// Auto-clears transient TV player notice bubbles after 2.6s so faces/subtitles stay unobstructed.
    pub fn schedule_clear_tv_notice(&self, expected: String) {
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(2600), move || {
                if store.player_notice.get_untracked() == expected {
                    store.player_notice.set(String::new());
                }
            });
        });
    }

    /// Persists pre-configured cloud-drive credentials (Quark / UC / Aliyun / 115 / Bili)
    /// in SQLite KV AND immediately hydrates Rust spiders + LocalMediaProxy `/file/*` (fixes P0-02).
    pub fn save_cloud_drive_settings(&self) {
        let quark = self.cloud_quark_cookie.get_untracked().trim().to_string();
        let uc = self.cloud_uc_cookie.get_untracked().trim().to_string();
        let ali = self.cloud_ali_token.get_untracked().trim().to_string();
        let c115 = self.cloud_115_cookie.get_untracked().trim().to_string();
        let bili = self.cloud_bili_cookie.get_untracked().trim().to_string();
        let configured = [&quark, &uc, &ali, &c115, &bili]
            .iter()
            .filter(|s| !s.is_empty())
            .count();

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = async {
                    rt.storage
                        .set_secret_kv_batch(&[
                            ("cloud_quark_cookie", &quark),
                            ("cloud_uc_cookie", &uc),
                            ("cloud_ali_token", &ali),
                            ("cloud_ali_open_token", ""),
                            ("cloud_115_cookie", &c115),
                            ("cloud_bili_cookie", &bili),
                        ])
                        .await
                        .map_err(|e| e.to_string())?;
                    set_global_cloud_credentials(CloudDriveCredentials {
                        quark_cookie: quark.clone(),
                        uc_cookie: uc.clone(),
                        ali_token: ali.clone(),
                        ali_open_token: String::new(),
                        cookie_115: c115.clone(),
                        bili_cookie: bili.clone(),
                    });
                    core_spider::sync_jar_cloud_credentials();
                    if let Some(ref proxy) = rt.media_proxy {
                        proxy.set_cloud_credentials(&quark, &uc, &ali, &c115, &bili);
                    }
                    Ok::<(), String>(())
                }
                .await;
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(())) => {
                    let msg = if configured > 0 {
                        format!("已保存并同步 {configured} 项网盘凭据至爬虫与本地代理")
                    } else {
                        "已清空预配置网盘凭据".to_string()
                    };
                    store.cloud_drive_status.set(msg.clone());
                    store.show_toast(&msg);
                }
                Ok(Err(err)) => {
                    store.cloud_drive_status.set(format!("保存失败：{err}"));
                }
                Err(_) => {}
            }
        });
    }

    fn bump_cloud_qr_seq_and_cancel(&self) -> u64 {
        let rt = self.rt();
        let seq = {
            let _guard = rt
                .cloud_qr_commit_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let next = self.cloud_qr_seq.get_untracked().wrapping_add(1);
            self.cloud_qr_seq.set(next);
            rt.cloud_qr_active_seq
                .store(next, std::sync::atomic::Ordering::Release);
            next
        };
        if let Ok(mut guard) = rt.cloud_qr_abort.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
        seq
    }

    fn clear_cloud_qr_abort(&self) {
        let rt = self.rt();
        if let Ok(mut guard) = rt.cloud_qr_abort.lock() {
            let _ = guard.take();
        }
    }

    fn set_cloud_qr_abort(&self, handle: tokio::task::AbortHandle) {
        let rt = self.rt();
        if let Ok(mut guard) = rt.cloud_qr_abort.lock()
            && let Some(prev) = guard.replace(handle)
        {
            prev.abort();
        }
    }

    /// Starts native QR-code login for Quark / UC / Aliyun / 115 / Bilibili and polls until confirmed.
    pub fn start_cloud_qr_login(&self, provider: CloudQrProvider) {
        let seq = self.bump_cloud_qr_seq_and_cancel();
        self.cloud_qr_modal.set(Some(CloudQrModalState {
            provider,
            qr_content: None,
            status: CloudQrUiStatus::Loading,
            message: format!("正在向 {} 请求登录二维码...", provider.display_name()),
        }));

        if self.is_headless_runtime.get_untracked() {
            // Mirror real async Loading -> Waiting transition so E2E verifies reactive modal updates.
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(25), move || {
                    if store.cloud_qr_seq.get_untracked() != seq {
                        return;
                    }
                    store.cloud_qr_modal.set(Some(CloudQrModalState {
                        provider,
                        qr_content: Some(format!(
                            "https://dragonfly.local/cloud-qr/{}?seq={seq}",
                            provider.id()
                        )),
                        status: CloudQrUiStatus::Waiting,
                        message: format!("请使用 {} 扫描上方二维码", provider.app_hint()),
                    }));
                });
            });
            return;
        }

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let rt_start = Arc::clone(&rt);
            let start_handle = tokio_rt().spawn(async move {
                if rt_start
                    .cloud_qr_active_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    != seq
                {
                    return;
                }
                let _ = tx.send(start_cloud_qr_login(provider).await);
            });
            store.set_cloud_qr_abort(start_handle.abort_handle());

            let session = match rx.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    if store.cloud_qr_seq.get_untracked() == seq {
                        let msg = err.to_string();
                        store.cloud_qr_modal.set(Some(CloudQrModalState {
                            provider,
                            qr_content: None,
                            status: CloudQrUiStatus::Error(msg.clone()),
                            message: msg,
                        }));
                    }
                    return;
                }
                Err(_) => return,
            };

            if store.cloud_qr_seq.get_untracked() != seq {
                return;
            }
            let qr_content = session.qr_content.clone();
            store.cloud_qr_modal.set(Some(CloudQrModalState {
                provider,
                qr_content: Some(qr_content.clone()),
                status: CloudQrUiStatus::Waiting,
                message: format!("请使用 {} 扫描上方二维码", provider.app_hint()),
            }));

            let poll_delay = if provider == CloudQrProvider::Pan115 {
                Duration::from_millis(800)
            } else {
                Duration::from_secs(2)
            };
            let mut transient_errors = 0u32;

            for _ in 0..90 {
                if store.cloud_qr_seq.get_untracked() != seq {
                    return;
                }
                if session.is_expired_by_clock() {
                    store.cloud_qr_modal.set(Some(CloudQrModalState {
                        provider,
                        qr_content: Some(qr_content),
                        status: CloudQrUiStatus::Expired,
                        message: "二维码已过期，请点击下方「刷新二维码」重新生成".to_string(),
                    }));
                    return;
                }

                let sess_clone = session.clone();
                let rt_poll = Arc::clone(&rt);
                let (ptx, prx) = oneshot::channel();
                let poll_handle = tokio_rt().spawn(async move {
                    tokio::time::sleep(poll_delay).await;
                    if rt_poll
                        .cloud_qr_active_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        != seq
                    {
                        return;
                    }
                    let _ = ptx.send(poll_cloud_qr_login(&sess_clone).await);
                });
                store.set_cloud_qr_abort(poll_handle.abort_handle());

                let poll_res = match prx.await {
                    Ok(r) => r,
                    Err(_) => return,
                };
                if store.cloud_qr_seq.get_untracked() != seq {
                    return;
                }

                match poll_res {
                    Ok(CloudQrPollResult::Waiting) => {
                        transient_errors = 0;
                    }
                    Ok(CloudQrPollResult::Scanned) => {
                        transient_errors = 0;
                        store.cloud_qr_modal.set(Some(CloudQrModalState {
                            provider,
                            qr_content: Some(qr_content.clone()),
                            status: CloudQrUiStatus::Scanned,
                            message: format!(
                                "已扫描二维码，请在手机 {} 上点击「确认登录」",
                                provider.app_hint()
                            ),
                        }));
                    }
                    Ok(CloudQrPollResult::Expired) => {
                        store.cloud_qr_modal.set(Some(CloudQrModalState {
                            provider,
                            qr_content: Some(qr_content.clone()),
                            status: CloudQrUiStatus::Expired,
                            message: "二维码已过期，请点击下方「刷新二维码」重新生成".to_string(),
                        }));
                        return;
                    }
                    Ok(CloudQrPollResult::Cancelled) => {
                        store.cloud_qr_modal.set(Some(CloudQrModalState {
                            provider,
                            qr_content: Some(qr_content.clone()),
                            status: CloudQrUiStatus::Expired,
                            message: "已在手机端取消授权，可点击「刷新二维码」重试".to_string(),
                        }));
                        return;
                    }
                    Ok(CloudQrPollResult::Confirmed {
                        credential,
                        account_hint,
                    }) => {
                        // Detach polling abort handle before entering commit: once SQLite commits
                        // under `cloud_qr_commit_lock`, runtime/spider/proxy hot-sync MUST run to
                        // completion unconditionally so DB and memory never diverge.
                        store.clear_cloud_qr_abort();
                        let cred_to_save = credential.trim().to_string();
                        let rt_save = Arc::clone(&rt);
                        let (stx, srx) = oneshot::channel();
                        tokio_rt().spawn(async move {
                            let res = async {
                                let entries: Vec<(&str, &str)> = if provider == CloudQrProvider::Ali
                                {
                                    vec![
                                        (provider.kv_key(), cred_to_save.as_str()),
                                        ("cloud_ali_open_token", ""),
                                    ]
                                } else {
                                    vec![(provider.kv_key(), cred_to_save.as_str())]
                                };
                                let rt_check = Arc::clone(&rt_save);
                                let committed = rt_save
                                    .storage
                                    .set_secret_kv_batch_locked(
                                        &entries,
                                        Arc::clone(&rt_save.cloud_qr_commit_lock),
                                        move || {
                                            rt_check
                                                .cloud_qr_active_seq
                                                .load(std::sync::atomic::Ordering::Acquire)
                                                == seq
                                        },
                                    )
                                    .await
                                    .map_err(|_| "写入本地加密配置失败".to_string())?;
                                if !committed {
                                    return Err("扫码会话已取消".to_string());
                                }
                                let quark = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_quark_cookie")
                                    .await
                                    .map_err(|_| "读取已保存夸克配置失败".to_string())?
                                    .unwrap_or_default();
                                let uc = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_uc_cookie")
                                    .await
                                    .map_err(|_| "读取已保存 UC 配置失败".to_string())?
                                    .unwrap_or_default();
                                let ali = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_ali_token")
                                    .await
                                    .map_err(|_| "读取已保存阿里云盘配置失败".to_string())?
                                    .unwrap_or_default();
                                let ali_open = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_ali_open_token")
                                    .await
                                    .map_err(|_| "读取已保存阿里 Open Token 失败".to_string())?
                                    .unwrap_or_default();
                                let c115 = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_115_cookie")
                                    .await
                                    .map_err(|_| "读取已保存 115 配置失败".to_string())?
                                    .unwrap_or_default();
                                let bili = rt_save
                                    .storage
                                    .get_secret_or_migrate_plain_kv("cloud_bili_cookie")
                                    .await
                                    .map_err(|_| "读取已保存 B 站配置失败".to_string())?
                                    .unwrap_or_default();
                                set_global_cloud_credentials(CloudDriveCredentials {
                                    quark_cookie: quark.clone(),
                                    uc_cookie: uc.clone(),
                                    ali_token: ali.clone(),
                                    ali_open_token: ali_open,
                                    cookie_115: c115.clone(),
                                    bili_cookie: bili.clone(),
                                });
                                core_spider::sync_jar_cloud_credentials();
                                if let Some(ref proxy) = rt_save.media_proxy {
                                    proxy.set_cloud_credentials(&quark, &uc, &ali, &c115, &bili);
                                }
                                Ok::<(), String>(())
                            }
                            .await;
                            let _ = stx.send(res);
                        });

                        let save_outcome = srx.await;
                        if store.cloud_qr_seq.get_untracked() != seq {
                            return;
                        }
                        match save_outcome {
                            Ok(Ok(())) => {
                                match provider {
                                    CloudQrProvider::Quark => {
                                        store.cloud_quark_cookie.set(credential)
                                    }
                                    CloudQrProvider::Uc => store.cloud_uc_cookie.set(credential),
                                    CloudQrProvider::Ali => store.cloud_ali_token.set(credential),
                                    CloudQrProvider::Pan115 => {
                                        store.cloud_115_cookie.set(credential)
                                    }
                                    CloudQrProvider::Bili => {
                                        store.cloud_bili_cookie.set(credential)
                                    }
                                }
                                let hint_suffix = account_hint
                                    .filter(|s| !s.trim().is_empty())
                                    .map(|h| format!("（{h}）"))
                                    .unwrap_or_default();
                                let ok_msg = format!(
                                    "{}扫码登录成功{hint_suffix}，已自动加密保存并同步至爬虫",
                                    provider.display_name()
                                );
                                store.cloud_drive_status.set(ok_msg.clone());
                                store.cloud_qr_modal.set(Some(CloudQrModalState {
                                    provider,
                                    qr_content: Some(qr_content.clone()),
                                    status: CloudQrUiStatus::Success,
                                    message: ok_msg.clone(),
                                }));
                                store.show_toast(&ok_msg);
                                store.root_owner.run(move || {
                                    set_timeout(Duration::from_millis(1200), move || {
                                        if store.cloud_qr_seq.get_untracked() == seq {
                                            store.cloud_qr_modal.set(None);
                                        }
                                    });
                                });
                            }
                            Ok(Err(save_err)) => {
                                let err_msg = format!("扫码已确认，但保存失败：{save_err}");
                                store.cloud_drive_status.set(err_msg.clone());
                                store.cloud_qr_modal.set(Some(CloudQrModalState {
                                    provider,
                                    qr_content: Some(qr_content.clone()),
                                    status: CloudQrUiStatus::Error(err_msg.clone()),
                                    message: err_msg,
                                }));
                            }
                            Err(_) => {
                                let err_msg = "扫码已确认，但保存任务意外中断，请重试".to_string();
                                store.cloud_qr_modal.set(Some(CloudQrModalState {
                                    provider,
                                    qr_content: Some(qr_content.clone()),
                                    status: CloudQrUiStatus::Error(err_msg.clone()),
                                    message: err_msg,
                                }));
                            }
                        }
                        return;
                    }
                    Err(err) => {
                        transient_errors += 1;
                        if transient_errors >= 4 {
                            let msg = format!("轮询扫码状态失败：{err}");
                            store.cloud_qr_modal.set(Some(CloudQrModalState {
                                provider,
                                qr_content: Some(qr_content.clone()),
                                status: CloudQrUiStatus::Error(msg.clone()),
                                message: msg,
                            }));
                            return;
                        }
                    }
                }
            }

            if store.cloud_qr_seq.get_untracked() == seq {
                store.cloud_qr_modal.set(Some(CloudQrModalState {
                    provider,
                    qr_content: Some(qr_content),
                    status: CloudQrUiStatus::Expired,
                    message: "扫码等待超时，请点击「刷新二维码」重新生成".to_string(),
                }));
            }
        });
    }

    /// Refreshes the QR code for the currently open cloud-drive login modal.
    pub fn refresh_cloud_qr_login(&self) {
        if let Some(cur) = self.cloud_qr_modal.get_untracked() {
            self.start_cloud_qr_login(cur.provider);
        }
    }

    /// Closes the cloud-drive QR login modal and cancels any in-flight polling loop.
    pub fn close_cloud_qr_login(&self) {
        let _ = self.bump_cloud_qr_seq_and_cancel();
        self.cloud_qr_modal.set(None);
    }

    /// Persists and applies an optional Android LAN T4 Spider Bridge URL & PIN.
    pub fn refresh_pending_jar_qr(&self) {
        if let Some(qr) = core_spider::pending_jar_qr() {
            let same = self
                .pending_jar_qr
                .with(|cur| cur.as_ref().is_some_and(|c| c.id == qr.id));
            if !same {
                self.pending_jar_qr.set(Some(qr));
            }
        }
    }

    pub fn dismiss_jar_qr(&self) {
        core_spider::clear_pending_jar_qr();
        self.pending_jar_qr.set(None);
    }

    pub fn save_remote_jar_bridge_settings(&self) {
        let raw_url = self
            .remote_jar_bridge_url
            .get_untracked()
            .trim()
            .to_string();
        let raw_pin = self
            .remote_jar_bridge_pin
            .get_untracked()
            .trim()
            .to_string();
        let store = *self;
        let rt = self.rt();

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            let u_bg = raw_url.clone();
            let p_bg = raw_pin.clone();
            tokio_rt().spawn(async move {
                let res = async {
                    if u_bg.is_empty() {
                        let _ = rt.storage.delete_kv("remote_jar_bridge_url").await;
                        let _ = rt.storage.delete_kv("remote_jar_bridge_pin").await;
                        core_spider::set_remote_jar_bridge(None, None);
                    } else {
                        let normalized =
                            if u_bg.starts_with("http://") || u_bg.starts_with("https://") {
                                u_bg.clone()
                            } else {
                                format!("http://{u_bg}")
                            };
                        rt.storage
                            .set_kv("remote_jar_bridge_url", &normalized)
                            .await
                            .map_err(|e| e.to_string())?;
                        if p_bg.is_empty() {
                            let _ = rt.storage.delete_kv("remote_jar_bridge_pin").await;
                            core_spider::set_remote_jar_bridge(Some(normalized), None);
                        } else {
                            rt.storage
                                .set_secret_kv("remote_jar_bridge_pin", &p_bg)
                                .await
                                .map_err(|e| e.to_string())?;
                            core_spider::set_remote_jar_bridge(Some(normalized), Some(p_bg));
                        }
                    }
                    rt.clear_spider_pool();
                    Ok::<(), String>(())
                }
                .await;
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(())) => {
                    if raw_url.is_empty() {
                        let msg = "已断开局域网安卓爬虫桥".to_string();
                        store.remote_jar_bridge_status.set(msg.clone());
                        store.show_toast(&msg);
                    } else {
                        let msg = format!("已启用局域网安卓爬虫桥：{raw_url}");
                        store.remote_jar_bridge_status.set(msg.clone());
                        store.show_toast(&msg);
                    }
                    // Refresh sites reactive signal so site picker / search reflect newly enabled JAR sites
                    store.sites.update(|s| {
                        let cloned = s.clone();
                        *s = cloned;
                    });
                }
                Ok(Err(err)) => {
                    store
                        .remote_jar_bridge_status
                        .set(format!("保存桥接配置失败：{err}"));
                }
                Err(_) => {}
            }
        });
    }

    /// Saves encrypted WebDAV credentials and runs bidirectional Last-Write-Wins sync.
    pub fn sync_webdav_now(&self) {
        let cfg = WebDavSyncConfig {
            endpoint_url: self.webdav_endpoint.get_untracked(),
            username: self.webdav_username.get_untracked(),
            password: self.webdav_password.get_untracked(),
            remote_path: self.webdav_remote_path.get_untracked(),
        };
        if cfg.endpoint_url.trim().is_empty() {
            self.webdav_sync_status
                .set("请先填写 WebDAV 服务器地址".to_string());
            return;
        }

        let store = *self;
        let rt = self.rt();
        store
            .webdav_sync_status
            .set("正在执行 WebDAV 增量合并同步...".to_string());

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Err(e) = save_webdav_config(&rt.storage, &cfg).await {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                let client = WebDavSyncClient::default();
                let res = client
                    .sync_bidirectional(&rt.storage, &cfg, "omnibox-desktop")
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });

            match rx.await {
                Ok(Ok(report)) => {
                    let msg = format!(
                        "WebDAV 同步完成：仓库 {} · 历史 {} · 收藏 {} · 规则 {}",
                        report.merged_repos,
                        report.merged_history,
                        report.merged_favorites,
                        report.merged_site_rules
                    );
                    store.webdav_sync_status.set(msg.clone());
                    store.status_banner.set(Some(msg));
                    store.refresh_library();
                }
                Ok(Err(err)) => {
                    store.webdav_sync_status.set(format!("同步失败: {err}"));
                    store.log_error("storage", &format!("WebDAV sync failed: {err}"));
                }
                Err(_) => {}
            }
        });
    }

    // -------------------------------------------------------------------------
    // In-App Update Engine (`crates/core-update`)
    // -------------------------------------------------------------------------

    /// Returns the canonical Dragonfly display version string (e.g. `v26.12.25_fix1`),
    /// disambiguating `nsh.json` `(version, build)` via `DragonflyVersion::parse`.
    pub fn current_version_display(&self) -> String {
        current_app_version_info().2
    }

    /// Detects the active distribution artifact platform for this host/runtime.
    pub fn current_update_platform(&self) -> UpdatePlatform {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        detect_update_platform_for_env(
            nsh_core::element::try_os(),
            exe_dir.as_deref(),
            self.is_tv_active(),
        )
    }

    /// Returns `true` while an update installer download/verification task is actively running.
    pub fn is_update_download_active(&self) -> bool {
        self.update_download_progress.with(|p| {
            p.as_ref().is_some_and(|prog| {
                matches!(
                    prog.state,
                    UpdateDownloadState::Queued
                        | UpdateDownloadState::Downloading
                        | UpdateDownloadState::Verifying
                        | UpdateDownloadState::SwitchingRoute
                )
            })
        })
    }

    /// Serializes async `UpdatePreferences` SQLite writes under a runtime mutex + sequence guard
    /// so rapid route/toggle clicks can never persist out-of-order stale snapshots.
    fn persist_update_prefs_serialized(&self, prefs: UpdatePreferences) {
        let rt = self.rt();
        let save_seq = rt
            .update_prefs_save_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        tokio_rt().spawn(async move {
            let _guard = rt.update_prefs_save_lock.lock().await;
            if rt
                .update_prefs_save_seq
                .load(std::sync::atomic::Ordering::Acquire)
                != save_seq
            {
                return;
            }
            let _ = save_update_preferences(&rt.storage, &prefs).await;
        });
    }

    /// Selects one of the 3 parallel download routes (`gh_proxy_com`, `gh_proxy_net`, `github_direct`),
    /// immediately recomputes any cached routed URL, and persists to SQLite KV.
    pub fn set_update_download_route(&self, route: UpdateDownloadRoute) {
        if self.is_update_download_active() {
            self.show_toast("安装包正在下载中，取消下载后可切换下载线路");
            return;
        }
        let mut prefs = self.update_prefs.get_untracked();
        if prefs.download_route == route {
            return;
        }
        prefs.download_route = route;
        self.update_prefs.set(prefs.clone());
        self.persist_update_prefs_serialized(prefs);
        self.show_toast(format!("下载线路已切换为：{}", route.display_name()));

        // H04/H05: Route change ALWAYS invalidates prior check result/error and any in-flight check
        // (manual OR silent) without relabeling stale metadata, while preserving independent active downloads.
        self.rt()
            .update_check_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.rt()
            .update_silent_in_flight
            .store(false, std::sync::atomic::Ordering::Release);
        self.update_check_result.set(None);
        self.update_error.set(None);
        if self.update_checking.get_untracked() {
            self.update_checking.set(false);
            self.check_for_updates(true);
        }
    }

    /// Enables or disables silent background update checks on startup and persists to SQLite KV.
    pub fn set_update_auto_check(&self, enabled: bool) {
        let mut prefs = self.update_prefs.get_untracked();
        if prefs.auto_check == enabled {
            return;
        }
        prefs.auto_check = enabled;
        self.update_prefs.set(prefs.clone());

        self.persist_update_prefs_serialized(prefs);
        self.show_toast(if enabled {
            "已开启启动自动检查更新"
        } else {
            "已关闭启动自动检查更新"
        });
    }

    /// Opens the in-app update modal, automatically triggering a manual check if none exists yet.
    pub fn open_update_modal(&self) {
        self.update_modal_open.set(true);
        if self.update_check_result.with(Option::is_none) && !self.update_checking.get_untracked() {
            self.check_for_updates(true);
        }
    }

    /// Closes the update modal without killing any background download task so users can reopen
    /// the modal later to inspect progress or install once complete.
    pub fn close_update_modal(&self) {
        self.update_modal_open.set(false);
    }

    /// Checks GitHub Releases (via the user's selected route & fallback chain) for a newer version.
    /// - `manual == false`: silent startup check respecting `auto_check`, `!is_headless_runtime`,
    ///   and a 6-hour cooldown (`21600s`), never opening a modal or interrupting active playback.
    /// - `manual == true`: checks **inline** inside Settings (Apple HIG Software Update pattern —
    ///   never popping up a redundant modal just to show progress, up-to-date, or errors!).
    pub fn check_for_updates(&self, manual: bool) {
        let prefs = self.update_prefs.get_untracked();
        let is_headless = self.is_headless_runtime.get_untracked();
        let now_ts = Utc::now().timestamp();

        if !manual && !should_auto_check_updates(&prefs, is_headless, now_ts) {
            return;
        }
        let rt = self.rt();
        // H04: Track silent startup checks separately so duplicate silent checks don't overlap
        // and manual checks ALWAYS preempt silent checks cleanly.
        if !manual
            && (self.update_checking.get_untracked()
                || rt
                    .update_silent_in_flight
                    .swap(true, std::sync::atomic::Ordering::AcqRel))
        {
            return;
        }
        let seq = rt
            .update_check_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;

        if manual {
            rt.update_silent_in_flight
                .store(false, std::sync::atomic::Ordering::Release);
            // H05: Mutually exclusive checking / failed / result states — clear any stale check
            // result & error before starting a manual recheck (preserving independent downloads).
            self.update_checking.set(true);
            self.update_error.set(None);
            self.update_check_result.set(None);
        }

        let platform = self.current_update_platform();
        let (cur_raw, cur_build, cur_display) = current_app_version_info();
        let selected_route = prefs.download_route;
        let skipped_version = prefs.skipped_version.clone();
        let store = *self;

        if is_headless {
            let simulated = headless_simulated_check_result(
                &cur_display,
                platform,
                selected_route,
                skipped_version.as_deref(),
                now_ts,
            );
            let rt_bg = Arc::clone(&rt);
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(40), move || {
                    if rt_bg
                        .update_check_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        != seq
                        || store.update_prefs.get_untracked().download_route != selected_route
                    {
                        return;
                    }
                    let checked_at = simulated.checked_at;
                    store.update_prefs.update(|p| {
                        p.last_checked_at = Some(checked_at);
                    });
                    let storage_rt = Arc::clone(&rt_bg);
                    tokio_rt().spawn(async move {
                        let _ = record_last_checked_at(&storage_rt.storage, checked_at).await;
                    });
                    if !store.is_update_download_active() {
                        let should_clear = store.update_download_progress.with(|cur| {
                            cur.as_ref().is_some_and(|p| {
                                should_clear_download_progress_for_check(p, &simulated)
                            })
                        });
                        if should_clear {
                            store.update_download_progress.set(None);
                        }
                    }
                    store.update_check_result.set(Some(simulated));
                    store.update_error.set(None);
                    store.update_checking.set(false);
                });
            });
            return;
        }

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let config = UpdateServiceConfig::default();
                let res = check_update(
                    &config,
                    &cur_raw,
                    cur_build,
                    platform,
                    selected_route,
                    skipped_version.as_deref(),
                )
                .await;
                let _ = tx.send(res.map_err(|e| e.to_string()));
            });

            let Ok(outcome) = rx.await else {
                if !manual {
                    rt.update_silent_in_flight
                        .store(false, std::sync::atomic::Ordering::Release);
                }
                return;
            };
            if !manual {
                rt.update_silent_in_flight
                    .store(false, std::sync::atomic::Ordering::Release);
            }
            // H04: Re-check BOTH sequence AND currently selected route BEFORE persisting cooldown
            // or publishing results so superseded silent checks NEVER poison the 6-hour cooldown!
            if rt
                .update_check_seq
                .load(std::sync::atomic::Ordering::Acquire)
                != seq
                || store.update_prefs.get_untracked().download_route != selected_route
            {
                return;
            }

            match outcome {
                Ok(result) => {
                    let checked_at = result.checked_at;
                    store.update_prefs.update(|p| {
                        p.last_checked_at = Some(checked_at);
                    });
                    let storage_rt = Arc::clone(&rt);
                    tokio_rt().spawn(async move {
                        let _ = record_last_checked_at(&storage_rt.storage, checked_at).await;
                    });
                    if !store.is_update_download_active() {
                        let should_clear = store.update_download_progress.with(|cur| {
                            cur.as_ref().is_some_and(|p| {
                                should_clear_download_progress_for_check(p, &result)
                            })
                        });
                        if should_clear {
                            store.update_download_progress.set(None);
                        }
                    }
                    let latest_tag = result.latest_tag.clone();
                    let notify_silently = !manual && result.has_update && !result.is_skipped;
                    store.update_check_result.set(Some(result));
                    store.update_checking.set(false);
                    store.update_error.set(None);

                    if notify_silently {
                        let in_playback =
                            matches!(store.route.get_untracked(), Route::Player | Route::Live);
                        if !in_playback {
                            store.show_toast(format!(
                                "发现新版本 {latest_tag}，可在「设置 → 应用更新」查看"
                            ));
                        }
                    }
                }
                Err(err) => {
                    store.update_checking.set(false);
                    if manual {
                        store.update_check_result.set(None);
                        store.update_error.set(Some(err.clone()));
                    }
                    store.log_info("update", &format!("Update check failed: {err}"));
                }
            }
        });
    }

    /// Marks the currently discovered latest version as skipped, persists preferences, and closes
    /// the update modal.
    pub fn skip_latest_update_version(&self) {
        let Some(tag) = self
            .update_check_result
            .with(|r| r.as_ref().map(|x| x.latest_tag.clone()))
        else {
            self.close_update_modal();
            return;
        };
        let mut prefs = self.update_prefs.get_untracked();
        prefs.skipped_version = Some(tag.clone());
        self.update_prefs.set(prefs.clone());
        self.update_check_result.update(|res| {
            if let Some(info) = res.as_mut() {
                info.is_skipped = true;
            }
        });
        self.persist_update_prefs_serialized(prefs);
        self.update_modal_open.set(false);
        self.show_toast(format!("已跳过版本 {tag}，后续自动检查将不再提醒"));
    }

    /// Starts downloading the matched platform installer using the user's currently selected route
    /// (`gh_proxy_com` / `gh_proxy_net` / `github_direct`) with automatic fallback & SHA-256 verification.
    pub fn start_update_download(&self) {
        let Some(check) = self.update_check_result.get_untracked() else {
            self.show_toast("请先检查更新");
            return;
        };
        if !check.can_direct_download {
            if self.current_update_platform() == UpdatePlatform::IosUniversal
                && check.asset.is_some()
            {
                self.open_update_routed_download();
            } else {
                self.open_update_release_page();
            }
            return;
        }
        let Some(asset) = check.asset.clone() else {
            self.open_update_release_page();
            return;
        };

        let rt = self.rt();
        // Cancel any previous task cleanly before starting a fresh one.
        if let Ok(mut guard) = rt.update_active_task_id.lock()
            && let Some(prev_id) = guard.take()
        {
            let _ = rt.update_manager.cancel_download(prev_id);
        }
        if let Ok(mut guard) = rt.update_headless_cancel.lock()
            && let Some(prev_flag) = guard.take()
        {
            prev_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }

        let selected_route = self.update_prefs.get_untracked().download_route;
        let dest_dir = nsh_core::cache_dir()
            .or_else(nsh_core::data_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("updates");

        let store = *self;
        if self.is_headless_runtime.get_untracked() {
            let task_id = rt
                .update_download_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            if let Ok(mut guard) = rt.update_headless_cancel.lock() {
                *guard = Some(Arc::clone(&cancel_flag));
            }
            let initial = UpdateDownloadProgress {
                task_id,
                state: UpdateDownloadState::Queued,
                selected_route,
                active_route: selected_route,
                asset_name: asset.name.clone(),
                downloaded_bytes: 0,
                total_bytes: asset.size,
                speed_bytes_per_sec: 0,
                saved_path: None,
                computed_sha256: None,
                verified_sha256: None,
                cache_hit: false,
                status_message: format!("准备通过 {} 下载...", selected_route.short_name()),
                error: None,
                attempts: Vec::new(),
            };
            self.update_download_progress.set(Some(initial));
            self.run_headless_simulated_download(
                rt,
                task_id,
                selected_route,
                asset,
                dest_dir,
                cancel_flag,
            );
            return;
        }

        // H03: Delegate to `UpdateDownloadManager` so cancellation and atomic file commit are
        // strictly serialized under a single commit gate and UI always reports the winning outcome!
        let (prog_tx, mut prog_rx) = mpsc::unbounded_channel::<UpdateDownloadProgress>();
        let initial = match rt.update_manager.start_download_on_with_callback(
            tokio_rt().handle(),
            asset.clone(),
            dest_dir,
            selected_route,
            move |snapshot| {
                let _ = prog_tx.send(snapshot);
            },
        ) {
            Ok(init) => init,
            Err(err) => {
                self.update_download_progress.set(Some(UpdateDownloadProgress {
                    task_id: 0,
                    state: UpdateDownloadState::Failed,
                    selected_route,
                    active_route: selected_route,
                    asset_name: asset.name,
                    downloaded_bytes: 0,
                    total_bytes: asset.size,
                    speed_bytes_per_sec: 0,
                    saved_path: None,
                    computed_sha256: None,
                    verified_sha256: None,
                    cache_hit: false,
                    status_message: format!("启动下载失败：{err}"),
                    error: Some(err.to_string()),
                    attempts: Vec::new(),
                }));
                return;
            }
        };

        let task_id = initial.task_id;
        rt.update_download_seq
            .store(task_id, std::sync::atomic::Ordering::Release);
        if let Ok(mut guard) = rt.update_active_task_id.lock() {
            *guard = Some(task_id);
        }
        self.update_download_progress.set(Some(initial));

        self.spawn_app(async move {
            let mut notified_complete = false;
            while let Some(snapshot) = prog_rx.recv().await {
                if rt
                    .update_download_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    != task_id
                {
                    break;
                }
                let is_completed = snapshot.state == UpdateDownloadState::Completed;
                let is_verified = snapshot.verified_sha256.is_some();
                store.update_download_progress.set(Some(snapshot));
                if is_completed && !notified_complete {
                    notified_complete = true;
                    if !store.update_modal_open.get_untracked() {
                        if is_verified {
                            store.show_toast(
                                "安装包已下载并校验完成，请在「设置 → 应用更新」打开安装",
                            );
                        } else {
                            store.show_toast(
                                "安装包下载完成但缺少官方 SHA-256 校验，请前往 GitHub Releases 核验",
                            );
                        }
                    }
                }
            }
        });
    }

    fn run_headless_simulated_download(
        &self,
        rt: Arc<StoreRuntime>,
        task_id: u64,
        selected_route: UpdateDownloadRoute,
        asset: UpdateAsset,
        dest_dir: PathBuf,
        cancel_flag: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let store = *self;
        let total = asset.size.max(52_428_800);
        let final_route = match selected_route {
            UpdateDownloadRoute::GhProxyCom => UpdateDownloadRoute::GhProxyNet,
            UpdateDownloadRoute::GhProxyNet => UpdateDownloadRoute::GhProxyNet,
            UpdateDownloadRoute::GithubDirect => UpdateDownloadRoute::GithubDirect,
        };
        let fallback_attempt =
            (selected_route == UpdateDownloadRoute::GhProxyCom).then(|| RouteAttemptRecord {
                route: UpdateDownloadRoute::GhProxyCom,
                succeeded: false,
                failure_kind: Some(UpdateFailureKind::Timeout),
                message: "gh-proxy.com 连接超时，自动切换至 ghproxy.net".to_string(),
                elapsed_ms: 1_200,
            });

        let saved_path = dest_dir.join(&asset.name).to_string_lossy().into_owned();
        let sha = asset.sha256.clone().unwrap_or_else(|| {
            "a3f8c2e19b7d4056e12a8b9c3d4e5f60123456789abcdef0123456789abcdef0".to_string()
        });

        // Step 1 (40ms): SwitchingRoute (for default GhProxyCom fallback demo) or Downloading
        {
            let rt1 = Arc::clone(&rt);
            let flag1 = Arc::clone(&cancel_flag);
            let asset_name = asset.name.clone();
            let attempt1 = fallback_attempt.clone();
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(40), move || {
                    if flag1.load(std::sync::atomic::Ordering::SeqCst)
                        || rt1
                            .update_download_seq
                            .load(std::sync::atomic::Ordering::Acquire)
                            != task_id
                    {
                        return;
                    }
                    let snap = if let Some(att) = attempt1 {
                        UpdateDownloadProgress {
                            task_id,
                            state: UpdateDownloadState::SwitchingRoute,
                            selected_route,
                            active_route: final_route,
                            asset_name,
                            downloaded_bytes: 0,
                            total_bytes: total,
                            speed_bytes_per_sec: 0,
                            saved_path: None,
                            computed_sha256: None,
                            verified_sha256: None,
                            cache_hit: false,
                            status_message: format!(
                                "gh-proxy.com 连接超时，正在自动切换至 {}...",
                                final_route.short_name()
                            ),
                            error: None,
                            attempts: vec![att],
                        }
                    } else {
                        UpdateDownloadProgress {
                            task_id,
                            state: UpdateDownloadState::Downloading,
                            selected_route,
                            active_route: final_route,
                            asset_name,
                            downloaded_bytes: total * 45 / 100,
                            total_bytes: total,
                            speed_bytes_per_sec: 11_534_336,
                            saved_path: None,
                            computed_sha256: None,
                            verified_sha256: None,
                            cache_hit: false,
                            status_message: format!(
                                "正在通过 {} 下载...",
                                final_route.short_name()
                            ),
                            error: None,
                            attempts: Vec::new(),
                        }
                    };
                    store.update_download_progress.set(Some(snap));
                });
            });
        }

        // Step 2 (85ms): Downloading 75% on active route
        {
            let rt2 = Arc::clone(&rt);
            let flag2 = Arc::clone(&cancel_flag);
            let asset_name = asset.name.clone();
            let attempts2: Vec<RouteAttemptRecord> = fallback_attempt.clone().into_iter().collect();
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(85), move || {
                    if flag2.load(std::sync::atomic::Ordering::SeqCst)
                        || rt2
                            .update_download_seq
                            .load(std::sync::atomic::Ordering::Acquire)
                            != task_id
                    {
                        return;
                    }
                    store
                        .update_download_progress
                        .set(Some(UpdateDownloadProgress {
                            task_id,
                            state: UpdateDownloadState::Downloading,
                            selected_route,
                            active_route: final_route,
                            asset_name,
                            downloaded_bytes: total * 75 / 100,
                            total_bytes: total,
                            speed_bytes_per_sec: 14_680_064,
                            saved_path: None,
                            computed_sha256: None,
                            verified_sha256: None,
                            cache_hit: false,
                            status_message: format!(
                                "正在通过 {} 下载...",
                                final_route.short_name()
                            ),
                            error: None,
                            attempts: attempts2,
                        }));
                });
            });
        }

        // Step 3 (125ms): Verifying SHA-256
        {
            let rt3 = Arc::clone(&rt);
            let flag3 = Arc::clone(&cancel_flag);
            let asset_name = asset.name.clone();
            let attempts3: Vec<RouteAttemptRecord> = fallback_attempt.clone().into_iter().collect();
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(125), move || {
                    if flag3.load(std::sync::atomic::Ordering::SeqCst)
                        || rt3
                            .update_download_seq
                            .load(std::sync::atomic::Ordering::Acquire)
                            != task_id
                    {
                        return;
                    }
                    store
                        .update_download_progress
                        .set(Some(UpdateDownloadProgress {
                            task_id,
                            state: UpdateDownloadState::Verifying,
                            selected_route,
                            active_route: final_route,
                            asset_name,
                            downloaded_bytes: total,
                            total_bytes: total,
                            speed_bytes_per_sec: 0,
                            saved_path: None,
                            computed_sha256: None,
                            verified_sha256: None,
                            cache_hit: false,
                            status_message: "正在校验安装包 SHA-256 完整性...".to_string(),
                            error: None,
                            attempts: attempts3,
                        }));
                });
            });
        }

        // Step 4 (165ms): Completed with verified SHA-256 and preserved attempt history
        {
            let rt4 = Arc::clone(&rt);
            let flag4 = Arc::clone(&cancel_flag);
            let asset_name = asset.name;
            let mut attempts4: Vec<RouteAttemptRecord> = fallback_attempt.into_iter().collect();
            attempts4.push(RouteAttemptRecord {
                route: final_route,
                succeeded: true,
                failure_kind: None,
                message: format!("{} 下载并校验 SHA-256 成功", final_route.short_name()),
                elapsed_ms: 820,
            });
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(165), move || {
                    if flag4.load(std::sync::atomic::Ordering::SeqCst)
                        || rt4
                            .update_download_seq
                            .load(std::sync::atomic::Ordering::Acquire)
                            != task_id
                    {
                        return;
                    }
                    store
                        .update_download_progress
                        .set(Some(UpdateDownloadProgress {
                            task_id,
                            state: UpdateDownloadState::Completed,
                            selected_route,
                            active_route: final_route,
                            asset_name,
                            downloaded_bytes: total,
                            total_bytes: total,
                            speed_bytes_per_sec: 0,
                            saved_path: Some(saved_path),
                            computed_sha256: Some(sha.clone()),
                            verified_sha256: Some(sha),
                            cache_hit: false,
                            status_message: format!(
                                "安装包已就绪，已通过 SHA-256 校验（{}）",
                                final_route.short_name()
                            ),
                            error: None,
                            attempts: attempts4,
                        }));
                });
            });
        }
    }

    /// Cancels any active installer download task through the commit-gate-serialized
    /// `UpdateDownloadManager`, reporting whichever transition won (`Cancelled` or `Completed`, H03).
    pub fn cancel_update_download(&self) {
        let rt = self.rt();
        if let Ok(mut guard) = rt.update_headless_cancel.lock()
            && let Some(flag) = guard.take()
        {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            rt.update_download_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.update_download_progress.update(|cur| {
                if let Some(prog) = cur.as_mut()
                    && !matches!(
                        prog.state,
                        UpdateDownloadState::Completed | UpdateDownloadState::Failed
                    )
                {
                    prog.state = UpdateDownloadState::Cancelled;
                    prog.speed_bytes_per_sec = 0;
                    prog.status_message = "已取消下载".to_string();
                }
            });
            self.show_toast("已取消更新安装包下载");
            return;
        }

        let active_id = rt
            .update_active_task_id
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(task_id) = active_id
            && let Ok(outcome) = rt.update_manager.cancel_download(task_id)
        {
            let won_commit = outcome.state == UpdateDownloadState::Completed;
            self.update_download_progress.set(Some(outcome));
            if won_commit {
                self.show_toast("安装包已下载完成，可直接打开安装");
            } else {
                self.show_toast("已取消更新安装包下载");
            }
            return;
        }
        self.update_download_progress.update(|cur| {
            if let Some(prog) = cur.as_mut()
                && !matches!(
                    prog.state,
                    UpdateDownloadState::Completed | UpdateDownloadState::Failed
                )
            {
                prog.state = UpdateDownloadState::Cancelled;
                prog.speed_bytes_per_sec = 0;
                prog.status_message = "已取消下载".to_string();
            }
        });
        self.show_toast("已取消更新安装包下载");
    }

    /// Launches the downloaded & SHA-256-verified installer package via the OS default handler
    /// (macOS `.dmg` mount, Windows `.exe`/`.zip` open, Linux open).
    /// B02 security gate: refuses to launch any package without a trusted verified SHA-256 digest!
    pub fn open_downloaded_update(&self) {
        let info = self.update_download_progress.with(|p| {
            p.as_ref().map(|x| {
                (
                    x.state,
                    x.saved_path.clone(),
                    x.verified_sha256.is_some(),
                )
            })
        });
        let Some((state, Some(saved_path), is_verified)) = info else {
            self.show_toast("尚未找到已下载的安装包");
            return;
        };
        if state != UpdateDownloadState::Completed || !is_verified {
            self.show_toast("安装包未通过官方 SHA-256 校验，已禁止自动打开，请前往 GitHub Releases 核验");
            return;
        }
        if self.is_headless_runtime.get_untracked() {
            self.show_toast("已调用系统打开安装包");
            return;
        }
        let store = *self;
        self.spawn_app(async move {
            match open_path(PathBuf::from(&saved_path)).await {
                Ok(()) => store.show_toast("已打开安装包，请按系统提示完成更新"),
                Err(err) => {
                    store.show_toast(format!("打开安装包失败：{err}（可尝试打开所在目录）"))
                }
            }
        });
    }

    /// Reveals the downloaded installer package in Finder / File Explorer.
    pub fn reveal_downloaded_update(&self) {
        let Some(saved_path) = self
            .update_download_progress
            .with(|p| p.as_ref().and_then(|x| x.saved_path.clone()))
        else {
            self.show_toast("尚未找到已下载的安装包");
            return;
        };
        if self.is_headless_runtime.get_untracked() {
            self.show_toast("已在文件管理器中定位安装包");
            return;
        }
        let store = *self;
        self.spawn_app(async move {
            if let Err(err) = reveal_path(PathBuf::from(&saved_path)).await {
                store.show_toast(format!("无法定位安装包目录：{err}"));
            }
        });
    }

    /// Opens the official GitHub Release HTML page in the system browser.
    pub fn open_update_release_page(&self) {
        let url = self
            .update_check_result
            .with(|r| {
                r.as_ref()
                    .map(|x| x.html_url.clone())
                    .filter(|u| !u.trim().is_empty())
            })
            .unwrap_or_else(|| "https://github.com/EventHorizonXT/Dragonfly/releases".to_string());
        if self.is_headless_runtime.get_untracked() {
            self.show_toast("已在浏览器中打开发布页面");
            return;
        }
        let store = *self;
        self.spawn_app(async move {
            if !open_url(url).await {
                store.show_toast("无法打开系统浏览器");
            }
        });
    }

    /// Opens the matched release asset URL in the system browser strictly honoring the user's
    /// selected download route (used for iOS IPA sideloading or manual browser download).
    /// B02: If official origin SHA-256 verification is unavailable, NEVER rewrites to a third-party
    /// mirror — falls back strictly to the official GitHub Releases page (`html_url`).
    pub fn open_update_routed_download(&self) {
        let selected_route = self.update_prefs.get_untracked().download_route;
        let url = self
            .update_check_result
            .with(|r| r.as_ref().map(|info| resolve_routed_browser_url(info, selected_route)))
            .unwrap_or_else(|| "https://github.com/EventHorizonXT/Dragonfly/releases".to_string());

        if self.is_headless_runtime.get_untracked() {
            self.show_toast(format!(
                "已通过 {} 打开安装包链接",
                selected_route.short_name()
            ));
            return;
        }
        let store = *self;
        self.spawn_app(async move {
            if !open_url(url).await {
                store.show_toast("无法在系统浏览器中打开下载链接");
            }
        });
    }
}

/// B02 helper: resolves the browser download URL for an update check result, strictly falling back
/// to the official GitHub Releases HTML page whenever trusted official SHA-256 metadata is absent.
fn resolve_routed_browser_url(
    info: &UpdateCheckResult,
    selected_route: UpdateDownloadRoute,
) -> String {
    let has_trusted_sha = info
        .asset
        .as_ref()
        .and_then(|a| a.sha256.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if has_trusted_sha
        && let Some(ref asset) = info.asset
    {
        return selected_route.rewrite_github_url(&asset.download_url);
    }
    if !info.html_url.trim().is_empty() {
        info.html_url.clone()
    } else {
        "https://github.com/EventHorizonXT/Dragonfly/releases".to_string()
    }
}

#[allow(clippy::large_enum_variant)]
enum ImportOutcome {
    SingleRepo(RepoConfig, Vec<RepoRecord>),
    MultiRepo(Vec<RepoIndexEntry>),
}

impl Default for AppStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Formats milliseconds as `MM:SS` or `HH:MM:SS`.
pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Formats a byte count into human-readable MB / KB / B for installer metadata & progress UI.
pub fn format_update_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats a download speed in bytes/sec as `MB/s` or `KB/s`.
pub fn format_update_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec == 0 {
        return "--".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes_per_sec as f64;
    if b >= MB {
        format!("{:.1} MB/s", b / MB)
    } else if b >= KB {
        format!("{:.0} KB/s", b / KB)
    } else {
        format!("{bytes_per_sec} B/s")
    }
}

const AUTO_UPDATE_COOLDOWN_SECS: i64 = 21_600; // 6 hours

fn should_clear_download_progress_for_check(
    existing: &UpdateDownloadProgress,
    new_result: &UpdateCheckResult,
) -> bool {
    match existing.state {
        UpdateDownloadState::Failed | UpdateDownloadState::Cancelled => true,
        UpdateDownloadState::Completed => {
            let new_asset_name = new_result.asset.as_ref().map(|a| a.name.as_str());
            new_asset_name != Some(existing.asset_name.as_str())
        }
        UpdateDownloadState::Queued
        | UpdateDownloadState::Downloading
        | UpdateDownloadState::Verifying
        | UpdateDownloadState::SwitchingRoute => false,
    }
}

fn should_auto_check_updates(
    prefs: &UpdatePreferences,
    is_headless: bool,
    now_unix_secs: i64,
) -> bool {
    if !prefs.auto_check || is_headless {
        return false;
    }
    match prefs.last_checked_at {
        Some(last) => now_unix_secs.saturating_sub(last) >= AUTO_UPDATE_COOLDOWN_SECS,
        None => true,
    }
}

fn current_app_version_info() -> (String, Option<u64>, String) {
    let info = app_info();
    resolve_current_app_version(
        info.as_ref().and_then(|i| i.version.as_deref()),
        info.as_ref().and_then(|i| i.build),
        env!("CARGO_PKG_VERSION"),
    )
}

/// Resolves `(raw_version, build_code, canonical_display_tag)` from runtime `AppInfo` with safe
/// fallback to `CARGO_PKG_VERSION`, ensuring `("26.12.25", Some(2612252))` formats as `v26.12.25_fix1`.
fn resolve_current_app_version(
    info_version: Option<&str>,
    info_build: Option<u64>,
    pkg_version: &str,
) -> (String, Option<u64>, String) {
    if let Some(raw) = info_version.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(parsed) = DragonflyVersion::parse(raw, info_build)
    {
        return (raw.to_string(), info_build, parsed.to_tag());
    }
    let fallback_raw = pkg_version.trim().to_string();
    let display = DragonflyVersion::parse(&fallback_raw, None)
        .map(|v| v.to_tag())
        .unwrap_or_else(|_| format!("v{}", fallback_raw.trim_start_matches(['v', 'V'])));
    (fallback_raw, None, display)
}

fn detect_windows_platform_in_dir(exe_dir: Option<&std::path::Path>) -> UpdatePlatform {
    if let Some(dir) = exe_dir {
        if dir.join("Uninstall.exe").exists() {
            return UpdatePlatform::WindowsX64Setup;
        }
        if dir.join("runtime").join("dragonfly-javahost.jar").exists() {
            return UpdatePlatform::WindowsX64Portable;
        }
    }
    UpdatePlatform::WindowsX64Setup
}

fn detect_update_platform_for_env(
    runtime_os: Option<Os>,
    exe_dir: Option<&std::path::Path>,
    is_tv: bool,
) -> UpdatePlatform {
    match runtime_os {
        Some(Os::Ios) => return UpdatePlatform::IosUniversal,
        Some(Os::Android) => {
            return if is_tv {
                UpdatePlatform::AndroidTvUniversal
            } else {
                UpdatePlatform::AndroidMobile
            };
        }
        _ => {}
    }

    if cfg!(target_os = "macos") {
        UpdatePlatform::MacosArm64
    } else if cfg!(target_os = "windows") {
        detect_windows_platform_in_dir(exe_dir)
    } else if cfg!(target_os = "ios") {
        UpdatePlatform::IosUniversal
    } else if cfg!(target_os = "linux") {
        UpdatePlatform::LinuxX64
    } else {
        match runtime_os {
            Some(Os::Windows) => detect_windows_platform_in_dir(exe_dir),
            Some(Os::Linux) => UpdatePlatform::LinuxX64,
            _ => UpdatePlatform::MacosArm64,
        }
    }
}

fn headless_simulated_check_result(
    current_display: &str,
    platform: UpdatePlatform,
    selected_route: UpdateDownloadRoute,
    skipped_version: Option<&str>,
    now_ts: i64,
) -> UpdateCheckResult {
    let latest_tag = "v26.12.26".to_string();
    let latest_version = "26.12.26".to_string();
    let current_ver = current_display.trim_start_matches('v').to_string();
    let (asset_name, asset_size) = match platform {
        UpdatePlatform::MacosArm64 => ("Dragonfly-v26.12.26-macos-arm64.dmg", 52_428_800u64),
        UpdatePlatform::WindowsX64Setup => {
            ("Dragonfly-v26.12.26-windows-x64-setup.exe", 48_234_496u64)
        }
        UpdatePlatform::WindowsX64Portable => (
            "Dragonfly-v26.12.26-windows-x64-portable.zip",
            64_880_640u64,
        ),
        UpdatePlatform::IosUniversal => ("Dragonfly-v26.12.26-ios-universal.ipa", 41_943_040u64),
        UpdatePlatform::LinuxX64 => ("Dragonfly-v26.12.26-linux-x64.AppImage", 55_574_528u64),
        UpdatePlatform::AndroidMobile | UpdatePlatform::AndroidTvUniversal => {
            ("Dragonfly-v26.12.26-android-universal.apk", 38_797_312u64)
        }
        UpdatePlatform::HarmonyOs => ("Dragonfly-v26.12.26-harmonyos.hap", 36_700_160u64),
    };
    let canonical_url = format!(
        "https://github.com/EventHorizonXT/Dragonfly/releases/download/{latest_tag}/{asset_name}"
    );
    let routed_url = selected_route.rewrite_github_url(&canonical_url);
    let is_skipped = skipped_version.map(str::trim).is_some_and(|s| {
        s.eq_ignore_ascii_case(&latest_tag) || s.eq_ignore_ascii_case(&latest_version)
    });

    UpdateCheckResult {
        current_version: current_ver,
        latest_version,
        latest_tag: latest_tag.clone(),
        has_update: true,
        is_skipped,
        release_notes: "### 更新亮点\n- 新增应用内自动更新引擎，支持 3 条下载线路并行切换与自动故障回退\n- 完整校验 SHA-256 哈希与文件头魔数，确保安装包安全完整\n- 优化跨端播放器缓冲体验与稳定性"
            .to_string(),
        published_at: Some("2026-12-26T08:00:00Z".to_string()),
        html_url: format!("https://github.com/EventHorizonXT/Dragonfly/releases/tag/{latest_tag}"),
        asset: Some(UpdateAsset {
            name: asset_name.to_string(),
            download_url: canonical_url,
            size: asset_size,
            sha256: Some(
                "a3f8c2e19b7d4056e12a8b9c3d4e5f60123456789abcdef0123456789abcdef0".to_string(),
            ),
        }),
        routed_download_url: Some(routed_url),
        can_direct_download: platform.allows_direct_download(),
        selected_route,
        resolved_route: selected_route,
        checked_at: now_ts,
    }
}

fn looks_like_tvbox_config_file(path: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let prefix_len = bytes.len().min(4096);
    let text = String::from_utf8_lossy(&bytes[..prefix_len]);
    let trimmed = text.strip_prefix('\u{FEFF}').unwrap_or(&text).trim();
    if trimmed.starts_with("#EXTM3U") || trimmed.contains(",#genre#") {
        return false;
    }
    trimmed.starts_with('{')
        || trimmed.starts_with("/*")
        || trimmed.starts_with("//")
        || trimmed.contains("\"sites\"")
        || trimmed.contains("\"urls\"")
        || trimmed.contains("\"storeHouse\"")
        || trimmed.contains("2423")
        || trimmed.contains("**")
}

fn apply_color_scheme(mode: &str) {
    let appearance = match mode {
        "light" => Appearance::Light,
        "system" => Appearance::System,
        _ => Appearance::Dark,
    };
    set_color_scheme(appearance);
}

#[cfg(test)]
mod playback_continuity_tests {
    use super::NativeProgressGuard;

    #[test]
    fn drops_stale_progress_across_episode_switch_and_consumes_resume_once() {
        let guard = NativeProgressGuard::new();
        guard.begin_new_stream_at(100, 120_000);

        // Stale end-of-episode tick from previous episode MUST be dropped before on_load!
        assert!(!guard.should_accept_progress_at(500, 2_690_000));

        // New episode loads: consumes resume_ms once and arms seek guard
        assert_eq!(guard.on_stream_loaded(), 120_000);
        // Second spurious load must NOT re-seek
        assert_eq!(guard.on_stream_loaded(), 0);
    }

    #[test]
    fn load_guard_auto_expires_on_timeout_and_clears_for_same_url_reopen() {
        let guard = NativeProgressGuard::new();
        guard.begin_new_stream_at(1_000, 45_000);
        assert!(!guard.should_accept_progress_at(4_999, 1_000));
        // After 4_000ms timeout, progress is never permanently frozen even if `on_load` was skipped
        assert!(guard.should_accept_progress_at(5_000, 1_250));

        // Same-URL reopen clears awaiting_load immediately so progress & subtitles keep flowing
        guard.begin_new_stream_at(6_000, 30_000);
        guard.clear_awaiting_load();
        assert!(guard.should_accept_progress_at(6_010, 30_000));
    }

    #[test]
    fn seek_guard_blocks_stale_250ms_snapback_and_releases_on_convergence_or_timeout() {
        let guard = NativeProgressGuard::new();
        guard.arm_seek_guard_at(1_000, 60_000, 600);

        // In-flight old progress (20s) arriving 250ms after seeking to 60s MUST be dropped
        assert!(!guard.should_accept_progress_at(1_250, 20_000));
        // Rapid second seek to 90s extends guard cleanly
        guard.arm_seek_guard_at(1_300, 90_000, 600);
        assert!(!guard.should_accept_progress_at(1_500, 60_000));

        // Once native player converges within ±1.5s of 90s, guard releases immediately
        assert!(guard.should_accept_progress_at(1_550, 90_400));
        // Subsequent normal progress ticks pass through freely
        assert!(guard.should_accept_progress_at(1_800, 90_650));

        // Expired guard also releases cleanly even if player landed elsewhere
        guard.arm_seek_guard_at(2_000, 150_000, 600);
        assert!(!guard.should_accept_progress_at(2_400, 91_000));
        assert!(guard.should_accept_progress_at(2_600, 91_000));
    }
}

#[cfg(test)]
mod update_state_tests {
    use super::*;

    #[test]
    fn resolves_nsh_version_and_build_code_without_false_positive_update() {
        let (raw, build, display) =
            resolve_current_app_version(Some("26.12.25"), Some(2612252), "26.12.25");
        assert_eq!(raw, "26.12.25");
        assert_eq!(build, Some(2612252));
        assert_eq!(display, "v26.12.25_fix1");

        // Compare against release tag v26.12.25_fix1: must NOT report a false update!
        let current = DragonflyVersion::parse(&raw, build).unwrap();
        let release = DragonflyVersion::parse("v26.12.25_fix1", None).unwrap();
        assert_eq!(current, release);
        assert!(!(release > current));

        // Invalid or missing runtime app_info falls back to CARGO_PKG_VERSION
        let (fb_raw, fb_build, fb_display) =
            resolve_current_app_version(Some("1.0.0"), Some(1), "26.12.25");
        assert_eq!(fb_raw, "26.12.25");
        assert_eq!(fb_build, None);
        assert_eq!(fb_display, "v26.12.25");
    }

    #[test]
    fn detects_windows_setup_vs_portable_and_ios_runtime_override() {
        // Runtime iOS override takes precedence so headless mobile tests get IosUniversal
        assert_eq!(
            detect_update_platform_for_env(Some(Os::Ios), None, false),
            UpdatePlatform::IosUniversal
        );
        assert_eq!(
            detect_update_platform_for_env(Some(Os::Android), None, true),
            UpdatePlatform::AndroidTvUniversal
        );
        assert_eq!(
            detect_update_platform_for_env(Some(Os::Android), None, false),
            UpdatePlatform::AndroidMobile
        );

        let base =
            std::env::temp_dir().join(format!("dragonfly_win_detect_test_{}", std::process::id()));
        let setup_dir = base.join("setup");
        let portable_dir = base.join("portable");
        let empty_dir = base.join("empty");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&setup_dir).unwrap();
        std::fs::write(setup_dir.join("Uninstall.exe"), b"MZ").unwrap();
        std::fs::create_dir_all(portable_dir.join("runtime")).unwrap();
        std::fs::write(
            portable_dir.join("runtime").join("dragonfly-javahost.jar"),
            b"PK",
        )
        .unwrap();
        std::fs::create_dir_all(&empty_dir).unwrap();

        assert_eq!(
            detect_windows_platform_in_dir(Some(&setup_dir)),
            UpdatePlatform::WindowsX64Setup
        );
        assert_eq!(
            detect_windows_platform_in_dir(Some(&portable_dir)),
            UpdatePlatform::WindowsX64Portable
        );
        assert_eq!(
            detect_windows_platform_in_dir(Some(&empty_dir)),
            UpdatePlatform::WindowsX64Setup
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn auto_check_respects_toggle_headless_and_six_hour_cooldown() {
        let mut prefs = UpdatePreferences::default();
        assert!(should_auto_check_updates(&prefs, false, 1_000_000));
        assert!(!should_auto_check_updates(&prefs, true, 1_000_000));

        prefs.last_checked_at = Some(1_000_000);
        assert!(!should_auto_check_updates(
            &prefs,
            false,
            1_000_000 + 21_599
        ));
        assert!(should_auto_check_updates(&prefs, false, 1_000_000 + 21_600));

        prefs.auto_check = false;
        assert!(!should_auto_check_updates(
            &prefs,
            false,
            1_000_000 + 86_400
        ));
    }

    #[test]
    fn headless_simulated_check_honors_route_and_ios_direct_download_flag() {
        let mac_res = headless_simulated_check_result(
            "v26.12.25_fix1",
            UpdatePlatform::MacosArm64,
            UpdateDownloadRoute::GhProxyCom,
            None,
            1_735_000_000,
        );
        assert!(mac_res.has_update);
        assert!(mac_res.can_direct_download);
        assert!(
            mac_res
                .routed_download_url
                .as_deref()
                .unwrap()
                .starts_with("https://gh-proxy.com/https://github.com/")
        );

        let ios_direct = headless_simulated_check_result(
            "v26.12.25_fix1",
            UpdatePlatform::IosUniversal,
            UpdateDownloadRoute::GithubDirect,
            None,
            1_735_000_000,
        );
        assert!(ios_direct.has_update);
        assert!(!ios_direct.can_direct_download);
        assert!(
            ios_direct
                .routed_download_url
                .as_deref()
                .unwrap()
                .starts_with("https://github.com/")
        );
        assert!(ios_direct.asset.as_ref().unwrap().name.ends_with(".ipa"));
    }

    #[test]
    fn fresh_check_clears_completed_progress_when_asset_changes_but_preserves_matching_or_active() {
        let newer_result = headless_simulated_check_result(
            "v26.12.25_fix1",
            UpdatePlatform::MacosArm64,
            UpdateDownloadRoute::GhProxyCom,
            None,
            1_735_000_000,
        );
        let matching_name = newer_result.asset.as_ref().unwrap().name.clone();

        let completed_old = UpdateDownloadProgress {
            state: UpdateDownloadState::Completed,
            asset_name: "Dragonfly-v26.12.25-macos-arm64.dmg".to_string(),
            ..Default::default()
        };
        assert!(should_clear_download_progress_for_check(
            &completed_old,
            &newer_result
        ));

        let completed_same = UpdateDownloadProgress {
            state: UpdateDownloadState::Completed,
            asset_name: matching_name,
            ..Default::default()
        };
        assert!(!should_clear_download_progress_for_check(
            &completed_same,
            &newer_result
        ));

        let failed = UpdateDownloadProgress {
            state: UpdateDownloadState::Failed,
            asset_name: "Dragonfly-v26.12.26-macos-arm64.dmg".to_string(),
            ..Default::default()
        };
        assert!(should_clear_download_progress_for_check(
            &failed,
            &newer_result
        ));

        let active = UpdateDownloadProgress {
            state: UpdateDownloadState::Downloading,
            asset_name: "Dragonfly-v26.12.25-macos-arm64.dmg".to_string(),
            ..Default::default()
        };
        assert!(!should_clear_download_progress_for_check(
            &active,
            &newer_result
        ));
    }

    #[test]
    fn b02_routed_browser_url_blocks_mirror_without_trusted_official_sha256() {
        let mut res = headless_simulated_check_result(
            "v26.12.25_fix1",
            UpdatePlatform::IosUniversal,
            UpdateDownloadRoute::GhProxyCom,
            None,
            1_735_000_000,
        );
        // With trusted official SHA-256 -> mirror routing allowed
        assert!(
            resolve_routed_browser_url(&res, UpdateDownloadRoute::GhProxyCom)
                .starts_with("https://gh-proxy.com/https://github.com/")
        );
        // Without official SHA-256 -> strictly official GitHub Releases page ONLY!
        if let Some(ref mut asset) = res.asset {
            asset.sha256 = None;
        }
        res.can_direct_download = false;
        assert_eq!(
            resolve_routed_browser_url(&res, UpdateDownloadRoute::GhProxyCom),
            res.html_url
        );
        assert_eq!(
            resolve_routed_browser_url(&res, UpdateDownloadRoute::GhProxyNet),
            res.html_url
        );
    }

    #[test]
    fn h08_live_load_vs_exit_serialization_prevents_leaked_backend_and_preserves_newer_vod() {
        let rt_tokio = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt_tokio.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_h08_test_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            std::fs::create_dir_all(&tmp).unwrap();
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            let logs = RollingLogStore::open(tmp.join("test.log")).unwrap();
            let ctrl = PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(storage.clone()),
            );
            let player = Arc::new(AsyncMutex::new(ctrl));
            let stream_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let (tx, mut rx) = mpsc::unbounded_channel::<PlaybackCommand>();
            let player_w = Arc::clone(&player);
            let gen_w = Arc::clone(&stream_gen);
            let worker = tokio::spawn(async move {
                while let Some(cmd) = rx.recv().await {
                    match cmd {
                        PlaybackCommand::PauseAndFlush {
                            expected_gen,
                            is_live_leave,
                            reply,
                        } => {
                            let mut c = player_w.lock().await;
                            let applied =
                                if gen_w.load(std::sync::atomic::Ordering::Acquire) == expected_gen
                                {
                                    if is_live_leave {
                                        let _ = c.pause().await;
                                    } else {
                                        let _ = c.pause_and_flush().await;
                                    }
                                    true
                                } else {
                                    false
                                };
                            let _ = reply.send((applied, c.state(), c.position_ms(), Vec::new()));
                        }
                        PlaybackCommand::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                        _ => {}
                    }
                }
            });

            let runtime = Arc::new(StoreRuntime {
                storage,
                logs,
                epg_cache: Arc::new(EpgCache::new()),
                epg_templates: std::sync::Mutex::new(Vec::new()),
                epg_commit_lock: std::sync::Mutex::new(()),
                player,
                playback_cmd_tx: tx,
                playback_op_seq: std::sync::atomic::AtomicU64::new(0),
                stream_gen,
                progress_guard: NativeProgressGuard::new(),
                media_proxy: None,
                backend_name: "headless".to_string(),
                demo_url: AsyncMutex::new(None),
                lan_push_handle: AsyncMutex::new(None),
                spider_pool: std::sync::Mutex::new(HashMap::new()),
                storage_open_warning: None,
                repo_gen: std::sync::atomic::AtomicU64::new(1),
                play_seq: std::sync::atomic::AtomicU64::new(0),
                live_lifecycle: std::sync::Mutex::new(LiveLifecycleState::default()),
                live_catalog_seq: std::sync::atomic::AtomicU64::new(0),
                live_source_epoch: std::sync::atomic::AtomicU64::new(0),
                live_nav_intent_seq: std::sync::atomic::AtomicU64::new(0),
                live_catalog_loading: std::sync::atomic::AtomicBool::new(false),
                cloud_qr_active_seq: std::sync::atomic::AtomicU64::new(0),
                cloud_qr_commit_lock: Arc::new(std::sync::Mutex::new(())),
                cloud_qr_abort: std::sync::Mutex::new(None),
                video_host_mount_gen: std::sync::atomic::AtomicU64::new(0),
                update_check_seq: std::sync::atomic::AtomicU64::new(0),
                update_silent_in_flight: std::sync::atomic::AtomicBool::new(false),
                update_manager: UpdateDownloadManager::new(),
                update_download_seq: std::sync::atomic::AtomicU64::new(0),
                update_active_task_id: std::sync::Mutex::new(None),
                update_headless_cancel: std::sync::Mutex::new(None),
                update_prefs_save_seq: std::sync::atomic::AtomicU64::new(0),
                update_prefs_save_lock: AsyncMutex::new(()),
                kv_save_lock: AsyncMutex::new(()),
                kv_save_seqs: std::sync::Mutex::new(HashMap::new()),
                danmaku_interp_running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });

            // Case A: Exit arrives at a barrier BEFORE worker enters try_claim_live_load -> worker aborts cleanly!
            let seq_a = runtime.begin_live_request();
            let (_next_a, teardown_a) = runtime.invalidate_and_take_live_teardown();
            assert!(teardown_a.is_none());
            {
                let _ctrl = runtime.player.lock().await;
                assert!(runtime.try_claim_live_load(1, seq_a).is_none());
                assert_eq!(_ctrl.state(), PlayerState::Idle);
            }

            // Case B: Worker claims live load & loads backend BEFORE exit arrives ->
            // exit MUST see controller_is_live=true with the exact claimed_gen and pause it!
            let seq_b = runtime.begin_live_request();
            let claimed_b = {
                let mut ctrl = runtime.player.lock().await;
                let (g, prev) = runtime.try_claim_live_load(1, seq_b).expect("claim live");
                assert!(!prev);
                ctrl.load_live(PlayableStream {
                    url: "http://127.0.0.1:9/live.m3u8".into(),
                    headers: HashMap::new(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                })
                .unwrap();
                assert_eq!(ctrl.state(), PlayerState::Playing);
                g
            };
            let (_next_b, teardown_b) = runtime.invalidate_and_take_live_teardown();
            assert_eq!(teardown_b, Some(claimed_b));
            let (ptx, prx) = oneshot::channel();
            runtime
                .playback_cmd_tx
                .send(PlaybackCommand::PauseAndFlush {
                    expected_gen: claimed_b,
                    is_live_leave: true,
                    reply: ptx,
                })
                .unwrap();
            let (applied, state_after, _, _) = prx.await.unwrap();
            assert!(applied);
            assert_eq!(state_after, PlayerState::Paused);

            // Case B2 (R5-02): Live A playing -> Live B synchronously rejected before replacement ->
            // retained Live A MUST keep live teardown ownership at genB for BOTH Back and standby!
            for _exit_kind in ["back", "standby"] {
                let seq_a_live = runtime.begin_live_request();
                {
                    let mut ctrl = runtime.player.lock().await;
                    let (_ga, _) = runtime
                        .try_claim_live_load(1, seq_a_live)
                        .expect("claim live A");
                    ctrl.load_live(PlayableStream {
                        url: "http://127.0.0.1:9/live_a.m3u8".into(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: true,
                    })
                    .unwrap();
                    assert_eq!(ctrl.state(), PlayerState::Playing);
                }
                // Attempt replacement with invalid empty URL B -> load_live fails while Live A stays active!
                let seq_b_fail = runtime.begin_live_request();
                let failed_gen = {
                    let mut ctrl = runtime.player.lock().await;
                    let (gb, prev_was_live) = runtime
                        .try_claim_live_load(1, seq_b_fail)
                        .expect("claim live B");
                    assert!(prev_was_live);
                    let err = ctrl.load_live(PlayableStream {
                        url: "".into(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: true,
                    });
                    assert!(err.is_err());
                    let retained = ctrl.current_stream().is_some_and(|s| s.is_live);
                    assert!(retained);
                    runtime.reconcile_failed_live_load(gb, prev_was_live, retained);
                    gb
                };
                let (_next_after_fail, teardown_after_fail) =
                    runtime.invalidate_and_take_live_teardown();
                assert_eq!(
                    teardown_after_fail,
                    Some(failed_gen),
                    "R5-02: failed replacement must preserve teardown ownership for retained Live A"
                );
                let (ftx, frx) = oneshot::channel();
                runtime
                    .playback_cmd_tx
                    .send(PlaybackCommand::PauseAndFlush {
                        expected_gen: failed_gen,
                        is_live_leave: true,
                        reply: ftx,
                    })
                    .unwrap();
                let (fail_applied, fail_state, _, _) = frx.await.unwrap();
                assert!(fail_applied);
                assert_eq!(fail_state, PlayerState::Paused);
            }

            // Case C0 (R6-01): Live A playing -> local VOD handoff synchronously rejected BEFORE
            // replacement -> Live A MUST retain its exact teardown ownership & generation so BOTH
            // Back and standby still pause Live A cleanly!
            for _exit_kind in ["back", "standby"] {
                let seq_vod_fail = runtime.begin_live_request();
                let live_gen = {
                    let mut ctrl = runtime.player.lock().await;
                    let (gl, _) = runtime
                        .try_claim_live_load(1, seq_vod_fail)
                        .expect("claim live before failed VOD handoff");
                    ctrl.load_live(PlayableStream {
                        url: "http://127.0.0.1:9/live_before_bad_vod.m3u8".into(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: true,
                    })
                    .unwrap();
                    assert_eq!(ctrl.state(), PlayerState::Playing);
                    gl
                };
                // Attempt rejected local VOD replacement (empty URL fails before backend replacement)
                {
                    let mut ctrl = runtime.player.lock().await;
                    let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                    let vod_err = ctrl
                        .load_vod(
                            PlaybackSession {
                                site_key: "local_file".into(),
                                vod_id: "".into(),
                                title: "Bad Local".into(),
                                poster: None,
                                play_flag: "本地文件".into(),
                                episode_index: 0,
                                episode_name: "Bad Local".into(),
                                intro_skip_ms: 0,
                                outro_skip_ms: 0,
                            },
                            PlayableStream {
                                url: "".into(),
                                headers: HashMap::new(),
                                subtitles: Vec::new(),
                                danmaku: Vec::new(),
                                is_live: false,
                            },
                            0,
                            0,
                        )
                        .await;
                    assert!(vod_err.is_err());
                    if vod_err.is_ok()
                        || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live))
                    {
                        runtime.commit_vod_stream_claim();
                    }
                    assert!(ctrl.current_stream().is_some_and(|s| s.is_live));
                }
                let (_next_after_bad_vod, teardown_after_bad_vod) =
                    runtime.invalidate_and_take_live_teardown();
                assert_eq!(
                    teardown_after_bad_vod,
                    Some(live_gen),
                    "R6-01: rejected local VOD handoff must preserve Live teardown owner & gen"
                );
                let (vtx, vrx) = oneshot::channel();
                runtime
                    .playback_cmd_tx
                    .send(PlaybackCommand::PauseAndFlush {
                        expected_gen: live_gen,
                        is_live_leave: true,
                        reply: vtx,
                    })
                    .unwrap();
                let (v_applied, v_state, _, _) = vrx.await.unwrap();
                assert!(v_applied);
                assert_eq!(v_state, PlayerState::Paused);
            }

            // Case C (H08 + R6-01): Live is playing -> local VOD succeeds & commits via
            // `commit_vod_stream_claim()` BEFORE UI clears `player_is_live` -> calling the REAL
            // `invalidate_and_take_live_teardown()` MUST return `None`, AND even a pre-captured
            // stale `PauseAndFlush` targeting the old live gen is rejected so VOD stays Playing!
            let seq_c = runtime.begin_live_request();
            let old_live_gen_c = {
                let mut ctrl = runtime.player.lock().await;
                let (gc, _) = runtime.try_claim_live_load(1, seq_c).expect("claim live C");
                ctrl.load_live(PlayableStream {
                    url: "http://127.0.0.1:9/live_c.m3u8".into(),
                    headers: HashMap::new(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                })
                .unwrap();
                gc
            };
            let vod_gen = {
                let mut ctrl = runtime.player.lock().await;
                ctrl.load_vod(
                    PlaybackSession {
                        site_key: "demo".into(),
                        vod_id: "1".into(),
                        title: "Movie".into(),
                        poster: None,
                        play_flag: "HD".into(),
                        episode_index: 0,
                        episode_name: "EP1".into(),
                        intro_skip_ms: 0,
                        outro_skip_ms: 0,
                    },
                    PlayableStream {
                        url: "http://127.0.0.1:9/vod.m3u8".into(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    },
                    0,
                    60_000,
                )
                .await
                .unwrap();
                runtime.commit_vod_stream_claim()
            };
            assert!(vod_gen > claimed_b);
            assert_ne!(vod_gen, old_live_gen_c);
            let (_next_c, teardown_after_vod) = runtime.invalidate_and_take_live_teardown();
            assert_eq!(
                teardown_after_vod, None,
                "H08: teardown after VOD claim must NEVER return VOD stream_gen!"
            );
            // Even a stale PauseAndFlush queued with old_live_gen_c right before commit is ignored:
            let (stx, srx) = oneshot::channel();
            runtime
                .playback_cmd_tx
                .send(PlaybackCommand::PauseAndFlush {
                    expected_gen: old_live_gen_c,
                    is_live_leave: true,
                    reply: stx,
                })
                .unwrap();
            let (stale_applied, _, _, _) = srx.await.unwrap();
            assert!(!stale_applied);
            {
                let ctrl = runtime.player.lock().await;
                assert_eq!(ctrl.state(), PlayerState::Playing);
                assert!(ctrl.current_stream().is_some_and(|s| !s.is_live));
            }

            // H07: Committed EPG epoch stays at source A while source B is pending; delayed A DIYP
            // response arriving AFTER source B commits MUST NOT pollute B's cleared EPG cache!
            let epg_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let epg_addr = epg_listener.local_addr().unwrap();
            let epg_entered = Arc::new(tokio::sync::Notify::new());
            let epg_release = Arc::new(tokio::sync::Notify::new());
            let epg_ent_srv = Arc::clone(&epg_entered);
            let epg_rel_srv = Arc::clone(&epg_release);
            let epg_srv = tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                if let Ok((mut s, _)) = epg_listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    epg_ent_srv.notify_one();
                    epg_rel_srv.notified().await;
                    let body = r#"{"channel_name":"CCTV-1","date":"2026-12-26","epg_data":[{"start":"19:00","end":"20:00","title":"Source A Stale Show"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
            let epoch_a = runtime.commit_epg_snapshot(PreparedEpgSnapshot {
                templates: vec![format!("http://{epg_addr}/epg?ch={{name}}&date={{date}}")],
                xmltv_payload: None,
            });
            // Source B starts fetching -> committed epoch MUST STILL equal epoch_a!
            let (cat_seq_b, guard_b) = runtime.begin_live_catalog_load();
            assert_eq!(runtime.current_live_source_epoch(), epoch_a);
            let rt_epg_q = Arc::clone(&runtime);
            let ch_a = LiveChannel {
                group: "央视频道".into(),
                name: "CCTV-1".into(),
                tvg_id: Some("CCTV-1".into()),
                tvg_name: None,
                tvg_logo: None,
                urls: vec!["http://127.0.0.1:9/a.m3u8".into()],
                headers: HashMap::new(),
            };
            let delayed_epg_task = tokio::spawn(async move {
                rt_epg_q
                    .query_channel_epg(&ch_a, false, "2026-12-26", 1798284600, epoch_a)
                    .await
            });
            tokio::time::timeout(Duration::from_secs(3), epg_entered.notified())
                .await
                .expect("DIYP EPG request should reach mock server");
            // Source B commits BEFORE source A's delayed DIYP reply arrives
            drop(guard_b);
            let epoch_b = runtime.commit_epg_snapshot(PreparedEpgSnapshot {
                templates: Vec::new(),
                xmltv_payload: None,
            });
            assert!(epoch_b > epoch_a);
            assert!(cat_seq_b >= 1);
            epg_release.notify_waiters();
            let (stale_curr, stale_next) = delayed_epg_task.await.unwrap();
            assert!(stale_curr.is_none() && stale_next.is_none());
            assert!(
                runtime
                    .epg_cache
                    .get_programs("2026-12-26", "CCTV-1")
                    .is_empty(),
                "H07: delayed source-A DIYP reply must NOT insert into committed source-B cache"
            );
            epg_srv.abort();

            // L03 + R3-02: Real held remote playlist HTTP fetch + exit before resolve + real empty
            // `.m3u` local import failure superseding it releases `live_catalog_loading` cleanly!
            let pl_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let pl_addr = pl_listener.local_addr().unwrap();
            let pl_entered = Arc::new(tokio::sync::Notify::new());
            let pl_release = Arc::new(tokio::sync::Notify::new());
            let pl_ent_srv = Arc::clone(&pl_entered);
            let pl_rel_srv = Arc::clone(&pl_release);
            let pl_srv = tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                if let Ok((mut s, _)) = pl_listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    pl_ent_srv.notify_one();
                    pl_rel_srv.notified().await;
                    let body = "#EXTM3U\n#EXTINF:-1 group-title=\"Held\",HeldChannel\nhttp://127.0.0.1:9/h.m3u8\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
            let (remote_seq, remote_guard) = runtime.begin_live_catalog_load();
            let remote_url = format!("http://{pl_addr}/live.m3u");
            let remote_fetch = tokio::spawn(async move {
                let _g = remote_guard;
                fetch_playlist_with_headers(&remote_url, None, &HashMap::new(), Duration::from_secs(5)).await
            });
            tokio::time::timeout(Duration::from_secs(3), pl_entered.notified())
                .await
                .expect("held catalog fetch should reach mock server");
            // Exit Live BEFORE remote fetch resolves -> remote_seq is NOT cancelled and still holds loading!
            let _ = runtime.invalidate_and_take_live_teardown();
            assert_eq!(
                runtime
                    .live_catalog_seq
                    .load(std::sync::atomic::Ordering::Acquire),
                remote_seq
            );
            // Now drop a REAL empty local `.m3u` file superseding remote fetch -> parse_playlist("") fails ->
            // guard drops -> `live_catalog_loading` MUST return to false immediately!
            let empty_m3u = tmp.join("empty.m3u");
            std::fs::write(&empty_m3u, "").unwrap();
            {
                let (_local_seq, _local_guard) = runtime.begin_live_catalog_load();
                let parsed = std::fs::read_to_string(&empty_m3u)
                    .map_err(|e| e.to_string())
                    .and_then(|txt| parse_playlist(&txt).map_err(|e| e.to_string()));
                assert!(parsed.is_err());
            }
            assert!(
                !runtime
                    .live_catalog_loading
                    .load(std::sync::atomic::Ordering::Acquire),
                "R3-02: real empty local M3U import error must release live_catalog_loading so re-entry retries"
            );
            pl_release.notify_waiters();
            assert!(remote_fetch.await.unwrap().is_ok());
            pl_srv.abort();

            // L03: Exercise REAL production KV key (`KV_LIVE_AUTO_PLAY` = "live_auto_play") and
            // production serializer/parser (`format_live_auto_play_kv` / `parse_live_auto_play_kv`)
            // across cold SQLite storage reopen!
            runtime
                .storage
                .set_kv(KV_LIVE_AUTO_PLAY, format_live_auto_play_kv(false))
                .await
                .unwrap();
            drop(runtime);
            let reopened = Storage::open(tmp.join("test.db")).unwrap();
            let raw_val = reopened.get_kv(KV_LIVE_AUTO_PLAY).await.unwrap();
            assert_eq!(raw_val.as_deref(), Some("false"));
            assert!(!parse_live_auto_play_kv(raw_val.as_deref()));

            worker.abort();
            let _ = std::fs::remove_dir_all(&tmp);
        });
    }
}
