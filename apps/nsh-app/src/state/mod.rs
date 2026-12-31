//! Global reactive `AppStore` connecting NSH signals to `crates/core-*`
//! asynchronous workflows running on a dedicated Tokio runtime.

pub mod demo;
pub mod lan_push;
pub mod privacy;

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
    DEFAULT_PROBE_CONCURRENCY, DEFAULT_PROBE_TIMEOUT, EpgCache, ParsedXmltv, fetch_epg_for_channel,
    fetch_playlist_with_headers, fetch_xmltv_epg, is_per_channel_epg_url, parse_playlist,
    probe_channels_with_headers,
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
    KvBatchOp, RollingLogStore, Storage, WebDavSyncClient, WebDavSyncConfig, load_webdav_config,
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
use url::Url;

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

fn validate_path_escapes(path: &str) -> Option<()> {
    let bytes = path.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'%' {
            let pair = bytes.get(i + 1..i + 3)?;
            if !pair.iter().all(u8::is_ascii_hexdigit)
                || pair == b"00"
                || pair.eq_ignore_ascii_case(b"2f")
                || pair.eq_ignore_ascii_case(b"5c")
            {
                return None;
            }
        }
    }
    Some(())
}

/// Only URI inputs are decoded. Picker and history paths are already filesystem
/// names and may contain a literal percent sequence, including "%20".
pub fn decode_dropped_file_uri(raw: &str) -> Option<PathBuf> {
    if !raw.get(..8)?.eq_ignore_ascii_case("file:///")
        && !raw
            .get(..17)
            .is_some_and(|p| p.eq_ignore_ascii_case("file://localhost/"))
    {
        return None;
    }
    // Dot-segment normalization can erase invalid escapes before we see url.path().
    validate_path_escapes(raw.split(['?', '#']).next()?)?;
    let url = Url::parse(raw).ok()?;
    if raw.as_bytes().get(8) == Some(&b'/')
        || url.host_str().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.contains(['\0', '\\', '\n', '\r', '\t'])
        || url.path().starts_with("//")
    {
        return None;
    }
    validate_path_escapes(url.path())?;
    let path = url.to_file_path().ok()?;
    let text = path.to_str()?;
    // A Windows file URI can also be received by a non-Windows drop provider.
    if let [b'/', drive, b':', b'/', ..] = text.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        return Some(PathBuf::from(text[1..].replace('/', r"\")));
    }
    Some(path)
}

#[test]
fn file_drop_decodes_once_to_picker_and_history_spelling() {
    for (uri, picker) in [
        ("file:///C:/Videos/demo.mp4", r"C:\Videos\demo.mp4"),
        (
            "file:///C:/%E6%88%91%E7%9A%84%20%E8%A7%86%E9%A2%91/a%231%2520.mp4",
            r"C:\我的 视频\a#1%20.mp4",
        ),
        #[cfg(not(windows))]
        ("file:///tmp/a%20b%231.mp4", "/tmp/a b#1.mp4"),
    ] {
        let path = decode_dropped_file_uri(uri).unwrap();
        assert_eq!(path.to_str(), Some(picker));
        assert_eq!(
            PathBuf::from(path.to_string_lossy().into_owned()),
            PathBuf::from(picker)
        );
    }
}

#[test]
fn file_drop_rejects_invalid_escape_in_dot_segment_before_normalization() {
    for escape in ["%00", "%", "%1", "%xx", "%2F", "%5c"] {
        assert_eq!(
            decode_dropped_file_uri(&format!("file:///C:/bad{escape}/../movie.mp4")),
            None
        );
    }
    let path = decode_dropped_file_uri("file:///C:/a%2520b.mp4").unwrap();
    assert_eq!(path.to_string_lossy(), r"C:\a%20b.mp4");
}

#[test]
fn file_drop_rejects_nonlocal_and_malformed_uris_without_raw_fallback() {
    for uri in [
        "file://nas/media/a%20b.mkv",
        "file://%zz/bad",
        "https://example.com/video.mp4",
        "file:relative",
        "file:///tmp/a%zz",
        "file:///tmp/a%00.mp4",
        "file:///tmp/%FF",
        "file:///tmp/a#bad",
        "file:///tmp/a?bad",
        "file:////nas/share",
    ] {
        assert_eq!(decode_dropped_file_uri(uri), None, "{uri}");
    }
}

/// R8-HIG-02 + R8-HIG-03: Per-media-ID versioned unsaved watch history snapshot retained when
/// exit progress flush fails, protected against cross-video clobbering, delete/clear resurrection,
/// and stale retry overwrites.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingUnsavedHistoryEntry {
    pub version: u64,
    pub record: WatchHistory,
}

#[derive(Debug, Default)]
pub struct UnsavedHistoryStore {
    next_ver: u64,
    clear_epoch: u64,
    entries: HashMap<String, PendingUnsavedHistoryEntry>,
    deleted_at_ver: HashMap<String, u64>,
}

impl UnsavedHistoryStore {
    pub fn current_ver(&self) -> u64 {
        self.next_ver
    }

    pub fn record_failed_flush(&mut self, record: WatchHistory) -> u64 {
        self.next_ver = self.next_ver.wrapping_add(1);
        let ver = self.next_ver;
        self.entries.insert(
            record.id.clone(),
            PendingUnsavedHistoryEntry {
                version: ver,
                record,
            },
        );
        ver
    }

    /// Clears ONLY `media_id` and ONLY if its pending entry is no newer than `flushed_at_ver` (R8-HIG-03).
    pub fn record_successful_flush(&mut self, media_id: &str, flushed_at_ver: u64) {
        if self
            .entries
            .get(media_id)
            .is_some_and(|e| e.version <= flushed_at_ver)
        {
            self.entries.remove(media_id);
        }
    }

    /// Tombstones `media_id` after SQLite deletion succeeds so neither list merge nor a late retry
    /// can resurrect the deleted record (R8-HIG-02).
    pub fn record_delete_single(&mut self, media_id: &str) -> u64 {
        self.next_ver = self.next_ver.wrapping_add(1);
        let ver = self.next_ver;
        self.entries.remove(media_id);
        self.deleted_at_ver.insert(media_id.to_string(), ver);
        ver
    }

    /// Invalidates ALL prior pending unsaved records after SQLite Clear All succeeds (R8-HIG-02).
    pub fn record_clear_all(&mut self) -> u64 {
        self.next_ver = self.next_ver.wrapping_add(1);
        let ver = self.next_ver;
        self.clear_epoch = ver;
        self.entries.clear();
        self.deleted_at_ver.clear();
        ver
    }

    /// Returns the record to write ONLY when `expected_ver` is still the live, undeleted,
    /// un-cleared version for `media_id` (R8-HIG-02 + R8-HIG-03).
    pub fn take_if_retry_valid(&self, media_id: &str, expected_ver: u64) -> Option<WatchHistory> {
        if expected_ver <= self.clear_epoch {
            return None;
        }
        if self.deleted_at_ver.get(media_id).copied().unwrap_or(0) >= expected_ver {
            return None;
        }
        self.entries
            .get(media_id)
            .filter(|e| e.version == expected_ver)
            .map(|e| e.record.clone())
    }

    pub fn complete_retry(&mut self, media_id: &str, expected_ver: u64) -> bool {
        if self
            .entries
            .get(media_id)
            .is_some_and(|e| e.version == expected_ver)
        {
            self.entries.remove(media_id);
            true
        } else {
            false
        }
    }

    pub fn get_for_media(&self, site_key: &str, vod_id: &str) -> Option<WatchHistory> {
        let id = core_model::media_record_id(site_key, vod_id);
        self.entries.get(&id).map(|e| e.record.clone())
    }

    pub fn snapshot_sorted(&self) -> Vec<PendingUnsavedHistoryEntry> {
        let mut out: Vec<PendingUnsavedHistoryEntry> = self.entries.values().cloned().collect();
        out.sort_by(|a, b| {
            b.record
                .updated_at
                .cmp(&a.record.updated_at)
                .then_with(|| b.version.cmp(&a.version))
        });
        out
    }
}

type SetPausedReply = (
    u64,
    bool,
    bool,
    PlayerState,
    u64,
    bool,
    Result<Vec<WatchHistory>, String>,
    Option<String>,
    Option<String>,
    Vec<PendingUnsavedHistoryEntry>,
);

type SeekReply = (
    u64,
    u64,
    PlayerState,
    bool,
    bool,
    Result<Vec<WatchHistory>, String>,
    Option<String>,
    Option<String>,
    Vec<PendingUnsavedHistoryEntry>,
);

type UnsavedUiUpdate = (Vec<PendingUnsavedHistoryEntry>, Option<WatchHistory>);

/// R8-HIG-03 + R9-HIG-04: Reconciles any `PlayerController` storage flush outcome (`load_vod`,
/// `switch_source`, `pause_split`, `seek_split`, `on_progress_tick`) into the versioned
/// per-media-ID `UnsavedHistoryStore` so same-media cross-episode loads clear stale drafts and
/// storage write failures always record the newer failed snapshot.
fn reconcile_controller_flush(
    unsaved: &std::sync::Mutex<UnsavedHistoryStore>,
    ver_before: u64,
    outcome: Option<Result<WatchHistory, (WatchHistory, String)>>,
) -> (bool, Option<String>) {
    match outcome {
        Some(Ok(rec)) => {
            unsaved
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_successful_flush(&rec.id, ver_before);
            (true, None)
        }
        Some(Err((rec, err))) => {
            unsaved
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_failed_flush(rec);
            (false, Some(err))
        }
        None => (false, None),
    }
}

/// R10-HIG-01 + R12-HIG-01: Returns `true` ONLY for valid HTTP/HTTPS URLs eligible for
/// `LocalMediaProxy` wrapping (shared `url::Url`-backed helper, panic-free on arbitrary Unicode).
fn is_http_or_https_url(url: &str) -> bool {
    core_player::is_http_or_https_url(url)
}

fn external_subtitle_track(raw: &str) -> Option<core_model::SubtitleTrack> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || rest.starts_with('/')
        || raw.contains(['\r', '\n', '\t'])
    {
        return None;
    }
    let parsed = core_player::parse_http_or_https_url(raw)?;
    let name = rest
        .split(['?', '#'])
        .next()?
        .rsplit_once('/')
        .map(|(_, name)| name)
        .filter(|name| !name.is_empty())
        .unwrap_or("网络字幕");
    Some(core_model::SubtitleTrack {
        url: parsed.to_string(),
        name: name.to_owned(),
        lang: None,
        format: None,
    })
}

fn classify_resolved_stream_bridge_pin(
    url: &str,
    expected_bridge_origin: Option<&str>,
    expected_bridge_gen: u64,
    live_bridge_gen: u64,
    runtime_connected: bool,
) -> Result<Option<String>, String> {
    core_spider::classify_resolved_stream_bridge_pin(
        url,
        expected_bridge_origin,
        expected_bridge_gen,
        live_bridge_gen,
        runtime_connected,
    )
}

/// R9-HIG-01 + R10-HIG-02/04/09: Immutable playback session identity & re-resolve target captured
/// when a VOD stream commits, carrying its full `detail_snapshot` + `source_episodes` so Desktop
/// mini-player renewal, auto-next-episode, and restore-window NEVER touch a browsed Film B!
#[derive(Debug, Clone)]
pub struct ActiveVodPlayTarget {
    pub stream_gen: u64,
    pub repo_gen: u64,
    pub detail_snapshot: VodDetail,
    pub source_episodes: Vec<Episode>,
    pub site: SiteConfig,
    pub vod_id: String,
    pub title: String,
    pub poster: String,
    pub play_flag: String,
    pub episode_index: usize,
    pub episode: Episode,
    pub repo_parses: Vec<core_model::ParseConfig>,
    pub pinned_bridge_authority: Option<String>,
    pub bridge_origin_at_resolve: Option<String>,
    pub bridge_gen: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalNoticeStage {
    AwaitingLoad,
    AwaitingPosition,
}

/// R9-HIG-09: Tracks a renewed native stream through `AwaitingLoad -> AwaitingPosition` so
/// "已续签播放票据并续播" is ONLY announced after real playback progress converges!
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRenewalNotice {
    pub stream_gen: u64,
    pub target_pos_ms: u64,
    pub stage: RenewalNoticeStage,
    pub remux_preseeked: bool,
}

struct RenewalReceipt {
    paused: bool,
    state: PlayerState,
    position: u64,
    pause_seq: u64,
    seek_seq: u64,
    backend_error: Option<String>,
    flush_error: Option<String>,
}

enum BridgeRenewalOutcome {
    Ok {
        new_stream_gen: u64,
        url: String,
        proxied: String,
        headers: HashMap<String, String>,
        pinned_auth: Option<String>,
        receipt: Box<RenewalReceipt>,
    },
    Disconnected(String),
    Superseded,
    Err(String),
}

type PauseAndFlushReply = (
    bool,
    PlayerState,
    u64,
    Result<Vec<WatchHistory>, String>,
    Option<String>,
    Vec<PendingUnsavedHistoryEntry>,
);

type RetryHistoryReply = (
    bool,
    Result<Vec<WatchHistory>, String>,
    Option<String>,
    Vec<PendingUnsavedHistoryEntry>,
);

type DeleteHistoryReply = (
    Result<(), String>,
    Result<Vec<WatchHistory>, String>,
    Vec<PendingUnsavedHistoryEntry>,
);

type ClearHistoryReply = (Result<(), String>, Vec<PendingUnsavedHistoryEntry>);

enum ProgressUpdate {
    Tick(u64, u64),
    Flush,
    Markers((String, String), u64, u64, u64, oneshot::Sender<bool>),
}

fn matches_audio_track(
    a: &core_player::AudioTrackOption,
    b: &core_player::AudioTrackOption,
) -> bool {
    a.id == b.id && a.lang == b.lang && a.title == b.title
}

fn matches_session(
    series: &Option<(String, String)>,
    ctrl: &PlayerController<DesktopPlayerBackend>,
) -> bool {
    match (series, ctrl.session()) {
        (Some((site, vod)), Some(session)) => session.site_key == *site && session.vod_id == *vod,
        (None, None) => ctrl.current_stream().is_some_and(|stream| stream.is_live),
        _ => false,
    }
}

enum PlaybackCommand {
    ListAudio {
        stream_gen: u64,
        reply: oneshot::Sender<Vec<core_player::AudioTrackOption>>,
    },
    SelectAudio {
        stream_gen: u64,
        expected: core_player::AudioTrackOption,
        reply: oneshot::Sender<Vec<core_player::AudioTrackOption>>,
    },
    SetPaused {
        replay: bool,
        series: Option<(String, String)>,
        stream_gen: u64,
        paused: bool,
        op_seq: u64,
        history_limit: usize,
        reply: oneshot::Sender<SetPausedReply>,
    },
    Seek {
        series: Option<(String, String)>,
        stream_gen: u64,
        target_ms: u64,
        op_seq: u64,
        history_limit: usize,
        reply: oneshot::Sender<SeekReply>,
    },
    ProgressTick {
        series: Option<(String, String)>,
        stream_gen: u64,
        update: ProgressUpdate,
    },
    /// R10-HIG-06: Polls real `libmpv` playback position/duration on a timer so long natural
    /// playback updates UI position, periodic history, and renewal resume points accurately.
    PollMpvClock {
        stream_gen: u64,
        status_only: bool,
        reply: oneshot::Sender<(u64, u64, PlayerState, core_player::ProgressAction)>,
    },
    PauseAndFlush {
        expected_gen: u64,
        is_live_leave: bool,
        history_limit: usize,
        reply: oneshot::Sender<PauseAndFlushReply>,
    },
    RetrySaveHistory {
        media_id: String,
        expected_ver: u64,
        history_limit: usize,
        reply: oneshot::Sender<RetryHistoryReply>,
    },
    DeleteHistory {
        site_key: String,
        vod_id: String,
        history_limit: usize,
        reply: oneshot::Sender<DeleteHistoryReply>,
    },
    ClearHistory {
        reply: oneshot::Sender<ClearHistoryReply>,
    },
    Barrier {
        reply: oneshot::Sender<()>,
    },
}

/// R2-HIG-05 + HIG-10: Exact action that triggered a JAR QR authorization prompt so
/// "关闭并重试" replays the exact requested episode/detail/site/page instead of a stale selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingJarRetry {
    PlayEpisode {
        repo_gen: u64,
        play_seq: u64,
        site_key: String,
        vod_id: String,
        play_flag: String,
        episode_index: usize,
        episode: Episode,
    },
    LoadDetail {
        repo_gen: u64,
        detail_seq: u64,
        site_key: String,
        vod_id: String,
    },
    LoadHome {
        repo_gen: u64,
        site_seq: u64,
        cat_seq: u64,
        site_key: String,
    },
    LoadCategory {
        repo_gen: u64,
        site_seq: u64,
        cat_seq: u64,
        site_key: String,
        tid: String,
    },
    LoadCategoryPage {
        repo_gen: u64,
        site_key: String,
        tid: String,
        page: u32,
        site_seq: u64,
        cat_seq: u64,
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

    #[cfg(test)]
    fn on_stream_loaded(&self) -> u64 {
        self.on_stream_loaded_with_threshold(2_001)
    }

    fn on_stream_loaded_with_threshold(&self, min_seek_ms: u64) -> u64 {
        self.awaiting_load_until_ms
            .store(0, std::sync::atomic::Ordering::Release);
        let resume = self
            .pending_resume_ms
            .swap(0, std::sync::atomic::Ordering::AcqRel);
        if resume >= min_seek_ms {
            self.arm_seek_guard(resume, 1_500);
        }
        resume
    }

    /// R9-HIG-03: Updates (or clears to 0) the pending initial resume position when the user
    /// manually seeks BEFORE `on_load` fires so the deferred initial seek NEVER reverts the user!
    fn update_pending_resume_on_user_seek(&self, target_ms: u64) {
        if self
            .awaiting_load_until_ms
            .load(std::sync::atomic::Ordering::Acquire)
            > 0
        {
            self.pending_resume_ms
                .store(target_ms, std::sync::atomic::Ordering::Release);
        }
    }

    fn clear_seek_guard(&self) {
        self.seek_guard_until_ms
            .store(0, std::sync::atomic::Ordering::Release);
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

/// Committed under the controller lock, independent of any newer candidate
/// that is only resolving. The URL is the effective backend URL (possibly proxied).
#[derive(Clone, PartialEq, Eq)]
struct CommittedVod {
    generation: u64,
    // Ticket renewals change the stream generation and URL but keep this identity.
    session_id: u64,
    repo_gen: u64,
    site: String,
    vod: String,
    flag: String,
    episode: i32,
    url: String,
}

impl CommittedVod {
    fn matches(&self, ctrl: &PlayerController<DesktopPlayerBackend>) -> bool {
        ctrl.session().is_some_and(|session| {
            session.site_key == self.site
                && session.vod_id == self.vod
                && session.play_flag == self.flag
                && session.episode_index == self.episode
        }) && ctrl
            .current_stream()
            .is_some_and(|s| !s.is_live && s.url == self.url)
    }
}

#[derive(Default)]
struct LiveLifecycleState {
    last_committed_vod: Option<CommittedVod>,
    live_req_seq: u64,
    controller_is_live: bool,
    live_stream_gen: u64,
}

const KV_LIVE_AUTO_PLAY: &str = "live_auto_play";
const KV_PLAYER_BACKGROUND_PLAYBACK: &str = "player_background_playback_enabled";

fn demo_vod_duration(demo: Option<&str>, site_api: &str, stream: &str) -> u64 {
    let Some(base) = demo.and_then(|url| url.strip_suffix("/config.json")) else {
        return 0;
    };
    if site_api == format!("{base}/cms/json")
        && ["https://cdn.example.com/", "https://fast.example.com/"]
            .iter()
            .any(|prefix| stream.starts_with(prefix))
    {
        2_700_000
    } else {
        0
    }
}

/// Stable series-level marker key shared by every episode of a VOD series.
fn series_skip_marker_key(site_key: &str, vod_id: &str) -> String {
    format!("skip_markers::{site_key}::{vod_id}")
}

/// Encodes intro/outro marker values in a tiny forward-compatible KV payload.
fn encode_skip_markers(intro_ms: u64, outro_ms: u64) -> String {
    format!("{intro_ms}\n{outro_ms}")
}

/// Parses malformed or legacy marker values safely. A missing/invalid field is zero.
fn parse_skip_markers(raw: Option<&str>) -> (u64, u64) {
    let mut it = raw.unwrap_or_default().lines();
    // WatchHistory stores milliseconds as signed SQLite integers.
    let mut next = || {
        it.next()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0)
            .max(0) as u64
    };
    (next(), next())
}

fn should_pause_ios_playback(
    user_paused: bool,
    background_audio: bool,
    native_controls: bool,
) -> bool {
    !user_paused && !background_audio && !native_controls
}

fn parse_bool_kv(raw: Option<&str>, default: bool) -> bool {
    match raw {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        _ => default,
    }
}

async fn load_skip_markers(
    storage: &Storage,
    site: &str,
    vod: &str,
    history: Option<&WatchHistory>,
) -> (u64, u64) {
    match storage.get_kv(&series_skip_marker_key(site, vod)).await {
        Ok(Some(value)) => parse_skip_markers(Some(&value)),
        _ => history
            .map(|h| (h.intro_skip_ms.max(0) as u64, h.outro_skip_ms.max(0) as u64))
            .unwrap_or_default(),
    }
}

fn parse_live_auto_play_kv(raw: Option<&str>) -> bool {
    raw.map(|v| v != "false" && v != "0").unwrap_or(true)
}

fn format_live_auto_play_kv(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

/// RAII guard ensuring every Live catalog loader (cascade, single-source, or local import)
/// releases `live_catalog_loading` on EVERY exit path when it is still the active catalog seq (R3-02).
struct CatalogLoadGuard {
    cancel: core_live::Cancellation,
    rt: Arc<StoreRuntime>,
    seq: u64,
}

impl Drop for CatalogLoadGuard {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.rt.finish_live_catalog_load(self.seq);
    }
}

#[derive(Default)]
struct BridgeRuntimeState {
    conn_gen: u64,
    desired_connected: bool,
    runtime_connected: bool,
}

#[derive(Default)]
struct SpiderPoolState {
    pool_gen: u64,
    engines: HashMap<String, Arc<dyn core_spider::SpiderEngine>>,
}

type BridgeDiskState = (String, Option<String>, Option<String>);

#[derive(Debug, Clone)]
enum BridgeLoadOutcome {
    Connected {
        url: String,
        has_pin: bool,
    },
    Empty {
        has_orphan_pin: bool,
    },
    NeedsLegacyBinding {
        url: String,
    },
    /// R5-HIG-02: Non-empty `remote_jar_bridge_pin_url` conflicts with `remote_jar_bridge_url` ->
    /// distinct from legacy missing binding (never expose dead "确认绑定当前节点" button!).
    BindingConflict {
        url: String,
    },
    ReadFailed(String),
    Superseded,
}

type BridgeSavePrep =
    Result<(Vec<KvBatchOp>, Option<String>), (String, bool, Result<BridgeDiskState, String>)>;
type BridgeSaveReply =
    Result<(String, bool, bool, bool), (String, bool, bool, Result<BridgeDiskState, String>)>;
type BridgeConfirmBindReply =
    Result<(String, bool, bool), (String, bool, bool, Result<BridgeDiskState, String>)>;
type BridgeClearPinReply =
    Result<(bool, bool, Option<String>), (String, bool, Result<BridgeDiskState, String>)>;
type BridgeForgetReply = Result<(), (String, bool, Result<BridgeDiskState, String>)>;

enum BridgeOp {
    Load {
        expected_cfg_seq: u64,
        expected_conn_gen: u64,
        reply: oneshot::Sender<BridgeLoadOutcome>,
    },
    Save {
        canonical_url: String,
        canonical_origin: String,
        raw_pin: String,
        cfg_seq: u64,
        conn_gen: u64,
        reply: oneshot::Sender<BridgeSaveReply>,
    },
    ConfirmLegacyBind {
        canonical_url: String,
        canonical_origin: String,
        cfg_seq: u64,
        conn_gen: u64,
        reply: oneshot::Sender<BridgeConfirmBindReply>,
    },
    ClearPin {
        cfg_seq: u64,
        expected_conn_gen: u64,
        reply: oneshot::Sender<BridgeClearPinReply>,
    },
    Forget {
        conn_gen: u64,
        reply: oneshot::Sender<BridgeForgetReply>,
    },
    #[cfg(test)]
    Barrier { reply: oneshot::Sender<()> },
}

struct StoreRuntime {
    storage: Storage,
    logs: RollingLogStore,
    epg_cache: Arc<EpgCache>,
    epg_templates: std::sync::Mutex<Vec<String>>,
    epg_commit_lock: std::sync::Mutex<()>,
    channel_lookup: std::sync::Mutex<core_live::Cancellation>,
    player: Arc<AsyncMutex<PlayerController<DesktopPlayerBackend>>>,
    playback_cmd_tx: mpsc::UnboundedSender<PlaybackCommand>,
    /// Transport commands (Pause/Play/Replay) have their own sequence. Ordinary seeks must not
    /// invalidate a pending transport failure reply.
    transport_op_seq: std::sync::atomic::AtomicU64,
    /// Position commands have an independent sequence and only supersede older seeks.
    seek_op_seq: std::sync::atomic::AtomicU64,
    /// R9-HIG-03: Live user pause/seek intent counters updated synchronously in `toggle_play_pause`
    /// and `seek_relative` so in-flight ticket renewals ALWAYS honor newer pause/resume/seek input.
    latest_intent_pause_seq: std::sync::atomic::AtomicU64,
    latest_intent_paused: Arc<std::sync::atomic::AtomicBool>,
    latest_intent_seek_seq: std::sync::atomic::AtomicU64,
    latest_intent_pos_ms: std::sync::atomic::AtomicU64,
    /// R10-HIG-05: Monotonic VOD exit/stop counter checked both before AND after `load_vod`/
    /// `switch_source` while still holding `player` lock so exiting mid-flush pauses libmpv cleanly!
    vod_exit_gen: std::sync::atomic::AtomicU64,
    stream_gen: Arc<std::sync::atomic::AtomicU64>,
    /// R8-HIG-03: Strict commit serializer for all watch-history SQLite writes + `unsaved_histories`
    /// transitions (always acquired AFTER `player` when both are needed, NEVER reverse!).
    history_commit_lock: Arc<AsyncMutex<()>>,
    /// R10-HIG-13: Delivers background `ProgressTick` / `PollMpvClock` unsaved-history transitions
    /// to mounted UI history views whenever the unsaved set changes or auto-saves.
    unsaved_ui_rx: std::sync::Mutex<Option<mpsc::UnboundedReceiver<UnsavedUiUpdate>>>,
    progress_guard: NativeProgressGuard,
    media_proxy: Option<LocalMediaProxy>,
    backend_name: String,
    demo_url: AsyncMutex<Option<String>>,
    /// R3-HIG-06 + R4-HIG-10: Generation-tagged LAN push server handle and synchronous background-mode flag.
    lan_push_handle: AsyncMutex<Option<(u64, lan_push::LanPushHandle)>>,
    lan_push_gen: std::sync::atomic::AtomicU64,
    lan_push_keep_bg: std::sync::Mutex<Option<(u64, Arc<std::sync::atomic::AtomicBool>)>>,
    /// HIG-23 + R4-HIG-08 + R5-HIG-02 + R5-HIG-10: Single ordered FIFO bridge transaction queue +
    /// single `bridge_runtime_lock` critical section covering intent check, runtime publication,
    /// disconnect revocation, and generation-stamped `spider_pool` invalidation.
    bridge_op_tx: mpsc::UnboundedSender<BridgeOp>,
    bridge_config_seq: Arc<std::sync::atomic::AtomicU64>,
    bridge_runtime_lock: Arc<std::sync::Mutex<BridgeRuntimeState>>,
    spider_pool: Arc<std::sync::Mutex<SpiderPoolState>>,
    storage_open_warning: Option<String>,
    repo_gen: std::sync::atomic::AtomicU64,
    play_seq: std::sync::atomic::AtomicU64,
    // Serializes cancellation with the last synchronous admission check, never I/O.
    active_switches: std::sync::Mutex<Vec<SwitchEntry>>,
    output_suspended: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    resolve_gate: std::sync::Mutex<Option<TestPlaybackGate>>,
    #[cfg(test)]
    publication_gate: std::sync::Mutex<Option<TestPlaybackGate>>,
    live_lifecycle: std::sync::Mutex<LiveLifecycleState>,
    live_catalog_seq: std::sync::atomic::AtomicU64,
    catalog_cancel: std::sync::Mutex<core_live::Cancellation>,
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
    pending_jar_qr_polls: std::sync::Mutex<Vec<(PendingJarRetry, Vec<String>)>>,
    unsaved_histories: Arc<std::sync::Mutex<UnsavedHistoryStore>>,
    physical_pause_epoch: std::sync::atomic::AtomicU64,
    native_force_pause: NativePause,
    native_control_probe: Arc<dyn Fn(&str) -> NativePlaybackControlStatus + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePlaybackControlStatus {
    Paused,
    Waiting,
    Playing,
    Unknown,
}

#[cfg(any(test, target_os = "ios"))]
mod ios_native;

#[cfg(test)]
type TestPlaybackGate = (oneshot::Sender<()>, oneshot::Receiver<bool>);

type PauseValidity = Arc<dyn Fn() -> bool + Send + Sync>;
type NativePause = Arc<dyn Fn(&str, PauseValidity) -> bool + Send + Sync>;

#[derive(Clone, PartialEq)]
struct PhysicalPause {
    deadline: std::time::Instant,
    attempts_left: u8,
    is_retry: bool,
    generation: u64,
    mount_gen: u64,
    url: String,
    intent: u64,
    epoch: u64,
}

fn default_native_force_pause() -> NativePause {
    #[cfg(target_os = "ios")]
    {
        Arc::new(ios_native::force_pause)
    }
    #[cfg(not(target_os = "ios"))]
    {
        Arc::new(|_, _| true)
    }
}

fn default_native_control_probe() -> Arc<dyn Fn(&str) -> NativePlaybackControlStatus + Send + Sync>
{
    #[cfg(target_os = "ios")]
    {
        Arc::new(ios_native::probe)
    }
    #[cfg(not(target_os = "ios"))]
    {
        Arc::new(|_| NativePlaybackControlStatus::Unknown)
    }
}

impl StoreRuntime {
    fn current_stream_gen(&self) -> u64 {
        self.stream_gen.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn current_vod_exit_gen(&self) -> u64 {
        self.vod_exit_gen.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bump_vod_exit_gen(&self) -> u64 {
        self.vod_exit_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .wrapping_add(1)
    }

    fn switches(&self) -> std::sync::MutexGuard<'_, Vec<SwitchEntry>> {
        self.active_switches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    async fn await_test_resolution(&self) -> Result<(), String> {
        let gate = self.resolve_gate.lock().unwrap().take();
        if let Some((arrived, release)) = gate {
            let _ = arrived.send(());
            if !release.await.unwrap_or(false) {
                return Err("resolution rejected".into());
            }
        }
        Ok(())
    }

    fn renewal_is_current(&self, repo: u64, stream: u64, exit: u64) -> bool {
        self.repo_gen.load(std::sync::atomic::Ordering::Acquire) == repo
            && self.current_stream_gen() == stream
            && self.current_vod_exit_gen() == exit
    }

    fn admit_play(&self, request: u64) -> bool {
        let mut switches = self.switches();
        if self.play_seq.load(std::sync::atomic::Ordering::Acquire) != request {
            return false;
        }
        let Some(entry) = switches
            .iter_mut()
            .find(|entry| entry.kind == SwitchKind::CrossStream { play_seq: request })
        else {
            return false;
        };
        entry.admitted = true;
        true
    }

    fn cancel_uncommitted_play(&self, request: u64) -> bool {
        let switches = self.switches();
        !switches
            .iter()
            .any(|e| e.admitted && e.kind == SwitchKind::CrossStream { play_seq: request })
            && self
                .play_seq
                .compare_exchange(
                    request,
                    request.wrapping_add(1),
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                )
                .is_ok()
    }

    fn start_paused(&self) -> bool {
        self.latest_user_paused()
            || self
                .output_suspended
                .load(std::sync::atomic::Ordering::Acquire)
    }

    fn record_user_pause_intent(&self, paused: bool) -> u64 {
        self.latest_intent_paused
            .store(paused, std::sync::atomic::Ordering::Release);
        self.latest_intent_pause_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1)
    }

    fn current_pause_intent_seq(&self) -> u64 {
        self.latest_intent_pause_seq
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn latest_user_paused(&self) -> bool {
        self.latest_intent_paused
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn record_user_seek_intent(&self, pos_ms: u64) -> u64 {
        self.latest_intent_pos_ms
            .store(pos_ms, std::sync::atomic::Ordering::Release);
        self.latest_intent_seek_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1)
    }

    fn current_seek_intent_seq(&self) -> u64 {
        self.latest_intent_seek_seq
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn latest_user_pos_ms(&self) -> u64 {
        self.latest_intent_pos_ms
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn bump_stream_gen(&self) -> u64 {
        self.stream_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// Synchronously enqueues a FIFO barrier on `playback_cmd_tx` at the exact moment a UI action
    /// starts, so history reads/deletes/clears wait for all prior queued progress flushes (R4-HIG-07).
    fn enqueue_playback_barrier(&self) -> Option<oneshot::Receiver<()>> {
        let (tx, rx) = oneshot::channel();
        if self
            .playback_cmd_tx
            .send(PlaybackCommand::Barrier { reply: tx })
            .is_ok()
        {
            Some(rx)
        } else {
            None
        }
    }

    /// Waits for all previously queued FIFO playback commands (`Seek`, `SetPaused`, `PauseAndFlush`,
    /// `RetrySaveHistory`, `DeleteHistory`, `ClearHistory`) to finish cleanly.
    async fn drain_playback_queue(&self) {
        if let Some(rx) = self.enqueue_playback_barrier() {
            let _ = rx.await;
        }
    }

    async fn resume_history(&self, site: &str, vod: &str) -> Option<WatchHistory> {
        let saved = self.storage.get_history(site, vod).await.ok().flatten();
        self.get_unsaved_history(site, vod)
            .filter(|pending| {
                saved
                    .as_ref()
                    .is_none_or(|row| pending.updated_at >= row.updated_at)
            })
            .or(saved)
    }

    fn get_unsaved_history(&self, site_key: &str, vod_id: &str) -> Option<WatchHistory> {
        self.unsaved_histories
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_for_media(site_key, vod_id)
    }

    fn snapshot_unsaved_histories(&self) -> Vec<PendingUnsavedHistoryEntry> {
        self.unsaved_histories
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot_sorted()
    }

    fn clear_spider_pool_inner(pool: &std::sync::Mutex<SpiderPoolState>) {
        if let Ok(mut guard) = pool.lock() {
            guard.pool_gen = guard.pool_gen.wrapping_add(1);
            guard.engines.clear();
        }
    }

    fn current_bridge_conn_gen(&self) -> u64 {
        self.bridge_runtime_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .conn_gen
    }

    fn is_bridge_runtime_connected(&self) -> bool {
        self.bridge_runtime_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .runtime_connected
    }

    fn begin_bridge_connect_intent(&self) -> u64 {
        let mut st = self
            .bridge_runtime_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.conn_gen = st.conn_gen.wrapping_add(1);
        st.desired_connected = true;
        st.conn_gen
    }

    /// R4-HIG-08: Atomically bumps `conn_gen`, clears `desired_connected`, revokes the global
    /// bridge slot, and invalidates `spider_pool` inside ONE critical section so no in-flight
    /// Save / ClearPin / Load can slip between intent check and runtime publication.
    fn disconnect_bridge_runtime_atomic(&self) -> u64 {
        let mut st = self
            .bridge_runtime_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.conn_gen = st.conn_gen.wrapping_add(1);
        st.desired_connected = false;
        st.runtime_connected = false;
        core_spider::set_remote_jar_bridge(None, None);
        Self::clear_spider_pool_inner(&self.spider_pool);
        st.conn_gen
    }

    /// HIG-23 + R4-HIG-08 + R5-HIG-02 + R5-HIG-10: Spawns the single ordered FIFO bridge worker
    /// executing all bridge SQLite reads/transactions strictly in user-click order.
    fn spawn_bridge_worker(
        rt_handle: &tokio::runtime::Handle,
        storage: Storage,
        bridge_config_seq: Arc<std::sync::atomic::AtomicU64>,
        bridge_runtime_lock: Arc<std::sync::Mutex<BridgeRuntimeState>>,
        spider_pool: Arc<std::sync::Mutex<SpiderPoolState>>,
    ) -> mpsc::UnboundedSender<BridgeOp> {
        let (tx, mut rx) = mpsc::unbounded_channel::<BridgeOp>();
        rt_handle.spawn(async move {
            while let Some(op) = rx.recv().await {
                match op {
                    BridgeOp::Load {
                        expected_cfg_seq,
                        expected_conn_gen,
                        reply,
                    } => {
                        let outcome = match AppStore::read_persisted_bridge_state_from(&storage)
                            .await
                        {
                            Err(err) => {
                                let mut st = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if bridge_config_seq
                                    .load(std::sync::atomic::Ordering::Acquire)
                                    == expected_cfg_seq
                                    && st.conn_gen == expected_conn_gen
                                {
                                    st.desired_connected = false;
                                    st.runtime_connected = false;
                                    core_spider::set_remote_jar_bridge(None, None);
                                    Self::clear_spider_pool_inner(&spider_pool);
                                    BridgeLoadOutcome::ReadFailed(err)
                                } else {
                                    BridgeLoadOutcome::Superseded
                                }
                            }
                            Ok((url, pin, pin_url)) => {
                                if url.trim().is_empty() {
                                    let mut st = bridge_runtime_lock
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    if bridge_config_seq
                                        .load(std::sync::atomic::Ordering::Acquire)
                                        == expected_cfg_seq
                                        && st.conn_gen == expected_conn_gen
                                    {
                                        st.desired_connected = false;
                                        st.runtime_connected = false;
                                        core_spider::set_remote_jar_bridge(None, None);
                                        Self::clear_spider_pool_inner(&spider_pool);
                                        BridgeLoadOutcome::Empty {
                                            has_orphan_pin: pin.is_some(),
                                        }
                                    } else {
                                        BridgeLoadOutcome::Superseded
                                    }
                                } else {
                                    match core_spider::parse_and_normalize_bridge_url(&url) {
                                        Err(parse_err) => {
                                            let mut st = bridge_runtime_lock
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            if bridge_config_seq
                                                .load(std::sync::atomic::Ordering::Acquire)
                                                == expected_cfg_seq
                                                && st.conn_gen == expected_conn_gen
                                            {
                                                st.desired_connected = false;
                                                st.runtime_connected = false;
                                                core_spider::set_remote_jar_bridge(None, None);
                                                Self::clear_spider_pool_inner(&spider_pool);
                                                BridgeLoadOutcome::ReadFailed(parse_err)
                                            } else {
                                                BridgeLoadOutcome::Superseded
                                            }
                                        }
                                        Ok((canonical_url, _)) => {
                                            if pin.is_some()
                                                && !AppStore::pin_belongs_to_bridge_node(
                                                    pin_url.as_deref(),
                                                    &canonical_url,
                                                )
                                            {
                                                // R5-HIG-02: Distinguish missing legacy binding (None)
                                                // vs conflicting explicit binding (Some(other)) —
                                                // BOTH fail closed without auto-connecting!
                                                let is_conflict = pin_url.is_some();
                                                let mut st = bridge_runtime_lock
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                if bridge_config_seq
                                                    .load(std::sync::atomic::Ordering::Acquire)
                                                    == expected_cfg_seq
                                                    && st.conn_gen == expected_conn_gen
                                                {
                                                    st.desired_connected = false;
                                                    st.runtime_connected = false;
                                                    core_spider::set_remote_jar_bridge(None, None);
                                                    Self::clear_spider_pool_inner(&spider_pool);
                                                    if is_conflict {
                                                        BridgeLoadOutcome::BindingConflict {
                                                            url: canonical_url,
                                                        }
                                                    } else {
                                                        BridgeLoadOutcome::NeedsLegacyBinding {
                                                            url: canonical_url,
                                                        }
                                                    }
                                                } else {
                                                    BridgeLoadOutcome::Superseded
                                                }
                                            } else {
                                                let mut st = bridge_runtime_lock
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                if bridge_config_seq
                                                    .load(std::sync::atomic::Ordering::Acquire)
                                                    == expected_cfg_seq
                                                    && st.conn_gen == expected_conn_gen
                                                {
                                                    st.desired_connected = true;
                                                    st.runtime_connected = true;
                                                    let has_pin = pin.is_some();
                                                    core_spider::set_remote_jar_bridge(
                                                        Some(canonical_url.clone()),
                                                        pin,
                                                    );
                                                    Self::clear_spider_pool_inner(&spider_pool);
                                                    BridgeLoadOutcome::Connected {
                                                        url: canonical_url,
                                                        has_pin,
                                                    }
                                                } else {
                                                    BridgeLoadOutcome::Superseded
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        };
                        let _ = reply.send(outcome);
                    }
                    BridgeOp::Save {
                        canonical_url,
                        canonical_origin,
                        raw_pin,
                        cfg_seq,
                        conn_gen,
                        reply,
                    } => {
                        let mut pin_auto_cleared_for_new_node = false;
                        let prep: BridgeSavePrep =
                            if raw_pin.is_empty() {
                                match AppStore::read_persisted_bridge_state_from(&storage).await {
                                    Err(e) => Err((e.clone(), false, Err(e))),
                                    Ok((disk_url, disk_pin, disk_pin_url)) => {
                                        if let Some(existing_pin) = disk_pin.clone() {
                                            if AppStore::pin_belongs_to_bridge_node(
                                                disk_pin_url.as_deref(),
                                                &canonical_url,
                                            ) {
                                                Ok((
                                                    vec![KvBatchOp::SetPlain(
                                                        "remote_jar_bridge_url".to_string(),
                                                        canonical_url.clone(),
                                                    )],
                                                    Some(existing_pin),
                                                ))
                                            } else if core_spider::normalize_remote_jar_bridge_origin(
                                                &disk_url,
                                            ) == canonical_origin
                                            {
                                                // R5-HIG-02 + R8-HIG-08: Same disk URL as legacy-unbound OR
                                                // conflicted PIN -> NEVER silently delete on blank Save, and
                                                // mark `is_validation_conflict = true` so UI doesn't say "可直接重试"!
                                                let msg = if disk_pin_url.is_none() {
                                                    "检测到未绑定节点的旧版配对码，请点「确认绑定当前节点」、重新输入 PIN，或先点「清除 PIN」"
                                                } else {
                                                    "检测到已保存配对码归属于另一节点，已阻止留空保存；请核对节点地址后重新输入 PIN，或先点「清除 PIN」"
                                                };
                                                Err((
                                                    msg.to_string(),
                                                    true,
                                                    Ok((disk_url, disk_pin, disk_pin_url)),
                                                ))
                                            } else {
                                                // R4-HIG-01 (P0): Different node -> atomically clear old PIN + binding!
                                                pin_auto_cleared_for_new_node = true;
                                                Ok((
                                                    vec![
                                                        KvBatchOp::SetPlain(
                                                            "remote_jar_bridge_url".to_string(),
                                                            canonical_url.clone(),
                                                        ),
                                                        KvBatchOp::Delete(
                                                            "remote_jar_bridge_pin".to_string(),
                                                        ),
                                                        KvBatchOp::Delete(
                                                            "remote_jar_bridge_pin_url".to_string(),
                                                        ),
                                                    ],
                                                    None,
                                                ))
                                            }
                                        } else {
                                            Ok((
                                                vec![
                                                    KvBatchOp::SetPlain(
                                                        "remote_jar_bridge_url".to_string(),
                                                        canonical_url.clone(),
                                                    ),
                                                    KvBatchOp::Delete(
                                                        "remote_jar_bridge_pin_url".to_string(),
                                                    ),
                                                ],
                                                None,
                                            ))
                                        }
                                    }
                                }
                            } else {
                                Ok((
                                    vec![
                                        KvBatchOp::SetPlain(
                                            "remote_jar_bridge_url".to_string(),
                                            canonical_url.clone(),
                                        ),
                                        KvBatchOp::SetSecret(
                                            "remote_jar_bridge_pin".to_string(),
                                            raw_pin.clone(),
                                        ),
                                        KvBatchOp::SetPlain(
                                            "remote_jar_bridge_pin_url".to_string(),
                                            canonical_origin.clone(),
                                        ),
                                    ],
                                    Some(raw_pin),
                                ))
                            };

                        let res = match prep {
                            Err((err, is_conflict, actual)) => {
                                let rt_conn = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .runtime_connected;
                                Err((err, is_conflict, rt_conn, actual))
                            }
                            Ok((ops, effective_pin)) => match storage.apply_kv_batch(&ops).await {
                                Ok(()) => {
                                    let has_pin = effective_pin.is_some();
                                    // R4-HIG-08 + R8-HIG-01: Single global lock order (`bridge_runtime_lock -> spider_pool`)!
                                    let connected_now = {
                                        let mut st = bridge_runtime_lock
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        let cfg_ok = bridge_config_seq
                                            .load(std::sync::atomic::Ordering::Acquire)
                                            == cfg_seq;
                                        if cfg_ok && st.conn_gen == conn_gen && st.desired_connected
                                        {
                                            core_spider::set_remote_jar_bridge(
                                                Some(canonical_url.clone()),
                                                effective_pin,
                                            );
                                            Self::clear_spider_pool_inner(&spider_pool);
                                            st.runtime_connected = true;
                                            true
                                        } else {
                                            false
                                        }
                                    };
                                    Ok((
                                        canonical_url,
                                        has_pin,
                                        connected_now,
                                        pin_auto_cleared_for_new_node,
                                    ))
                                }
                                Err(err) => {
                                    let actual =
                                        AppStore::read_persisted_bridge_state_from(&storage).await;
                                    let rt_conn = bridge_runtime_lock
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .runtime_connected;
                                    Err((err.to_string(), false, rt_conn, actual))
                                }
                            },
                        };
                        let _ = reply.send(res);
                    }
                    BridgeOp::ConfirmLegacyBind {
                        canonical_url,
                        canonical_origin,
                        cfg_seq,
                        conn_gen,
                        reply,
                    } => {
                        let res = match AppStore::read_persisted_bridge_state_from(&storage).await {
                            Err(e) => {
                                let rt_conn = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .runtime_connected;
                                Err((e.clone(), false, rt_conn, Err(e)))
                            }
                            Ok((disk_url, disk_pin, disk_pin_url)) => {
                                let same_disk_node = core_spider::normalize_remote_jar_bridge_origin(
                                    &disk_url,
                                ) == canonical_origin;
                                if disk_pin.is_none() || disk_pin_url.is_some() || !same_disk_node {
                                    let rt_conn = bridge_runtime_lock
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .runtime_connected;
                                    // R8-HIG-08: Validation/binding mismatch sets `is_conflict = true`
                                    // so UI NEVER appends "可直接重试" for a mismatched node address!
                                    Err((
                                        "当前节点地址与磁盘旧配置不一致或不存在待绑定 PIN，请直接输入新 PIN 后保存".to_string(),
                                        true,
                                        rt_conn,
                                        Ok((disk_url, disk_pin, disk_pin_url)),
                                    ))
                                } else {
                                    let ops = vec![
                                        KvBatchOp::SetPlain(
                                            "remote_jar_bridge_url".to_string(),
                                            canonical_url.clone(),
                                        ),
                                        KvBatchOp::SetPlain(
                                            "remote_jar_bridge_pin_url".to_string(),
                                            canonical_origin.clone(),
                                        ),
                                    ];
                                    match storage.apply_kv_batch(&ops).await {
                                        Ok(()) => {
                                            let connected_now = {
                                                let mut st = bridge_runtime_lock
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                let cfg_ok = bridge_config_seq
                                                    .load(std::sync::atomic::Ordering::Acquire)
                                                    == cfg_seq;
                                                if cfg_ok
                                                    && st.conn_gen == conn_gen
                                                    && st.desired_connected
                                                {
                                                    core_spider::set_remote_jar_bridge(
                                                        Some(canonical_url.clone()),
                                                        disk_pin,
                                                    );
                                                    Self::clear_spider_pool_inner(&spider_pool);
                                                    st.runtime_connected = true;
                                                    true
                                                } else {
                                                    false
                                                }
                                            };
                                            Ok((canonical_url, true, connected_now))
                                        }
                                        Err(err) => {
                                            let actual =
                                                AppStore::read_persisted_bridge_state_from(&storage)
                                                    .await;
                                            let rt_conn = bridge_runtime_lock
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .runtime_connected;
                                            Err((err.to_string(), false, rt_conn, actual))
                                        }
                                    }
                                }
                            }
                        };
                        let _ = reply.send(res);
                    }
                    BridgeOp::ClearPin {
                        cfg_seq,
                        expected_conn_gen,
                        reply,
                    } => {
                        let res = match storage
                            .delete_kv_batch(&["remote_jar_bridge_pin", "remote_jar_bridge_pin_url"])
                            .await
                            .map_err(|e| e.to_string())
                        {
                            Ok(()) => {
                                // HIG-23: UNCONDITIONALLY revoke runtime PIN & clear spider pool
                                // immediately once disk deletion succeeds — even if a later Save
                                // already queued and bumped `bridge_config_seq`!
                                {
                                    let mut st = bridge_runtime_lock
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    st.runtime_connected = false;
                                    core_spider::set_remote_jar_bridge(None, None);
                                    Self::clear_spider_pool_inner(&spider_pool);
                                }
                                match AppStore::read_persisted_bridge_state_from(&storage).await {
                                    Ok((disk_url, _, _)) => {
                                        let parsed_url =
                                            core_spider::parse_and_normalize_bridge_url(&disk_url)
                                                .ok()
                                                .map(|(u, _)| u);
                                        let (reconnected, same_conn) = {
                                            let mut st = bridge_runtime_lock
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            let same_conn = st.conn_gen == expected_conn_gen;
                                            let cfg_ok = bridge_config_seq
                                                .load(std::sync::atomic::Ordering::Acquire)
                                                == cfg_seq;
                                            if cfg_ok && same_conn && st.desired_connected {
                                                if let Some(valid_url) = parsed_url {
                                                    core_spider::set_remote_jar_bridge(
                                                        Some(valid_url),
                                                        None,
                                                    );
                                                    Self::clear_spider_pool_inner(&spider_pool);
                                                    st.runtime_connected = true;
                                                    (true, same_conn)
                                                } else {
                                                    (false, same_conn)
                                                }
                                            } else {
                                                (false, same_conn)
                                            }
                                        };
                                        Ok((reconnected, same_conn, None))
                                    }
                                    Err(read_err) => {
                                        let same_conn = {
                                            let mut st = bridge_runtime_lock
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            let same = st.conn_gen == expected_conn_gen;
                                            if same {
                                                st.desired_connected = false;
                                            }
                                            st.runtime_connected = false;
                                            same
                                        };
                                        Ok((false, same_conn, Some(read_err)))
                                    }
                                }
                            }
                            Err(err) => {
                                let actual =
                                    AppStore::read_persisted_bridge_state_from(&storage).await;
                                let rt_conn = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .runtime_connected;
                                Err((err, rt_conn, actual))
                            }
                        };
                        let _ = reply.send(res);
                    }
                    BridgeOp::Forget { conn_gen, reply } => {
                        let res = match storage
                            .delete_kv_batch(&[
                                "remote_jar_bridge_url",
                                "remote_jar_bridge_pin",
                                "remote_jar_bridge_pin_url",
                            ])
                            .await
                            .map_err(|e| e.to_string())
                        {
                            Ok(()) => {
                                let mut st = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if st.conn_gen == conn_gen {
                                    st.desired_connected = false;
                                    st.runtime_connected = false;
                                    core_spider::set_remote_jar_bridge(None, None);
                                    Self::clear_spider_pool_inner(&spider_pool);
                                }
                                Ok(())
                            }
                            Err(err) => {
                                let actual =
                                    AppStore::read_persisted_bridge_state_from(&storage).await;
                                let rt_conn = bridge_runtime_lock
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .runtime_connected;
                                Err((err, rt_conn, actual))
                            }
                        };
                        let _ = reply.send(res);
                    }
                    #[cfg(test)]
                    BridgeOp::Barrier { reply } => {
                        let _ = reply.send(());
                    }
                }
            }
        });
        tx
    }

    /// R8-HIG-01 (P0): Publishes a newly built spider into `spider_pool` under the SINGLE global
    /// lock order (`bridge_runtime_lock -> spider_pool`) so concurrent Disconnect / Save / ClearPin
    /// on the UI thread or bridge worker can NEVER invert locks or deadlock!
    /// Returns `Ok(inserted)` when `conn_gen` still matches, or `Err(still_connected)` when a
    /// bridge transition occurred while building outside the lock.
    fn publish_spider_under_lock_order(
        &self,
        key: String,
        engine: Arc<dyn core_spider::SpiderEngine>,
        gen_before: u64,
        bridge_conn_before: u64,
    ) -> Result<bool, bool> {
        let br = self
            .bridge_runtime_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if br.conn_gen != bridge_conn_before {
            return Err(br.runtime_connected);
        }
        let mut pool = self.spider_pool.lock().unwrap_or_else(|e| e.into_inner());
        if pool.pool_gen == gen_before {
            pool.engines.insert(key, engine);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn get_or_create_spider(
        &self,
        site: SiteConfig,
        timeout: Duration,
    ) -> Result<Arc<dyn core_spider::SpiderEngine>, core_model::AppError> {
        // R4-HIG-08 + R8-HIG-01 (P0): Stamp spider construction with BOTH `bridge_runtime_lock.conn_gen`
        // AND `spider_pool.pool_gen` using the SINGLE global lock order (`bridge_runtime_lock -> spider_pool`)!
        for _attempt in 0..2 {
            let (bridge_conn_before, bridge_was_active, key, gen_before) = {
                let br = self
                    .bridge_runtime_lock
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let pool = self.spider_pool.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = pool.engines.get(&site.key) {
                    return Ok(Arc::clone(existing));
                }
                (
                    br.conn_gen,
                    br.runtime_connected || core_spider::remote_jar_bridge().is_some(),
                    site.key.clone(),
                    pool.pool_gen,
                )
            };
            let engine =
                create_spider_with_storage(site.clone(), timeout, Some(self.storage.clone()))?;
            match self.publish_spider_under_lock_order(
                key,
                Arc::clone(&engine),
                gen_before,
                bridge_conn_before,
            ) {
                Ok(_) => return Ok(engine),
                Err(still_connected) => {
                    if bridge_was_active && !still_connected {
                        return Err(core_model::AppError::Spider {
                            site_key: site.key,
                            message: "局域网爬虫桥已断开，已取消本次桥接请求".to_string(),
                        });
                    }
                    continue;
                }
            }
        }
        Err(core_model::AppError::Spider {
            site_key: site.key,
            message: "局域网爬虫桥状态变更中，请稍后重试".to_string(),
        })
    }

    fn clear_spider_pool(&self) {
        Self::clear_spider_pool_inner(&self.spider_pool);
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
        &self,
        src_epg: Option<&str>,
        parsed_epg_urls: &[String],
        is_demo: bool,
        epg_date: &str,
        cancel: &core_live::Cancellation,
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
            if let Ok(xmltv) = cancel
                .run(fetch_xmltv_epg(&epg_u, Duration::from_secs(10)))
                .await
                && !xmltv.programs.is_empty()
            {
                xmltv_payload = Some((
                    is_demo,
                    epg_date.to_string(),
                    tz_offset_secs,
                    keep_dates,
                    xmltv,
                ));
                break;
            }
            if cancel.is_cancelled() {
                break;
            }
            let _ = self
                .logs
                .record("WARN", "epg", "无法获取或解析 XMLTV 节目单，尝试备用来源");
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
        let mut cancel = self
            .catalog_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cancel.cancel();
        *cancel = core_live::Cancellation::default();
        let catalog_seq = self.bump_live_catalog_seq();
        self.live_catalog_loading
            .store(true, std::sync::atomic::Ordering::Release);
        (
            catalog_seq,
            CatalogLoadGuard {
                cancel: cancel.clone(),
                rt: Arc::clone(self),
                seq: catalog_seq,
            },
        )
    }

    // Repository changes also invalidate any queued source retries. Leaving the
    // live view alone preserves the background catalog used on the next visit.
    fn cancel_live_catalog(&self) {
        let cancel = self
            .catalog_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.bump_live_catalog_seq();
        cancel.cancel();
        self.live_catalog_loading
            .store(false, std::sync::atomic::Ordering::Release);
    }

    fn finish_live_catalog_load(&self, seq: u64) {
        let _guard = self
            .catalog_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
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

    /// Caller holds the player lock. Fence exits while synchronously submitting
    /// the replacement, and advance ownership only if the backend accepted it.
    fn commit_live_load(
        &self,
        repo: u64,
        request: u64,
        load: impl FnOnce() -> Result<(), String>,
    ) -> Option<(Result<(), String>, u64)> {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.repo_gen.load(std::sync::atomic::Ordering::Acquire) != repo
            || st.live_req_seq != request
        {
            return None;
        }
        let result = load();
        if result.is_ok() {
            st.live_stream_gen = self.bump_stream_gen();
            st.controller_is_live = true;
            st.last_committed_vod = None;
        }
        Some((result, self.current_stream_gen()))
    }

    #[cfg(test)]
    fn try_claim_live_load(&self, repo: u64, request: u64) -> Option<(u64, bool)> {
        let prior = self.live_lifecycle.lock().unwrap().controller_is_live;
        self.commit_live_load(repo, request, || Ok(()))
            .map(|(_, generation)| (generation, prior))
    }

    /// A later failed candidate may leave this owner intact, whereas Stop,
    /// standby and page exit synchronously revoke it even without a new load.
    fn is_live_stream_active(&self, generation: u64) -> bool {
        let st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.controller_is_live
            && st.live_stream_gen == generation
            && generation == self.current_stream_gen()
    }

    /// Caller holds the player lock. Apply only edits newer than the last
    /// acknowledgement. The history read is deliberately not part of this path.
    async fn apply_renewal_edits(
        &self,
        ctrl: &mut PlayerController<DesktopPlayerBackend>,
        mut receipt: RenewalReceipt,
        initial_pause: bool,
    ) -> RenewalReceipt {
        let _commit = self.history_commit_lock.lock().await;
        let pause_seq = self.current_pause_intent_seq();
        let seek_seq = self.current_seek_intent_seq();
        let seek = (seek_seq != receipt.seek_seq).then(|| self.latest_user_pos_ms());
        let version = || {
            self.unsaved_histories
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .current_ver()
        };
        if let Some(position) = seek {
            let before = version();
            let (backend, _) = ctrl.seek_split(position).await;
            if let Err(e) = backend {
                receipt.backend_error = Some(e.to_string());
            }
            let (_, err) = reconcile_controller_flush(
                &self.unsaved_histories,
                before,
                ctrl.take_last_flush_outcome(),
            );
            receipt.flush_error = err.or(receipt.flush_error);
        }
        // Re-sample after any asynchronous seek. A newer Pause or a Home
        // constraint must win even when it arrived during the SQLite write.
        let paused = self.start_paused();
        if initial_pause || pause_seq != receipt.pause_seq || ctrl.is_paused() != paused {
            let result = if paused {
                let before = version();
                let (backend, _) = ctrl.pause_split().await;
                let (_, err) = reconcile_controller_flush(
                    &self.unsaved_histories,
                    before,
                    ctrl.take_last_flush_outcome(),
                );
                receipt.flush_error = err.or(receipt.flush_error);
                backend
            } else {
                ctrl.play()
            };
            if let Err(e) = result {
                receipt.backend_error = Some(e.to_string());
            }
        }
        receipt.pause_seq = pause_seq;
        receipt.seek_seq = seek_seq;
        receipt.paused = ctrl.is_paused();
        receipt.state = ctrl.state();
        receipt.position = ctrl.position_ms();
        receipt
    }

    fn committed_vod(&self) -> Option<CommittedVod> {
        self.live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_committed_vod
            .clone()
    }

    fn can_switch_source(
        &self,
        origin: &CommittedVod,
        request: u64,
        ctrl: &PlayerController<DesktopPlayerBackend>,
    ) -> bool {
        origin.site != "local_file"
            && self.play_seq.load(std::sync::atomic::Ordering::Acquire) == request
            && self.committed_vod().is_some_and(|current| {
                current.session_id == origin.session_id
                    && current.generation == self.current_stream_gen()
                    && current.repo_gen == self.repo_gen.load(std::sync::atomic::Ordering::Acquire)
                    && current.site == origin.site
                    && current.vod == origin.vod
                    && current.flag == origin.flag
                    && current.episode == origin.episode
                    && current.matches(ctrl)
            })
    }

    fn start_committed_vod(
        &self,
        ctrl: &mut PlayerController<DesktopPlayerBackend>,
        exit: u64,
        repo: u64,
        request: Option<u64>,
    ) {
        let cancelled = request.is_some_and(|play_seq| {
            self.switches().iter().any(|s| {
                s.kind == SwitchKind::CrossStream { play_seq }
                    && s.stop_intent == Some(self.current_pause_intent_seq())
            })
        });
        // A slow initial SQLite write must not let an admitted episode leak sound.
        // The generation is already visible, so later Stop/Pause can also target it.
        if self.current_vod_exit_gen() == exit
            && self.repo_gen.load(std::sync::atomic::Ordering::SeqCst) == repo
            && !cancelled
            && !self.start_paused()
            && let Err(err) = ctrl.play()
        {
            // Replacement already committed. Publish the actual paused/error state
            // rather than sending the UI back to the retired stream.
            tracing::warn!(error = %err, "Committed VOD did not resume");
        }
    }

    #[cfg(test)]
    fn commit_loaded_vod(&self, ctrl: &PlayerController<DesktopPlayerBackend>) -> u64 {
        self.commit_vod_in_repo(
            ctrl,
            self.repo_gen.load(std::sync::atomic::Ordering::Acquire),
            false,
        )
    }

    fn commit_vod_in_repo(
        &self,
        ctrl: &PlayerController<DesktopPlayerBackend>,
        repo_gen: u64,
        renewal: bool,
    ) -> u64 {
        let mut st = self
            .live_lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.controller_is_live = false;
        let generation = self.bump_stream_gen();
        let session_id = st
            .last_committed_vod
            .as_ref()
            .filter(|v| renewal && v.repo_gen == repo_gen)
            .map_or(generation, |v| v.session_id);
        st.last_committed_vod =
            ctrl.session()
                .zip(ctrl.current_stream())
                .map(|(session, stream)| CommittedVod {
                    generation,
                    session_id,
                    repo_gen,
                    site: session.site_key.clone(),
                    vod: session.vod_id.clone(),
                    flag: session.play_flag.clone(),
                    episode: session.episode_index,
                    url: stream.url.clone(),
                });
        generation
    }

    #[cfg(test)]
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
        self.cancel_channel_lookup();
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

    fn cancel_channel_lookup(&self) {
        self.channel_lookup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
    }

    fn begin_channel_lookup(&self) -> core_live::Cancellation {
        let mut current = self
            .channel_lookup
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        current.cancel();
        *current = core_live::Cancellation::default();
        current.clone()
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
                    let progs = match fetch_epg_for_channel(
                        &tpl,
                        name,
                        epg_date,
                        tz_offset_secs,
                        Duration::from_secs(5),
                    )
                    .await
                    {
                        Ok(progs) => progs,
                        Err(_) => {
                            let _ = self.logs.record("WARN", "epg", "频道节目单请求或解析失败");
                            continue;
                        }
                    };
                    if !progs.is_empty() {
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

    /// R8-HIG-04 + R8-HIG-05 + R10-HIG-01: Registers HTTP/HTTPS playback streams through
    /// `LocalMediaProxy` with `x-bridge-pin` stripped and explicit/detected paired-bridge authority
    /// pinned. Non-HTTP protocols (`rtsp://`, `rtmp://`, `rtp://`, `udp://`, `file://`) bypass the
    /// HTTP proxy untouched so `libmpv` can play them directly!
    fn proxy_stream_url_with_pin(
        &self,
        url: &str,
        mut headers: HashMap<String, String>,
        is_live: bool,
        explicit_pin: Option<String>,
    ) -> String {
        // R5-HIG-01 (P0): Defense in depth — strip bridge pairing credentials before media proxy registration
        headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
        if !is_http_or_https_url(url) {
            return url.to_string();
        }
        if let Some(ref proxy) = self.media_proxy {
            let pinned_bridge_auth =
                explicit_pin.or_else(|| core_spider::paired_bridge_proxy_authority_for_url(url));
            proxy.register_stream_with_bridge(url, headers, is_live, pinned_bridge_auth)
        } else {
            url.to_string()
        }
    }

    /// R8-HIG-04 + R8-HIG-05: Produces the backend `PlayableStream` routed through our local
    /// pinned `LocalMediaProxy` URL (with raw headers cleared) whenever `media_proxy` registered
    /// a local loopback stream, ensuring `libmpv` inherits the EXACT same pinned proxy & expiry
    /// broadcast instead of registering a separate unpinned proxy stream in `mpv.rs`!
    fn stream_for_backend(&self, original: &PlayableStream, proxied_url: &str) -> PlayableStream {
        if self.media_proxy.is_some()
            && (proxied_url.starts_with("http://127.0.0.1:")
                || proxied_url.starts_with("https://127.0.0.1:"))
        {
            let mut backend_stream = original.clone();
            backend_stream.url = proxied_url.to_string();
            backend_stream.headers.clear();
            backend_stream
        } else {
            let mut backend_stream = original.clone();
            backend_stream
                .headers
                .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
            backend_stream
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
        let mut backend = if is_headless {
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
        let latest_intent_paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let output_suspended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let DesktopPlayerBackend::Mpv(mpv) = &mut backend {
            let user = latest_intent_paused.clone();
            let suspended = output_suspended.clone();
            mpv.set_rollback_pause_guard(move || {
                user.load(std::sync::atomic::Ordering::Acquire)
                    || suspended.load(std::sync::atomic::Ordering::Acquire)
            });
        }
        let controller = PlayerController::new(backend, Some(storage.clone()));
        let player = Arc::new(AsyncMutex::new(controller));
        let stream_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let unsaved_histories = Arc::new(std::sync::Mutex::new(UnsavedHistoryStore::default()));
        let history_commit_lock = Arc::new(AsyncMutex::new(()));
        let (unsaved_ui_tx, unsaved_ui_rx) = mpsc::unbounded_channel::<UnsavedUiUpdate>();
        let (playback_cmd_tx, mut playback_cmd_rx) = mpsc::unbounded_channel::<PlaybackCommand>();
        {
            let player_worker = Arc::clone(&player);
            let storage_worker = storage.clone();
            let gen_worker = Arc::clone(&stream_gen);
            let unsaved_worker = Arc::clone(&unsaved_histories);
            let commit_worker = Arc::clone(&history_commit_lock);
            let ui_sync_tx = unsaved_ui_tx.clone();
            tokio_rt().spawn(async move {
                let mut marker_edit_ver_worker = 0u64;
                while let Some(cmd) = playback_cmd_rx.recv().await {
                    match cmd {
                        PlaybackCommand::SetPaused {
                            replay,
                            series,
                            stream_gen: cmd_gen,
                            paused,
                            op_seq,
                            history_limit,
                            reply,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen
                                || !matches_session(&series, &ctrl)
                            {
                                continue;
                            }
                            let (backend_err, flushed_saved, flush_err) = if paused {
                                let _h_commit = commit_worker.lock().await;
                                let ver_before = unsaved_worker
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .current_ver();
                                let (backend_res, _flush_res) = ctrl.pause_split().await;
                                let (saved_ok, ferr) = reconcile_controller_flush(
                                    &unsaved_worker,
                                    ver_before,
                                    ctrl.take_last_flush_outcome(),
                                );
                                (backend_res.err().map(|e| e.to_string()), saved_ok, ferr)
                            } else {
                                // Ended media needs seek(0) before play for libmpv keep-open
                                // and local files. The controller owns that replay transition.
                                if replay && !ctrl.current_stream().is_some_and(|s| s.is_live) {
                                    let _h_commit = commit_worker.lock().await;
                                    let ver_before = unsaved_worker
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .current_ver();
                                    let (backend_res, _flush_res) =
                                        ctrl.replay_from_start_split().await;
                                    let (saved_ok, ferr) = reconcile_controller_flush(
                                        &unsaved_worker,
                                        ver_before,
                                        ctrl.take_last_flush_outcome(),
                                    );
                                    (backend_res.err().map(|e| e.to_string()), saved_ok, ferr)
                                } else {
                                    (ctrl.play().err().map(|e| e.to_string()), false, None)
                                }
                            };
                            let actual_state = ctrl.state();
                            let actual_paused = ctrl.is_paused();
                            let pos_ms = ctrl.position_ms();
                            drop(ctrl);
                            let fetch_n = history_limit.max(50).saturating_add(1);
                            let history = storage_worker
                                .list_history(fetch_n, 0)
                                .await
                                .map_err(|e| e.to_string());
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ = reply.send((
                                op_seq,
                                paused,
                                actual_paused,
                                actual_state,
                                pos_ms,
                                flushed_saved,
                                history,
                                backend_err,
                                flush_err,
                                unsaved_snap,
                            ));
                        }
                        PlaybackCommand::Seek {
                            series,
                            stream_gen: cmd_gen,
                            target_ms,
                            op_seq,
                            history_limit,
                            reply,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen
                                || !matches_session(&series, &ctrl)
                            {
                                continue;
                            }
                            let (backend_err, flushed_saved, flush_err) = {
                                let _h_commit = commit_worker.lock().await;
                                let ver_before = unsaved_worker
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .current_ver();
                                let (backend_res, _flush_res) = ctrl.seek_split(target_ms).await;
                                let (saved_ok, ferr) = reconcile_controller_flush(
                                    &unsaved_worker,
                                    ver_before,
                                    ctrl.take_last_flush_outcome(),
                                );
                                (backend_res.err().map(|e| e.to_string()), saved_ok, ferr)
                            };
                            let pos_ms = ctrl.position_ms();
                            let actual_state = ctrl.state();
                            let actual_paused = ctrl.is_paused();
                            drop(ctrl);
                            let fetch_n = history_limit.max(50).saturating_add(1);
                            let history = storage_worker
                                .list_history(fetch_n, 0)
                                .await
                                .map_err(|e| e.to_string());
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ = reply.send((
                                op_seq,
                                pos_ms,
                                actual_state,
                                actual_paused,
                                flushed_saved,
                                history,
                                backend_err,
                                flush_err,
                                unsaved_snap,
                            ));
                        }
                        PlaybackCommand::ListAudio { stream_gen, reply } => {
                            let ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) == stream_gen {
                                let _ = reply.send(ctrl.audio_tracks());
                            }
                        }
                        PlaybackCommand::SelectAudio {
                            stream_gen,
                            expected,
                            reply,
                        } => {
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) == stream_gen
                                && ctrl
                                    .audio_tracks()
                                    .iter()
                                    .any(|t| matches_audio_track(t, &expected))
                                && ctrl.set_audio_track(expected.id).is_ok()
                            {
                                let _ = reply.send(ctrl.audio_tracks());
                            }
                        }
                        PlaybackCommand::ProgressTick {
                            series,
                            stream_gen: cmd_gen,
                            update,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen
                                || !matches_session(&series, &ctrl)
                            {
                                continue;
                            }
                            let _h_commit = commit_worker.lock().await;
                            let ver_before = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .current_ver();
                            match update {
                                ProgressUpdate::Tick(pos_ms, dur_ms) => {
                                    let _ = ctrl.on_progress_tick(pos_ms, dur_ms).await;
                                }
                                ProgressUpdate::Flush => {
                                    let _ = ctrl.flush_progress_to_storage().await;
                                }
                                ProgressUpdate::Markers(
                                    expected,
                                    intro,
                                    outro,
                                    edit_ver,
                                    reply,
                                ) => {
                                    let Some(session) = ctrl.session() else {
                                        let _ = reply.send(false);
                                        continue;
                                    };
                                    if edit_ver <= marker_edit_ver_worker {
                                        let _ = reply.send(false);
                                        continue;
                                    }
                                    if session.site_key != expected.0
                                        || session.vod_id != expected.1
                                    {
                                        let _ = reply.send(false);
                                        continue;
                                    }
                                    let key =
                                        series_skip_marker_key(&session.site_key, &session.vod_id);
                                    marker_edit_ver_worker = edit_ver;
                                    ctrl.set_skip_markers(intro, outro);
                                    let kv = storage_worker
                                        .set_kv(&key, encode_skip_markers(intro, outro))
                                        .await;
                                    let history = ctrl.flush_progress_to_storage().await;
                                    let _ = reply.send(kv.is_ok() && history.is_ok());
                                }
                            }
                            let outcome = ctrl.take_last_flush_outcome();
                            if outcome.is_some() {
                                let updated_rec = match outcome.as_ref() {
                                    Some(Ok(r)) => Some(r.clone()),
                                    Some(Err((r, _))) => Some(r.clone()),
                                    None => None,
                                };
                                let _ = reconcile_controller_flush(
                                    &unsaved_worker,
                                    ver_before,
                                    outcome,
                                );
                                let snap = unsaved_worker
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .snapshot_sorted();
                                let _ = ui_sync_tx.send((snap, updated_rec));
                            }
                        }
                        PlaybackCommand::PollMpvClock {
                            stream_gen: cmd_gen,
                            status_only,
                            reply,
                        } => {
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            let mut ctrl = player_worker.lock().await;
                            if gen_worker.load(std::sync::atomic::Ordering::Acquire) != cmd_gen {
                                continue;
                            }
                            // Paused loads still receive asynchronous END_FILE errors. Read
                            // the shared status without polling the clock or touching SQLite.
                            if status_only || ctrl.is_paused() {
                                let _ = reply.send((
                                    ctrl.position_ms(),
                                    ctrl.duration_ms(),
                                    ctrl.state(),
                                    core_player::ProgressAction::Continue,
                                ));
                                continue;
                            }
                            let (pos, dur, st, action) = {
                                let _h_commit = commit_worker.lock().await;
                                let ver_before = unsaved_worker
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .current_ver();
                                let (p, d, s, _, action) = ctrl.poll_live_backend_progress().await;
                                let outcome = ctrl.take_last_flush_outcome();
                                if outcome.is_some() {
                                    let updated_rec = match outcome.as_ref() {
                                        Some(Ok(r)) => Some(r.clone()),
                                        Some(Err((r, _))) => Some(r.clone()),
                                        None => None,
                                    };
                                    let _ = reconcile_controller_flush(
                                        &unsaved_worker,
                                        ver_before,
                                        outcome,
                                    );
                                    let snap = unsaved_worker
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .snapshot_sorted();
                                    let _ = ui_sync_tx.send((snap, updated_rec));
                                }
                                (p, d, s, action)
                            };
                            let _ = reply.send((pos, dur, st, action));
                        }
                        PlaybackCommand::PauseAndFlush {
                            expected_gen,
                            is_live_leave,
                            history_limit,
                            reply,
                        } => {
                            let (applied, state, pos, flush_err) = {
                                let mut ctrl = player_worker.lock().await;
                                if gen_worker.load(std::sync::atomic::Ordering::Acquire)
                                    != expected_gen
                                {
                                    (false, ctrl.state(), ctrl.position_ms(), None)
                                } else {
                                    let ferr = if is_live_leave {
                                        let _ = ctrl.pause().await;
                                        None
                                    } else {
                                        // R6-HIG-08 + R8-HIG-02/03/07: Serialize under history_commit_lock!
                                        let _h_commit = commit_worker.lock().await;
                                        let ver_before = unsaved_worker
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .current_ver();
                                        let _ = ctrl.sync_live_clock();
                                        let snap = ctrl.snapshot_watch_history();
                                        match ctrl.pause_and_flush().await {
                                            Ok(()) => {
                                                if let Some(rec) = snap {
                                                    unsaved_worker
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner())
                                                        .record_successful_flush(
                                                            &rec.id, ver_before,
                                                        );
                                                }
                                                None
                                            }
                                            Err(e) => {
                                                if let Some(rec) = snap {
                                                    unsaved_worker
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner())
                                                        .record_failed_flush(rec);
                                                }
                                                Some(e.to_string())
                                            }
                                        }
                                    };
                                    (true, ctrl.state(), ctrl.position_ms(), ferr)
                                }
                            };
                            let history = if is_live_leave {
                                Ok(Vec::new())
                            } else {
                                let fetch_n = history_limit.max(50).saturating_add(1);
                                storage_worker
                                    .list_history(fetch_n, 0)
                                    .await
                                    .map_err(|e| e.to_string())
                            };
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ =
                                reply.send((applied, state, pos, history, flush_err, unsaved_snap));
                        }
                        PlaybackCommand::RetrySaveHistory {
                            media_id,
                            expected_ver,
                            history_limit,
                            reply,
                        } => {
                            // R8-HIG-03: Hold `history_commit_lock` continuously across version check,
                            // SQLite upsert, and `complete_retry` so a concurrent `load_vod` for Ep 2
                            // CANNOT interleave and get overwritten by a stale Ep 1 retry!
                            let (saved_ok, err_opt) = {
                                let _h_commit = commit_worker.lock().await;
                                let rec_opt = unsaved_worker
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .take_if_retry_valid(&media_id, expected_ver);
                                if let Some(rec) = rec_opt {
                                    match storage_worker.upsert_history(rec).await {
                                        Ok(()) => {
                                            unsaved_worker
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .complete_retry(&media_id, expected_ver);
                                            (true, None)
                                        }
                                        Err(e) => (false, Some(e.to_string())),
                                    }
                                } else {
                                    (false, None)
                                }
                            };
                            let fetch_n = history_limit.max(50).saturating_add(1);
                            let history = storage_worker
                                .list_history(fetch_n, 0)
                                .await
                                .map_err(|e| e.to_string());
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ = reply.send((saved_ok, history, err_opt, unsaved_snap));
                        }
                        PlaybackCommand::DeleteHistory {
                            site_key,
                            vod_id,
                            history_limit,
                            reply,
                        } => {
                            let del_res = {
                                let _h_commit = commit_worker.lock().await;
                                let res = storage_worker
                                    .delete_history(&site_key, &vod_id)
                                    .await
                                    .map(|_| ())
                                    .map_err(|e| e.to_string());
                                if res.is_ok() {
                                    let mid = core_model::media_record_id(&site_key, &vod_id);
                                    unsaved_worker
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .record_delete_single(&mid);
                                }
                                res
                            };
                            let fetch_n = history_limit.max(50).saturating_add(1);
                            let history = storage_worker
                                .list_history(fetch_n, 0)
                                .await
                                .map_err(|e| e.to_string());
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ = reply.send((del_res, history, unsaved_snap));
                        }
                        PlaybackCommand::ClearHistory { reply } => {
                            let clr_res = {
                                let _h_commit = commit_worker.lock().await;
                                let res = storage_worker
                                    .clear_history()
                                    .await
                                    .map(|_| ())
                                    .map_err(|e| e.to_string());
                                if res.is_ok() {
                                    unsaved_worker
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .record_clear_all();
                                }
                                res
                            };
                            let unsaved_snap = unsaved_worker
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .snapshot_sorted();
                            let _ = reply.send((clr_res, unsaved_snap));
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

        let bridge_config_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let bridge_runtime_lock = Arc::new(std::sync::Mutex::new(BridgeRuntimeState::default()));
        let spider_pool = Arc::new(std::sync::Mutex::new(SpiderPoolState::default()));
        let bridge_op_tx = Self::spawn_bridge_worker(
            tokio_rt().handle(),
            storage.clone(),
            Arc::clone(&bridge_config_seq),
            Arc::clone(&bridge_runtime_lock),
            Arc::clone(&spider_pool),
        );

        Self {
            storage,
            logs,
            epg_cache: Arc::new(EpgCache::new()),
            epg_templates: std::sync::Mutex::new(Vec::new()),
            epg_commit_lock: std::sync::Mutex::new(()),
            channel_lookup: std::sync::Mutex::default(),
            player,
            playback_cmd_tx,
            transport_op_seq: std::sync::atomic::AtomicU64::new(0),
            seek_op_seq: std::sync::atomic::AtomicU64::new(0),
            latest_intent_pause_seq: std::sync::atomic::AtomicU64::new(0),
            latest_intent_paused,
            latest_intent_seek_seq: std::sync::atomic::AtomicU64::new(0),
            latest_intent_pos_ms: std::sync::atomic::AtomicU64::new(0),
            vod_exit_gen: std::sync::atomic::AtomicU64::new(0),
            stream_gen,
            history_commit_lock,
            unsaved_ui_rx: std::sync::Mutex::new(Some(unsaved_ui_rx)),
            progress_guard: NativeProgressGuard::new(),
            media_proxy,
            backend_name,
            demo_url: AsyncMutex::new(None),
            lan_push_handle: AsyncMutex::new(None),
            lan_push_gen: std::sync::atomic::AtomicU64::new(0),
            lan_push_keep_bg: std::sync::Mutex::new(None),
            bridge_op_tx,
            bridge_config_seq,
            bridge_runtime_lock,
            spider_pool,
            storage_open_warning,
            repo_gen: std::sync::atomic::AtomicU64::new(0),
            play_seq: std::sync::atomic::AtomicU64::new(0),
            active_switches: std::sync::Mutex::default(),
            output_suspended,
            #[cfg(test)]
            resolve_gate: std::sync::Mutex::new(None),
            #[cfg(test)]
            publication_gate: std::sync::Mutex::new(None),
            live_lifecycle: std::sync::Mutex::new(LiveLifecycleState::default()),
            live_catalog_seq: std::sync::atomic::AtomicU64::new(0),
            catalog_cancel: std::sync::Mutex::default(),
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
            pending_jar_qr_polls: std::sync::Mutex::new(Vec::new()),
            unsaved_histories,
            native_control_probe: default_native_control_probe(),
            physical_pause_epoch: std::sync::atomic::AtomicU64::new(0),
            native_force_pause: default_native_force_pause(),
        }
    }
}

/// Isolated EPG payload fetched off-thread and committed only when its source epoch wins (H07).
struct PreparedEpgSnapshot {
    templates: Vec<String>,
    xmltv_payload: Option<(bool, String, i32, Vec<String>, ParsedXmltv)>,
}

/// Shared reactive application state. `Copy` because all fields are NSH `Signal` handles.
/// R6-HIG-09 + R7-HIG-01: Pure resume-intent quick-play tuple (no unvalidated raw episode_index bypass!).
type PendingQuickPlay = (u64, u64, String, String);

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
    tv_notice_nonce: Signal<u64>,
    tv_digit_nonce: Signal<u64>,
    pub tv_lan_push_starting: Signal<bool>,
    pub tv_lan_push_error: Signal<Option<String>>,
    pub tv_focus_generation: Signal<u64>,
    pub tv_grid_cols_discover: Signal<usize>,
    pub tv_grid_cols_search: Signal<usize>,
    pub tv_grid_cols_library: Signal<usize>,
    pub tv_grid_cols_episodes: Signal<usize>,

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
    /// HIG-02: Confirmation target for deleting a saved subscription repo `(repo_id, repo_name, is_active)`.
    pub confirm_delete_repo: Signal<Option<(String, String, bool)>>,
    /// HIG-23: Confirmation dialog before forgetting saved LAN bridge URL & PIN.
    pub confirm_forget_bridge_open: Signal<bool>,
    /// HIG-23: Confirmation dialog before clearing only the saved LAN bridge PIN.
    pub confirm_clear_bridge_pin_open: Signal<bool>,
    pub remote_jar_bridge_has_pin: Signal<bool>,
    pub remote_jar_bridge_connected: Signal<bool>,
    /// R7-HIG-04: True when bridge config is saved & enabled in runtime but awaiting first valid T4 JSON response.
    pub remote_jar_bridge_pending_verify: Signal<bool>,
    /// R5-HIG-02: Non-None when bridge startup/reload failed to read SQLite (fail-closed + Retry).
    pub remote_jar_bridge_read_error: Signal<Option<String>>,
    /// R5-HIG-02: True when persisted PIN lacks a node binding and awaits explicit user confirmation.
    pub remote_jar_bridge_legacy_unbound: Signal<bool>,
    /// R8-HIG-08: Exact disk URL associated with the unbound legacy PIN so editing the URL away
    /// immediately hides the legacy bind button and directs the user to save a new PIN.
    pub remote_jar_bridge_legacy_disk_url: Signal<Option<String>>,
    /// R6-HIG-08 + R8-HIG-02/03/06: Reactive snapshot of per-media-ID versioned unsaved watch
    /// history entries preserved when exit flush fails, synced strictly from FIFO worker state.
    pub pending_unsaved_histories: Signal<Vec<PendingUnsavedHistoryEntry>>,
    /// R8-HIG-05: Guards automatic paired-bridge expired-ticket re-resolution to at most once per playback.
    pub player_ticket_refresh_attempted: Signal<bool>,
    /// R9-HIG-02/09: True while a paired-bridge ticket renewal request is actively in flight.
    pub player_ticket_refresh_in_flight: Signal<bool>,
    /// R9-HIG-01: Active VOD playback identity & target isolated from `current_detail` browsing.
    pub active_vod_play_target: Signal<Option<ActiveVodPlayTarget>>,
    /// R9-HIG-09: Pending renewal confirmation tracking `AwaitingLoad -> AwaitingPosition`
    /// before announcing "已续签播放票据并续播".
    pub player_pending_renewal_notice: Signal<Option<PendingRenewalNotice>>,
    /// R10-HIG-07: True ONLY when the user explicitly selected FFmpeg compat remux in Inspector
    /// (separate from automatic fallback) so ticket renewal preserves explicit user mode.
    pub player_user_compat_remux: Signal<bool>,
    pub history_has_more: Signal<bool>,
    pub favorites_has_more: Signal<bool>,
    pub library_loading: Signal<bool>,
    pub history_loading: Signal<bool>,
    pub favorites_loading: Signal<bool>,
    history_req_seq: Signal<u64>,
    favorites_req_seq: Signal<u64>,
    history_read_in_flight: Signal<u64>,
    favorites_read_in_flight: Signal<u64>,
    history_page_limit: Signal<usize>,
    /// R9-HIG-06: Exact count of SQLite watch-history rows loaded so far (independent of prepended
    /// unsaved-only drafts) used as the stable SQLite pagination offset.
    history_db_loaded_count: Signal<usize>,
    favorites_page_limit: Signal<usize>,
    pub history_load_error: Signal<Option<String>>,
    pub favorites_load_error: Signal<Option<String>>,
    pub failed_discover_category: Signal<Option<(String, String)>>,
    pub last_submitted_search_query: Signal<Option<String>>,
    pub search_all_sites_failed: Signal<bool>,
    pub search_no_searchable_sites: Signal<bool>,
    lan_push_req_seq: Signal<u64>,
    pub lan_push_keep_background: Signal<bool>,
    pub last_error_detail: Signal<Option<String>>,
    pub player_error_message: Signal<Option<String>>,
    pub player_buffering_visible: Signal<bool>,
    buffering_debounce_nonce: Signal<u64>,
    pub mobile_pre_landscape_was_wide: Signal<bool>,
    pub mobile_pre_landscape_is_compact_phone: Signal<bool>,
    pub mobile_restore_portrait_only: Signal<bool>,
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
    /// Play request generation that originated from a quick-play card and has entered URL
    /// resolution. It remains live past the detail callback until commit or cancellation so
    /// restoring a mini-player can invalidate the in-flight fetch safely.
    pending_quick_play_seq: Signal<Option<PendingEpisode>>,
    pending_auto_next: Signal<Option<PendingEpisode>>,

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
    /// Keep iOS audio alive after the app enters the background when enabled.
    pub background_playback_enabled: Signal<bool>,
    /// Let the native iOS AVPlayerViewController expose PiP and AirPlay controls in place.
    pub ios_native_pip_controls: Signal<bool>,
    /// Set only when lifecycle paused an active playback session, so Active can resume it once.
    ios_progress_epoch: Signal<u64>,
    native_exit_reconciling: Signal<bool>,
    native_exit_confirmed: Signal<bool>,
    /// True when the native control was entered from a paused HUD state. A pair of
    /// timed progress samples is required before changing it to Playing.
    native_exit_check_paused: Signal<bool>,
    /// Physical AVPlayer pause requests awaiting a confirmed main-thread delivery. Tuple is
    /// `(stream_gen, url, pause_intent_seq, retry_count)` and is invalidated by Play or a new
    /// stream before every retry.
    pending_physical_pause: Signal<Option<PhysicalPause>>,
    /// True when VideoProps itself transitioned false -> true and the native host has already
    /// received an idempotent pause request. Such a request must not survive into AVKit playback.
    native_clock_sample: Signal<Option<(std::time::Instant, u64)>>,
    native_motion_count: Signal<u8>,
    native_video_ready: Signal<bool>,
    native_ready_mount: Signal<Option<u64>>,
    pending_native_end: Signal<bool>,
    ios_native_buffering: Signal<bool>,
    probe_waiting_pending: Signal<bool>,
    ios_scene_active: Signal<bool>,
    ios_paused_by_lifecycle: Signal<bool>,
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
    pub discover_loading: Signal<bool>,
    pub discover_load_error: Signal<Option<String>>,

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
    /// R9-HIG-05: Monotonic counter bumped whenever the user manually picks a play line on Detail
    /// so an in-flight `refresh_detail_resume_hint` callback cannot revert the manual choice.
    pub detail_selection_seq: Signal<u64>,
    pub active_episode_index: Signal<usize>,
    pub is_current_favorite: Signal<bool>,
    pub detail_resume_hint: Signal<Option<String>>,
    /// R9-HIG-07: Latest merged watch-history snapshot for the currently open Detail film so the
    /// primary Play button label and `play_episode` compute resume position via ONE shared resolver.
    pub detail_history_snapshot: Signal<Option<WatchHistory>>,

    // Player state
    pub player_title: Signal<String>,
    pub player_subtitle: Signal<String>,
    pub player_stream_url: Signal<String>,
    pub player_proxy_url: Signal<String>,
    pub player_is_live: Signal<bool>,
    pub player_state: Signal<PlayerState>,
    pub player_user_paused: Signal<bool>,
    pending_cross_switch_user_intent: Signal<Option<(u64, bool)>>,
    ios_paused_from_unknown: Signal<bool>,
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
    pub subtitle_url_input: Signal<String>,
    pub player_active_subtitle_index: Signal<Option<usize>>,
    pub player_subtitle_cues: Signal<Vec<core_player::SubtitleCue>>,
    pub subtitle_style: Signal<core_model::SubtitleStyleConfig>,
    pub online_subtitle_query: Signal<String>,
    pub online_subtitle_results: Signal<Vec<core_model::OnlineSubtitleResult>>,
    pub online_subtitle_loading: Signal<bool>,
    pub online_subtitle_error: Signal<Option<String>>,
    online_sub_req_seq: Signal<u64>,
    subtitle_resolve: Signal<Option<tokio::task::AbortHandle>>,
    strict_subtitle_urls: Signal<std::collections::HashSet<String>>,
    pub subtitle_selection_seq: Signal<u64>,
    pending_subtitle: Signal<Option<(usize, String)>>,
    pub player_danmaku_sources: Signal<Vec<core_model::DanmakuSource>>,
    pub player_active_danmaku_index: Signal<Option<usize>>,
    pub player_intro_skip_ms: Signal<u64>,
    pub player_outro_skip_ms: Signal<u64>,
    player_intro_skip_applied: Signal<bool>,
    player_outro_skip_applied: Signal<bool>,
    auto_next_requested: Signal<bool>,
    /// One-shot natural-end fence. A failed next-episode resolve must not cause the
    /// 500ms desktop clock to request the same episode forever.
    ended_consumed_gen: Signal<Option<u64>>,
    pub mobile_hold_rate: Signal<Option<f32>>,
    pub player_ui_stream_gen: Signal<u64>,
    player_ui_series_key: Signal<Option<(String, String)>>,
    pub player_stream_switching: Signal<bool>,
    switch_seq: Signal<u64>,
    skip_marker_edit_ver: Signal<u64>,
    pub audio_tracks_stream_gen: Signal<u64>,
    pub player_audio_tracks: Signal<Vec<core_player::AudioTrackOption>>,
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
    pub privacy: privacy::PrivacyState,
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
    pub pending_jar_retry: Signal<Option<PendingJarRetry>>,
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
    opening_installer: Signal<bool>,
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

#[derive(Clone, Copy, PartialEq)]
struct PendingEpisode {
    play: u64,
    switch: u64,
}

// A superseded request can already be inside the decoder/SQLite commit.
// Retire only the matching guard until a newer stream has actually published.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SwitchKind {
    CrossStream { play_seq: u64 },
    Live,
    Renewal { origin: u64 },
}

struct SwitchEntry {
    id: u64,
    kind: SwitchKind,
    admitted: bool,
    // A later, failed candidate must not revoke Stop on an admitted auto-next.
    stop_intent: Option<u64>,
}

struct StreamSwitchGuard {
    store: AppStore,
    id: u64,
    edit_ver: u64,
}
impl StreamSwitchGuard {
    fn published(&self) {
        let rt = self.store.rt();
        let generation = rt.current_stream_gen();
        // A later renewal can only have targeted the superseded stream. Its
        // late completion must neither block this stream nor release another guard.
        let overlapping = {
            let mut switches = rt.switches();
            switches.retain(|entry| match entry.kind {
                SwitchKind::Renewal { origin } => origin == generation,
                _ => entry.id >= self.id,
            });
            switches.len() > 1
        };
        if overlapping {
            self.store.enforce_switch_pause();
        }
    }
}
impl Drop for StreamSwitchGuard {
    fn drop(&mut self) {
        self.store.finish_stream_switch(self.id);
    }
}

impl AppStore {
    /// Creates a fresh store instance scoped to the current NSH App engine.
    pub fn new() -> Self {
        Self::with_runtime(StoreRuntime::new())
    }

    fn with_runtime(runtime: StoreRuntime) -> Self {
        let rt = Arc::new(runtime);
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
            tv_notice_nonce: signal(0),
            tv_digit_nonce: signal(0),
            tv_lan_push_starting: signal(false),
            tv_lan_push_error: signal(None),
            tv_focus_generation: signal(0),
            tv_grid_cols_discover: signal(5),
            tv_grid_cols_search: signal(3),
            tv_grid_cols_library: signal(4),
            tv_grid_cols_episodes: signal(6),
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
            confirm_delete_repo: signal(None),
            confirm_forget_bridge_open: signal(false),
            confirm_clear_bridge_pin_open: signal(false),
            remote_jar_bridge_has_pin: signal(false),
            remote_jar_bridge_connected: signal(false),
            remote_jar_bridge_pending_verify: signal(false),
            remote_jar_bridge_read_error: signal(None),
            remote_jar_bridge_legacy_unbound: signal(false),
            remote_jar_bridge_legacy_disk_url: signal(None),
            pending_unsaved_histories: signal(Vec::new()),
            player_ticket_refresh_attempted: signal(false),
            player_ticket_refresh_in_flight: signal(false),
            active_vod_play_target: signal_with(None, SignalEquals::Never),
            player_pending_renewal_notice: signal(None),
            player_user_compat_remux: signal(false),
            history_has_more: signal(false),
            favorites_has_more: signal(false),
            library_loading: signal(false),
            history_loading: signal(false),
            favorites_loading: signal(false),
            history_req_seq: signal(0),
            favorites_req_seq: signal(0),
            history_read_in_flight: signal(0),
            favorites_read_in_flight: signal(0),
            history_page_limit: signal(50),
            history_db_loaded_count: signal(0),
            favorites_page_limit: signal(50),
            history_load_error: signal(None),
            favorites_load_error: signal(None),
            failed_discover_category: signal(None),
            last_submitted_search_query: signal(None),
            search_all_sites_failed: signal(false),
            search_no_searchable_sites: signal(false),
            lan_push_req_seq: signal(0),
            lan_push_keep_background: signal(false),
            last_error_detail: signal(None),
            player_error_message: signal(None),
            player_buffering_visible: signal(false),
            buffering_debounce_nonce: signal(0),
            mobile_pre_landscape_was_wide: signal(false),
            mobile_pre_landscape_is_compact_phone: signal(true),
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
            pending_quick_play_seq: signal(None),
            pending_auto_next: signal(None),
            mobile_landscape: signal(false),
            mobile_landscape_side: signal(0),
            mobile_portrait_restore_seq: signal(0),
            mobile_portrait_restore_active: signal(false),
            mobile_restore_portrait_only: signal(false),
            mobile_screen_locked: signal(false),
            mobile_brightness: signal(80),
            mobile_long_press_2x: signal(false),
            mobile_live_drawer_open: signal(false),
            player_pip_active: signal(false),
            auto_pip_enabled: signal(true),
            background_playback_enabled: signal(false),
            ios_native_pip_controls: signal(false),
            ios_progress_epoch: signal(0),
            native_exit_reconciling: signal(false),
            native_exit_confirmed: signal(false),
            native_exit_check_paused: signal(false),
            pending_physical_pause: signal(None),
            native_clock_sample: signal(None),
            native_motion_count: signal(0),
            native_video_ready: signal(false),
            native_ready_mount: signal(None),
            pending_native_end: signal(false),
            ios_native_buffering: signal(false),
            probe_waiting_pending: signal(false),
            ios_scene_active: signal(true),
            ios_paused_by_lifecycle: signal(false),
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
            discover_loading: signal(false),
            discover_load_error: signal(None),
            search_query: signal(String::new()),
            search_results: signal(Vec::new()),
            search_status: signal("输入关键词并按搜索，并发查询全部支持搜索的站点".to_string()),
            searching: signal(false),
            current_detail: signal(None),
            detail_alt_sources: signal(Vec::new()),
            detail_alt_searching: signal(false),
            selected_play_flag: signal(String::new()),
            detail_selection_seq: signal(0),
            active_episode_index: signal(0),
            is_current_favorite: signal(false),
            detail_resume_hint: signal(None),
            detail_history_snapshot: signal(None),
            player_title: signal("未在播放".to_string()),
            player_subtitle: signal(String::new()),
            player_stream_url: signal(String::new()),
            player_proxy_url: signal(String::new()),
            player_is_live: signal(false),
            player_state: signal(PlayerState::Idle),
            player_user_paused: signal(false),
            pending_cross_switch_user_intent: signal(None),
            ios_paused_from_unknown: signal(false),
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
            subtitle_url_input: signal(String::new()),
            player_active_subtitle_index: signal(None),
            player_subtitle_cues: signal(Vec::new()),
            subtitle_style: signal(core_model::SubtitleStyleConfig::default()),
            online_subtitle_query: signal(String::new()),
            online_subtitle_results: signal(Vec::new()),
            online_subtitle_loading: signal(false),
            online_subtitle_error: signal(None),
            online_sub_req_seq: signal(0),
            subtitle_resolve: signal_with(None, SignalEquals::Never),
            strict_subtitle_urls: signal(Default::default()),
            subtitle_selection_seq: signal(0),
            pending_subtitle: signal(None),
            player_danmaku_sources: signal(Vec::new()),
            player_active_danmaku_index: signal(None),
            player_intro_skip_ms: signal(0),
            player_outro_skip_ms: signal(0),
            player_intro_skip_applied: signal(false),
            player_outro_skip_applied: signal(false),
            auto_next_requested: signal(false),
            ended_consumed_gen: signal(None),
            mobile_hold_rate: signal(None),
            player_ui_stream_gen: signal(0),
            player_ui_series_key: signal(None),
            player_stream_switching: signal(false),
            switch_seq: signal(0),
            skip_marker_edit_ver: signal(0),
            audio_tracks_stream_gen: signal(0),
            player_audio_tracks: signal(Vec::new()),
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
            privacy: privacy::PrivacyState::new(),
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
            pending_jar_retry: signal(None),
            cloud_qr_modal: signal(None),
            cloud_qr_seq: signal(0),
            update_prefs: signal(UpdatePreferences::default()),
            update_checking: signal(false),
            update_check_result: signal(None),
            update_error: signal(None),
            update_modal_open: signal(false),
            update_download_progress: signal(None),
            opening_installer: signal(false),
        };

        store.bind_system_media_session();
        store.bind_ios_lifecycle_listener();
        store.bind_proxy_ticket_expiry_listener();
        store.bind_unsaved_history_sync_listener();
        store.bind_mpv_clock_poller();
        store.bootstrap();
        store
    }

    /// R10-HIG-13: Receives background `ProgressTick` / `PollMpvClock` auto-save results from the
    /// FIFO playback worker and keeps mounted History UI banners & row timestamps live in sync.
    fn bind_unsaved_history_sync_listener(&self) {
        let Some(mut rx_ui) = self
            .rt()
            .unsaved_ui_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let store = *self;
        self.spawn_app(async move {
            while let Some((unsaved_snap, updated_rec)) = rx_ui.recv().await {
                store.pending_unsaved_histories.set(unsaved_snap);
                if let Some(rec) = updated_rec {
                    store.history_items.update(|list| {
                        if let Some(existing) = list
                            .iter_mut()
                            .find(|h| h.site_key == rec.site_key && h.vod_id == rec.vod_id)
                            && rec.updated_at >= existing.updated_at
                        {
                            *existing = rec;
                        }
                    });
                }
            }
        });
    }

    /// R10-HIG-06: On `libmpv` desktop builds (where native `<video>` is unmounted), polls real
    /// `time-pos` / `duration` through the FIFO playback worker every 500ms while playing so UI
    /// progress, danmaku, watch-history ticks, and ticket renewal always see actual playback time.
    fn bind_mpv_clock_poller(&self) {
        if self.rt().backend_name != "libmpv" {
            return;
        }
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx_tick, mut rx_tick) = mpsc::unbounded_channel::<()>();
            tokio_rt().spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_millis(500));
                loop {
                    interval.tick().await;
                    if tx_tick.send(()).is_err() {
                        break;
                    }
                }
            });
            while rx_tick.recv().await.is_some() {
                let generation = store.player_ui_stream_gen.get_untracked();
                if store.player_stream_switching.get_untracked()
                    || generation == 0
                    || generation != rt.current_stream_gen()
                {
                    continue;
                }
                // loadfile is asynchronous. Recheck while the inspector is visible,
                // including a paused film and late adaptive audio tracks.
                if !store.player_is_live.get_untracked()
                    && store.desktop_player_inspector_open.get_untracked()
                    && store.desktop_inspector_tab.get_untracked() == 3
                    && store.route.get_untracked() == Route::Player
                {
                    let (reply, result) = oneshot::channel();
                    let _ = rt.playback_cmd_tx.send(PlaybackCommand::ListAudio {
                        stream_gen: generation,
                        reply,
                    });
                    if let Ok(tracks) = result.await
                        && generation == rt.current_stream_gen()
                        && generation == store.player_ui_stream_gen.get_untracked()
                        && !store.player_stream_switching.get_untracked()
                        && store
                            .player_audio_tracks
                            .with_untracked(|current| *current != tracks)
                    {
                        store.audio_tracks_stream_gen.set(generation);
                        store.player_audio_tracks.set(tracks);
                    }
                }
                // A paused stream still needs polling for asynchronous decoder Error/Ended
                // transitions. Progress and history remain frozen while paused below.
                if !matches!(
                    store.player_state.get_untracked(),
                    PlayerState::Playing | PlayerState::Buffering | PlayerState::Paused
                ) {
                    continue;
                }
                let status_only = store.playback_paused()
                    || store.player_state.get_untracked() == PlayerState::Paused;
                let poll_seek = rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire);
                let gen_now = generation;
                let poll_op = rt
                    .transport_op_seq
                    .load(std::sync::atomic::Ordering::Acquire);
                if gen_now == 0 {
                    continue;
                }
                let (rep_tx, rep_rx) = oneshot::channel();
                if rt
                    .playback_cmd_tx
                    .send(PlaybackCommand::PollMpvClock {
                        stream_gen: gen_now,
                        status_only,
                        reply: rep_tx,
                    })
                    .is_ok()
                    && let Ok((pos_ms, dur_ms, st, action)) = rep_rx.await
                    && rt.current_stream_gen() == gen_now
                    && rt
                        .transport_op_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == poll_op
                    && !store.player_stream_switching.get_untracked()
                    && store.player_ui_stream_gen.get_untracked() == gen_now
                {
                    if !matches!(st, PlayerState::Error(_))
                        && (status_only
                            || store.playback_paused()
                            || poll_seek
                                != rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire))
                    {
                        continue;
                    }
                    if store.player_is_live.get_untracked() {
                        store.apply_live_clock_state(st);
                        continue;
                    }
                    match st {
                        PlayerState::Ended => {
                            store.on_native_video_end();
                            continue;
                        }
                        PlayerState::Paused => {
                            store.player_state.set(PlayerState::Paused);
                            store.reset_buffering_indicator();
                            continue;
                        }
                        PlayerState::Error(ref msg) => {
                            store.cancel_native_reconciliation();
                            store.player_error_message.set(Some(msg.clone()));
                            store.show_toast(msg.clone());
                            store.player_state.set(st);
                            continue;
                        }
                        PlayerState::Playing | PlayerState::Buffering => {
                            // Do not let a paused user intent turn a transport snapshot into
                            // visible playback or advance the clock.
                            if store.player_user_paused.get_untracked() {
                                continue;
                            }
                            if store.player_state.get_untracked() != st {
                                store.player_state.set(st);
                            }
                        }
                        _ => continue,
                    }
                    if !rt.progress_guard.should_accept_progress(pos_ms) {
                        continue;
                    }

                    store.player_position_ms.set(pos_ms);
                    store
                        .danmaku_pos_anchor
                        .set((pos_ms, std::time::Instant::now()));
                    if dur_ms > 0 {
                        store.player_duration_ms.set(dur_ms);
                    }
                    store.apply_series_markers(pos_ms, dur_ms, action);
                }
            }
        });
    }

    /// R8-HIG-05: Subscribes ONCE to verified paired-bridge `401 X-Dragonfly-Ticket-Expired: 1`
    /// proxy events so ALL backends (Native `<video>`, FFmpeg compat remux, AND `libmpv`) share
    /// the exact same bounded ticket-renewal recovery service without text heuristics.
    fn bind_proxy_ticket_expiry_listener(&self) {
        let Some(proxy) = self.rt().media_proxy.clone() else {
            return;
        };
        let mut brx = proxy.subscribe_ticket_expired();
        let (tx_ui, mut rx_ui) = mpsc::unbounded_channel::<String>();
        tokio_rt().spawn(async move {
            loop {
                match brx.recv().await {
                    Ok(token) => {
                        if tx_ui.send(token).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let store = *self;
        self.spawn_app(async move {
            while let Some(expired_token) = rx_ui.recv().await {
                store.handle_proxy_ticket_expired_token(&expired_token);
            }
        });
    }

    fn handle_proxy_ticket_expired_token(&self, expired_token: &str) {
        if self.player_is_live.get_untracked() {
            return;
        }
        let active_proxy_url = self.player_proxy_url.get_untracked();
        if LocalMediaProxy::token_for_proxy_url(&active_proxy_url) != Some(expired_token) {
            return;
        }
        if let Some(ref proxy) = self.rt().media_proxy {
            let _ = proxy.take_ticket_expired(&active_proxy_url);
        }
        let _ = self.handle_verified_ticket_expired();
    }

    /// R8-HIG-05 + R9-HIG-01/02/03/09: Shared verified ticket-expiration recovery entrypoint for
    /// Native `<video>`, FFmpeg compat remux, and `libmpv`. Returns `true` when expiry was handled.
    fn handle_verified_ticket_expired(&self) -> bool {
        if self.player_is_live.get_untracked() {
            return false;
        }
        if self.player_ticket_refresh_in_flight.get_untracked() {
            return true;
        }
        if self.player_ticket_refresh_attempted.get_untracked() {
            let msg =
                "播放票据已过期，自动续签已用尽，请检查配对安卓节点连接后重新播放".to_string();
            self.player_pending_renewal_notice.set(None);
            self.reset_buffering_indicator();
            self.cancel_native_reconciliation();
            self.player_state.set(PlayerState::Error(msg.clone()));
            self.player_error_message.set(Some(msg.clone()));
            self.player_notice.set(msg);
            return true;
        }
        let Some(target) = self.active_vod_play_target.get_untracked() else {
            return false;
        };
        let rt = self.rt();
        // R10-HIG-04 + R10-HIG-09: Fence active session against committed `stream_gen` (NOT
        // candidate `play_req_seq`, so failed switches preserve Film A's renewal!) and effective
        // `core_spider::active_bridge_gen()` (NOT submit-intent `conn_gen`, so a failed SQLite
        // Save leaving Node A alive does NOT falsely mark Node A disconnected!).
        if target.stream_gen != rt.current_stream_gen()
            || target.repo_gen != self.repo_gen.get_untracked()
        {
            return false;
        }
        if !rt.is_bridge_runtime_connected()
            || target.bridge_gen == 0
            || core_spider::active_bridge_gen() != target.bridge_gen
        {
            let msg = "局域网安卓爬虫桥已断开或配对码已变更，请重新连接后再试".to_string();
            self.player_pending_renewal_notice.set(None);
            self.reset_buffering_indicator();
            self.cancel_native_reconciliation();
            self.player_state.set(PlayerState::Error(msg.clone()));
            self.player_error_message.set(Some(msg.clone()));
            self.player_notice.set(msg);
            return true;
        }
        self.refresh_expired_bridge_playback_once(target)
    }

    fn cross_switch_active(&self) -> bool {
        self.rt()
            .switches()
            .iter()
            .any(|s| !matches!(s.kind, SwitchKind::Renewal { .. }))
    }

    fn renewal_origin(&self) -> Option<u64> {
        let rt = self.rt();
        let switches = rt.switches();
        if switches
            .iter()
            .any(|s| !matches!(s.kind, SwitchKind::Renewal { .. }))
        {
            return None;
        }
        switches.iter().find_map(|entry| match entry.kind {
            SwitchKind::Renewal { origin } => Some(origin),
            _ => None,
        })
    }

    // Only explicit user commands advance this sequence. Home is an
    // independent output constraint, never an implicit change of user intent.
    fn record_explicit_pause(&self, paused: bool) -> u64 {
        let seq = self.rt().record_user_pause_intent(paused);
        self.player_user_paused.set(paused);
        self.pending_cross_switch_user_intent
            .set(self.cross_switch_active().then_some((seq, paused)));
        seq
    }

    fn pending_episode(&self) -> PendingEpisode {
        PendingEpisode {
            play: self.play_req_seq.get_untracked(),
            switch: self.switch_seq.get_untracked(),
        }
    }

    fn cancel_pending_episode(&self, request: PendingEpisode) -> bool {
        if request.play != self.play_req_seq.get_untracked()
            || !self.rt().cancel_uncommitted_play(request.play)
        {
            return false;
        }
        self.play_req_seq.set(request.play.wrapping_add(1));
        self.loading.set(false);
        self.finish_stream_switch(request.switch);
        true
    }

    fn target_auto_next(&self, paused: bool, stop: bool) -> bool {
        if self.player_state.get_untracked() != PlayerState::Ended {
            return false;
        }
        let Some(request) = self.pending_auto_next.get_untracked() else {
            return false;
        };
        let rt = self.rt();
        let (seq, admitted, cancelled) = {
            let mut switches = rt.switches();
            let Some(entry) = switches.iter_mut().find(|s| {
                s.id == request.switch
                    && s.kind
                        == SwitchKind::CrossStream {
                            play_seq: request.play,
                        }
            }) else {
                return false;
            };
            if stop && !entry.admitted {
                return false;
            }
            let seq = rt.record_user_pause_intent(paused);
            let admitted = entry.admitted;
            entry.stop_intent = stop.then_some(seq);
            let cancelled = if stop {
                // Advance admission under the same lock. A newer unresolved C
                // cannot take over after Stop, but B may already own the decoder.
                let next = rt
                    .play_seq
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                    .wrapping_add(1);
                switches
                    .retain(|s| s.admitted || !matches!(s.kind, SwitchKind::CrossStream { .. }));
                Some((next, switches.is_empty()))
            } else {
                None
            };
            (seq, admitted, cancelled)
        };
        if let Some((next, empty)) = cancelled {
            self.play_req_seq.set(next);
            self.loading.set(false);
            if empty {
                self.player_stream_switching.set(false);
            }
        }
        self.pending_cross_switch_user_intent
            .set(Some((seq, paused)));
        // The next episode can already own the controller while A still shows EOF.
        // Only this A-derived admission can authorize an early command on B.
        if let Some(next) = rt.committed_vod()
            && next.generation != self.player_ui_stream_gen.get_untracked()
            && next.generation == rt.current_stream_gen()
            && self.player_ui_series_key.get_untracked() == Some((next.site, next.vod))
            && admitted
        {
            self.send_pause_for_generation(
                paused || self.background_requires_pause(),
                next.generation,
            );
        }
        true
    }

    fn pause_from_media_session(&self) {
        if self.target_auto_next(true, false) {
            return;
        }
        if self.transport_terminal() {
            return;
        }
        if !self.cross_switch_active() && self.control_generation().is_none() {
            return;
        }
        let props_already_paused =
            self.playback_paused() || self.player_state.get_untracked() == PlayerState::Paused;
        self.set_media_intent(true);
        // A mounted Video receives a real false -> true property edge. Do not
        // keep a deferred write that could undo a later native Play.
        if !props_already_paused && self.native_video_ref.get_untracked().is_some() {
            self.invalidate_physical_pause();
        } else {
            self.force_pause_native();
        }
    }

    fn set_media_intent(&self, user_paused: bool) {
        self.cancel_native_reconciliation();
        if !user_paused {
            // A newer Play supersedes every pending physical pause, including one queued on the
            // iOS main thread while an AVKit item was being replaced.
            self.invalidate_physical_pause();
        }
        self.ios_paused_from_unknown.set(false);
        self.record_explicit_pause(user_paused);
        let lifecycle = !user_paused && self.background_requires_pause();
        self.ios_paused_by_lifecycle.set(lifecycle);
        let paused = user_paused || lifecycle;
        self.player_state.set(if paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        });
        self.reset_buffering_indicator();
        self.send_lifecycle_pause_command(paused);
    }

    fn background_requires_pause(&self) -> bool {
        !self.ios_scene_active.get_untracked()
            && !self.background_playback_enabled.get_untracked()
            && !self.ios_native_pip_controls.get_untracked()
    }

    fn stop_from_media_session(&self) {
        if self.route.get_untracked() == Route::Live || self.player_is_live.get_untracked() {
            self.leave_live_view();
        } else if self.target_auto_next(true, true) {
            // The admitted auto-next transaction still has to publish (paused).
        } else if let Some(request) = self.pending_auto_next.get_untracked()
            && self.cancel_pending_episode(request)
        {
            self.pending_auto_next.set(None);
            self.auto_next_requested.set(false);
            if !self.transport_terminal() {
                self.pause_from_media_session();
            }
        } else {
            self.pause_from_media_session();
        }
    }

    fn play_from_media_session(&self) {
        if self.route.get_untracked() == Route::Live && !self.player_is_live.get_untracked() {
            self.play_active_live_channel();
        } else if self.target_auto_next(false, false) {
            // Keep A at EOF until B is published.
        } else if self.cross_switch_active() && !self.transport_terminal() {
            self.set_media_intent(false);
        } else if matches!(
            self.player_state.get_untracked(),
            PlayerState::Paused | PlayerState::Ended
        ) {
            self.toggle_play_pause();
        }
    }

    fn enforce_switch_pause(&self) {
        let intent = self
            .pending_cross_switch_user_intent
            .get_untracked()
            .filter(|(seq, _)| *seq == self.rt().current_pause_intent_seq());
        if self.current_bound_stream_gen().is_none() || self.transport_terminal() {
            return;
        }
        let explicit = self.rt().latest_user_paused();
        self.player_user_paused.set(explicit);
        let lifecycle = !explicit && self.background_requires_pause();
        self.ios_paused_by_lifecycle.set(lifecycle);
        let desired = explicit || lifecycle || self.ios_paused_from_unknown.get_untracked();
        let was_paused = self.player_state.get_untracked() == PlayerState::Paused;
        if desired {
            self.player_state.set(PlayerState::Paused);
            self.reset_buffering_indicator();
        } else if was_paused {
            self.player_state.set(PlayerState::Playing);
        }
        // A command issued between commit and publication deliberately carried
        // the previous generation. Reconcile against the now-published owner.
        if desired || was_paused || intent.is_some() {
            self.send_lifecycle_pause_command(desired);
        }
    }

    fn media_state(state: &PlayerState) -> MediaSessionPlaybackState {
        match state {
            PlayerState::Playing | PlayerState::Buffering => MediaSessionPlaybackState::Playing,
            PlayerState::Paused => MediaSessionPlaybackState::Paused,
            _ => MediaSessionPlaybackState::None,
        }
    }

    /// Connects Dragonfly's active playback to the OS Now Playing / Lock Screen / Control Center /
    /// AirPods / Mac Media Keys via native `nsh_core::media_session` (Apple HIG Playing Video & AirPlay).
    fn bind_system_media_session(&self) {
        let store = *self;
        self.root_owner.run(move || {
            set_media_action_handler(MediaSessionAction::Play, move || {
                store.play_from_media_session()
            });
            set_media_action_handler(MediaSessionAction::Pause, move || {
                store.pause_from_media_session()
            });
            set_media_action_handler(MediaSessionAction::Stop, move || {
                store.stop_from_media_session()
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
                set_media_playback_state(Self::media_state(&state));
            });
        });
    }

    /// Keeps iOS playback alive only when the user opted into background audio or native PiP.
    /// Desktop lifecycle transitions are intentionally ignored because minimizing a desktop
    /// window must not unexpectedly pause or resume its player.
    fn bind_ios_lifecycle_listener(&self) {
        let store = *self;
        self.root_owner.run(move || {
            effect(move || {
                let is_ios =
                    cfg!(target_os = "ios") || matches!(nsh_core::element::try_os(), Some(Os::Ios));
                if !is_ios {
                    return;
                }
                // A stream can finish resolving after the scene is already backgrounded.
                let playing = matches!(
                    store.player_state.get(),
                    PlayerState::Playing | PlayerState::Buffering
                );
                // Re-run when an in-flight switch publishes a new stream in the background.
                let _ = store.player_stream_switching.get();
                let _ = store.player_ui_stream_gen.get();
                let scene = lifecycle();
                let active = scene == nsh_core::platform::Lifecycle::Active;
                if active != store.ios_scene_active.get_untracked() {
                    store.ios_scene_active.set(active);
                    store.arm_native_pause_check();
                }
                match scene {
                    nsh_core::platform::Lifecycle::Background => {
                        store.mobile_hold_rate.set(None);
                        if playing
                            || store.native_exit_reconciling.get_untracked()
                            || store.cross_switch_active()
                        {
                            store.handle_ios_lifecycle_background();
                        }
                    }
                    nsh_core::platform::Lifecycle::Active => {
                        store.handle_ios_lifecycle_active();
                    }
                    nsh_core::platform::Lifecycle::Inactive => {
                        // Losing touch ownership must also release a temporary speed boost.
                        store.mobile_hold_rate.set(None);
                    }
                }
            });
        });
    }

    /// Only issue commands for the session published to this surface. A worker can
    /// commit B and spend time fetching history while the user still sees A.
    pub(crate) fn displayed_stream_gen(&self) -> Option<u64> {
        let generation = self.player_ui_stream_gen.get_untracked();
        // Same-episode ticket renewal temporarily marks the store as switching while
        // retaining the visible stream. User pause/seek commands must still bind to
        // that original generation and be reconciled after reload_vod. Cross-stream
        // candidates remain fenced by the switching barrier.
        ((!self.player_stream_switching.get_untracked()
            || self.renewal_origin() == Some(generation)
                && self.player_ticket_refresh_in_flight.get_untracked())
            && generation == self.rt().current_stream_gen()
            && generation != 0
            && self.player_is_live.get_untracked()
                == self.player_ui_series_key.with_untracked(Option::is_none))
        .then_some(generation)
    }

    /// Host lifecycle events are valid while a candidate is resolving when the
    /// node still belongs to the currently displayed stream. Business commands
    /// continue to use displayed_stream_gen(), which also fences switching.
    pub(crate) fn current_bound_stream_gen(&self) -> Option<u64> {
        let generation = self.player_ui_stream_gen.get_untracked();
        (generation != 0
            && generation == self.rt().current_stream_gen()
            && self.player_is_live.get_untracked()
                == self.player_ui_series_key.with_untracked(Option::is_none))
        .then_some(generation)
    }

    #[cfg(test)]
    async fn await_test_publication(&self) {
        let gate = self.rt().publication_gate.lock().unwrap().take();
        if let Some((arrived, release)) = gate {
            let _ = arrived.send(());
            let _ = release.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn publish_test_stream(&self) {
        self.publish_vod_identity(self.rt().commit_vod_stream_claim(), "test", "test");
    }

    fn native_output_url(&self) -> String {
        let mut url = self.player_proxy_url.get_untracked();
        if url.is_empty() {
            url = self.player_stream_url.get_untracked();
        }
        url
    }

    fn native_control_status(&self) -> NativePlaybackControlStatus {
        (self.rt().native_control_probe)(&self.native_output_url())
    }

    fn invalidate_physical_pause(&self) {
        self.rt()
            .physical_pause_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.pending_physical_pause.set(None);
    }

    fn force_pause_native(&self) {
        let url = self.native_output_url();
        let generation = self.player_ui_stream_gen.get_untracked();
        if generation == 0 || url.is_empty() || self.player_backend_name.get_untracked() == "libmpv"
        {
            return;
        }
        let rt = self.rt();
        let epoch = rt
            .physical_pause_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let lifetime = Duration::from_millis(600);
        self.pending_physical_pause.set(Some(PhysicalPause {
            deadline: std::time::Instant::now() + lifetime,
            attempts_left: 4,
            is_retry: false,
            generation,
            mount_gen: self.current_video_host_mount_gen(),
            url,
            intent: rt.current_pause_intent_seq(),
            epoch,
        }));
        self.retry_pending_physical_pause();
        if self.pending_physical_pause.with_untracked(Option::is_none) {
            return;
        }
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(lifetime, move || {
                if store
                    .pending_physical_pause
                    .with_untracked(|p| p.as_ref().is_some_and(|p| p.epoch == epoch))
                {
                    store.invalidate_physical_pause();
                }
            });
            for delay in [60, 150, 350] {
                set_timeout(Duration::from_millis(delay), move || {
                    if store
                        .pending_physical_pause
                        .with_untracked(|p| p.as_ref().is_some_and(|p| p.epoch == epoch))
                    {
                        store.retry_pending_physical_pause();
                    }
                });
            }
        });
    }

    fn retry_pending_physical_pause(&self) {
        let Some(mut request) = self.pending_physical_pause.get_untracked() else {
            return;
        };
        let rt = self.rt();
        let weak = Arc::downgrade(&rt);
        // This predicate also runs on UIKit's main queue, immediately before
        // AVPlayer.pause. Never capture a UI-thread-only Signal in it.
        let valid: PauseValidity = Arc::new(move || {
            weak.upgrade().is_some_and(|rt| {
                std::time::Instant::now() < request.deadline
                    && rt.current_stream_gen() == request.generation
                    && rt
                        .video_host_mount_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        == request.mount_gen
                    && rt.current_pause_intent_seq() == request.intent
                    && rt
                        .physical_pause_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
                        == request.epoch
            })
        });
        if request.attempts_left == 0
            || self.player_ui_stream_gen.get_untracked() != request.generation
            || self.native_output_url() != request.url
            || !valid()
        {
            self.invalidate_physical_pause();
            return;
        }
        // AVKit can resume without a Store command. A fresh Pause may stop it,
        // but a retry must yield to either playback or a pending native Play.
        let status = self.native_control_status();
        if !valid()
            || status == NativePlaybackControlStatus::Paused
            || (request.is_retry
                && self.ios_native_pip_controls.get_untracked()
                && matches!(
                    status,
                    NativePlaybackControlStatus::Playing | NativePlaybackControlStatus::Waiting
                ))
        {
            self.invalidate_physical_pause();
            return;
        }
        request.attempts_left -= 1;
        request.is_retry = true;
        self.pending_physical_pause.set(Some(request.clone()));
        if (rt.native_force_pause)(&request.url, valid)
            || request.attempts_left == 0
            || std::time::Instant::now() >= request.deadline
        {
            self.invalidate_physical_pause();
        }
    }

    fn transport_terminal(&self) -> bool {
        matches!(
            self.player_state.get_untracked(),
            PlayerState::Idle | PlayerState::Ended | PlayerState::Error(_)
        )
    }

    fn handle_ios_lifecycle_background(&self) {
        self.ios_scene_active.set(false);
        self.rt().output_suspended.store(
            self.background_requires_pause(),
            std::sync::atomic::Ordering::Release,
        );
        if !matches!(self.route.get_untracked(), Route::Player | Route::Live) {
            return;
        }
        let rt = self.rt();
        let stream_gen = self.player_ui_stream_gen.get_untracked();
        if stream_gen != 0 {
            let _ = rt.playback_cmd_tx.send(PlaybackCommand::ProgressTick {
                series: self.player_ui_series_key.get_untracked(),
                stream_gen,
                update: ProgressUpdate::Flush,
            });
        }
        if self.background_playback_enabled.get_untracked()
            || self.ios_native_pip_controls.get_untracked()
            || self.transport_terminal()
        {
            return;
        }
        // Sample before forcing physical pause: afterwards Paused is ambiguous.
        let probing = !self.cross_switch_active()
            && (self.native_exit_reconciling.get_untracked()
                || self.native_exit_confirmed.get_untracked());
        let status = probing.then(|| self.native_control_status());
        if let Some(status) = status {
            self.cancel_native_reconciliation();
            match status {
                NativePlaybackControlStatus::Paused => {
                    self.ios_paused_by_lifecycle.set(false);
                    self.sync_native_intent(true);
                    self.force_pause_native();
                    return;
                }
                NativePlaybackControlStatus::Playing | NativePlaybackControlStatus::Waiting => {
                    self.record_explicit_pause(false);
                }
                NativePlaybackControlStatus::Unknown => {
                    // Neither a pre-exit tick nor a missing sample proves intent.
                    // Suspend output, leaving explicit user intent untouched.
                    self.ios_paused_from_unknown.set(true);
                    self.ios_paused_by_lifecycle.set(false);
                    self.player_state.set(PlayerState::Paused);
                    self.send_lifecycle_pause_command(true);
                    self.force_pause_native();
                    self.reset_buffering_indicator();
                    return;
                }
            }
        }
        self.force_pause_native();
        if !should_pause_ios_playback(self.player_user_paused.get_untracked(), false, false)
            || self.ios_paused_from_unknown.get_untracked()
        {
            self.ios_paused_by_lifecycle.set(false);
            return;
        }
        if self.ios_paused_by_lifecycle.get_untracked() {
            return;
        }
        self.ios_paused_by_lifecycle.set(true);
        self.player_state.set(PlayerState::Paused);
        self.send_lifecycle_pause_command(true);
        self.reset_buffering_indicator();
    }

    fn handle_ios_lifecycle_active(&self) {
        self.ios_scene_active.set(true);
        self.rt()
            .output_suspended
            .store(false, std::sync::atomic::Ordering::Release);
        if self.ios_paused_from_unknown.get_untracked() {
            // We paused the output ourselves, so a later Paused observation cannot
            // prove that AVKit was playing. Require a fresh Play to resume.
            return;
        }
        if !self.ios_paused_by_lifecycle.get_untracked()
            || (!self.cross_switch_active() && self.control_generation().is_none())
        {
            return;
        }
        self.ios_paused_by_lifecycle.set(false);
        if !matches!(self.route.get_untracked(), Route::Player | Route::Live)
            || !matches!(self.player_state.get_untracked(), PlayerState::Paused)
            || self.player_user_paused.get_untracked()
        {
            return;
        }
        self.invalidate_physical_pause();
        self.player_state.set(PlayerState::Playing);
        self.send_lifecycle_pause_command(false);
    }

    pub fn playback_paused(&self) -> bool {
        self.player_user_paused.get()
            || self.ios_paused_by_lifecycle.get()
            || self.ios_paused_from_unknown.get()
    }

    fn send_lifecycle_pause_command(&self, paused: bool) {
        // The FIFO checks generation AND series under the controller lock. Never
        // re-tag an old visible command with an unpublished replacement's ID.
        self.send_pause_for_generation(paused, self.player_ui_stream_gen.get_untracked());
    }

    fn rollback_transport(&self, actual: bool, state: PlayerState, retry_background: bool) {
        let unknown = self.ios_paused_from_unknown.get_untracked();
        let lifecycle = self.background_requires_pause() || unknown;
        self.record_explicit_pause(actual && !lifecycle);
        self.ios_paused_by_lifecycle.set(lifecycle && !unknown);
        if !lifecycle && !actual {
            self.invalidate_physical_pause();
        }
        self.player_state.set(
            if lifecycle && !matches!(state, PlayerState::Error(_) | PlayerState::Ended) {
                PlayerState::Paused
            } else {
                state
            },
        );
        // Home may have seen an optimistic user pause and skipped its own command.
        // Retry the physical pause once under the active background constraint.
        if retry_background && lifecycle && !actual && !self.transport_terminal() {
            self.send_transport_checked(true, self.player_ui_stream_gen.get_untracked(), false);
        }
    }

    fn send_pause_for_generation(&self, paused: bool, stream_gen: u64) {
        self.send_transport_checked(paused, stream_gen, true);
    }

    fn send_transport_checked(&self, paused: bool, stream_gen: u64, retry_background: bool) {
        if stream_gen == 0 {
            return;
        }
        let rt = self.rt();
        let (tx, rx) = oneshot::channel();
        let intent_seq = rt.current_pause_intent_seq();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::SetPaused {
            replay: false,
            series: self.player_ui_series_key.get_untracked(),
            stream_gen,
            paused,
            op_seq: rt
                .transport_op_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1,
            history_limit: self.history_page_limit.get_untracked().max(50),
            reply: tx,
        });
        let store = *self;
        self.spawn_app(async move {
            let Ok((op, requested, actual, state, _, _, _, error, _, _)) = rx.await else {
                return;
            };
            if store.current_bound_stream_gen() != Some(stream_gen)
                || rt
                    .transport_op_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    != op
                || store.transport_terminal()
            {
                return;
            }
            if intent_seq != rt.current_pause_intent_seq() {
                return;
            }
            if error.is_some() || requested != actual {
                store.rollback_transport(actual, state, retry_background);
                store.show_toast("播放状态同步失败，请重试");
            } else if !store.player_stream_switching.get_untracked()
                && store
                    .pending_cross_switch_user_intent
                    .get_untracked()
                    .is_some_and(|(seq, _)| seq == intent_seq)
            {
                store.pending_cross_switch_user_intent.set(None);
            }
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

    /// Maps raw technical/engine error text into calm, user-friendly Chinese guidance (HIG-21).
    /// Splits any friendly Chinese operation prefix from the underlying reason FIRST so short
    /// POSIX/technical codes like `"读取观看历史失败：EACCES"` never sneak past ASCII filtering.
    /// Full diagnostic details are preserved in `rt.logs` and opt-in `last_error_detail`.
    pub fn humanize_error_message(raw: &str) -> String {
        fn is_cjk(c: char) -> bool {
            ('\u{4E00}'..='\u{9FFF}').contains(&c)
        }
        let first_line = raw.trim().lines().next().unwrap_or("").trim();
        let cleaned = first_line
            .split("Caused by:")
            .next()
            .unwrap_or(first_line)
            .trim();
        // R7-HIG-05: Split on the first full-width `：` OR ASCII `:` that is NOT inside an
        // embedded timestamp (`05:21` / `01:05:21`) so time durations are NEVER truncated to `"05"`.
        let split_pos = cleaned.char_indices().find_map(|(byte_idx, ch)| {
            if ch == '：' {
                Some((byte_idx, ch.len_utf8()))
            } else if ch == ':' {
                let prev_is_digit = cleaned[..byte_idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_digit());
                let next_is_digit = cleaned[byte_idx + 1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit());
                if prev_is_digit && next_is_digit {
                    None
                } else {
                    Some((byte_idx, 1))
                }
            } else {
                None
            }
        });
        let (friendly_prefix, reason) = match split_pos {
            Some((idx, len)) => {
                let left = &cleaned[..idx];
                let right = &cleaned[idx + len..];
                let p = left.trim();
                if !p.is_empty() && p.chars().count() <= 24 && p.chars().any(is_cjk) {
                    (Some(p), right.trim())
                } else {
                    (None, cleaned)
                }
            }
            None => (None, cleaned),
        };
        let low = reason.to_ascii_lowercase();
        let friendly_reason = if low.contains("timed out") || low.contains("timeout") {
            "请求超时，请检查网络或切换其他片源重试"
        } else if low.contains("dns")
            || low.contains("failed to lookup")
            || low.contains("connection refused")
            || low.contains("error sending request")
            || low.contains("network")
            || low.contains("connect error")
            || low.contains("tls")
            || low.contains("certificate")
            || low.contains("broken pipe")
            || low.contains("reset by peer")
            || low.contains("econnreset")
            || low.contains("econnrefused")
        {
            "网络连接异常，请检查网络或切换线路后重试"
        } else if low.contains("permission denied")
            || low.contains("eacces")
            || low.contains("eperm")
            || low.contains("read-only file system")
        {
            "本地权限受限，请检查系统存储或访问权限后重试"
        } else if low.contains("no such file") || low.contains("enoent") {
            "目标文件不存在或已移动，请重新操作"
        } else if low.contains("http 403")
            || low.contains("403 forbidden")
            || low.contains("access denied")
        {
            "来源暂时拒绝访问，请稍后重试或更换其他来源"
        } else if low.contains("http 404") || low.contains("404 not found") {
            "目标资源不存在或已失效，请切换其他片源"
        } else if low.contains("http 5") || low.contains("service unavailable") {
            "来源服务器暂时不可用，请稍后重试或切换其他片源"
        } else if low.contains("sqlite") || low.contains("database") || low.contains("disk i/o") {
            "本地数据读取或保存受限，请稍后重试"
        } else if low.contains("serde")
            || low.contains("json")
            || low.contains("expected value")
            || low.contains("eof while parsing")
            || low.contains("invalid utf-8")
        {
            "返回内容格式异常，请尝试切换其他来源或检查配置地址"
        } else if low.contains("decoder")
            || low.contains("codec")
            || low.contains("avplayer")
            || low.contains("libmpv")
            || low.contains("media foundation")
        {
            "当前流格式暂无法直接解码，请切换线路或片源重试"
        } else {
            ""
        };
        if !friendly_reason.is_empty() {
            if let Some(prefix) = friendly_prefix {
                return format!("{prefix}：{friendly_reason}");
            }
            return friendly_reason.to_string();
        }
        // Inspect ONLY the isolated `reason` (never masked by a Chinese prefix!) for CJK prose
        // vs technical/POSIX/stack noise (HIG-21).
        let reason_has_cjk = reason.chars().any(is_cjk);
        let looks_technical = reason.is_empty()
            || !reason_has_cjk
            || low.contains("error")
            || low.contains("failed")
            || low.contains("errno")
            || low.contains("os error")
            || low.contains("panic")
            || low.contains("exception")
            || low.contains("http")
            || low.contains("://")
            || low.contains("127.0.0.1")
            || low.contains("localhost")
            || reason.contains("::")
            || reason.contains('{')
            || reason.contains('}');
        if looks_technical {
            if let Some(prefix) = friendly_prefix {
                return format!("{prefix}，请稍后重试或切换其他来源");
            }
            return "操作未能完成，请稍后重试".to_string();
        }
        let out = if let Some(prefix) = friendly_prefix {
            format!("{prefix}：{reason}")
        } else {
            reason.to_string()
        };
        if out.chars().count() > 64 {
            let head: String = out.chars().take(60).collect();
            format!("{head}…")
        } else {
            out
        }
    }

    /// R9-HIG-06: Pure pagination merge separating SQLite loaded row count from overlaid unsaved
    /// drafts so unsaved-only items NEVER evict DB row #50 or shift subsequent SQLite page offsets.
    pub fn merge_history_page_with_unsaved(
        mut db_rows: Vec<WatchHistory>,
        unsaved_live: &[PendingUnsavedHistoryEntry],
        page_limit: usize,
    ) -> (Vec<WatchHistory>, usize, bool) {
        let effective_limit = page_limit.max(50);
        let has_more = db_rows.len() > effective_limit;
        db_rows.truncate(effective_limit);
        let db_loaded_count = db_rows.len();
        for entry in unsaved_live.iter().rev() {
            let u = entry.record.clone();
            db_rows.retain(|h| !(h.site_key == u.site_key && h.vod_id == u.vod_id));
            db_rows.insert(0, u);
        }
        (db_rows, db_loaded_count, has_more)
    }

    /// HIG-30 + HIG-31 + R6-HIG-08 + R8-HIG-02/03 + R9-HIG-06: Atomically applies a history page
    /// snapshot (`limit + 1` rows fetched) while preserving previously loaded items on storage
    /// errors, overlaying live unsaved drafts WITHOUT truncating away SQLite rows, and tracking
    /// `history_db_loaded_count` for accurate pagination offsets.
    fn apply_history_snapshot(&self, res: Result<Vec<WatchHistory>, String>, limit: usize) {
        let unsaved_live = self.rt().snapshot_unsaved_histories();
        self.pending_unsaved_histories.set(unsaved_live.clone());
        match res {
            Ok(db_rows) => {
                let (merged, db_loaded_count, has_more) =
                    Self::merge_history_page_with_unsaved(db_rows, &unsaved_live, limit);
                self.history_load_error.set(None);
                self.history_db_loaded_count.set(db_loaded_count);
                self.history_has_more.set(has_more);
                self.history_items.set(merged);
            }
            Err(err) => {
                self.history_load_error
                    .set(Some(Self::humanize_error_message(&format!(
                        "读取观看历史失败：{err}"
                    ))));
            }
        }
    }

    /// HIG-30 + HIG-31: Atomically applies a favorites page snapshot (`limit + 1` rows fetched) while
    /// preserving previously loaded items on storage errors and keeping `favorites_has_more` accurate.
    fn apply_favorites_snapshot(&self, res: Result<Vec<FavoriteItem>, String>, limit: usize) {
        match res {
            Ok(mut items) => {
                let effective_limit = limit.max(50);
                let has_more = items.len() > effective_limit;
                items.truncate(effective_limit);
                self.favorites_load_error.set(None);
                self.favorites_has_more.set(has_more);
                self.favorite_items.set(items);
            }
            Err(err) => {
                self.favorites_load_error
                    .set(Some(Self::humanize_error_message(&format!(
                        "读取收藏列表失败：{err}"
                    ))));
            }
        }
    }

    /// R2-HIG-12: Cancels any pending buffering debounce timer and hides the buffering indicator.
    pub fn reset_buffering_indicator(&self) {
        self.buffering_debounce_nonce
            .update(|n| *n = n.wrapping_add(1));
        self.player_buffering_visible.set(false);
    }

    /// R2-HIG-10: Returns true when any TV modal, menu, drawer, or confirmation dialog is active.
    pub fn has_blocking_tv_modal(&self) -> bool {
        self.tv_menu_open.get_untracked()
            || self.tv_push_modal_open.get_untracked()
            || self.tv_site_picker_open.get_untracked()
            || self.repo_modal_open.get_untracked()
            || self.update_modal_open.get_untracked()
            || self.pending_jar_qr.with(Option::is_some)
            || self.confirm_clear_history_open.get_untracked()
            || self.confirm_delete_repo.with(Option::is_some)
            || self.tv_live_drawer_open.get_untracked()
    }

    // Never include a subtitle URL, search term or local filename in the log.
    fn record_subtitle_failure(&self, stage: &'static str) {
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let _ = rt.logs.record("WARN", "subtitle", stage);
        });
    }

    fn log_error(&self, category: &str, message: &str) {
        let rt = self.rt();
        let cat = category.to_string();
        let msg = message.to_string();
        tokio_rt().spawn(async move {
            let _ = rt.logs.record("ERROR", &cat, &msg);
        });
        let redacted = core_storage::logger::redact_secrets(message);
        let sanitized_detail: String = redacted
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect();
        self.last_error_detail.set(Some(sanitized_detail));
        let friendly = Self::humanize_error_message(&redacted);
        self.show_toast(friendly);
    }

    /// Unified form-factor check using `resolve_form_factor` (HIG-53: consistent across compile-time
    /// TV defaults, `"auto"` preference, UI shell, toasts, and update platform target!).
    pub fn is_tv_active(&self) -> bool {
        let mode = self.layout_override.get_untracked();
        matches!(
            crate::design::resolve_form_factor(&mode),
            crate::design::FormFactor::Tv
        )
    }

    /// Returns `true` when the user has manually overridden the layout away from `"auto"` (HIG-03).
    pub fn is_previewing_layout(&self) -> bool {
        self.layout_override.with(|m| m != "auto")
    }

    /// Returns `true` when running in headless/demo verification mode.
    pub fn is_demo_or_headless(&self) -> bool {
        self.is_headless_runtime.get_untracked()
    }

    /// HIG-20 / HIG-59: System Picture-in-Picture is only exposed when supported by the active host.
    pub fn supports_system_pip(&self) -> bool {
        self.is_demo_or_headless()
    }

    /// HIG-20: System AirPlay / LAN Cast button is only exposed when supported by the active host.
    pub fn supports_system_cast(&self) -> bool {
        self.is_demo_or_headless()
    }

    /// Signals NSH TV shell to reconcile focus onto a visible control for the active route (HIG-04).
    pub fn bump_tv_focus_reconcile(&self) {
        self.tv_focus_generation.update(|g| *g = g.wrapping_add(1));
    }

    /// HIG-64: Returns the active primary sidebar nav key, tracing back through `route_stack`
    /// when viewing `Detail` or `Player` launched from Search, History, or Favorites.
    pub fn active_primary_nav_key(&self) -> &'static str {
        let current = self.route.get();
        if !matches!(current, Route::Detail { .. } | Route::Player) {
            return current.nav_key();
        }
        self.route_stack.with(|stack| {
            stack
                .iter()
                .rev()
                .find(|r| !matches!(r, Route::Detail { .. } | Route::Player))
                .map(Route::nav_key)
                .unwrap_or("discover")
        })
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
        if *next != self.route.get_untracked() {
            self.reset_ios_native_pip_controls();
        }
        if !matches!(next, Route::Player | Route::Live) && self.mobile_landscape.get_untracked() {
            self.set_mobile_landscape(false);
        }
    }

    pub fn navigate(&self, next: Route) {
        let current = self.route.get_untracked();
        if current != next {
            if next != Route::Live {
                self.rt().bump_live_nav_intent();
                self.clear_tv_digit_buffer();
            }
            self.reset_fullscreen_if_leaving_media(&next);
            if current == Route::Live {
                self.leave_live_view();
            }
            self.route_stack.update(|s| s.push(current));
            self.route.set(next);
            self.bump_tv_focus_reconcile();
        }
    }

    pub fn navigate_root(&self, next: Route) {
        let current = self.route.get_untracked();
        self.pending_quick_play.set(None);
        if next != Route::Live {
            self.rt().bump_live_nav_intent();
            self.clear_tv_digit_buffer();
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
        self.bump_tv_focus_reconcile();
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
            self.clear_tv_digit_buffer();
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
            self.bump_tv_focus_reconcile();
            if let Route::Detail { site_key, vod_id } = target
                && !self.is_tv_active()
            {
                self.ensure_detail_matches_route(site_key, vod_id);
            }
        } else if current != Route::Discover {
            self.route.set(Route::Discover);
            self.bump_tv_focus_reconcile();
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
                let history_res = rt
                    .storage
                    .list_history(51, 0)
                    .await
                    .map_err(|e| e.to_string());
                let favorites_res = rt
                    .storage
                    .list_favorites(51, 0)
                    .await
                    .map_err(|e| e.to_string());
                let rules = rt.storage.list_site_rules().await.unwrap_or_default();
                // HIG-03: Developer layout preview is strictly ephemeral; never trap the user in a
                // persisted TV/Desktop/Mobile preview across restarts — clear any legacy persisted override.
                let _ = rt.storage.delete_kv("ui_layout_override").await;
                let layout = "auto".to_string();
                // HIG-16: Preserve `"system"` appearance mode across restarts alongside `"light"` / `"dark"`.
                let appearance = rt
                    .storage
                    .get_kv("ui_appearance")
                    .await
                    .ok()
                    .flatten()
                    .filter(|m| m == "light" || m == "dark" || m == "system")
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
                let webdav_cfg = (
                    load_webdav_config(&rt.storage).await.ok().flatten(),
                    rt.storage
                        .diagnostics_sharing_enabled()
                        .await
                        .unwrap_or(false),
                );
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
                // R5-HIG-02: Load LAN bridge through the ordered FIFO worker using explicit error-
                // preserving reads — NEVER self-attest unbound legacy PINs or ignore read errors!
                let (bridge_tx, bridge_rx) = oneshot::channel();
                let bridge_outcome = if rt
                    .bridge_op_tx
                    .send(BridgeOp::Load {
                        expected_cfg_seq: 0,
                        expected_conn_gen: 0,
                        reply: bridge_tx,
                    })
                    .is_ok()
                {
                    bridge_rx.await.unwrap_or_else(|_| {
                        BridgeLoadOutcome::ReadFailed("配置通道已关闭".to_string())
                    })
                } else {
                    BridgeLoadOutcome::ReadFailed("配置队列不可用".to_string())
                };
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
                let subtitle_style = rt.storage.load_subtitle_style().await.unwrap_or_default();
                let danmaku_settings = rt.storage.load_danmaku_settings().await.unwrap_or_default();
                let auto_pip_enabled = rt
                    .storage
                    .get_kv("player_auto_pip_enabled")
                    .await
                    .ok()
                    .flatten()
                    .map(|v| v != "false" && v != "0")
                    .unwrap_or(true);
                let background_playback_enabled = parse_bool_kv(
                    rt.storage
                        .get_kv(KV_PLAYER_BACKGROUND_PLAYBACK)
                        .await
                        .ok()
                        .flatten()
                        .as_deref(),
                    false,
                );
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
                    history_res,
                    favorites_res,
                    layout,
                    appearance,
                    glass_intensity,
                    reduce_transparency,
                    logs,
                    webdav_cfg,
                    cloud_creds,
                    bridge_outcome,
                    live_favs,
                    update_prefs,
                    (
                        subtitle_style,
                        danmaku_settings,
                        auto_pip_enabled,
                        background_playback_enabled,
                        live_auto_play,
                    ),
                ));
            });

            if let Ok((
                repos,
                active_parsed,
                synced_active_id_needing_fetch,
                history_res,
                favorites_res,
                layout,
                appearance,
                glass_intensity,
                reduce_transparency,
                logs,
                webdav_cfg,
                (c_quark, c_uc, c_ali, c_115, c_bili),
                bridge_outcome,
                live_favs,
                update_prefs,
                (
                    subtitle_style,
                    danmaku_settings,
                    auto_pip_enabled,
                    background_playback_enabled,
                    live_auto_play,
                ),
            )) = rx.await
            {
                store.repos.set(repos);
                store.live_favorite_channels.set(live_favs);
                store.update_prefs.set(update_prefs.clone());
                store.subtitle_style.set(subtitle_style);
                store.danmaku_settings.set(danmaku_settings);
                store.auto_pip_enabled.set(auto_pip_enabled);
                store
                    .background_playback_enabled
                    .set(background_playback_enabled);
                store.live_auto_play.set(live_auto_play);
                store.apply_history_snapshot(history_res, 50);
                store.apply_favorites_snapshot(favorites_res, 50);
                store.layout_override.set(layout);
                store.appearance_mode.set(appearance.clone());
                apply_color_scheme(&appearance);
                store.glass_intensity.set(glass_intensity);
                store.reduce_transparency.set(reduce_transparency);
                store.recent_logs.set(logs);
                let (webdav_cfg, sharing) = webdav_cfg;
                store.privacy.saved_account(webdav_cfg.as_ref(), sharing);
                store.privacy.busy.set(false);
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
                if store
                    .rt()
                    .bridge_config_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    == 0
                    && store.rt().current_bridge_conn_gen() == 0
                {
                    store.apply_bridge_load_outcome(bridge_outcome);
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

    /// HIG-30 + R2-HIG-08 + R3-HIG-05: Distinguishes loading / empty / error when reading history &
    /// favorites, tracks active read sequences separately from mutation versions so deletions/clears
    /// invalidate in-flight snapshots without stranding loading spinners.
    pub fn refresh_library(&self) {
        let store = *self;
        let rt = self.rt();
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let f_limit = self.favorites_page_limit.get_untracked().max(50);
        let h_seq = self.history_req_seq.get_untracked().wrapping_add(1);
        let f_seq = self.favorites_req_seq.get_untracked().wrapping_add(1);
        self.history_req_seq.set(h_seq);
        self.favorites_req_seq.set(f_seq);
        self.history_read_in_flight.set(h_seq);
        self.favorites_read_in_flight.set(f_seq);
        store.library_loading.set(true);
        store.history_loading.set(true);
        store.favorites_loading.set(true);
        // R4-HIG-07: Enqueue a synchronous FIFO barrier on the playback worker BEFORE spawning
        // so any already-queued `PauseAndFlush` / `Seek` / `SetPaused` flushes to SQLite first!
        let playback_barrier = rt.enqueue_playback_barrier();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Some(b) = playback_barrier {
                    let _ = b.await;
                }
                let history = rt
                    .storage
                    .list_history(h_limit.saturating_add(1), 0)
                    .await
                    .map_err(|e| e.to_string());
                let favorites = rt
                    .storage
                    .list_favorites(f_limit.saturating_add(1), 0)
                    .await
                    .map_err(|e| e.to_string());
                let repos = rt.storage.list_repos().await.ok();
                let _ = tx.send((history, favorites, repos));
            });
            let res = rx.await;
            let h_cur = store.history_req_seq.get_untracked() == h_seq;
            let f_cur = store.favorites_req_seq.get_untracked() == f_seq;
            if let Ok((history_res, favorites_res, repos_opt)) = res {
                if h_cur {
                    store.apply_history_snapshot(history_res, h_limit);
                }
                if f_cur {
                    store.apply_favorites_snapshot(favorites_res, f_limit);
                }
                if let Some(repos) = repos_opt {
                    store.repos.set(repos);
                }
            }
            if store.history_read_in_flight.get_untracked() == h_seq {
                store.history_read_in_flight.set(0);
                store.history_loading.set(false);
            }
            if store.favorites_read_in_flight.get_untracked() == f_seq {
                store.favorites_read_in_flight.set(0);
                store.favorites_loading.set(false);
            }
            store.library_loading.set(
                store.history_loading.get_untracked() || store.favorites_loading.get_untracked(),
            );
            store.bump_tv_focus_reconcile();
        });
    }

    /// Loads the next page (50 rows) of watch history from SQLite using the exact SQLite loaded
    /// row count (`history_db_loaded_count`, R9-HIG-06) and deduplicates by `(site_key, vod_id)`.
    pub fn load_more_history(&self) {
        let offset = self.history_db_loaded_count.get_untracked();
        let next_limit = offset.saturating_add(50).max(50);
        let h_seq = self.history_req_seq.get_untracked().wrapping_add(1);
        self.history_req_seq.set(h_seq);
        self.history_read_in_flight.set(h_seq);
        let store = *self;
        let rt = self.rt();
        store.library_loading.set(true);
        store.history_loading.set(true);
        let playback_barrier = rt.enqueue_playback_barrier();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Some(b) = playback_barrier {
                    let _ = b.await;
                }
                let page = rt
                    .storage
                    .list_history(51, offset)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(page);
            });
            let res = rx.await;
            if store.history_read_in_flight.get_untracked() == h_seq {
                store.history_read_in_flight.set(0);
                store.history_loading.set(false);
                store
                    .library_loading
                    .set(store.favorites_loading.get_untracked());
            }
            if store.history_req_seq.get_untracked() != h_seq {
                return;
            }
            match res {
                Ok(Ok(mut page)) => {
                    store.history_load_error.set(None);
                    let has_more = page.len() > 50;
                    page.truncate(50);
                    let db_fetched = page.len();
                    store
                        .history_db_loaded_count
                        .set(offset.saturating_add(db_fetched));
                    store.history_page_limit.set(next_limit);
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
                Ok(Err(err)) => {
                    store.log_error("storage", &format!("加载更多观看历史失败：{err}"));
                }
                Err(_) => {}
            }
            store.bump_tv_focus_reconcile();
        });
    }

    /// Loads the next page (50 rows) of favorites from SQLite and deduplicates by `(site_key, vod_id)`.
    pub fn load_more_favorites(&self) {
        let offset = self.favorite_items.with(Vec::len);
        let next_limit = offset.saturating_add(50).max(50);
        let f_seq = self.favorites_req_seq.get_untracked().wrapping_add(1);
        self.favorites_req_seq.set(f_seq);
        self.favorites_read_in_flight.set(f_seq);
        let store = *self;
        let rt = self.rt();
        store.library_loading.set(true);
        store.favorites_loading.set(true);
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let page = rt
                    .storage
                    .list_favorites(51, offset)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(page);
            });
            let res = rx.await;
            if store.favorites_read_in_flight.get_untracked() == f_seq {
                store.favorites_read_in_flight.set(0);
                store.favorites_loading.set(false);
                store
                    .library_loading
                    .set(store.history_loading.get_untracked());
            }
            if store.favorites_req_seq.get_untracked() != f_seq {
                return;
            }
            match res {
                Ok(Ok(mut page)) => {
                    store.favorites_load_error.set(None);
                    let has_more = page.len() > 50;
                    page.truncate(50);
                    store.favorites_page_limit.set(next_limit);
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
                Ok(Err(err)) => {
                    store.log_error("storage", &format!("加载更多收藏失败：{err}"));
                }
                Err(_) => {}
            }
            store.bump_tv_focus_reconcile();
        });
    }

    // -------------------------------------------------------------------------
    // Repo Subscription Import & Switching
    // -------------------------------------------------------------------------

    pub fn load_demo_subscription(&self) {
        let store = *self;
        let rt = self.rt();
        store.loading.set(true);
        store.show_toast("正在启动本地测试订阅源...");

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
                self.show_toast(msg);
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
                    store.show_toast(format!(
                        "检测到多仓配置，共 {} 个子仓，请选择加载",
                        entries.len()
                    ));
                    store.log_info("config", "Loaded multi-repo subscription index");
                }
                Ok(Ok(ImportOutcome::SingleRepo(repo, saved_repos))) => {
                    store.repos.set(saved_repos);
                    store.multi_repo_entries.set(Vec::new());
                    store.editing_repo_id.set(None);
                    store.repo_input_name.set(String::new());
                    store.repo_modal_open.set(false);
                    store.bump_tv_focus_reconcile();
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
                            .set(Some(Self::humanize_error_message(&format!(
                                "导入订阅失败：{err}"
                            ))));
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
                                .set(Some(Self::humanize_error_message(&format!(
                                    "重命名失败：{err}"
                                ))));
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

            let edit_res = rx.await;
            store.loading.set(false);
            match edit_res {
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
                        store.bump_tv_focus_reconcile();
                        store.apply_loaded_repo(repo);
                    }
                }
                Ok(Err(err)) => {
                    store
                        .repo_modal_error
                        .set(Some(Self::humanize_error_message(&format!(
                            "更新配置失败：{err}"
                        ))));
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

    /// R3-HIG-07: Single canonical search-state reset invoked on repo switch, active-repo deletion,
    /// and manual Clear so stale in-flight spinners, submitted queries, or failure flags never leak.
    fn reset_search_state(&self, keep_draft: bool) {
        self.search_req_seq.update(|s| *s = s.wrapping_add(1));
        self.searching.set(false);
        if !keep_draft {
            self.search_input_draft.set(String::new());
            self.search_query.set(String::new());
        }
        self.search_site_filter.set(None);
        self.last_submitted_search_query.set(None);
        self.search_all_sites_failed.set(false);
        self.search_no_searchable_sites.set(false);
        self.search_results.set(Vec::new());
        self.search_status.set("输入片名并发起全源搜索".to_string());
    }

    // Pair the repository fence with the stream generation published under the
    // controller lock. Never send a blind Pause to a newer repository or Live.
    fn pause_retired_repo_output(&self) {
        let rt = self.rt();
        let Some(old) = rt.committed_vod().filter(|v| {
            v.generation == rt.current_stream_gen() && v.repo_gen != self.repo_gen.get_untracked()
        }) else {
            return;
        };
        self.pause_vod_generation(old.generation);
    }

    fn pause_vod_generation(&self, generation: u64) {
        let (reply, _) = oneshot::channel();
        let _ = self
            .rt()
            .playback_cmd_tx
            .send(PlaybackCommand::PauseAndFlush {
                expected_gen: generation,
                is_live_leave: false,
                history_limit: 50,
                reply,
            });
    }

    fn advance_repo_generation(&self) {
        self.repo_gen.update(|g| *g = g.wrapping_add(1));
        self.rt().repo_gen.store(
            self.repo_gen.get_untracked(),
            std::sync::atomic::Ordering::SeqCst,
        );
        self.pause_retired_repo_output();
        if self.player_ui_series_key.get_untracked().is_some() {
            self.player_ui_stream_gen.set(0);
            self.player_ui_series_key.set(None);
            self.player_state.set(PlayerState::Idle);
            self.player_stream_url.set(String::new());
            self.player_proxy_url.set(String::new());
            self.cancel_native_reconciliation();
        }
    }

    fn clear_active_repo_state(&self) {
        self.rt().cancel_live_catalog();
        self.advance_repo_generation();
        self.rt().clear_spider_pool();
        self.dismiss_jar_qr();
        core_spider::set_active_spider_jar(None);
        core_model::hosts::set_host_overrides(&[]);
        self.active_repo.set(None);
        self.sites.set(Vec::new());
        self.active_site_key.set(None);
        self.categories.set(Vec::new());
        self.active_category_id.set(None);
        self.poster_items.set(Vec::new());
        self.discover_loading.set(false);
        self.discover_load_error.set(None);
        self.reset_search_state(true);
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
                    store.bump_tv_focus_reconcile();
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
        self.rt().cancel_live_catalog();
        self.advance_repo_generation();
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
        self.dismiss_jar_qr();
        self.categories.set(Vec::new());
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.poster_items.set(Vec::new());
        self.discover_loading.set(false);
        self.discover_load_error.set(None);
        self.reset_search_state(true);
        self.current_detail.set(None);
        self.detail_resume_hint.set(None);
        self.detail_history_snapshot.set(None);
        self.active_vod_play_target.set(None);
        self.player_pending_renewal_notice.set(None);
        self.player_ticket_refresh_in_flight.set(false);
        self.player_user_compat_remux.set(false);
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
        self.failed_discover_category.set(None);
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.categories.set(Vec::new());
        self.poster_items.set(Vec::new());
        self.discover_load_error.set(None);
        self.discover_loading.set(true);
        self.loading.set(true);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_seq = self.site_req_seq.get_untracked().wrapping_add(1);
        self.site_req_seq.set(req_seq);
        let cat_seq = self.cat_req_seq.get_untracked().wrapping_add(1);
        self.cat_req_seq.set(cat_seq);
        self.cancel_stale_jar_qr_requests();
        let site_display =
            crate::components::media_art::friendly_site(&self.sites.get_untracked(), &site_key);

        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let (res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        match rt.get_or_create_spider(site, Duration::from_secs(10)) {
                            Ok(spider) => match spider.home().await {
                                Ok((cats, mut items)) => {
                                    // Just like FongMi TV: if a site's home() only returns categories
                                    // with an empty poster list, automatically populate from the first
                                    // non-empty category (trying up to 2 categories before surfacing error).
                                    let mut cat_fallback_err: Option<String> = None;
                                    if items.is_empty() {
                                        for cat in cats.iter().take(2) {
                                            match spider
                                                .category(&cat.type_id, 1, &HashMap::new())
                                                .await
                                            {
                                                Ok(cat_items) if !cat_items.is_empty() => {
                                                    items = cat_items;
                                                    cat_fallback_err = None;
                                                    break;
                                                }
                                                Ok(_) => {}
                                                Err(e) => {
                                                    cat_fallback_err = Some(e.to_string());
                                                }
                                            }
                                        }
                                    }
                                    if items.is_empty()
                                        && let Some(err_msg) = cat_fallback_err
                                    {
                                        Ok((cats, items, Some(err_msg)))
                                    } else {
                                        Ok((cats, items, None))
                                    }
                                }
                                Err(e) => Err(e.to_string()),
                            },
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let _ = tx.send((res, produced_qr, jar_req_ids));
            });

            let Ok((result, produced_qr, jar_req_ids)) = rx.await else {
                return;
            };
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != req_seq
            {
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            store.discover_loading.set(false);
            store.loading.set(false);
            let home_retry = PendingJarRetry::LoadHome {
                repo_gen: cur_repo_gen,
                site_seq: req_seq,
                cat_seq,
                site_key: site_key.clone(),
            };
            if produced_qr.is_some() {
                store.present_jar_qr_from_request(produced_qr, home_retry);
                store.cancel_jar_qr_requests(jar_req_ids);
            } else {
                store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, home_retry);
            }
            match result {
                Ok((cats, items, fallback_err)) => {
                    store.sync_bridge_verified_status();
                    let has_more = !cats.is_empty() && items.len() >= 12;
                    store.categories.set(cats);
                    store.category_page.set(1);
                    store.category_has_more.set(has_more);
                    store.poster_items.set(items);
                    if let Some(err) = fallback_err {
                        let friendly = Self::humanize_error_message(&err);
                        store.discover_load_error.set(Some(friendly));
                    } else {
                        store.discover_load_error.set(None);
                    }
                }
                Err(err) => {
                    let friendly = Self::humanize_error_message(&err);
                    store.discover_load_error.set(Some(friendly));
                    store.log_error(
                        "spider",
                        &format!("加载站点「{site_display}」首页失败: {err}"),
                    );
                }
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
        self.failed_discover_category.set(None);
        self.category_page.set(1);
        self.category_has_more.set(false);
        self.discover_load_error.set(None);
        self.discover_loading.set(true);
        self.loading.set(true);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_site_seq = self.site_req_seq.get_untracked();
        let cat_seq = self.cat_req_seq.get_untracked().wrapping_add(1);
        self.cat_req_seq.set(cat_seq);
        self.cancel_stale_jar_qr_requests();

        let store = *self;
        let rt = self.rt();
        let retry_site = site_key.clone();
        let retry_tid = tid_val.clone();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let (res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                            Ok(spider) => spider
                                .category(&tid_val, 1, &HashMap::new())
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let _ = tx.send((res, produced_qr, jar_req_ids));
            });

            let Ok((result, produced_qr, jar_req_ids)) = rx.await else {
                return;
            };
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != cur_site_seq
                || store.cat_req_seq.get_untracked() != cat_seq
            {
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            store.discover_loading.set(false);
            store.loading.set(false);
            let cat_retry = PendingJarRetry::LoadCategory {
                repo_gen: cur_repo_gen,
                site_seq: cur_site_seq,
                cat_seq,
                site_key: retry_site.clone(),
                tid: retry_tid.clone(),
            };
            if produced_qr.is_some() {
                store.present_jar_qr_from_request(produced_qr, cat_retry);
                store.cancel_jar_qr_requests(jar_req_ids);
            } else {
                store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, cat_retry);
            }
            match result {
                Ok(items) => {
                    store.sync_bridge_verified_status();
                    store.discover_load_error.set(None);
                    store.failed_discover_category.set(None);
                    store.category_has_more.set(items.len() >= 12);
                    store.poster_items.set(items);
                }
                Err(err) => {
                    store
                        .failed_discover_category
                        .set(Some((retry_site, retry_tid)));
                    store
                        .discover_load_error
                        .set(Some(Self::humanize_error_message(&err)));
                    store.log_error("spider", &format!("加载分类失败: {err}"));
                }
            }
        });
    }

    /// R2-HIG-14: Retries the exact failed Discover category if one failed on the active site,
    /// otherwise refreshes the active site's home feed.
    pub fn retry_discover_load(&self) {
        if let Some((failed_site, failed_tid)) = self.failed_discover_category.get_untracked()
            && self.active_site_key.get_untracked().as_deref() == Some(failed_site.as_str())
        {
            self.select_category(Some(failed_tid));
            return;
        }
        if let Some(tid) = self.active_category_id.get_untracked() {
            self.select_category(Some(tid));
        } else {
            self.refresh_active_site();
        }
    }

    /// Loads the next paginated page for the active category (or first category when viewing All).
    pub fn load_next_category_page(&self) {
        if self.loading.get_untracked() {
            return;
        }
        let Some(site_key) = self.active_site_key.get_untracked() else {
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
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_site_seq = self.site_req_seq.get_untracked();
        let cur_cat_seq = self.cat_req_seq.get_untracked();
        self.load_category_page_internal(
            site_key,
            tid_val,
            next_page,
            cur_repo_gen,
            cur_site_seq,
            cur_cat_seq,
        );
    }

    /// R2-HIG-05: Shared paginated category loader preserving retry metadata on QR auth and error.
    fn load_category_page_internal(
        &self,
        site_key: String,
        tid_val: String,
        next_page: u32,
        cur_repo_gen: u64,
        cur_site_seq: u64,
        cur_cat_seq: u64,
    ) {
        if self.loading.get_untracked() {
            return;
        }
        let Some(site) = self
            .sites
            .with(|list| list.iter().find(|s| s.key == site_key).cloned())
        else {
            return;
        };
        self.loading.set(true);
        let store = *self;
        let rt = self.rt();
        let retry_site = site_key.clone();
        let retry_tid = tid_val.clone();

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let (res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                            Ok(spider) => spider
                                .category(&tid_val, next_page, &HashMap::new())
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let _ = tx.send((res, produced_qr, jar_req_ids));
            });

            let Ok((result, produced_qr, jar_req_ids)) = rx.await else {
                return;
            };
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.site_req_seq.get_untracked() != cur_site_seq
                || store.cat_req_seq.get_untracked() != cur_cat_seq
            {
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            store.loading.set(false);
            let page_retry = PendingJarRetry::LoadCategoryPage {
                repo_gen: cur_repo_gen,
                site_key: retry_site,
                tid: retry_tid,
                page: next_page,
                site_seq: cur_site_seq,
                cat_seq: cur_cat_seq,
            };
            if produced_qr.is_some() {
                store.present_jar_qr_from_request(produced_qr, page_retry);
                store.cancel_jar_qr_requests(jar_req_ids);
            } else {
                store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, page_retry);
            }
            match result {
                Ok(items) => {
                    store.sync_bridge_verified_status();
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
                Err(err) => {
                    // R2-HIG-05: Keep `category_has_more` intact on transient/auth failure so
                    // the user can retry loading this page cleanly!
                    store.log_error("spider", &format!("加载第 {next_page} 页失败: {err}"));
                }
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
        self.last_submitted_search_query.set(Some(trimmed.clone()));
        self.search_all_sites_failed.set(false);
        self.search_no_searchable_sites.set(false);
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
                let mut candidate_sites = 0usize;
                let mut init_failed_sites = 0usize;
                for site in all_sites {
                    if !is_searchable_for_aggregate(&site) {
                        continue;
                    }
                    candidate_sites += 1;
                    match rt.get_or_create_spider(site.clone(), Duration::from_secs(5)) {
                        Ok(engine) => {
                            targets.push(SearchTarget { site, engine });
                        }
                        Err(err) => {
                            init_failed_sites += 1;
                            let _ = rt.logs.record(
                                "ERROR",
                                "spider",
                                &format!("聚合搜索站点「{}」初始化失败: {err}", site.name),
                            );
                        }
                    }
                }
                let searcher = AggregateSearcher::new(targets, AggregateSearchConfig::default());
                let stream_rx = searcher.search_stream(trimmed, 1);
                let _ = rx_tx.send((stream_rx, candidate_sites, init_failed_sites));
            });

            let Ok((mut event_rx, candidate_sites, init_failed_sites)) = rx_rx.await else {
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
                        store.sync_bridge_verified_status();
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
                        store.sync_bridge_verified_status();
                        let count = store.search_results.with(Vec::len);
                        // HIG-73: Distinguish unconfigured / init-failed / query-failed vs true 0-hit!
                        let effective_total = total_sites.saturating_add(init_failed_sites);
                        let no_searchable = candidate_sites == 0;
                        let all_failed = candidate_sites > 0 && succeeded_sites == 0 && count == 0;
                        store.search_no_searchable_sites.set(no_searchable);
                        store.search_all_sites_failed.set(all_failed);
                        let (summary, a11y_msg) = if no_searchable {
                            (
                                "当前仓库暂无支持搜索的站点，请切换仓库或导入订阅".to_string(),
                                "当前仓库暂无可搜索站点".to_string(),
                            )
                        } else if all_failed {
                            (
                                format!(
                                    "全部搜索站点暂时无法连接（0/{effective_total} 响应，{init_failed_sites} 初始化失败，{timed_out_sites} 超时）"
                                ),
                                "全部搜索站点暂时无法连接，请稍后重试".to_string(),
                            )
                        } else if count == 0 {
                            (
                                format!(
                                    "未找到匹配影片（{succeeded_sites}/{effective_total} 站点响应，{timed_out_sites} 超时）"
                                ),
                                "搜索完成，未找到相关影片".to_string(),
                            )
                        } else {
                            (
                                format!(
                                    "聚合搜索完成：命中 {count} 条结果（{succeeded_sites}/{effective_total} 站点响应，{timed_out_sites} 超时）"
                                ),
                                format!("搜索完成，共找到 {count} 条影片"),
                            )
                        };
                        announce_for_accessibility(a11y_msg);
                        store.search_status.set(summary);
                        store.searching.set(false);
                    }
                }
            }
            if store.repo_gen.get_untracked() == cur_repo_gen
                && store.search_req_seq.get_untracked() == req_seq
            {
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

    /// R9-HIG-05 + R10-HIG-12: Records an explicit user play-source selection on Detail so any
    /// in-flight `refresh_detail_resume_hint` callback cannot revert the user's choice, AND clamps
    /// `active_episode_index` to `0` if the newly selected line is shorter than the prior index!
    pub fn select_detail_play_flag(&self, flag: String) {
        self.detail_selection_seq.update(|s| *s = s.wrapping_add(1));
        self.selected_play_flag.set(flag.clone());
        let cur_idx = self.active_episode_index.get_untracked();
        let new_len = self.current_detail.with(|d| {
            d.as_ref()
                .and_then(|det| det.play_sources.iter().find(|s| s.flag == flag))
                .map(|s| s.episodes.len())
                .unwrap_or(0)
        });
        if new_len == 0 || cur_idx >= new_len {
            self.active_episode_index.set(0);
        }
        self.tv_episode_range_idx.set(0);
    }

    /// R10-HIG-11: Records an explicit user episode-range tab click on Detail so a late
    /// `refresh_detail_resume_hint` callback cannot yank the user back to the history range!
    pub fn select_detail_episode_range(&self, range_idx: usize) {
        self.detail_selection_seq.update(|s| *s = s.wrapping_add(1));
        self.tv_episode_range_idx.set(range_idx);
    }

    /// R9-HIG-07: Single shared resolver for BOTH Detail primary Play button label AND actual
    /// playback resume position, eliminating any contradiction when switching across play lines!
    pub fn resolve_detail_primary_action(
        saved: Option<&WatchHistory>,
        active_flag: &str,
        active_episodes: &[Episode],
        primary_idx: usize,
    ) -> (&'static str, u64) {
        let Some(ep) = active_episodes.get(primary_idx) else {
            return ("立即播放", 0);
        };
        let resume_pos = Self::resolve_episode_resume_position_ms(
            saved,
            active_flag,
            primary_idx,
            &ep.name,
            active_episodes,
        );
        if resume_pos > 0 {
            ("继续播放", resume_pos)
        } else if saved.is_some() {
            ("从头播放", 0)
        } else {
            ("立即播放", 0)
        }
    }

    /// R9-HIG-03: Pure intent reconciler used during paired-bridge ticket renewal so any pause,
    /// resume, or seek triggered while the renewal request was in flight overrides stale start state.
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_renewal_intent(
        initial_pos_ms: u64,
        initial_paused: bool,
        pause_seq_before: u64,
        pause_seq_now: u64,
        latest_paused: bool,
        seek_seq_before: u64,
        seek_seq_now: u64,
        latest_pos_ms: u64,
    ) -> (u64, bool) {
        let effective_paused = if pause_seq_now != pause_seq_before {
            latest_paused
        } else {
            initial_paused
        };
        let effective_pos_ms = if seek_seq_now != seek_seq_before {
            latest_pos_ms
        } else {
            initial_pos_ms
        };
        (effective_pos_ms, effective_paused)
    }

    fn refresh_detail_resume_hint(&self, site_key: &str, vod_id: &str) {
        let store = *self;
        let rt = self.rt();
        let sk = site_key.to_string();
        let vid = vod_id.to_string();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_detail_seq = self.detail_req_seq.get_untracked();
        let sel_seq_before = self.detail_selection_seq.get_untracked();
        // R8-HIG-07: Drain queued PauseAndFlush / Delete / Clear BEFORE reading SQLite + unsaved store
        // so returning immediately from Player ALWAYS sees the newly flushed or retained position!
        let playback_barrier = rt.enqueue_playback_barrier();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Some(b) = playback_barrier {
                    let _ = b.await;
                }
                let db_h = rt.storage.get_history(&sk, &vid).await.ok().flatten();
                let unsaved_h = rt.get_unsaved_history(&sk, &vid);
                let merged = unsaved_h
                    .filter(|u| db_h.as_ref().is_none_or(|h| u.updated_at >= h.updated_at))
                    .or(db_h);
                let _ = tx.send((sk, vid, merged));
            });
            if let Ok((req_sk, req_vid, history)) = rx.await
                && store.repo_gen.get_untracked() == cur_repo_gen
                && store.detail_req_seq.get_untracked() == cur_detail_seq
            {
                let cur_sources = store.current_detail.with(|d| {
                    let det = d.as_ref()?;
                    if det.summary.site_key == req_sk && det.summary.vod_id == req_vid {
                        Some(det.play_sources.clone())
                    } else {
                        None
                    }
                });
                let Some(play_sources) = cur_sources else {
                    return;
                };
                let (default_flag, resumed_ep_idx, resume_matched_exact) =
                    Self::resolve_detail_resume_target(history.as_ref(), &play_sources);
                let hint = history.as_ref().map(|h| {
                    let line = crate::components::media_art::friendly_line_name(&h.play_flag, 0);
                    if resume_matched_exact {
                        format!(
                            "上次观看：{line} · {} ({})",
                            h.episode_name,
                            format_duration_ms(h.position_ms.max(0) as u64)
                        )
                    } else {
                        format!(
                            "上次观看：{line} · {}（当前线路未匹配到原剧集，将从头播放）",
                            h.episode_name
                        )
                    }
                });
                // R9-HIG-05 + R10-HIG-11: Never overwrite a play line, range, or sort order the
                // user manually picked while waiting; when auto-positioning, honor reverse order!
                if resume_matched_exact
                    && !default_flag.is_empty()
                    && store.detail_selection_seq.get_untracked() == sel_seq_before
                {
                    store.selected_play_flag.set(default_flag);
                    store.active_episode_index.set(resumed_ep_idx);
                    store.sync_episode_range_for_active();
                }
                store.detail_history_snapshot.set(history);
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
        self.detail_resume_hint.set(None);
        self.detail_history_snapshot.set(None);
        self.detail_alt_sources.set(Vec::new());
        self.detail_alt_searching.set(false);
        self.active_episode_index.set(0);
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_seq = self.detail_req_seq.get_untracked().wrapping_add(1);
        self.detail_req_seq.set(req_seq);
        self.cancel_stale_jar_qr_requests();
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
        let detail_site = site.clone();
        let playback_barrier = rt.enqueue_playback_barrier();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let (detail_res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                            Ok(spider) => spider.detail(&vod_id).await.map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                if let Some(b) = playback_barrier {
                    let _ = b.await;
                }
                let is_fav = rt
                    .storage
                    .is_favorite(&site_key, &vod_id)
                    .await
                    .unwrap_or(false);
                let db_history = rt
                    .storage
                    .get_history(&site_key, &vod_id)
                    .await
                    .ok()
                    .flatten();
                let unsaved_history = rt.get_unsaved_history(&site_key, &vod_id);
                let history = unsaved_history
                    .filter(|u| {
                        db_history
                            .as_ref()
                            .is_none_or(|h| u.updated_at >= h.updated_at)
                    })
                    .or(db_history);
                let _ = tx.send((detail_res, produced_qr, jar_req_ids, is_fav, history));
            });

            let Ok((detail_res, produced_qr, jar_req_ids, is_fav, history)) = rx.await else {
                return;
            };
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.detail_req_seq.get_untracked() != req_seq
            {
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            store.loading.set(false);
            let detail_retry = PendingJarRetry::LoadDetail {
                repo_gen: cur_repo_gen,
                detail_seq: req_seq,
                site_key: req_site_key.clone(),
                vod_id: req_vod_id.clone(),
            };
            if produced_qr.is_some() {
                store.present_jar_qr_from_request(produced_qr, detail_retry);
                store.cancel_jar_qr_requests(jar_req_ids);
            } else {
                store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, detail_retry);
            }
            let result: Result<_, ()> = Ok((detail_res, is_fav, history));
            match result {
                Ok((Ok(detail), is_fav, effective_history)) => {
                    store.sync_bridge_verified_status();
                    // R6-HIG-09 + R7-HIG-01: Use strict identity resolution across play sources
                    // (never fall back to raw `history.episode_index` on a different default line!).
                    let (default_flag, resumed_ep_idx, resume_matched_exact) =
                        Self::resolve_detail_resume_target(
                            effective_history.as_ref(),
                            &detail.play_sources,
                        );
                    let hint = effective_history.as_ref().map(|h| {
                        let line =
                            crate::components::media_art::friendly_line_name(&h.play_flag, 0);
                        if resume_matched_exact {
                            format!(
                                "上次观看：{line} · {} ({})",
                                h.episode_name,
                                format_duration_ms(h.position_ms.max(0) as u64)
                            )
                        } else {
                            format!(
                                "上次观看：{line} · {}（当前线路未匹配到原剧集，将从头播放）",
                                h.episode_name
                            )
                        }
                    });

                    store.selected_play_flag.set(default_flag.clone());
                    store.active_episode_index.set(resumed_ep_idx);
                    store.tv_episode_reverse.set(false);
                    store.tv_episode_range_idx.set(resumed_ep_idx / 20);
                    store.is_current_favorite.set(is_fav);
                    store.detail_history_snapshot.set(effective_history);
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

                    // R6-HIG-09 + R7-HIG-01: Consume one-shot quick-play intent ONLY if exact
                    // repo_gen, detail_req_seq, and keys match, ALWAYS using `resumed_ep_idx`
                    // produced by `resolve_detail_resume_target`!
                    let pending = store.pending_quick_play.get_untracked();
                    if let Some((p_repo, p_seq, p_site, p_vod)) = pending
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
                            && let Some(ep) = src.episodes.get(resumed_ep_idx).cloned()
                        {
                            let before = store.play_req_seq.get_untracked();
                            store.play_episode_for_detail(
                                detail.clone(),
                                detail_site,
                                src.flag.clone(),
                                resumed_ep_idx,
                                ep,
                            );
                            if before != store.play_req_seq.get_untracked() {
                                store
                                    .pending_quick_play_seq
                                    .set(Some(store.pending_episode()));
                            }
                        }
                    }
                }
                Ok((Err(err), _, _)) => {
                    store.pending_quick_play.set(None);
                    store
                        .detail_load_error
                        .set(Some(Self::humanize_error_message(&format!(
                            "加载详情失败：{err}"
                        ))));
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
                        store.sync_bridge_verified_status();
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
        let f_mut_seq = self.favorites_req_seq.get_untracked().wrapping_add(1);
        self.favorites_req_seq.set(f_mut_seq);
        let store = *self;
        let rt = self.rt();
        let f_limit = self.favorites_page_limit.get_untracked().max(50);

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
                let favorites = rt
                    .storage
                    .list_favorites(f_limit.saturating_add(1), 0)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send((res.map_err(|e| e.to_string()), favorites, f_limit));
            });

            if let Ok((res, favorites, f_limit)) = rx.await {
                if store.favorites_read_in_flight.get_untracked() < f_mut_seq {
                    store.favorites_read_in_flight.set(0);
                    store.favorites_loading.set(false);
                    store
                        .library_loading
                        .set(store.history_loading.get_untracked());
                }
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
                        if store.favorites_req_seq.get_untracked() == f_mut_seq {
                            store.apply_favorites_snapshot(favorites, f_limit);
                        } else {
                            store.refresh_library();
                        }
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
        self.play_episode_for_detail(detail, site, play_flag, episode_index, episode);
    }

    // Detail clicks and quick play belong to the initiating detail, never to
    // whichever player happens to be visible when the request completes.
    fn play_episode_for_detail(
        &self,
        detail: VodDetail,
        site: SiteConfig,
        flag: String,
        idx: usize,
        ep: Episode,
    ) {
        if site.key != detail.summary.site_key
            || !detail
                .play_sources
                .iter()
                .any(|line| line.flag == flag && line.episodes.get(idx) == Some(&ep))
        {
            return;
        }
        self.play_episode_from_session(detail, site, flag, idx, ep, true);
    }

    pub fn visible_player_episodes(&self) -> Vec<(usize, Episode)> {
        use crate::layouts::tv::focus::EPISODE_RANGE_SIZE;
        let reverse = self.tv_episode_reverse.get();
        let start = self
            .tv_episode_range_idx
            .get()
            .saturating_mul(EPISODE_RANGE_SIZE);
        self.active_vod_play_target.with(|target| {
            let Some(line) = target.as_ref().and_then(|a| {
                a.detail_snapshot
                    .play_sources
                    .iter()
                    .find(|l| l.flag == a.play_flag)
            }) else {
                return vec![];
            };
            let n = line.episodes.len();
            let start = start.min(n.saturating_sub(1));
            (start..n)
                .take(EPISODE_RANGE_SIZE)
                .map(|i| {
                    let index = if reverse { n - 1 - i } else { i };
                    (index, line.episodes[index].clone())
                })
                .collect()
        })
    }

    pub fn play_active_vod_episode(&self, expected_gen: u64, flag: String, idx: usize) -> bool {
        let Some(active) = self.active_vod_play_target.get_untracked() else {
            return false;
        };
        if active.stream_gen != expected_gen
            || active.play_flag != flag
            || self.source_origin(&active.detail_snapshot).is_none()
            || self.rt().current_stream_gen() != expected_gen
        {
            return false;
        }
        let Some(ep) = active
            .detail_snapshot
            .play_sources
            .iter()
            .find(|line| line.flag == flag)
            .and_then(|line| line.episodes.get(idx))
            .cloned()
        else {
            return false;
        };
        let mini =
            self.player_mini_mode.get_untracked() && self.route.get_untracked() != Route::Player;
        self.play_episode_from_session(active.detail_snapshot, active.site, flag, idx, ep, !mini);
        true
    }

    /// R10-HIG-02/04/05 + R8-HIG-03/04: Starts playback for an explicit `(detail, site)` snapshot
    /// (used both by Detail clicks AND Desktop mini-player auto-next-episode so browsing Film B
    /// never hijacks Film A!). Keeps candidate `play_req_seq` isolated from committed `stream_gen`
    /// so failed candidate loads preserve any active stream's renewal budget, serializes SQLite
    /// flush under `history_commit_lock`, and checks `vod_exit_gen` under `rt.player.lock()`.
    fn play_episode_from_session(
        &self,
        detail: VodDetail,
        site: SiteConfig,
        play_flag: String,
        episode_index: usize,
        episode: Episode,
        navigate_to_player: bool,
    ) {
        let store = *self;
        let rt = self.rt();
        let play_flag_store = play_flag.clone();
        let retry_site_key = detail.summary.site_key.clone();
        let retry_vod_id = detail.summary.vod_id.clone();
        let retry_ep = episode.clone();
        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_exit_gen = rt.current_vod_exit_gen();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let guard = self.begin_switch(SwitchKind::CrossStream { play_seq });
        // R10-HIG-04: Do NOT clear `player_ticket_refresh_attempted` / `player_pending_renewal_notice`
        // while this candidate is only resolving — preserve the currently playing stream until commit!
        self.cancel_stale_jar_qr_requests();
        // R8-HIG-07: Enqueue synchronous FIFO barrier BEFORE worker runs so any preceding
        // PauseAndFlush / DeleteHistory / ClearHistory commits to SQLite & `unsaved_histories`
        // BEFORE `play_episode` computes `start_pos_ms`!
        let playback_barrier = rt.enqueue_playback_barrier();
        let site_api = site.api.clone();
        store.loading.set(true);

        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        let detail_snapshot = detail.clone();
        let target_site_snapshot = site.clone();
        let target_parses_snapshot = repo_parses.clone();
        let target_ep_snapshot = episode.clone();
        let target_vod_id = detail.summary.vod_id.clone();
        let target_title = detail.summary.title.clone();
        let target_poster = detail.summary.poster.clone();
        let target_line_episodes: Vec<Episode> = detail
            .play_sources
            .iter()
            .find(|s| s.flag == play_flag)
            .map(|s| s.episodes.clone())
            .unwrap_or_default();
        let source_episodes_snapshot = target_line_episodes.clone();
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let bridge_gen_at_resolve = core_spider::active_bridge_gen();
                let bridge_origin_at_resolve = core_spider::remote_jar_bridge()
                    .map(|b| core_spider::normalize_remote_jar_bridge_origin(&b.base_url));
                let (stream_res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        #[cfg(test)]
                        rt.await_test_resolution().await?;
                        match rt.get_or_create_spider(site, Duration::from_secs(10)) {
                            Ok(spider) => spider
                                .resolve_play_url(&play_flag, &episode.url)
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let mut stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send((Err(e), produced_qr, jar_req_ids));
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

                // R8-HIG-04: Validate paired-bridge provenance captured BEFORE resolution so
                // disconnecting/switching nodes mid-resolve NEVER silently degrades to unpinned!
                stream
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                let pinned_auth = match classify_resolved_stream_bridge_pin(
                    &stream.url,
                    bridge_origin_at_resolve.as_deref(),
                    bridge_gen_at_resolve,
                    core_spider::active_bridge_gen(),
                    rt.is_bridge_runtime_connected(),
                ) {
                    Ok(pin) => pin,
                    Err(err) => {
                        let _ = tx.send((Err(err), produced_qr, jar_req_ids));
                        return;
                    }
                };

                // R8-HIG-07: Wait for ALL queued playback flushes/deletes/clears BEFORE reading
                // SQLite + runtime `unsaved_histories` so rapid Back -> Play NEVER loads stale
                // progress or overwrites newly flushed progress!
                if let Some(b) = playback_barrier {
                    let _ = b.await;
                }
                rt.drain_playback_queue().await;

                let saved = rt
                    .resume_history(&detail.summary.site_key, &detail.summary.vod_id)
                    .await;
                // R6-HIG-09: Unified episode-identity & position resolver (consistent with Detail!)
                let start_pos_ms = AppStore::resolve_episode_resume_position_ms(
                    saved.as_ref(),
                    &play_flag,
                    episode_index,
                    &episode.name,
                    &target_line_episodes,
                );
                // Only the in-process fixture server may supply a synthetic VOD clock.
                let fixture_duration =
                    demo_vod_duration(rt.demo_url.lock().await.as_deref(), &site_api, &stream.url);
                let default_duration_ms = if start_pos_ms > 0 {
                    saved
                        .as_ref()
                        .filter(|h| h.duration_ms > 0)
                        .map(|h| h.duration_ms as u64)
                        .unwrap_or(fixture_duration)
                } else {
                    fixture_duration
                };

                let (intro_skip_ms, outro_skip_ms) = load_skip_markers(
                    &rt.storage,
                    &detail.summary.site_key,
                    &detail.summary.vod_id,
                    saved.as_ref(),
                )
                .await;
                let session = PlaybackSession {
                    site_key: detail.summary.site_key.clone(),
                    vod_id: detail.summary.vod_id.clone(),
                    title: detail.summary.title.clone(),
                    poster: Some(detail.summary.poster.clone()),
                    play_flag: play_flag.clone(),
                    episode_index: episode_index as i32,
                    episode_name: episode.name.clone(),
                    intro_skip_ms,
                    outro_skip_ms,
                };

                // R8-HIG-04 + R8-HIG-05 + R10-HIG-01: Register pinned LocalMediaProxy stream for
                // HTTP(S) BEFORE loading the controller backend so Native/FFmpeg/libmpv share it!
                let proxied_url = rt.proxy_stream_url_with_pin(
                    &stream.url,
                    stream.headers.clone(),
                    false,
                    pinned_auth.clone(),
                );
                let backend_stream = rt.stream_for_backend(&stream, &proxied_url);

                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                    || rt.current_vod_exit_gen() != req_exit_gen
                {
                    return;
                }
                // R8-HIG-04: Re-verify paired bridge right before committing!
                if pinned_auth.is_some()
                    && (!rt.is_bridge_runtime_connected()
                        || bridge_gen_at_resolve == 0
                        || core_spider::active_bridge_gen() != bridge_gen_at_resolve)
                {
                    let _ = tx.send((
                        Err(
                            "局域网安卓爬虫桥已断开或配对已变更，已取消取流，请重新连接后再试"
                                .to_string(),
                        ),
                        produced_qr,
                        jar_req_ids,
                    ));
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                // R8-HIG-03: Hold `history_commit_lock` across `ver_before -> load_vod -> reconcile`
                // so a concurrent `RetrySaveHistory` for Ep 1 CANNOT interleave and overwrite Ep 2!
                let (load_res, flush_err) = {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_before = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    if rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                        || rt.current_vod_exit_gen() != req_exit_gen
                        || rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    {
                        return;
                    }
                    if !rt.admit_play(play_seq) {
                        return;
                    }
                    let lres = ctrl
                        .load_vod_with_pause(
                            session,
                            backend_stream,
                            start_pos_ms,
                            default_duration_ms,
                            true,
                        )
                        .await;
                    let (_flushed_ok, ferr) = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_before,
                        ctrl.take_last_flush_outcome(),
                    );
                    (lres, ferr)
                };
                // R10-HIG-05 Dekker SeqCst fence: Publish `stream_gen` FIRST, then re-read
                // `vod_exit_gen` while STILL holding `rt.player.lock()`. Paired with
                // `leave_player_view()` bumping `vod_exit_gen` BEFORE reading `stream_gen`,
                // at least one side is guaranteed to pause libmpv on any interleaving!
                let committed_stream_gen = if load_res.is_ok()
                    || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live))
                {
                    Some(rt.commit_vod_in_repo(&ctrl, cur_repo_gen, false))
                } else {
                    None
                };
                if load_res.is_ok() && rt.current_vod_exit_gen() != req_exit_gen {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_p = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    let _ = ctrl.pause_split().await;
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_p,
                        ctrl.take_last_flush_outcome(),
                    );
                    return;
                }
                if let Err(e) = load_res {
                    let _ = tx.send((Err(e.to_string()), produced_qr, jar_req_ids));
                    return;
                }
                if committed_stream_gen.is_some() {
                    rt.start_committed_vod(&mut ctrl, req_exit_gen, cur_repo_gen, Some(play_seq));
                }
                let new_stream_gen =
                    committed_stream_gen.unwrap_or_else(|| rt.current_stream_gen());
                let state = ctrl.state();
                let pos = ctrl.position_ms();
                let dur = ctrl.duration_ms();
                let rate = ctrl.rate();
                drop(ctrl);

                let _ = tx.send((
                    Ok((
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
                        intro_skip_ms,
                        outro_skip_ms,
                        flush_err,
                        new_stream_gen,
                        pinned_auth,
                        bridge_origin_at_resolve,
                        bridge_gen_at_resolve,
                    )),
                    produced_qr,
                    jar_req_ids,
                ));
            });

            let response = rx.await;
            #[cfg(test)]
            store.await_test_publication().await;
            if store
                .pending_quick_play_seq
                .get_untracked()
                .is_some_and(|r| r.play == play_seq)
            {
                store.pending_quick_play_seq.set(None);
            }
            if store
                .pending_auto_next
                .get_untracked()
                .is_some_and(|r| r.play == play_seq)
            {
                store.pending_auto_next.set(None);
                store.auto_next_requested.set(false);
            }
            let Ok((result, produced_qr, jar_req_ids)) = response else {
                return;
            };
            // Only the latest candidate can show QR or errors. A committed result is fenced by generation.
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.rt().current_vod_exit_gen() != req_exit_gen
            {
                store.pause_retired_repo_output();
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            if store.play_req_seq.get_untracked() != play_seq {
                store.cancel_jar_qr_requests(jar_req_ids);
                if result.is_err() {
                    return;
                }
            } else {
                let play_retry = PendingJarRetry::PlayEpisode {
                    repo_gen: cur_repo_gen,
                    play_seq,
                    site_key: retry_site_key,
                    vod_id: retry_vod_id,
                    play_flag: play_flag_store.clone(),
                    episode_index,
                    episode: retry_ep,
                };
                if produced_qr.is_some() {
                    store.present_jar_qr_from_request(produced_qr, play_retry);
                    store.cancel_jar_qr_requests(jar_req_ids);
                } else {
                    store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, play_retry);
                }
            }
            if store.play_req_seq.get_untracked() == play_seq {
                store.loading.set(false);
            }
            let result: Result<_, ()> = Ok(result);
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
                    intro_skip_ms,
                    outro_skip_ms,
                    flush_err,
                    new_stream_gen,
                    pinned_auth,
                    bridge_origin_at_resolve,
                    bridge_gen_at_resolve,
                ))) => {
                    if !store.publish_vod_identity(
                        new_stream_gen,
                        &target_site_snapshot.key,
                        &target_vod_id,
                    ) {
                        return;
                    }
                    store.sync_bridge_verified_status();
                    // R10-HIG-04: Reset per-stream renewal flags ONLY once replacement commits!
                    store.player_ticket_refresh_attempted.set(false);
                    store.player_ticket_refresh_in_flight.set(false);
                    store.player_pending_renewal_notice.set(None);
                    store.player_user_compat_remux.set(false);
                    let same_detail_open = store.current_detail.with(|d| {
                        d.as_ref().is_some_and(|det| {
                            det.summary.site_key == target_site_snapshot.key
                                && det.summary.vod_id == target_vod_id
                        })
                    });

                    store.active_vod_play_target.set(Some(ActiveVodPlayTarget {
                        stream_gen: new_stream_gen,
                        repo_gen: cur_repo_gen,
                        detail_snapshot,
                        source_episodes: source_episodes_snapshot,
                        site: target_site_snapshot,
                        vod_id: target_vod_id,
                        title: target_title,
                        poster: target_poster,
                        play_flag: play_flag_store.clone(),
                        episode_index,
                        episode: target_ep_snapshot,
                        repo_parses: target_parses_snapshot,
                        pinned_bridge_authority: pinned_auth,
                        bridge_origin_at_resolve,
                        bridge_gen: bridge_gen_at_resolve,
                    }));
                    store
                        .pending_unsaved_histories
                        .set(store.rt().snapshot_unsaved_histories());
                    // R10-HIG-02: Only mutate Detail selection signals when Detail actually shows THIS film!
                    if same_detail_open {
                        store.active_episode_index.set(episode_index);
                        store.selected_play_flag.set(play_flag_store);
                        store.sync_episode_range_for_active();
                    }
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
                    store.player_error_message.set(None);
                    store.player_buffering_visible.set(false);
                    store.player_state.set(state);
                    store.player_position_ms.set(pos);
                    _switch.published();
                    store.player_duration_ms.set(dur);
                    store.player_rate.set(rate);
                    if _switch.edit_ver == store.skip_marker_edit_ver.get_untracked() {
                        store.player_intro_skip_ms.set(intro_skip_ms);
                        store.player_outro_skip_ms.set(outro_skip_ms);
                    }
                    store
                        .player_intro_skip_applied
                        .set(pos >= intro_skip_ms && intro_skip_ms > 0);
                    store.player_outro_skip_applied.set(false);
                    store.mobile_long_press_2x.set(false);
                    // R3-HIG-05: Only apply snapshot directly if no clear/delete/refresh started
                    // after this play request began; otherwise refresh from SQLite truth.
                    store.refresh_library();
                    if let Some(ref ferr) = flush_err {
                        let log_rt = store.rt();
                        let diag = format!("起播记录观看历史失败：{ferr}");
                        tokio_rt().spawn(async move {
                            let _ = log_rt.logs.record("ERROR", "storage", &diag);
                        });
                        store.last_error_detail.set(Some(ferr.clone()));
                    }
                    let start_notice = if flush_err.is_some() {
                        "开始播放（观看历史暂未保存，可稍后重试）".to_string()
                    } else if pos > 0 {
                        format!("已自动续播至 {}", format_duration_ms(pos))
                    } else {
                        "开始播放 · 已记录观看历史".to_string()
                    };
                    if store.is_tv_active() {
                        store.set_tv_transient_notice(start_notice);
                    } else {
                        store.player_notice.set(start_notice);
                    }
                    store.tv_player_osd_visible.set(false);
                    store.flash_desktop_player_hud(true);
                    store.flash_mobile_player_hud(true);
                    if navigate_to_player {
                        // Navigate BEFORE clearing player_mini_mode so persistent_desktop_vod_host NEVER unmounts!
                        store.navigate(Route::Player);
                        store.player_mini_mode.set(false);
                    }
                }
                Ok(Err(err)) => {
                    store.auto_next_requested.set(false);
                    let friendly = Self::humanize_error_message(&format!("播放启动失败：{err}"));
                    // R10-HIG-04: Only show full-stage player error if there isn't an unrelated active
                    // stream continuing cleanly in the background; always surface toast & log!
                    if store.active_vod_play_target.with_untracked(Option::is_none) {
                        store.player_error_message.set(Some(friendly.clone()));
                    }
                    store.player_notice.set(friendly);
                    store.log_error("player", &format!("播放启动失败: {err}"));
                    store.bump_tv_focus_reconcile();
                }
                Err(_) => {}
            }
        });
    }

    /// Desktop/Mobile seamless source switch preserving current episode (matched by name,
    /// episode number, or same index) and playback position/rate/paused state (spec §1.4).
    fn source_origin(&self, detail: &VodDetail) -> Option<CommittedVod> {
        let origin = self.rt().committed_vod()?;
        (origin.generation == self.player_ui_stream_gen.get_untracked()
            && origin.site != "local_file"
            && origin.site == detail.summary.site_key
            && origin.vod == detail.summary.vod_id
            && self.active_vod_play_target.with_untracked(|active| {
                active.as_ref().is_some_and(|a| {
                    a.stream_gen == origin.generation
                        && a.site.key == origin.site
                        && a.vod_id == origin.vod
                        && a.play_flag == origin.flag
                        && a.episode_index as i32 == origin.episode
                })
            }))
        .then_some(origin)
    }

    pub fn switch_player_source_preserve_episode(&self, new_flag: String) {
        let Some(detail) = self
            .active_vod_play_target
            .with_untracked(|a| a.as_ref().map(|a| a.detail_snapshot.clone()))
        else {
            return;
        };
        let Some(origin) = self.source_origin(&detail) else {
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

        let cur_flag = origin.flag.clone();
        let cur_idx = origin.episode as usize;
        let cur_src_opt = detail.play_sources.iter().find(|s| s.flag == cur_flag);
        let cur_ep_name = cur_src_opt
            .and_then(|s| s.episodes.get(cur_idx))
            .map(|e| e.name.clone())
            .unwrap_or_default();

        // HIG-37: Strict 2-pass cross-source matching (exact normalized title -> unique exact
        // (season, episode) -> unique unambiguous unknown-season -> never raw-index fallback).
        let matched =
            crate::components::match_episode_across_sources(&cur_ep_name, &target_source.episodes)
                .and_then(|i| target_source.episodes.get(i).map(|e| (i, e)));

        let Some((target_idx, target_ep)) = matched.map(|(i, e)| (i, e.clone())) else {
            let friendly_flag = crate::components::media_art::friendly_line_name(&new_flag, 0);
            let msg = format!("「{friendly_flag}」未匹配到对应集数，请返回详情手动选集");
            if self.is_tv_active() {
                self.set_tv_transient_notice(msg);
            } else {
                self.player_notice.set(msg);
            }
            return;
        };

        let cur_repo_gen = self.repo_gen.get_untracked();
        let req_exit_gen = self.rt().current_vod_exit_gen();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let store = *self;
        let rt = self.rt();
        let retry_site_key = detail.summary.site_key.clone();
        let retry_vod_id = detail.summary.vod_id.clone();
        let retry_flag = new_flag.clone();
        let retry_ep = target_ep.clone();
        let guard = self.begin_switch(SwitchKind::CrossStream { play_seq });
        // R10-HIG-04: Do NOT clear active stream's renewal flags until the switch commits!
        self.cancel_stale_jar_qr_requests();
        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        let detail_snapshot = detail.clone();
        let source_episodes_snapshot = target_source.episodes.clone();
        let target_site_snapshot = site.clone();
        let target_parses_snapshot = repo_parses.clone();
        let target_ep_snapshot = target_ep.clone();
        let target_vod_id = detail.summary.vod_id.clone();
        let target_title = detail.summary.title.clone();
        let target_poster = detail.summary.poster.clone();
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let bridge_gen_at_resolve = core_spider::active_bridge_gen();
                let bridge_origin_at_resolve = core_spider::remote_jar_bridge()
                    .map(|b| core_spider::normalize_remote_jar_bridge_origin(&b.base_url));
                let (stream_res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        #[cfg(test)]
                        rt.await_test_resolution().await?;
                        match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                            Ok(spider) => spider
                                .resolve_play_url(&new_flag, &target_ep.url)
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let mut stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send((Err(e), produced_qr, jar_req_ids));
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
                stream
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                let pinned_auth = match classify_resolved_stream_bridge_pin(
                    &stream.url,
                    bridge_origin_at_resolve.as_deref(),
                    bridge_gen_at_resolve,
                    core_spider::active_bridge_gen(),
                    rt.is_bridge_runtime_connected(),
                ) {
                    Ok(pin) => pin,
                    Err(err) => {
                        let _ = tx.send((Err(err), produced_qr, jar_req_ids));
                        return;
                    }
                };
                let proxied_url = rt.proxy_stream_url_with_pin(
                    &stream.url,
                    stream.headers.clone(),
                    false,
                    pinned_auth.clone(),
                );
                let backend_stream = rt.stream_for_backend(&stream, &proxied_url);
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                    || rt.current_vod_exit_gen() != req_exit_gen
                {
                    return;
                }
                if pinned_auth.is_some()
                    && (!rt.is_bridge_runtime_connected()
                        || bridge_gen_at_resolve == 0
                        || core_spider::active_bridge_gen() != bridge_gen_at_resolve)
                {
                    let _ = tx.send((
                        Err(
                            "局域网安卓爬虫桥已断开或配对已变更，已取消取流，请重新连接后再试"
                                .to_string(),
                        ),
                        produced_qr,
                        jar_req_ids,
                    ));
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let (res, flush_err) = {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_before = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    if !rt.can_switch_source(&origin, play_seq, &ctrl)
                        || rt.current_vod_exit_gen() != req_exit_gen
                        || rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    {
                        return;
                    }
                    if !rt.admit_play(play_seq) {
                        return;
                    }
                    let sres = ctrl
                        .switch_source_with_pause(
                            new_flag.clone(),
                            target_idx as i32,
                            target_ep.name.clone(),
                            backend_stream,
                            true,
                        )
                        .await;
                    let (_flushed_ok, ferr) = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_before,
                        ctrl.take_last_flush_outcome(),
                    );
                    (sres, ferr)
                };
                let committed_stream_gen = if res.is_ok()
                    || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live))
                {
                    Some(rt.commit_vod_in_repo(&ctrl, cur_repo_gen, false))
                } else {
                    None
                };
                if res.is_ok() && rt.current_vod_exit_gen() != req_exit_gen {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_p = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    let _ = ctrl.pause_split().await;
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_p,
                        ctrl.take_last_flush_outcome(),
                    );
                    return;
                }
                if committed_stream_gen.is_some() {
                    rt.start_committed_vod(&mut ctrl, req_exit_gen, cur_repo_gen, Some(play_seq));
                }
                let new_stream_gen =
                    committed_stream_gen.unwrap_or_else(|| rt.current_stream_gen());
                let confirmed_state = ctrl.state();
                let confirmed_rate = ctrl.rate();
                drop(ctrl);
                let _ = tx.send((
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
                            flush_err,
                            new_stream_gen,
                            pinned_auth,
                            bridge_origin_at_resolve,
                            bridge_gen_at_resolve,
                        )
                    })
                    .map_err(|e| e.to_string()),
                    produced_qr,
                    jar_req_ids,
                ));
            });

            if let Ok((result, produced_qr, jar_req_ids)) = rx.await {
                // Only the latest candidate can show QR or errors. A committed result is fenced by generation.
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || store.rt().current_vod_exit_gen() != req_exit_gen
                {
                    store.pause_retired_repo_output();
                    store.cancel_jar_qr_requests(jar_req_ids);
                    return;
                }
                if store.play_req_seq.get_untracked() != play_seq {
                    store.cancel_jar_qr_requests(jar_req_ids);
                    if result.is_err() {
                        return;
                    }
                } else {
                    let sw_retry = PendingJarRetry::PlayEpisode {
                        repo_gen: cur_repo_gen,
                        play_seq,
                        site_key: retry_site_key,
                        vod_id: retry_vod_id,
                        play_flag: retry_flag,
                        episode_index: target_idx,
                        episode: retry_ep,
                    };
                    if produced_qr.is_some() {
                        store.present_jar_qr_from_request(produced_qr, sw_retry);
                        store.cancel_jar_qr_requests(jar_req_ids);
                    } else {
                        store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, sw_retry);
                    }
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
                        flush_err,
                        new_stream_gen,
                        pinned_auth,
                        bridge_origin_at_resolve,
                        bridge_gen_at_resolve,
                    )) => {
                        if !store.publish_vod_identity(
                            new_stream_gen,
                            &target_site_snapshot.key,
                            &target_vod_id,
                        ) {
                            return;
                        }
                        store.sync_bridge_verified_status();
                        store.player_ticket_refresh_attempted.set(false);
                        store.player_ticket_refresh_in_flight.set(false);
                        store.player_pending_renewal_notice.set(None);
                        store.player_user_compat_remux.set(false);

                        store.active_vod_play_target.set(Some(ActiveVodPlayTarget {
                            stream_gen: new_stream_gen,
                            repo_gen: cur_repo_gen,
                            detail_snapshot,
                            source_episodes: source_episodes_snapshot,
                            site: target_site_snapshot,
                            vod_id: target_vod_id,
                            title: target_title,
                            poster: target_poster,
                            play_flag: flag.clone(),
                            episode_index: idx,
                            episode: target_ep_snapshot,
                            repo_parses: target_parses_snapshot,
                            pinned_bridge_authority: pinned_auth,
                            bridge_origin_at_resolve,
                            bridge_gen: bridge_gen_at_resolve,
                        }));
                        store
                            .pending_unsaved_histories
                            .set(store.rt().snapshot_unsaved_histories());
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
                        _switch.published();
                        store.player_rate.set(confirmed_rate);
                        store.refresh_library();
                        if let Some(ref ferr) = flush_err {
                            let log_rt = store.rt();
                            let diag = format!("换源保存观看历史失败：{ferr}");
                            tokio_rt().spawn(async move {
                                let _ = log_rt.logs.record("ERROR", "storage", &diag);
                            });
                            store.last_error_detail.set(Some(ferr.clone()));
                        }
                        let switched_msg = if flush_err.is_some() {
                            format!("已切换至「{flag}」（观看历史暂未保存，可稍后重试）")
                        } else {
                            format!("已切换至「{flag}」并续播 {}", format_duration_ms(pos))
                        };
                        if store.is_tv_active() {
                            store.set_tv_transient_notice(switched_msg);
                        } else {
                            store.player_notice.set(switched_msg);
                        }
                    }
                    Err(err) => {
                        let friendly = Self::humanize_error_message(&format!("换源失败：{err}"));
                        store.player_notice.set(friendly);
                        store.log_error("player", &format!("换源失败: {err}"));
                    }
                }
            }
        });
    }

    pub fn switch_player_source(&self, new_flag: String) {
        let Some(detail) = self
            .active_vod_play_target
            .with_untracked(|a| a.as_ref().map(|a| a.detail_snapshot.clone()))
        else {
            return;
        };
        let Some(origin) = self.source_origin(&detail) else {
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
        let req_exit_gen = self.rt().current_vod_exit_gen();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let store = *self;
        let rt = self.rt();
        let retry_site_key = detail.summary.site_key.clone();
        let retry_vod_id = detail.summary.vod_id.clone();
        let retry_flag = new_flag.clone();
        let retry_ep = target_ep.clone();
        let guard = self.begin_switch(SwitchKind::CrossStream { play_seq });
        self.cancel_stale_jar_qr_requests();
        let repo_parses = self
            .active_repo
            .with(|r| r.as_ref().map(|x| x.parses.clone()).unwrap_or_default());
        let detail_snapshot = detail.clone();
        let source_episodes_snapshot = target_source.episodes.clone();
        let target_site_snapshot = site.clone();
        let target_parses_snapshot = repo_parses.clone();
        let target_ep_snapshot = target_ep.clone();
        let target_vod_id = detail.summary.vod_id.clone();
        let target_title = detail.summary.title.clone();
        let target_poster = detail.summary.poster.clone();
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let bridge_gen_at_resolve = core_spider::active_bridge_gen();
                let bridge_origin_at_resolve = core_spider::remote_jar_bridge()
                    .map(|b| core_spider::normalize_remote_jar_bridge_origin(&b.base_url));
                let (stream_res, produced_qr, jar_req_ids) =
                    core_spider::with_jar_qr_scope_tracked(async {
                        match rt.get_or_create_spider(site, Duration::from_secs(8)) {
                            Ok(spider) => spider
                                .resolve_play_url(&new_flag, &target_ep.url)
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                    .await;
                let mut stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send((Err(e), produced_qr, jar_req_ids));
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
                stream
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                let pinned_auth = match classify_resolved_stream_bridge_pin(
                    &stream.url,
                    bridge_origin_at_resolve.as_deref(),
                    bridge_gen_at_resolve,
                    core_spider::active_bridge_gen(),
                    rt.is_bridge_runtime_connected(),
                ) {
                    Ok(pin) => pin,
                    Err(err) => {
                        let _ = tx.send((Err(err), produced_qr, jar_req_ids));
                        return;
                    }
                };
                let proxied_url = rt.proxy_stream_url_with_pin(
                    &stream.url,
                    stream.headers.clone(),
                    false,
                    pinned_auth.clone(),
                );
                let backend_stream = rt.stream_for_backend(&stream, &proxied_url);
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    || rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                    || rt.current_vod_exit_gen() != req_exit_gen
                {
                    return;
                }
                if pinned_auth.is_some()
                    && (!rt.is_bridge_runtime_connected()
                        || bridge_gen_at_resolve == 0
                        || core_spider::active_bridge_gen() != bridge_gen_at_resolve)
                {
                    let _ = tx.send((
                        Err(
                            "局域网安卓爬虫桥已断开或配对已变更，已取消取流，请重新连接后再试"
                                .to_string(),
                        ),
                        produced_qr,
                        jar_req_ids,
                    ));
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let (res, flush_err) = {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_before = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    if !rt.can_switch_source(&origin, play_seq, &ctrl)
                        || rt.current_vod_exit_gen() != req_exit_gen
                        || rt.repo_gen.load(std::sync::atomic::Ordering::Acquire) != cur_repo_gen
                    {
                        return;
                    }
                    if !rt.admit_play(play_seq) {
                        return;
                    }
                    let sres = ctrl
                        .switch_source_with_pause(
                            new_flag.clone(),
                            0,
                            target_ep.name.clone(),
                            backend_stream,
                            true,
                        )
                        .await;
                    let (_flushed_ok, ferr) = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_before,
                        ctrl.take_last_flush_outcome(),
                    );
                    (sres, ferr)
                };
                let committed_stream_gen = if res.is_ok()
                    || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live))
                {
                    Some(rt.commit_vod_in_repo(&ctrl, cur_repo_gen, false))
                } else {
                    None
                };
                if res.is_ok() && rt.current_vod_exit_gen() != req_exit_gen {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_p = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    let _ = ctrl.pause_split().await;
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_p,
                        ctrl.take_last_flush_outcome(),
                    );
                    return;
                }
                if committed_stream_gen.is_some() {
                    rt.start_committed_vod(&mut ctrl, req_exit_gen, cur_repo_gen, Some(play_seq));
                }
                let new_stream_gen =
                    committed_stream_gen.unwrap_or_else(|| rt.current_stream_gen());
                drop(ctrl);
                let _ = tx.send((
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
                            flush_err,
                            new_stream_gen,
                            pinned_auth,
                            bridge_origin_at_resolve,
                            bridge_gen_at_resolve,
                        )
                    })
                    .map_err(|e| e.to_string()),
                    produced_qr,
                    jar_req_ids,
                ));
            });

            let Ok((switch_res, produced_qr, jar_req_ids)) = rx.await else {
                return;
            };
            // Only the latest candidate can show QR or errors. A committed result is fenced by generation.
            if store.repo_gen.get_untracked() != cur_repo_gen
                || store.rt().current_vod_exit_gen() != req_exit_gen
            {
                store.pause_retired_repo_output();
                store.cancel_jar_qr_requests(jar_req_ids);
                return;
            }
            if store.play_req_seq.get_untracked() != play_seq {
                store.cancel_jar_qr_requests(jar_req_ids);
                if switch_res.is_err() {
                    return;
                }
            } else {
                let sw2_retry = PendingJarRetry::PlayEpisode {
                    repo_gen: cur_repo_gen,
                    play_seq,
                    site_key: retry_site_key,
                    vod_id: retry_vod_id,
                    play_flag: retry_flag,
                    episode_index: 0,
                    episode: retry_ep,
                };
                if produced_qr.is_some() {
                    store.present_jar_qr_from_request(produced_qr, sw2_retry);
                    store.cancel_jar_qr_requests(jar_req_ids);
                } else {
                    store.schedule_scoped_delayed_jar_qr_poll(jar_req_ids, sw2_retry);
                }
            }
            let switch_res: Result<_, ()> = Ok(switch_res);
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
                    flush_err,
                    new_stream_gen,
                    pinned_auth,
                    bridge_origin_at_resolve,
                    bridge_gen_at_resolve,
                ))) => {
                    if !store.publish_vod_identity(
                        new_stream_gen,
                        &target_site_snapshot.key,
                        &target_vod_id,
                    ) {
                        return;
                    }
                    store.sync_bridge_verified_status();
                    store.player_ticket_refresh_attempted.set(false);
                    store.player_ticket_refresh_in_flight.set(false);
                    store.player_pending_renewal_notice.set(None);
                    store.player_user_compat_remux.set(false);

                    store.active_vod_play_target.set(Some(ActiveVodPlayTarget {
                        stream_gen: new_stream_gen,
                        repo_gen: cur_repo_gen,
                        detail_snapshot,
                        source_episodes: source_episodes_snapshot,
                        site: target_site_snapshot,
                        vod_id: target_vod_id,
                        title: target_title,
                        poster: target_poster,
                        play_flag: flag.clone(),
                        episode_index: 0,
                        episode: target_ep_snapshot,
                        repo_parses: target_parses_snapshot,
                        pinned_bridge_authority: pinned_auth,
                        bridge_origin_at_resolve,
                        bridge_gen: bridge_gen_at_resolve,
                    }));
                    store
                        .pending_unsaved_histories
                        .set(store.rt().snapshot_unsaved_histories());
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
                    _switch.published();
                    store.refresh_library();
                    if let Some(ref ferr) = flush_err {
                        let log_rt = store.rt();
                        let diag = format!("换源保存观看历史失败：{ferr}");
                        tokio_rt().spawn(async move {
                            let _ = log_rt.logs.record("ERROR", "storage", &diag);
                        });
                        store.last_error_detail.set(Some(ferr.clone()));
                    }
                    store.player_notice.set(if flush_err.is_some() {
                        format!("已切换至「{flag}」（观看历史暂未保存，可稍后重试）")
                    } else {
                        format!("已切换至「{flag}」并续播 {}", format_duration_ms(pos))
                    });
                }
                Ok(Err(err)) => store.log_error("player", &format!("换源失败: {err}")),
                Err(_) => {}
            }
        });
    }

    fn apply_live_clock_state(&self, state: PlayerState) {
        if self.player_state.get_untracked() == state {
            return;
        }
        if matches!(state, PlayerState::Playing | PlayerState::Error(_)) {
            self.live_switching_banner.set(None);
        }
        if let PlayerState::Error(message) = &state {
            self.cancel_native_reconciliation();
            self.player_error_message.set(Some(message.clone()));
            self.show_toast(message.clone());
        }
        self.player_state.set(state);
    }

    /// Monotonically tracks native video host mounts inside this app instance without writing signals during mount.
    pub fn next_video_host_mount_gen(&self) -> u64 {
        self.rt()
            .video_host_mount_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }

    pub(crate) fn mark_native_host_unhealthy(&self, mount_gen: u64) {
        if self.current_video_host_mount_gen() == mount_gen {
            self.native_ready_mount.set(None);
            self.native_video_ready.set(false);
            self.cancel_native_reconciliation();
        }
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
        _backend_paused: bool,
    ) {
        // R2-HIG-12: Always cancel any stale buffering indicator & timer when preparing a new stream
        self.reset_buffering_indicator();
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
        self.cancel_native_reconciliation();
        self.ios_native_buffering.set(false);
        self.ios_paused_from_unknown.set(false);
        self.mobile_hold_rate.set(None);
        self.auto_next_requested.set(false);
        self.ended_consumed_gen.set(None);
        self.player_audio_tracks.set(Vec::new());
        // The decoder snapshot contains both lifecycle and user pauses. The
        // latter is owned by UI commands, never inferred from that snapshot.
        if self.cross_switch_active() {
            self.player_user_paused.set(rt.latest_user_paused());
        }
        self.pending_native_end.set(false);
        if self.native_video_ready.get_untracked()
            && self.native_ready_mount.get_untracked() == Some(self.current_video_host_mount_gen())
            && !cur_effective.trim().is_empty()
            && cur_effective.trim() == next_effective.trim()
        {
            rt.progress_guard.clear_awaiting_load();
            if !self.player_is_live.get_untracked()
                && let Some(el) = self.native_video_ref.get_untracked()
            {
                rt.progress_guard.arm_seek_guard(resume_ms, 600);
                el.seek(resume_ms as f64 / 1000.0);
            }
        } else {
            self.native_video_ready.set(false);
            rt.progress_guard.begin_new_stream(resume_ms);
            if rt.backend_name == "libmpv" {
                rt.progress_guard.clear_awaiting_load();
            }
        }
    }

    /// During the post-commit renewal window the UI can still record intent.
    /// The worker rejects old-generation commands until reconciliation publishes the replacement.
    fn control_generation(&self) -> Option<u64> {
        self.displayed_stream_gen().or_else(|| {
            self.renewal_origin().filter(|origin| {
                self.player_ticket_refresh_in_flight.get_untracked()
                    && *origin == self.player_ui_stream_gen.get_untracked()
                    && self.rt().committed_vod().is_some_and(|new| {
                        new.generation == self.rt().current_stream_gen()
                            && self.player_ui_series_key.get_untracked()
                                == Some((new.site, new.vod))
                            && self
                                .active_vod_play_target
                                .get_untracked()
                                .is_some_and(|target| {
                                    target.play_flag == new.flag
                                        && Some(target.episode_index)
                                            == usize::try_from(new.episode).ok()
                                })
                    })
            })
        })
    }

    pub fn toggle_play_pause(&self) {
        // During the controller -> UI handoff only record the intent, never
        // address the retired visible item as the newly committed stream.
        if self.cross_switch_active() && self.current_bound_stream_gen().is_none() {
            let rt = self.rt();
            let generation = rt.current_stream_gen();
            if rt.is_live_stream_active(generation)
                || rt.committed_vod().is_some_and(|v| {
                    v.generation == generation && v.repo_gen == self.repo_gen.get_untracked()
                })
            {
                let paused = !rt.latest_user_paused();
                self.cancel_native_reconciliation();
                self.invalidate_physical_pause();
                self.record_explicit_pause(paused);
                self.ios_paused_from_unknown.set(false);
                self.player_notice
                    .set(if paused { "已暂停" } else { "继续播放" }.into());
                if !self.transport_terminal() {
                    self.player_state
                        .set(if paused || self.background_requires_pause() {
                            PlayerState::Paused
                        } else {
                            PlayerState::Playing
                        });
                }
                return;
            }
        }
        // M04: When sitting in Live standby (`live_auto_play == false`), Play/Space immediately
        // starts the highlighted live channel instead of no-oping on Idle!
        if self.route.get_untracked() == Route::Live && !self.player_is_live.get_untracked() {
            self.play_active_live_channel();
            return;
        }
        if self.cross_switch_active() && !self.transport_terminal() {
            // A stale HUD still attached to A cannot toggle an unpublished B.
            if self.current_bound_stream_gen().is_some() {
                self.set_media_intent(!self.player_user_paused.get_untracked());
            }
            return;
        }
        let Some(stream_gen) = self.control_generation() else {
            return;
        };
        self.cancel_native_reconciliation();
        let has_stream = !self.player_proxy_url.get_untracked().trim().is_empty()
            || !self.player_stream_url.get_untracked().trim().is_empty();
        let cur_state = self.player_state.get_untracked();
        if !has_stream || matches!(cur_state, PlayerState::Idle | PlayerState::Error(_)) {
            return;
        }
        let replay_from_end =
            matches!(cur_state, PlayerState::Ended) && !self.player_is_live.get_untracked();
        let target_paused = !replay_from_end
            && !self.player_user_paused.get_untracked()
            && matches!(cur_state, PlayerState::Playing | PlayerState::Buffering);
        let next_state = if target_paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        };
        let rt = self.rt();
        self.invalidate_physical_pause();
        let intent_seq = self.record_explicit_pause(target_paused);
        self.ios_paused_by_lifecycle.set(false);
        self.ios_paused_from_unknown.set(false);
        self.player_state.set(next_state.clone());
        if replay_from_end {
            self.ended_consumed_gen.set(None);
            self.auto_next_requested.set(false);
            self.player_position_ms.set(0);
            if let Some(el) = self.native_video_ref.get_untracked() {
                el.seek(0.0);
            }
            self.rt().progress_guard.arm_seek_guard(0, 600);
        }
        self.player_buffering_visible.set(false);
        // R9-HIG-04: Immediate feedback states ONLY that playback paused/resumed — never claim
        // "进度已保存" until the FIFO worker confirms SQLite persistence succeeded!
        let immediate_notice = match next_state {
            PlayerState::Playing => "播放中".to_string(),
            PlayerState::Paused => "已暂停".to_string(),
            _ => String::new(),
        };
        if self.is_tv_active() {
            self.set_tv_transient_notice(immediate_notice);
        } else {
            self.player_notice.set(immediate_notice);
        }
        if matches!(next_state, PlayerState::Playing) && !self.is_tv_active() {
            self.flash_desktop_player_hud(true);
            self.flash_mobile_player_hud(true);
        }

        let store = *self;
        let seek_at_dispatch = if replay_from_end {
            rt.seek_op_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
        } else {
            rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire)
        };
        let op_seq = rt
            .transport_op_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let h_snap_seq = self.history_req_seq.get_untracked();
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::SetPaused {
            replay: replay_from_end,
            series: self.player_ui_series_key.get_untracked(),
            stream_gen,
            paused: target_paused,
            op_seq,
            history_limit: h_limit,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((
                done_seq,
                was_paused,
                actual_paused,
                actual_state,
                saved_pos,
                flushed_saved,
                history,
                backend_err,
                flush_err,
                _snap,
            )) = rx.await
            {
                store
                    .pending_unsaved_histories
                    .set(rt.snapshot_unsaved_histories());
                let is_latest_op = rt
                    .transport_op_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    == done_seq
                    && rt.current_pause_intent_seq() == intent_seq;
                let same_stream = store.current_bound_stream_gen() == Some(stream_gen);
                // R10-HIG-08: When backend pause/play fails, revert UI to actual backend state!
                if let Some(berr) = backend_err {
                    if is_latest_op
                        && same_stream
                        && !store.transport_terminal()
                        && (!replay_from_end
                            || rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire)
                                == seek_at_dispatch)
                    {
                        if replay_from_end {
                            rt.progress_guard.clear_seek_guard();
                            store
                                .ended_consumed_gen
                                .set((actual_state == PlayerState::Ended).then_some(stream_gen));
                            store.player_position_ms.set(saved_pos);
                            if let Some(el) = store.native_video_ref.get_untracked() {
                                el.seek(saved_pos as f64 / 1000.0);
                            }
                        }
                        store.rollback_transport(actual_paused, actual_state, true);
                        let msg = if was_paused {
                            "暂停失败，请重试"
                        } else {
                            "恢复播放失败，请重试"
                        };
                        if store.is_tv_active() {
                            store.set_tv_transient_notice(msg.to_string());
                        } else {
                            store.player_notice.set(msg.to_string());
                        }
                        store.show_toast(msg);
                    }
                    let log_rt = Arc::clone(&rt);
                    let diag = format!("播放器暂停/恢复操作失败：{berr}");
                    tokio_rt().spawn(async move {
                        let _ = log_rt.logs.record("ERROR", "player", &diag);
                    });
                    return;
                }
                if let Some(ferr) = flush_err {
                    let log_rt = Arc::clone(&rt);
                    let diag = format!(
                        "暂停时保存进度（{}）失败：{ferr}",
                        format_duration_ms(saved_pos)
                    );
                    tokio_rt().spawn(async move {
                        let _ = log_rt.logs.record("ERROR", "storage", &diag);
                    });
                    store.last_error_detail.set(Some(ferr));
                    let notice = Self::format_unsaved_progress_notice(saved_pos);
                    if same_stream {
                        if store.is_tv_active() {
                            store.set_tv_transient_notice(notice.clone());
                        } else {
                            store.player_notice.set(notice.clone());
                        }
                    }
                    store.show_toast(notice);
                } else if was_paused && flushed_saved && is_latest_op && same_stream {
                    let confirmed =
                        format!("已暂停 · 进度已保存 ({})", format_duration_ms(saved_pos));
                    if store.is_tv_active() {
                        store.set_tv_transient_notice(confirmed);
                    } else {
                        store.player_notice.set(confirmed);
                    }
                }
                if is_latest_op
                    && rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire) == seek_at_dispatch
                    && store.history_req_seq.get_untracked() == h_snap_seq
                {
                    // R4-HIG-07: Advance history version when applying a post-pause/play progress snapshot
                    // so any slower in-flight `refresh_library` started beforehand cannot overwrite it!
                    let h_mut = h_snap_seq.wrapping_add(1);
                    store.history_req_seq.set(h_mut);
                    if store.history_read_in_flight.get_untracked() < h_mut {
                        store.history_read_in_flight.set(0);
                        store.history_loading.set(false);
                        store
                            .library_loading
                            .set(store.favorites_loading.get_untracked());
                    }
                    store.apply_history_snapshot(history, h_limit);
                }
            }
        });
    }

    /// Apple HIG Direct Manipulation: immediately seeks native `<video>` and updates scrubber state
    /// with 0ms latency, protecting against 250ms in-flight progress snap-back and serializing
    /// backend seek + SQLite history flush in strict FIFO order.
    pub fn seek_relative(&self, delta_ms: i64) {
        let Some(stream_gen) = self.control_generation() else {
            return;
        };
        self.native_clock_sample.set(None);
        self.native_motion_count.set(0);
        self.player_intro_skip_applied.set(true);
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
        let leaving_end = self.player_state.get_untracked() == PlayerState::Ended
            && (if dur > 0 { target < dur } else { target < cur });
        if leaving_end {
            self.ended_consumed_gen.set(None);
            self.auto_next_requested.set(false);
            self.player_state.set(PlayerState::Paused);
            self.record_explicit_pause(true);
        }
        let pause_intent = rt.current_pause_intent_seq();
        let _ = rt.record_user_seek_intent(target);
        // R9-HIG-03: If the stream is still awaiting `on_load`, override/clear `pending_resume_ms`
        // so the deferred initial seek NEVER yanks playback back to an older resume position!
        rt.progress_guard.update_pending_resume_on_user_seek(target);
        rt.progress_guard.arm_seek_guard(target, 600);
        if let Some(mut pending) = self.player_pending_renewal_notice.get_untracked()
            && pending.stream_gen == stream_gen
        {
            pending.target_pos_ms = target;
            self.player_pending_renewal_notice.set(Some(pending));
        }
        if let Some(el) = self.native_video_ref.get_untracked() {
            el.seek(target as f64 / 1000.0);
        }
        self.player_position_ms.set(target);
        // R9-HIG-04: Immediate feedback states ONLY that playback seeked — never claim
        // "并保存进度" until SQLite persistence actually succeeds!
        let seek_notice = format!("已跳转至 {}", format_duration_ms(target));
        if self.is_tv_active() {
            self.set_tv_transient_notice(seek_notice);
        } else {
            self.player_notice.set(seek_notice);
        }

        let store = *self;
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let h_snap_seq = self.history_req_seq.get_untracked();
        let transport_at_dispatch = rt
            .transport_op_seq
            .load(std::sync::atomic::Ordering::Acquire);
        let op_seq = rt
            .seek_op_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::Seek {
            series: self.player_ui_series_key.get_untracked(),
            stream_gen,
            target_ms: target,
            op_seq,
            history_limit: h_limit,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((
                done_seq,
                actual_pos,
                actual_state,
                actual_paused,
                flushed_saved,
                history,
                backend_err,
                flush_err,
                _snap,
            )) = rx.await
            {
                store
                    .pending_unsaved_histories
                    .set(rt.snapshot_unsaved_histories());
                let is_latest_op =
                    rt.seek_op_seq.load(std::sync::atomic::Ordering::Acquire) == done_seq;
                let same_stream = store.displayed_stream_gen() == Some(stream_gen);
                if backend_err.is_none()
                    && is_latest_op
                    && same_stream
                    && !store.transport_terminal()
                {
                    // The controller can still have been at EOF when this seek
                    // followed an optimistic replay. Confirm the actual outcome
                    // without overriding any intervening transport/lifecycle action.
                    if store.player_position_ms.get_untracked() == target {
                        store.player_position_ms.set(actual_pos);
                    }
                    if rt
                        .transport_op_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == transport_at_dispatch
                        && rt.current_pause_intent_seq() == pause_intent
                        && !store.background_requires_pause()
                        && !store.ios_paused_from_unknown.get_untracked()
                        && matches!(actual_state, PlayerState::Playing | PlayerState::Paused)
                        && actual_paused != store.player_user_paused.get_untracked()
                    {
                        store.record_explicit_pause(actual_paused);
                        store.player_state.set(actual_state);
                    }
                }
                // R10-HIG-08: When backend seek fails, revert UI position to actual controller position!
                if let Some(berr) = backend_err {
                    if is_latest_op && same_stream {
                        rt.progress_guard.clear_seek_guard();
                        store.player_position_ms.set(actual_pos);
                        if leaving_end && pause_intent == rt.current_pause_intent_seq() {
                            store.cancel_native_reconciliation();
                            store.player_state.set(PlayerState::Ended);
                            store.ended_consumed_gen.set(Some(stream_gen));
                            store.record_explicit_pause(false);
                        }
                        let msg = "跳转失败，已恢复当前播放位置";
                        if store.is_tv_active() {
                            store.set_tv_transient_notice(msg.to_string());
                        } else {
                            store.player_notice.set(msg.to_string());
                        }
                        store.show_toast(msg);
                    }
                    let log_rt = Arc::clone(&rt);
                    let diag = format!("播放器跳转失败：{berr}");
                    tokio_rt().spawn(async move {
                        let _ = log_rt.logs.record("ERROR", "player", &diag);
                    });
                    return;
                }
                if let Some(ferr) = flush_err {
                    let log_rt = Arc::clone(&rt);
                    let diag = format!(
                        "跳转时保存进度（{}）失败：{ferr}",
                        format_duration_ms(actual_pos)
                    );
                    tokio_rt().spawn(async move {
                        let _ = log_rt.logs.record("ERROR", "storage", &diag);
                    });
                    store.last_error_detail.set(Some(ferr));
                    let notice = Self::format_unsaved_progress_notice(actual_pos);
                    if same_stream {
                        if store.is_tv_active() {
                            store.set_tv_transient_notice(notice.clone());
                        } else {
                            store.player_notice.set(notice.clone());
                        }
                    }
                    store.show_toast(notice);
                } else if flushed_saved && is_latest_op && same_stream {
                    let confirmed = format!("已跳转并保存进度：{}", format_duration_ms(actual_pos));
                    if store.is_tv_active() {
                        store.set_tv_transient_notice(confirmed);
                    } else {
                        store.player_notice.set(confirmed);
                    }
                }
                if is_latest_op
                    && rt
                        .transport_op_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == transport_at_dispatch
                    && store.history_req_seq.get_untracked() == h_snap_seq
                {
                    // R4-HIG-07: Advance history version when applying a post-pause/play progress snapshot
                    // so any slower in-flight `refresh_library` started beforehand cannot overwrite it!
                    let h_mut = h_snap_seq.wrapping_add(1);
                    store.history_req_seq.set(h_mut);
                    if store.history_read_in_flight.get_untracked() < h_mut {
                        store.history_read_in_flight.set(0);
                        store.history_loading.set(false);
                        store
                            .library_loading
                            .set(store.favorites_loading.get_untracked());
                    }
                    store.apply_history_snapshot(history, h_limit);
                }
            }
        });
    }

    /// Handles native hardware `<video>` `on_load` metadata (duration + initial resume seek).
    pub fn on_native_video_load(&self, duration_secs: f32) {
        self.retry_pending_physical_pause();
        let Some(cur_gen) = self.current_bound_stream_gen() else {
            return;
        };
        self.native_ready_mount
            .set(Some(self.current_video_host_mount_gen()));
        self.native_video_ready.set(true);
        self.native_clock_sample.set(None);
        self.native_motion_count.set(0);
        self.pending_native_end.set(false);
        self.ios_native_buffering.set(false);
        // R2-HIG-12: Clear any stale buffering indicator immediately when the new stream loads
        self.reset_buffering_indicator();
        if duration_secs.is_finite() && duration_secs > 0.0 {
            self.player_duration_ms
                .set((duration_secs as f64 * 1000.0).round() as u64);
        }
        let pending_renewal = self
            .player_pending_renewal_notice
            .get_untracked()
            .filter(|p| p.stream_gen == cur_gen);
        // R9-HIG-09: For a renewed stream awaiting position, seek even for 1..=2000ms targets so
        // 1500ms resumes accurately instead of skipping seek while claiming to have resumed!
        let min_seek_ms = if pending_renewal.as_ref().is_some_and(|p| !p.remux_preseeked)
            || self.player_intro_skip_ms.get_untracked() > 0
        {
            1
        } else {
            2_001
        };
        // Keep the genuine resume point until a duration validates this series' markers.
        let resume_ms = self
            .rt()
            .progress_guard
            .on_stream_loaded_with_threshold(min_seek_ms);
        if resume_ms >= min_seek_ms
            && !self.player_is_live.get_untracked()
            && let Some(el) = self.native_video_ref.get_untracked()
        {
            el.seek(resume_ms as f64 / 1000.0);
        }
        let is_paused = self.player_user_paused.get_untracked()
            || self.ios_paused_by_lifecycle.get_untracked()
            || self.ios_paused_from_unknown.get_untracked();
        if !is_paused {
            self.player_state.set(PlayerState::Playing);
            self.apply_series_markers(
                self.player_position_ms.get_untracked(),
                self.player_duration_ms.get_untracked(),
                core_player::ProgressAction::Continue,
            );
        }
        // R9-HIG-09: NEVER announce "已续签播放票据并续播" on `on_load` before progress converges!
        // Transition `AwaitingLoad -> AwaitingPosition` (or confirm paused accurately if paused).
        if let Some(mut pending) = pending_renewal
            && pending.stage == RenewalNoticeStage::AwaitingLoad
        {
            if is_paused {
                let shown_pos = if pending.remux_preseeked {
                    pending.target_pos_ms
                } else {
                    resume_ms
                };
                self.player_pending_renewal_notice.set(None);
                self.player_notice.set(format!(
                    "播放票据已更新（已保持暂停于 {}）",
                    format_duration_ms(shown_pos)
                ));
            } else {
                pending.stage = RenewalNoticeStage::AwaitingPosition;
                if !pending.remux_preseeked {
                    pending.target_pos_ms = resume_ms;
                }
                self.player_pending_renewal_notice.set(Some(pending));
                self.player_notice.set(if resume_ms >= min_seek_ms {
                    "播放票据已更新，正在恢复播放位置...".to_string()
                } else {
                    "播放票据已更新，正在起播...".to_string()
                });
            }
        }
        self.live_switching_banner.set(None);
        if self.ios_native_pip_controls.get_untracked()
            || self.native_exit_reconciling.get_untracked()
        {
            self.arm_native_pause_check();
        }
    }

    /// Handles periodic progress callbacks from the native hardware `<video>` element.
    pub fn on_native_video_progress(&self, current_secs: f32, duration_secs: f32) {
        self.retry_pending_physical_pause();
        let Some(stream_gen) = self.displayed_stream_gen() else {
            return;
        };
        if !current_secs.is_finite() || current_secs < 0.0 {
            return;
        }
        let pos_ms = (current_secs as f64 * 1000.0).round() as u64;
        let rt = self.rt();
        // Drop stale in-flight ticks from the previous episode or before a rapid seek settles
        if !rt.progress_guard.should_accept_progress(pos_ms) {
            return;
        }
        self.observe_native_motion(pos_ms, std::time::Instant::now());
        let dur_ms = if duration_secs.is_finite() && duration_secs > 0.0 {
            (duration_secs as f64 * 1000.0).round() as u64
        } else {
            self.player_duration_ms.get_untracked()
        };
        // R9-HIG-09: Confirm renewal notice ONLY once real accepted progress arrives!
        if let Some(pending) = self.player_pending_renewal_notice.get_untracked()
            && pending.stream_gen == stream_gen
            && pending.stage == RenewalNoticeStage::AwaitingPosition
        {
            let confirmed_ms = if pending.remux_preseeked {
                pending.target_pos_ms.saturating_add(pos_ms)
            } else {
                pos_ms
            };
            self.player_pending_renewal_notice.set(None);
            let is_paused = self.player_user_paused.get_untracked();
            let target_converged = pending.remux_preseeked
                || pending.target_pos_ms == 0
                || confirmed_ms.abs_diff(pending.target_pos_ms) <= 5_000;
            self.player_notice.set(if is_paused {
                format!(
                    "播放票据已更新（已保持暂停于 {}）",
                    format_duration_ms(confirmed_ms)
                )
            } else if target_converged {
                format!("已续签播放票据并续播 {}", format_duration_ms(confirmed_ms))
            } else {
                format!(
                    "播放票据已更新，当前从 {} 播放",
                    format_duration_ms(confirmed_ms)
                )
            });
        }
        self.player_position_ms.set(pos_ms);
        self.danmaku_pos_anchor
            .set((pos_ms, std::time::Instant::now()));
        if dur_ms > 0 {
            self.player_duration_ms.set(dur_ms);
        }
        self.ensure_danmaku_interp_loop();
        if !self.player_is_live.get_untracked() {
            let _ = rt.playback_cmd_tx.send(PlaybackCommand::ProgressTick {
                series: self.player_ui_series_key.get_untracked(),
                stream_gen,
                update: ProgressUpdate::Tick(pos_ms, dur_ms),
            });
            self.apply_series_markers(pos_ms, dur_ms, core_player::ProgressAction::Continue);
        }
    }

    /// Applies a series marker once per episode. Live, paused, and active user gestures are
    /// deliberately excluded so scrubbing never fights an automatic intro/outro jump.
    fn apply_series_markers(&self, pos_ms: u64, dur_ms: u64, action: core_player::ProgressAction) {
        if dur_ms == 0 || self.player_stream_switching.get_untracked() {
            return;
        }
        if self.player_is_live.get_untracked()
            || self.player_user_paused.get_untracked()
            || self.mobile_hud_interacting.get_untracked()
            || self.desktop_hud_interacting.get_untracked()
            || !matches!(self.player_state.get_untracked(), PlayerState::Playing)
        {
            return;
        }
        let intro_ms = self.player_intro_skip_ms.get_untracked();
        let outro_ms = self.player_outro_skip_ms.get_untracked();
        if intro_ms >= dur_ms.saturating_sub(outro_ms) {
            self.player_intro_skip_applied.set(true);
            self.player_outro_skip_applied.set(true);
            return;
        }
        if intro_ms > 0 && !self.player_intro_skip_applied.get_untracked() {
            if pos_ms < intro_ms {
                self.player_intro_skip_applied.set(true);
                self.seek_relative(intro_ms.saturating_sub(pos_ms) as i64);
                self.show_toast(format!("已跳过片头 {}", format_duration_ms(intro_ms)));
                return;
            }
            self.player_intro_skip_applied.set(true);
        }

        if outro_ms > 0
            && (action == core_player::ProgressAction::SkipToNextEpisode
                || pos_ms >= dur_ms.saturating_sub(outro_ms))
            && !self.player_outro_skip_applied.get_untracked()
        {
            self.player_outro_skip_applied.set(true);
            if !self.auto_next_requested.get_untracked() && self.step_vod_episode_internal(1, true)
            {
                self.auto_next_requested.set(true);
                self.show_toast("已跳过片尾并播放下一集");
            }
        }
    }

    /// Handles buffering state updates from the native `<video>` surface without ever breaking Paused state.
    /// HIG-60: Debounces visible buffering indicator by 380ms so transient micro-buffers never flicker
    /// or flash standby overlays.
    pub fn on_native_video_buffer(&self, buffering: bool) {
        if self.current_bound_stream_gen().is_none() {
            return;
        }
        if self.transport_terminal() {
            return;
        }
        self.probe_waiting_pending.set(false);
        self.ios_native_buffering.set(buffering);
        if buffering {
            self.native_clock_sample.set(None);
            self.native_motion_count.set(0);
        }
        if self.player_user_paused.get_untracked()
            || self.ios_paused_by_lifecycle.get_untracked()
            || self.ios_paused_from_unknown.get_untracked()
        {
            self.arm_native_pause_check();
            self.buffering_debounce_nonce
                .update(|n| *n = n.wrapping_add(1));
            self.player_buffering_visible.set(false);
            return;
        }
        if buffering {
            self.player_state.set(PlayerState::Buffering);
            let nonce = self
                .buffering_debounce_nonce
                .get_untracked()
                .wrapping_add(1);
            self.buffering_debounce_nonce.set(nonce);
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(380), move || {
                    if store.buffering_debounce_nonce.get_untracked() == nonce
                        && !store.player_user_paused.get_untracked()
                        && matches!(store.player_state.get_untracked(), PlayerState::Buffering)
                    {
                        store.player_buffering_visible.set(true);
                    }
                });
            });
        } else {
            // A host may omit Load while still delivering the first ready buffer
            // callback. Treat Buffer(false) as proof that this current binding has
            // reached the playable phase, while an early Error remains fenced by
            // the video-surface binding token.
            self.native_ready_mount
                .set(Some(self.current_video_host_mount_gen()));
            self.native_video_ready.set(true);
            self.buffering_debounce_nonce
                .update(|n| *n = n.wrapping_add(1));
            self.player_buffering_visible.set(false);
            if matches!(self.player_state.get_untracked(), PlayerState::Buffering) {
                self.player_state.set(PlayerState::Playing);
            }
        }
        if self.ios_native_pip_controls.get_untracked()
            || self.native_exit_reconciling.get_untracked()
        {
            self.arm_native_pause_check();
        }
    }

    /// Advances to the next episode automatically when a VOD stream finishes playing.
    /// R10-HIG-02: Uses ONLY the active playback session (`active_vod_play_target`), stopping
    /// cleanly on `PlayerState::Ended` instead of ever jumping into an unrelated browsed film!
    pub fn on_native_video_end(&self) {
        let Some(generation) = self.current_bound_stream_gen() else {
            return;
        };
        if self.player_stream_switching.get_untracked() {
            self.pending_native_end.set(true);
            return;
        }
        if self.player_is_live.get_untracked()
            || self.auto_next_requested.get_untracked()
            || self.ended_consumed_gen.get_untracked() == Some(generation)
        {
            return;
        }
        // Consume this exact end event before resolving the next episode. If resolution
        // fails, subsequent clock ticks remain in a stable Ended state with a manual retry.
        self.ended_consumed_gen.set(Some(generation));
        self.cancel_native_reconciliation();
        self.player_state.set(PlayerState::Ended);
        if self.step_vod_episode_internal(1, true) {
            self.auto_next_requested.set(true);
        }
    }

    /// Surfaces native playback decoding/network errors cleanly in the player HUD,
    /// automatically falling back to in-window FFmpeg compatibility remux (on Desktop)
    /// and failing over to the next backup line when watching Live IPTV.
    pub fn on_native_video_error(&self, message: &str) {
        if self.current_bound_stream_gen().is_none() {
            return;
        }
        self.native_video_ready.set(false);
        // Tier 0 (R8-HIG-05): Verified paired Android bridge `/proxy` ticket expiry recovery.
        // Strictly driven by LocalMediaProxy's verified `401 X-Dragonfly-Ticket-Expired: 1` mark
        // (NEVER guessed from untrusted error text containing "401"!).
        if self.player_ticket_refresh_in_flight.get_untracked() {
            return;
        }
        if !self.player_is_live.get_untracked() {
            let proxy_url = self.player_proxy_url.get_untracked();
            let expired_in_proxy = self
                .rt()
                .media_proxy
                .as_ref()
                .is_some_and(|p| p.take_ticket_expired(&proxy_url));
            if expired_in_proxy && self.handle_verified_ticket_expired() {
                return;
            }
        }
        // R9-HIG-09: Clear any pending native-ready renewal notice if stream load fails!
        self.player_pending_renewal_notice.set(None);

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
        let friendly = if trimmed.is_empty() {
            "视频流加载失败，可切换「兼容」/「外部播放」或更换线路".to_string()
        } else {
            format!(
                "{}（可切换「兼容」/「外部播放」或更换线路）",
                Self::humanize_error_message(&format!("播放出错：{trimmed}"))
            )
        };
        self.reset_buffering_indicator();
        self.cancel_native_reconciliation();
        self.player_state.set(PlayerState::Error(friendly.clone()));
        // HIG-32: Persistent playback errors go to `player_error_message` (separate from ephemeral OSD notices!).
        self.player_error_message.set(Some(friendly.clone()));
        self.player_notice.set(friendly);
        self.log_error("player", &format!("播放出错：{trimmed}"));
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
                let mut headers = self.player_stream_headers.get_untracked();
                headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                // R8-HIG-04: Preserve pinned paired-bridge authority when registering fallback remux!
                let pinned_auth = self
                    .active_vod_play_target
                    .get_untracked()
                    .and_then(|t| t.pinned_bridge_authority)
                    .or_else(|| core_spider::paired_bridge_proxy_authority_for_url(&raw_url));
                Some(proxy.register_remux_stream_with_bridge(
                    &raw_url,
                    headers,
                    self.player_is_live.get_untracked(),
                    start_secs,
                    pinned_auth,
                ))
            });
        let Some(target_url) = remux_url else {
            return false;
        };
        self.player_fallback_attempted.set(true);
        self.player_compat_remux.set(true);
        if !auto_triggered {
            self.player_user_compat_remux.set(true);
        }
        self.player_pending_renewal_notice.set(None);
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

    /// R8-HIG-05 + R9-HIG-01/02/03/09 + R10-HIG-03/04/05/06/07/09:
    /// Performs ONE bounded re-resolution strictly against the isolated `ActiveVodPlayTarget`
    /// (fenced on committed `stream_gen`, `vod_exit_gen`, and effective `core_spider::active_bridge_gen()`),
    /// re-classifies bridge-vs-CDN targets cleanly, reads real `libmpv` live clock before merging
    /// mid-flight pause/seek intent, pauses immediately if exit raced `load_vod` flush, preserves
    /// explicit user FFmpeg compat mode, and defers native "已续播" until real progress converges!
    fn publish_renewal_transport(&self, receipt: &RenewalReceipt) {
        self.player_position_ms.set(receipt.position);
        let state = match &receipt.state {
            PlayerState::Playing | PlayerState::Buffering if receipt.paused => PlayerState::Paused,
            state => state.clone(),
        };
        self.player_state.set(state);
        // A pause observed on the backend may have been imposed by Home.
        // Only an explicitly rejected command needs a rollback of UI intention.
        if receipt.backend_error.is_some() && !self.ios_paused_by_lifecycle.get_untracked() {
            self.record_explicit_pause(receipt.paused);
        }
    }

    async fn await_renewal_edits(
        &self,
        generation: u64,
        exit_gen: u64,
        mut receipt: RenewalReceipt,
    ) -> Option<RenewalReceipt> {
        loop {
            let rt = self.rt();
            if rt.current_stream_gen() != generation || rt.current_vod_exit_gen() != exit_gen {
                return None;
            }
            if rt.current_pause_intent_seq() == receipt.pause_seq
                && rt.current_seek_intent_seq() == receipt.seek_seq
                && (receipt.backend_error.is_some()
                    || receipt.paused == rt.start_paused()
                    || matches!(receipt.state, PlayerState::Error(_) | PlayerState::Ended))
            {
                return Some(receipt);
            }
            // The user can edit again while the decoder is seeking. Keep the
            // intent window open until the latest two sequences are acknowledged.
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut ctrl = rt.player.lock().await;
                if rt.current_stream_gen() != generation || rt.current_vod_exit_gen() != exit_gen {
                    return;
                }
                let _ = tx.send(rt.apply_renewal_edits(&mut ctrl, receipt, false).await);
            });
            receipt = rx.await.ok()?;
        }
    }

    fn refresh_expired_bridge_playback_once(&self, target: ActiveVodPlayTarget) -> bool {
        self.player_ticket_refresh_attempted.set(true);
        self.player_ticket_refresh_in_flight.set(true);
        self.player_pending_renewal_notice.set(None);

        let rt = self.rt();
        let initial_pos_ms = self.player_position_ms.get_untracked();
        let dur_ms = self.player_duration_ms.get_untracked();
        let initial_paused = self.player_user_paused.get_untracked();
        let pause_seq_before = rt.current_pause_intent_seq();
        let seek_seq_before = rt.current_seek_intent_seq();
        let req_stream_gen = target.stream_gen;
        let req_repo_gen = target.repo_gen;
        let req_exit_gen = rt.current_vod_exit_gen();
        let req_bridge_gen = target.bridge_gen;
        let req_bridge_origin = target.bridge_origin_at_resolve.clone();
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let store = *self;
        let target_for_ui = target.clone();

        self.player_notice
            .set("播放票据已过期，正在向配对安卓节点续签...".to_string());
        if !initial_paused && !rt.start_paused() {
            self.player_state.set(PlayerState::Buffering);
        }

        let guard = self.begin_switch(SwitchKind::Renewal {
            origin: req_stream_gen,
        });
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel::<BridgeRenewalOutcome>();
            tokio_rt().spawn(async move {
                let is_superseded = |rt: &StoreRuntime| -> bool {
                    !rt.renewal_is_current(req_repo_gen, req_stream_gen, req_exit_gen)
                };
                let is_bridge_disconnected = |rt: &StoreRuntime| -> bool {
                    !rt.is_bridge_runtime_connected()
                        || req_bridge_gen == 0
                        || core_spider::active_bridge_gen() != req_bridge_gen
                };
                if is_superseded(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Superseded);
                    return;
                }
                if is_bridge_disconnected(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Disconnected(
                        "局域网安卓爬虫桥已断开或配对已变更，续签已取消，请重新连接后再试"
                            .to_string(),
                    ));
                    return;
                }

                let stream_res =
                    match rt.get_or_create_spider(target.site.clone(), Duration::from_secs(10)) {
                        Ok(spider) => spider
                            .resolve_play_url(&target.play_flag, &target.episode.url)
                            .await
                            .map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                let mut stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        if is_superseded(&rt) {
                            let _ = tx.send(BridgeRenewalOutcome::Superseded);
                        } else if is_bridge_disconnected(&rt) {
                            let _ = tx.send(BridgeRenewalOutcome::Disconnected(
                                "局域网安卓爬虫桥已断开或配对已变更，续签已取消，请重新连接后再试"
                                    .to_string(),
                            ));
                        } else {
                            let _ = tx.send(BridgeRenewalOutcome::Err(e));
                        }
                        return;
                    }
                };
                if should_try_external_parses(&stream.url)
                    && !target.repo_parses.is_empty()
                    && let Some(parsed_stream) = resolve_play_via_parses(
                        &target.repo_parses,
                        &stream.url,
                        Duration::from_secs(8),
                    )
                    .await
                {
                    stream = parsed_stream;
                }

                if is_superseded(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Superseded);
                    return;
                }
                if is_bridge_disconnected(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Disconnected(
                        "局域网安卓爬虫桥已断开或配对已变更，续签已取消，请重新连接后再试"
                            .to_string(),
                    ));
                    return;
                }

                stream
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                // R10-HIG-03 + R8-HIG-04: Re-classify the freshly resolved URL!
                // Legitimate bridge -> clean CDN URL without `pt` returns `Ok(None)` instead of
                // inheriting a stale `pinned_bridge_authority` that would reject the CDN!
                let pinned_auth = match classify_resolved_stream_bridge_pin(
                    &stream.url,
                    req_bridge_origin.as_deref(),
                    req_bridge_gen,
                    core_spider::active_bridge_gen(),
                    rt.is_bridge_runtime_connected(),
                ) {
                    Ok(pin) => pin,
                    Err(msg) => {
                        let _ = tx.send(BridgeRenewalOutcome::Disconnected(msg));
                        return;
                    }
                };
                let proxied = rt.proxy_stream_url_with_pin(
                    &stream.url,
                    stream.headers.clone(),
                    false,
                    pinned_auth.clone(),
                );
                let backend_stream = rt.stream_for_backend(&stream, &proxied);

                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                if is_superseded(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Superseded);
                    return;
                }
                if is_bridge_disconnected(&rt) {
                    let _ = tx.send(BridgeRenewalOutcome::Disconnected(
                        "局域网安卓爬虫桥已断开或配对已变更，续签已取消，请重新连接后再试"
                            .to_string(),
                    ));
                    return;
                }

                // R10-HIG-06: Pull live `libmpv` playback position before merging user seek intent!
                let (live_backend_pos, live_backend_dur) = ctrl.sync_live_clock();
                let baseline_pos = if rt.backend_name == "libmpv" && live_backend_pos > 0 {
                    live_backend_pos
                } else {
                    initial_pos_ms
                };
                let effective_dur = if live_backend_dur > 0 {
                    live_backend_dur
                } else {
                    dur_ms
                };
                let applied_pause_seq = rt.current_pause_intent_seq();
                let applied_seek_seq = rt.current_seek_intent_seq();
                let (effective_pos_ms, effective_paused) = AppStore::reconcile_renewal_intent(
                    baseline_pos,
                    initial_paused,
                    pause_seq_before,
                    applied_pause_seq,
                    rt.latest_user_paused(),
                    seek_seq_before,
                    applied_seek_seq,
                    rt.latest_user_pos_ms(),
                );

                // R8-HIG-03: Serialize flush under `history_commit_lock`!
                let (load_res, flush_err) = {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_before = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    if is_superseded(&rt) {
                        return;
                    }
                    let lres = ctrl
                        .reload_vod_with_pause(
                            backend_stream,
                            effective_pos_ms,
                            effective_dur,
                            true,
                        )
                        .await;
                    let (_ok1, ferr) = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_before,
                        ctrl.take_last_flush_outcome(),
                    );
                    (lres, ferr)
                };
                if let Err(e) = load_res {
                    let _ = tx.send(BridgeRenewalOutcome::Err(e.to_string()));
                    return;
                }
                // R10-HIG-05 Dekker SeqCst fence: Commit `stream_gen` FIRST, then re-read
                // `vod_exit_gen` under `rt.player.lock()`. If exit occurred at any point prior to
                // commit, immediately pause libmpv under lock so NO orphan audio can escape!
                let new_stream_gen = rt.commit_vod_in_repo(&ctrl, req_repo_gen, true);
                if rt.current_vod_exit_gen() != req_exit_gen {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_p = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    let _ = ctrl.pause_split().await;
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_p,
                        ctrl.take_last_flush_outcome(),
                    );
                    let _ = tx.send(BridgeRenewalOutcome::Superseded);
                    return;
                }
                if rt.repo_gen.load(std::sync::atomic::Ordering::SeqCst) != req_repo_gen {
                    let _ = tx.send(BridgeRenewalOutcome::Superseded);
                    return;
                }
                rt.start_committed_vod(&mut ctrl, req_exit_gen, req_repo_gen, None);
                let initial = RenewalReceipt {
                    paused: ctrl.is_paused(),
                    pause_seq: applied_pause_seq,
                    seek_seq: applied_seek_seq,
                    state: ctrl.state(),
                    position: ctrl.position_ms(),
                    backend_error: None,
                    flush_error: flush_err,
                };
                let receipt = rt
                    .apply_renewal_edits(&mut ctrl, initial, effective_paused)
                    .await;
                drop(ctrl);
                let _ = tx.send(BridgeRenewalOutcome::Ok {
                    new_stream_gen,
                    url: stream.url,
                    proxied,
                    headers: stream.headers,
                    pinned_auth,
                    receipt: Box::new(receipt),
                });
            });

            let Ok(outcome) = rx.await else {
                if store.rt().current_stream_gen() == req_stream_gen {
                    store.player_ticket_refresh_in_flight.set(false);
                }
                return;
            };
            let rt_ui = store.rt();
            match outcome {
                BridgeRenewalOutcome::Superseded => {
                    if rt_ui.current_stream_gen() == req_stream_gen {
                        store.player_ticket_refresh_in_flight.set(false);
                    }
                }
                BridgeRenewalOutcome::Disconnected(msg) => {
                    if store.repo_gen.get_untracked() == req_repo_gen
                        && rt_ui.current_stream_gen() == req_stream_gen
                        && rt_ui.current_vod_exit_gen() == req_exit_gen
                    {
                        store.player_ticket_refresh_in_flight.set(false);
                        store.player_pending_renewal_notice.set(None);
                        store.reset_buffering_indicator();
                        store.cancel_native_reconciliation();
                        store.player_state.set(PlayerState::Error(msg.clone()));
                        store.player_error_message.set(Some(msg.clone()));
                        store.player_notice.set(msg);
                    }
                }
                BridgeRenewalOutcome::Err(err) => {
                    if store.repo_gen.get_untracked() == req_repo_gen
                        && rt_ui.current_stream_gen() == req_stream_gen
                        && rt_ui.current_vod_exit_gen() == req_exit_gen
                    {
                        store.player_ticket_refresh_in_flight.set(false);
                        let friendly =
                            Self::humanize_error_message(&format!("播放票据续签失败：{err}"));
                        store.player_pending_renewal_notice.set(None);
                        store.reset_buffering_indicator();
                        store.cancel_native_reconciliation();
                        store.player_state.set(PlayerState::Error(friendly.clone()));
                        store.player_error_message.set(Some(friendly.clone()));
                        store.player_notice.set(friendly);
                        store.log_error("player", &format!("播放票据续签失败：{err}"));
                    }
                }
                BridgeRenewalOutcome::Ok {
                    new_stream_gen,
                    url,
                    proxied,
                    headers,
                    pinned_auth,
                    receipt,
                } => {
                    let receipt = *receipt;
                    store.pause_retired_repo_output();
                    if store.repo_gen.get_untracked() != req_repo_gen
                        || rt_ui.current_stream_gen() != new_stream_gen
                        || rt_ui.current_vod_exit_gen() != req_exit_gen
                    {
                        return;
                    }
                    let Some(receipt) = store
                        .await_renewal_edits(new_stream_gen, req_exit_gen, receipt)
                        .await
                    else {
                        return;
                    };
                    if store.repo_gen.get_untracked() != req_repo_gen {
                        return;
                    }
                    store.player_ticket_refresh_in_flight.set(false);
                    // R9-HIG-02 + R10-HIG-09: Re-check effective bridge generation post-lock!
                    if !rt_ui.is_bridge_runtime_connected()
                        || req_bridge_gen == 0
                        || core_spider::active_bridge_gen() != req_bridge_gen
                    {
                        let (pf_tx, _pf_rx) = oneshot::channel();
                        let _ = rt_ui.playback_cmd_tx.send(PlaybackCommand::PauseAndFlush {
                            expected_gen: new_stream_gen,
                            is_live_leave: false,
                            history_limit: h_limit,
                            reply: pf_tx,
                        });
                        let msg =
                            "局域网安卓爬虫桥已断开或配对已变更，续签已取消，请重新连接后再试"
                                .to_string();
                        store.player_pending_renewal_notice.set(None);
                        store.reset_buffering_indicator();
                        store.cancel_native_reconciliation();
                        store.player_state.set(PlayerState::Error(msg.clone()));
                        store.player_error_message.set(Some(msg.clone()));
                        store.player_notice.set(msg);
                        return;
                    }

                    let live_pos_ms = receipt.position;
                    let live_paused = receipt.paused;
                    let flush_err = receipt.flush_error.as_ref();
                    let mut updated_target = target_for_ui;
                    updated_target.stream_gen = new_stream_gen;
                    updated_target.pinned_bridge_authority = pinned_auth;
                    if !store.publish_vod_identity(
                        new_stream_gen,
                        &updated_target.site.key,
                        &updated_target.vod_id,
                    ) {
                        return;
                    }
                    store.active_vod_play_target.set(Some(updated_target));
                    store
                        .pending_unsaved_histories
                        .set(rt_ui.snapshot_unsaved_histories());
                    if let Some(ferr) = flush_err {
                        let log_rt = Arc::clone(&rt_ui);
                        let diag = format!("续签保存观看历史失败：{ferr}");
                        tokio_rt().spawn(async move {
                            let _ = log_rt.logs.record("ERROR", "storage", &diag);
                        });
                        store.last_error_detail.set(Some(ferr.clone()));
                    }

                    // R10-HIG-07: Preserve explicit user-selected FFmpeg compat remux mode across
                    // ticket renewal (rebuilding `/remux/{new_token}` with `?start=` and NO double-seek)!
                    let uses_native_video = store.player_backend_name.get_untracked() != "libmpv";
                    let keep_explicit_compat = uses_native_video
                        && store.player_user_compat_remux.get_untracked()
                        && core_player::LocalMediaProxy::has_ffmpeg();
                    let remux_preseek_secs = (live_pos_ms >= 2_000).then_some(live_pos_ms / 1000);
                    let (final_proxy_url, prepare_resume_ms, remux_preseeked, notice_target_ms) =
                        if keep_explicit_compat
                            && let Some(remux_u) = core_player::LocalMediaProxy::remux_url_for(
                                &proxied,
                                remux_preseek_secs,
                            )
                        {
                            store.player_compat_remux.set(true);
                            store.player_fallback_attempted.set(true);
                            if let Some(ss) = remux_preseek_secs {
                                (remux_u, 0, true, ss * 1000)
                            } else {
                                (remux_u, live_pos_ms, false, live_pos_ms)
                            }
                        } else {
                            store.player_compat_remux.set(false);
                            store.player_fallback_attempted.set(false);
                            (proxied, live_pos_ms, false, live_pos_ms)
                        };

                    let lifecycle_paused = store.ios_paused_by_lifecycle.get_untracked();
                    store.prepare_for_new_stream(
                        &url,
                        &final_proxy_url,
                        prepare_resume_ms,
                        live_paused && !lifecycle_paused,
                    );
                    store.ios_paused_by_lifecycle.set(lifecycle_paused);
                    store.player_stream_url.set(url);
                    store.player_proxy_url.set(final_proxy_url);
                    store.player_stream_headers.set(headers);
                    store.retry_pending_subtitle_after_renewal();
                    store.publish_renewal_transport(&receipt);
                    store.player_error_message.set(None);

                    // R9-HIG-09: Native `<video>` waits through `AwaitingLoad -> AwaitingPosition`
                    // before confirming "已续播"; `libmpv` already loaded synchronously in `load_vod`!
                    if live_paused {
                        store.player_pending_renewal_notice.set(None);
                        store.player_state.set(PlayerState::Paused);
                        store.player_notice.set(format!(
                            "播放票据已更新（已保持暂停于 {}）",
                            format_duration_ms(live_pos_ms)
                        ));
                    } else if uses_native_video {
                        store
                            .player_pending_renewal_notice
                            .set(Some(PendingRenewalNotice {
                                stream_gen: new_stream_gen,
                                target_pos_ms: notice_target_ms,
                                stage: RenewalNoticeStage::AwaitingLoad,
                                remux_preseeked,
                            }));
                        store.player_state.set(PlayerState::Buffering);
                        store
                            .player_notice
                            .set("播放票据已更新，正在加载...".to_string());
                    } else {
                        store.player_pending_renewal_notice.set(None);
                        store.player_notice.set(format!(
                            "已续签播放票据并续播 {}",
                            format_duration_ms(live_pos_ms)
                        ));
                    }
                    if let Some(error) = &receipt.backend_error {
                        store.player_pending_renewal_notice.set(None);
                        store.publish_renewal_transport(&receipt);
                        store.log_error("player", &format!("续签播放控制失败：{error}"));
                        store
                            .player_notice
                            .set("续签成功，但播放控制失败，请重试".into());
                        store.show_toast("播放控制失败，请重试");
                    }
                    store.refresh_library();
                }
            }
        });
        true
    }

    /// User-triggered toggle between native hardware direct stream and FFmpeg compatibility remux.
    pub fn toggle_compat_remux(&self) {
        self.set_compat_remux_mode(!self.player_compat_remux.get_untracked());
    }

    /// Explicitly selects either native hardware direct playback (`false`) or FFmpeg live-remux (`true`).
    pub fn set_compat_remux_mode(&self, enable_compat: bool) {
        if !enable_compat {
            self.player_user_compat_remux.set(false);
            if !self.player_compat_remux.get_untracked() {
                self.show_toast("当前已是原生硬解直通模式");
                return;
            }
            let raw = self.player_stream_url.get_untracked();
            if !raw.trim().is_empty() && self.rt().media_proxy.is_some() {
                let direct = if raw.starts_with("file://") || raw.starts_with('/') {
                    raw.clone()
                } else {
                    // R8-HIG-04: Preserve pinned paired-bridge authority when switching back to native!
                    let pinned_auth = self
                        .active_vod_play_target
                        .get_untracked()
                        .and_then(|t| t.pinned_bridge_authority)
                        .or_else(|| core_spider::paired_bridge_proxy_authority_for_url(&raw));
                    self.rt().proxy_stream_url_with_pin(
                        &raw,
                        self.player_stream_headers.get_untracked(),
                        self.player_is_live.get_untracked(),
                        pinned_auth,
                    )
                };
                self.player_compat_remux.set(false);
                self.player_fallback_attempted.set(false);
                self.player_pending_renewal_notice.set(None);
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
        self.active_subtitle_line_with_progress()
            .map(|(line, _)| line)
    }

    /// HIG-25 + R4-HIG-06: Returns `(joined_text, progress_0_to_1)` across the active cue span so
    /// multi-line cues exceeding compact stage/TV heights paginate over time instead of truncating.
    pub fn active_subtitle_line_with_progress(&self) -> Option<(String, f32)> {
        let pos = self.player_position_ms.get();
        let offset = self.subtitle_style.with(|s| s.offset_ms);
        self.player_subtitle_cues
            .with(|cues| core_player::active_subtitle_cue_with_offset(cues, pos, offset))
    }

    /// R5-HIG-07: Returns every currently active cue with unblocked visibility-window rescaling
    /// so brief saturating cues NEVER starve a following longer cue's Page 1!
    pub fn active_subtitle_cues(&self) -> Vec<core_player::ActiveSubtitleCue> {
        let pos = self.player_position_ms.get();
        let offset = self.subtitle_style.with(|s| s.offset_ms);
        self.player_subtitle_cues.with(|cues| {
            core_player::active_subtitle_cues_with_unblocked_window(cues, pos, offset, 1)
        })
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
                    let map = rt_bg.kv_save_seqs.lock().unwrap_or_else(|e| e.into_inner());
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

    fn begin_subtitle_selection(&self) -> u64 {
        self.pending_subtitle.set(None);
        if let Some(handle) = self.subtitle_resolve.get_untracked() {
            handle.abort();
            self.subtitle_resolve.set(None);
        }
        let seq = self.subtitle_selection_seq.get_untracked().wrapping_add(1);
        self.subtitle_selection_seq.set(seq);
        seq
    }

    fn accepts_online_subtitle(&self, generation: u64, selection: u64, search: u64) -> bool {
        self.rt().current_stream_gen() == generation
            && self.subtitle_selection_seq.get_untracked() == selection
            && self.online_sub_req_seq.get_untracked() == search
    }

    /// Invalidates all in-flight subtitle fetches, online subtitle searches, and online subtitle
    /// resolutions on every stream change so late responses can never apply to the next episode (H12).
    fn invalidate_stream_subtitles_and_search(&self, next_title: Option<&str>) {
        self.begin_subtitle_selection();
        self.online_sub_req_seq.update(|s| *s = s.wrapping_add(1));
        self.strict_subtitle_urls.set(Default::default());
        self.player_active_subtitle_index.set(None);
        self.player_subtitle_cues.set(Vec::new());
        self.online_subtitle_loading.set(false);
        self.online_subtitle_results.set(Vec::new());
        self.online_subtitle_error.set(None);
        self.subtitle_url_input.set(String::new());
        if let Some(title) = next_title {
            self.online_subtitle_query
                .set(core_player::clean_subtitle_search_query(title, None));
        }
    }

    /// Updates persisted subtitle visual styling (font family, bold, color, edge, bg opacity, position, offset).
    pub fn set_subtitle_style(&self, style: core_model::SubtitleStyleConfig) {
        self.subtitle_style.set(style);
        if let Ok(json) = core_storage::encode_subtitle_style(&style) {
            self.persist_kv_serialized(core_storage::KV_SUBTITLE_STYLE, json);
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
        if let Some(task) = self.subtitle_resolve.get_untracked() {
            task.abort();
            self.subtitle_resolve.set(None);
        }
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
                    store.record_subtitle_failure("字幕搜索失败");
                    store
                        .online_subtitle_error
                        .set(Some(Self::humanize_error_message(&format!(
                            "字幕搜索失败：{err}"
                        ))));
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
    /// Guarded by both `subtitle_selection_seq` and `stream_gen` so late responses after an episode
    /// or source change can never apply to the next stream (H12).
    pub fn apply_online_subtitle(&self, item: core_model::OnlineSubtitleResult) {
        let store = *self;
        let Some(stream_gen) = self.displayed_stream_gen() else {
            return;
        };
        let apply_seq = self.begin_subtitle_selection();
        let search_seq = self.online_sub_req_seq.get_untracked();
        self.player_notice
            .set(format!("正在下载在线字幕：{}...", item.title));
        let label = format!("[{}] {}", item.language, item.title);
        let format = item.format.clone();
        let lang = item.language.clone();
        let (tx, rx) = oneshot::channel();
        let task = tokio_rt().spawn(async move {
            let res = core_player::resolve_online_subtitle_url(&item)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        self.subtitle_resolve.set(Some(task.abort_handle()));
        self.spawn_app(async move {
            match rx.await {
                Ok(Ok(direct_url)) => {
                    if !store.accepts_online_subtitle(stream_gen, apply_seq, search_seq) {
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
                    if store.accepts_online_subtitle(stream_gen, apply_seq, search_seq) {
                        store.record_subtitle_failure("在线字幕解析失败");
                        store.show_toast(Self::humanize_error_message(&format!(
                            "在线字幕解析失败：{err}"
                        )));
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
                    store.show_toast(Self::humanize_error_message(&format!(
                        "弹幕加载失败：{err}"
                    )));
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
        if let Ok(json) = core_storage::encode_danmaku_settings(&settings) {
            self.persist_kv_serialized(core_storage::KV_DANMAKU_SETTINGS, json);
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
            let elapsed_ms =
                (anchor_at.elapsed().as_millis().min(320) as f64 * rate).round() as u64;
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

    /// Persists whether iOS should continue audio when the app is backgrounded.
    pub fn set_background_playback_enabled(&self, enabled: bool) {
        self.background_playback_enabled.set(enabled);
        self.persist_kv_serialized(
            KV_PLAYER_BACKGROUND_PLAYBACK,
            if enabled { "true" } else { "false" }.to_string(),
        );
        self.show_toast(if enabled {
            "已开启后台听剧"
        } else {
            "已关闭后台听剧"
        });
    }

    /// Native controls are meaningful on iOS/iPadOS and remain available in headless tests so
    /// the view tree can exercise the same reactive controls contract without an AVPlayer host.
    pub fn supports_ios_native_controls(&self) -> bool {
        cfg!(target_os = "ios")
            || matches!(nsh_core::element::try_os(), Some(Os::Ios))
            || self.is_headless_runtime.get_untracked()
    }

    // AVKit owns the play button. A moving clock confirms play, while only
    // an active, non-buffering scene may infer pause from missed 250ms ticks.
    fn sync_native_intent(&self, paused: bool) {
        if self.transport_terminal() {
            return;
        }
        self.ios_paused_from_unknown.set(false);
        self.invalidate_physical_pause();
        self.record_explicit_pause(paused);
        self.player_state.set(if paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        });
        self.send_lifecycle_pause_command(paused);
    }

    fn native_interval_ms(&self) -> f64 {
        let rate = self
            .mobile_hold_rate
            .get_untracked()
            .unwrap_or_else(|| self.player_rate.get_untracked())
            .clamp(0.25, 4.0) as f64;
        250.0 / rate
    }

    fn native_motion_bounds_ms(&self) -> (u64, u64) {
        let nominal = self.native_interval_ms();
        let min = (nominal * 0.45).clamp(40.0, 120.0) as u64;
        let max = (nominal * 4.5).clamp(900.0, 2200.0) as u64;
        (min, max)
    }

    fn native_reconcile_window_ms(&self) -> u64 {
        (self.native_interval_ms() * 3.8).clamp(900.0, 1900.0) as u64
    }

    fn cancel_native_reconciliation(&self) {
        self.probe_waiting_pending.set(false);
        self.ios_progress_epoch
            .update(|epoch| *epoch = epoch.wrapping_add(1));
        self.native_exit_reconciling.set(false);
        self.native_exit_confirmed.set(false);
        self.native_exit_check_paused.set(false);
        self.native_clock_sample.set(None);
        self.native_motion_count.set(0);
    }

    // NSH 0.11 exposes AVKit time samples but no play/pause callback. A seek also
    // emits a sample while paused, so a single jump never changes intent.
    fn observe_native_motion(&self, position: u64, now: std::time::Instant) {
        if self.transport_terminal()
            || !(self.ios_native_pip_controls.get_untracked()
                || self.native_exit_reconciling.get_untracked()
                || self.probe_waiting_pending.get_untracked())
            || self.ios_paused_by_lifecycle.get_untracked()
            || self.ios_native_buffering.get_untracked()
            || self.player_stream_switching.get_untracked()
            || !self.native_video_ready.get_untracked()
        {
            return;
        }
        if self.probe_waiting_pending.get_untracked()
            && position > self.player_position_ms.get_untracked()
            && self.native_control_status() == NativePlaybackControlStatus::Playing
        {
            self.finish_probe_wait();
            return;
        }
        let moving = self
            .native_clock_sample
            .get_untracked()
            .is_some_and(|(time, last)| {
                let elapsed = now.saturating_duration_since(time).as_millis() as u64;
                let delta = position.saturating_sub(last);
                let (min_ms, max_ms) = self.native_motion_bounds_ms();
                (min_ms..=max_ms).contains(&elapsed)
                    && (elapsed * 15..=elapsed * 450).contains(&delta.saturating_mul(100))
            });
        self.native_clock_sample.set(Some((now, position)));
        if !moving {
            self.native_motion_count.set(0);
            return;
        }
        let count = self.native_motion_count.get_untracked().saturating_add(1);
        self.native_motion_count.set(count);
        if self.probe_waiting_pending.get_untracked() {
            if count >= 2 {
                self.finish_probe_wait();
            }
            return;
        }
        if self.native_exit_reconciling.get_untracked() {
            if count >= 2 {
                if self.native_exit_check_paused.get_untracked()
                    && (self.player_user_paused.get_untracked()
                        || self.player_state.get_untracked() == PlayerState::Paused)
                {
                    self.sync_native_intent(false);
                }
                self.cancel_native_reconciliation();
            }
            return;
        }
        if count >= 2
            && (self.player_user_paused.get_untracked()
                || self.player_state.get_untracked() == PlayerState::Paused)
        {
            self.sync_native_intent(false);
        }
        self.arm_native_pause_check();
    }

    fn native_pause_candidate(&self) -> bool {
        (self.ios_native_pip_controls.get_untracked()
            || self.native_exit_reconciling.get_untracked())
            && !self.player_stream_switching.get_untracked()
            && self.ios_scene_active.get_untracked()
            && self.native_video_ready.get_untracked()
            && !self.ios_native_buffering.get_untracked()
            && !self.ios_paused_by_lifecycle.get_untracked()
            && matches!(self.player_state.get_untracked(), PlayerState::Playing)
            && matches!(self.route.get_untracked(), Route::Player | Route::Live)
    }

    fn sync_control_status(&self, status: NativePlaybackControlStatus) -> bool {
        use NativePlaybackControlStatus::*;
        if self.transport_terminal() {
            self.cancel_native_reconciliation();
            return true;
        }
        if status == Unknown {
            return false;
        }
        self.cancel_native_reconciliation();
        self.native_exit_confirmed
            .set(!self.ios_native_pip_controls.get_untracked());
        self.sync_native_intent(status == Paused);
        // Waiting sampled by the probe may occur entirely between two host
        // samples. Never turn it into a permanent host Buffer(true).
        if status == Waiting || (status == Playing && self.ios_native_buffering.get_untracked()) {
            self.player_state.set(PlayerState::Buffering);
        }
        if status == Waiting {
            self.probe_waiting_pending.set(true);
            let generation = self.current_bound_stream_gen();
            let epoch = self.ios_progress_epoch.get_untracked();
            let store = *self;
            self.root_owner.run(move || {
                set_timeout(Duration::from_millis(300), move || {
                    if store.probe_waiting_pending.get_untracked()
                        && store.ios_progress_epoch.get_untracked() == epoch
                        && store.current_bound_stream_gen() == generation
                        && !store.player_stream_switching.get_untracked()
                        && store.native_control_status() == Playing
                    {
                        store.finish_probe_wait();
                    }
                })
            });
        }
        true
    }

    fn finish_probe_wait(&self) {
        self.probe_waiting_pending.set(false);
        if self.player_state.get_untracked() == PlayerState::Buffering
            && !self.ios_native_buffering.get_untracked()
            && !self.playback_paused()
        {
            self.reset_buffering_indicator();
            self.player_state.set(PlayerState::Playing);
        }
    }

    fn arm_native_pause_check(&self) {
        let epoch = self.ios_progress_epoch.get_untracked().wrapping_add(1);
        self.ios_progress_epoch.set(epoch);
        let checking_resume = self.native_exit_reconciling.get_untracked()
            && self.native_exit_check_paused.get_untracked();
        // Neither direction gets a timeout while opening, buffering or blocked
        // by a cross-stream switch. Load/Buffer(false)/guard drop restart it.
        if !self.native_video_ready.get_untracked()
            || self.ios_native_buffering.get_untracked()
            || self.player_stream_switching.get_untracked()
            || !self.ios_scene_active.get_untracked()
            || (!checking_resume && !self.native_pause_candidate())
        {
            return;
        }
        let store = *self;
        let Some(generation) = self.current_bound_stream_gen() else {
            return;
        };
        let timeout = self.native_reconcile_window_ms();
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(timeout), move || {
                if store.ios_progress_epoch.get_untracked() != epoch
                    || store.current_bound_stream_gen() != Some(generation)
                    || store.player_stream_switching.get_untracked()
                {
                    return;
                }
                if checking_resume || store.native_pause_candidate() {
                    if store.sync_control_status(store.native_control_status()) {
                        return;
                    }
                    store.cancel_native_reconciliation();
                    if !checking_resume {
                        store.sync_native_intent(true);
                    }
                }
            });
        });
    }

    pub fn set_ios_native_pip_controls(&self, enabled: bool) {
        if enabled && !self.supports_ios_native_controls() {
            return;
        }
        self.mobile_player_drawer_open.set(false);
        self.mobile_player_tune_open.set(false);
        self.mobile_live_drawer_open.set(false);
        self.mobile_screen_locked.set(false);
        if enabled == self.ios_native_pip_controls.get_untracked() {
            return;
        }
        if enabled {
            self.cancel_native_reconciliation();
            self.ios_native_pip_controls.set(true);
            // AVKit now owns transport. A pending pre-entry pause cannot be
            // distinguished from a newer Play on the first progress callback.
            self.invalidate_physical_pause();
            self.arm_native_pause_check();
        } else {
            if self.transport_terminal() {
                self.ios_native_pip_controls.set(false);
                self.cancel_native_reconciliation();
                return;
            }
            // Query before the controls change detaches AVPlayerViewController.
            let status = self.native_control_status();
            let was_paused = self.player_user_paused.get_untracked()
                || self.player_state.get_untracked() == PlayerState::Paused;
            self.ios_native_pip_controls.set(false);
            if !self.sync_control_status(status) {
                self.native_exit_reconciling.set(true);
                self.native_exit_check_paused.set(was_paused);
                self.arm_native_pause_check();
            }
        }
        if !enabled && self.route.get_untracked() == Route::Player {
            self.flash_mobile_player_hud(true);
        }
    }

    fn reset_ios_native_pip_controls(&self) {
        self.ios_native_buffering.set(false);
        self.cancel_native_reconciliation();
        self.ios_native_pip_controls.set(false);
        self.ios_paused_by_lifecycle.set(false);
        self.ios_paused_from_unknown.set(false);
    }

    /// Adds a remote subtitle without reloading the active stream.
    pub fn add_external_subtitle_url(&self, raw_url: String) {
        let Some(track) = external_subtitle_track(&raw_url) else {
            self.show_toast("字幕链接无效，请输入 http:// 或 https:// 地址");
            return;
        };
        if self.displayed_stream_gen().is_none() {
            self.show_toast("请等待当前影片加载完成");
            return;
        }
        self.strict_subtitle_urls.update(|urls| {
            urls.insert(track.url.clone());
        });
        let idx = self.player_subtitles.with_untracked(Vec::len);
        self.player_subtitles.update(|list| list.push(track));
        self.subtitle_url_input.set(String::new());
        self.select_subtitle_track(Some(idx));
        self.show_toast("已添加字幕链接，正在加载");
    }

    fn finish_stream_switch(&self, id: u64) {
        let rt = self.rt();
        let (finished, empty, has_cross) = {
            let mut switches = rt.switches();
            let Some(index) = switches.iter().position(|s| s.id == id) else {
                return;
            };
            let entry = switches.remove(index);
            (
                entry.kind,
                switches.is_empty(),
                switches
                    .iter()
                    .any(|s| !matches!(s.kind, SwitchKind::Renewal { .. })),
            )
        };
        if empty {
            self.player_stream_switching.set(false);
        }
        if !has_cross && !matches!(finished, SwitchKind::Renewal { .. }) {
            if self.transport_terminal() {
                self.pending_cross_switch_user_intent.set(None);
            } else {
                self.enforce_switch_pause();
            }
        }
        if !empty {
            return;
        }
        if self.pending_native_end.get_untracked() {
            self.pending_native_end.set(false);
            self.on_native_video_end();
        }
        if self.ios_native_pip_controls.get_untracked()
            || self.native_exit_reconciling.get_untracked()
        {
            self.arm_native_pause_check();
        }
    }

    #[cfg(test)]
    fn begin_stream_switch(&self) -> StreamSwitchGuard {
        self.begin_switch(SwitchKind::Live)
    }

    fn begin_live_switch(&self) -> StreamSwitchGuard {
        let rt = self.rt();
        rt.bump_vod_exit_gen();
        if let Some(old) = rt.committed_vod()
            && old.generation == rt.current_stream_gen()
            && old.generation != self.player_ui_stream_gen.get_untracked()
        {
            self.pause_vod_generation(old.generation);
        }
        self.pending_quick_play.set(None);
        self.pending_quick_play_seq.set(None);
        self.pending_auto_next.set(None);
        self.auto_next_requested.set(false);
        self.play_req_seq.update(|v| *v = v.wrapping_add(1));
        self.begin_switch(SwitchKind::Live)
    }

    fn begin_switch(&self, kind: SwitchKind) -> StreamSwitchGuard {
        let rt = self.rt();
        let seq = self.switch_seq.get_untracked().wrapping_add(1);
        let request = match kind {
            SwitchKind::CrossStream { play_seq } => Some(play_seq),
            SwitchKind::Live => Some(self.play_req_seq.get_untracked()),
            SwitchKind::Renewal { .. } => None,
        };
        let first_cross = {
            // Same mutex as worker admission, no signal access from Tokio and
            // no I/O while locked. Superseded pre-admission guards may now drop late.
            let mut switches = rt.switches();
            let first = !matches!(kind, SwitchKind::Renewal { .. })
                && switches
                    .iter()
                    .all(|s| matches!(s.kind, SwitchKind::Renewal { .. }));
            if let Some(play_seq) = request {
                rt.play_seq
                    .store(play_seq, std::sync::atomic::Ordering::Release);
                switches
                    .retain(|s| s.admitted || !matches!(s.kind, SwitchKind::CrossStream { .. }));
            }
            switches.push(SwitchEntry {
                id: seq,
                kind,
                admitted: false,
                stop_intent: None,
            });
            first
        };
        if first_cross {
            let preserve = self.player_ui_stream_gen.get_untracked() != 0
                && !self.transport_terminal()
                && self.player_user_paused.get_untracked();
            let rt = self.rt();
            if preserve != rt.latest_user_paused() {
                rt.record_user_pause_intent(preserve);
            }
            rt.output_suspended.store(
                self.background_requires_pause() || self.ios_paused_from_unknown.get_untracked(),
                std::sync::atomic::Ordering::Release,
            );
            self.pending_cross_switch_user_intent
                .set(preserve.then(|| (rt.current_pause_intent_seq(), true)));
        }
        self.switch_seq.set(seq);
        self.player_stream_switching.set(true);
        // A cross-stream candidate must never let the old stream's silent
        // interval decide that the user paused AVKit. Re-arm it only after the
        // guard resolves and the displayed stream is known.
        self.ios_progress_epoch.update(|v| *v = v.wrapping_add(1));
        self.player_audio_tracks.set(Vec::new());
        self.audio_tracks_stream_gen.set(0);
        StreamSwitchGuard {
            id: seq,
            store: *self,
            edit_ver: self.skip_marker_edit_ver.get_untracked(),
        }
    }

    fn publish_vod_identity(&self, generation: u64, site: &str, id: &str) -> bool {
        let rt = self.rt();
        if generation != rt.current_stream_gen()
            || rt
                .committed_vod()
                .is_some_and(|v| v.generation == generation && (v.site != site || v.vod != id))
        {
            return false;
        }
        self.invalidate_physical_pause();
        // Once a committed VOD is visible, any EOF-derived auto-next marker has
        // been consumed, including an admitted transaction whose play_seq was
        // superseded by a failed candidate while its first write was pending.
        self.pending_auto_next.set(None);
        self.auto_next_requested.set(false);
        self.player_ui_series_key
            .set(Some((site.to_owned(), id.to_owned())));
        self.player_ui_stream_gen.set(generation);
        true
    }

    fn can_edit_markers(&self) -> bool {
        !self.player_is_live.get_untracked()
            && !self.player_stream_switching.get_untracked()
            && self.player_ui_series_key.get_untracked().is_some()
            && self.player_ui_stream_gen.get_untracked() == self.rt().current_stream_gen()
    }

    pub fn set_intro_skip_current(&self) {
        if !self.can_edit_markers() {
            return;
        }
        let value = self.player_position_ms.get_untracked();
        let duration = self.player_duration_ms.get_untracked();
        if duration == 0
            || value == 0
            || (duration > 0
                && value >= duration.saturating_sub(self.player_outro_skip_ms.get_untracked()))
        {
            self.show_toast("请在正片开始处设置片头，避免与片尾重叠");
            return;
        }
        self.player_intro_skip_ms.set(value);
        self.player_intro_skip_applied.set(true);
        self.persist_current_skip_markers();
        self.show_toast(format!("片头已设为 {}", format_duration_ms(value)));
    }

    pub fn set_outro_skip_current(&self) {
        if !self.can_edit_markers() {
            return;
        }
        let position = self.player_position_ms.get_untracked();
        let duration = self.player_duration_ms.get_untracked();
        if position <= self.player_intro_skip_ms.get_untracked() || duration <= position {
            self.show_toast("请在取得时长后定位到片尾开始处");
            return;
        }
        let value = duration - position;
        self.player_outro_skip_ms.set(value);
        // Marking the current frame must not unexpectedly leave this episode.
        self.player_outro_skip_applied.set(true);
        self.persist_current_skip_markers();
        self.show_toast(format!("片尾已设为 {}", format_duration_ms(value)));
    }

    pub fn clear_intro_outro_skip(&self) {
        if !self.can_edit_markers() {
            return;
        }
        self.player_intro_skip_ms.set(0);
        self.player_outro_skip_ms.set(0);
        self.player_intro_skip_applied.set(false);
        self.player_outro_skip_applied.set(false);
        self.persist_current_skip_markers();
        self.show_toast("已清除片头片尾标记");
    }

    // The playback FIFO serializes edits with pause/seek/exit and the barrier
    // before the next episode's KV read, including rapid set -> clear -> next.
    fn persist_current_skip_markers(&self) {
        let Some(expected) = self.player_ui_series_key.get_untracked() else {
            return;
        };
        let generation = self.player_ui_stream_gen.get_untracked();
        let version = self.skip_marker_edit_ver.get_untracked().wrapping_add(1);
        self.skip_marker_edit_ver.set(version);
        let rt = self.rt();
        let (reply, result) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::ProgressTick {
            series: self.player_ui_series_key.get_untracked(),
            stream_gen: generation,
            update: ProgressUpdate::Markers(
                expected,
                self.player_intro_skip_ms.get_untracked(),
                self.player_outro_skip_ms.get_untracked(),
                version,
                reply,
            ),
        });
        let store = *self;
        self.spawn_app(async move {
            if result.await != Ok(true)
                && store.skip_marker_edit_ver.get_untracked() == version
                && store.player_ui_stream_gen.get_untracked() == generation
            {
                store.show_toast("片头片尾标记未能完整保存，请重试");
            }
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

    /// HIG-26: Classifies genuine Phone hardware idiom via `nsh_core::element::idiom()`
    /// (UIKit `UIDevice.userInterfaceIdiom` on iOS/iPadOS) so a narrow `390×780` iPad Split View
    /// reports `Idiom::Pad` and NEVER triggers a portrait-only orientation lock on exit.
    pub fn is_compact_phone_idiom(w: f32, h: f32) -> bool {
        if let Some(os) = nsh_core::element::try_os() {
            match nsh_core::element::idiom() {
                nsh_core::platform::Idiom::Pad
                | nsh_core::platform::Idiom::Mac
                | nsh_core::platform::Idiom::Desktop
                | nsh_core::platform::Idiom::Tv
                | nsh_core::platform::Idiom::Terminal => false,
                nsh_core::platform::Idiom::Phone => {
                    matches!(
                        os,
                        nsh_core::platform::Os::Ios | nsh_core::platform::Os::Android
                    ) && w.min(h) < 460.0
                }
            }
        } else {
            w.min(h) < 460.0
        }
    }

    /// Enters or exits mobile fullscreen landscape.
    /// - Entering selects a deterministic initial side (`1` = `LandscapeLeft`, H11) so the very
    ///   first tap on 「翻转」 always turns 180° to the opposite side (`2` = `LandscapeRight`).
    /// - Exiting resets lock state and pulses an explicit iOS Portrait + visible status bar guard
    ///   (`mobile_portrait_restore_active`, H10) mounted at the shell root so iOS cleanly restores
    ///   Portrait + visible status bar even across rapid exit->enter->exit or layout switches.
    pub fn set_mobile_landscape(&self, landscape: bool) {
        if !landscape {
            self.ios_native_pip_controls.set(false);
        }
        let was_landscape = self.mobile_landscape.get_untracked();
        if landscape {
            // H10: Keep `mobile_portrait_restore_seq` strictly monotonic (never reset to 0!)
            self.mobile_portrait_restore_active.set(false);
            if !was_landscape {
                let w = self.desktop_window_width.get_untracked();
                let h = self.window_height.get_untracked();
                // HIG-26: Record pre-fullscreen window orientation & real OS device idiom on ENTRY
                // (iPad Split View 390×780 reports Idiom::Pad and stays tablet-class!).
                self.mobile_pre_landscape_was_wide.set(w > h);
                self.mobile_pre_landscape_is_compact_phone
                    .set(Self::is_compact_phone_idiom(w, h));
            }
            if !was_landscape || self.mobile_landscape_side.get_untracked() == 0 {
                self.mobile_landscape_side.set(1);
            }
            self.mobile_landscape.set(true);
        } else {
            let started_wide = self.mobile_pre_landscape_was_wide.get_untracked();
            let started_compact_phone = self.mobile_pre_landscape_is_compact_phone.get_untracked();
            let w = self.desktop_window_width.get_untracked();
            let h = self.window_height.get_untracked();
            let is_tablet = !started_compact_phone || !Self::is_compact_phone_idiom(w, h);
            self.mobile_pre_landscape_was_wide.set(false);
            self.mobile_landscape_side.set(0);
            self.mobile_screen_locked.set(false);
            self.mobile_landscape.set(false);
            let is_ios = cfg!(target_os = "ios")
                || matches!(
                    nsh_core::element::try_os(),
                    Some(nsh_core::platform::Os::Ios)
                );
            if was_landscape && is_ios {
                // HIG-26: Only request transient Portrait restore on compact portrait phones
                // (cleared immediately in `mobile/mod.rs` `on_layout` once `h > w` is observed,
                // with 450ms safety fallback); tablets & split-views restore full orientation set!
                let portrait_only = !started_wide && !is_tablet;
                self.mobile_restore_portrait_only.set(portrait_only);
                let token = self
                    .mobile_portrait_restore_seq
                    .get_untracked()
                    .wrapping_add(1)
                    .max(1);
                self.mobile_portrait_restore_seq.set(token);
                self.mobile_portrait_restore_active.set(true);
                let store = *self;
                let settle_ms = if portrait_only { 450 } else { 180 };
                self.root_owner.run(move || {
                    set_timeout(Duration::from_millis(settle_ms), move || {
                        if store.mobile_portrait_restore_seq.get_untracked() == token {
                            store.mobile_portrait_restore_active.set(false);
                        }
                    });
                });
            } else {
                self.mobile_restore_portrait_only.set(false);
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

    fn retry_pending_subtitle_after_renewal(&self) {
        let Some((idx, url)) = self.pending_subtitle.get_untracked() else {
            return;
        };
        if self.player_active_subtitle_index.get_untracked() == Some(idx)
            && self.player_subtitle_cues.with_untracked(Vec::is_empty)
            && self
                .player_subtitles
                .with_untracked(|tracks| tracks.get(idx).is_some_and(|track| track.url == url))
        {
            // Re-enter the same selection path so signed query strings and strict TLS
            // survive renewal, while a late result for the old generation is discarded.
            self.select_subtitle_track(Some(idx));
        }
    }

    /// Switches or disables the active external subtitle track and parses SRT/VTT/ASS cues asynchronously.
    pub fn select_subtitle_track(&self, index: Option<usize>) {
        let req_seq = self.begin_subtitle_selection();
        let generation = self.player_ui_stream_gen.get_untracked();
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
        self.pending_subtitle.set(Some((idx, track.url.clone())));
        self.player_subtitle_cues.set(Vec::new());
        let strict_tls = self
            .strict_subtitle_urls
            .with_untracked(|urls| urls.contains(&track.url));
        let stream_origin = self.player_stream_url.get_untracked();
        let headers = self.player_stream_headers.get_untracked();
        let store = *self;
        self.spawn_app(async move {
            let url = track.url.clone();
            let name = track.name.clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio_rt().spawn(async move {
                let res = if strict_tls {
                    core_player::fetch_subtitle_text_strict_tls(&url).await
                } else {
                    core_player::fetch_subtitle_text_with_origin(
                        &url,
                        &headers,
                        Some(&stream_origin),
                    )
                    .await
                }
                .map(|raw| core_player::parse_subtitle_cues(&raw));
                let _ = tx.send(res);
            });
            match rx.await {
                Ok(Ok(cues)) => {
                    if store.subtitle_selection_seq.get_untracked() != req_seq
                        || store.rt().current_stream_gen() != generation
                    {
                        return;
                    }
                    store.pending_subtitle.set(None);
                    let count = cues.len();
                    store.player_subtitle_cues.set(cues);
                    store
                        .player_notice
                        .set(format!("已启用字幕：{name}（{count} 条）"));
                }
                Ok(Err(err)) => {
                    if store.subtitle_selection_seq.get_untracked() != req_seq
                        || store.rt().current_stream_gen() != generation
                    {
                        return;
                    }
                    store.pending_subtitle.set(None);
                    store.player_subtitle_cues.set(Vec::new());
                    store.record_subtitle_failure("字幕加载失败");
                    store.show_toast(Self::humanize_error_message(&format!(
                        "字幕加载失败：{err}"
                    )));
                }
                Err(_) => {}
            }
        });
    }

    /// Opens the native file picker to import a local `.srt` / `.ass` / `.ssa` / `.vtt` subtitle file.
    pub fn pick_local_subtitle_file(&self) {
        let Some(generation) = self.displayed_stream_gen() else {
            return;
        };
        let selection = self.begin_subtitle_selection();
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
            if store.subtitle_selection_seq.get_untracked() != selection
                || store.rt().current_stream_gen() != generation
            {
                return;
            }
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
        if self.control_generation().is_none() {
            return;
        }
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

    pub fn select_audio_track(&self, stream_gen: u64, expected: core_player::AudioTrackOption) {
        let rt = self.rt();
        if stream_gen != rt.current_stream_gen()
            || self.player_stream_switching.get_untracked()
            || self.audio_tracks_stream_gen.get_untracked() != stream_gen
            || !self
                .player_audio_tracks
                .with_untracked(|tracks| tracks.iter().any(|t| matches_audio_track(t, &expected)))
        {
            return;
        }
        let (reply, result) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::SelectAudio {
            stream_gen,
            expected: expected.clone(),
            reply,
        });
        let store = *self;
        self.spawn_app(async move {
            let applied = result.await;
            if rt.current_stream_gen() != stream_gen
                || store.audio_tracks_stream_gen.get_untracked() != stream_gen
                || store.player_stream_switching.get_untracked()
            {
                return;
            }
            if let Ok(tracks) = applied {
                let selected = tracks
                    .iter()
                    .any(|t| t.selected && matches_audio_track(t, &expected));
                store.player_audio_tracks.set(tracks);
                if selected {
                    store.show_toast("已切换音轨");
                    return;
                }
            }
            store.show_toast("音轨切换失败，请检查片源");
        });
    }

    /// Keep controls outside the progress FIFO tied to the same published item too.
    /// A delayed worker or UI continuation may run after a different item was loaded.
    fn update_displayed_player<T: Send + 'static>(
        &self,
        apply: impl FnOnce(&mut PlayerController<DesktopPlayerBackend>) -> T + Send + 'static,
        publish: impl FnOnce(Self, T) + 'static,
    ) {
        let Some(generation) = self.displayed_stream_gen() else {
            return;
        };
        let series = self.player_ui_series_key.get_untracked();
        let rt = self.rt();
        let store = *self;
        let (tx, rx) = oneshot::channel();
        tokio_rt().spawn(async move {
            let mut ctrl = rt.player.lock().await;
            if rt.current_stream_gen() == generation && matches_session(&series, &ctrl) {
                let _ = tx.send(apply(&mut ctrl));
            }
        });
        self.spawn_app(async move {
            if let Ok(result) = rx.await
                && store.displayed_stream_gen() == Some(generation)
            {
                publish(store, result);
            }
        });
    }

    pub fn set_playback_rate(&self, rate: f32) {
        self.update_displayed_player(
            move |ctrl| ctrl.set_rate(rate).map_err(|e| e.to_string()),
            move |store, result| match result {
                Ok(()) => {
                    store.player_rate.set(rate);
                    store.player_notice.set(format!("倍速已切换为 {rate:.2}x"));
                }
                Err(err) => store.log_error("player", &err),
            },
        );
    }

    pub fn adjust_volume(&self, delta: i16) {
        self.update_displayed_player(
            move |ctrl| ctrl.adjust_volume(delta),
            |store, vol| {
                store.player_volume.set(vol);
                store.player_notice.set(format!("音量：{vol}%"));
            },
        );
    }

    pub fn toggle_mute(&self) {
        self.update_displayed_player(
            |ctrl| {
                let next = !ctrl.is_muted();
                ctrl.set_muted(next);
                next
            },
            |store, next| {
                store.player_muted.set(next);
                store
                    .player_notice
                    .set(if next { "已静音" } else { "已取消静音" }.to_string());
            },
        );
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
        if self.active_vod_play_target.with_untracked(Option::is_some) {
            self.step_vod_episode(delta);
            return;
        }
        if self.route.get_untracked() == Route::Player {
            return;
        }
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

    /// Clears the inline search input draft and site filter cleanly (Apple HIG Search Fields `×`, HIG-29).
    /// Increments `search_req_seq` and stops `searching` so any in-flight aggregate search is immediately discarded!
    pub fn clear_search_input(&self) {
        self.reset_search_state(false);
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
        let f_mut_seq = self.favorites_req_seq.get_untracked().wrapping_add(1);
        self.favorites_req_seq.set(f_mut_seq);
        let store = *self;
        let rt = self.rt();
        let f_limit = self.favorites_page_limit.get_untracked().max(50);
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
                let favorites = rt
                    .storage
                    .list_favorites(f_limit.saturating_add(1), 0)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send((res.map_err(|e| e.to_string()), favorites, f_limit));
            });
            if let Ok((Ok(now_fav), favorites, f_limit)) = rx.await {
                if store.favorites_read_in_flight.get_untracked() < f_mut_seq {
                    store.favorites_read_in_flight.set(0);
                    store.favorites_loading.set(false);
                    store
                        .library_loading
                        .set(store.history_loading.get_untracked());
                }
                if store.favorites_req_seq.get_untracked() == f_mut_seq {
                    store.apply_favorites_snapshot(favorites, f_limit);
                } else {
                    store.refresh_library();
                }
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
            let cancel = _load_guard.cancel.clone();
            let (tx, rx) = oneshot::channel();
            let rt_bg = Arc::clone(&rt);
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
                    match cancel
                        .run(fetch_playlist_with_headers(
                            &src.url,
                            src.ua.as_deref(),
                            &src.headers,
                            Duration::from_secs(10),
                        ))
                        .await
                    {
                        Ok(parsed) if !parsed.groups.is_empty() => {
                            let epg_snap = rt_bg
                                .fetch_epg_snapshot(
                                    src.epg.as_deref(),
                                    &parsed.epg_urls,
                                    is_demo,
                                    &epg_date,
                                    &cancel,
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
                        Err(_) if cancel.is_cancelled() => return,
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
        self.pending_cross_switch_user_intent.set(None);
        self.reset_buffering_indicator();
        self.rt().cancel_channel_lookup();
        self.live_epg_seq.update(|s| *s = s.wrapping_add(1));
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.live_probe_pending.set(false);
        self.live_switching_banner.set(None);
        let rt = self.rt();
        let (next_live_seq, teardown_gen) = rt.invalidate_and_take_live_teardown();
        self.live_req_seq.set(next_live_seq);
        if self.player_is_live.get_untracked() {
            self.player_ui_stream_gen.set(0);
        }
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
                history_limit: 50,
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
        let lookup = rt_epg.begin_channel_lookup();
        self.spawn_app(async move {
            let (etx, erx) = oneshot::channel();
            let rt_bg = Arc::clone(&rt_epg);
            tokio_rt().spawn(async move {
                if let Ok(pair) = lookup
                    .run(async {
                        Ok(rt_bg
                            .query_channel_epg(&ch, is_demo, &epg_date, epg_ts, source_epoch)
                            .await)
                    })
                    .await
                {
                    let _ = etx.send(pair);
                }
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
            let cancel = _load_guard.cancel.clone();
            let (tx, rx) = oneshot::channel();
            let epg_date_bg = epg_date.clone();
            let rt_bg = Arc::clone(&rt);
            tokio_rt().spawn(async move {
                let parsed = match cancel
                    .run(fetch_playlist_with_headers(
                        &source.url,
                        source.ua.as_deref(),
                        &source.headers,
                        Duration::from_secs(10),
                    ))
                    .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };

                let epg_snap = rt_bg
                    .fetch_epg_snapshot(
                        source.epg.as_deref(),
                        &parsed.epg_urls,
                        is_demo,
                        &epg_date_bg,
                        &cancel,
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
        self.invalidate_physical_pause();
        self.rt().switches().clear();
        self.player_stream_switching.set(false);
        self.pending_auto_next.set(None);
        self.pending_quick_play_seq.set(None);
        self.pending_cross_switch_user_intent.set(None);
        self.reset_ios_native_pip_controls();
        if self.player_is_live.get_untracked() {
            return;
        }
        let store = *self;
        let rt = self.rt();
        // R10-HIG-05 Dekker SeqCst fence: Bump `vod_exit_gen` FIRST, THEN read `stream_gen` so
        // any concurrent VOD load either sees the bumped exit gen under `rt.player.lock()` OR its
        // published `stream_gen` is captured right here by `leaving_gen` for `PauseAndFlush`!
        let _ = rt.bump_vod_exit_gen();
        let leaving_gen = rt.current_stream_gen();
        self.player_ui_stream_gen.set(0);
        self.play_req_seq.update(|s| *s = s.wrapping_add(1));
        rt.play_seq.store(
            self.play_req_seq.get_untracked(),
            std::sync::atomic::Ordering::Release,
        );
        self.cancel_stale_jar_qr_requests();
        self.active_vod_play_target.set(None);
        self.player_pending_renewal_notice.set(None);
        self.player_ticket_refresh_in_flight.set(false);
        self.player_user_compat_remux.set(false);
        self.player_user_paused.set(true);
        if matches!(
            self.player_state.get_untracked(),
            PlayerState::Playing | PlayerState::Buffering
        ) {
            self.player_state.set(PlayerState::Paused);
        }
        self.reset_buffering_indicator();
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let h_snap_seq = self.history_req_seq.get_untracked();
        let (tx, rx) = oneshot::channel();
        let _ = rt.playback_cmd_tx.send(PlaybackCommand::PauseAndFlush {
            expected_gen: leaving_gen,
            is_live_leave: false,
            history_limit: h_limit,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((applied, state, pos, history, flush_err, unsaved_snap)) = rx.await {
                store.pending_unsaved_histories.set(unsaved_snap);
                if let Some(ferr) = flush_err {
                    // R6-HIG-08 + R7-HIG-05: Record raw diagnostic in logs and show dedicated
                    // user-facing copy WITHOUT routing `05:21` through colon-prefix error splitting!
                    let log_rt = Arc::clone(&rt);
                    let diag = format!(
                        "退出播放时保存进度（{}）失败：{ferr}",
                        format_duration_ms(pos)
                    );
                    tokio_rt().spawn(async move {
                        let _ = log_rt.logs.record("ERROR", "storage", &diag);
                    });
                    store.last_error_detail.set(Some(ferr));
                    let notice = Self::format_unsaved_progress_notice(pos);
                    store.player_notice.set(notice.clone());
                    store.show_toast(notice);
                }
                if store.history_req_seq.get_untracked() == h_snap_seq {
                    // R4-HIG-07: Advance history version when applying the post-leave flushed snapshot
                    // so a slower `refresh_library` (e.g. triggered by Desktop Mod+4 right before
                    // `leave_player_view`) cannot overwrite newer progress with older pre-pause data!
                    let h_mut = h_snap_seq.wrapping_add(1);
                    store.history_req_seq.set(h_mut);
                    if store.history_read_in_flight.get_untracked() < h_mut {
                        store.history_read_in_flight.set(0);
                        store.history_loading.set(false);
                        store
                            .library_loading
                            .set(store.favorites_loading.get_untracked());
                    }
                    store.apply_history_snapshot(history, h_limit);
                }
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
        self.invalidate_physical_pause();
        self.rt().switches().clear();
        self.player_stream_switching.set(false);
        self.pending_auto_next.set(None);
        self.pending_quick_play_seq.set(None);
        self.pending_cross_switch_user_intent.set(None);
        self.reset_ios_native_pip_controls();
        self.reset_buffering_indicator();
        // Always bump live playback/EPG/probe generations & nav intent (never live_catalog_seq, H08/H07)
        self.rt().cancel_channel_lookup();
        self.live_epg_seq.update(|s| *s = s.wrapping_add(1));
        self.probe_req_seq.update(|s| *s = s.wrapping_add(1));
        self.live_probe_pending.set(false);
        self.live_switching_banner.set(None);
        let rt = self.rt();
        rt.bump_live_nav_intent();
        let (next_live_seq, teardown_gen) = rt.invalidate_and_take_live_teardown();
        self.live_req_seq.set(next_live_seq);
        if self.player_is_live.get_untracked() {
            self.player_ui_stream_gen.set(0);
        }
        self.player_is_live.set(false);
        self.player_pending_renewal_notice.set(None);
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
            history_limit: 50,
            reply: tx,
        });
        self.spawn_app(async move {
            if let Ok((applied, _state, _pos, _history, _flush_err, _unsaved)) = rx.await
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

    /// R10-HIG-02: Restores Desktop mini-player to full window while synchronizing `current_detail`
    /// and play line/episode selection back to the actually playing `ActiveVodPlayTarget` (even if
    /// the user browsed another film B while film A played in mini-player!).
    pub fn restore_mini_player_to_full_window(&self) {
        self.detail_req_seq.update(|seq| *seq = seq.wrapping_add(1));
        self.pending_quick_play.set(None);
        if let Some(quick) = self.pending_quick_play_seq.get_untracked()
            && self.cancel_pending_episode(quick)
        {
            self.pending_quick_play_seq.set(None);
        }
        self.detail_retry_target.set(None);
        self.loading.set(false);
        if let Some(active) = self.active_vod_play_target.get_untracked() {
            let needs_restore = self.current_detail.with(|d| {
                !d.as_ref().is_some_and(|det| {
                    det.summary.site_key == active.site.key && det.summary.vod_id == active.vod_id
                })
            });
            if needs_restore {
                self.current_detail.set(Some(active.detail_snapshot));
            }
            self.selected_play_flag.set(active.play_flag);
            self.active_episode_index.set(active.episode_index);
            self.sync_episode_range_for_active();
        }
        // Navigate FIRST so (route == Player || player_mini_mode) NEVER dips false!
        self.navigate(Route::Player);
        self.player_mini_mode.set(false);
    }

    /// Closes Desktop mini-player overlay, clears active VOD URL so Live never bleeds VOD,
    /// pauses controller, and flushes VOD history.
    pub fn stop_mini_player(&self) {
        self.player_mini_mode.set(false);
        self.active_vod_play_target.set(None);
        self.player_pending_renewal_notice.set(None);
        self.player_ticket_refresh_in_flight.set(false);
        self.player_user_compat_remux.set(false);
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
        // R10-HIG-01: Non-HTTP(S) live streams (`rtsp://`, `rtmp://`, `rtp://`, `udp://`) bypass
        // HTTP proxy and pass directly to `libmpv`; if running on Apple `native-av`, explain cleanly
        // rather than sending a non-HTTP URL into an HTTP proxy to fail with 502!
        if !stream_url.trim().is_empty()
            && !is_http_or_https_url(&stream_url)
            && !stream_url.starts_with("file://")
            && !stream_url.starts_with('/')
            && self.rt().backend_name == "native-av"
            && !self.is_headless_runtime.get_untracked()
        {
            let scheme = stream_url
                .split("://")
                .next()
                .unwrap_or("非HTTP")
                .to_ascii_uppercase();
            let msg =
                format!("当前原生播放器暂不支持 {scheme} 协议直播流，请切换其他线路或使用外部播放");
            self.player_notice.set(msg.clone());
            self.show_toast(msg);
            return;
        }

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

        let guard = self.begin_live_switch();
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut clean_headers = channel.headers.clone();
                clean_headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                let stream = PlayableStream {
                    url: stream_url.clone(),
                    headers: clean_headers.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                };
                let proxied_url = if stream_url.trim().is_empty() {
                    String::new()
                } else {
                    rt.proxy_stream_url_with_pin(&stream_url, clean_headers, true, None)
                };
                let backend_stream = if stream_url.trim().is_empty() {
                    stream
                } else {
                    rt.stream_for_backend(&stream, &proxied_url)
                };
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                // H08: Atomically check `(repo_gen, live_seq)`, bump `stream_gen`, and claim live
                // controller ownership under `live_lifecycle` WHILE holding `rt.player.lock()`.
                let Some((res, claimed_gen)) = rt.commit_live_load(cur_repo_gen, live_seq, || {
                    ctrl.load_live_with_pause(backend_stream, rt.start_paused())
                        .map_err(|e| e.to_string())
                }) else {
                    return;
                };
                let state = ctrl.state();
                drop(ctrl);

                // H08: Publish playback immediately WITHOUT blocking on EPG network lookups!
                let _ = tx.send((res, state, channel, stream_url, proxied_url, claimed_gen));
            });

            if let Ok((res, state, ch, url, proxied_url, claimed_gen)) = rx.await {
                #[cfg(test)]
                store.await_test_publication().await;
                if claimed_gen != store.rt().current_stream_gen()
                    || (res.is_ok() && !store.rt().is_live_stream_active(claimed_gen))
                {
                    return;
                }
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || (res.is_err() && store.live_req_seq.get_untracked() != live_seq)
                    || store.route.get_untracked() != Route::Live
                {
                    return;
                }
                let source_epoch = store.rt().current_live_source_epoch();
                match res {
                    Ok(()) => {
                        store.active_vod_play_target.set(None);
                        store.player_pending_renewal_notice.set(None);
                        store.player_ticket_refresh_in_flight.set(false);
                        store.active_live_playing_group.set(ch.group.clone());
                        store.active_live_channel.set(Some(ch.clone()));
                        store.tv_live_line_index.set(clamped_idx);
                        store.live_epg_query_ts.set(epg_ts);
                        store.live_epg_current.set(None);
                        store.live_epg_next.set(None);
                        store.live_probe_results.set(Vec::new());
                        store.player_title.set(ch.name.clone());
                        store.player_subtitle.set(format!("直播 · {}", ch.group));
                        store.player_ui_series_key.set(None);
                        store.player_ui_stream_gen.set(claimed_gen);
                        store.player_is_live.set(true);
                        store.player_position_ms.set(0);
                        store.player_duration_ms.set(0);
                        store.player_error_message.set(None);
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
                        _switch.published();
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

    pub(crate) fn handle_desktop_file_drop(&self, ev: &FileDropEvent) {
        self.desktop_file_dragging.set(false);
        if self.repo_modal_open.get_untracked() {
            return;
        }
        if let Some(uri) = ev.uris.first() {
            if let Some(path) = decode_dropped_file_uri(uri) {
                self.open_local_file(path);
            } else {
                self.show_toast("无法打开拖入的文件，请选择本地视频");
            }
        }
    }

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
                        let epg_snap = rt
                            .fetch_epg_snapshot(
                                None,
                                &parsed.epg_urls,
                                false,
                                &epg_date,
                                &_load_guard.cancel,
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
                        store.show_toast("已导入本地直播源");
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
        let cur_repo_gen = self.repo_gen.get_untracked();
        let store = *self;
        let rt = self.rt();
        let req_exit_gen = rt.current_vod_exit_gen();
        let play_seq = self.play_req_seq.get_untracked().wrapping_add(1);
        self.play_req_seq.set(play_seq);
        let guard = self.begin_switch(SwitchKind::CrossStream { play_seq });
        self.cancel_stale_jar_qr_requests();
        self.loading.set(false);
        self.spawn_app(async move {
            let _switch = guard;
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
                if rt.current_vod_exit_gen() != req_exit_gen {
                    return;
                }
                let had_live = ctrl.current_stream().is_some_and(|s| s.is_live);
                let saved = rt.resume_history("local_file", &file_url).await;
                let (resume_ms, duration_ms) = saved.as_ref().map_or((0, 0), |h| {
                    let duration = h.duration_ms.max(0) as u64;
                    let position = h.position_ms.max(0) as u64;
                    let finished = duration > 0 && position.saturating_add(3000) >= duration;
                    (if finished { 0 } else { position }, duration)
                });
                let (intro_skip_ms, outro_skip_ms) =
                    load_skip_markers(&rt.storage, "local_file", &file_url, saved.as_ref()).await;
                let res = {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_before = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    if rt.play_seq.load(std::sync::atomic::Ordering::Acquire) != play_seq
                        || rt.current_vod_exit_gen() != req_exit_gen
                    {
                        return;
                    }
                    if !rt.admit_play(play_seq) {
                        return;
                    }
                    let lres = ctrl
                        .load_vod_with_pause(
                            PlaybackSession {
                                site_key: "local_file".into(),
                                vod_id: file_url.clone(),
                                title: title.clone(),
                                poster: None,
                                play_flag: "本地文件".into(),
                                episode_index: 0,
                                episode_name: title.clone(),
                                intro_skip_ms,
                                outro_skip_ms,
                            },
                            stream,
                            resume_ms,
                            duration_ms,
                            true,
                        )
                        .await
                        .map_err(|e| e.to_string());
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_before,
                        ctrl.take_last_flush_outcome(),
                    );
                    lres
                };
                // R6-01 + R10-HIG-05 Dekker SeqCst fence: Commit stream claim FIRST, then check
                // `vod_exit_gen` under `rt.player.lock()` and pause immediately if exit raced!
                if res.is_ok() || (had_live && ctrl.current_stream().is_some_and(|s| !s.is_live)) {
                    rt.commit_vod_in_repo(&ctrl, cur_repo_gen, false);
                }
                if res.is_ok() && rt.current_vod_exit_gen() != req_exit_gen {
                    let _h_commit = rt.history_commit_lock.lock().await;
                    let ver_p = rt
                        .unsaved_histories
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .current_ver();
                    let _ = ctrl.pause_split().await;
                    let _ = reconcile_controller_flush(
                        &rt.unsaved_histories,
                        ver_p,
                        ctrl.take_last_flush_outcome(),
                    );
                    return;
                }
                if res.is_ok() {
                    rt.start_committed_vod(&mut ctrl, req_exit_gen, cur_repo_gen, Some(play_seq));
                }
                let state = ctrl.state();
                let _ = tx.send((
                    res,
                    state,
                    title,
                    file_url,
                    intro_skip_ms,
                    outro_skip_ms,
                    rt.current_stream_gen(),
                    ctrl.position_ms(),
                    ctrl.duration_ms(),
                ));
            });

            match rx.await {
                Ok((
                    Ok(()),
                    state,
                    title,
                    file_url,
                    intro_skip_ms,
                    outro_skip_ms,
                    generation,
                    start,
                    duration,
                )) => {
                    if store.repo_gen.get_untracked() != cur_repo_gen {
                        store.pause_retired_repo_output();
                        return;
                    }
                    if store.rt().current_vod_exit_gen() != req_exit_gen
                        || !store.publish_vod_identity(generation, "local_file", &file_url)
                    {
                        return;
                    }
                    store.active_vod_play_target.set(None);
                    store.player_pending_renewal_notice.set(None);
                    store.player_ticket_refresh_in_flight.set(false);
                    store.player_ticket_refresh_attempted.set(false);
                    store.player_user_compat_remux.set(false);
                    store
                        .pending_unsaved_histories
                        .set(store.rt().snapshot_unsaved_histories());
                    store.current_detail.set(None);
                    store.selected_play_flag.set(String::new());
                    store.active_episode_index.set(0);
                    store.detail_resume_hint.set(None);
                    store.detail_history_snapshot.set(None);
                    if _switch.edit_ver == store.skip_marker_edit_ver.get_untracked() {
                        store.player_intro_skip_ms.set(intro_skip_ms);
                        store.player_outro_skip_ms.set(outro_skip_ms);
                    }
                    store.player_intro_skip_applied.set(start >= intro_skip_ms);
                    store.player_outro_skip_applied.set(false);
                    store.player_position_ms.set(start);
                    store.player_duration_ms.set(duration);
                    store.player_title.set(title);
                    store.player_subtitle.set("本地文件播放".to_string());
                    store.player_is_live.set(false);
                    store.prepare_for_new_stream(
                        &file_url,
                        &file_url,
                        start,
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
                    _switch.published();
                    // Navigate BEFORE clearing player_mini_mode so persistent_desktop_vod_host NEVER unmounts!
                    store.navigate(Route::Player);
                    store.player_mini_mode.set(false);
                }
                Ok((Err(err), _, title, ..)) => {
                    if store.play_req_seq.get_untracked() != play_seq {
                        return;
                    }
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
        // R3-HIG-05 + R4-HIG-07 + R8-HIG-02: Serialize ClearHistory strictly through the FIFO
        // playback worker so all prior PauseAndFlush / RetrySaveHistory run first and ALL pending
        // unsaved history entries are atomically invalidated upon SQLite clear success!
        let h_mut_seq = self.history_req_seq.get_untracked().wrapping_add(1);
        self.history_req_seq.set(h_mut_seq);
        let (tx, rx) = oneshot::channel();
        if rt
            .playback_cmd_tx
            .send(PlaybackCommand::ClearHistory { reply: tx })
            .is_err()
        {
            self.show_toast("历史任务队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            match rx.await {
                Ok((Ok(()), unsaved_snap)) => {
                    store.pending_unsaved_histories.set(unsaved_snap);
                    if store.history_read_in_flight.get_untracked() < h_mut_seq {
                        store.history_read_in_flight.set(0);
                        store.history_loading.set(false);
                        store
                            .library_loading
                            .set(store.favorites_loading.get_untracked());
                    }
                    if store.history_req_seq.get_untracked() == h_mut_seq {
                        store.history_items.set(Vec::new());
                        store.history_db_loaded_count.set(0);
                        store.history_has_more.set(false);
                        store.history_page_limit.set(50);
                        store.history_load_error.set(None);
                    } else {
                        store.history_db_loaded_count.set(0);
                        store.history_page_limit.set(50);
                        store.refresh_library();
                    }
                    store.confirm_clear_history_open.set(false);
                    store.show_toast("已清空观看历史");
                    store.bump_tv_focus_reconcile();
                }
                Ok((Err(err), unsaved_snap)) => {
                    store.pending_unsaved_histories.set(unsaved_snap);
                    store.log_error("storage", &format!("清空历史失败: {err}"));
                }
                Err(_) => {}
            }
        });
    }

    /// HIG-03: Ephemeral layout preview switcher — never persists override to SQLite so cold restart
    /// always boots into native `"auto"` layout and every layout can cleanly exit back to `"auto"`.
    pub fn set_layout_override(&self, mode: &str) {
        let normalized = match mode {
            "desktop" => "desktop",
            "tv" => "tv",
            "mobile" => "mobile",
            _ => "auto",
        };
        self.cancel_app_toast_timer();
        self.desktop_site_picker_open.set(false);
        self.mobile_site_picker_open.set(false);
        self.desktop_sidebar_drawer_open.set(false);
        self.mobile_live_drawer_open.set(false);
        self.set_mobile_landscape(false);
        self.layout_override.set(normalized.to_string());
        self.bump_tv_focus_reconcile();
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let _ = rt.storage.delete_kv("ui_layout_override").await;
        });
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

    /// Clears any pending TV channel digit input buffer and cancels its commit timer (HIG-33).
    pub fn clear_tv_digit_buffer(&self) {
        self.tv_digit_nonce.update(|n| *n = n.wrapping_add(1));
        if !self.tv_digit_buffer.with(String::is_empty) {
            self.tv_digit_buffer.set(String::new());
        }
    }

    /// Commits the buffered 1-based TV channel number immediately (called on OK/Enter or after
    /// short debounce timeout), surfacing clear feedback when the channel number does not exist (HIG-33).
    pub fn commit_tv_digit_buffer(&self) -> bool {
        let buf = self.tv_digit_buffer.get_untracked();
        if buf.is_empty() {
            return false;
        }
        self.clear_tv_digit_buffer();
        let Ok(index_1based) = buf.parse::<usize>() else {
            self.show_toast(format!("无效频道号：{buf}"));
            return true;
        };
        if index_1based == 0 {
            self.show_toast("频道号从 1 开始");
            return true;
        }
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
        } else {
            self.show_toast(format!("未找到频道号 {index_1based}"));
        }
        true
    }

    /// Appends a digit to the TV zap buffer and commits once after a 1.1s pause (or immediately on OK, HIG-33).
    pub fn push_tv_digit(&self, digit: char) {
        // R2-HIG-10: Reject digit entry whenever any TV modal, menu, or Live drawer is open.
        if !digit.is_ascii_digit() || self.has_blocking_tv_modal() {
            return;
        }
        let mut buf = self.tv_digit_buffer.get_untracked();
        if buf.len() >= 3 {
            buf.clear();
        }
        buf.push(digit);
        self.tv_digit_buffer.set(buf.clone());
        self.flash_tv_live_info();

        let nonce = self.tv_digit_nonce.get_untracked().wrapping_add(1);
        self.tv_digit_nonce.set(nonce);
        let store = *self;
        let delay = if buf.len() >= 3 { 450 } else { 1100 };
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(delay), move || {
                if store.tv_digit_nonce.get_untracked() != nonce {
                    return;
                }
                // R2-HIG-10: Never commit channel zap behind an active TV menu, drawer, or modal;
                // also clear any stale buffered digits so closing the drawer later never fires them!
                if store.route.get_untracked() == Route::Live && !store.has_blocking_tv_modal() {
                    let _ = store.commit_tv_digit_buffer();
                } else {
                    store.clear_tv_digit_buffer();
                }
            });
        });
    }

    /// R4-HIG-10: Synchronously updates BOTH the reactive UI flag AND the active LAN HTTP server's
    /// atomic one-shot vs background flag with zero async window.
    pub fn set_lan_push_keep_background(&self, keep: bool) {
        self.lan_push_keep_background.set(keep);
        let cur_seq = self.lan_push_req_seq.get_untracked();
        if let Ok(guard) = self.rt().lan_push_keep_bg.lock()
            && let Some((g, ref flag)) = *guard
            && g == cur_seq
        {
            flag.store(keep, std::sync::atomic::Ordering::Release);
        }
    }

    /// Starts the local LAN HTTP Push server and wires incoming phone commands to the app.
    /// HIG-52 + HIG-61 + R3-HIG-06 + R4-HIG-10: Tags every handle & stop request with a monotonic
    /// generation, enforces atomic one-shot claim + device-confirmed ack on HTTP `/push`, and stops
    /// immediately after the first accepted command unless the user opted into background mode.
    pub fn ensure_lan_push_server(&self) {
        if self.tv_lan_push_url.with(Option::is_some) || self.tv_lan_push_starting.get_untracked() {
            return;
        }
        let req_seq = self.lan_push_req_seq.get_untracked().wrapping_add(1);
        self.lan_push_req_seq.set(req_seq);
        self.rt()
            .lan_push_gen
            .store(req_seq, std::sync::atomic::Ordering::Release);
        self.lan_push_keep_background.set(false);
        let keep_bg_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Ok(mut guard) = self.rt().lan_push_keep_bg.lock() {
            *guard = Some((req_seq, Arc::clone(&keep_bg_flag)));
        }
        self.tv_lan_push_starting.set(true);
        self.tv_lan_push_error.set(None);
        let allow_loopback = self.is_demo_or_headless();
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (url_tx, url_rx) = oneshot::channel();
            let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
            let rt_bg = Arc::clone(&rt);
            tokio_rt().spawn(async move {
                let mut guard = rt_bg.lan_push_handle.lock().await;
                if rt_bg.lan_push_gen.load(std::sync::atomic::Ordering::Acquire) != req_seq {
                    let _ = url_tx.send(Err("cancelled".to_string()));
                    return;
                }
                // R3-HIG-06: Always replace any earlier-generation handle so our live `cmd_rx`
                // strictly owns the active HTTP server channel (never reusing an orphaned channel!).
                if let Some((old_gen, _)) = guard.as_ref()
                    && *old_gen < req_seq
                    && let Some((_, old_handle)) = guard.take()
                {
                    old_handle.stop();
                }
                match lan_push::start_lan_push_server(cmd_tx, keep_bg_flag, allow_loopback).await {
                    Ok(handle) => {
                        if rt_bg.lan_push_gen.load(std::sync::atomic::Ordering::Acquire) != req_seq
                        {
                            handle.stop();
                            let _ = url_tx.send(Err("cancelled".to_string()));
                            return;
                        }
                        let url = handle.url.clone();
                        *guard = Some((req_seq, handle));
                        let _ = url_tx.send(Ok(url));
                    }
                    Err(err) => {
                        let _ = url_tx.send(Err(err));
                    }
                }
            });

            let res = url_rx.await;
            if store.lan_push_req_seq.get_untracked() != req_seq {
                // R3-HIG-06: Only stop the handle if it belongs to OUR expired `req_seq` —
                // NEVER take/stop a newer generation's active server!
                let rt_stop = store.rt();
                tokio_rt().spawn(async move {
                    let mut guard = rt_stop.lan_push_handle.lock().await;
                    if guard.as_ref().is_some_and(|(g, _)| *g == req_seq)
                        && let Some((_, handle)) = guard.take()
                    {
                        handle.stop();
                    }
                });
                return;
            }
            store.tv_lan_push_starting.set(false);
            match res {
                Ok(Ok(url)) => {
                    store.tv_lan_push_error.set(None);
                    store.tv_lan_push_url.set(Some(url));
                    store.bump_tv_focus_reconcile();
                }
                Ok(Err(err)) if err == "loopback_only" => {
                    store.tv_lan_push_url.set(None);
                    store.tv_lan_push_error.set(Some(
                        "未检测到可用局域网 IP（仅本机回环地址），请确认已连接 Wi-Fi 或有线网络后重试".to_string(),
                    ));
                    store.bump_tv_focus_reconcile();
                }
                _ => {
                    store.tv_lan_push_url.set(None);
                    store
                        .tv_lan_push_error
                        .set(Some("本地推送服务启动失败，请检查网络权限后重试".to_string()));
                    store.bump_tv_focus_reconcile();
                }
            }

            while let Some(incoming) = cmd_rx.recv().await {
                if store.lan_push_req_seq.get_untracked() != req_seq {
                    incoming.reject();
                    break;
                }
                // R5-HIG-09: Atomically settle acceptance ONLY if the HTTP handler hasn't already
                // timed out (504). Late-waking expired messages are dropped without execution!
                let Some(command) = incoming.try_accept() else {
                    continue;
                };
                let keep_bg = store.lan_push_keep_background.get_untracked();
                match command {
                    lan_push::LanPushCommand::ImportRepo(url) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_input_url.set(url.clone());
                        store.show_toast("收到局域网推送订阅，正在导入");
                        store.bump_tv_focus_reconcile();
                        store.import_repo_url(url, None);
                    }
                    lan_push::LanPushCommand::Search(kw) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_modal_open.set(false);
                        store.show_toast(format!("收到局域网推送搜索：「{kw}」"));
                        store.bump_tv_focus_reconcile();
                        store.run_aggregate_search(kw);
                    }
                    lan_push::LanPushCommand::LoadLive(url) => {
                        store.tv_push_modal_open.set(false);
                        store.app_push_modal_open.set(false);
                        store.repo_modal_open.set(false);
                        store.show_toast("收到局域网推送直播源，正在加载");
                        store.bump_tv_focus_reconcile();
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
                // HIG-61 + R4-HIG-10: Unless the user explicitly opted into background listening,
                // stop the LAN server and drop remaining channel items immediately after first push!
                if !keep_bg {
                    store.stop_lan_push_server();
                    break;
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
        self.show_toast(format!("切换站点：{}", next_site.name));
        self.select_site(next_site.key);
    }

    /// Refreshes the currently active VOD site (FongMi Home Up-on-title shortcut).
    pub fn refresh_active_site(&self) {
        if let Some(key) = self.active_site_key.get_untracked() {
            self.show_toast("正在刷新当前站点推荐...");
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
            self.show_toast(msg);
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
        if !next_url.trim().is_empty()
            && !is_http_or_https_url(&next_url)
            && !next_url.starts_with("file://")
            && !next_url.starts_with('/')
            && self.rt().backend_name == "native-av"
            && !self.is_headless_runtime.get_untracked()
        {
            let scheme = next_url
                .split("://")
                .next()
                .unwrap_or("非HTTP")
                .to_ascii_uppercase();
            let msg = format!(
                "线路 {}/{} 为 {scheme} 协议，当前原生播放器暂不支持，请继续切线或使用外部播放",
                next_idx + 1,
                total
            );
            self.player_notice.set(msg.clone());
            self.show_toast(msg);
            return;
        }

        let cur_repo_gen = self.repo_gen.get_untracked();
        let store = *self;
        let rt = self.rt();
        let live_seq = rt.begin_live_request();
        self.live_req_seq.set(live_seq);
        let guard = self.begin_live_switch();
        self.spawn_app(async move {
            let _switch = guard;
            let (tx, rx) = oneshot::channel();
            let live_headers = ch.headers.clone();
            let live_headers_bg = live_headers.clone();
            tokio_rt().spawn(async move {
                let mut clean_headers = live_headers_bg.clone();
                clean_headers.retain(|k, _| !k.eq_ignore_ascii_case("x-bridge-pin"));
                let stream = PlayableStream {
                    url: next_url.clone(),
                    headers: clean_headers.clone(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: true,
                };
                let proxied_url = if next_url.trim().is_empty() {
                    String::new()
                } else {
                    rt.proxy_stream_url_with_pin(&next_url, clean_headers, true, None)
                };
                let backend_stream = if next_url.trim().is_empty() {
                    stream
                } else {
                    rt.stream_for_backend(&stream, &proxied_url)
                };
                rt.drain_playback_queue().await;
                let mut ctrl = rt.player.lock().await;
                let Some((res, claimed_gen)) = rt.commit_live_load(cur_repo_gen, live_seq, || {
                    ctrl.load_live_with_pause(backend_stream, rt.start_paused())
                        .map_err(|e| e.to_string())
                }) else {
                    return;
                };
                let state = ctrl.state();
                drop(ctrl);
                let _ = tx.send((res, state, next_url, proxied_url, claimed_gen));
            });
            if let Ok((res, state, url, proxied_url, claimed_gen)) = rx.await {
                #[cfg(test)]
                store.await_test_publication().await;
                if claimed_gen != store.rt().current_stream_gen()
                    || (res.is_ok() && !store.rt().is_live_stream_active(claimed_gen))
                {
                    return;
                }
                if store.repo_gen.get_untracked() != cur_repo_gen
                    || (res.is_err() && store.live_req_seq.get_untracked() != live_seq)
                {
                    return;
                }
                match res {
                    Ok(()) => {
                        if store.route.get_untracked() != Route::Live {
                            return;
                        }
                        store.active_vod_play_target.set(None);
                        store.player_pending_renewal_notice.set(None);
                        store.player_ticket_refresh_in_flight.set(false);
                        store.player_ui_series_key.set(None);
                        store.player_ui_stream_gen.set(claimed_gen);
                        store.player_is_live.set(true);
                        store.player_position_ms.set(0);
                        store.player_duration_ms.set(0);
                        store.player_error_message.set(None);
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
                        _switch.published();
                        store.player_notice.set(format!(
                            "{} · 已切换至线路 {}/{}",
                            ch.name,
                            next_idx + 1,
                            total
                        ));
                        let toast_msg = format!("{} · 线路 {}/{}", ch.name, next_idx + 1, total);
                        store.show_toast(toast_msg);
                        store.flash_tv_live_info();
                    }
                    Err(err) => {
                        store.log_error("live", &format!("切换直播线路失败: {err}"));
                    }
                }
            }
        });
    }

    /// Plays the previous or next episode in the active VOD playback session.
    /// R10-HIG-02: Reads strictly from `active_vod_play_target` (when active) so Desktop mini-player
    /// auto-next-episode or prev/next buttons NEVER jump into an unrelated Film B open in Detail!
    pub fn step_vod_episode(&self, delta: isize) {
        let _ = self.step_vod_episode_internal(delta, false);
    }

    fn step_vod_episode_internal(&self, delta: isize, from_natural_end: bool) -> bool {
        if let Some(active) = self.active_vod_play_target.get_untracked() {
            if active.source_episodes.is_empty() {
                if !from_natural_end {
                    self.show_toast(if delta < 0 {
                        "已经是第一集"
                    } else {
                        "已经是最后一集"
                    });
                }
                return false;
            }
            let next = active.episode_index as isize + delta;
            if next < 0 || next >= active.source_episodes.len() as isize {
                if from_natural_end {
                    return false;
                }
                self.show_toast(if delta < 0 {
                    "已经是第一集"
                } else {
                    "已经是最后一集"
                });
                return false;
            }
            let next_idx = next as usize;
            let started =
                self.play_active_vod_episode(active.stream_gen, active.play_flag, next_idx);
            if started && from_natural_end {
                self.pending_auto_next.set(Some(self.pending_episode()));
            }
            return started;
        }
        // R10-HIG-02: On natural playback end with no active VOD target (e.g. local file), stay Ended
        // instead of guessing an unrelated `current_detail` film!
        if from_natural_end || self.route.get_untracked() == Route::Player {
            return false;
        }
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
            true
        } else {
            self.show_toast(if delta < 0 {
                "已经是第一集"
            } else {
                "已经是最后一集"
            });
            false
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
    /// R10-HIG-11: Bumps `detail_selection_seq` so a late history refresh cannot revert user's sort/range!
    pub fn toggle_episode_reverse(&self) {
        self.detail_selection_seq.update(|s| *s = s.wrapping_add(1));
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

    /// Deletes a single watch history item via the ordered FIFO worker, atomically tombstoning
    /// any pending unsaved snapshot for `(site_key, vod_id)` so it NEVER reappears on refresh,
    /// Detail reopen, or late retry (HIG-30/31, R3-HIG-05, R8-HIG-02).
    pub fn delete_history_entry(&self, site_key: String, vod_id: String) {
        let store = *self;
        let rt = self.rt();
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let h_mut_seq = self.history_req_seq.get_untracked().wrapping_add(1);
        self.history_req_seq.set(h_mut_seq);
        let (tx, rx) = oneshot::channel();
        if rt
            .playback_cmd_tx
            .send(PlaybackCommand::DeleteHistory {
                site_key,
                vod_id,
                history_limit: h_limit,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("历史任务队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            match rx.await {
                Ok((Ok(()), items, unsaved_snap)) => {
                    store.pending_unsaved_histories.set(unsaved_snap);
                    if store.history_read_in_flight.get_untracked() < h_mut_seq {
                        store.history_read_in_flight.set(0);
                        store.history_loading.set(false);
                        store
                            .library_loading
                            .set(store.favorites_loading.get_untracked());
                    }
                    if store.history_req_seq.get_untracked() == h_mut_seq {
                        store.apply_history_snapshot(items, h_limit);
                    } else {
                        store.refresh_library();
                    }
                    store.show_toast("已删除该观看记录");
                    store.bump_tv_focus_reconcile();
                }
                Ok((Err(err), _, unsaved_snap)) => {
                    store.pending_unsaved_histories.set(unsaved_snap);
                    store.log_error("storage", &format!("删除历史失败: {err}"));
                }
                Err(_) => {}
            }
        });
    }

    /// Deletes a single favorite item from SQLite and refreshes UI state preserving page limit (HIG-30/31, R3-HIG-05).
    pub fn remove_favorite_entry(&self, site_key: String, vod_id: String) {
        let store = *self;
        let rt = self.rt();
        let f_limit = self.favorites_page_limit.get_untracked().max(50);
        let f_mut_seq = self.favorites_req_seq.get_untracked().wrapping_add(1);
        self.favorites_req_seq.set(f_mut_seq);
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let res = rt
                    .storage
                    .remove_favorite(&site_key, &vod_id)
                    .await
                    .map_err(|e| e.to_string());
                let items = rt
                    .storage
                    .list_favorites(f_limit.saturating_add(1), 0)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send((res, items));
            });
            match rx.await {
                Ok((Ok(_), items)) => {
                    if store.favorites_read_in_flight.get_untracked() < f_mut_seq {
                        store.favorites_read_in_flight.set(0);
                        store.favorites_loading.set(false);
                        store
                            .library_loading
                            .set(store.history_loading.get_untracked());
                    }
                    if store.favorites_req_seq.get_untracked() == f_mut_seq {
                        store.apply_favorites_snapshot(items, f_limit);
                    } else {
                        store.refresh_library();
                    }
                    store.show_toast("已移出收藏夹");
                    store.bump_tv_focus_reconcile();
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

    /// R6-HIG-09 + R7-HIG-01: One-shot quick play from Hero / Continue Watching / History cards.
    /// Always conveys pure resume intent so `open_detail` resolves the target strictly via
    /// `resolve_detail_resume_target` (never bypassing with an unvalidated stale `episode_index`).
    pub fn quick_play_vod(&self, site_key: String, vod_id: String) {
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
        )));
        self.open_detail(site_key, vod_id);
    }

    /// R6-HIG-08 + R7-HIG-05 + R8-HIG-02/03/06: Retries persisting one specific (`Some(media_id)`)
    /// or ALL (`None`) retained unsaved `WatchHistory` entries in FIFO worker order with strict
    /// version fencing so deleted, cleared, or superseded entries are NEVER written back!
    pub fn retry_save_pending_history(&self, target_media_id: Option<String>) {
        let targets: Vec<PendingUnsavedHistoryEntry> = self
            .rt()
            .snapshot_unsaved_histories()
            .into_iter()
            .filter(|e| {
                target_media_id
                    .as_deref()
                    .is_none_or(|id| e.record.id == id)
            })
            .collect();
        if targets.is_empty() {
            self.pending_unsaved_histories.set(Vec::new());
            return;
        }
        let store = *self;
        let rt = self.rt();
        let h_limit = self.history_page_limit.get_untracked().max(50);
        let h_snap_seq = self.history_req_seq.get_untracked();
        let mut receivers = Vec::with_capacity(targets.len());
        for entry in targets {
            let (tx, rx) = oneshot::channel();
            if rt
                .playback_cmd_tx
                .send(PlaybackCommand::RetrySaveHistory {
                    media_id: entry.record.id.clone(),
                    expected_ver: entry.version,
                    history_limit: h_limit,
                    reply: tx,
                })
                .is_ok()
            {
                receivers.push((entry.record.position_ms.max(0) as u64, rx));
            }
        }
        if receivers.is_empty() {
            self.show_toast("历史任务队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            let mut saved_count = 0usize;
            let mut last_saved_pos = 0u64;
            let mut first_err: Option<(u64, String)> = None;
            let mut last_hist: Option<Result<Vec<WatchHistory>, String>> = None;
            for (pos, rx) in receivers {
                if let Ok((saved_ok, hist_res, err_opt, _snap)) = rx.await {
                    last_hist = Some(hist_res);
                    if saved_ok {
                        saved_count += 1;
                        last_saved_pos = pos;
                    } else if let Some(err) = err_opt
                        && first_err.is_none()
                    {
                        first_err = Some((pos, err));
                    }
                }
            }
            // Always read live runtime snapshot so newer deletes/clears are never overwritten!
            let live_snap = rt.snapshot_unsaved_histories();
            store.pending_unsaved_histories.set(live_snap);
            if let Some(hist) = last_hist
                && store.history_req_seq.get_untracked() == h_snap_seq
            {
                let h_mut = h_snap_seq.wrapping_add(1);
                store.history_req_seq.set(h_mut);
                store.apply_history_snapshot(hist, h_limit);
            }
            if let Some((err_pos, err)) = first_err {
                let notice = Self::format_unsaved_progress_notice(err_pos);
                store.last_error_detail.set(Some(err.clone()));
                store.log_error("storage", &format!("重试保存进度失败：{err}"));
                store.show_toast(notice);
            } else if saved_count == 1 {
                store.show_toast(format!(
                    "已重新保存 {} 处的观看进度",
                    format_duration_ms(last_saved_pos)
                ));
            } else if saved_count > 1 {
                store.show_toast(format!("已重新保存 {saved_count} 条观看进度"));
            }
            store.bump_tv_focus_reconcile();
        });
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
        self.lan_push_keep_background.set(false);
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

    /// Closes the Desktop/Mobile LAN QR push view and stops any in-flight/active listener (HIG-61).
    pub fn close_app_push_modal(&self) {
        self.stop_lan_push_server();
    }

    /// Stops the LAN push HTTP server, cancels any pending startup, releases its bound TCP port, and resets modal state.
    /// R3-HIG-06: Only stops handles at or below `stop_seq` so an older stop task can never kill a newer start!
    pub fn stop_lan_push_server(&self) {
        let stop_seq = self.lan_push_req_seq.get_untracked().wrapping_add(1);
        self.lan_push_req_seq.set(stop_seq);
        self.rt()
            .lan_push_gen
            .store(stop_seq, std::sync::atomic::Ordering::Release);
        self.lan_push_keep_background.set(false);
        if let Ok(mut guard) = self.rt().lan_push_keep_bg.lock()
            && guard.as_ref().is_some_and(|(g, _)| *g <= stop_seq)
        {
            *guard = None;
        }
        self.app_push_modal_open.set(false);
        self.tv_push_modal_open.set(false);
        self.app_push_consent_given.set(false);
        self.app_push_error.set(None);
        self.tv_lan_push_starting.set(false);
        self.tv_lan_push_error.set(None);
        self.tv_lan_push_url.set(None);
        self.bump_tv_focus_reconcile();
        let rt = self.rt();
        tokio_rt().spawn(async move {
            let mut guard = rt.lan_push_handle.lock().await;
            if guard.as_ref().is_some_and(|(g, _)| *g <= stop_seq)
                && let Some((_, handle)) = guard.take()
            {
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
        let read = self.privacy.log_read.get_untracked().wrapping_add(1);
        self.privacy.log_read.set(read);
        let store = *self;
        let rt = self.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let lines = rt.logs.read_recent(60).unwrap_or_default();
                let _ = tx.send(lines);
            });
            if let Ok(lines) = rx.await
                && store.privacy.log_read.get_untracked() == read
            {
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

    /// Sets an ephemeral TV player OSD notice and resets its 2.6s auto-clear timer cleanly (HIG-32).
    pub fn set_tv_transient_notice(&self, msg: impl Into<String>) {
        let text = msg.into();
        self.player_notice.set(text);
        let nonce = self.tv_notice_nonce.get_untracked().wrapping_add(1);
        self.tv_notice_nonce.set(nonce);
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(2600), move || {
                if store.tv_notice_nonce.get_untracked() == nonce {
                    store.player_notice.set(String::new());
                }
            });
        });
    }

    /// Auto-clears transient TV player notice bubbles after 2.6s using a monotonic nonce (HIG-32).
    pub fn schedule_clear_tv_notice(&self, expected: String) {
        let nonce = self.tv_notice_nonce.get_untracked().wrapping_add(1);
        self.tv_notice_nonce.set(nonce);
        let store = *self;
        self.root_owner.run(move || {
            set_timeout(Duration::from_millis(2600), move || {
                if store.tv_notice_nonce.get_untracked() == nonce
                    && store.player_notice.get_untracked() == expected
                {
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
        if nsh_core::element::try_os().is_some() {
            // HIG-78: Dismiss any open soft keyboard before presenting the Cloud QR modal so
            // compact landscape screens recover full vertical space for the QR code!
            nsh_core::prelude::dismiss_keyboard();
        }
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

    /// R6-HIG-09: Single canonical episode-identity resolver shared by BOTH Detail resume target
    /// selection AND playback start-position calculation:
    /// - Blank episode names (`""`) NEVER inherit progress by raw index (no stable identity).
    /// - Unique normalized exact title matches survive same-line insertion/reordering (e.g. intro
    ///   prepended shifting Episode 2 from index 1 to index 2!).
    /// - Duplicate/ambiguous episode titles (2+ identical normalized names) NEVER guess by raw index.
    /// - Cross-format/numbered titles delegate to strict season-aware `match_episode_across_sources`.
    pub fn resolve_episode_index_strict(saved_name: &str, episodes: &[Episode]) -> Option<usize> {
        let norm = |s: &str| {
            s.trim()
                .to_ascii_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        let sn = norm(saved_name);
        if sn.is_empty() || episodes.is_empty() {
            return None;
        }
        let exact_hits: Vec<usize> = episodes
            .iter()
            .enumerate()
            .filter(|(_, ep)| norm(&ep.name) == sn)
            .map(|(i, _)| i)
            .collect();
        if exact_hits.len() == 1 {
            return Some(exact_hits[0]);
        }
        if exact_hits.len() > 1 {
            // Multiple episodes share the exact same title with no distinct stable URL/ID ->
            // refuse to guess by raw index so playback starts cleanly from 0!
            return None;
        }
        crate::components::match_episode_across_sources(saved_name, episodes).filter(|&idx| {
            episodes
                .get(idx)
                .is_some_and(|ep| !ep.name.trim().is_empty())
        })
    }

    /// R6-HIG-09: Resolves saved playback resume position using the EXACT same strict identity
    /// resolution as `resolve_detail_resume_target` — supports same-line episode reorders when
    /// uniquely matched, rejects blank/ambiguous names, and prevents cross-line/cross-season leaks!
    pub fn resolve_episode_resume_position_ms(
        saved: Option<&WatchHistory>,
        play_flag: &str,
        episode_index: usize,
        episode_name: &str,
        target_episodes: &[Episode],
    ) -> u64 {
        let Some(h) = saved else {
            return 0;
        };
        let pos = h.position_ms.max(0) as u64;
        if pos == 0 || h.episode_name.trim().is_empty() || episode_name.trim().is_empty() {
            return 0;
        }
        if !target_episodes.is_empty() {
            return if Self::resolve_episode_index_strict(&h.episode_name, target_episodes)
                == Some(episode_index)
            {
                pos
            } else {
                0
            };
        }
        // Fallback when caller did not supply episode list: require same line + same index + exact title
        let norm = |s: &str| {
            s.trim()
                .to_ascii_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        if !h.play_flag.is_empty()
            && h.play_flag == play_flag
            && h.episode_index == episode_index as i32
            && norm(&h.episode_name) == norm(episode_name)
        {
            pos
        } else {
            0
        }
    }

    /// R6-HIG-09: Resolves `(default_play_flag, episode_index, exact_match)` when opening a Detail
    /// page with watch history, using `resolve_episode_index_strict` identically for both the saved
    /// line (even after prepended intros/reordering) and any fallback line!
    pub fn resolve_detail_resume_target(
        saved: Option<&WatchHistory>,
        play_sources: &[core_model::PlaySource],
    ) -> (String, usize, bool) {
        let Some(first_src) = play_sources.first() else {
            return (String::new(), 0, false);
        };
        let Some(h) = saved else {
            return (first_src.flag.clone(), 0, false);
        };
        if let Some(src) = play_sources.iter().find(|s| s.flag == h.play_flag) {
            if let Some(matched) =
                Self::resolve_episode_index_strict(&h.episode_name, &src.episodes)
            {
                return (src.flag.clone(), matched, true);
            }
            return (src.flag.clone(), 0, false);
        }
        // Saved line vanished -> strictly match across fallback line (never raw index!)
        if let Some(matched) =
            Self::resolve_episode_index_strict(&h.episode_name, &first_src.episodes)
        {
            return (first_src.flag.clone(), matched, true);
        }
        (first_src.flag.clone(), 0, false)
    }

    /// R6-HIG-08 + R7-HIG-05: Dedicated user-facing progress-save failure copy preserving full
    /// formatted duration (`05:21`) without colon-prefix truncation.
    pub fn format_unsaved_progress_notice(pos_ms: u64) -> String {
        format!(
            "{} 处的观看进度暂未保存，请稍后重试",
            format_duration_ms(pos_ms)
        )
    }

    /// R2-HIG-05 + R7-HIG-02: Pure currency predicate for `PlayEpisode` delayed QR attribution:
    /// requires exact `repo_gen`, `play_req_seq`, media route, detail `(site_key, vod_id)`, and
    /// matching `(play_flag, episode.url)` so switching from Episode A to Episode B of the SAME
    /// movie or leaving the player IMMEDIATELY invalidates Episode A's delayed QR!
    #[allow(clippy::too_many_arguments)]
    pub fn check_play_episode_qr_current(
        cur_repo_gen: u64,
        cur_play_seq: u64,
        cur_route: &Route,
        cur_detail: Option<&VodDetail>,
        retry_repo_gen: u64,
        retry_play_seq: u64,
        site_key: &str,
        vod_id: &str,
        play_flag: &str,
        episode_index: usize,
        episode_url: &str,
        episode_name: &str,
    ) -> bool {
        if cur_repo_gen != retry_repo_gen || cur_play_seq != retry_play_seq {
            return false;
        }
        if !matches!(cur_route, Route::Player | Route::Detail { .. }) {
            return false;
        }
        let Some(det) = cur_detail else {
            return false;
        };
        if det.summary.site_key != site_key || det.summary.vod_id != vod_id {
            return false;
        }
        let Some(src) = det.play_sources.iter().find(|s| s.flag == play_flag) else {
            return false;
        };
        if !episode_url.trim().is_empty() {
            src.episodes
                .get(episode_index)
                .is_some_and(|ep| ep.url == episode_url)
                || src.episodes.iter().any(|ep| ep.url == episode_url)
        } else if !episode_name.trim().is_empty() {
            src.episodes
                .iter()
                .filter(|ep| ep.name == episode_name)
                .count()
                == 1
        } else {
            episode_index < src.episodes.len()
        }
    }

    /// R2-HIG-05: Pure currency predicate for `LoadHome` delayed QR attribution: requires matching
    /// `repo_gen`, `site_seq`, `cat_seq`, `Route::Discover`, active site, AND NO category selected
    /// (`active_category_id.is_none()`), so entering a category on the same site immediately
    /// invalidates the earlier home QR!
    #[allow(clippy::too_many_arguments)]
    pub fn check_load_home_qr_current(
        cur_repo_gen: u64,
        cur_site_seq: u64,
        cur_cat_seq: u64,
        cur_route: &Route,
        cur_active_site: Option<&str>,
        cur_active_category: Option<&str>,
        retry_repo_gen: u64,
        retry_site_seq: u64,
        retry_cat_seq: u64,
        retry_site_key: &str,
    ) -> bool {
        cur_repo_gen == retry_repo_gen
            && cur_site_seq == retry_site_seq
            && cur_cat_seq == retry_cat_seq
            && matches!(cur_route, Route::Discover)
            && cur_active_site == Some(retry_site_key)
            && cur_active_category.is_none()
    }

    /// R2-HIG-05 + R7-HIG-02: Pure helper that partitions tracked delayed JAR QR polls into
    /// still-current vs stale `req_ids` for immediate cancellation when switching episodes/routes.
    pub fn drain_stale_jar_qr_polls<F>(
        polls: &mut Vec<(PendingJarRetry, Vec<String>)>,
        mut is_current: F,
    ) -> Vec<String>
    where
        F: FnMut(&PendingJarRetry) -> bool,
    {
        let mut stale_ids = Vec::new();
        let mut kept = Vec::with_capacity(polls.len());
        for (retry, ids) in polls.drain(..) {
            if is_current(&retry) {
                kept.push((retry, ids));
            } else {
                stale_ids.extend(ids);
            }
        }
        *polls = kept;
        stale_ids
    }

    /// R2-HIG-05 + R7-HIG-02: Checks whether a pending JAR QR retry still corresponds to the
    /// exact active UI request (including `play_req_seq`, `detail_req_seq`, `site_req_seq`,
    /// `cat_req_seq`, route, and episode URL/name!).
    fn is_jar_retry_still_current(&self, retry: &PendingJarRetry) -> bool {
        let cur_repo_gen = self.repo_gen.get_untracked();
        let cur_route = self.route.get_untracked();
        match retry {
            PendingJarRetry::PlayEpisode {
                repo_gen,
                play_seq,
                site_key,
                vod_id,
                play_flag,
                episode_index,
                episode,
            } => self.current_detail.with(|d| {
                Self::check_play_episode_qr_current(
                    cur_repo_gen,
                    self.play_req_seq.get_untracked(),
                    &cur_route,
                    d.as_ref(),
                    *repo_gen,
                    *play_seq,
                    site_key,
                    vod_id,
                    play_flag,
                    *episode_index,
                    &episode.url,
                    &episode.name,
                )
            }),
            PendingJarRetry::LoadDetail {
                repo_gen,
                detail_seq,
                site_key,
                vod_id,
            } => {
                *repo_gen == cur_repo_gen
                    && self.detail_req_seq.get_untracked() == *detail_seq
                    && matches!(
                        cur_route,
                        Route::Detail { site_key: ref s, vod_id: ref v } if s == site_key && v == vod_id
                    )
            }
            PendingJarRetry::LoadHome {
                repo_gen,
                site_seq,
                cat_seq,
                site_key,
            } => Self::check_load_home_qr_current(
                cur_repo_gen,
                self.site_req_seq.get_untracked(),
                self.cat_req_seq.get_untracked(),
                &cur_route,
                self.active_site_key.get_untracked().as_deref(),
                self.active_category_id.get_untracked().as_deref(),
                *repo_gen,
                *site_seq,
                *cat_seq,
                site_key,
            ),
            PendingJarRetry::LoadCategory {
                repo_gen,
                site_seq,
                cat_seq,
                site_key,
                tid,
            } => {
                *repo_gen == cur_repo_gen
                    && self.site_req_seq.get_untracked() == *site_seq
                    && self.cat_req_seq.get_untracked() == *cat_seq
                    && matches!(cur_route, Route::Discover)
                    && self.active_site_key.get_untracked().as_deref() == Some(site_key.as_str())
                    && self.active_category_id.get_untracked().as_deref() == Some(tid.as_str())
            }
            PendingJarRetry::LoadCategoryPage {
                repo_gen,
                site_key,
                site_seq,
                cat_seq,
                ..
            } => {
                *repo_gen == cur_repo_gen
                    && matches!(cur_route, Route::Discover)
                    && self.active_site_key.get_untracked().as_deref() == Some(site_key.as_str())
                    && self.site_req_seq.get_untracked() == *site_seq
                    && self.cat_req_seq.get_untracked() == *cat_seq
            }
        }
    }

    fn cancel_jar_qr_requests(&self, req_ids: Vec<String>) {
        if req_ids.is_empty() || !core_spider::is_local_jar_runtime_available() {
            return;
        }
        tokio_rt().spawn(async move {
            for id in req_ids {
                core_spider::cancel_jar_qr_request(&id).await;
            }
        });
    }

    /// R2-HIG-05 + R7-HIG-02: Immediately cancels any tracked delayed JAR QR `req_ids` whose
    /// originating playback/detail/site request is no longer current (e.g., on episode switch or
    /// leaving Player), instead of waiting for the next 200ms poll tick.
    fn cancel_stale_jar_qr_requests(&self) {
        let stale_ids = {
            let rt = self.rt();
            let mut polls = rt
                .pending_jar_qr_polls
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            Self::drain_stale_jar_qr_polls(&mut polls, |r| self.is_jar_retry_still_current(r))
        };
        if !stale_ids.is_empty() {
            self.cancel_jar_qr_requests(stale_ids);
        }
        if let Some(open_retry) = self.pending_jar_retry.get_untracked()
            && !self.is_jar_retry_still_current(&open_retry)
        {
            self.pending_jar_qr.set(None);
            self.pending_jar_retry.set(None);
            self.bump_tv_focus_reconcile();
        }
    }

    fn unregister_jar_qr_poll(&self, req_ids: &[String]) {
        let rt = self.rt();
        if let Ok(mut polls) = rt.pending_jar_qr_polls.lock() {
            polls.retain(|(_, ids)| ids != req_ids);
        }
    }

    /// R2-HIG-05 + R7-HIG-02: Bounded per-request delayed-QR waiter when a JAR spider posts a delayed
    /// `Handler.postDelayed(...)` QR dialog AFTER the RPC returns. Strictly scoped to `req_ids`,
    /// registered for IMMEDIATE cancellation on episode/route change, and cleaned up on every exit!
    fn schedule_scoped_delayed_jar_qr_poll(&self, req_ids: Vec<String>, retry: PendingJarRetry) {
        if req_ids.is_empty() || !core_spider::is_local_jar_runtime_available() {
            return;
        }
        if !self.is_jar_retry_still_current(&retry) {
            self.cancel_jar_qr_requests(req_ids);
            return;
        }
        {
            let rt = self.rt();
            if let Ok(mut polls) = rt.pending_jar_qr_polls.lock() {
                polls.push((retry.clone(), req_ids.clone()));
            }
        }
        let store = *self;
        self.spawn_app(async move {
            for _tick in 0..16 {
                let (tx, rx) = oneshot::channel();
                let ids_poll = req_ids.clone();
                tokio_rt().spawn(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    let mut found = None;
                    for id in &ids_poll {
                        if let Some(qr) = core_spider::poll_jar_qr_for_request(id).await {
                            found = Some(qr);
                            break;
                        }
                    }
                    let _ = tx.send(found);
                });
                let Ok(polled) = rx.await else {
                    break;
                };
                if !store.is_jar_retry_still_current(&retry) {
                    store.unregister_jar_qr_poll(&req_ids);
                    store.cancel_jar_qr_requests(req_ids);
                    return;
                }
                if let Some(qr) = polled {
                    store.unregister_jar_qr_poll(&req_ids);
                    store.present_jar_qr_from_request(Some(qr), retry);
                    store.cancel_jar_qr_requests(req_ids);
                    return;
                }
            }
            store.unregister_jar_qr_poll(&req_ids);
            store.cancel_jar_qr_requests(req_ids);
        });
    }

    /// R2-HIG-05 + R7-HIG-02 + HIG-10: Presents a JAR QR prompt ONLY when the current non-stale
    /// request itself emitted `produced_qr` within its isolated `with_jar_qr_scope` AND its retry
    /// target is STILL current on the active route/episode/detail.
    pub fn present_jar_qr_from_request(
        &self,
        produced_qr: Option<core_spider::PendingJarQr>,
        retry: PendingJarRetry,
    ) {
        let Some(qr) = produced_qr else {
            return;
        };
        if !self.is_jar_retry_still_current(&retry) {
            return;
        }
        if nsh_core::element::try_os().is_some() {
            // HIG-78: Dismiss active soft keyboard before presenting the JAR QR modal
            nsh_core::prelude::dismiss_keyboard();
        }
        let same = self
            .pending_jar_qr
            .with(|cur| cur.as_ref().is_some_and(|c| c.id == qr.id));
        self.pending_jar_retry.set(Some(retry));
        if !same {
            self.pending_jar_qr.set(Some(qr));
            self.bump_tv_focus_reconcile();
        }
    }

    /// Persists and applies an optional Android LAN T4 Spider Bridge URL & PIN.
    pub fn refresh_pending_jar_qr(&self) {
        if let Some(qr) = core_spider::pending_jar_qr() {
            let same = self
                .pending_jar_qr
                .with(|cur| cur.as_ref().is_some_and(|c| c.id == qr.id));
            if !same {
                self.pending_jar_qr.set(Some(qr));
                self.bump_tv_focus_reconcile();
            }
        }
    }

    pub fn dismiss_jar_qr(&self) {
        let tracked_ids: Vec<String> = {
            let rt = self.rt();
            let mut polls = rt
                .pending_jar_qr_polls
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            polls.drain(..).flat_map(|(_, ids)| ids).collect()
        };
        if !tracked_ids.is_empty() {
            self.cancel_jar_qr_requests(tracked_ids);
        }
        core_spider::clear_pending_jar_qr();
        self.pending_jar_qr.set(None);
        self.pending_jar_retry.set(None);
        self.bump_tv_focus_reconcile();
    }

    /// HIG-10 + HIG-63 + R2-HIG-05 + R7-HIG-02: Always clears `pending_jar_qr` FIRST (so TV/Mobile/Desktop
    /// modal immediately unmounts and returns focus), then replays the exact recorded request ONLY if
    /// it still passes `is_jar_retry_still_current`!
    pub fn dismiss_and_retry_jar_qr(&self) -> bool {
        let recorded = self.pending_jar_retry.get_untracked();
        let still_current = recorded
            .as_ref()
            .is_some_and(|r| self.is_jar_retry_still_current(r));
        self.dismiss_jar_qr();
        if !still_current {
            return false;
        }
        match recorded {
            Some(PendingJarRetry::PlayEpisode {
                site_key,
                vod_id,
                play_flag,
                episode_index,
                episode,
                ..
            }) => {
                // Validate recorded target still exists on the active detail before replaying (R2-HIG-05):
                // 1) Exact episode URL match first (exact index, then anywhere in play source)
                // 2) Unique episode name fallback ONLY if URL didn't match and name is unique in source
                let verified = self.current_detail.with(|d| {
                    let det = d.as_ref()?;
                    if det.summary.site_key != site_key || det.summary.vod_id != vod_id {
                        return None;
                    }
                    let src = det.play_sources.iter().find(|s| s.flag == play_flag)?;
                    if !episode.url.trim().is_empty() {
                        if let Some(ep) = src.episodes.get(episode_index)
                            && ep.url == episode.url
                        {
                            return Some((play_flag.clone(), episode_index, ep.clone()));
                        }
                        if let Some((i, ep)) = src
                            .episodes
                            .iter()
                            .enumerate()
                            .find(|(_, ep)| ep.url == episode.url)
                        {
                            return Some((play_flag.clone(), i, ep.clone()));
                        }
                    }
                    if !episode.name.trim().is_empty() {
                        let name_matches: Vec<(usize, &Episode)> = src
                            .episodes
                            .iter()
                            .enumerate()
                            .filter(|(_, ep)| ep.name == episode.name)
                            .collect();
                        if name_matches.len() == 1 {
                            let (i, ep) = name_matches[0];
                            return Some((play_flag.clone(), i, ep.clone()));
                        }
                    }
                    None
                });
                if let Some((flag, idx, ep)) = verified {
                    self.show_toast("已关闭扫码窗口，正在重试原剧集...");
                    self.play_episode(flag, idx, ep);
                    true
                } else {
                    false
                }
            }
            Some(PendingJarRetry::LoadDetail {
                site_key, vod_id, ..
            }) => {
                self.show_toast("已关闭扫码窗口，正在重新加载详情...");
                self.open_detail(site_key, vod_id);
                true
            }
            Some(PendingJarRetry::LoadHome { site_key, .. }) => {
                self.show_toast("已关闭扫码窗口，正在重新加载首页...");
                self.select_site_internal(site_key, false);
                true
            }
            Some(PendingJarRetry::LoadCategory { tid, .. }) => {
                self.show_toast("已关闭扫码窗口，正在重新加载分类...");
                self.select_category(Some(tid));
                true
            }
            Some(PendingJarRetry::LoadCategoryPage {
                repo_gen,
                site_key,
                tid,
                page,
                site_seq,
                cat_seq,
            }) => {
                self.show_toast(format!("已关闭扫码窗口，正在重试加载第 {page} 页..."));
                self.load_category_page_internal(site_key, tid, page, repo_gen, site_seq, cat_seq);
                true
            }
            _ => false,
        }
    }

    /// R4-HIG-01 + R5-HIG-02: Returns `true` ONLY when a persisted bridge PIN has an EXPLICIT
    /// `remote_jar_bridge_pin_url` binding matching the canonical node identity
    /// (`scheme://host:port/path`) of `target_url`. Legacy records without `disk_pin_url` NEVER
    /// self-attest; they require explicit user confirmation or re-entry.
    pub fn pin_belongs_to_bridge_node(disk_pin_url: Option<&str>, target_url: &str) -> bool {
        let target_origin = core_spider::normalize_remote_jar_bridge_origin(target_url);
        if target_origin.is_empty() {
            return false;
        }
        let Some(bound) = disk_pin_url.map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        core_spider::normalize_remote_jar_bridge_origin(bound) == target_origin
    }

    /// R7-HIG-04: Promotes bridge UI status from "已保存 · 待验证" to "已连接" ONLY after a real
    /// bridged T4 JSON request has succeeded against the currently active `(origin, pin)`!
    fn sync_bridge_verified_status(&self) {
        if self.rt().is_bridge_runtime_connected()
            && core_spider::is_active_bridge_verified()
            && let Some(live) = core_spider::remote_jar_bridge()
            && !self.remote_jar_bridge_connected.get_untracked()
        {
            self.remote_jar_bridge_connected.set(true);
            self.remote_jar_bridge_pending_verify.set(false);
            self.remote_jar_bridge_status
                .set(format!("已连接局域网安卓爬虫节点：{}", live.base_url));
        }
    }

    /// R8-HIG-08: Pure origin-match predicate checking whether a legacy unbound PIN on disk
    /// still matches the currently edited bridge URL.
    pub fn legacy_bridge_bind_matches_url(
        legacy_unbound: bool,
        legacy_disk_url: Option<&str>,
        current_input_url: &str,
    ) -> bool {
        if !legacy_unbound {
            return false;
        }
        let Some(disk_url) = legacy_disk_url else {
            return false;
        };
        let disk_origin = core_spider::normalize_remote_jar_bridge_origin(disk_url);
        let cur_origin = core_spider::normalize_remote_jar_bridge_origin(current_input_url);
        !disk_origin.is_empty() && disk_origin == cur_origin
    }

    /// R8-HIG-08: Returns true ONLY when a legacy unbound PIN exists on disk AND the currently
    /// displayed bridge URL input still points to that exact normalized origin.
    pub fn can_confirm_legacy_bridge_pin(&self) -> bool {
        let unbound = self.remote_jar_bridge_legacy_unbound.get();
        let disk_url = self.remote_jar_bridge_legacy_disk_url.get();
        let cur_url = self.remote_jar_bridge_url.get();
        Self::legacy_bridge_bind_matches_url(unbound, disk_url.as_deref(), &cur_url)
    }

    /// R10-HIG-10: Computes the bridge card's top status summary reactively so editing a legacy
    /// unbound node address away immediately stops referring to the now-hidden confirm button!
    pub fn remote_jar_bridge_header_status(&self) -> String {
        if self.remote_jar_bridge_legacy_unbound.get() && !self.can_confirm_legacy_bridge_pin() {
            "节点地址已变更，无法绑定旧版配对码；请直接输入新节点的 PIN 后保存，或恢复原地址后再确认绑定"
                .to_string()
        } else {
            self.remote_jar_bridge_status.get()
        }
    }

    fn apply_bridge_load_outcome(&self, outcome: BridgeLoadOutcome) {
        match outcome {
            BridgeLoadOutcome::Connected { url, has_pin } => {
                self.remote_jar_bridge_url.set(url.clone());
                self.remote_jar_bridge_pin.set(String::new());
                self.remote_jar_bridge_has_pin.set(has_pin);
                self.remote_jar_bridge_legacy_unbound.set(false);
                self.remote_jar_bridge_legacy_disk_url.set(None);
                self.remote_jar_bridge_read_error.set(None);
                // R7-HIG-04: Startup config load alone has NOT verified node reachability yet ->
                // report "已保存 · 待验证" until the first matching T4 RPC actually succeeds!
                let verified = core_spider::is_active_bridge_verified();
                self.remote_jar_bridge_connected.set(verified);
                self.remote_jar_bridge_pending_verify.set(!verified);
                self.remote_jar_bridge_status.set(if verified {
                    format!("已连接局域网安卓爬虫节点：{url}")
                } else {
                    format!(
                        "已保存并启用局域网安卓爬虫桥：{url}（待验证，将在加载 JAR 站点时连接验证）"
                    )
                });
            }
            BridgeLoadOutcome::Empty { has_orphan_pin } => {
                self.remote_jar_bridge_url.set(String::new());
                self.remote_jar_bridge_pin.set(String::new());
                self.remote_jar_bridge_has_pin.set(has_orphan_pin);
                self.remote_jar_bridge_legacy_unbound.set(false);
                self.remote_jar_bridge_legacy_disk_url.set(None);
                self.remote_jar_bridge_read_error.set(None);
                self.remote_jar_bridge_connected.set(false);
                self.remote_jar_bridge_pending_verify.set(false);
            }
            BridgeLoadOutcome::NeedsLegacyBinding { url } => {
                self.remote_jar_bridge_url.set(url.clone());
                self.remote_jar_bridge_pin.set(String::new());
                self.remote_jar_bridge_has_pin.set(true);
                self.remote_jar_bridge_legacy_unbound.set(true);
                self.remote_jar_bridge_legacy_disk_url.set(Some(url));
                self.remote_jar_bridge_read_error.set(None);
                self.remote_jar_bridge_connected.set(false);
                self.remote_jar_bridge_pending_verify.set(false);
                self.remote_jar_bridge_status.set(
                    "检测到未绑定节点的旧版配对码，已安全保持断开；请核对节点地址后点「确认绑定当前节点」、重新输入 PIN 或「清除 PIN」"
                        .to_string(),
                );
            }
            BridgeLoadOutcome::BindingConflict { url } => {
                // R5-HIG-02: Non-empty binding conflicts with URL -> do NOT show dead legacy-confirm button!
                self.remote_jar_bridge_url.set(url);
                self.remote_jar_bridge_pin.set(String::new());
                self.remote_jar_bridge_has_pin.set(true);
                self.remote_jar_bridge_legacy_unbound.set(false);
                self.remote_jar_bridge_legacy_disk_url.set(None);
                self.remote_jar_bridge_read_error.set(None);
                self.remote_jar_bridge_connected.set(false);
                self.remote_jar_bridge_pending_verify.set(false);
                self.remote_jar_bridge_status.set(
                    "检测到已保存配对码归属于另一节点，已安全保持断开；请核对节点地址后重新输入 PIN，或点击「清除 PIN」"
                        .to_string(),
                );
            }
            BridgeLoadOutcome::ReadFailed(err) => {
                self.remote_jar_bridge_connected.set(false);
                self.remote_jar_bridge_pending_verify.set(false);
                self.remote_jar_bridge_legacy_unbound.set(false);
                self.remote_jar_bridge_legacy_disk_url.set(None);
                self.remote_jar_bridge_read_error.set(Some(err.clone()));
                self.remote_jar_bridge_status.set(
                    "读取局域网爬虫桥配置失败，已安全保持断开；请点击「重试读取」".to_string(),
                );
                self.log_error("storage", &format!("读取局域网爬虫桥配置失败：{err}"));
            }
            BridgeLoadOutcome::Superseded => {}
        }
    }

    /// R5-HIG-02: Retries loading persisted LAN bridge state through the ordered FIFO bridge queue.
    pub fn retry_load_remote_jar_bridge_settings(&self) {
        let store = *self;
        let rt = self.rt();
        let expected_cfg_seq = rt
            .bridge_config_seq
            .load(std::sync::atomic::Ordering::Acquire);
        let expected_conn_gen = rt.current_bridge_conn_gen();
        let (tx, rx) = oneshot::channel();
        if rt
            .bridge_op_tx
            .send(BridgeOp::Load {
                expected_cfg_seq,
                expected_conn_gen,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("配置队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            if let Ok(outcome) = rx.await
                && rt
                    .bridge_config_seq
                    .load(std::sync::atomic::Ordering::Acquire)
                    == expected_cfg_seq
                && rt.current_bridge_conn_gen() == expected_conn_gen
            {
                store.apply_bridge_load_outcome(outcome);
            }
        });
    }

    /// R5-HIG-02: Explicitly binds a legacy unbound persisted PIN to the currently displayed node
    /// address after user confirmation, writing `remote_jar_bridge_pin_url` atomically.
    pub fn confirm_bind_legacy_bridge_pin(&self) {
        let raw_url = self
            .remote_jar_bridge_url
            .get_untracked()
            .trim()
            .to_string();
        let (canonical_url, canonical_origin) =
            match core_spider::parse_and_normalize_bridge_url(&raw_url) {
                Ok(pair) => pair,
                Err(msg) => {
                    self.remote_jar_bridge_status.set(msg.clone());
                    self.show_toast(&msg);
                    return;
                }
            };
        let store = *self;
        let rt = self.rt();
        let cfg_seq = rt
            .bridge_config_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        let conn_gen = rt.begin_bridge_connect_intent();
        let (tx, rx) = oneshot::channel();
        if rt
            .bridge_op_tx
            .send(BridgeOp::ConfirmLegacyBind {
                canonical_url,
                canonical_origin,
                cfg_seq,
                conn_gen,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("配置队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            match rx.await {
                Ok(Ok((url, has_pin, connected_now))) => {
                    if rt
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == cfg_seq
                    {
                        store.remote_jar_bridge_url.set(url.clone());
                        store.remote_jar_bridge_pin.set(String::new());
                        store.remote_jar_bridge_has_pin.set(has_pin);
                        store.remote_jar_bridge_legacy_unbound.set(false);
                        store.remote_jar_bridge_legacy_disk_url.set(None);
                        store.remote_jar_bridge_read_error.set(None);
                    }
                    if rt.current_bridge_conn_gen() == conn_gen && connected_now {
                        store.remote_jar_bridge_connected.set(false);
                        store.remote_jar_bridge_pending_verify.set(true);
                        let msg = format!(
                            "已确认绑定旧版配对码并启用节点：{url}（待验证，将在加载 JAR 站点时连接验证）"
                        );
                        store.remote_jar_bridge_status.set(msg.clone());
                        store.show_toast(&msg);
                    }
                    store.sites.update(|s| {
                        let cloned = s.clone();
                        *s = cloned;
                    });
                }
                Ok(Err((err, is_conflict, _rt_conn, actual_res))) => {
                    store.apply_bridge_mutation_error(
                        cfg_seq,
                        conn_gen,
                        true,
                        is_conflict,
                        "绑定旧版配对码失败",
                        &err,
                        actual_res,
                    );
                }
                Err(_) => {}
            }
        });
    }

    /// HIG-23 + R4-HIG-08: Disconnects the active LAN Android spider bridge WITHOUT erasing saved
    /// URL/PIN, atomically bumping `conn_gen`, clearing `desired_connected`, revoking the runtime
    /// slot, and bumping `spider_pool.gen` inside ONE mutex critical section.
    pub fn disconnect_remote_jar_bridge(&self) {
        let rt = self.rt();
        let _ = rt.disconnect_bridge_runtime_atomic();
        self.remote_jar_bridge_connected.set(false);
        self.remote_jar_bridge_pending_verify.set(false);
        let msg = "已断开本次连接（已保存的节点地址与 PIN 仍保留，随时可重连）".to_string();
        self.remote_jar_bridge_status.set(msg.clone());
        self.show_toast(&msg);
    }

    /// HIG-23 + R5-HIG-02: Re-reads actual persisted bridge KV state using `get_secret_kv_strict`
    /// so undecryptable PINs and SQLite errors BOTH return `Err(...)` instead of appearing absent!
    async fn read_persisted_bridge_state_from(
        storage: &Storage,
    ) -> Result<BridgeDiskState, String> {
        let url = storage
            .get_kv("remote_jar_bridge_url")
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let pin = storage
            .get_secret_kv_strict("remote_jar_bridge_pin")
            .await
            .map_err(|e| e.to_string())?
            .filter(|s| !s.trim().is_empty());
        let pin_url = storage
            .get_kv("remote_jar_bridge_pin_url")
            .await
            .map_err(|e| e.to_string())?
            .filter(|s| !s.trim().is_empty());
        Ok((url, pin, pin_url))
    }

    /// R8-HIG-08: Pure error formatter distinguishing validation/binding conflicts (which must NOT
    /// tell the user "可直接重试" without changing PIN) from transient SQLite write failures.
    pub fn format_bridge_mutation_error_status(
        prefix: &str,
        err: &str,
        preserve_draft_pair: bool,
        is_validation_conflict: bool,
    ) -> String {
        if is_validation_conflict {
            return err.trim().to_string();
        }
        if preserve_draft_pair {
            format!(
                "{}（表单内容已保留，可直接重试）",
                Self::humanize_error_message(&format!("{prefix}：{err}"))
            )
        } else {
            Self::humanize_error_message(&format!("{prefix}：{err}"))
        }
    }

    /// R6-HIG-03 (P0) + R4-HIG-08 + R5-HIG-02: Reconciles bridge UI cleanly after a failed mutation.
    /// - When `preserve_draft_pair == true` (Save / ConfirmLegacyBind failure): NEVER roll back
    ///   `remote_jar_bridge_url` to an old node A while leaving Node B's new PIN in the input box!
    /// - When `preserve_draft_pair == false` (Forget / ClearPin failure): restoring `disk_url`
    ///   ALWAYS clears any mismatched draft PIN atomically.
    /// - Always reads LIVE `rt.is_bridge_runtime_connected()` and gates status updates on
    ///   `expected_conn_gen` so a late failure never overwrites a newer "已断开本次连接" state!
    #[allow(clippy::too_many_arguments)]
    fn apply_bridge_mutation_error(
        &self,
        cfg_seq: u64,
        expected_conn_gen: u64,
        preserve_draft_pair: bool,
        is_validation_conflict: bool,
        prefix: &str,
        err: &str,
        actual_res: Result<BridgeDiskState, String>,
    ) {
        let rt = self.rt();
        let live_rt_conn = rt.is_bridge_runtime_connected();
        let live_verified = live_rt_conn && core_spider::is_active_bridge_verified();
        let cfg_cur = rt
            .bridge_config_seq
            .load(std::sync::atomic::Ordering::Acquire)
            == cfg_seq;
        let conn_cur = rt.current_bridge_conn_gen() == expected_conn_gen;
        if cfg_cur {
            self.remote_jar_bridge_connected.set(live_verified);
            self.remote_jar_bridge_pending_verify
                .set(live_rt_conn && !live_verified);
            match actual_res {
                Ok((disk_url, disk_pin, disk_pin_url)) => {
                    let has_pin = disk_pin.is_some();
                    let legacy_unbound = has_pin && disk_pin_url.is_none();
                    let legacy_url = legacy_unbound.then_some(disk_url.clone());
                    if !preserve_draft_pair {
                        self.remote_jar_bridge_url.set(disk_url);
                        // R6-HIG-03: Never keep a hidden PIN draft paired with a restored disk URL!
                        self.remote_jar_bridge_pin.set(String::new());
                    }
                    self.remote_jar_bridge_has_pin.set(has_pin);
                    self.remote_jar_bridge_legacy_unbound.set(legacy_unbound);
                    self.remote_jar_bridge_legacy_disk_url.set(legacy_url);
                    self.remote_jar_bridge_read_error.set(None);
                    if conn_cur {
                        let friendly = Self::format_bridge_mutation_error_status(
                            prefix,
                            err,
                            preserve_draft_pair,
                            is_validation_conflict,
                        );
                        self.remote_jar_bridge_status.set(friendly);
                    }
                }
                Err(_) => {
                    // HIG-23: Recovery read also failed -> preserve UI draft & Clear PIN affordance!
                    if conn_cur {
                        self.remote_jar_bridge_status.set(format!(
                            "{prefix}且无法确认磁盘状态，已保留原有信息，请重试"
                        ));
                    }
                }
            }
        }
        if conn_cur {
            self.log_error("storage", &format!("{prefix}：{err}"));
        }
    }

    /// HIG-23 + R4-HIG-08 + R5-HIG-10: Permanently forgets saved LAN Android spider bridge URL,
    /// PIN & node binding in ONE atomic SQLite transaction queued strictly in user-click FIFO order.
    pub fn forget_remote_jar_bridge_settings(&self) {
        self.confirm_forget_bridge_open.set(false);
        let store = *self;
        let rt = self.rt();
        let cfg_seq = rt
            .bridge_config_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        let conn_gen = rt.disconnect_bridge_runtime_atomic();
        let (tx, rx) = oneshot::channel();
        if rt
            .bridge_op_tx
            .send(BridgeOp::Forget {
                conn_gen,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("配置队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            match rx.await {
                Ok(Ok(())) => {
                    if rt
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == cfg_seq
                    {
                        store.remote_jar_bridge_url.set(String::new());
                        store.remote_jar_bridge_pin.set(String::new());
                        store.remote_jar_bridge_has_pin.set(false);
                        store.remote_jar_bridge_legacy_unbound.set(false);
                        store.remote_jar_bridge_legacy_disk_url.set(None);
                        store.remote_jar_bridge_read_error.set(None);
                    }
                    if rt.current_bridge_conn_gen() == conn_gen {
                        store.remote_jar_bridge_connected.set(false);
                        store.remote_jar_bridge_pending_verify.set(false);
                        let msg = "已忘记局域网安卓爬虫桥配置".to_string();
                        store.remote_jar_bridge_status.set(msg.clone());
                        store.show_toast(&msg);
                    }
                    store.sites.update(|s| {
                        let cloned = s.clone();
                        *s = cloned;
                    });
                }
                Ok(Err((err, _rt_conn, actual_res))) => {
                    store.apply_bridge_mutation_error(
                        cfg_seq,
                        conn_gen,
                        false,
                        false,
                        "清除安卓爬虫桥配置失败",
                        &err,
                        actual_res,
                    );
                }
                Err(_) => {}
            }
        });
    }

    /// HIG-23 + R4-HIG-08 + R5-HIG-10: Explicitly clears ONLY the saved LAN bridge PIN & node
    /// binding after user confirmation through the FIFO bridge queue. On delete success,
    /// unconditionally revokes runtime PIN + spider pool FIRST, and checks BOTH `cfg_seq` and
    /// `conn_gen` before reconnecting or updating status text.
    pub fn clear_remote_jar_bridge_pin(&self) {
        self.confirm_clear_bridge_pin_open.set(false);
        let store = *self;
        let rt = self.rt();
        let cfg_seq = rt
            .bridge_config_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        let expected_conn_gen = rt.current_bridge_conn_gen();
        let (tx, rx) = oneshot::channel();
        if rt
            .bridge_op_tx
            .send(BridgeOp::ClearPin {
                cfg_seq,
                expected_conn_gen,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("配置队列不可用，请稍后重试");
            return;
        }
        self.spawn_app(async move {
            match rx.await {
                Ok(Ok((reconnected, same_conn, read_err_opt))) => {
                    if rt
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == cfg_seq
                    {
                        store.remote_jar_bridge_pin.set(String::new());
                        store.remote_jar_bridge_has_pin.set(false);
                        store.remote_jar_bridge_legacy_unbound.set(false);
                        store.remote_jar_bridge_legacy_disk_url.set(None);
                        let conn_still_same =
                            same_conn && rt.current_bridge_conn_gen() == expected_conn_gen;
                        if let Some(read_err) = read_err_opt {
                            store.remote_jar_bridge_connected.set(false);
                            store.remote_jar_bridge_pending_verify.set(false);
                            if conn_still_same {
                                let msg =
                                    "已清除安全配对码，但重读节点地址失败，已安全断开，请重新启用"
                                        .to_string();
                                store.remote_jar_bridge_status.set(msg);
                            }
                            store.log_error(
                                "storage",
                                &format!("清除配对码后重读节点地址失败：{read_err}"),
                            );
                        } else if conn_still_same {
                            // R7-HIG-04: Clearing PIN resets live verification until a new T4 JSON succeeds!
                            store.remote_jar_bridge_connected.set(false);
                            store.remote_jar_bridge_pending_verify.set(reconnected);
                            let msg = if reconnected {
                                "已清除局域网爬虫桥安全配对码（PIN）（待验证，将在加载 JAR 站点时连接验证）"
                                    .to_string()
                            } else {
                                "已清除局域网爬虫桥安全配对码（PIN）".to_string()
                            };
                            store.remote_jar_bridge_status.set(msg.clone());
                            store.show_toast(&msg);
                        } else {
                            // R4-HIG-08: Disconnect occurred after ClearPin -> keep Disconnect status intact!
                            store.remote_jar_bridge_connected.set(false);
                            store.remote_jar_bridge_pending_verify.set(false);
                        }
                    }
                }
                Ok(Err((err, _rt_conn, actual_res))) => {
                    store.apply_bridge_mutation_error(
                        cfg_seq,
                        expected_conn_gen,
                        false,
                        false,
                        "清除配对码失败",
                        &err,
                        actual_res,
                    );
                }
                Err(_) => {}
            }
        });
    }

    /// HIG-23 + R4-HIG-01 + R4-HIG-08 + R5-HIG-04 + R5-HIG-10: Validates & canonicalizes URL FIRST
    /// (case-insensitive `HTTP://`/`HTTPS://`, rejecting invalid schemes/hosts before touching
    /// sequences, runtime, or persisted PIN), then enqueues an atomic SQLite save in FIFO order.
    pub fn save_remote_jar_bridge_settings(&self) {
        let raw_url = self
            .remote_jar_bridge_url
            .get_untracked()
            .trim()
            .to_string();
        if raw_url.is_empty() {
            self.show_toast("请先填写安卓节点地址（如需删除已保存配置请点击「忘记配置」）");
            return;
        }
        // R5-HIG-04: Validate & normalize URL ONCE BEFORE bumping sequences or deleting any PIN!
        let (canonical_url, canonical_origin) =
            match core_spider::parse_and_normalize_bridge_url(&raw_url) {
                Ok(pair) => pair,
                Err(msg) => {
                    self.remote_jar_bridge_status.set(msg.clone());
                    self.show_toast(&msg);
                    return;
                }
            };
        let raw_pin = self
            .remote_jar_bridge_pin
            .get_untracked()
            .trim()
            .to_string();
        let store = *self;
        let rt = self.rt();
        let cfg_seq = rt
            .bridge_config_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        let conn_gen = rt.begin_bridge_connect_intent();
        let (tx, rx) = oneshot::channel();
        if rt
            .bridge_op_tx
            .send(BridgeOp::Save {
                canonical_url,
                canonical_origin,
                raw_pin,
                cfg_seq,
                conn_gen,
                reply: tx,
            })
            .is_err()
        {
            self.show_toast("配置队列不可用，请稍后重试");
            return;
        }

        self.spawn_app(async move {
            match rx.await {
                Ok(Ok((normalized, has_pin, connected_now, auto_cleared_pin))) => {
                    if rt
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire)
                        == cfg_seq
                    {
                        store.remote_jar_bridge_url.set(normalized.clone());
                        store.remote_jar_bridge_pin.set(String::new());
                        store.remote_jar_bridge_has_pin.set(has_pin);
                        store.remote_jar_bridge_legacy_unbound.set(false);
                        store.remote_jar_bridge_legacy_disk_url.set(None);
                        store.remote_jar_bridge_read_error.set(None);
                    }
                    if rt.current_bridge_conn_gen() == conn_gen && connected_now {
                        // R7-HIG-04: Stay unverified until a real T4 JSON RPC succeeds against `normalized`!
                        store.remote_jar_bridge_connected.set(false);
                        store.remote_jar_bridge_pending_verify.set(true);
                        let msg = if auto_cleared_pin {
                            format!(
                                "已切换至新节点：{normalized}（原节点配对码已自动清除，待验证）"
                            )
                        } else {
                            format!(
                                "已保存并启用局域网安卓爬虫桥：{normalized}（待验证，将在加载 JAR 站点时连接验证）"
                            )
                        };
                        store.remote_jar_bridge_status.set(msg.clone());
                        store.show_toast(&msg);
                    }
                    // Refresh sites reactive signal so site picker / search reflect newly enabled JAR sites
                    store.sites.update(|s| {
                        let cloned = s.clone();
                        *s = cloned;
                    });
                }
                Ok(Err((err, is_conflict, _rt_conn, actual_res))) => {
                    store.apply_bridge_mutation_error(
                        cfg_seq,
                        conn_gen,
                        true,
                        is_conflict,
                        "保存桥接配置失败",
                        &err,
                        actual_res,
                    );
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

        if self.privacy.busy.get_untracked() {
            self.show_toast("请等待当前操作完成");
            return;
        }
        self.privacy.busy.set(true);
        let store = *self;
        let rt = self.rt();
        store
            .webdav_sync_status
            .set("正在执行 WebDAV 增量合并同步...".to_string());

        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                if let Err(e) = save_webdav_config(&rt.storage, &cfg).await {
                    let _ = tx.send((None, Err(e.to_string())));
                    return;
                }
                let enabled = rt
                    .storage
                    .diagnostics_sharing_enabled()
                    .await
                    .unwrap_or(false);
                let client = WebDavSyncClient::default();
                let res = client
                    .sync_bidirectional(&rt.storage, &cfg, "omnibox-desktop")
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send((Some((cfg, enabled)), res));
            });

            let response = rx.await;
            store.privacy.busy.set(false);
            let Ok((saved, result)) = response else {
                store.privacy.saved_account(None, false);
                store.webdav_sync_status.set("同步中断，请重试".into());
                return;
            };
            if let Some((cfg, enabled)) = saved {
                store.privacy.saved_account(Some(&cfg), enabled);
            }
            match result {
                Ok(report) => {
                    let msg = privacy::sync_summary(&report);
                    store.webdav_sync_status.set(msg.clone());
                    store.show_toast(msg);
                    store.refresh_library();
                }
                Err(err) => {
                    let friendly = Self::humanize_error_message(&format!("WebDAV 同步失败：{err}"));
                    store.webdav_sync_status.set(friendly);
                    store.log_error("storage", &format!("WebDAV sync failed: {err}"));
                }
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
                        store
                            .update_error
                            .set(Some(Self::humanize_error_message(&format!(
                                "检查更新失败：{err}"
                            ))));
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
                self.update_download_progress
                    .set(Some(UpdateDownloadProgress {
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
                // A recheck can finish while the previous download is still in flight.
                if is_completed && store.update_check_result.with(|result| {
                    result.as_ref().is_some_and(|check| should_clear_download_progress_for_check(&snapshot, check))
                }) {
                    store.update_download_progress.set(None);
                    break;
                }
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

    fn invalidate_installer(&self, progress: &UpdateDownloadProgress) {
        let mut failed = progress.clone();
        mark_installer_invalid(&mut failed);
        self.update_download_progress.set(Some(failed));
        self.log_error("update", INSTALLER_INVALID);
    }

    fn installer_is_current(&self, progress: &UpdateDownloadProgress) -> bool {
        self.update_check_result.with(|result| {
            result
                .as_ref()
                .is_some_and(|check| !should_clear_download_progress_for_check(progress, check))
        })
    }

    /// Launches the downloaded & SHA-256-verified installer package via the OS default handler
    /// (macOS `.dmg` mount, Windows `.exe`/`.zip` open, Linux open).
    /// B02 security gate: refuses to launch any package without a trusted verified SHA-256 digest!
    pub fn open_downloaded_update(&self) {
        if self.opening_installer.get_untracked() {
            return;
        }
        let Some(progress) = self.update_download_progress.get_untracked() else {
            self.show_toast("尚未找到已下载的安装包");
            return;
        };
        if progress.state != UpdateDownloadState::Completed || progress.verified_sha256.is_none() {
            self.show_toast(
                "安装包未通过官方 SHA-256 校验，已禁止自动打开，请前往 GitHub Releases 核验",
            );
            return;
        }
        let Some(saved_path) = progress.saved_path.clone() else {
            self.invalidate_installer(&progress);
            return;
        };
        if !self.installer_is_current(&progress) {
            self.invalidate_installer(&progress);
            return;
        }
        if self.is_headless_runtime.get_untracked() {
            self.show_toast("已调用系统打开安装包");
            return;
        }
        let store = *self;
        store.opening_installer.set(true);
        store.show_toast("正在重新校验安装包…");
        self.spawn_app(async move {
            let to_verify = progress.clone();
            let verified = tokio_rt()
                .spawn(async move { core_update::verify_downloaded_installer(&to_verify).await })
                .await;
            store.opening_installer.set(false);
            if !store
                .update_download_progress
                .with(|current| current.as_ref() == Some(&progress))
            {
                return;
            }
            if !matches!(verified, Ok(Ok(()))) || !store.installer_is_current(&progress) {
                store.invalidate_installer(&progress);
                return;
            }
            match open_path(PathBuf::from(&saved_path)).await {
                Ok(()) => store.show_toast("已打开安装包，请按系统提示完成更新"),
                Err(err) => {
                    // HIG-21: Keep raw system/OS error in logs only; show calm recovery guidance
                    store.log_error("update", &format!("打开安装包失败：{err}"));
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
                // HIG-21: Keep raw system/OS error in logs only; show calm Chinese fallback
                store.log_error("update", &format!("无法定位安装包目录：{err}"));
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
            .with(|r| {
                r.as_ref()
                    .map(|info| resolve_routed_browser_url(info, selected_route))
            })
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
    if has_trusted_sha && let Some(ref asset) = info.asset {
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

const INSTALLER_INVALID: &str = "安装包已丢失、变更或校验失败，请重新下载";

fn mark_installer_invalid(progress: &mut UpdateDownloadProgress) {
    progress.state = UpdateDownloadState::Failed;
    progress.saved_path = None;
    progress.computed_sha256 = None;
    progress.verified_sha256 = None;
    progress.cache_hit = false;
    progress.status_message = INSTALLER_INVALID.into();
    progress.error = Some(INSTALLER_INVALID.into());
}

fn should_clear_download_progress_for_check(
    existing: &UpdateDownloadProgress,
    new_result: &UpdateCheckResult,
) -> bool {
    match existing.state {
        UpdateDownloadState::Failed | UpdateDownloadState::Cancelled => true,
        UpdateDownloadState::Completed => {
            let Some(asset) = &new_result.asset else {
                return true;
            };
            if asset.name != existing.asset_name {
                return true;
            }
            match (&asset.sha256, &existing.verified_sha256) {
                (Some(expected), Some(verified)) => !core_update::normalize_sha256_hex(expected)
                    .is_ok_and(|digest| digest.eq_ignore_ascii_case(verified)),
                (None, None) => false,
                _ => true,
            }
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
mod playback_regressions;

#[cfg(test)]
mod playback_preference_tests {
    use super::*;

    use nsh_core::MountItem;
    use nsh_engine::{App as EngineApp, EngineConfig, Root};

    pub(super) fn fixture(id: &str) -> (PlaybackSession, PlayableStream) {
        (
            PlaybackSession {
                site_key: "site".into(),
                vod_id: id.into(),
                title: id.into(),
                poster: None,
                play_flag: "hd".into(),
                episode_index: 0,
                episode_name: "1".into(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            },
            PlayableStream {
                url: format!("https://media.invalid/{id}.mp4"),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            },
        )
    }

    pub(super) fn check_harness(config: EngineConfig) {
        let (_engine, batches) = nsh_testing::start(config).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while std::time::Instant::now() < deadline {
            let Ok(batch) =
                batches.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            else {
                break;
            };
            if batch
                .items
                .iter()
                .any(|item| matches!(item, MountItem::Text {text, ..} if text.text == "verified"))
            {
                return;
            }
        }
        panic!("harness did not confirm the expected playback state");
    }

    #[component]
    fn StreamRaceHarness() -> impl IntoElement {
        let store = AppStore::new();
        let rt = store.rt();
        tokio_rt().block_on(async {
            let (a, source) = fixture("a");
            store.player_stream_url.set(source.url.clone());
            store.player_state.set(PlayerState::Playing);
            rt.player
                .lock()
                .await
                .load_vod(a, source, 0, 123_000)
                .await
                .unwrap();
            let old = rt.commit_vod_stream_claim();
            assert!(store.publish_vod_identity(old, "site", "a"));
            let switch = store.begin_stream_switch();
            let (b, next) = fixture("b");
            let mut ctrl = rt.player.lock().await;
            ctrl.load_vod(b, next, 4_000, 45_000).await.unwrap();
            let new = rt.commit_vod_stream_claim();
            let initial_output = (ctrl.rate(), ctrl.volume(), ctrl.is_muted());
            drop(ctrl);
            // Hold publication until the FIFO has processed stale commands. This is the
            // same window as a slow list_history after the controller already loaded B.
            store.on_native_video_progress(55.0, 123.0);
            store.on_native_video_load(123.0);
            store.on_native_video_buffer(true);
            store.on_native_video_end();
            store.on_native_video_error("retired");
            store.seek_to_ms(42_000);
            store.toggle_play_pause();
            drop(switch);
            assert!(store.displayed_stream_gen().is_none());
            store.seek_relative(20_000);
            store.toggle_play_pause();
            store.set_playback_rate(1.5);
            store.adjust_volume(-20);
            store.toggle_mute();
            store.add_external_subtitle_url("https://example.org/retired.srt".into());
            assert!(store.player_subtitles.with_untracked(Vec::is_empty));
            assert_eq!(store.player_state.get_untracked(), PlayerState::Playing);
            assert_eq!(store.player_position_ms.get_untracked(), 0);
            for generation in [old, new] {
                let series = Some(("site".to_string(), "a".to_string()));
                rt.playback_cmd_tx
                    .send(PlaybackCommand::ProgressTick {
                        series: series.clone(),
                        stream_gen: generation,
                        update: ProgressUpdate::Tick(55_000, 123_000),
                    })
                    .unwrap();
                rt.playback_cmd_tx
                    .send(PlaybackCommand::Seek {
                        series: series.clone(),
                        stream_gen: generation,
                        target_ms: 42_000,
                        op_seq: 1,
                        history_limit: 1,
                        reply: oneshot::channel().0,
                    })
                    .unwrap();
                rt.playback_cmd_tx
                    .send(PlaybackCommand::SetPaused {
                        replay: false,
                        series,
                        stream_gen: generation,
                        paused: true,
                        op_seq: 2,
                        history_limit: 1,
                        reply: oneshot::channel().0,
                    })
                    .unwrap();
            }
            rt.drain_playback_queue().await;
            let ctrl = rt.player.lock().await;
            assert_eq!(ctrl.state(), PlayerState::Playing);
            assert_eq!((ctrl.position_ms(), ctrl.duration_ms()), (4_000, 45_000));
            assert_eq!(
                (ctrl.rate(), ctrl.volume(), ctrl.is_muted()),
                initial_output
            );
            drop(ctrl);
            let saved = rt.storage.get_history("site", "b").await.unwrap().unwrap();
            assert_eq!((saved.position_ms, saved.duration_ms), (4_000, 45_000));
            assert!(store.publish_vod_identity(new, "site", "b"));
            assert_eq!(store.displayed_stream_gen(), Some(new));
        });
        text("verified")
    }

    #[test]
    fn committed_b_rejects_retired_a_progress_seek_pause_before_publication() {
        check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
            StreamRaceHarness,
        >())));
    }

    #[component]
    fn LiveClockHarness() -> impl IntoElement {
        let store = AppStore::new();
        let rt = store.rt();
        store.live_epg_is_demo.set(true);
        let demo = Some("http://127.0.0.1:8181/config.json");
        let api = "http://127.0.0.1:8181/cms/json";
        let (mut episode, stream) = fixture("short");
        episode.intro_skip_ms = 90_000;
        let duration = demo_vod_duration(demo, api, &stream.url);
        assert_eq!(duration, 0);
        assert_eq!(
            demo_vod_duration(demo, api, "https://cdn.example.com/santi/01.m3u8"),
            2_700_000
        );
        assert_eq!(
            demo_vod_duration(None, api, "https://cdn.example.com/santi/01.m3u8"),
            0
        );
        tokio_rt().block_on(async {
            rt.player
                .lock()
                .await
                .load_vod(episode, stream, 0, duration)
                .await
                .unwrap();
            let gen_a = rt.commit_vod_stream_claim();
            store.publish_vod_identity(gen_a, "site", "short");
            store.player_intro_skip_ms.set(90_000);
            store.on_native_video_load(45.0);
            assert_eq!(store.player_position_ms.get_untracked(), 0);
            assert!(store.player_intro_skip_applied.get_untracked());
            let saved = rt
                .storage
                .get_history("site", "short")
                .await
                .unwrap()
                .unwrap();
            assert_eq!((saved.position_ms, saved.duration_ms), (0, 0));
            for channel in ["one", "two"] {
                let mut ctrl = rt.player.lock().await;
                let request = rt.begin_live_request();
                let (generation, _) = rt.try_claim_live_load(0, request).unwrap();
                ctrl.load_live(fixture(channel).1).unwrap();
                drop(ctrl);
                store.player_is_live.set(true);
                store.player_ui_series_key.set(None);
                store.player_ui_stream_gen.set(generation);
                assert_eq!(store.displayed_stream_gen(), Some(generation));
                for state in [
                    PlayerState::Buffering,
                    PlayerState::Playing,
                    PlayerState::Error("offline".into()),
                ] {
                    let mut ctrl = rt.player.lock().await;
                    let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
                        panic!()
                    };
                    backend.state = state.clone();
                    drop(ctrl);
                    let (reply, rx) = oneshot::channel();
                    rt.playback_cmd_tx
                        .send(PlaybackCommand::PollMpvClock {
                            stream_gen: generation,
                            status_only: false,
                            reply,
                        })
                        .unwrap();
                    let (_, _, actual, _) = rx.await.unwrap();
                    store.apply_live_clock_state(actual);
                    assert_eq!(store.player_state.get_untracked(), state);
                }
            }
            assert_eq!(rt.storage.list_history(10, 0).await.unwrap().len(), 1);
        });
        text("verified")
    }

    #[test]
    fn loopback_epg_does_not_extend_short_vod_and_live_channel_clocks_are_isolated() {
        check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
            LiveClockHarness,
        >())));
    }

    #[component]
    fn SubtitleRenewalHarness() -> impl IntoElement {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let store = AppStore::new();
        let rt = store.rt();
        let (session, source) = fixture("slow");
        tokio_rt().block_on(async {
            rt.player
                .lock()
                .await
                .load_vod(session, source, 0, 30_000)
                .await
                .unwrap();
        });
        store.publish_vod_identity(rt.commit_vod_stream_claim(), "site", "slow");
        let listener = tokio_rt()
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let url = format!(
            "http://{}/test.srt?sig=kept",
            listener.local_addr().unwrap()
        );
        let (first, ready) = oneshot::channel();
        tokio_rt().spawn(async move {
            let mut first = Some(first);
            for i in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = socket.read(&mut buf).await.unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).contains("/test.srt?sig=kept"));
                if i == 0 {
                    first.take().unwrap().send(()).unwrap();
                    tokio_rt().spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        drop(socket);
                    });
                } else {
                    let body = "1\n00:00:01,000 --> 00:00:02,000\nrenewed\n";
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                }
            }
        });
        store.add_external_subtitle_url(url.clone());
        let selection = store.subtitle_selection_seq.get_untracked();
        store.add_external_subtitle_url("file:///invalid".into());
        assert_eq!(store.subtitle_selection_seq.get_untracked(), selection);
        store.spawn_app(async move {
            ready.await.unwrap();
            let (done, response) = oneshot::channel();
            tokio_rt().spawn(async move {
                let mut ctrl = rt.player.lock().await;
                ctrl.reload_vod(fixture("renewed").1, 0, 30_000)
                    .await
                    .unwrap();
                done.send(rt.commit_vod_stream_claim()).unwrap();
            });
            store.publish_vod_identity(response.await.unwrap(), "site", "slow");
            assert!(
                store
                    .strict_subtitle_urls
                    .with_untracked(|urls| urls.contains(&url))
            );
            store.retry_pending_subtitle_after_renewal();
            assert!(store.subtitle_selection_seq.get_untracked() > selection);
        });
        text(move || {
            if store.player_subtitle_cues.with(|cues| !cues.is_empty()) {
                "verified"
            } else {
                "loading"
            }
        })
    }

    #[test]
    fn slow_subtitle_invalid_input_and_ticket_renewal_retain_signed_selection() {
        check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
            SubtitleRenewalHarness,
        >())));
    }

    #[test]
    fn background_pause_is_opt_in_for_resume_and_respects_native_controls() {
        for user_paused in [false, true] {
            for audio in [false, true] {
                for native in [false, true] {
                    assert_eq!(
                        should_pause_ios_playback(user_paused, audio, native),
                        !user_paused && !audio && !native
                    );
                }
            }
        }
        for raw in [None, Some("junk"), Some("false"), Some("0")] {
            assert!(!parse_bool_kv(raw, false));
        }
        assert!(parse_bool_kv(Some("1"), false));
    }

    #[test]
    fn subtitle_links_require_http_and_hide_query_strings_in_track_names() {
        for invalid in [
            "",
            "https://",
            "file:///subtitle.srt",
            "http:missing",
            "ftp://a/b",
            "https://bad host/file",
        ] {
            assert!(external_subtitle_track(invalid).is_none(), "{invalid}");
        }
        let track =
            external_subtitle_track(" https://s.example/中文.srt?redirect=/other#key ").unwrap();
        assert_eq!(track.name, "中文.srt");
        assert!(track.url.contains("?redirect=/other"));
        assert_eq!(
            external_subtitle_track("HTTP://s.example/").unwrap().name,
            "网络字幕"
        );
    }

    #[test]
    fn sqlite_series_markers_and_background_preference_round_trip() {
        tokio_rt().block_on(async {
            let storage = Storage::open_in_memory().unwrap();
            let key = series_skip_marker_key("site", "vod");
            assert_eq!(key, "skip_markers::site::vod");
            assert_eq!(parse_skip_markers(Some("bad\n-1")), (0, 0));
            storage
                .set_kv(KV_PLAYER_BACKGROUND_PLAYBACK, "true")
                .await
                .unwrap();
            assert!(parse_bool_kv(
                storage
                    .get_kv(KV_PLAYER_BACKGROUND_PLAYBACK)
                    .await
                    .unwrap()
                    .as_deref(),
                false
            ));
            storage
                .set_kv(&key, encode_skip_markers(12_345, 6_789))
                .await
                .unwrap();
            assert_eq!(
                load_skip_markers(&storage, "site", "vod", None).await,
                (12_345, 6_789)
            );
            assert_eq!(
                load_skip_markers(&storage, "other", "vod", None).await,
                (0, 0)
            );
            assert_eq!(
                load_skip_markers(&storage, "site", "another", None).await,
                (0, 0)
            );
            storage
                .set_kv(&key, encode_skip_markers(0, 0))
                .await
                .unwrap();
            assert_eq!(
                load_skip_markers(&storage, "site", "vod", None).await,
                (0, 0)
            );
        });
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
            verified_sha256: newer_result.asset.as_ref().unwrap().sha256.clone(),
            ..Default::default()
        };
        assert!(!should_clear_download_progress_for_check(
            &completed_same,
            &newer_result
        ));
        let mut replaced = newer_result.clone();
        replaced.asset.as_mut().unwrap().sha256 = Some("f".repeat(64));
        assert!(should_clear_download_progress_for_check(
            &completed_same,
            &replaced
        ));
        replaced.asset.as_mut().unwrap().sha256 = None;
        assert!(should_clear_download_progress_for_check(
            &completed_same,
            &replaced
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
    fn invalid_installer_releases_the_completed_state_for_retry() {
        let mut progress = UpdateDownloadProgress {
            state: UpdateDownloadState::Completed,
            saved_path: Some("deleted.dmg".into()),
            computed_sha256: Some("d".repeat(64)),
            verified_sha256: Some("d".repeat(64)),
            cache_hit: true,
            ..Default::default()
        };
        mark_installer_invalid(&mut progress);
        assert_eq!(progress.state, UpdateDownloadState::Failed);
        assert!(progress.saved_path.is_none() && progress.verified_sha256.is_none());
        assert!(!progress.cache_hit && progress.computed_sha256.is_none());
        assert_eq!(progress.error.as_deref(), Some(INSTALLER_INVALID));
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
                            history_limit: _,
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
                            let _ = reply.send((
                                applied,
                                c.state(),
                                c.position_ms(),
                                Ok(Vec::new()),
                                None,
                                Vec::new(),
                            ));
                        }
                        PlaybackCommand::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                        _ => {}
                    }
                }
            });

            let (b_tx, _b_rx) = mpsc::unbounded_channel::<BridgeOp>();
            let runtime = Arc::new(StoreRuntime {
                storage,
                logs,
                epg_cache: Arc::new(EpgCache::new()),
                epg_templates: std::sync::Mutex::new(Vec::new()),
                epg_commit_lock: std::sync::Mutex::new(()),
            channel_lookup: std::sync::Mutex::default(),
                player,
                playback_cmd_tx: tx,
                transport_op_seq: std::sync::atomic::AtomicU64::new(0),
            seek_op_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_pause_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_paused: Arc::default(),
                latest_intent_seek_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_pos_ms: std::sync::atomic::AtomicU64::new(0),
                vod_exit_gen: std::sync::atomic::AtomicU64::new(0),
                stream_gen,
                history_commit_lock: Arc::new(AsyncMutex::new(())),
                unsaved_ui_rx: std::sync::Mutex::new(None),
                progress_guard: NativeProgressGuard::new(),
                media_proxy: None,
                backend_name: "headless".to_string(),
                demo_url: AsyncMutex::new(None),
                lan_push_handle: AsyncMutex::new(None),
                lan_push_gen: std::sync::atomic::AtomicU64::new(0),
                lan_push_keep_bg: std::sync::Mutex::new(None),
                bridge_op_tx: b_tx,
                bridge_config_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                bridge_runtime_lock: Arc::new(std::sync::Mutex::new(BridgeRuntimeState::default())),
                spider_pool: Arc::new(std::sync::Mutex::new(SpiderPoolState::default())),
                storage_open_warning: None,
                repo_gen: std::sync::atomic::AtomicU64::new(1),
                play_seq: std::sync::atomic::AtomicU64::new(0),
            active_switches: std::sync::Mutex::default(),
            output_suspended: Arc::default(),
            #[cfg(test)]
            resolve_gate: std::sync::Mutex::new(None),
            #[cfg(test)]
            publication_gate: std::sync::Mutex::new(None),
                live_lifecycle: std::sync::Mutex::new(LiveLifecycleState::default()),
                live_catalog_seq: std::sync::atomic::AtomicU64::new(0),
            catalog_cancel: std::sync::Mutex::default(),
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
                pending_jar_qr_polls: std::sync::Mutex::new(Vec::new()),
                unsaved_histories: Arc::new(std::sync::Mutex::new(UnsavedHistoryStore::default())),
                native_control_probe: default_native_control_probe(),
            physical_pause_epoch: std::sync::atomic::AtomicU64::new(0),
            native_force_pause: default_native_force_pause(),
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
                    history_limit: 50,
                    reply: ptx,
                })
                .unwrap();
            let (applied, state_after, _, _, _, _) = prx.await.unwrap();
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
                    let before = runtime.current_stream_gen();
                    let (err, gb) = runtime.commit_live_load(1, seq_b_fail, || ctrl.load_live(PlayableStream {
                        url: "".into(), headers: HashMap::new(), subtitles: Vec::new(),
                        danmaku: Vec::new(), is_live: true,
                    }).map_err(|e|e.to_string())).unwrap();
                    assert!(err.is_err());
                    assert!(ctrl.current_stream().is_some_and(|s| s.is_live));
                    assert_eq!(before, gb);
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
                        history_limit: 50,
                        reply: ftx,
                    })
                    .unwrap();
                let (fail_applied, fail_state, _, _, _, _) = frx.await.unwrap();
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
                        history_limit: 50,
                        reply: vtx,
                    })
                    .unwrap();
                let (v_applied, v_state, _, _, _, _) = vrx.await.unwrap();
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
                    history_limit: 50,
                    reply: stx,
                })
                .unwrap();
            let (stale_applied, _, _, _, _, _) = srx.await.unwrap();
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
            let first_lookup = runtime.begin_channel_lookup();
            let superseded = runtime.begin_channel_lookup();
            assert!(first_lookup.is_cancelled());
            assert!(!superseded.is_cancelled());
            let epoch_a = runtime.commit_epg_snapshot(PreparedEpgSnapshot {
                templates: vec![format!("http://{epg_addr}/epg?ch={{name}}&date={{date}}")],
                xmltv_payload: None,
            });
            assert!(superseded.is_cancelled());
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
                remote_guard.cancel.run(fetch_playlist_with_headers(&remote_url, None, &HashMap::new(), Duration::from_secs(5))).await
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
            let cancelled = tokio::time::timeout(Duration::from_secs(1), remote_fetch)
                .await.expect("superseded request should stop before the server responds").unwrap();
            assert!(cancelled.unwrap_err().to_string().contains("cancelled"));
            pl_release.notify_waiters();
            let (_, pending) = runtime.begin_live_catalog_load();
            runtime.cancel_live_catalog();
            assert!(pending.cancel.is_cancelled());
            assert!(!runtime.live_catalog_loading.load(std::sync::atomic::Ordering::Acquire));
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

    #[test]
    fn hig_round3_error_humanization_and_loopback_rejection() {
        // HIG-21: Storage errors map to clear Chinese storage copy; unknown short/raw technical
        // ASCII errors (including after a Chinese prefix!) never leak verbatim to UI.
        assert_eq!(
            AppStore::humanize_error_message("SQLITE_BUSY"),
            "本地数据读取或保存受限，请稍后重试"
        );
        assert_eq!(
            AppStore::humanize_error_message("ECONNRESET"),
            "网络连接异常，请检查网络或切换线路后重试"
        );
        assert_eq!(
            AppStore::humanize_error_message("读取观看历史失败：EACCES"),
            "读取观看历史失败：本地权限受限，请检查系统存储或访问权限后重试"
        );
        assert_eq!(
            AppStore::humanize_error_message("打开安装包失败：ENOENT"),
            "打开安装包失败：目标文件不存在或已移动，请重新操作"
        );
        assert_eq!(
            AppStore::humanize_error_message("读取观看历史失败：FOOBAR_INTERNAL_42"),
            "读取观看历史失败，请稍后重试或切换其他来源"
        );
        assert_eq!(
            AppStore::humanize_error_message("FOOBAR_INTERNAL_42"),
            "操作未能完成，请稍后重试"
        );
        assert_eq!(
            AppStore::humanize_error_message("invalid utf-8 sequence of 1 bytes"),
            "返回内容格式异常，请尝试切换其他来源或检查配置地址"
        );
        // Recognized network / timeout / DNS / TLS categories still yield helpful Chinese guidance.
        assert!(AppStore::humanize_error_message("request timed out after 10s").contains("超时"));
        assert!(AppStore::humanize_error_message("HTTP 502 Bad Gateway").contains("暂时不可用"));
        // Clean Chinese user messages pass through unchanged.
        assert_eq!(
            AppStore::humanize_error_message("读取观看历史失败，请检查存储后重试"),
            "读取观看历史失败，请检查存储后重试"
        );
        // Mixed Chinese + raw Rust/HTTP diagnostics are scrubbed safely without leaking raw internals.
        assert_eq!(
            AppStore::humanize_error_message("导入失败：reqwest::Error hyper connection refused"),
            "导入失败：网络连接异常，请检查网络或切换线路后重试"
        );

        // HIG-52: Verify real LAN push server allows loopback ONLY when explicitly opted in,
        // and when `allow_loopback = false`, either returns a non-loopback LAN address or rejects
        // with `"loopback_only"` (never returning `127.0.0.1`!).
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (tx1, _rx1) = mpsc::unbounded_channel();
            let demo = lan_push::start_lan_push_server(
                tx1,
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                true,
            )
            .await
            .unwrap();
            assert!(demo.url.starts_with("http://"));
            demo.stop();

            let (tx2, _rx2) = mpsc::unbounded_channel();
            match lan_push::start_lan_push_server(
                tx2,
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                false,
            )
            .await
            {
                Ok(handle) => {
                    assert!(
                        !handle.url.contains("://127.0.0.1")
                            && !handle.url.contains("://localhost"),
                        "allow_loopback=false must never advertise loopback URL: {}",
                        handle.url
                    );
                    handle.stop();
                }
                Err(err) => {
                    assert_eq!(err, "loopback_only");
                }
            }
        });
    }

    #[test]
    fn r4_hig_01_08_and_r5_hig_02_04_10_hig_23_bridge_fifo_fencing_and_validation() {
        let _global_bridge_guard = BRIDGE_GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r6_bridge_test_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let db_path = tmp.join("test.db");
            let storage = Storage::open(&db_path).unwrap();
            let logs = RollingLogStore::open(tmp.join("test.log")).unwrap();
            let player = Arc::new(AsyncMutex::new(PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(storage.clone()),
            )));
            let (tx, _rx) = mpsc::unbounded_channel::<PlaybackCommand>();
            let bridge_config_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let bridge_runtime_lock = Arc::new(std::sync::Mutex::new(BridgeRuntimeState::default()));
            let spider_pool = Arc::new(std::sync::Mutex::new(SpiderPoolState::default()));
            let bridge_op_tx = StoreRuntime::spawn_bridge_worker(
                &tokio::runtime::Handle::current(),
                storage.clone(),
                Arc::clone(&bridge_config_seq),
                Arc::clone(&bridge_runtime_lock),
                Arc::clone(&spider_pool),
            );
            let runtime = Arc::new(StoreRuntime {
                storage: storage.clone(),
                logs,
                epg_cache: Arc::new(EpgCache::new()),
                epg_templates: std::sync::Mutex::new(Vec::new()),
                epg_commit_lock: std::sync::Mutex::new(()),
            channel_lookup: std::sync::Mutex::default(),
                player,
                playback_cmd_tx: tx,
                transport_op_seq: std::sync::atomic::AtomicU64::new(0),
            seek_op_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_pause_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_paused: Arc::default(),
                latest_intent_seek_seq: std::sync::atomic::AtomicU64::new(0),
                latest_intent_pos_ms: std::sync::atomic::AtomicU64::new(0),
                vod_exit_gen: std::sync::atomic::AtomicU64::new(0),
                stream_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                history_commit_lock: Arc::new(AsyncMutex::new(())),
                unsaved_ui_rx: std::sync::Mutex::new(None),
                progress_guard: NativeProgressGuard::new(),
                media_proxy: None,
                backend_name: "headless".to_string(),
                demo_url: AsyncMutex::new(None),
                lan_push_handle: AsyncMutex::new(None),
                lan_push_gen: std::sync::atomic::AtomicU64::new(0),
                lan_push_keep_bg: std::sync::Mutex::new(None),
                bridge_op_tx,
                bridge_config_seq,
                bridge_runtime_lock,
                spider_pool,
                storage_open_warning: None,
                repo_gen: std::sync::atomic::AtomicU64::new(1),
                play_seq: std::sync::atomic::AtomicU64::new(0),
            active_switches: std::sync::Mutex::default(),
            output_suspended: Arc::default(),
            #[cfg(test)]
            resolve_gate: std::sync::Mutex::new(None),
            #[cfg(test)]
            publication_gate: std::sync::Mutex::new(None),
                live_lifecycle: std::sync::Mutex::new(LiveLifecycleState::default()),
                live_catalog_seq: std::sync::atomic::AtomicU64::new(0),
            catalog_cancel: std::sync::Mutex::default(),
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
                pending_jar_qr_polls: std::sync::Mutex::new(Vec::new()),
                native_control_probe: default_native_control_probe(),
            physical_pause_epoch: std::sync::atomic::AtomicU64::new(0),
            native_force_pause: default_native_force_pause(),
                unsaved_histories: Arc::new(std::sync::Mutex::new(UnsavedHistoryStore::default())),
            });

            let run_save = |rt_ref: &StoreRuntime, raw_url: &str, raw_pin: &str| {
                let (cu, co) = core_spider::parse_and_normalize_bridge_url(raw_url).unwrap();
                let cfg_seq = rt_ref
                    .bridge_config_seq
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                    + 1;
                let conn_gen = rt_ref.begin_bridge_connect_intent();
                let (reply_tx, reply_rx) = oneshot::channel();
                rt_ref
                    .bridge_op_tx
                    .send(BridgeOp::Save {
                        canonical_url: cu,
                        canonical_origin: co,
                        raw_pin: raw_pin.to_string(),
                        cfg_seq,
                        conn_gen,
                        reply: reply_tx,
                    })
                    .unwrap();
                reply_rx
            };

            // 1. R5-HIG-04: Uppercase HTTPS:// matches https:// same node & preserves PIN; invalid schemes rejected!
            let (u1, has_pin1, conn1, auto_clr1) =
                run_save(&runtime, "https://192.168.1.8:9978/t4", "123456")
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(u1, "https://192.168.1.8:9978/t4");
            assert!(has_pin1 && conn1 && !auto_clr1);
            assert_eq!(core_spider::remote_jar_bridge().unwrap().pin, "123456");

            let (u2, has_pin2, _conn2, auto_clr2) =
                run_save(&runtime, "HTTPS://192.168.1.8:9978/t4/", "")
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(u2, "https://192.168.1.8:9978/t4");
            assert!(
                has_pin2 && !auto_clr2,
                "uppercase HTTPS:// for same node must preserve PIN"
            );
            assert_eq!(core_spider::remote_jar_bridge().unwrap().pin, "123456");

            for bad in [
                "ftp://192.168.1.8:9978/t4",
                "file:/etc/passwd",
                "http:/192.168.1.8:9978",
                "http:///192.168.1.8:9978",
                "javascript:alert(1)",
                "not a url",
                "not-a-url",
                "http://user:pass@192.168.1.8:9978/t4",
            ] {
                assert!(
                    core_spider::parse_and_normalize_bridge_url(bad).is_err(),
                    "invalid bridge URL `{bad}` must be rejected before any write"
                );
            }

            // 2. R4-HIG-01: Cross-node host/port/scheme/path with blank PIN atomically clears A's PIN!
            for foreign in [
                "https://192.168.1.9:9978/t4",
                "https://192.168.1.8:9979/t4",
                "http://192.168.1.8:9978/t4",
                "https://192.168.1.8:9978/other",
            ] {
                run_save(&runtime, "https://192.168.1.8:9978/t4", "123456")
                    .await
                    .unwrap()
                    .unwrap();
                let (_ub, has_pin_b, _cb, auto_clr_b) =
                    run_save(&runtime, foreign, "").await.unwrap().unwrap();
                assert!(!has_pin_b && auto_clr_b);
                assert!(core_spider::remote_jar_bridge().unwrap().pin.is_empty());
            }

            // 3. HIG-23: ClearPin followed immediately by a REAL failing Save (query_only=ON) ->
            // ClearPin UNCONDITIONALLY revokes runtime PIN & spider pool even though bridge_config_seq advanced!
            run_save(&runtime, "http://192.168.1.8:9978/t4", "7777")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(core_spider::remote_jar_bridge().unwrap().pin, "7777");
            let clr_cfg = runtime
                .bridge_config_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            let clr_conn = runtime.current_bridge_conn_gen();
            let (clr_tx, clr_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::ClearPin {
                    cfg_seq: clr_cfg,
                    expected_conn_gen: clr_conn,
                    reply: clr_tx,
                })
                .unwrap();
            // Immediately simulate a subsequent Save advancing bridge_config_seq before ClearPin runs
            runtime
                .bridge_config_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let (reconn, _same_conn, read_err) = clr_rx.await.unwrap().unwrap();
            assert!(!reconn && read_err.is_none());
            assert!(
                core_spider::remote_jar_bridge().is_none(),
                "HIG-23: deleted PIN MUST be revoked from runtime even when a newer Save is queued"
            );

            // 3b. R6-HIG-03 (P0): Seed Node A ("1111"), simulate SQLite write failure (query_only=ON)
            // while recovery read succeeds -> Save(B, "2222") returns Err with disk truth A, preserving
            // draft (B, "2222") so direct retry after recovery writes (B, "2222") and NEVER pairs A with "2222"!
            run_save(&runtime, "http://192.168.1.8:9978/t4", "1111")
                .await
                .unwrap()
                .unwrap();
            storage.set_query_only_for_test(true).await.unwrap();
            let fail_save_res = run_save(&runtime, "http://192.168.1.77:9978/t4", "2222")
                .await
                .unwrap();
            assert!(fail_save_res.is_err(), "query_only=ON must fail Save write");
            if let Err((_e, is_conflict, _rt_conn, Ok((disk_u, disk_p, _)))) = fail_save_res {
                assert!(!is_conflict);
                assert_eq!(disk_u, "http://192.168.1.8:9978/t4");
                assert_eq!(disk_p.as_deref(), Some("1111"));
            } else {
                panic!("expected write error with successful recovery read of Node A");
            }
            storage.set_query_only_for_test(false).await.unwrap();
            // Direct retry using preserved draft pair (B, "2222") writes B + "2222" cleanly!
            let (retry_u, retry_hp, _, _) =
                run_save(&runtime, "http://192.168.1.77:9978/t4", "2222")
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(retry_u, "http://192.168.1.77:9978/t4");
            assert!(retry_hp);
            assert_eq!(
                core_spider::remote_jar_bridge().unwrap().base_url,
                "http://192.168.1.77:9978/t4"
            );
            assert_eq!(core_spider::remote_jar_bridge().unwrap().pin, "2222");

            // 4. R4-HIG-08: Disconnect acquires the SAME mutex as Save publication, AND spider_pool.gen
            // prevents a stale spider built before Disconnect from being inserted back into the pool!
            let slow_rx = run_save(&runtime, "http://192.168.1.10:9978/t4", "8888");
            let _disc_gen = runtime.disconnect_bridge_runtime_atomic();
            let (_u_slow, _hp_slow, connected_slow, _) = slow_rx.await.unwrap().unwrap();
            assert!(
                !connected_slow,
                "R4-HIG-08: Save superseded by Disconnect must not reconnect"
            );
            assert!(core_spider::remote_jar_bridge().is_none());

            // Verify spider_pool generation fence: capture gen before clear, then clear, then verify
            // stale generation cannot insert into spider_pool!
            let stale_gen = runtime.spider_pool.lock().unwrap().pool_gen;
            runtime.clear_spider_pool();
            let cur_gen = runtime.spider_pool.lock().unwrap().pool_gen;
            assert_ne!(stale_gen, cur_gen);
            assert!(runtime.spider_pool.lock().unwrap().engines.is_empty());

            // 5. R5-HIG-10: Enqueue Save(A, "9999") then Forget -> FIFO order guarantees Forget wins
            // on disk and cold reopen sees EMPTY config!
            let save_before_forget = run_save(&runtime, "http://192.168.1.11:9978/t4", "9999");
            let _f_cfg = runtime
                .bridge_config_seq
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            let f_conn = runtime.disconnect_bridge_runtime_atomic();
            let (f_tx, f_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::Forget {
                    conn_gen: f_conn,
                    reply: f_tx,
                })
                .unwrap();
            let _ = save_before_forget.await.unwrap();
            f_rx.await.unwrap().unwrap();
            let (bar_tx, bar_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::Barrier { reply: bar_tx })
                .unwrap();
            bar_rx.await.unwrap();

            let reopened = Storage::open(&db_path).unwrap();
            let (disk_u, disk_p, disk_pu) =
                AppStore::read_persisted_bridge_state_from(&reopened)
                    .await
                    .unwrap();
            assert!(
                disk_u.is_empty() && disk_p.is_none() && disk_pu.is_none(),
                "R5-HIG-10: Save followed by Forget must leave reopened DB completely empty"
            );

            // 6. R5-HIG-02: Legacy record with URL + PIN and NO `remote_jar_bridge_pin_url` must
            // NEVER self-attest or auto-connect on startup Load!
            storage
                .apply_kv_batch(&[
                    KvBatchOp::SetPlain(
                        "remote_jar_bridge_url".to_string(),
                        "http://192.168.1.20:9978/t4".to_string(),
                    ),
                    KvBatchOp::SetSecret("remote_jar_bridge_pin".to_string(), "4321".to_string()),
                ])
                .await
                .unwrap();
            assert!(!AppStore::pin_belongs_to_bridge_node(
                None,
                "http://192.168.1.20:9978/t4"
            ));
            let load_cfg = runtime
                .bridge_config_seq
                .load(std::sync::atomic::Ordering::Acquire);
            let load_conn = runtime.current_bridge_conn_gen();
            let (load_tx, load_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::Load {
                    expected_cfg_seq: load_cfg,
                    expected_conn_gen: load_conn,
                    reply: load_tx,
                })
                .unwrap();
            let outcome = load_rx.await.unwrap();
            assert!(
                matches!(outcome, BridgeLoadOutcome::NeedsLegacyBinding { ref url } if url == "http://192.168.1.20:9978/t4"),
                "R5-HIG-02: unbound legacy PIN must fail closed and require explicit confirmation, got {outcome:?}"
            );
            assert!(
                core_spider::remote_jar_bridge().is_none(),
                "R5-HIG-02: unbound legacy PIN must stay disconnected on startup"
            );

            // 7. R5-HIG-02 (Round 6): Conflicting non-empty `remote_jar_bridge_pin_url` returns
            // `BindingConflict` (NOT `NeedsLegacyBinding`) and undecryptable ciphertext returns `ReadFailed`!
            storage
                .apply_kv_batch(&[
                    KvBatchOp::SetPlain(
                        "remote_jar_bridge_url".to_string(),
                        "http://192.168.1.20:9978/t4".to_string(),
                    ),
                    KvBatchOp::SetSecret("remote_jar_bridge_pin".to_string(), "4321".to_string()),
                    KvBatchOp::SetPlain(
                        "remote_jar_bridge_pin_url".to_string(),
                        "http://192.168.1.99:9978/t4".to_string(),
                    ),
                ])
                .await
                .unwrap();
            let (c_tx, c_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::Load {
                    expected_cfg_seq: runtime
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire),
                    expected_conn_gen: runtime.current_bridge_conn_gen(),
                    reply: c_tx,
                })
                .unwrap();
            let conflict_out = c_rx.await.unwrap();
            assert!(
                matches!(conflict_out, BridgeLoadOutcome::BindingConflict { .. }),
                "R5-HIG-02: mismatched non-empty binding must return BindingConflict, got {conflict_out:?}"
            );
            // R5-HIG-02 + R8-HIG-08: Blank-PIN Save on the SAME conflicted disk URL MUST fail closed,
            // MUST NOT silently delete the persisted PIN, AND MUST mark `is_validation_conflict = true`
            // so the UI does NOT contradictorily suggest "可直接重试"!
            let conflict_save = run_save(&runtime, "http://192.168.1.20:9978/t4", "")
                .await
                .unwrap();
            let (conflict_err, is_conflict, _, _) =
                conflict_save.expect_err("R5-HIG-02: blank-PIN Save on same conflicted URL must be blocked");
            assert!(is_conflict, "R8-HIG-08: binding conflict must set is_validation_conflict=true");
            let conflict_ui_msg = AppStore::format_bridge_mutation_error_status(
                "保存桥接配置失败",
                &conflict_err,
                true,
                is_conflict,
            );
            assert!(
                !conflict_ui_msg.contains("可直接重试"),
                "R8-HIG-08: conflict status must NOT tell user to retry unchanged blank PIN: {conflict_ui_msg}"
            );
            let transient_ui_msg = AppStore::format_bridge_mutation_error_status(
                "保存桥接配置失败",
                "database is locked",
                true,
                false,
            );
            assert!(
                transient_ui_msg.contains("可直接重试"),
                "R8-HIG-08: transient SQLite write error keeps retry guidance: {transient_ui_msg}"
            );
            let (_du, dp_still, dpu_still) = AppStore::read_persisted_bridge_state_from(&storage)
                .await
                .unwrap();
            assert_eq!(
                dp_still.as_deref(),
                Some("4321"),
                "R5-HIG-02: blocked blank-PIN Save must NOT delete conflicted PIN"
            );
            assert_eq!(
                dpu_still.as_deref(),
                Some("http://192.168.1.99:9978/t4")
            );

            // R7-HIG-04: Freshly configured bridge starts unverified, becomes verified ONLY after
            // matching live RPC mark for the EXACT `bridge_gen`, and resets immediately on disconnect
            // or same-(URL, PIN) reconnect!
            {
                core_spider::set_remote_jar_bridge(
                    Some("http://192.168.1.8:9978".to_string()),
                    Some("1234".to_string()),
                );
                let gen_a = core_spider::active_bridge_gen();
                assert!(!core_spider::is_active_bridge_verified());
                core_spider::mark_bridge_verified(gen_a, "http://192.168.1.8:9978/t4", "1234");
                assert!(core_spider::is_active_bridge_verified());
                // Reconnect to exact same URL + PIN bumps bridge_gen -> gen_a MUST NOT re-verify gen_b!
                core_spider::set_remote_jar_bridge(
                    Some("http://192.168.1.8:9978".to_string()),
                    Some("1234".to_string()),
                );
                assert!(!core_spider::is_active_bridge_verified());
                core_spider::mark_bridge_verified(gen_a, "http://192.168.1.8:9978/t4", "1234");
                assert!(!core_spider::is_active_bridge_verified());
                core_spider::set_remote_jar_bridge(None, None);
                assert!(!core_spider::is_active_bridge_verified());
            }

            // R8-HIG-01 (P0): Two-thread barrier concurrency test interleaving `publish_spider_under_lock_order`
            // vs `disconnect_bridge_runtime_atomic` + `BridgeOp::Save` -> MUST complete in bounded time
            // without AB-BA deadlock AND stale engine MUST NEVER enter `spider_pool` after Disconnect!
            let rt_conc_a = Arc::clone(&runtime);
            let rt_conc_b = Arc::clone(&runtime);
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let b1 = Arc::clone(&barrier);
            let b2 = Arc::clone(&barrier);
            let dummy_site = SiteConfig {
                key: "lock_order_site".to_string(),
                name: "LockOrder".to_string(),
                site_type: core_model::SiteType::Json,
                api: "https://example.com/api".to_string(),
                ext: None,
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
                filterable: false,
                weight: 0,
            };
            let dummy_engine =
                create_spider_with_storage(dummy_site, Duration::from_secs(3), None).unwrap();
            let t_pub = std::thread::spawn(move || {
                for i in 0..200u64 {
                    let (conn_before, pool_before) = {
                        let br = rt_conc_a
                            .bridge_runtime_lock
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let pool = rt_conc_a
                            .spider_pool
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        (br.conn_gen, pool.pool_gen)
                    };
                    b1.wait();
                    let _ = rt_conc_a.publish_spider_under_lock_order(
                        format!("k_{i}"),
                        Arc::clone(&dummy_engine),
                        pool_before,
                        conn_before,
                    );
                }
            });
            let t_disc = std::thread::spawn(move || {
                for _ in 0..200u64 {
                    b2.wait();
                    let _ = rt_conc_b.disconnect_bridge_runtime_atomic();
                }
            });
            t_pub.join().expect("R8-HIG-01: publisher thread must not deadlock");
            t_disc.join().expect("R8-HIG-01: disconnect thread must not deadlock");
            // Explicit deterministic check: once disconnect bumps conn_gen, stale engine is REJECTED!
            let (conn_snap, pool_snap) = {
                let br = runtime
                    .bridge_runtime_lock
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let pool = runtime
                    .spider_pool
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                (br.conn_gen, pool.pool_gen)
            };
            let _ = runtime.disconnect_bridge_runtime_atomic();
            let stale_site = SiteConfig {
                key: "stale_after_disc".to_string(),
                name: "Stale".to_string(),
                site_type: core_model::SiteType::Json,
                api: "https://example.com/stale".to_string(),
                ext: None,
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
                filterable: false,
                weight: 0,
            };
            let stale_eng =
                create_spider_with_storage(stale_site, Duration::from_secs(3), None).unwrap();
            assert!(
                runtime
                    .publish_spider_under_lock_order(
                        "stale_after_disc".to_string(),
                        stale_eng,
                        pool_snap,
                        conn_snap,
                    )
                    .is_err()
            );
            assert!(
                !runtime
                    .spider_pool
                    .lock()
                    .unwrap()
                    .engines
                    .contains_key("stale_after_disc")
            );

            storage
                .set_kv("remote_jar_bridge_pin", "enc:v1:corrupted_secret_blob")
                .await
                .unwrap();
            let (e_tx, e_rx) = oneshot::channel();
            runtime
                .bridge_op_tx
                .send(BridgeOp::Load {
                    expected_cfg_seq: runtime
                        .bridge_config_seq
                        .load(std::sync::atomic::Ordering::Acquire),
                    expected_conn_gen: runtime.current_bridge_conn_gen(),
                    reply: e_tx,
                })
                .unwrap();
            let corrupt_out = e_rx.await.unwrap();
            assert!(
                matches!(corrupt_out, BridgeLoadOutcome::ReadFailed(_)),
                "R5-HIG-02: undecryptable PIN ciphertext must fail closed as ReadFailed, got {corrupt_out:?}"
            );
            assert!(core_spider::remote_jar_bridge().is_none());

            // 8. R6-HIG-04: Bare Android host:port normalizes to `/t4`, while custom paths are preserved!
            let (bare_u, bare_o) =
                core_spider::parse_and_normalize_bridge_url("http://192.168.1.8:9978").unwrap();
            assert_eq!(bare_u, "http://192.168.1.8:9978/t4");
            assert_eq!(bare_o, "http://192.168.1.8:9978/t4");
            let (cust_u, _) =
                core_spider::parse_and_normalize_bridge_url("http://192.168.1.8:9978/custom/t4")
                    .unwrap();
            assert_eq!(cust_u, "http://192.168.1.8:9978/custom/t4");

            let _ = std::fs::remove_dir_all(&tmp);
        });
    }

    #[test]
    fn r6_hig_09_manual_episode_selection_never_inherits_wrong_line_or_season_progress() {
        let saved = WatchHistory {
            id: "site_a::vod_1".to_string(),
            site_key: "site_a".to_string(),
            vod_id: "vod_1".to_string(),
            title: "某剧".to_string(),
            poster: None,
            play_flag: "线路A".to_string(),
            episode_index: 1,
            episode_name: "S01E02".to_string(),
            position_ms: 420_000,
            duration_ms: 2_400_000,
            intro_skip_ms: 0,
            outro_skip_ms: 0,
            updated_at: 1000,
        };
        let line_b_eps = vec![
            Episode {
                name: "S02E01".to_string(),
                url: "u1".to_string(),
            },
            Episode {
                name: "第2集".to_string(),
                url: "u2".to_string(),
            },
            Episode {
                name: "S02E03".to_string(),
                url: "u3".to_string(),
            },
        ];
        // Same index (1) on Line B where Line B is Season 2 -> MUST start from 0ms, NOT 420_000ms!
        assert_eq!(
            AppStore::resolve_episode_resume_position_ms(
                Some(&saved),
                "线路B",
                1,
                "第2集",
                &line_b_eps,
            ),
            0
        );
        // Same line & exact matching episode -> resumes 420_000ms!
        let line_a_eps = vec![
            Episode {
                name: "S01E01".to_string(),
                url: "a1".to_string(),
            },
            Episode {
                name: "S01E02".to_string(),
                url: "a2".to_string(),
            },
        ];
        assert_eq!(
            AppStore::resolve_episode_resume_position_ms(
                Some(&saved),
                "线路A",
                1,
                "S01E02",
                &line_a_eps,
            ),
            420_000
        );
        // R6-HIG-09 (Round 8): Same line with a prepended intro item shifting `S01E02` from idx 1 -> idx 2:
        // BOTH Detail target AND playback position MUST agree on idx 2 & 420_000ms!
        let line_a_reordered = vec![
            Episode {
                name: "先导片".to_string(),
                url: "a0".to_string(),
            },
            Episode {
                name: "S01E01".to_string(),
                url: "a1".to_string(),
            },
            Episode {
                name: "S01E02".to_string(),
                url: "a2".to_string(),
            },
        ];
        let (reord_flag, reord_idx, reord_ok) = AppStore::resolve_detail_resume_target(
            Some(&saved),
            &[core_model::PlaySource {
                flag: "线路A".to_string(),
                episodes: line_a_reordered.clone(),
            }],
        );
        assert_eq!(
            (reord_flag.as_str(), reord_idx, reord_ok),
            ("线路A", 2, true)
        );
        assert_eq!(
            AppStore::resolve_episode_resume_position_ms(
                Some(&saved),
                "线路A",
                2,
                "S01E02",
                &line_a_reordered,
            ),
            420_000,
            "R6-HIG-09: reordered same-line unique episode match MUST resume saved position!"
        );
        // R6-HIG-09 (Round 8): Blank saved name OR ambiguous duplicate titles NEVER inherit by raw index!
        let blank_saved = WatchHistory {
            episode_name: "   ".to_string(),
            ..saved.clone()
        };
        let (_, blank_idx, blank_ok) = AppStore::resolve_detail_resume_target(
            Some(&blank_saved),
            &[core_model::PlaySource {
                flag: "线路A".to_string(),
                episodes: line_a_eps.clone(),
            }],
        );
        assert_eq!((blank_idx, blank_ok), (0, false));
        assert_eq!(
            AppStore::resolve_episode_resume_position_ms(
                Some(&blank_saved),
                "线路A",
                1,
                "",
                &line_a_eps,
            ),
            0
        );
        let dup_saved = WatchHistory {
            episode_name: "正片".to_string(),
            episode_index: 1,
            ..saved.clone()
        };
        let dup_eps = vec![
            Episode {
                name: "正片".to_string(),
                url: "d1".to_string(),
            },
            Episode {
                name: "正片".to_string(),
                url: "d2".to_string(),
            },
        ];
        let (_, dup_idx, dup_ok) = AppStore::resolve_detail_resume_target(
            Some(&dup_saved),
            &[core_model::PlaySource {
                flag: "线路A".to_string(),
                episodes: dup_eps.clone(),
            }],
        );
        assert_eq!((dup_idx, dup_ok), (0, false));
        assert_eq!(
            AppStore::resolve_episode_resume_position_ms(
                Some(&dup_saved),
                "线路A",
                1,
                "正片",
                &dup_eps,
            ),
            0
        );

        // R2-HIG-05 (Round 8): Entering a category on the SAME site invalidates LoadHome delayed QR!
        assert!(AppStore::check_load_home_qr_current(
            1,
            5,
            10,
            &Route::Discover,
            Some("site_a"),
            None,
            1,
            5,
            10,
            "site_a",
        ));
        assert!(
            !AppStore::check_load_home_qr_current(
                1,
                5,
                11,
                &Route::Discover,
                Some("site_a"),
                Some("cat_movies"),
                1,
                5,
                10,
                "site_a",
            ),
            "R2-HIG-05: entering category on same site must invalidate earlier LoadHome delayed QR"
        );
        // Vanished saved line in Detail quick-play -> must NOT jump to raw episode_index 1 on Line B!
        let (flag, idx, matched) = AppStore::resolve_detail_resume_target(
            Some(&saved),
            &[core_model::PlaySource {
                flag: "线路B".to_string(),
                episodes: line_b_eps,
            }],
        );
        assert_eq!(flag, "线路B");
        assert_eq!(idx, 0);
        assert!(!matched);

        // R2-HIG-05 + R7-HIG-02: Delayed QR for Episode A (play_seq=10) MUST be rejected once user
        // switches to Episode B (play_seq=11) of the SAME movie or leaves Player/Detail!
        let det = VodDetail {
            summary: VodSummary {
                site_key: "site_a".to_string(),
                vod_id: "vod_1".to_string(),
                title: "某剧".to_string(),
                poster: String::new(),
                remarks: String::new(),
                year: None,
            },
            area: None,
            director: None,
            actors: None,
            content: None,
            play_sources: vec![core_model::PlaySource {
                flag: "线路A".to_string(),
                episodes: vec![
                    Episode {
                        name: "第1集".to_string(),
                        url: "url_ep_a".to_string(),
                    },
                    Episode {
                        name: "第2集".to_string(),
                        url: "url_ep_b".to_string(),
                    },
                ],
            }],
        };
        assert!(AppStore::check_play_episode_qr_current(
            1,
            10,
            &Route::Player,
            Some(&det),
            1,
            10,
            "site_a",
            "vod_1",
            "线路A",
            0,
            "url_ep_a",
            "第1集",
        ));
        assert!(
            !AppStore::check_play_episode_qr_current(
                1,
                11,
                &Route::Player,
                Some(&det),
                1,
                10,
                "site_a",
                "vod_1",
                "线路A",
                0,
                "url_ep_a",
                "第1集",
            ),
            "R7-HIG-02: switching to Episode B (play_seq=11) must invalidate Episode A delayed QR"
        );
        assert!(
            !AppStore::check_play_episode_qr_current(
                1,
                10,
                &Route::Discover,
                Some(&det),
                1,
                10,
                "site_a",
                "vod_1",
                "线路A",
                0,
                "url_ep_a",
                "第1集",
            ),
            "R7-HIG-02: leaving Player/Detail must invalidate PlayEpisode delayed QR"
        );
        // Immediate stale poll drainage extracts Episode A's req_ids upon switching to Episode B!
        let mut polls = vec![
            (
                PendingJarRetry::PlayEpisode {
                    repo_gen: 1,
                    play_seq: 10,
                    site_key: "site_a".to_string(),
                    vod_id: "vod_1".to_string(),
                    play_flag: "线路A".to_string(),
                    episode_index: 0,
                    episode: Episode {
                        name: "第1集".to_string(),
                        url: "url_ep_a".to_string(),
                    },
                },
                vec!["req-ep-a-1".to_string()],
            ),
            (
                PendingJarRetry::PlayEpisode {
                    repo_gen: 1,
                    play_seq: 11,
                    site_key: "site_a".to_string(),
                    vod_id: "vod_1".to_string(),
                    play_flag: "线路A".to_string(),
                    episode_index: 1,
                    episode: Episode {
                        name: "第2集".to_string(),
                        url: "url_ep_b".to_string(),
                    },
                },
                vec!["req-ep-b-1".to_string()],
            ),
        ];
        let cancelled = AppStore::drain_stale_jar_qr_polls(&mut polls, |r| match r {
            PendingJarRetry::PlayEpisode {
                repo_gen,
                play_seq,
                site_key,
                vod_id,
                play_flag,
                episode_index,
                episode,
            } => AppStore::check_play_episode_qr_current(
                1,
                11,
                &Route::Player,
                Some(&det),
                *repo_gen,
                *play_seq,
                site_key,
                vod_id,
                play_flag,
                *episode_index,
                &episode.url,
                &episode.name,
            ),
            _ => false,
        });
        assert_eq!(cancelled, vec!["req-ep-a-1".to_string()]);
        assert_eq!(polls.len(), 1);
        assert_eq!(polls[0].1, vec!["req-ep-b-1".to_string()]);

        // R6-HIG-08 + R7-HIG-05: Unsaved progress notice preserves `05:21` intact without colon truncation!
        assert_eq!(
            AppStore::format_unsaved_progress_notice(321_000),
            "05:21 处的观看进度暂未保存，请稍后重试"
        );
        let humanized =
            AppStore::humanize_error_message("退出播放时保存进度（05:21）失败：disk i/o error");
        assert!(
            humanized.contains("05:21"),
            "R7-HIG-05: humanize_error_message must NOT split on timestamp colon: {humanized}"
        );
    }

    #[test]
    fn r4_hig_07_playback_barrier_waits_for_pause_and_flush_before_history_read() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r4_hig_07_barrier_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            let player = Arc::new(AsyncMutex::new(PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(storage.clone()),
            )));
            let stream_gen = Arc::new(std::sync::atomic::AtomicU64::new(1));
            let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<PlaybackCommand>();

            let session = PlaybackSession {
                site_key: "demo".to_string(),
                vod_id: "vod_1".to_string(),
                title: "测试影片".to_string(),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 0,
                episode_name: "第1集".to_string(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            };
            let stream = PlayableStream {
                url: "https://example.com/1.m3u8".to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            };
            {
                let mut ctrl = player.lock().await;
                ctrl.load_vod(session, stream, 0, 1_800_000).await.unwrap();
                ctrl.on_progress_tick(321_000, 1_800_000).await.unwrap();
            }

            let p_bg = Arc::clone(&player);
            let s_bg = storage.clone();
            let g_bg = Arc::clone(&stream_gen);
            let u_bg = Arc::new(std::sync::Mutex::new(UnsavedHistoryStore::default()));
            let u_worker = Arc::clone(&u_bg);
            tokio::spawn(async move {
                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        PlaybackCommand::PauseAndFlush {
                            expected_gen,
                            reply,
                            ..
                        } => {
                            // Simulate slight async disk flush delay before PauseAndFlush commits!
                            tokio::time::sleep(Duration::from_millis(40)).await;
                            let mut ctrl = p_bg.lock().await;
                            let applied =
                                g_bg.load(std::sync::atomic::Ordering::Acquire) == expected_gen;
                            let ferr = if applied {
                                let ver_before = u_worker.lock().unwrap().current_ver();
                                let snap = ctrl.snapshot_watch_history();
                                match ctrl.pause_and_flush().await {
                                    Ok(()) => {
                                        if let Some(rec) = snap {
                                            u_worker
                                                .lock()
                                                .unwrap()
                                                .record_successful_flush(&rec.id, ver_before);
                                        }
                                        None
                                    }
                                    Err(e) => {
                                        if let Some(rec) = snap {
                                            u_worker.lock().unwrap().record_failed_flush(rec);
                                        }
                                        Some(e.to_string())
                                    }
                                }
                            } else {
                                None
                            };
                            let history = s_bg.list_history(50, 0).await.map_err(|e| e.to_string());
                            let snap_list = u_worker.lock().unwrap().snapshot_sorted();
                            let _ = reply.send((
                                applied,
                                ctrl.state(),
                                ctrl.position_ms(),
                                history,
                                ferr,
                                snap_list,
                            ));
                        }
                        PlaybackCommand::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                        _ => {}
                    }
                }
            });

            // 1. User exits player -> enqueues PauseAndFlush on FIFO playback_cmd_tx
            let (pf_tx, pf_rx) = oneshot::channel();
            cmd_tx
                .send(PlaybackCommand::PauseAndFlush {
                    expected_gen: 1,
                    is_live_leave: false,
                    history_limit: 50,
                    reply: pf_tx,
                })
                .unwrap();
            // 2. Immediately user returns to Detail / replays / presses Mod+4 -> Barrier waits for PauseAndFlush!
            let (bar_tx, bar_rx) = oneshot::channel();
            cmd_tx
                .send(PlaybackCommand::Barrier { reply: bar_tx })
                .unwrap();

            bar_rx.await.unwrap();
            let list = storage.list_history(50, 0).await.unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(
                list[0].position_ms, 321_000,
                "R4-HIG-07 + R8-HIG-07: Detail hint / immediate replay after playback barrier MUST see flushed progress 321_000ms"
            );
            let (applied, _st, _pos, _hist, flush_err, unsaved_empty) = pf_rx.await.unwrap();
            assert!(applied);
            assert!(flush_err.is_none());
            assert!(unsaved_empty.is_empty());

            // R8-HIG-02 + R8-HIG-03: Per-media-ID versioned UnsavedHistoryStore invariants:
            let mut ustore = UnsavedHistoryStore::default();
            let make_hist = |vid: &str, pos: i64, ts: i64| WatchHistory {
                id: core_model::media_record_id("demo", vid),
                site_key: "demo".to_string(),
                vod_id: vid.to_string(),
                title: format!("片{vid}"),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 0,
                episode_name: "第1集".to_string(),
                position_ms: pos,
                duration_ms: 1_800_000,
                intro_skip_ms: 0,
                outro_skip_ms: 0,
                updated_at: ts,
            };
            // A fails (ver 1) -> B exits & succeeds -> A MUST remain intact!
            let v_a1 = ustore.record_failed_flush(make_hist("A", 321_000, 100));
            ustore.record_successful_flush("demo::B", ustore.current_ver());
            assert_eq!(
                ustore.get_for_media("demo", "A").map(|h| h.position_ms),
                Some(321_000),
                "R8-HIG-03: B exit success must NEVER erase A's unsaved progress"
            );
            // B also fails (ver 2) -> BOTH A & B preserved!
            let v_b1 = ustore.record_failed_flush(make_hist("B", 111_000, 101));
            assert_eq!(ustore.snapshot_sorted().len(), 2);
            // A fails again with newer 480_000ms (ver 3) -> stale v_a1 retry MUST be rejected!
            let v_a2 = ustore.record_failed_flush(make_hist("A", 480_000, 102));
            assert!(
                ustore.take_if_retry_valid("demo::A", v_a1).is_none(),
                "R8-HIG-03: stale retry v_a1 must NOT overwrite newer A progress v_a2"
            );
            assert_eq!(
                ustore.take_if_retry_valid("demo::A", v_a2).map(|h| h.position_ms),
                Some(480_000)
            );
            // Delete A -> A is removed & tombstoned so v_a2 retry CANNOT resurrect A, while B stays!
            ustore.record_delete_single("demo::A");
            assert!(ustore.get_for_media("demo", "A").is_none());
            assert!(
                ustore.take_if_retry_valid("demo::A", v_a2).is_none(),
                "R8-HIG-02: deleted A must NEVER be resurrected by late retry"
            );
            assert!(ustore.get_for_media("demo", "B").is_some());
            // Clear All -> B is removed & clear_epoch invalidates v_b1 retry!
            ustore.record_clear_all();
            assert!(ustore.snapshot_sorted().is_empty());
            assert!(
                ustore.take_if_retry_valid("demo::B", v_b1).is_none(),
                "R8-HIG-02: cleared history must NEVER be resurrected by late retry"
            );

            // R6-HIG-08: When storage write fails during `pause_and_flush`, `flush_err` is surfaced
            // cleanly instead of silently discarded!
            let ro_db = tmp.join("readonly.db");
            let ro_storage = Storage::open(&ro_db).unwrap();
            ro_storage
                .upsert_history(WatchHistory {
                    id: "demo::vod_ro".to_string(),
                    site_key: "demo".to_string(),
                    vod_id: "vod_ro".to_string(),
                    title: "旧记录".to_string(),
                    poster: None,
                    play_flag: "HD".to_string(),
                    episode_index: 0,
                    episode_name: "第1集".to_string(),
                    position_ms: 10_000,
                    duration_ms: 1_800_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: 100,
                })
                .await
                .unwrap();
            let mut ro_ctrl = PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(ro_storage.clone()),
            );
            ro_ctrl
                .load_vod(
                    PlaybackSession {
                        site_key: "demo".to_string(),
                        vod_id: "vod_ro".to_string(),
                        title: "旧记录".to_string(),
                        poster: None,
                        play_flag: "HD".to_string(),
                        episode_index: 0,
                        episode_name: "第1集".to_string(),
                        intro_skip_ms: 0,
                        outro_skip_ms: 0,
                    },
                    PlayableStream {
                        url: "https://example.com/ro.m3u8".to_string(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    },
                    10_000,
                    1_800_000,
                )
                .await
                .unwrap();
            ro_ctrl.on_progress_tick(555_000, 1_800_000).await.unwrap();
            // Switch SQLite connection into `PRAGMA query_only = ON` so reads succeed while
            // `pause_and_flush` write deterministically fails on every OS!
            ro_storage.set_query_only_for_test(true).await.unwrap();
            let ferr = ro_ctrl.pause_and_flush().await.err().map(|e| e.to_string());
            assert!(
                ferr.is_some(),
                "R6-HIG-08: query_only SQLite must surface Err from pause_and_flush instead of swallowing"
            );
            // R6-HIG-08 + R7-HIG-05: Unsaved WatchHistory snapshot preserves exact 555_000ms for retry!
            let unsaved_rec = ro_ctrl
                .snapshot_watch_history()
                .expect("unsaved WatchHistory must be preserved on flush failure");
            assert_eq!(unsaved_rec.position_ms, 555_000);
            let still_readable = ro_storage.list_history(10, 0).await.unwrap();
            assert_eq!(still_readable.len(), 1);
            assert_eq!(still_readable[0].position_ms, 10_000);
            ro_storage.set_query_only_for_test(false).await.unwrap();
            // Retry with retained record succeeds cleanly and persists 555_000ms!
            ro_storage.upsert_history(unsaved_rec).await.unwrap();
            let after_retry = ro_storage.list_history(10, 0).await.unwrap();
            assert_eq!(after_retry[0].position_ms, 555_000);
            let _ = std::fs::remove_dir_all(&tmp);
        });
    }

    #[test]
    fn readonly_sqlite_replay_runs_and_queues_zero_position() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "r4_readonly_replay_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            let mut ctrl = PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(storage.clone()),
            );
            let unsaved = std::sync::Mutex::new(UnsavedHistoryStore::default());

            let ep1_session = PlaybackSession {
                site_key: "demo".to_string(),
                vod_id: "series_x".to_string(),
                title: "系列剧X".to_string(),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 0,
                episode_name: "第1集".to_string(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            };
            let stream1 = PlayableStream {
                url: "https://example.com/x1.m3u8".to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            };
            let ver0 = unsaved.lock().unwrap().current_ver();
            ctrl.load_vod(ep1_session, stream1, 0, 2_400_000)
                .await
                .unwrap();
            let (ok0, err0) =
                reconcile_controller_flush(&unsaved, ver0, ctrl.take_last_flush_outcome());
            assert!(ok0 && err0.is_none());

            ctrl.seek(2_400_000).await.unwrap();
            let DesktopPlayerBackend::Headless(decoder) = ctrl.backend_mut() else {
                panic!()
            };
            decoder.state = PlayerState::Ended;
            storage.set_query_only_for_test(true).await.unwrap();
            let version = unsaved.lock().unwrap().current_ver();
            let (played, saved) = ctrl.replay_from_start_split().await;
            assert!(played.is_ok() && saved.is_err());
            assert_eq!(ctrl.state(), PlayerState::Playing);
            assert_eq!(ctrl.position_ms(), 0);
            let (_, err) =
                reconcile_controller_flush(&unsaved, version, ctrl.take_last_flush_outcome());
            assert!(err.is_some());
            let drafts = unsaved.lock().unwrap().snapshot_sorted();
            assert_eq!(drafts.len(), 1);
            assert_eq!(drafts[0].record.position_ms, 0);
        });
    }

    #[test]
    fn r8_hig_03_and_r9_hig_04_same_media_cross_episode_load_and_pause_seek_reconcile() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r10_history_reconcile_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            let mut ctrl = PlayerController::new(
                DesktopPlayerBackend::headless_controller(),
                Some(storage.clone()),
            );
            let unsaved = std::sync::Mutex::new(UnsavedHistoryStore::default());

            let ep1_session = PlaybackSession {
                site_key: "demo".to_string(),
                vod_id: "series_x".to_string(),
                title: "系列剧X".to_string(),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 0,
                episode_name: "第1集".to_string(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            };
            let stream1 = PlayableStream {
                url: "https://example.com/x1.m3u8".to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            };
            let ver0 = unsaved.lock().unwrap().current_ver();
            ctrl.load_vod(ep1_session, stream1, 0, 2_400_000)
                .await
                .unwrap();
            let (ok0, err0) =
                reconcile_controller_flush(&unsaved, ver0, ctrl.take_last_flush_outcome());
            assert!(ok0 && err0.is_none());

            // 1. Storage turns read-only -> pause_split separates backend Ok from storage Err
            //    and records Ep 1 (300_000ms) into UnsavedHistoryStore!
            ctrl.on_progress_tick(300_000, 2_400_000).await.unwrap();
            storage.set_query_only_for_test(true).await.unwrap();
            let ver_p = unsaved.lock().unwrap().current_ver();
            let (p_backend, p_flush) = ctrl.pause_split().await;
            assert!(p_backend.is_ok(), "R9-HIG-04: backend pause must succeed");
            assert!(p_flush.is_err(), "R9-HIG-04: query_only flush must fail");
            let (p_saved, p_err) =
                reconcile_controller_flush(&unsaved, ver_p, ctrl.take_last_flush_outcome());
            assert!(!p_saved && p_err.is_some());
            let snap_after_pause = unsaved.lock().unwrap().snapshot_sorted();
            assert_eq!(snap_after_pause.len(), 1);
            let ver_ep1_pause = snap_after_pause[0].version;
            assert_eq!(snap_after_pause[0].record.position_ms, 300_000);

            // 2. Seek while STILL read-only -> seek_split succeeds on backend, records newer 420_000ms,
            //    and invalidates older ver_ep1_pause retry!
            let ver_s = unsaved.lock().unwrap().current_ver();
            let (s_backend, s_flush) = ctrl.seek_split(420_000).await;
            assert_eq!(s_backend.unwrap(), 420_000);
            assert!(s_flush.is_err());
            let (s_saved, s_err) =
                reconcile_controller_flush(&unsaved, ver_s, ctrl.take_last_flush_outcome());
            assert!(!s_saved && s_err.is_some());
            assert!(
                unsaved
                    .lock()
                    .unwrap()
                    .take_if_retry_valid("demo::series_x", ver_ep1_pause)
                    .is_none(),
                "R9-HIG-04: older pause draft version must be invalidated by newer seek draft"
            );
            let ver_ep1_seek = unsaved.lock().unwrap().snapshot_sorted()[0].version;

            // 3. Storage recovers -> user opens Ep 2 of the SAME film (`load_vod`):
            //    reconcile_controller_flush MUST clear Ep 1's pending draft AND block stale Ep 1 retry!
            storage.set_query_only_for_test(false).await.unwrap();
            let ep2_session = PlaybackSession {
                site_key: "demo".to_string(),
                vod_id: "series_x".to_string(),
                title: "系列剧X".to_string(),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 1,
                episode_name: "第2集".to_string(),
                intro_skip_ms: 0,
                outro_skip_ms: 0,
            };
            let stream2 = PlayableStream {
                url: "https://example.com/x2.m3u8".to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                danmaku: Vec::new(),
                is_live: false,
            };
            let ver_load2 = unsaved.lock().unwrap().current_ver();
            ctrl.load_vod(ep2_session, stream2, 0, 2_400_000)
                .await
                .unwrap();
            let (l2_saved, l2_err) =
                reconcile_controller_flush(&unsaved, ver_load2, ctrl.take_last_flush_outcome());
            assert!(l2_saved && l2_err.is_none());
            assert!(
                unsaved.lock().unwrap().snapshot_sorted().is_empty(),
                "R8-HIG-03: Ep 2 load_vod success MUST clear stale Ep 1 unsaved draft for the same film"
            );
            assert!(
                unsaved
                    .lock()
                    .unwrap()
                    .take_if_retry_valid("demo::series_x", ver_ep1_seek)
                    .is_none(),
                "R8-HIG-03: stale Ep 1 retry MUST be blocked from overwriting Ep 2"
            );
            let db_after_ep2 = storage.get_history("demo", "series_x").await.unwrap().unwrap();
            assert_eq!(db_after_ep2.episode_name, "第2集");

            // 4. Storage turns read-only again -> switch_source records failed Ep 2 HD2 draft cleanly!
            storage.set_query_only_for_test(true).await.unwrap();
            let ver_sw = unsaved.lock().unwrap().current_ver();
            let sw_pos = ctrl
                .switch_source(
                    "HD2".to_string(),
                    1,
                    "第2集".to_string(),
                    PlayableStream {
                        url: "https://example.com/x2-hd2.m3u8".to_string(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    },
                )
                .await
                .unwrap();
            assert_eq!(sw_pos, 0);
            let (sw_saved, sw_err) =
                reconcile_controller_flush(&unsaved, ver_sw, ctrl.take_last_flush_outcome());
            assert!(!sw_saved && sw_err.is_some());
            assert_eq!(
                unsaved.lock().unwrap().get_for_media("demo", "series_x").unwrap().play_flag,
                "HD2"
            );
            let _ = std::fs::remove_dir_all(&tmp);
        });
    }

    #[test]
    fn r9_hig_06_history_pagination_with_unsaved_entries_never_skips_db_rows() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r9_hig_06_paging_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();

            // Seed 51 persisted watch-history records (updated_at descending: db_01 newest .. db_51 oldest)
            for i in 1..=51usize {
                storage
                    .upsert_history(WatchHistory {
                        id: core_model::media_record_id("demo", &format!("db_{i:02}")),
                        site_key: "demo".to_string(),
                        vod_id: format!("db_{i:02}"),
                        title: format!("已落盘影片 {i:02}"),
                        poster: None,
                        play_flag: "HD".to_string(),
                        episode_index: 0,
                        episode_name: "第1集".to_string(),
                        position_ms: (i as i64) * 1000,
                        duration_ms: 1_800_000,
                        intro_skip_ms: 0,
                        outro_skip_ms: 0,
                        updated_at: 10_000 - (i as i64),
                    })
                    .await
                    .unwrap();
            }

            let mut ustore = UnsavedHistoryStore::default();
            // Two unsaved-only films never persisted to SQLite + one unsaved update to db_05
            for (vid, ts) in [
                ("unsaved_a", 20_001),
                ("unsaved_b", 20_002),
                ("db_05", 20_003),
            ] {
                ustore.record_failed_flush(WatchHistory {
                    id: core_model::media_record_id("demo", vid),
                    site_key: "demo".to_string(),
                    vod_id: vid.to_string(),
                    title: format!("待存 {vid}"),
                    poster: None,
                    play_flag: "HD".to_string(),
                    episode_index: 0,
                    episode_name: "第1集".to_string(),
                    position_ms: 99_000,
                    duration_ms: 1_800_000,
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                    updated_at: ts,
                });
            }
            let unsaved_snap = ustore.snapshot_sorted();

            // Page 1: fetch limit+1 = 51 rows from DB
            let page1_db = storage.list_history(51, 0).await.unwrap();
            let (mut visible, db_loaded_count, has_more) =
                AppStore::merge_history_page_with_unsaved(page1_db, &unsaved_snap, 50);
            assert_eq!(db_loaded_count, 50);
            assert!(has_more, "51 DB rows must report has_more = true");
            assert_eq!(
                visible.len(),
                52,
                "50 DB rows + 2 unsaved-only items (with db_05 deduplicated) = 52 visible rows"
            );
            assert!(
                visible.iter().any(|h| h.vod_id == "db_50"),
                "R9-HIG-06: DB row #50 must NOT be evicted by prepended unsaved entries"
            );

            // Page 2: fetch starting from `db_loaded_count` (50), NOT `visible.len()` (52)!
            let mut page2_db = storage.list_history(51, db_loaded_count).await.unwrap();
            assert_eq!(page2_db.len(), 1);
            assert_eq!(page2_db[0].vod_id, "db_51");
            page2_db.truncate(50);
            for item in page2_db {
                if !visible
                    .iter()
                    .any(|x| x.site_key == item.site_key && x.vod_id == item.vod_id)
                {
                    visible.push(item);
                }
            }
            assert_eq!(
                visible.len(),
                53,
                "All 51 DB rows + 2 unsaved-only items must be present"
            );
            for i in 1..=51usize {
                let id = format!("db_{i:02}");
                assert_eq!(
                    visible.iter().filter(|h| h.vod_id == id).count(),
                    1,
                    "Expected exactly 1 occurrence of {id}"
                );
            }
            assert!(visible.iter().any(|h| h.vod_id == "unsaved_a"));
            assert!(visible.iter().any(|h| h.vod_id == "unsaved_b"));

            // Exact 50-row DB boundary + unsaved-only item -> has_more == false AND db_50 kept!
            storage.delete_history("demo", "db_51").await.unwrap();
            let exact50_db = storage.list_history(51, 0).await.unwrap();
            let (vis50, cnt50, more50) =
                AppStore::merge_history_page_with_unsaved(exact50_db, &unsaved_snap, 50);
            assert_eq!(cnt50, 50);
            assert!(!more50);
            assert_eq!(vis50.len(), 52);
            assert!(vis50.iter().any(|h| h.vod_id == "db_50"));
            let _ = std::fs::remove_dir_all(&tmp);
        });
    }

    #[test]
    fn r9_hig_07_detail_primary_button_label_separates_matched_resume_from_hint() {
        let eps_a = vec![
            Episode {
                name: "第1集".to_string(),
                url: "a1".to_string(),
            },
            Episode {
                name: "第2集".to_string(),
                url: "a2".to_string(),
            },
        ];
        let eps_b = vec![
            Episode {
                name: "第1集".to_string(),
                url: "b1".to_string(),
            },
            Episode {
                name: "第2集".to_string(),
                url: "b2".to_string(),
            },
        ];
        let eps_c_ambiguous = vec![
            Episode {
                name: "第2集".to_string(),
                url: "c1".to_string(),
            },
            Episode {
                name: "第2集".to_string(),
                url: "c2".to_string(),
            },
        ];
        // No history -> ("立即播放", 0)
        assert_eq!(
            AppStore::resolve_detail_primary_action(None, "HD", &eps_a, 0),
            ("立即播放", 0)
        );
        // Saved history on Line A Ep 2 at 420_000ms
        let saved_ep2 = WatchHistory {
            id: "demo::v1".to_string(),
            site_key: "demo".to_string(),
            vod_id: "v1".to_string(),
            title: "测试片".to_string(),
            poster: None,
            play_flag: "HD".to_string(),
            episode_index: 1,
            episode_name: "第2集".to_string(),
            position_ms: 420_000,
            duration_ms: 1_800_000,
            intro_skip_ms: 0,
            outro_skip_ms: 0,
            updated_at: 100,
        };
        assert_eq!(
            AppStore::resolve_detail_primary_action(Some(&saved_ep2), "HD", &eps_a, 1),
            ("继续播放", 420_000)
        );
        // R9-HIG-07 (Round 10): Switching to Line B that ALSO uniquely matches "第2集" at idx 1 ->
        // button AND playback BOTH agree on ("继续播放", 420_000)!
        assert_eq!(
            AppStore::resolve_detail_primary_action(Some(&saved_ep2), "4K", &eps_b, 1),
            ("继续播放", 420_000)
        );
        // Ambiguous Line C -> button AND playback BOTH agree on ("从头播放", 0)!
        assert_eq!(
            AppStore::resolve_detail_primary_action(Some(&saved_ep2), "BAD", &eps_c_ambiguous, 0),
            ("从头播放", 0)
        );
        // Zero-position history -> ("从头播放", 0), NEVER "继续播放"!
        let mut zero_pos = saved_ep2.clone();
        zero_pos.position_ms = 0;
        assert_eq!(
            AppStore::resolve_detail_primary_action(Some(&zero_pos), "HD", &eps_a, 1),
            ("从头播放", 0)
        );
    }

    #[test]
    fn r8_hig_08_confirm_legacy_bind_mismatch_flags_validation_conflict_and_hides_button() {
        let _global_bridge_guard = BRIDGE_GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        assert!(AppStore::legacy_bridge_bind_matches_url(
            true,
            Some("http://192.168.1.8:9978/t4"),
            "HTTP://192.168.1.8:9978/t4/"
        ));
        assert!(
            !AppStore::legacy_bridge_bind_matches_url(
                true,
                Some("http://192.168.1.8:9978/t4"),
                "http://192.168.1.9:9978/t4"
            ),
            "Editing URL to another node must hide the legacy bind button"
        );

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r8_hig_08_confirm_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            storage
                .apply_kv_batch(&[
                    KvBatchOp::SetPlain(
                        "remote_jar_bridge_url".to_string(),
                        "http://192.168.1.8:9978/t4".to_string(),
                    ),
                    KvBatchOp::SetSecret(
                        "remote_jar_bridge_pin".to_string(),
                        "legacy-pin-888".to_string(),
                    ),
                ])
                .await
                .unwrap();

            let cfg_seq = Arc::new(std::sync::atomic::AtomicU64::new(1));
            let rt_lock = Arc::new(std::sync::Mutex::new(BridgeRuntimeState::default()));
            let pool = Arc::new(std::sync::Mutex::new(SpiderPoolState::default()));
            let tx = StoreRuntime::spawn_bridge_worker(
                &tokio::runtime::Handle::current(),
                storage.clone(),
                Arc::clone(&cfg_seq),
                Arc::clone(&rt_lock),
                Arc::clone(&pool),
            );

            let (canon_b, origin_b) =
                core_spider::parse_and_normalize_bridge_url("http://192.168.1.9:9978/t4").unwrap();
            let (rep_tx, rep_rx) = oneshot::channel();
            tx.send(BridgeOp::ConfirmLegacyBind {
                canonical_url: canon_b,
                canonical_origin: origin_b,
                cfg_seq: 1,
                conn_gen: 1,
                reply: rep_tx,
            })
            .unwrap();
            let err = rep_rx
                .await
                .unwrap()
                .expect_err("mismatched node must fail");
            assert!(
                err.1,
                "R8-HIG-08: ConfirmLegacyBind URL mismatch MUST set is_validation_conflict = true"
            );
            let status = AppStore::format_bridge_mutation_error_status(
                "绑定旧版配对码失败",
                &err.0,
                true,
                err.1,
            );
            assert!(
                !status.contains("可直接重试"),
                "R8-HIG-08: validation conflict must NOT tell user 可直接重试: {status}"
            );
            let _ = std::fs::remove_dir_all(&tmp);
        });
    }

    static BRIDGE_GLOBAL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn r9_hig_01_02_03_renewal_intent_reconciliation_and_bridge_gen_fence() {
        // 1. Mid-flight Pause overrides initial Playing state while preserving position
        let (pos, paused) = AppStore::reconcile_renewal_intent(120_000, false, 1, 2, true, 5, 5, 0);
        assert_eq!((pos, paused), (120_000, true));
        // 2. Mid-flight repeated Seeks override initial position
        let (pos, paused) =
            AppStore::reconcile_renewal_intent(120_000, false, 1, 1, false, 5, 8, 240_000);
        assert_eq!((pos, paused), (240_000, false));
        // 3. Mid-flight Pause -> Resume + Seek yields latest Resume + latest Seek position
        let (pos, paused) =
            AppStore::reconcile_renewal_intent(120_000, false, 1, 3, false, 5, 7, 305_000);
        assert_eq!((pos, paused), (305_000, false));
        // 4. Disconnect + reconnect to SAME address still advances bridge_gen so stale renewal is rejected!
        let _global_bridge_guard = BRIDGE_GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        core_spider::set_remote_jar_bridge(
            Some("http://192.168.1.8:9978/t4".to_string()),
            Some("pin1".to_string()),
        );
        let gen1 = core_spider::active_bridge_gen();
        core_spider::set_remote_jar_bridge(None, None);
        let gen2 = core_spider::active_bridge_gen();
        core_spider::set_remote_jar_bridge(
            Some("http://192.168.1.8:9978/t4".to_string()),
            Some("pin1".to_string()),
        );
        let gen3 = core_spider::active_bridge_gen();
        assert!(gen1 > 0 && gen2 == 0 && gen3 > gen1);
        core_spider::set_remote_jar_bridge(None, None);
    }

    #[test]
    fn r10_round11_concurrent_retry_serialization_protocol_bridge_pin_and_backend_clock_errors() {
        // 1. R10-HIG-01: Only HTTP/HTTPS qualify for HTTP LocalMediaProxy; RTSP/RTMP bypass!
        assert!(is_http_or_https_url("http://example.com/a.m3u8"));
        assert!(is_http_or_https_url("HTTPS://example.com/a.m3u8"));
        assert!(!is_http_or_https_url("rtsp://10.0.0.5:554/live/1"));
        assert!(!is_http_or_https_url("rtmp://10.0.0.5:1935/live/1"));

        // 2. R8-HIG-04 + R10-HIG-03: classify_resolved_stream_bridge_pin
        {
            let _g = BRIDGE_GLOBAL_TEST_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            core_spider::set_remote_jar_bridge(
                Some("http://192.168.1.8:9978/t4".to_string()),
                Some("pin-r11".to_string()),
            );
            let live_gen = core_spider::active_bridge_gen();
            let origin = "http://192.168.1.8:9978/t4";
            // Paired bridge URL while bridge is live -> pinned!
            assert_eq!(
                classify_resolved_stream_bridge_pin(
                    "http://192.168.1.8:9978/proxy?do=quark&pt=t1",
                    Some(origin),
                    live_gen,
                    live_gen,
                    true,
                )
                .unwrap(),
                Some("http://192.168.1.8:9978".to_string())
            );
            // Mid-flight disconnect -> MUST Err (NEVER silently downgrade to unpinned None!)
            assert!(
                classify_resolved_stream_bridge_pin(
                    "http://192.168.1.8:9978/proxy?do=quark&pt=t1",
                    Some(origin),
                    live_gen,
                    0,
                    false,
                )
                .is_err()
            );
            // Mid-flight switch to another node -> MUST Err!
            assert!(
                classify_resolved_stream_bridge_pin(
                    "http://192.168.1.8:9978/proxy?do=quark&pt=t1",
                    Some(origin),
                    live_gen,
                    live_gen + 1,
                    true,
                )
                .is_err()
            );
            // R10-HIG-03: Renewal re-resolved to a clean non-bridge CDN without `pt` -> Ok(None)!
            assert_eq!(
                classify_resolved_stream_bridge_pin(
                    "https://cdn.example.com/video.m3u8",
                    Some(origin),
                    live_gen,
                    live_gen,
                    true,
                )
                .unwrap(),
                None
            );
            core_spider::set_remote_jar_bridge(None, None);
        }

        // 3. R9-HIG-03 + R9-HIG-09: Pre-on_load user seek updates/clears pending_resume_ms
        //    and 1500ms renewal target triggers seek with threshold=1!
        let guard = NativeProgressGuard::new();
        guard.begin_new_stream_at(1_000, 120_000);
        guard.update_pending_resume_on_user_seek(150_000);
        assert_eq!(guard.on_stream_loaded_with_threshold(1), 150_000);
        guard.begin_new_stream_at(2_000, 120_000);
        guard.update_pending_resume_on_user_seek(0);
        assert_eq!(guard.on_stream_loaded_with_threshold(1), 0);
        guard.begin_new_stream_at(3_000, 1_500);
        assert_eq!(guard.on_stream_loaded_with_threshold(1), 1_500);

        // 4. R8-HIG-03 (concurrent load_vod vs RetrySaveHistory) + R10-HIG-06 (live clock) +
        //    R10-HIG-08 (backend pause/seek failure skips DB flush and preserves actual position)
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let tmp = std::env::temp_dir().join(format!(
                "omnibox_r11_commit_lock_{}_{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::create_dir_all(&tmp);
            let storage = Storage::open(tmp.join("test.db")).unwrap();
            let commit_lock = Arc::new(AsyncMutex::new(()));
            let unsaved = Arc::new(std::sync::Mutex::new(UnsavedHistoryStore::default()));

            // Record failed Ep 1 draft
            let ep1_ver = unsaved.lock().unwrap().record_failed_flush(WatchHistory {
                id: "demo::race_x".to_string(),
                site_key: "demo".to_string(),
                vod_id: "race_x".to_string(),
                title: "并发剧".to_string(),
                poster: None,
                play_flag: "HD".to_string(),
                episode_index: 0,
                episode_name: "第1集".to_string(),
                position_ms: 300_000,
                duration_ms: 1_800_000,
                intro_skip_ms: 0,
                outro_skip_ms: 0,
                updated_at: 100,
            });

            // Task A: Ep 2 load_vod holds commit_lock across simulated slow write + reconcile
            let c_a = Arc::clone(&commit_lock);
            let u_a = Arc::clone(&unsaved);
            let s_a = storage.clone();
            let t_ep2 = tokio::spawn(async move {
                let _guard = c_a.lock().await;
                let ver_before = u_a.lock().unwrap().current_ver();
                let mut ctrl = PlayerController::new(
                    DesktopPlayerBackend::headless_controller(),
                    Some(s_a),
                );
                tokio::time::sleep(Duration::from_millis(35)).await;
                ctrl.load_vod(
                    PlaybackSession {
                        site_key: "demo".to_string(),
                        vod_id: "race_x".to_string(),
                        title: "并发剧".to_string(),
                        poster: None,
                        play_flag: "HD".to_string(),
                        episode_index: 1,
                        episode_name: "第2集".to_string(),
                        intro_skip_ms: 0,
                        outro_skip_ms: 0,
                    },
                    PlayableStream {
                        url: "https://example.com/ep2.m3u8".to_string(),
                        headers: HashMap::new(),
                        subtitles: Vec::new(),
                        danmaku: Vec::new(),
                        is_live: false,
                    },
                    0,
                    1_800_000,
                )
                .await
                .unwrap();
                let _ = reconcile_controller_flush(&u_a, ver_before, ctrl.take_last_flush_outcome());
            });

            // Task B: Stale Ep 1 retry fires 5ms later while Ep 2 is mid-write!
            let c_b = Arc::clone(&commit_lock);
            let u_b = Arc::clone(&unsaved);
            let s_b = storage.clone();
            let t_retry = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let _guard = c_b.lock().await;
                let maybe_rec = u_b
                    .lock()
                    .unwrap()
                    .take_if_retry_valid("demo::race_x", ep1_ver);
                if let Some(rec) = maybe_rec {
                    let _ = s_b.upsert_history(rec).await;
                    u_b.lock().unwrap().complete_retry("demo::race_x", ep1_ver);
                    true
                } else {
                    false
                }
            });

            t_ep2.await.unwrap();
            let retry_wrote = t_retry.await.unwrap();
            assert!(
                !retry_wrote,
                "R8-HIG-03: concurrent Ep 1 retry MUST wait on history_commit_lock and abort after Ep 2 clears it"
            );
            let final_row = storage.get_history("demo", "race_x").await.unwrap().unwrap();
            assert_eq!(final_row.episode_name, "第2集");
            assert!(unsaved.lock().unwrap().snapshot_sorted().is_empty());

            // R10-HIG-06 + R10-HIG-08: live clock sync & backend failure propagation!
            let mut hb = core_player::HeadlessPlayerBackend::new();
            hb.simulated_live_position_ms = Some(1_234_000);
            hb.simulated_live_duration_ms = Some(3_600_000);
            let mut ctrl = PlayerController::new(
                DesktopPlayerBackend::Headless(hb),
                Some(storage.clone()),
            );
            ctrl.load_vod(
                PlaybackSession {
                    site_key: "demo".to_string(),
                    vod_id: "clock_v".to_string(),
                    title: "长片时钟".to_string(),
                    poster: None,
                    play_flag: "HD".to_string(),
                    episode_index: 0,
                    episode_name: "第1集".to_string(),
                    intro_skip_ms: 0,
                    outro_skip_ms: 0,
                },
                PlayableStream {
                    url: "https://example.com/long.m3u8".to_string(),
                    headers: HashMap::new(),
                    subtitles: Vec::new(),
                    danmaku: Vec::new(),
                    is_live: false,
                },
                0,
                0,
            )
            .await
            .unwrap();
            let (live_pos, live_dur) = ctrl.sync_live_clock();
            assert_eq!((live_pos, live_dur), (1_234_000, 3_600_000));

            // Backend pause failure -> Err returned, state stays Playing, NO flush outcome!
            if let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() {
                b.fail_next_pause = true;
            }
            let (pb_err, pf_res) = ctrl.pause_split().await;
            assert!(pb_err.is_err() && pf_res.is_ok());
            assert!(ctrl.take_last_flush_outcome().is_none());
            assert_eq!(ctrl.state(), PlayerState::Playing);

            // Backend seek failure -> Err returned, position_ms NOT overwritten, NO flush outcome!
            if let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() {
                b.fail_next_seek = true;
            }
            let (sb_err, sf_res) = ctrl.seek_split(2_000_000).await;
            assert!(sb_err.is_err() && sf_res.is_ok());
            assert!(ctrl.take_last_flush_outcome().is_none());
            assert_eq!(ctrl.position_ms(), 1_234_000);

            let _ = std::fs::remove_dir_all(&tmp);
        });
    }
}
