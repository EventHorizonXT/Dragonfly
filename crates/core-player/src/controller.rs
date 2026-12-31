//! Cross-platform playback controller implementing:
//! - 5-second throttled watch progress persistence to SQLite
//! - Intro & outro auto-skip
//! - Seamless source switching preserving `position_ms`
//! - Exponential backoff stream reconnect (max 3 attempts)

use std::time::{Duration, Instant};

use chrono::Utc;
use core_model::{media_record_id, AppError, PlayableStream, WatchHistory};
use core_storage::Storage;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::{AudioTrackOption, PlayerBackend, PlayerState};

/// Spec Section 5.4: throttle watch progress writes to every 5 seconds.
pub const PROGRESS_SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// Spec Section 5.4: maximum exponential-backoff reconnect attempts.
pub const MAX_RECONNECT_ATTEMPTS: u32 = 3;

/// Media metadata associated with the active VOD playback session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSession {
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: Option<String>,
    pub play_flag: String,
    pub episode_index: i32,
    pub episode_name: String,
    pub intro_skip_ms: u64,
    pub outro_skip_ms: u64,
}

/// Signal returned by [`PlayerController::on_progress_tick`] to guide UI actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressAction {
    Continue,
    /// Playback entered the configured outro window; UI should advance to next episode.
    SkipToNextEpisode,
}

/// Outcome of a stream disconnect recovery attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconnectOutcome {
    /// Successfully triggered reconnect attempt `attempt` (1..=3) after `backoff`.
    Reconnected { attempt: u32, backoff: Duration },
    /// Attempt `attempt` failed; caller may wait `backoff` and retry again.
    RetryScheduled {
        attempt: u32,
        backoff: Duration,
        error: String,
    },
    /// Exhausted all 3 reconnect attempts.
    Exhausted { attempts: u32, last_error: String },
}

/// High-level playback state machine wrapping any [`PlayerBackend`].
pub struct PlayerController<B: PlayerBackend> {
    backend: B,
    storage: Option<Storage>,
    session: Option<PlaybackSession>,
    current_stream: Option<PlayableStream>,
    position_ms: u64,
    duration_ms: u64,
    rate: f32,
    volume: u8,
    muted: bool,
    reconnect_attempts: u32,
    outro_triggered: bool,
    last_saved_at: Option<Instant>,
    last_flush_outcome: Option<Result<WatchHistory, (WatchHistory, String)>>,
    save_interval: Duration,
    reconnect_base_delay: Duration,
}

impl<B: PlayerBackend> PlayerController<B> {
    pub fn new(backend: B, storage: Option<Storage>) -> Self {
        Self {
            backend,
            storage,
            session: None,
            current_stream: None,
            position_ms: 0,
            duration_ms: 0,
            rate: 1.0,
            volume: 100,
            muted: false,
            reconnect_attempts: 0,
            outro_triggered: false,
            last_saved_at: None,
            last_flush_outcome: None,
            save_interval: PROGRESS_SAVE_INTERVAL,
            reconnect_base_delay: Duration::from_secs(1),
        }
    }

    /// R8-HIG-03: Consumes the most recent storage flush outcome produced by `load_vod`,
    /// `switch_source`, `pause*`, `seek*`, or `on_progress_tick` so callers can keep versioned
    /// unsaved-history state strictly synchronized with SQLite.
    pub fn take_last_flush_outcome(
        &mut self,
    ) -> Option<Result<WatchHistory, (WatchHistory, String)>> {
        self.last_flush_outcome.take()
    }

    /// Overrides the progress save throttle interval (primarily for deterministic tests).
    pub fn with_save_interval(mut self, interval: Duration) -> Self {
        self.save_interval = interval;
        self
    }

    /// Overrides the exponential backoff base delay (defaults to 1s -> 1s, 2s, 4s).
    pub fn with_reconnect_base_delay(mut self, base_delay: Duration) -> Self {
        self.reconnect_base_delay = base_delay;
        self
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn state(&self) -> PlayerState {
        self.backend.state()
    }

    pub fn is_paused(&self) -> bool {
        self.backend.is_paused()
    }

    pub fn session(&self) -> Option<&PlaybackSession> {
        self.session.as_ref()
    }

    pub fn current_stream(&self) -> Option<&PlayableStream> {
        self.current_stream.as_ref()
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms
    }

    /// R10-HIG-06: Pulls live playback position & duration from native backends (e.g. `libmpv`
    /// `time-pos` / `duration`) into the controller cache before pause, source switch, or renewal.
    pub fn sync_live_clock(&mut self) -> (u64, u64) {
        if let Some(pos) = self.backend.live_position_ms() {
            self.position_ms = pos;
        }
        if let Some(dur) = self.backend.live_duration_ms() {
            if dur > 0 {
                self.duration_ms = dur;
            }
        }
        (self.position_ms, self.duration_ms)
    }

    /// R10-HIG-06: Polls live backend clock (`libmpv`) and triggers throttled watch-history flush
    /// when a VOD session is actively playing.
    pub async fn poll_live_backend_clock(&mut self) -> (u64, u64, PlayerState, bool) {
        let (p, d, s, saved, _) = self.poll_live_backend_progress().await;
        (p, d, s, saved)
    }

    pub async fn poll_live_backend_progress(
        &mut self,
    ) -> (u64, u64, PlayerState, bool, ProgressAction) {
        self.last_flush_outcome = None;
        let (pos, dur) = self.sync_live_clock();
        let st = self.backend.state();
        if self.session.is_none() {
            // IPTV reports decoder state only. Never evaluate VOD markers or save
            // a channel clock in the last movie's history.
            return (pos, dur, st, false, ProgressAction::Continue);
        }
        let mut flushed = false;
        let mut action = ProgressAction::Continue;
        // Keep the clock and progress worker alive while the backend is buffering.  A
        // rebuffer can still carry a useful position/duration snapshot and the progress
        // controller is responsible for detecting EOF, short-tail markers, and AutoNext.
        if matches!(st, PlayerState::Playing | PlayerState::Buffering) {
            if let Ok((saved, next)) = self.on_progress_tick(pos, dur).await {
                action = next;
                flushed = saved;
            }
        }
        (pos, dur, st, flushed, action)
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn volume(&self) -> u8 {
        self.volume
    }

    pub fn audio_tracks(&self) -> Vec<AudioTrackOption> {
        self.backend.audio_tracks()
    }

    /// Keep all subsequent pause, seek and exit snapshots in sync with marker edits.
    pub fn set_skip_markers(&mut self, intro_ms: u64, outro_ms: u64) {
        if let Some(session) = &mut self.session {
            session.intro_skip_ms = intro_ms;
            session.outro_skip_ms = outro_ms;
            self.outro_triggered = false;
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn reconnect_attempts(&self) -> u32 {
        self.reconnect_attempts
    }

    /// Loads a VOD episode, applying intro skip if `start_pos_ms < intro_skip_ms`,
    /// and resets reconnect backoff counters.
    pub async fn load_vod(
        &mut self,
        session: PlaybackSession,
        stream: PlayableStream,
        start_pos_ms: u64,
        duration_ms: u64,
    ) -> Result<(), AppError> {
        self.load_vod_with_pause(session, stream, start_pos_ms, duration_ms, false)
            .await
    }

    /// Loads a VOD while fencing the backend's initial transport state. This prevents a known
    /// paused renewal or cross-stream transition from briefly issuing `pause=no` before the
    /// first START_FILE/FILE_LOADED event arrives.
    pub async fn load_vod_with_pause(
        &mut self,
        session: PlaybackSession,
        stream: PlayableStream,
        start_pos_ms: u64,
        duration_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError> {
        self.load_vod_inner(
            session,
            stream,
            start_pos_ms,
            duration_ms,
            true,
            start_paused,
        )
        .await
    }

    /// Ticket renewal replaces a stream within the same episode. Respect a
    /// user's seek back into the intro and retain edits made during resolution.
    pub async fn reload_vod(
        &mut self,
        stream: PlayableStream,
        position_ms: u64,
        duration_ms: u64,
    ) -> Result<(), AppError> {
        self.reload_vod_with_pause(stream, position_ms, duration_ms, self.backend.is_paused())
            .await
    }

    pub async fn reload_vod_with_pause(
        &mut self,
        stream: PlayableStream,
        position_ms: u64,
        duration_ms: u64,
        start_paused: bool,
    ) -> Result<(), AppError> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| AppError::Player("No active VOD session".into()))?;
        self.load_vod_inner(
            session,
            stream,
            position_ms,
            duration_ms,
            false,
            start_paused,
        )
        .await
    }

    async fn load_vod_inner(
        &mut self,
        session: PlaybackSession,
        stream: PlayableStream,
        start_pos_ms: u64,
        duration_ms: u64,
        new_episode: bool,
        start_paused: bool,
    ) -> Result<(), AppError> {
        let mut effective_start = if new_episode
            && !stream.is_live
            && session.intro_skip_ms < duration_ms.saturating_sub(session.outro_skip_ms)
        {
            start_pos_ms.max(session.intro_skip_ms)
        } else {
            start_pos_ms
        };
        if duration_ms > 0 {
            effective_start = effective_start.min(duration_ms.saturating_sub(1_000));
        }

        self.last_flush_outcome = None;
        // Admit every VOD in a muted/paused transport state. The first history snapshot can be
        // slow, and no decoder output may escape before that transaction has a chance to observe
        // the latest pause/stop intent. We explicitly resume only after the flush below.
        self.backend.load(&stream, effective_start, true)?;
        self.session = Some(session);
        self.current_stream = Some(stream);
        self.position_ms = effective_start;
        self.duration_ms = duration_ms;
        self.reconnect_attempts = 0;
        if new_episode {
            self.outro_triggered = false;
        }
        // R6-01: Backend stream replacement has already committed; do not fail `load_vod` on a
        // transient initial watch-history write error (periodic ticks & pause flush retry it).
        if let Err(err) = self.flush_progress_to_storage().await {
            warn!(
                target: "core_player",
                error = %err,
                "Initial watch-history flush failed after VOD load committed"
            );
        }
        if !start_paused {
            self.backend.play()?;
        }
        Ok(())
    }

    /// Loads a live IPTV stream with an explicit initial pause intent.
    pub fn load_live_with_pause(
        &mut self,
        mut stream: PlayableStream,
        start_paused: bool,
    ) -> Result<(), AppError> {
        stream.is_live = true;
        self.backend.load(&stream, 0, start_paused)?;
        self.session = None;
        self.current_stream = Some(stream);
        self.position_ms = 0;
        self.duration_ms = 0;
        self.reconnect_attempts = 0;
        Ok(())
    }

    /// Loads a live IPTV stream (clears VOD session so live channels don't overwrite VOD history).
    pub fn load_live(&mut self, stream: PlayableStream) -> Result<(), AppError> {
        self.load_live_with_pause(stream, false)
    }

    /// Switches playback source for the SAME title/episode while preserving `position_ms`,
    /// paused state, and playback rate. Restores the prior stream if loading the new source fails.
    pub async fn switch_source(
        &mut self,
        new_play_flag: String,
        new_episode_index: i32,
        new_episode_name: String,
        new_stream: PlayableStream,
    ) -> Result<u64, AppError> {
        self.switch_source_with_pause(
            new_play_flag,
            new_episode_index,
            new_episode_name,
            new_stream,
            self.backend.is_paused(),
        )
        .await
    }

    pub async fn switch_source_with_pause(
        &mut self,
        new_play_flag: String,
        new_episode_index: i32,
        new_episode_name: String,
        new_stream: PlayableStream,
        start_paused: bool,
    ) -> Result<u64, AppError> {
        let (resume_pos, _) = self.sync_live_clock();
        let was_paused = self.backend.is_paused();
        let prev_rate = self.rate;
        let prev_stream = self.current_stream.clone();

        self.last_flush_outcome = None;
        if let Err(err) = self.backend.load(&new_stream, resume_pos, start_paused) {
            if let Some(old) = prev_stream.filter(|_| !self.backend.preserves_stream_on_rejection())
            {
                let _ = self.backend.load(&old, resume_pos, was_paused);
                if (prev_rate - 1.0).abs() > f32::EPSILON {
                    let _ = self.backend.set_rate(prev_rate);
                }
            }
            return Err(err);
        }

        if (prev_rate - 1.0).abs() > f32::EPSILON {
            let _ = self.backend.set_rate(prev_rate);
        }
        if let Some(session) = self.session.as_mut() {
            session.play_flag = new_play_flag;
            session.episode_index = new_episode_index;
            session.episode_name = new_episode_name;
        }
        self.current_stream = Some(new_stream);
        self.reconnect_attempts = 0;
        self.outro_triggered = false;
        // R6-01: Source switch already committed in backend; keep switch_source Ok on transient
        // history flush error so ownership reconciliation stays consistent.
        if let Err(err) = self.flush_progress_to_storage().await {
            warn!(
                target: "core_player",
                error = %err,
                "Watch-history flush failed after source switch committed"
            );
        }
        info!(
            target: "core_player",
            resume_pos,
            was_paused,
            prev_rate,
            "Switched source with seamless progress, pause, and rate resume"
        );
        Ok(resume_pos)
    }

    /// Pauses active playback and flushes VOD progress to storage when exiting a player view.
    pub async fn pause_and_flush(&mut self) -> Result<(), AppError> {
        self.last_flush_outcome = None;
        let _ = self.sync_live_clock();
        if matches!(
            self.backend.state(),
            PlayerState::Playing | PlayerState::Buffering
        ) {
            self.backend.pause()?;
        }
        self.flush_progress_to_storage().await?;
        Ok(())
    }

    pub fn play(&mut self) -> Result<(), AppError> {
        self.backend.play()
    }

    pub async fn pause(&mut self) -> Result<(), AppError> {
        let _ = self.sync_live_clock();
        self.backend.pause()?;
        self.flush_progress_to_storage().await?;
        Ok(())
    }

    /// R9-HIG-04 + R10-HIG-06/08: Syncs live backend clock, pauses backend playback, and flushes
    /// progress to storage ONLY when the backend pause succeeded — returning backend error and
    /// storage persistence error separately so failed pauses never falsely report saved/paused!
    pub async fn pause_split(&mut self) -> (Result<(), AppError>, Result<(), AppError>) {
        self.last_flush_outcome = None;
        let _ = self.sync_live_clock();
        let backend_res = self.backend.pause();
        let flush_res = if backend_res.is_ok() {
            self.flush_progress_to_storage().await
        } else {
            Ok(())
        };
        (backend_res, flush_res)
    }

    pub async fn replay_from_end(&mut self) -> Result<(), AppError> {
        let (backend_res, _flush_res) = self.replay_from_start_split().await;
        backend_res
    }

    /// Replays an ended item without coupling successful backend playback to a
    /// watch-history write. The backend transition is authoritative. A storage
    /// failure is retained in `last_flush_outcome` for the UI's unsaved-history
    /// queue, while playback remains running.
    pub async fn replay_from_start_split(
        &mut self,
    ) -> (Result<(), AppError>, Result<(), AppError>) {
        self.last_flush_outcome = None;
        let previous = (self.backend.state(), self.position_ms);
        if let Err(err) = self.backend.seek(0) {
            // No position was committed. Leave the EOF frame available for retry.
            self.position_ms = previous.1;
            return (Err(err), Ok(()));
        }
        if let Err(err) = self.backend.play() {
            // seek succeeded, so the decoder has left EOF and is paused at zero.
            // Mirror that actual location; rewinding to the final frame again
            // would make the next plain Play ineffective with keep-open=yes.
            self.position_ms =
                if self.backend.state() == PlayerState::Ended && previous.0 == PlayerState::Ended {
                    previous.1
                } else {
                    0
                };
            return (Err(err), Ok(()));
        }
        self.position_ms = 0;
        let flush_res = self.flush_progress_to_storage().await;
        (Ok(()), flush_res)
    }

    pub async fn toggle_play_pause(&mut self) -> Result<PlayerState, AppError> {
        match self.backend.state() {
            PlayerState::Playing => {
                self.pause().await?;
            }
            PlayerState::Ended if !self.current_stream.as_ref().is_some_and(|s| s.is_live) => {
                // keep-open=yes leaves mpv on the final frame. A plain pause=no changes the
                // UI state but does not leave EOF, so an explicit replay starts at the origin.
                // The seek also re-arms the backend's one-shot EOF gate.
                self.replay_from_end().await?;
            }
            _ => {
                self.play()?;
            }
        }
        Ok(self.backend.state())
    }

    pub async fn seek(&mut self, pos_ms: u64) -> Result<(), AppError> {
        let clamped = if self.duration_ms > 0 {
            pos_ms.min(self.duration_ms)
        } else {
            pos_ms
        };
        self.backend.seek(clamped)?;
        self.position_ms = clamped;
        self.flush_progress_to_storage().await?;
        Ok(())
    }

    /// R9-HIG-04: Seeks backend playback and flushes progress to storage, returning seek result
    /// and storage persistence result separately.
    pub async fn seek_split(
        &mut self,
        pos_ms: u64,
    ) -> (Result<u64, AppError>, Result<(), AppError>) {
        self.last_flush_outcome = None;
        let clamped = if self.duration_ms > 0 {
            pos_ms.min(self.duration_ms)
        } else {
            pos_ms
        };
        let backend_res = self.backend.seek(clamped).map(|()| {
            self.position_ms = clamped;
            clamped
        });
        let flush_res = if backend_res.is_ok() {
            self.flush_progress_to_storage().await
        } else {
            Ok(())
        };
        (backend_res, flush_res)
    }

    pub async fn seek_relative(&mut self, delta_ms: i64) -> Result<u64, AppError> {
        let target = if delta_ms < 0 {
            self.position_ms.saturating_sub(delta_ms.unsigned_abs())
        } else {
            self.position_ms.saturating_add(delta_ms as u64)
        };
        self.seek(target).await?;
        Ok(self.position_ms)
    }

    pub fn set_rate(&mut self, rate: f32) -> Result<(), AppError> {
        self.backend.set_rate(rate)?;
        self.rate = rate;
        Ok(())
    }

    pub fn set_volume(&mut self, volume: u8) -> u8 {
        self.volume = volume.min(100);
        let _ = self.backend.set_volume(self.volume);
        self.volume
    }

    pub fn adjust_volume(&mut self, delta: i16) -> u8 {
        let next = (self.volume as i16 + delta).clamp(0, 100) as u8;
        self.volume = next;
        let _ = self.backend.set_volume(self.volume);
        next
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        let _ = self.backend.set_muted(muted);
    }

    pub fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError> {
        self.backend.set_audio_track(track_id)
    }

    pub fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError> {
        self.backend.set_subtitle_track(track_id)
    }

    /// Updates playback position/duration, persists to SQLite at most once every
    /// `save_interval` (5s default), and checks outro-skip threshold.
    pub async fn on_progress_tick(
        &mut self,
        position_ms: u64,
        duration_ms: u64,
    ) -> Result<(bool, ProgressAction), AppError> {
        self.last_flush_outcome = None;
        self.position_ms = position_ms;
        if duration_ms > 0 {
            self.duration_ms = duration_ms;
        }

        let should_save = match self.last_saved_at {
            None => true,
            Some(prev) => prev.elapsed() >= self.save_interval,
        };

        let mut persisted = false;
        if should_save && self.session.is_some() {
            self.flush_progress_to_storage().await?;
            persisted = true;
        }

        let action = if let Some(session) = &self.session {
            if !self.outro_triggered
                && session.outro_skip_ms > 0
                && session.intro_skip_ms < self.duration_ms.saturating_sub(session.outro_skip_ms)
                && self.position_ms >= self.duration_ms.saturating_sub(session.outro_skip_ms)
            {
                self.outro_triggered = true;
                ProgressAction::SkipToNextEpisode
            } else {
                ProgressAction::Continue
            }
        } else {
            ProgressAction::Continue
        };

        Ok((persisted, action))
    }

    /// Builds a `WatchHistory` snapshot for the currently active VOD session without mutating storage,
    /// so UI callers can preserve & retry the exact unsaved position if a flush fails (R6-HIG-08).
    pub fn snapshot_watch_history(&self) -> Option<WatchHistory> {
        let session = self.session.as_ref()?;
        Some(WatchHistory {
            id: media_record_id(&session.site_key, &session.vod_id),
            site_key: session.site_key.clone(),
            vod_id: session.vod_id.clone(),
            title: session.title.clone(),
            poster: session.poster.clone(),
            play_flag: session.play_flag.clone(),
            episode_index: session.episode_index,
            episode_name: session.episode_name.clone(),
            position_ms: self.position_ms as i64,
            duration_ms: self.duration_ms as i64,
            intro_skip_ms: session.intro_skip_ms as i64,
            outro_skip_ms: session.outro_skip_ms as i64,
            updated_at: Utc::now().timestamp(),
        })
    }

    /// Immediately writes the current VOD playback progress to SQLite and records the outcome
    /// in `last_flush_outcome` for versioned unsaved-history reconciliation (R8-HIG-03 + R9-HIG-04).
    pub async fn flush_progress_to_storage(&mut self) -> Result<(), AppError> {
        let (Some(storage), Some(record)) = (&self.storage, self.snapshot_watch_history()) else {
            self.last_flush_outcome = None;
            return Ok(());
        };

        match storage.upsert_history(record.clone()).await {
            Ok(()) => {
                self.last_saved_at = Some(Instant::now());
                self.last_flush_outcome = Some(Ok(record));
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                self.last_flush_outcome = Some(Err((record, msg)));
                Err(err)
            }
        }
    }

    /// Handles a stream disconnect with exponential backoff (`base * 2^(attempt-1)`),
    /// up to `MAX_RECONNECT_ATTEMPTS` (3).
    pub async fn handle_stream_disconnect(&mut self, reason: &str) -> ReconnectOutcome {
        let Some(stream) = self.current_stream.clone() else {
            return ReconnectOutcome::Exhausted {
                attempts: self.reconnect_attempts,
                last_error: format!("No active stream to reconnect ({reason})"),
            };
        };

        if self.reconnect_attempts >= MAX_RECONNECT_ATTEMPTS {
            warn!(
                target: "core_player",
                attempts = self.reconnect_attempts,
                reason = %reason,
                "Stream reconnect attempts exhausted"
            );
            return ReconnectOutcome::Exhausted {
                attempts: self.reconnect_attempts,
                last_error: reason.to_string(),
            };
        }

        self.reconnect_attempts += 1;
        let attempt = self.reconnect_attempts;
        let multiplier = 1u32.checked_shl(attempt - 1).unwrap_or(4);
        let backoff = self.reconnect_base_delay.saturating_mul(multiplier);

        warn!(
            target: "core_player",
            attempt,
            backoff_ms = backoff.as_millis() as u64,
            reason = %reason,
            "Attempting exponential backoff stream reconnect"
        );

        if !backoff.is_zero() {
            tokio::time::sleep(backoff).await;
        }

        let resume_pos = if stream.is_live { 0 } else { self.position_ms };
        match self
            .backend
            .load(&stream, resume_pos, self.backend.is_paused())
        {
            Ok(()) => {
                self.reconnect_attempts = 0;
                ReconnectOutcome::Reconnected { attempt, backoff }
            }
            Err(err) => {
                if attempt >= MAX_RECONNECT_ATTEMPTS {
                    ReconnectOutcome::Exhausted {
                        attempts: attempt,
                        last_error: err.to_string(),
                    }
                } else {
                    ReconnectOutcome::RetryScheduled {
                        attempt,
                        backoff,
                        error: err.to_string(),
                    }
                }
            }
        }
    }
}
