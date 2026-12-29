//! Cross-platform player abstraction (`PlayerBackend`), desktop `libmpv` binding,
//! and playback state machine with throttled SQLite progress persistence,
//! intro/outro skip, seamless source-switch resume, and exponential backoff reconnect.

pub mod controller;
pub mod danmaku;
pub mod mpv;
pub mod proxy;
pub mod subtitles;

use core_model::{AppError, PlayableStream};
use serde::{Deserialize, Serialize};

pub use controller::{
    PlaybackSession, PlayerController, ProgressAction, ReconnectOutcome, MAX_RECONNECT_ATTEMPTS,
    PROGRESS_SAVE_INTERVAL,
};
pub use danmaku::{
    active_danmaku_window, decode_danmaku_bytes, fetch_danmaku, parse_danmaku_bytes,
    parse_danmaku_text, DanmakuComment, DanmakuMode,
};
pub use mpv::{DesktopPlayerBackend, HeadlessPlayerBackend, MpvConfig, MpvPlayerBackend};
pub use proxy::{
    is_http_or_https_url, is_loopback_http_url, is_loopback_url_host,
    maybe_strip_fake_image_ts_prefix, parse_http_or_https_url, rewrite_m3u8, LocalMediaProxy,
};
pub use subtitles::{
    active_subtitle_at, active_subtitle_at_with_offset, active_subtitle_cue_with_offset,
    active_subtitle_cues_with_offset, active_subtitle_cues_with_unblocked_window,
    clean_subtitle_search_query, decode_subtitle_bytes, fetch_subtitle_text,
    fetch_subtitle_text_with_origin, parse_subtitle_cues, resolve_online_subtitle_url,
    search_online_subtitles, ActiveSubtitleCue, SubtitleCue,
};

/// Normalized playback lifecycle state shared across all platform backends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerState {
    #[default]
    Idle,
    Buffering,
    Playing,
    Paused,
    Ended,
    Error(String),
}

/// Platform-agnostic player backend contract matching SPEC Section 5.4.
pub trait PlayerBackend: Send + Sync {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError>;
    fn play(&mut self) -> Result<(), AppError>;
    fn pause(&mut self) -> Result<(), AppError>;
    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError>;
    fn set_rate(&mut self, rate: f32) -> Result<(), AppError>;
    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn set_volume(&mut self, _volume: u8) -> Result<(), AppError> {
        Ok(())
    }
    fn set_muted(&mut self, _muted: bool) -> Result<(), AppError> {
        Ok(())
    }
    /// R10-HIG-06: Queries live playback position from an active native backend (e.g. libmpv `time-pos`).
    fn live_position_ms(&mut self) -> Option<u64> {
        None
    }
    /// R10-HIG-06: Queries live media duration from an active native backend (e.g. libmpv `duration`).
    fn live_duration_ms(&mut self) -> Option<u64> {
        None
    }
    fn state(&self) -> PlayerState;
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::Duration;

    use core_model::PlayableStream;
    use core_storage::Storage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn sample_stream(url: &str, is_live: bool) -> PlayableStream {
        PlayableStream {
            url: url.to_string(),
            headers: HashMap::new(),
            subtitles: Vec::new(),
            danmaku: Vec::new(),
            is_live,
        }
    }

    fn sample_session() -> PlaybackSession {
        PlaybackSession {
            site_key: "cms_hd".into(),
            vod_id: "1002".into(),
            title: "三体".into(),
            poster: Some("https://img.example.com/1002.jpg".into()),
            play_flag: "蓝光直连".into(),
            episode_index: 0,
            episode_name: "第01集".into(),
            intro_skip_ms: 90_000,
            outro_skip_ms: 120_000,
        }
    }

    async fn read_request_headers(stream: &mut tokio::net::TcpStream) -> String {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        while !buf.windows(4).any(|window| window == b"\r\n\r\n") {
            let count = stream.read(&mut chunk).await.unwrap();
            assert!(count > 0, "request ended before headers");
            buf.extend_from_slice(&chunk[..count]);
            assert!(buf.len() < 16 * 1024, "request headers exceeded test bound");
        }
        String::from_utf8_lossy(&buf).to_ascii_lowercase()
    }

    #[tokio::test]
    async fn subtitle_credentials_are_same_origin_only_and_redirects_are_fenced() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/sub.srt", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let headers = read_request_headers(&mut stream).await;
            assert!(headers.contains("authorization: basic trusted"));
            assert!(headers.contains("cookie: session=trusted"));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 24\r\nConnection: close\r\n\r\n1\n00:00:00,000 --> 00:00:01,000\nA\n",
                )
                .await
                .unwrap();
        });
        let mut credentials = HashMap::new();
        credentials.insert("Authorization".into(), "Basic trusted".into());
        credentials.insert("Cookie".into(), "session=trusted".into());
        credentials.insert("Referer".into(), "https://private.example/".into());
        let body = fetch_subtitle_text_with_origin(&url, &credentials, Some(&url))
            .await
            .unwrap();
        assert!(body.contains("00:00:00,000"));
        server.await.unwrap();

        let cross_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cross_url = format!("http://{}/sub.srt", cross_listener.local_addr().unwrap());
        let cross_server = tokio::spawn(async move {
            let (mut stream, _) = cross_listener.accept().await.unwrap();
            let headers = read_request_headers(&mut stream).await;
            assert!(!headers.contains("authorization:"));
            assert!(!headers.contains("cookie:"));
            assert!(!headers.contains("referer:"));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 24\r\nConnection: close\r\n\r\n1\n00:00:00,000 --> 00:00:01,000\nB\n",
                )
                .await
                .unwrap();
        });
        let body = fetch_subtitle_text_with_origin(
            &cross_url,
            &credentials,
            Some("http://127.0.0.1:1/video.m3u8"),
        )
        .await
        .unwrap();
        assert!(body.contains("00:00:00,000"));
        cross_server.await.unwrap();

        let redirect_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect_url = format!("http://{}/sub.srt", redirect_listener.local_addr().unwrap());
        let redirect_server = tokio::spawn(async move {
            let (mut stream, _) = redirect_listener.accept().await.unwrap();
            let _ = read_request_headers(&mut stream).await;
            stream
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/other.srt\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
        });
        let error =
            fetch_subtitle_text_with_origin(&redirect_url, &credentials, Some(&redirect_url))
                .await
                .unwrap_err()
                .to_string();
        assert!(error.contains("blocked cross-origin") || error.contains("字幕下载请求失败"));
        redirect_server.await.unwrap();
    }

    #[tokio::test]
    async fn controller_applies_intro_skip_throttled_saves_outro_skip_and_source_switch() {
        let storage = Storage::open_in_memory().unwrap();
        let backend = HeadlessPlayerBackend::new();
        let mut ctrl = PlayerController::new(backend, Some(storage.clone()))
            .with_save_interval(Duration::from_millis(80));

        // Intro skip moves start_pos 0 -> 90_000ms
        ctrl.load_vod(
            sample_session(),
            sample_stream("https://cdn.example.com/santi/01.m3u8", false),
            0,
            2_700_000,
        )
        .await
        .unwrap();
        assert_eq!(ctrl.position_ms(), 90_000);
        assert_eq!(ctrl.state(), PlayerState::Playing);

        // Immediate tick within throttle window does NOT write to SQLite
        let (saved_fast, action) = ctrl.on_progress_tick(100_000, 2_700_000).await.unwrap();
        assert!(!saved_fast);
        assert_eq!(action, ProgressAction::Continue);

        // Wait past throttle window -> persists progress to SQLite
        tokio::time::sleep(Duration::from_millis(95)).await;
        let (saved_later, action) = ctrl.on_progress_tick(360_000, 2_700_000).await.unwrap();
        assert!(saved_later);
        assert_eq!(action, ProgressAction::Continue);

        let stored = storage
            .get_history("cms_hd", "1002")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.position_ms, 360_000);
        assert_eq!(stored.play_flag, "蓝光直连");

        // Switch source carries over 360_000ms automatically
        let resumed = ctrl
            .switch_source(
                "极速M3U8".into(),
                0,
                "第01集".into(),
                sample_stream("https://fast.example.com/santi/01.mp4", false),
            )
            .await
            .unwrap();
        assert_eq!(resumed, 360_000);
        assert_eq!(
            ctrl.backend().load_history.last().unwrap(),
            &("https://fast.example.com/santi/01.mp4".to_string(), 360_000)
        );
        let stored_after = storage
            .get_history("cms_hd", "1002")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored_after.play_flag, "极速M3U8");
        assert_eq!(stored_after.position_ms, 360_000);

        // Paused source switch must preserve Paused and playback rate!
        ctrl.set_rate(1.5).unwrap();
        ctrl.pause().await.unwrap();
        assert_eq!(ctrl.state(), PlayerState::Paused);
        let paused_resumed = ctrl
            .switch_source(
                "蓝光直连".into(),
                0,
                "第01集".into(),
                sample_stream("https://cdn.example.com/santi/01-hd.m3u8", false),
            )
            .await
            .unwrap();
        assert_eq!(paused_resumed, 360_000);
        assert_eq!(ctrl.state(), PlayerState::Paused);
        assert!((ctrl.rate() - 1.5).abs() < f32::EPSILON);
        assert_eq!(
            ctrl.toggle_play_pause().await.unwrap(),
            PlayerState::Playing
        );

        // Entering outro window triggers SkipToNextEpisode
        let (_, outro_action) = ctrl.on_progress_tick(2_590_000, 2_700_000).await.unwrap();
        assert_eq!(outro_action, ProgressAction::SkipToNextEpisode);
    }

    #[tokio::test]
    async fn controller_exponential_backoff_reconnect_respects_max_3_attempts() {
        let mut backend = HeadlessPlayerBackend::new();
        backend.fail_next_loads = 2; // Fail 1st and 2nd reconnect, succeed on 3rd

        let mut ctrl = PlayerController::new(backend, None)
            .with_reconnect_base_delay(Duration::from_millis(10));

        // Initial successful load (temporarily clear fail counter for initial load)
        ctrl.backend_mut().fail_next_loads = 0;
        ctrl.load_live(sample_stream("http://live.example.com/cctv1.m3u8", true))
            .unwrap();

        // Simulate 2 failures then success on 3rd attempt (10ms -> 20ms -> 40ms)
        ctrl.backend_mut().fail_next_loads = 2;
        let r1 = ctrl.handle_stream_disconnect("EOF").await;
        assert!(matches!(
            r1,
            ReconnectOutcome::RetryScheduled {
                attempt: 1,
                backoff,
                ..
            } if backoff == Duration::from_millis(10)
        ));

        let r2 = ctrl.handle_stream_disconnect("EOF").await;
        assert!(matches!(
            r2,
            ReconnectOutcome::RetryScheduled {
                attempt: 2,
                backoff,
                ..
            } if backoff == Duration::from_millis(20)
        ));

        let r3 = ctrl.handle_stream_disconnect("EOF").await;
        assert_eq!(
            r3,
            ReconnectOutcome::Reconnected {
                attempt: 3,
                backoff: Duration::from_millis(40)
            }
        );

        // Now simulate 3 consecutive failures -> Exhausted at 3rd attempt
        ctrl.backend_mut().fail_next_loads = 5;
        let _ = ctrl.handle_stream_disconnect("network lost").await;
        let _ = ctrl.handle_stream_disconnect("network lost").await;
        let r_final = ctrl.handle_stream_disconnect("network lost").await;
        assert!(matches!(
            r_final,
            ReconnectOutcome::Exhausted { attempts: 3, .. }
        ));
    }

    #[test]
    fn real_libmpv_lifecycle_if_installed() {
        match MpvPlayerBackend::new(MpvConfig::headless()) {
            Ok(mut mpv) => {
                assert_eq!(mpv.get_property("hwdec").as_deref(), Some("auto-safe"));
                mpv.set_rate(1.5).unwrap();
                mpv.pause().unwrap();
                assert_eq!(mpv.state(), PlayerState::Paused);
                mpv.play().unwrap();
                assert_eq!(mpv.state(), PlayerState::Playing);
                mpv.set_audio_track(1).unwrap();
                mpv.set_subtitle_track(-1).unwrap();
                mpv.set_volume(80).unwrap();
                mpv.set_muted(true).unwrap();
            }
            Err(err) => {
                // On CI hosts without libmpv, auto() must gracefully degrade to headless.
                let fallback = DesktopPlayerBackend::auto(MpvConfig::headless());
                assert_eq!(fallback.backend_name(), "headless");
                let _ = err;
            }
        }
    }
}
