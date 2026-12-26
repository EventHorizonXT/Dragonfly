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

use crate::{PlayerBackend, PlayerState};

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
            save_interval: PROGRESS_SAVE_INTERVAL,
            reconnect_base_delay: Duration::from_secs(1),
        }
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

    pub fn session(&self) -> Option<&PlaybackSession> {
        self.session.as_ref()
    }

    pub fn current_stream(&self) -> Option<&PlayableStream> {
        self.current_stream.as_ref()
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms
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
        let mut effective_start = if !stream.is_live && session.intro_skip_ms > 0 {
            start_pos_ms.max(session.intro_skip_ms)
        } else {
            start_pos_ms
        };
        if duration_ms > 0 {
            effective_start = effective_start.min(duration_ms.saturating_sub(1_000));
        }

        self.backend.load(&stream, effective_start)?;
        self.session = Some(session);
        self.current_stream = Some(stream);
        self.position_ms = effective_start;
        self.duration_ms = duration_ms;
        self.reconnect_attempts = 0;
        self.outro_triggered = false;
        // R6-01: Backend stream replacement has already committed; do not fail `load_vod` on a
        // transient initial watch-history write error (periodic ticks & pause flush retry it).
        if let Err(err) = self.flush_progress_to_storage().await {
            warn!(
                target: "core_player",
                error = %err,
                "Initial watch-history flush failed after VOD load committed"
            );
        }
        Ok(())
    }

    /// Loads a live IPTV stream (clears VOD session so live channels don't overwrite VOD history).
    pub fn load_live(&mut self, mut stream: PlayableStream) -> Result<(), AppError> {
        stream.is_live = true;
        self.backend.load(&stream, 0)?;
        self.session = None;
        self.current_stream = Some(stream);
        self.position_ms = 0;
        self.duration_ms = 0;
        self.reconnect_attempts = 0;
        Ok(())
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
        let resume_pos = self.position_ms;
        let was_paused = matches!(self.backend.state(), PlayerState::Paused);
        let prev_rate = self.rate;
        let prev_stream = self.current_stream.clone();

        if let Err(err) = self.backend.load(&new_stream, resume_pos) {
            if let Some(old) = prev_stream {
                let _ = self.backend.load(&old, resume_pos);
                if (prev_rate - 1.0).abs() > f32::EPSILON {
                    let _ = self.backend.set_rate(prev_rate);
                }
                if was_paused {
                    let _ = self.backend.pause();
                }
            }
            return Err(err);
        }

        if (prev_rate - 1.0).abs() > f32::EPSILON {
            let _ = self.backend.set_rate(prev_rate);
        }
        if was_paused {
            let _ = self.backend.pause();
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
        self.backend.pause()?;
        self.flush_progress_to_storage().await?;
        Ok(())
    }

    pub async fn toggle_play_pause(&mut self) -> Result<PlayerState, AppError> {
        match self.backend.state() {
            PlayerState::Playing => {
                self.pause().await?;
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
                && self.duration_ms > session.outro_skip_ms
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

    /// Immediately writes the current VOD playback progress to SQLite.
    pub async fn flush_progress_to_storage(&mut self) -> Result<(), AppError> {
        let (Some(storage), Some(session)) = (&self.storage, &self.session) else {
            return Ok(());
        };

        let record = WatchHistory {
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
        };

        storage.upsert_history(record).await?;
        self.last_saved_at = Some(Instant::now());
        Ok(())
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
        match self.backend.load(&stream, resume_pos) {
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
