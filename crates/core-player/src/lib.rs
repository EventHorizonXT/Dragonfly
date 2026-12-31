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
pub use mpv::{
    AudioTrackOption, DesktopPlayerBackend, HeadlessPlayerBackend, MpvConfig, MpvPlayerBackend,
};
pub use proxy::{
    is_http_or_https_url, is_loopback_http_url, is_loopback_url_host,
    maybe_strip_fake_image_ts_prefix, parse_http_or_https_url, rewrite_m3u8, LocalMediaProxy,
};
pub use subtitles::{
    active_subtitle_at, active_subtitle_at_with_offset, active_subtitle_cue_with_offset,
    active_subtitle_cues_with_offset, active_subtitle_cues_with_unblocked_window,
    clean_subtitle_search_query, decode_subtitle_bytes, fetch_subtitle_text,
    fetch_subtitle_text_strict_tls, fetch_subtitle_text_with_origin, parse_subtitle_cues,
    resolve_online_subtitle_url, search_online_subtitles, ActiveSubtitleCue, SubtitleCue,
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
    /// Apply the initial transport intent at admission, before output can start.
    fn load(
        &mut self,
        stream: &PlayableStream,
        start_pos_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError>;
    /// A synchronous rejected load left the old item owned by this backend.
    fn preserves_stream_on_rejection(&self) -> bool {
        false
    }
    fn play(&mut self) -> Result<(), AppError>;
    fn pause(&mut self) -> Result<(), AppError>;
    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError>;
    fn set_rate(&mut self, rate: f32) -> Result<(), AppError>;
    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        Vec::new()
    }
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
    /// Transport pause is independent of resource loading and buffering.
    fn is_paused(&self) -> bool {
        self.state() == PlayerState::Paused
    }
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
    async fn paused_load_with_pause_never_enters_playing_before_first_event() {
        let storage = Storage::open_in_memory().unwrap();
        let mut controller = PlayerController::new(
            DesktopPlayerBackend::Headless(HeadlessPlayerBackend::new()),
            Some(storage),
        );
        controller
            .load_vod_with_pause(
                sample_session(),
                sample_stream("https://example.invalid/paused.mp4", false),
                47_000,
                120_000,
                true,
            )
            .await
            .unwrap();
        assert_eq!(controller.state(), PlayerState::Paused);
        assert!(controller.is_paused());
        assert_eq!(controller.position_ms(), 47_000);
        controller.play().unwrap();
        assert_eq!(controller.state(), PlayerState::Playing);
    }

    #[tokio::test]
    async fn manual_signed_url_survives_cross_origin_redirect_without_referer() {
        let a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/s?sign=ab%2Fcd&ts=42", a.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut first, _) = a.accept().await.unwrap();
            let req = read_request_headers(&mut first).await;
            assert!(req.contains("/s?sign=ab%2fcd&ts=42"));
            first.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{}/ok.srt\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", b.local_addr().unwrap()).as_bytes()).await.unwrap();
            let (mut next, _) = b.accept().await.unwrap();
            let req = read_request_headers(&mut next).await;
            assert!(!req.contains("referer:") && !req.contains("sign="));
            next.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntest",
            )
            .await
            .unwrap();
        });
        assert_eq!(fetch_subtitle_text_strict_tls(&url).await.unwrap(), "test");
        server.await.unwrap();
    }

    // Use a loopback TLS fixture with a fresh key, never a checked-in secret.
    #[cfg(unix)]
    #[tokio::test]
    async fn manual_self_signed_tls_is_rejected_without_retry_or_query_leak() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let mut fixture = Command::new("python3").arg("-c").arg(r#"
import socket, ssl, subprocess, tempfile
with tempfile.TemporaryDirectory() as tmp:
    cert, key = tmp+'/crt', tmp+'/key'
    subprocess.run(['openssl','req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=localhost','-keyout',key,'-out',cert],check=True,stderr=subprocess.DEVNULL)
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert,key)
    with socket.socket() as s:
        s.bind(('127.0.0.1',0))
        s.listen()
        s.settimeout(6)
        print(s.getsockname()[1],flush=True)
        client,_ = s.accept()
        try:
            tls.wrap_socket(client, server_side=True)
        except ssl.SSLError:
            pass
        else:
            raise AssertionError('unexpected trusted connection')
        s.settimeout(0.4)
        try:
            s.accept()
            raise AssertionError('unexpected fallback retry')
        except socket.timeout:
            pass
"#).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(fixture.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let url = format!("https://127.0.0.1:{}/a?sign=hidden", line.trim());
        let err = fetch_subtitle_text_strict_tls(&url)
            .await
            .unwrap_err()
            .to_string();
        assert!(fixture.wait().unwrap().success());
        assert!(err.contains("证书") && !err.contains("hidden"), "{err}");
    }

    #[tokio::test]
    async fn unknown_duration_never_persists_virtual_intro_or_skips_short_episode() {
        let storage = Storage::open_in_memory().unwrap();
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), Some(storage.clone()));
        for duration in [0, 20_000, 200_000] {
            ctrl.load_vod(
                sample_session(),
                sample_stream("http://example.org/ep", false),
                4000,
                duration,
            )
            .await
            .unwrap();
            assert_eq!(ctrl.position_ms(), 4000);
            ctrl.flush_progress_to_storage().await.unwrap();
            let h = storage
                .get_history("cms_hd", "1002")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(h.position_ms, 4000);
            assert_eq!(
                ctrl.on_progress_tick(19_500, 20_000).await.unwrap().1,
                ProgressAction::Continue
            );
        }
    }

    #[tokio::test]
    async fn mpv_buffering_loaded_short_outro_and_terminal_states_reach_poller() {
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), None);
        ctrl.load_vod(
            sample_session(),
            sample_stream("http://example.org/ep", false),
            0,
            0,
        )
        .await
        .unwrap();
        ctrl.set_skip_markers(0, 300);
        ctrl.backend_mut().state = PlayerState::Buffering;
        assert_eq!(
            ctrl.poll_live_backend_progress().await.2,
            PlayerState::Buffering
        );
        ctrl.backend_mut().state = PlayerState::Playing;
        ctrl.backend_mut().simulated_live_duration_ms = Some(10_000);
        ctrl.backend_mut().simulated_live_position_ms = Some(9_750);
        let (_, _, state, _, action) = ctrl.poll_live_backend_progress().await;
        assert_eq!(state, PlayerState::Playing);
        assert_eq!(action, ProgressAction::SkipToNextEpisode);
        assert_eq!(
            ctrl.poll_live_backend_progress().await.4,
            ProgressAction::Continue
        );
        for state in [
            PlayerState::Ended,
            PlayerState::Error("decoder".to_string()),
        ] {
            ctrl.backend_mut().state = state.clone();
            assert_eq!(ctrl.poll_live_backend_progress().await.2, state);
        }
    }

    async fn finished_replay_fixture() -> PlayerController<HeadlessPlayerBackend> {
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), None);
        ctrl.load_vod(
            sample_session(),
            sample_stream("file:///tmp/movie.mp4", false),
            0,
            120_000,
        )
        .await
        .unwrap();
        ctrl.seek(120_000).await.unwrap();
        ctrl.backend_mut().state = PlayerState::Ended;
        ctrl
    }

    #[tokio::test]
    async fn replay_seek_failure_keeps_both_clocks_at_eof() {
        let mut ctrl = finished_replay_fixture().await;
        ctrl.backend_mut().fail_next_seek = true;
        assert!(ctrl.replay_from_start_split().await.0.is_err());
        assert_eq!(ctrl.state(), PlayerState::Ended);
        assert_eq!(
            (ctrl.position_ms(), ctrl.backend_mut().position_ms),
            (120_000, 120_000)
        );
    }

    #[tokio::test]
    async fn replay_play_failure_reports_real_paused_clock_and_can_retry() {
        let mut ctrl = finished_replay_fixture().await;
        ctrl.backend_mut().fail_next_play = true;
        assert!(ctrl.replay_from_start_split().await.0.is_err());
        assert_eq!(ctrl.state(), PlayerState::Paused);
        assert_eq!((ctrl.position_ms(), ctrl.backend_mut().position_ms), (0, 0));
        assert_eq!(
            ctrl.toggle_play_pause().await.unwrap(),
            PlayerState::Playing
        );
    }

    #[tokio::test]
    async fn eof_manual_split_seek_47s_preserves_backend_position_on_play() {
        let mut ctrl = finished_replay_fixture().await;
        assert_eq!(ctrl.seek_split(47_000).await.0.unwrap(), 47_000);
        assert_eq!(
            ctrl.toggle_play_pause().await.unwrap(),
            PlayerState::Playing
        );
        assert_eq!(
            (ctrl.position_ms(), ctrl.backend_mut().position_ms),
            (47_000, 47_000)
        );
    }

    #[tokio::test]
    async fn ended_manual_seek_leaves_eof_and_resumes_from_selected_position() {
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), None);
        ctrl.load_vod(
            sample_session(),
            sample_stream("http://example.org/episode.mp4", false),
            0,
            120_000,
        )
        .await
        .unwrap();
        ctrl.backend_mut().state = PlayerState::Ended;

        // A user drag away from the final frame leaves Ended in Paused rather
        // than forcing the next play tap to jump back to zero.
        ctrl.seek(47_000).await.unwrap();
        assert_eq!(ctrl.state(), PlayerState::Paused);
        assert_eq!(ctrl.position_ms(), 47_000);
        assert_eq!(
            ctrl.toggle_play_pause().await.unwrap(),
            PlayerState::Playing
        );
        assert_eq!(ctrl.position_ms(), 47_000);
    }

    #[tokio::test]
    async fn marker_edits_survive_renewal_history_and_source_switch_without_a_second_intro_seek() {
        let storage = Storage::open_in_memory().unwrap();
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), Some(storage.clone()));
        let stream = sample_stream("https://cdn.example.com/santi/01.m3u8", false);
        ctrl.load_vod(sample_session(), stream.clone(), 0, 180_000)
            .await
            .unwrap();
        ctrl.set_skip_markers(20_000, 12_000);
        ctrl.reload_vod(stream.clone(), 4_000, 180_000)
            .await
            .unwrap();
        assert_eq!(ctrl.position_ms(), 4_000);
        ctrl.switch_source("new".into(), 0, "EP1".into(), stream.clone())
            .await
            .unwrap();
        let history = storage
            .get_history("cms_hd", "1002")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (history.intro_skip_ms, history.outro_skip_ms),
            (20_000, 12_000)
        );
        for (pos, expected) in [
            (167_999, ProgressAction::Continue),
            (168_000, ProgressAction::SkipToNextEpisode),
            (168_001, ProgressAction::Continue),
        ] {
            assert_eq!(
                ctrl.on_progress_tick(pos, 180_000).await.unwrap().1,
                expected
            );
        }
        ctrl.set_skip_markers(0, 0);
        ctrl.flush_progress_to_storage().await.unwrap();
        let cleared = storage
            .get_history("cms_hd", "1002")
            .await
            .unwrap()
            .unwrap();
        assert_eq!((cleared.intro_skip_ms, cleared.outro_skip_ms), (0, 0));
        ctrl.load_live(stream).unwrap();
        assert_eq!(
            ctrl.on_progress_tick(170_000, 180_000).await.unwrap().1,
            ProgressAction::Continue
        );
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

    #[tokio::test]
    async fn live_clock_tracks_buffering_playing_error_without_vod_history() {
        let storage = Storage::open_in_memory().unwrap();
        let mut ctrl = PlayerController::new(HeadlessPlayerBackend::new(), Some(storage.clone()));
        ctrl.load_live(sample_stream("https://example.org/live", true))
            .unwrap();
        for state in [
            PlayerState::Buffering,
            PlayerState::Playing,
            PlayerState::Error("offline".into()),
        ] {
            ctrl.backend_mut().state = state.clone();
            ctrl.backend_mut().simulated_live_position_ms = Some(59_990);
            ctrl.backend_mut().simulated_live_duration_ms = Some(60_000);
            let (_, _, actual, saved, action) = ctrl.poll_live_backend_progress().await;
            assert_eq!(actual, state);
            assert!(!saved);
            assert_eq!(action, ProgressAction::Continue);
        }
        assert!(storage.list_history(10, 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn real_keep_open_eof_and_toggle_replay_if_installed() {
        let Ok(mpv) = MpvPlayerBackend::new(MpvConfig::headless()) else {
            assert!(
                std::env::var_os("OMNIBOX_LIBMPV_PATH").is_none(),
                "explicit libmpv could not load"
            );
            return;
        };
        // A one-second mono PCM file exercises the actual event pump without a display/network.
        let path = std::env::temp_dir().join(format!("dragonfly-eof-{}.wav", std::process::id()));
        let mut wav = b"RIFF".to_vec();
        wav.extend(16_036_u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(8_000_u32.to_le_bytes());
        wav.extend(16_000_u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend(16_000_u32.to_le_bytes());
        wav.resize(16_044, 0);
        std::fs::write(&path, wav).unwrap();
        let mut ctrl = PlayerController::new(mpv, None);
        let mut session = sample_session();
        session.intro_skip_ms = 0;
        session.outro_skip_ms = 0;
        ctrl.load_vod(session, sample_stream(path.to_str().unwrap(), false), 0, 0)
            .await
            .unwrap();
        for pass in 0..2 {
            if pass == 1 {
                assert_eq!(
                    ctrl.toggle_play_pause().await.unwrap(),
                    PlayerState::Playing
                );
                assert_eq!(ctrl.position_ms(), 0);
            }
            let mut ended = false;
            let mut advanced = false;
            for _ in 0..120 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let (pos, _, state, _, _) = ctrl.poll_live_backend_progress().await;
                advanced |= state == PlayerState::Playing && (1..950).contains(&pos);
                if state == PlayerState::Ended {
                    ended = true;
                    break;
                }
                assert!(!matches!(state, PlayerState::Error(_)), "{state:?}");
            }
            assert!(advanced, "no real progress on pass {pass}");
            assert!(ended, "EOF pass {pass}: {:?}", ctrl.state());
        }
        drop(ctrl);
        let _ = std::fs::remove_file(path);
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
                assert!(mpv.set_audio_track(1).is_err(), "no loaded file");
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
