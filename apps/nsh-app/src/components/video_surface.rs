//! Cross-platform native hardware `<video>` surface (macOS/iOS AVPlayer, Android Media3/ExoPlayer,
//! Windows Media Foundation) bound to `AppStore` signals.
//!
//! Designed as a **single persistent surface**:
//! - Mounts once inside a stable container that survives fullscreen, mini PiP, inspector/drawer,
//!   subtitle, theme, and window-resize changes without destroying `AVPlayer` / Media Foundation.
//! - Keys the native video child by effective URL and explicit retry after failure.
//!   Controls, lifecycle, same-URL replay and seek preserve its identity.

use core_player::PlayerState;
use nsh_core::prelude::*;

use crate::state::AppStore;

/// Returns `true` when `url` is a real playable stream/file suitable for the native video host.
fn is_real_playable_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    // NSH Windows locate() converts raw drive/UNC paths to file URLs itself.
    // Keep the original string (including spaces and Unicode) as the history key.
    if matches!(trimmed.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
        || trimmed.strip_prefix(r"\\").is_some_and(|tail| {
            tail.split_once('\\')
                .is_some_and(|(host, share)| !host.is_empty() && !share.is_empty())
        })
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("example.com/") || lower.contains("127.0.0.1:9/") {
        return false;
    }
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || trimmed.starts_with('/')
}

fn effective_video_url(store: AppStore) -> String {
    let proxy_url = store.player_proxy_url.get();
    if !proxy_url.trim().is_empty() {
        proxy_url
    } else {
        store.player_stream_url.get()
    }
}

/// Mounts the hardware-accelerated native `video()` surface bound to `store.player_stream_url`.
/// Callers MUST place this inside a persistent container (never inside a layout-switching `dynamic`).
pub fn native_video_surface(store: AppStore) -> impl IntoElement {
    native_video_surface_scoped(store, false)
}

/// Live-scoped native `video()` surface that ONLY mounts when `store.player_is_live` is `true`,
/// ensuring entering Live with `live_auto_play == false` never shows a stale VOD frame in standby.
pub fn native_video_surface_live(store: AppStore) -> impl IntoElement {
    native_video_surface_scoped(store, true)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum SourcePhase {
    #[default]
    AwaitingOpen,
    Opening,
    Ready,
}

type PendingNativeEvents = (Option<f32>, Option<bool>, bool, Option<String>);

#[derive(Default)]
struct NativeBinding {
    generation: u64,
    url: String,
    phase: SourcePhase,
    /// Physical host state is independent from the app's currently published
    /// stream generation. A same-URL re-submit must not make a loaded native
    /// item emit Load a second time or lose its duration.
    host_duration: Option<f32>,
    host_buffering: Option<bool>,
    host_failed: Option<String>,
    delivered_load_gen: Option<u64>,
    delivered_buffer_gen: Option<u64>,
    pending_end: bool,
    pending_error: Option<String>,
}

impl NativeBinding {
    fn bind(&mut self, generation: u64, url: &str) {
        if self.url != url {
            *self = Self {
                url: url.to_owned(),
                ..Self::default()
            };
        }
        if self.generation != generation {
            // End and Error belong to an attempt. Only physical metadata follows
            // a same-URL adoption into a different business generation.
            self.pending_end = false;
            self.pending_error = None;
            self.generation = generation;
        }
    }

    fn accepts(&self, current: Option<u64>, phase: SourcePhase) -> bool {
        current == Some(self.generation) && self.accepts_host(phase)
    }

    fn accepts_host(&self, phase: SourcePhase) -> bool {
        self.host_failed.is_none() && self.phase == phase
    }

    fn begin_attempt(&mut self) {
        if self.accepts_host(SourcePhase::AwaitingOpen) {
            self.phase = SourcePhase::Opening;
        }
    }

    fn load(&mut self, duration: f32) {
        if self.accepts_host(SourcePhase::Opening) {
            self.phase = SourcePhase::Ready;
            self.host_duration = Some(duration);
        }
    }

    fn buffer(&mut self, buffering: bool) {
        if self.host_failed.is_none() && self.host_buffering != Some(buffering) {
            self.host_buffering = Some(buffering);
            self.delivered_buffer_gen = None;
        }
    }

    fn mark_error(&mut self, message: &str) {
        if self.host_failed.is_some() {
            return;
        }
        self.host_failed = Some(message.to_owned());
        self.pending_error = Some(message.to_owned());
        self.host_duration = None;
        self.host_buffering = None;
        self.pending_end = false;
    }

    /// Releases one-shot host callbacks once the currently displayed source is
    /// eligible to update business state. While a replacement is resolving,
    /// callbacks stay attached to this binding and are replayed after the
    /// replacement is rejected. Keeping this transition pure makes it possible
    /// to test the A -> B failure path without mounting a native host.
    fn take_pending_events(
        &mut self,
        current_generation: Option<u64>,
        switching: bool,
    ) -> Option<PendingNativeEvents> {
        if switching || current_generation != Some(self.generation) {
            return None;
        }
        if let Some(error) = self.pending_error.take() {
            return Some((None, None, false, Some(error)));
        }
        if self.host_failed.is_some() || self.phase != SourcePhase::Ready {
            return None;
        }
        let duration = (self.delivered_load_gen != Some(self.generation))
            .then_some(self.host_duration)
            .flatten();
        if duration.is_some() {
            self.delivered_load_gen = Some(self.generation);
        }
        let buffer = (self.delivered_buffer_gen != Some(self.generation))
            .then_some(self.host_buffering)
            .flatten();
        if buffer.is_some() {
            self.delivered_buffer_gen = Some(self.generation);
        }
        let end = std::mem::take(&mut self.pending_end);
        if duration.is_none() && buffer.is_none() && !end {
            return None;
        }
        Some((duration, buffer, end, None))
    }
}

fn native_video_surface_scoped(store: AppStore, require_live: bool) -> impl IntoElement {
    let mount_gen = store.next_video_host_mount_gen();

    let child_generation = stored(0_u64);
    // Successful same-URL generations always share the host. Only an explicit
    // new generation after a failed physical open needs a new event target.
    let failed_attempt = signal(None::<(String, u64, u64)>);
    let sources = move || {
        let url = effective_video_url(store);
        if store.is_headless_runtime.get()
            || store.player_backend_name.with(|b| b == "libmpv")
            || (require_live && !store.player_is_live.get())
            || !is_real_playable_url(&url)
        {
            Vec::new()
        } else {
            let attempt = failed_attempt.with(|failed| match failed {
                Some((failed_url, generation, key)) if failed_url == &url => {
                    let current = store.player_ui_stream_gen.get();
                    if current == *generation || current == 0 {
                        *key
                    } else {
                        *generation
                    }
                }
                _ => 0,
            });
            vec![(url, attempt)]
        }
    };

    view()
        .test_id(&format!("native-video-host-gen-{mount_gen}"))
        .absolute()
        .inset_0()
        .pointer_events(move || {
            if store.ios_native_pip_controls.get() {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            }
        })
        // NSH reports events by NodeId, without an item ID. A keyed singleton
        // provides a distinct callback target even for an A -> B -> A sequence.
        .child(each(sources, Clone::clone, move |source, _| {
            let child = child_generation.with(|value| {
                *value += 1;
                *value
            });
            let mounted = move || {
                store.current_video_host_mount_gen() == mount_gen
                    && child_generation
                        .try_with(|value| *value == child)
                        .unwrap_or(false)
            };
            let video_ref = element_ref();
            store.native_video_ref.set(Some(video_ref));
            cleanup(move || {
                if mounted() {
                    store.native_video_ref.set(None);
                }
            });
            let (url, attempt) = source.get_untracked();
            let bound = stored(NativeBinding::default());
            bound.with(|b| b.bind(store.player_ui_stream_gen.get_untracked(), &url));
            let accepts = move |phase| {
                mounted() && bound.try_with(|b| b.accepts_host(phase)).unwrap_or(false)
            };
            let flush = move || {
                if !mounted() || store.player_stream_switching.get_untracked() {
                    return;
                }
                let Some((duration, buffer, end, error)) = bound.with(|b| {
                    b.take_pending_events(
                        store.current_bound_stream_gen(),
                        store.player_stream_switching.get_untracked(),
                    )
                }) else {
                    return;
                };
                if let Some(error) = error {
                    store.on_native_video_error(&error);
                    return;
                }
                if let Some(duration) = duration {
                    store.on_native_video_load(duration);
                }
                if let Some(buffer) = buffer {
                    store.on_native_video_buffer(buffer);
                }
                if end {
                    store.on_native_video_end();
                }
            };
            effect(move || {
                let generation = store.player_ui_stream_gen.get();
                let switching = store.player_stream_switching.get();
                let effective = effective_video_url(store);
                if mounted() && bound.with(|b| b.url == effective) {
                    bound.with(|b| b.bind(generation, &effective));
                    if !switching {
                        flush();
                    }
                }
            });
            video(url)
                .element_ref(&video_ref)
                .absolute()
                .inset_0()
                .pointer_events(move || {
                    if store.ios_native_pip_controls.get() {
                        PointerEvents::Auto
                    } else {
                        PointerEvents::None
                    }
                })
                .controls(move || store.ios_native_pip_controls.get())
                .audio_session(|| nsh_core::AudioSession::Playback)
                .paused(move || {
                    store.playback_paused()
                        || !matches!(
                            store.player_state.get(),
                            PlayerState::Playing | PlayerState::Buffering
                        )
                })
                .muted(move || store.player_muted.get())
                .volume(move || (store.player_volume.get() as f32 / 100.0).clamp(0.0, 1.0))
                .rate(move || {
                    store
                        .mobile_hold_rate
                        .get()
                        .unwrap_or_else(|| store.player_rate.get())
                        .clamp(0.25, 4.0)
                })
                .progress_interval(250.0)
                .on_load_start(move |_: &()| {
                    // Apple and Windows hosts emit LoadStart after opening the new URL.
                    // A queued Load/End from the previous item cannot open this gate.
                    if mounted() {
                        bound.with(|binding| binding.begin_attempt());
                    }
                })
                .on_load(move |info: &VideoInfo| {
                    if accepts(SourcePhase::Opening) {
                        bound.with(|b| b.load(info.duration));
                        flush();
                    }
                })
                .on_progress(move |prog: &VideoProgress| {
                    if accepts(SourcePhase::Ready)
                        && !store.player_stream_switching.get_untracked()
                        && bound.with(|b| {
                            b.accepts(store.current_bound_stream_gen(), SourcePhase::Ready)
                                && b.delivered_load_gen == Some(b.generation)
                        })
                    {
                        store.on_native_video_progress(prog.current_time, prog.duration);
                    }
                })
                .on_buffer(move |buffering: &bool| {
                    if accepts(SourcePhase::Ready)
                        || accepts(SourcePhase::Opening)
                        || accepts(SourcePhase::AwaitingOpen)
                    {
                        bound.with(|b| b.buffer(*buffering));
                        flush();
                    }
                })
                .on_end(move |_: &()| {
                    if accepts(SourcePhase::Ready)
                        || accepts(SourcePhase::Opening)
                        || accepts(SourcePhase::AwaitingOpen)
                    {
                        bound.with(|b| b.pending_end = true);
                        flush();
                    }
                })
                .on_error(move |msg: &str| {
                    // open() may fail before LoadStart. This callback belongs to this URL only.
                    if mounted() {
                        let failure = bound.with(|b| {
                            if b.host_failed.is_some() {
                                return None;
                            }
                            b.mark_error(msg);
                            Some((b.url.clone(), b.generation, attempt))
                        });
                        if failure.is_some() {
                            store.mark_native_host_unhealthy(mount_gen);
                            failed_attempt.set(failure);
                            flush();
                        }
                    }
                })
        }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use core_player::PlayerState;
    use nsh_core::{EventKind, EventPayload, MountItem, NativeProps, NodeId, ViewKind, prelude::*};
    use nsh_engine::{App as EngineApp, EngineConfig, Root};

    use super::{NativeBinding, SourcePhase, native_video_surface};
    use crate::state::AppStore;

    #[test]
    fn swapped_surface_rejects_old_ticks_before_open_and_load() {
        let mut binding = NativeBinding::default();
        binding.bind(1, "a");
        binding.phase = SourcePhase::Ready;
        assert!(!binding.accepts(Some(2), SourcePhase::Ready));
        binding.bind(2, "b");
        assert!(!binding.accepts(Some(2), SourcePhase::Opening));
        assert!(!binding.accepts(Some(2), SourcePhase::Ready));
        binding.phase = SourcePhase::Opening;
        assert!(!binding.accepts(Some(2), SourcePhase::Ready));
        binding.phase = SourcePhase::Ready;
        assert!(!binding.accepts(None, SourcePhase::Ready));
        assert!(binding.accepts(Some(2), SourcePhase::Ready));
        binding.bind(3, "b");
        assert!(binding.accepts(Some(3), SourcePhase::Ready));
    }

    #[test]
    fn new_url_error_before_load_start_is_current_and_old_events_are_rejected() {
        let mut binding = NativeBinding::default();
        binding.bind(41, "https://cdn.example/a.m3u8");
        binding.bind(42, "https://cdn.example/b.m3u8");

        // A's late callbacks cannot pass the new generation gate.
        assert!(!binding.accepts(Some(41), SourcePhase::AwaitingOpen));
        assert!(!binding.accepts(Some(41), SourcePhase::Ready));

        // A host may fail before LoadStart. The first error for B is retained
        // and delivered as soon as the source is eligible for business state.
        assert!(binding.accepts(Some(42), SourcePhase::AwaitingOpen));
        binding.mark_error("open failed");
        let event = binding
            .take_pending_events(Some(42), false)
            .expect("current source error must be delivered");
        assert_eq!(event.3.as_deref(), Some("open failed"));
        assert!(binding.pending_error.is_none());
    }

    #[test]
    fn load_buffer_end_are_replayed_after_candidate_failure() {
        let mut binding = NativeBinding::default();
        binding.bind(9, "https://cdn.example/a.m3u8");
        binding.begin_attempt();
        binding.load(123.0);
        binding.buffer(false);
        binding.pending_end = true;

        // Candidate B is still resolving, so A's one-shot events remain
        // attached to A and cannot update store state yet.
        assert!(binding.take_pending_events(Some(9), true).is_none());
        assert_eq!(binding.host_duration, Some(123.0));
        assert_eq!(binding.host_buffering, Some(false));
        assert!(binding.pending_end);

        let replay = binding
            .take_pending_events(Some(9), false)
            .expect("A events replay after B is rejected");
        assert_eq!(replay.0, Some(123.0));
        assert_eq!(replay.1, Some(false));
        assert!(replay.2);
        assert_eq!(binding.delivered_load_gen, Some(9));
        assert_eq!(binding.delivered_buffer_gen, Some(9));
        assert!(!binding.pending_end);
    }

    #[test]
    fn same_url_unique_load_survives_all_three_commit_interleavings_once() {
        for arrival in 0..3 {
            let mut host = NativeBinding::default();
            host.bind(1, "https://host/movie");
            host.begin_attempt();
            for step in 0..3 {
                if step == 2 {
                    host.bind(2, "https://host/movie");
                }
                if step == arrival {
                    host.load(97.0);
                    host.buffer(false);
                }
                if step < 2 {
                    assert!(
                        host.take_pending_events((step == 0).then_some(1), true)
                            .is_none()
                    );
                }
            }
            assert!(host.accepts(Some(2), SourcePhase::Ready));
            assert_eq!(
                host.take_pending_events(Some(2), false),
                Some((Some(97.0), Some(false), false, None))
            );
            assert!(host.take_pending_events(Some(2), false).is_none());
            host.buffer(true);
            assert_eq!(
                host.take_pending_events(Some(2), false).unwrap().1,
                Some(true)
            );
            host.pending_end = true;
            host.bind(3, "https://host/movie");
            assert!(!host.take_pending_events(Some(3), false).unwrap().2);
        }
    }

    #[test]
    fn deferred_error_absorbs_old_load_after_two_rejected_candidates() {
        let mut host = NativeBinding::default();
        host.bind(7, "https://host/a");
        host.begin_attempt();
        host.load(100.0);
        host.buffer(false);
        host.pending_end = true;
        host.mark_error("broken");
        assert!(host.take_pending_events(Some(7), true).is_none());
        assert_eq!(
            host.take_pending_events(Some(7), false),
            Some((None, None, false, Some("broken".into())))
        );
        host.begin_attempt();
        host.load(42.0);
        host.buffer(false);
        host.mark_error("late");
        assert!(host.take_pending_events(Some(7), true).is_none());
        assert!(host.take_pending_events(Some(7), false).is_none());
        assert!(!host.accepts(Some(7), SourcePhase::Ready));
    }

    #[component]
    fn NonHeadlessVideoHarness() -> impl IntoElement {
        let store = AppStore::new();
        store.publish_test_stream();
        store.is_headless_runtime.set(false);
        store.route.set(crate::router::Route::Player);
        store.player_backend_name.set("avplayer".to_string());
        store.player_user_paused.set(false);
        store.player_state.set(PlayerState::Playing);
        store
            .player_proxy_url
            .set("http://127.0.0.1:19999/stream/s1/playlist.m3u8".to_string());

        view()
            .w(px(390.0))
            .h(px(400.0))
            .child(
                view()
                    .relative()
                    .w(px(390.0))
                    .h(px(219.0))
                    .child(native_video_surface(store)),
            )
            .child(text("swap-stream").on_press(move || {
                store.publish_test_stream();
                store
                    .player_proxy_url
                    .set("http://127.0.0.1:19999/stream/s2/playlist.m3u8".to_string());
            }))
            .child(text("controls").on_press(move || {
                store.set_ios_native_pip_controls(!store.ios_native_pip_controls.get_untracked());
            }))
            .child(text("background-boost").on_press(move || {
                store.background_playback_enabled.update(|v| *v = !*v);
                store.player_rate.set(2.0);
                store.mobile_hold_rate.set(Some(3.0));
            }))
            .child(text("avkit-progress").on_press(move || {
                let next = store.player_position_ms.get_untracked() as f32 / 1000.0 + 0.25;
                store.on_native_video_progress(next, 120.0);
            }))
            .child(text("avkit-scrub").on_press(move || {
                store.on_native_video_progress(73.0, 120.0);
            }))
            .child(text("avkit-buffer").on_press(move || {
                store.on_native_video_buffer(true);
            }))
            .child(text("avkit-ready").on_press(move || {
                store.on_native_video_buffer(false);
            }))
            .child(text("pause-stream").on_press(move || {
                store.player_user_paused.set(true);
            }))
    }

    #[test]
    fn avkit_pause_resume_and_background_keep_same_native_video() {
        use nsh_core::platform::{Lifecycle, Os};
        let mut config = EngineConfig::new(EngineApp::Rust(Root::of::<NonHeadlessVideoHarness>()));
        config.environment.os = Os::Ios;
        let mut env = config.environment;
        let (engine, batches) = nsh_testing::start(config).unwrap();
        let drain = |ms| {
            std::thread::sleep(Duration::from_millis(ms));
            batches.try_iter().flat_map(|b| b.items).collect::<Vec<_>>()
        };
        let mut first = batches.recv_timeout(Duration::from_secs(5)).unwrap().items;
        first.extend(drain(100));
        let vid = first
            .iter()
            .find_map(|i| match i {
                MountItem::Create {
                    id,
                    kind: ViewKind::Video,
                } => Some(*id),
                _ => None,
            })
            .unwrap();
        let press = |name: &str| {
            let id = first
                .iter()
                .find_map(|i| match i {
                    MountItem::Text { id, text, .. } if text.text == name => Some(*id),
                    _ => None,
                })
                .unwrap();
            engine
                .control()
                .dispatch_event(id, EventKind::Press, EventPayload::None);
        };
        let check = |ms, paused, controls| {
            let items = drain(ms);
            assert!(
                !items
                    .iter()
                    .any(|i| matches!(i, MountItem::Delete{id} if *id == vid))
            );
            assert!(items.iter().any(|i| matches!(i, MountItem::NativeProps{id,props:NativeProps::Video(p)} if *id == vid && p.paused == paused && p.controls == controls)));
        };
        press("controls");
        check(130, false, true);
        press("avkit-buffer");
        assert!(!drain(1050).iter().any(
            |i| matches!(i,MountItem::NativeProps{props: NativeProps::Video(p),..} if p.paused)
        ));
        press("avkit-ready");
        check(1070, true, true);
        press("controls");
        check(130, true, false);
        for state in [Lifecycle::Background, Lifecycle::Active] {
            env.lifecycle = state;
            engine.control().set_environment(env);
            assert!(!drain(120).iter().any(
                |i| matches!(i, MountItem::NativeProps{props:NativeProps::Video(p),..} if !p.paused)
            ));
        }
        press("controls");
        check(130, true, true);
        press("avkit-scrub");
        assert!(!drain(1000).iter().any(
            |i| matches!(i, MountItem::NativeProps{props:NativeProps::Video(p),..} if !p.paused)
        ));
        // Two consecutive real-time intervals are sufficient to confirm AVKit resume.
        press("avkit-progress");
        assert!(!drain(250).iter().any(
            |i| matches!(i, MountItem::NativeProps{props:NativeProps::Video(p),..} if !p.paused)
        ));
        press("avkit-progress");
        check(130, false, true);
        press("controls");
        check(130, false, false);
    }

    #[test]
    fn avkit_fast_exit_confirms_pause_even_if_backgrounded_before_timeout() {
        use nsh_core::platform::{Lifecycle, Os};
        for background in [false, true] {
            let mut config =
                EngineConfig::new(EngineApp::Rust(Root::of::<NonHeadlessVideoHarness>()));
            config.environment.os = Os::Ios;
            let mut env = config.environment;
            let (engine, batches) = nsh_testing::start(config).unwrap();
            let first = batches.recv_timeout(Duration::from_secs(5)).unwrap();
            let controls = first
                .items
                .iter()
                .find_map(|item| match item {
                    MountItem::Text { id, text, .. } if text.text == "controls" => Some(*id),
                    _ => None,
                })
                .unwrap();
            engine.control().dispatch_event(
                first
                    .items
                    .iter()
                    .find_map(|item| match item {
                        MountItem::Text { id, text, .. } if text.text == "avkit-ready" => Some(*id),
                        _ => None,
                    })
                    .unwrap(),
                EventKind::Press,
                EventPayload::None,
            );
            for _ in 0..2 {
                engine
                    .control()
                    .dispatch_event(controls, EventKind::Press, EventPayload::None);
                std::thread::sleep(Duration::from_millis(100));
            }
            if background {
                env.lifecycle = Lifecycle::Background;
                engine.control().set_environment(env);
                std::thread::sleep(Duration::from_millis(200));
                env.lifecycle = Lifecycle::Active;
                engine.control().set_environment(env);
            }
            std::thread::sleep(Duration::from_millis(950));
            let final_state = batches
                .try_iter()
                .flat_map(|b| b.items)
                .filter_map(|item| match item {
                    MountItem::NativeProps {
                        props: NativeProps::Video(p),
                        ..
                    } => Some((p.controls, p.paused)),
                    _ => None,
                })
                .last();
            assert_eq!(final_state, Some((false, true)), "background={background}");
        }
    }

    #[test]
    fn non_headless_native_video_surface_mounts_with_frame_and_updates_in_place() {
        use nsh_core::platform::{Lifecycle, Os};
        let mut config = EngineConfig::new(EngineApp::Rust(Root::of::<NonHeadlessVideoHarness>()));
        config.environment.os = Os::Ios;
        let mut environment = config.environment;
        let (engine, batches) = nsh_testing::start(config).expect("start nsh engine");

        let drain_batches = |first_wait: Duration| -> Vec<MountItem> {
            let mut items = Vec::new();
            if let Ok(b) = batches.recv_timeout(first_wait) {
                items.extend(b.items);
            }
            while let Ok(b) = batches.recv_timeout(Duration::from_millis(80)) {
                items.extend(b.items);
            }
            items
        };

        let initial = drain_batches(Duration::from_secs(3));
        let mut video_id: Option<NodeId> = None;
        let mut swap_id: Option<NodeId> = None;
        let mut pause_id: Option<NodeId> = None;
        let mut controls_id = None;
        let mut boost_id = None;
        let mut video_frame: Option<(f32, f32)> = None;
        let mut video_props = None;

        for item in &initial {
            match item {
                MountItem::Create {
                    id,
                    kind: ViewKind::Video,
                } => video_id = Some(*id),
                MountItem::Text { id, text, .. } if text.text == "controls" => {
                    controls_id = Some(*id);
                }
                MountItem::Text { id, text, .. } if text.text == "background-boost" => {
                    boost_id = Some(*id);
                }
                MountItem::Text { id, text, .. } if text.text == "swap-stream" => {
                    swap_id = Some(*id);
                }
                MountItem::Text { id, text, .. } if text.text == "pause-stream" => {
                    pause_id = Some(*id);
                }
                MountItem::Frame { id, frame } if Some(*id) == video_id => {
                    video_frame = Some((frame.size.width.0, frame.size.height.0));
                }
                MountItem::NativeProps {
                    id,
                    props: NativeProps::Video(p),
                } if Some(*id) == video_id => {
                    video_props = Some(p.clone());
                }
                _ => {}
            }
        }

        let vid = video_id.expect("ViewKind::Video must be created when non-headless");
        let (w, h) = video_frame.expect("Video view must receive a non-zero layout Frame");
        assert!(
            w >= 389.0 && h >= 218.0,
            "expected 390x219 video stage frame, got {w}x{h}"
        );
        let props1 = video_props.expect("Video must receive initial VideoProps");
        assert_eq!(
            props1.source.as_deref(),
            Some("http://127.0.0.1:19999/stream/s1/playlist.m3u8")
        );
        assert!(
            !props1.paused,
            "initial video must start unpaused when Playing & !player_user_paused"
        );

        assert_eq!(props1.audio_session, nsh_core::AudioSession::Playback);
        assert!(!props1.controls);
        for enabled in [true, false] {
            engine.control().dispatch_event(
                controls_id.expect("native controls button"),
                EventKind::Press,
                EventPayload::None,
            );
            let updates = drain_batches(Duration::from_secs(2));
            assert!(!updates.iter().any(|item| match item {
                MountItem::Create {
                    kind: ViewKind::Video,
                    ..
                } => true,
                MountItem::Delete { id } => *id == vid,
                _ => false,
            }));
            assert!(updates.iter().any(|item| matches!(item,
                MountItem::NativeProps {id, props: NativeProps::Video(p)}
                if *id == vid && p.controls == enabled && p.source == props1.source
                && p.audio_session == nsh_core::AudioSession::Playback && !p.paused)));
            let expected = if enabled {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            };
            // NSH coalesces nested None into one native hit-test gate on the
            // outermost view. A child explicitly left Auto would yield BoxNone.
            assert!(updates.iter().any(|item| matches!(item, MountItem::ViewProps {props, ..}
                if props.test_id.as_deref() == Some("native-video-host-gen-1") && props.pointer_events == expected)));
            if enabled {
                assert!(
                    !updates
                        .iter()
                        .any(|item| matches!(item, MountItem::ViewProps {id, props}
                    if *id == vid && props.pointer_events != PointerEvents::Auto))
                );
                for state in [Lifecycle::Background, Lifecycle::Active] {
                    environment.lifecycle = state;
                    engine.control().set_environment(environment);
                    let changes = drain_batches(Duration::from_millis(150));
                    assert!(!changes.iter().any(|item| matches!(item,
                        MountItem::NativeProps {id, props: NativeProps::Video(p)}
                            if *id == vid && (p.paused || !p.controls))));
                }
            }
        }

        // Confirm the original test's playing scenario with real-time ticks after
        // leaving AVKit. The no-tick case has its own conservative-resume test.
        let progress_id = initial
            .iter()
            .find_map(|item| match item {
                MountItem::Text { id, text, .. } if text.text == "avkit-progress" => Some(*id),
                _ => None,
            })
            .unwrap();
        // Model a real host's Ready event followed by two full progress intervals.
        engine
            .control()
            .dispatch_event(vid, EventKind::LoadStart, EventPayload::None);
        engine.control().dispatch_event(
            vid,
            EventKind::Load,
            EventPayload::Map(vec![("duration", nsh_core::PayloadValue::Number(120.0))]),
        );
        for _ in 0..3 {
            engine
                .control()
                .dispatch_event(progress_id, EventKind::Press, EventPayload::None);
            std::thread::sleep(Duration::from_millis(250));
        }

        // Background must set the native paused property and Active may
        // resume only a lifecycle-owned pause. A user pause below must stick.
        for (state, paused) in [(Lifecycle::Background, true), (Lifecycle::Active, false)] {
            environment.lifecycle = state;
            engine.control().set_environment(environment);
            let changes = drain_batches(Duration::from_secs(2));
            assert!(
                changes.iter().any(|item| matches!(item,
                MountItem::NativeProps {id, props: NativeProps::Video(p)}
                    if *id == vid && p.paused == paused)),
                "state {state:?}"
            );
        }

        // Background audio opted in: interrupted 3x hold returns to the chosen
        // 2x speed on the same player, without a lifecycle pause.
        engine.control().dispatch_event(
            boost_id.expect("background boost button"),
            EventKind::Press,
            EventPayload::None,
        );
        let boosted = drain_batches(Duration::from_secs(2));
        assert!(boosted.iter().any(|item| matches!(item,
            MountItem::NativeProps {id, props: NativeProps::Video(p)}
                if *id == vid && p.rate == 3.0 && !p.paused)));
        environment.lifecycle = Lifecycle::Background;
        engine.control().set_environment(environment);
        let changes = drain_batches(Duration::from_secs(2));
        assert!(changes.iter().any(|item| matches!(item,
            MountItem::NativeProps {id, props: NativeProps::Video(p)}
                if *id == vid && p.rate == 2.0 && !p.paused)));
        assert!(!changes.iter().any(|item| matches!(item,
            MountItem::NativeProps {id, props: NativeProps::Video(p)}
                if *id == vid && p.paused)));
        environment.lifecycle = Lifecycle::Active;
        engine.control().set_environment(environment);

        // Only an actual source change gets a new native event target.
        engine.control().dispatch_event(
            swap_id.expect("swap button"),
            EventKind::Press,
            EventPayload::None,
        );
        let after_swap = drain_batches(Duration::from_secs(2));
        let mut deleted_video = false;
        let mut recreated_video = None;
        let mut props2 = None;
        for item in &after_swap {
            match item {
                MountItem::Delete { id } if *id == vid => deleted_video = true,
                MountItem::Create {
                    kind: ViewKind::Video,
                    id,
                } => recreated_video = Some(*id),
                MountItem::NativeProps {
                    id,
                    props: NativeProps::Video(p),
                } if *id != vid => props2 = Some(p.clone()),
                _ => {}
            }
        }
        assert!(deleted_video);
        let next = recreated_video.expect("new URL gets a separate node");
        assert_ne!(vid, next);
        let vid = next;
        let props2 = props2.expect("new stream props");
        assert_eq!(
            props2.source.as_deref(),
            Some("http://127.0.0.1:19999/stream/s2/playlist.m3u8")
        );
        assert!(!props2.paused);

        // Pause -> MUST set paused = true on the SAME Video NodeId
        engine.control().dispatch_event(
            pause_id.expect("pause button"),
            EventKind::Press,
            EventPayload::None,
        );
        let after_pause = drain_batches(Duration::from_secs(2));
        let props3 = after_pause.iter().find_map(|item| match item {
            MountItem::NativeProps {
                id,
                props: NativeProps::Video(p),
            } if *id == vid => Some(p.clone()),
            _ => None,
        });
        assert!(
            props3.expect("VideoProps on pause").paused,
            "toggling player_user_paused must pause native Video"
        );
        for state in [Lifecycle::Background, Lifecycle::Active] {
            environment.lifecycle = state;
            engine.control().set_environment(environment);
            let changes = drain_batches(Duration::from_millis(150));
            assert!(!changes.iter().any(|item| matches!(item,
                MountItem::NativeProps {id, props: NativeProps::Video(p)}
                    if *id == vid && !p.paused)));
        }
    }
}
