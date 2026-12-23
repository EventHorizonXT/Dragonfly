//! Cross-platform native hardware `<video>` surface (macOS/iOS AVPlayer, Android Media3/ExoPlayer,
//! Windows Media Foundation) bound to `AppStore` signals.
//!
//! Renders behind custom Liquid Glass / FongMi TV HUD layers with `PointerEvents::None`.
//! Automatically stays inert in headless test runs or when `libmpv` is actively driving output.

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

/// Mounts the hardware-accelerated native `video()` surface bound to `store.player_stream_url`.
pub fn native_video_surface(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.is_headless_runtime.get() {
            return None;
        }
        if store.player_backend_name.with(|b| b == "libmpv") {
            return None;
        }
        let proxy_url = store.player_proxy_url.get();
        let url = if !proxy_url.trim().is_empty() {
            proxy_url
        } else {
            store.player_stream_url.get()
        };
        if !is_real_playable_url(&url) {
            return None;
        }

        let video_ref = element_ref();
        store.native_video_ref.set(Some(video_ref));

        Some(
            video(url)
                .element_ref(&video_ref)
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
                .controls(false)
                .paused(move || {
                    !matches!(
                        store.player_state.get(),
                        PlayerState::Playing | PlayerState::Buffering
                    )
                })
                .muted(move || store.player_muted.get())
                .volume(move || (store.player_volume.get() as f32 / 100.0).clamp(0.0, 1.0))
                .rate(move || store.player_rate.get().clamp(0.25, 4.0))
                .progress_interval(500.0)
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
                }),
        )
    })
}
