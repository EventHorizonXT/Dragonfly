//! Cross-platform native hardware `<video>` surface (macOS/iOS AVPlayer, Android Media3/ExoPlayer,
//! Windows Media Foundation) bound to `AppStore` signals.
//!
//! Designed as a **single persistent surface**:
//! - Mounts once inside a stable container that survives fullscreen, mini PiP, inspector/drawer,
//!   subtitle, theme, and window-resize changes without destroying `AVPlayer` / Media Foundation.
//! - Uses `when(has_video, ...)` + a reactive URL binding on `video(move || ...)` so switching
//!   episodes or live channels swaps the stream item in-place without tearing down the host layer.

use core_player::PlayerState;
use nsh_core::prelude::*;

use crate::state::AppStore;

/// Returns `true` when `url` is a real playable stream/file suitable for the native video host.
fn is_real_playable_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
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

fn native_video_surface_scoped(store: AppStore, require_live: bool) -> impl IntoElement {
    let mount_gen = store.next_video_host_mount_gen();

    let has_video = move || {
        if store.is_headless_runtime.get() {
            return false;
        }
        if store.player_backend_name.with(|b| b == "libmpv") {
            return false;
        }
        if require_live && !store.player_is_live.get() {
            return false;
        }
        let url = effective_video_url(store);
        is_real_playable_url(&url)
    };

    view()
        .test_id(&format!("native-video-host-gen-{mount_gen}"))
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .child(when(has_video, move || {
            let video_ref = element_ref();
            store.native_video_ref.set(Some(video_ref));
            cleanup(move || {
                if store.current_video_host_mount_gen() == mount_gen {
                    store.native_video_ref.set(None);
                }
            });

            video(move || effective_video_url(store))
                .element_ref(&video_ref)
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
                .controls(false)
                .paused(move || {
                    store.player_user_paused.get()
                        || !matches!(
                            store.player_state.get(),
                            PlayerState::Playing | PlayerState::Buffering
                        )
                })
                .muted(move || store.player_muted.get())
                .volume(move || (store.player_volume.get() as f32 / 100.0).clamp(0.0, 1.0))
                .rate(move || store.player_rate.get().clamp(0.25, 4.0))
                .progress_interval(250.0)
                .on_load(move |info: &VideoInfo| {
                    store.on_native_video_load(info.duration);
                })
                .on_progress(move |prog: &VideoProgress| {
                    store.on_native_video_progress(prog.current_time, prog.duration);
                })
                .on_buffer(move |buffering: &bool| {
                    store.on_native_video_buffer(*buffering);
                })
                .on_end(move |_: &()| {
                    store.on_native_video_end();
                })
                .on_error(move |msg: &str| {
                    store.on_native_video_error(msg);
                })
        }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use core_player::PlayerState;
    use nsh_core::{EventKind, EventPayload, MountItem, NativeProps, NodeId, ViewKind, prelude::*};
    use nsh_engine::{App as EngineApp, EngineConfig, Root};

    use super::native_video_surface;
    use crate::state::AppStore;

    #[component]
    fn NonHeadlessVideoHarness() -> impl IntoElement {
        let store = AppStore::new();
        store.is_headless_runtime.set(false);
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
                store
                    .player_proxy_url
                    .set("http://127.0.0.1:19999/stream/s2/playlist.m3u8".to_string());
            }))
            .child(text("pause-stream").on_press(move || {
                store.player_user_paused.set(true);
            }))
    }

    #[test]
    fn non_headless_native_video_surface_mounts_with_frame_and_updates_in_place() {
        let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
            NonHeadlessVideoHarness,
        >())))
        .expect("start nsh engine");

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
        let mut video_frame: Option<(f32, f32)> = None;
        let mut video_props = None;

        for item in &initial {
            match item {
                MountItem::Create {
                    id,
                    kind: ViewKind::Video,
                } => video_id = Some(*id),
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

        // Swap stream URL in-place -> MUST update NativeProps on the SAME Video NodeId without Delete!
        engine.control().dispatch_event(
            swap_id.expect("swap button"),
            EventKind::Press,
            EventPayload::None,
        );
        let after_swap = drain_batches(Duration::from_secs(2));
        let mut deleted_video = false;
        let mut recreated_video = false;
        let mut props2 = None;
        for item in &after_swap {
            match item {
                MountItem::Delete { id } if *id == vid => deleted_video = true,
                MountItem::Create {
                    kind: ViewKind::Video,
                    ..
                } => recreated_video = true,
                MountItem::NativeProps {
                    id,
                    props: NativeProps::Video(p),
                } if *id == vid => props2 = Some(p.clone()),
                _ => {}
            }
        }
        assert!(
            !deleted_video && !recreated_video,
            "swapping stream URL must NOT destroy/recreate ViewKind::Video"
        );
        let props2 = props2.expect("same Video node must receive updated VideoProps on URL swap");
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
    }
}
