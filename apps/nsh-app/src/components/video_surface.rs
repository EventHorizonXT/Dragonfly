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
    let mount_gen = store.next_video_host_mount_gen();

    let has_video = move || {
        if store.is_headless_runtime.get() {
            return false;
        }
        if store.player_backend_name.with(|b| b == "libmpv") {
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
