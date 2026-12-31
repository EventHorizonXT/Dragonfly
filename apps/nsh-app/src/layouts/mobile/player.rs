//! Mobile VOD Player (spec §3.4):
//! - Portrait (`mobile-player-portrait`): 16:9 black stage with touch gestures (horizontal seek,
//!   left vertical brightness, right vertical volume, double-tap transport, 450ms hold temporary 2×/3×), auto-hiding HUD
//!   (`mobile-player-hud`), scrubbable progress bar, 5-button transport, rate/2× toggle,
//!   source switch (`switch_player_source_preserve_episode`), 20-ep ranges & episode grid.
//! - Landscape (`mobile-player-landscape`): adapts cleanly to BOTH true `844×390` landscape
//!   AND narrow `390×844` immersive fullscreen! Features dimmed brightness overlay,
//!   gesture-equivalent controls, episode subtitle, prev/next, source switcher, playback rate,
//!   episode drawer, PiP, Cast, and auto-hiding HUD (`mobile-player-hud`).

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;
use nsh_core::{AccessibilityActionDef, AccessibilityValue};

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{episode_range_label, friendly_line_name, media_art_frame};
use crate::components::player_panels::{skip_marker_card, subtitle_url_row};
use crate::components::{
    danmaku_panel_section, danmaku_stage_overlay, native_video_surface,
    online_subtitle_search_section, styled_subtitle_overlay_cues, subtitle_style_controls,
};
use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, hit_slop_touch, is_store_dark,
    trigger_haptic,
};
use crate::layouts::mobile::mobile_has_blocking_modal;
use crate::layouts::tv::focus::episode_range_count;
use crate::state::{AppStore, format_duration_ms};

#[derive(Clone, Copy, PartialEq, Eq)]
enum GestureMode {
    None,
    Seek,
    Brightness,
    Volume,
    HoldBoost,
}

fn can_dispatch_tap(captured: u64, current: u64, interacting: bool, active: bool) -> bool {
    captured == current && !interacting && active
}

fn mobile_double_tap_zone(tap_x: f32, stage_w: f32) -> i32 {
    if !tap_x.is_finite() || !stage_w.is_finite() || stage_w <= 0.0 {
        return 0;
    }
    let fraction = tap_x / stage_w;
    if fraction < 0.3 {
        -10
    } else if fraction > 0.7 {
        10
    } else {
        0
    }
}

fn mobile_hold_boost_rate(base_rate: f32) -> f32 {
    if base_rate >= 1.95 { 3.0 } else { 2.0 }
}

/// Only this small edge button intercepts touches over AVPlayerViewController.
pub(super) fn return_to_custom_hud(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .top_0()
        .bottom_0()
        .left(move || px(safe_area().left.0 + 8.0))
        .justify_center()
        .pointer_events(PointerEvents::BoxNone)
        .child(
            button()
                .test_id("mobile-return-custom-hud")
                .h(px(44.0))
                .px_2()
                .justify_center()
                .rounded(px(Radius::PILL))
                .bg(rgba(0x101218bb))
                .on_press(move || store.set_ios_native_pip_controls(false))
                .child(text("返回自定义界面").text_xs().text_color(white())),
        )
}

pub(super) fn ios_options(
    store: AppStore,
    native_id: &'static str,
    background_id: &'static str,
    over_video: bool,
) -> impl IntoElement {
    let bg = move || {
        if over_video {
            AdaptiveColor::new(rgba(0x14161bdb), rgba(0x14161bdb))
        } else {
            theme().secondary
        }
    };
    let fg = move || {
        if over_video {
            AdaptiveColor::rgb(0xffffff, 0xffffff)
        } else {
            theme().foreground
        }
    };
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            button()
                .test_id(native_id)
                .h(px(44.0))
                .px_2()
                .rounded(px(Radius::CONTROL))
                .bg(bg)
                .items_center()
                .justify_center()
                .on_press(move || {
                    store
                        .set_ios_native_pip_controls(!store.ios_native_pip_controls.get_untracked())
                })
                .child(
                    text(move || {
                        if store.ios_native_pip_controls.get() {
                            "返回自定义界面"
                        } else {
                            "原生画中画 / AirPlay"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg),
                ),
        )
        .child(
            button()
                .test_id(background_id)
                .h(px(44.0))
                .px_2()
                .rounded(px(Radius::CONTROL))
                .bg(bg)
                .items_center()
                .justify_center()
                .on_press(move || {
                    store.set_background_playback_enabled(
                        !store.background_playback_enabled.get_untracked(),
                    );
                    if store.mobile_landscape.get_untracked() {
                        store.flash_mobile_player_hud(true);
                    }
                })
                .child(
                    text(move || {
                        if store.background_playback_enabled.get() {
                            "后台听剧：开"
                        } else {
                            "后台听剧：关"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg),
                ),
        )
}

pub fn mobile_player_view(store: AppStore) -> impl IntoElement {
    // Apple HIG Playing Video: universal keyboard support across Mac, iPhone, iPad (Magic Keyboard)
    // HIG-22: gate playback shortcuts behind blocking modal check; HIG-75: align Right seek (+30s) with HUD buttons!
    let opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };
    on_key_with("space", opts, move |_| {
        if !mobile_has_blocking_modal(store) {
            store.toggle_play_pause();
            store.flash_mobile_player_hud(true);
        }
    });
    on_key_with("left", opts, move |_| {
        if !mobile_has_blocking_modal(store) {
            store.seek_relative(-10_000);
            store.flash_mobile_player_hud(true);
        }
    });
    on_key_with("right", opts, move |_| {
        if !mobile_has_blocking_modal(store) {
            store.seek_relative(30_000);
            store.flash_mobile_player_hud(true);
        }
    });
    on_key_with("f", opts, move |_| {
        if !mobile_has_blocking_modal(store) {
            store.set_mobile_landscape(!store.mobile_landscape.get_untracked());
            store.flash_mobile_player_hud(true);
        }
    });
    // HIG-22: Esc handling is unified in mobile_shell::handle_mobile_back_or_escape (no duplicate window Escape handler).

    let win_w = signal(390.0f32);
    let win_h = signal(844.0f32);
    let scrub_preview_ms = signal(None::<u64>);
    let gesture_hint = signal(None::<String>);
    let portrait_sub_picker_open = signal(false);
    let drawer_tab = signal("episodes");
    let unlock_btn_visible = signal(false);
    let unlock_btn_nonce = signal(0u64);

    view()
        .relative()
        .flex_1()
        .bg(move || {
            if store.mobile_landscape.get() {
                AdaptiveColor::new(rgb(0x000000), rgb(0x000000))
            } else {
                theme().background
            }
        })
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            let h = bounds.size.height.0;
            if w > 120.0 {
                win_w.set(w);
            }
            if h > 120.0 {
                win_h.set(h);
            }
        })
        // Mode marker nodes preserving exact portrait/landscape test_ids without unmounting `<video>`!
        .child(when(
            move || !store.mobile_landscape.get(),
            || {
                view()
                    .test_id("mobile-player-portrait")
                    .absolute()
                    .inset_0()
                    .pointer_events(PointerEvents::None)
            },
        ))
        .child(when(store.mobile_landscape, || {
            view()
                .test_id("mobile-player-landscape")
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
        }))
        // Portrait top safe-area bar (collapses smoothly to 0px in fullscreen landscape)
        .child(
            view()
                .w_full()
                .h(move || {
                    if store.mobile_landscape.get() {
                        px(0.0)
                    } else {
                        px(safe_area().top.0)
                    }
                })
                .bg(rgb(0x000000)),
        )
        // SINGLE PERSISTENT VIDEO STAGE — NEVER destroyed across Portrait <-> Fullscreen Landscape / Resize / Subtitles!
        .child(
            view()
                .relative()
                .w_full()
                .h(move || px(mobile_stage_height(store, win_w, win_h)))
                .bg(rgb(0x000000))
                .overflow_hidden()
                // Subtle portrait fallback art (isolated inside its own dynamic before video)
                .child(dynamic(move || {
                    if store.mobile_landscape.get() {
                        return None;
                    }
                    let w = win_w.get().max(280.0);
                    let sh = mobile_stage_height(store, win_w, win_h);
                    Some(
                        view()
                            .absolute()
                            .inset_0()
                            .opacity(0.35)
                            .pointer_events(PointerEvents::None)
                            .child(media_art_frame(
                                &store.player_title.get(),
                                None,
                                w,
                                sh,
                                0.0,
                                false,
                            )),
                    )
                }))
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .pointer_events(PointerEvents::None)
                        .bg_linear_to_b()
                        .gradient_from(rgba(0x00000055))
                        .gradient_to(rgba(0x00000088)),
                )
                // THE ONE AND ONLY PERSISTENT NATIVE VIDEO SURFACE (AVPlayer survives portrait <-> landscape!)
                .child(native_video_surface(store))
                // Shared touch-gesture responder layer BEHIND HUD buttons
                .child(when(
                    move || !store.ios_native_pip_controls.get(),
                    move || {
                        attach_stage_gestures(
                            view()
                                .test_id("mobile-player-stage-hit")
                                .absolute()
                                .inset_0(),
                            store,
                            win_w,
                            scrub_preview_ms,
                            gesture_hint,
                            unlock_btn_visible,
                            unlock_btn_nonce,
                        )
                    },
                ))
                // Brightness dimming overlay
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .pointer_events(PointerEvents::None)
                        .bg(move || {
                            if store.ios_native_pip_controls.get() {
                                return rgba(0x00000000).to_hsla();
                            }
                            let dim = (1.0 - store.mobile_brightness.get() as f32 / 100.0)
                                .clamp(0.0, 0.72);
                            rgba(0x000000ff).to_hsla().alpha(dim)
                        }),
                )
                // Real-time Danmaku overlay (scrolling / top / bottom lanes)
                .child(dynamic(move || {
                    if store.ios_native_pip_controls.get() {
                        return None;
                    }
                    let sw = win_w.get().max(280.0);
                    let sh = mobile_stage_height(store, win_w, win_h);
                    let top_pad = if store.mobile_landscape.get() {
                        safe_area().top.0 + 12.0
                    } else {
                        8.0
                    };
                    danmaku_stage_overlay(store, sw, sh, top_pad)
                }))
                // Real-time external subtitle overlay honoring full SubtitleStyleConfig
                .child(dynamic(move || {
                    if store.ios_native_pip_controls.get() {
                        return None;
                    }
                    let cues = store.active_subtitle_cues();
                    if cues.is_empty() {
                        return None;
                    }
                    let style = store.subtitle_style.get();
                    let landscape = store.mobile_landscape.get();
                    let hud_on =
                        store.mobile_player_hud_visible.get() && !store.mobile_screen_locked.get();
                    let insets = safe_area();
                    let (side_pad, bottom_off, base_size) = if landscape {
                        let narrow = win_w.get() < 600.0;
                        let bo = insets.bottom.0
                            + if hud_on {
                                if narrow { 168.0 } else { 118.0 }
                            } else {
                                28.0
                            };
                        (28.0 + insets.left.0.max(insets.right.0), bo, 15.0)
                    } else {
                        let bo = if hud_on { 60.0 } else { 14.0 };
                        (14.0, bo, 12.5)
                    };
                    let sw = win_w.get().max(280.0);
                    let sh = mobile_stage_height(store, win_w, win_h);
                    Some(styled_subtitle_overlay_cues(
                        "mobile-subtitle-overlay",
                        &cues,
                        style,
                        base_size,
                        side_pad,
                        bottom_off,
                        Some((sw, sh)),
                    ))
                }))
                // Live gesture feedback pill (seek / brightness / volume / 2x)
                .child(when(
                    move || {
                        !store.ios_native_pip_controls.get() && gesture_hint.with(Option::is_some)
                    },
                    move || {
                        let solid = store.reduce_transparency.get();
                        view()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .pointer_events(PointerEvents::None)
                            .child(
                                view()
                                    .px_4()
                                    .py_2()
                                    .rounded(px(Radius::PILL))
                                    .bg(if solid {
                                        rgb(0x16171d)
                                    } else {
                                        rgba(0x09090bd0)
                                    })
                                    .child(
                                        text(move || gesture_hint.get().unwrap_or_default())
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(white()),
                                    ),
                            )
                    },
                ))
                // Portrait stage HUD overlay
                .child(when(
                    move || {
                        !store.ios_native_pip_controls.get()
                            && !store.mobile_landscape.get()
                            && store.mobile_player_hud_visible.get()
                    },
                    move || portrait_stage_hud(store, scrub_preview_ms),
                ))
                // Landscape fullscreen HUD, side Lock/PiP buttons, tune popover & right drawer
                .child(when(
                    move || !store.ios_native_pip_controls.get() && store.mobile_landscape.get(),
                    move || {
                        landscape_overlays(
                            store,
                            win_w,
                            scrub_preview_ms,
                            drawer_tab,
                            unlock_btn_visible,
                            unlock_btn_nonce,
                        )
                    },
                ))
                .child(when(store.ios_native_pip_controls, move || {
                    return_to_custom_hud(store)
                })),
        )
        // Below-stage scrollable portrait controls, subtitle picker, sources & 20-ep grid
        .child(when(
            move || !store.mobile_landscape.get(),
            move || {
                portrait_below_stage_body(store, win_w, scrub_preview_ms, portrait_sub_picker_open)
            },
        ))
}

fn mobile_stage_height(store: AppStore, win_w: Signal<f32>, win_h: Signal<f32>) -> f32 {
    let h = win_h.get().max(280.0);
    if store.mobile_landscape.get() {
        return h;
    }
    let w = win_w.get().max(280.0);
    let top_inset = safe_area().top.0;
    (w * 9.0 / 16.0).min((h - top_inset) * 0.56).round()
}

fn flash_unlock_button(visible: Signal<bool>, nonce: Signal<u64>) {
    let token = nonce.get_untracked().wrapping_add(1);
    nonce.set(token);
    visible.set(true);
    set_timeout(std::time::Duration::from_millis(3200), move || {
        if nonce.get_untracked() == token {
            visible.set(false);
        }
    });
}

/// Attaches horizontal-seek / left-brightness / right-volume / 450ms hold-to-boost touch responder
/// to a video stage surface. When landscape screen lock is active, gestures are blocked and
/// tapping flashes only the unified left-center unlock button.
fn attach_stage_gestures(
    stage: View,
    store: AppStore,
    stage_w_sig: Signal<f32>,
    scrub_preview_ms: Signal<Option<u64>>,
    gesture_hint: Signal<Option<String>>,
    unlock_btn_visible: Signal<bool>,
    unlock_btn_nonce: Signal<u64>,
) -> View {
    let mode = signal(GestureMode::None);
    let start_x = signal(0.0f32);
    let start_y = signal(0.0f32);
    let start_pos_ms = signal(0u64);
    let start_bright = signal(80i32);
    let start_vol = signal(80i32);
    let hold_nonce = signal(0u64);
    let pending_tap = signal(None::<std::time::Instant>);
    let tap_seq = signal(0u64);
    effect(move || {
        if lifecycle() != nsh_core::platform::Lifecycle::Active {
            tap_seq.update(|s| *s = s.wrapping_add(1));
            pending_tap.set(None);
            hold_nonce.update(|s| *s = s.wrapping_add(1));
            store.mobile_hold_rate.set(None);
            store.mobile_hud_interacting.set(false);
            gesture_hint.set(None);
            scrub_preview_ms.set(None);
            mode.set(GestureMode::None);
        }
    });
    let tap_window = std::time::Duration::from_millis(260);
    cleanup(move || {
        store.mobile_hold_rate.set(None);
        store.mobile_hud_interacting.set(false);
        gesture_hint.set(None);
        scrub_preview_ms.set(None);
    });

    let tap = move || {
        let now = std::time::Instant::now();
        if pending_tap
            .get_untracked()
            .is_some_and(|first| now.duration_since(first) <= tap_window)
        {
            pending_tap.set(None);
            let seconds =
                mobile_double_tap_zone(start_x.get_untracked(), stage_w_sig.get_untracked());
            let label = if seconds == 0 {
                store.toggle_play_pause();
                if store.player_user_paused.get_untracked() {
                    "已暂停"
                } else {
                    "继续播放"
                }
            } else {
                store.seek_relative(i64::from(seconds) * 1_000);
                if seconds < 0 {
                    "快退 10 秒"
                } else {
                    "快进 10 秒"
                }
            };
            gesture_hint.set(Some(label.to_owned()));
            let token = hold_nonce.get_untracked();
            set_timeout(std::time::Duration::from_millis(850), move || {
                if token == hold_nonce.get_untracked() {
                    gesture_hint.set(None);
                }
            });
            return;
        }
        pending_tap.set(Some(now));
        let captured = tap_seq.get_untracked();
        set_timeout(tap_window, move || {
            if pending_tap.get_untracked() != Some(now)
                || !can_dispatch_tap(
                    captured,
                    tap_seq.get_untracked(),
                    store.mobile_hud_interacting.get_untracked(),
                    lifecycle() == nsh_core::platform::Lifecycle::Active,
                )
            {
                return;
            }
            pending_tap.set(None);
            if store.mobile_screen_locked.get_untracked()
                || store.ios_native_pip_controls.get_untracked()
            {
                return;
            }
            if store.mobile_player_hud_visible.get_untracked() {
                store.mobile_player_tune_open.set(false);
                store.mobile_player_hud_visible.set(false);
            } else {
                store.flash_mobile_player_hud(true);
            }
        });
    };

    // HIG-76: Distinguish normal release from system touch cancellation (`terminated = true`):
    // cancellation cleans gesture state (and restores HoldBoost) WITHOUT toggling HUD or closing tune panel!
    let finish_gesture = move |commit_seek: bool, terminated: bool| {
        hold_nonce.update(|n| *n = n.wrapping_add(1));
        let m = mode.get_untracked();
        if m == GestureMode::HoldBoost {
            store.mobile_hold_rate.set(None);
        }
        if terminated || m != GestureMode::None || !store.mobile_hud_interacting.get_untracked() {
            pending_tap.set(None);
        }
        mode.set(GestureMode::None);
        store.mobile_hud_interacting.set(false);
        gesture_hint.set(None);
        let preview = scrub_preview_ms.get_untracked();
        scrub_preview_ms.set(None);
        if store.mobile_landscape.get_untracked() && store.mobile_screen_locked.get_untracked() {
            if commit_seek && !terminated {
                flash_unlock_button(unlock_btn_visible, unlock_btn_nonce);
            }
            return;
        }
        match m {
            GestureMode::Seek => {
                if commit_seek
                    && !terminated
                    && let Some(target_ms) = preview
                {
                    let cur = store.player_position_ms.get_untracked();
                    let delta = target_ms as i64 - cur as i64;
                    if delta != 0 {
                        store.seek_relative(delta);
                    }
                }
                if !terminated {
                    store.flash_mobile_player_hud(true);
                }
            }
            GestureMode::HoldBoost | GestureMode::Brightness | GestureMode::Volume => {
                if !terminated {
                    store.flash_mobile_player_hud(true);
                }
            }
            GestureMode::None
                if !terminated && lifecycle() == nsh_core::platform::Lifecycle::Active =>
            {
                tap()
            }
            GestureMode::None => {}
        }
    };

    stage
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |ev: &ResponderEvent| {
            // Cancel the first timer on DOWN, keeping only its timestamp until
            // a second short release confirms a double tap.
            tap_seq.update(|n| *n = n.wrapping_add(1));
            if store.mobile_landscape.get_untracked() && store.mobile_screen_locked.get_untracked()
            {
                mode.set(GestureMode::None);
                return;
            }
            gesture_hint.set(None);
            let x = ev.location.x.0;
            let y = ev.location.y.0;
            start_x.set(x);
            start_y.set(y);
            start_pos_ms.set(store.player_position_ms.get_untracked());
            start_bright.set(store.mobile_brightness.get_untracked() as i32);
            start_vol.set(store.player_volume.get_untracked() as i32);
            mode.set(GestureMode::None);
            scrub_preview_ms.set(None);
            store.mobile_hud_interacting.set(true);

            let token = hold_nonce.get_untracked().wrapping_add(1);
            hold_nonce.set(token);
            set_timeout(std::time::Duration::from_millis(450), move || {
                if hold_nonce.get_untracked() == token
                    && mode.get_untracked() == GestureMode::None
                    && !store.mobile_screen_locked.get_untracked()
                    && lifecycle() == nsh_core::platform::Lifecycle::Active
                {
                    mode.set(GestureMode::HoldBoost);
                    // Temporary native rate override leaves the user's base speed and
                    // the explicit 2x button intact, including rapid cancellation.
                    let boost = mobile_hold_boost_rate(store.player_rate.get_untracked());
                    store.mobile_hold_rate.set(Some(boost));
                    gesture_hint.set(Some(format!("{boost:.1}× 倍速播放中")));
                }
            });
        })
        .on_responder_move(move |ev: &ResponderEvent| {
            if store.mobile_landscape.get_untracked() && store.mobile_screen_locked.get_untracked()
            {
                return;
            }
            let dx = ev.location.x.0 - start_x.get_untracked();
            let dy = ev.location.y.0 - start_y.get_untracked();
            let cur_mode = mode.get_untracked();
            if cur_mode == GestureMode::HoldBoost {
                return;
            }
            if cur_mode == GestureMode::None {
                if dx.abs() < 10.0 && dy.abs() < 10.0 {
                    return;
                }
                hold_nonce.update(|n| *n = n.wrapping_add(1));
                if dx.abs() >= dy.abs() {
                    mode.set(GestureMode::Seek);
                } else if start_x.get_untracked() < stage_w_sig.get_untracked() * 0.5 {
                    mode.set(GestureMode::Brightness);
                } else {
                    mode.set(GestureMode::Volume);
                }
            }
            match mode.get_untracked() {
                GestureMode::Seek => {
                    let w = stage_w_sig.get_untracked().max(120.0);
                    let delta_ms = (dx / w * 120_000.0).round() as i64;
                    let dur = store.player_duration_ms.get_untracked();
                    let raw = (start_pos_ms.get_untracked() as i64 + delta_ms).max(0) as u64;
                    let target = if dur > 0 { raw.min(dur) } else { raw };
                    scrub_preview_ms.set(Some(target));
                    gesture_hint.set(Some(format!(
                        "跳转至 {} / {}",
                        format_duration_ms(target),
                        format_duration_ms(dur)
                    )));
                }
                GestureMode::Brightness => {
                    let delta = (-dy / 160.0 * 100.0).round() as i32;
                    let next = (start_bright.get_untracked() + delta).clamp(10, 100);
                    store.mobile_brightness.set(next as u8);
                    gesture_hint.set(Some(format!("亮度 {next}%")));
                }
                GestureMode::Volume => {
                    let delta = (-dy / 160.0 * 100.0).round() as i32;
                    let next = (start_vol.get_untracked() + delta).clamp(0, 100);
                    let cur = store.player_volume.get_untracked() as i32;
                    if next != cur {
                        store.adjust_volume((next - cur) as i16);
                    }
                    gesture_hint.set(Some(format!("音量 {next}%")));
                }
                _ => {}
            }
        })
        .on_responder_release(move |_: &ResponderEvent| finish_gesture(true, false))
        .on_responder_terminate(move |_: &ResponderEvent| finish_gesture(false, true))
}

/// Interactive scrubbable progress bar committing a single seek on release.
/// HIG-19: 44pt touch target + full `AccessibilityRole::Adjustable` value and increment/decrement actions.
fn scrub_bar(
    tid: &'static str,
    store: AppStore,
    preview_ms: Signal<Option<u64>>,
    track_bg: Rgba,
) -> impl IntoElement {
    let track_w = signal(240.0f32);
    let dragging = signal(false);

    view()
        .test_id(tid)
        .accessible(true)
        .focusable(true)
        .role(AccessibilityRole::Adjustable)
        .label("播放进度")
        .accessibility_value(move || {
            let pos = preview_ms
                .get()
                .unwrap_or_else(|| store.player_position_ms.get());
            let dur = store.player_duration_ms.get();
            Some(AccessibilityValue {
                min: Some(0.0),
                max: Some((dur as f32 / 1000.0).max(0.0)),
                now: Some((pos as f32 / 1000.0).max(0.0)),
                text: Some(
                    format!("{} / {}", format_duration_ms(pos), format_duration_ms(dur)).into(),
                ),
                ..Default::default()
            })
        })
        .accessibility_actions(vec![
            AccessibilityActionDef {
                name: "increment".into(),
                label: Some("快进 10 秒".into()),
            },
            AccessibilityActionDef {
                name: "decrement".into(),
                label: Some("快退 10 秒".into()),
            },
        ])
        .on_accessibility_action(move |action: &str| match action {
            "increment" => {
                store.seek_relative(10_000);
                store.flash_mobile_player_hud(true);
            }
            "decrement" => {
                store.seek_relative(-10_000);
                store.flash_mobile_player_hud(true);
            }
            _ => {}
        })
        .h(px(44.0))
        .justify_center()
        .on_layout(move |b: &Bounds<Points>| {
            if b.size.width.0 > 40.0 {
                track_w.set(b.size.width.0);
            }
        })
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |ev: &ResponderEvent| {
            dragging.set(true);
            store.mobile_hud_interacting.set(true);
            let dur = store.player_duration_ms.get_untracked();
            if dur > 0 {
                let ratio = (ev.location.x.0 / track_w.get_untracked().max(1.0)).clamp(0.0, 1.0);
                preview_ms.set(Some((dur as f32 * ratio).round() as u64));
            }
        })
        .on_responder_move(move |ev: &ResponderEvent| {
            let dur = store.player_duration_ms.get_untracked();
            if dur > 0 {
                let ratio = (ev.location.x.0 / track_w.get_untracked().max(1.0)).clamp(0.0, 1.0);
                preview_ms.set(Some((dur as f32 * ratio).round() as u64));
            }
        })
        .on_responder_release(move |ev: &ResponderEvent| {
            let dur = store.player_duration_ms.get_untracked();
            if dur > 0 {
                let ratio = (ev.location.x.0 / track_w.get_untracked().max(1.0)).clamp(0.0, 1.0);
                let target = (dur as f32 * ratio).round() as u64;
                let cur = store.player_position_ms.get_untracked();
                let delta = target as i64 - cur as i64;
                if delta != 0 {
                    store.seek_relative(delta);
                }
            }
            preview_ms.set(None);
            dragging.set(false);
            store.mobile_hud_interacting.set(false);
            store.flash_mobile_player_hud(true);
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            preview_ms.set(None);
            dragging.set(false);
            store.mobile_hud_interacting.set(false);
            store.flash_mobile_player_hud(true);
        })
        .child(
            view()
                .w_full()
                .h(px(4.0))
                .rounded(px(Radius::PILL))
                .bg(track_bg)
                .overflow_hidden()
                .child(view().h_full().bg(rgb(0x4a9eff)).w(move || {
                    let dur = store.player_duration_ms.get();
                    let pos = preview_ms
                        .get()
                        .unwrap_or_else(|| store.player_position_ms.get());
                    let pct = if dur > 0 {
                        (pos as f32 / dur as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    relative(pct)
                })),
        )
}

fn portrait_stage_hud(store: AppStore, scrub_preview_ms: Signal<Option<u64>>) -> impl IntoElement {
    dynamic(move || {
        let solid = store.reduce_transparency.get();
        view()
            .test_id("mobile-player-hud")
            .absolute()
            .inset_0()
            .p(px(10.0))
            .justify_between()
            .pointer_events(PointerEvents::BoxNone)
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(stage_icon_btn(
                        "mobile-player-back",
                        "返回",
                        AppIcon::Shared(TvIcon::Back),
                        solid,
                        move || store.go_back(),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .gap(px(8.0))
                            .child(store.supports_ios_native_controls().then(|| {
                                stage_icon_btn(
                                    "mobile-pt-native-controls",
                                    "原生画中画 / AirPlay",
                                    AppIcon::PictureInPicture,
                                    solid,
                                    move || store.set_ios_native_pip_controls(true),
                                )
                            }))
                            // HIG-20: Only expose PiP / Cast buttons when supported by runtime host
                            .child(store.supports_system_pip().then(|| {
                                stage_icon_btn(
                                    "mobile-btn-pip",
                                    "画中画",
                                    AppIcon::PictureInPicture,
                                    solid,
                                    move || {
                                        store.toggle_pip();
                                        store.flash_mobile_player_hud(true);
                                    },
                                )
                            }))
                            .child(store.supports_system_cast().then(|| {
                                stage_icon_btn(
                                    "mobile-btn-cast",
                                    "投屏",
                                    AppIcon::Cast,
                                    solid,
                                    move || {
                                        store.trigger_cast();
                                        store.flash_mobile_player_hud(true);
                                    },
                                )
                            })),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(
                        text(move || {
                            let cur = scrub_preview_ms
                                .get()
                                .unwrap_or_else(|| store.player_position_ms.get());
                            format!(
                                "{} / {}",
                                format_duration_ms(cur),
                                format_duration_ms(store.player_duration_ms.get()),
                            )
                        })
                        .text_xs()
                        .tabular_nums()
                        .text_color(rgb(0x7cc0ff)),
                    )
                    .child(stage_icon_btn(
                        "mobile-btn-landscape",
                        "全屏横屏",
                        AppIcon::Shared(TvIcon::Maximize),
                        solid,
                        move || {
                            store.mobile_player_hud_visible.set(true);
                            store.set_mobile_landscape(true);
                            store.flash_mobile_player_hud(true);
                        },
                    )),
            )
    })
}

fn portrait_below_stage_body(
    store: AppStore,
    win_w: Signal<f32>,
    scrub_preview_ms: Signal<Option<u64>>,
    portrait_sub_picker_open: Signal<bool>,
) -> impl IntoElement {
    scroll().flex_1().child(dynamic(move || {
        let bottom_inset = safe_area().bottom.0;
        let w = win_w.get().max(280.0);
        let u = (w - 32.0).max(240.0);
        let is_dark = is_store_dark(store);

        let (has_prev, has_next) = {
            let active_flag = store
                .active_vod_play_target
                .with(|a| a.as_ref().map(|a| a.play_flag.clone()).unwrap_or_default());
            let cur_idx = store
                .active_vod_play_target
                .with(|a| a.as_ref().map_or(0, |a| a.episode_index));
            store.active_vod_play_target.with(|active| {
                let d = active.as_ref().map(|a| &a.detail_snapshot);
                let len = d
                    .as_ref()
                    .and_then(|det| {
                        det.play_sources
                            .iter()
                            .find(|s| s.flag == active_flag)
                            .or_else(|| det.play_sources.first())
                    })
                    .map(|s| s.episodes.len())
                    .unwrap_or(0);
                (cur_idx > 0 && len > 1, len > 1 && cur_idx + 1 < len)
            })
        };

        view()
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(bottom_inset + 24.0))
            .gap(px(16.0))
            // Title & subtitle
            .child(
                view()
                    .gap(px(4.0))
                    .child(
                        text(move || store.player_title.get())
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .number_of_lines(1)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(move || store.player_subtitle.get())
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(move || store.player_notice.get())
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().accent_foreground),
                    ),
            )
            // Scrubbable progress bar + times
            .child(
                view()
                    .gap(px(4.0))
                    .child(scrub_bar(
                        "mobile-portrait-scrub",
                        store,
                        scrub_preview_ms,
                        if is_dark {
                            rgba(0xffffff2e)
                        } else {
                            rgba(0x1819202e)
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .child(
                                text(move || {
                                    let cur = scrub_preview_ms
                                        .get()
                                        .unwrap_or_else(|| store.player_position_ms.get());
                                    format_duration_ms(cur)
                                })
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                text(move || format_duration_ms(store.player_duration_ms.get()))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            ),
                    ),
            )
            // Centered 5-button transport row
            .child(
                view()
                    .flex_row()
                    .justify_center()
                    .items_center()
                    .gap(px(12.0))
                    .child(portrait_icon_btn(
                        "mobile-player-prev",
                        "上一集",
                        AppIcon::Shared(TvIcon::SkipPrev),
                        is_dark,
                        !has_prev,
                        move || store.step_vod_episode(-1),
                    ))
                    .child(portrait_icon_btn(
                        "mobile-portrait-back10",
                        "快退 10 秒",
                        AppIcon::Shared(TvIcon::Rewind),
                        is_dark,
                        false,
                        move || store.seek_relative(-10_000),
                    ))
                    .child(
                        button()
                            .test_id("mobile-portrait-toggle")
                            .accessibility_label(match store.player_state.get() {
                                PlayerState::Playing => "暂停",
                                _ => "播放",
                            })
                            .w(px(56.0))
                            .h(px(56.0))
                            .rounded(px(Radius::PILL))
                            .bg(move || {
                                if is_dark {
                                    theme().primary
                                } else {
                                    theme().accent_foreground
                                }
                            })
                            .items_center()
                            .justify_center()
                            .on_press(move || store.toggle_play_pause())
                            .child(dynamic(move || {
                                let playing =
                                    matches!(store.player_state.get(), PlayerState::Playing);
                                app_icon(
                                    AppIcon::Shared(if playing {
                                        TvIcon::Pause
                                    } else {
                                        TvIcon::Play
                                    }),
                                    24.0,
                                    if is_dark {
                                        IconColors::primary_fg(true)
                                    } else {
                                        IconColors::white()
                                    },
                                )
                            })),
                    )
                    .child(portrait_icon_btn(
                        "mobile-portrait-fwd30",
                        "快进 30 秒",
                        AppIcon::Shared(TvIcon::FastForward),
                        is_dark,
                        false,
                        move || store.seek_relative(30_000),
                    ))
                    .child(portrait_icon_btn(
                        "mobile-player-next",
                        "下一集",
                        AppIcon::Shared(TvIcon::SkipNext),
                        is_dark,
                        !has_next,
                        move || store.step_vod_episode(1),
                    )),
            )
            // Always-accessible 1-tap hardware Landscape Fullscreen CTA (works even with iOS Portrait Orientation Lock on!)
            .child(
                view().flex_row().justify_center().child(
                    button()
                        .test_id("mobile-portrait-btn-landscape")
                        .accessibility_label("横屏全屏播放")
                        .h(px(44.0))
                        .px(px(18.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(move || {
                            store.mobile_player_hud_visible.set(true);
                            store.set_mobile_landscape(true);
                            store.flash_mobile_player_hud(true);
                        })
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Maximize),
                            15.0,
                            IconColors::primary(is_dark),
                        ))
                        .child(
                            text("横屏全屏播放")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                ),
            )
            .child(store.supports_ios_native_controls().then(|| {
                ios_options(
                    store,
                    "mobile-btn-ios-native-pip",
                    "mobile-background-playback",
                    false,
                )
            }))
            // Rate & volume quick row
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        view().flex_row().gap(px(6.0)).children(
                            [(1.0f32, "1.0×"), (1.5, "1.5×"), (2.0, "2.0×")]
                                .into_iter()
                                .map(move |(r, lbl)| {
                                    let active = (store.player_rate.get() - r).abs() < 0.05;
                                    let tid = if (r - 2.0).abs() < 0.05 {
                                        "mobile-portrait-2x".to_string()
                                    } else {
                                        format!("mobile-portrait-rate-{r:.1}")
                                    };
                                    button()
                                        .test_id(&tid)
                                        .selected(active)
                                        .h(px(44.0))
                                        .px_3()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(Radius::PILL))
                                        .bg(
                                            move || {
                                                if active { theme().accent } else { theme().card }
                                            },
                                        )
                                        .border_1()
                                        .border_color(move || {
                                            if active {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .on_press(move || {
                                            if (r - 2.0).abs() < 0.05 {
                                                let next =
                                                    !store.mobile_long_press_2x.get_untracked();
                                                store.set_mobile_2x(next);
                                            } else {
                                                store.mobile_long_press_2x.set(false);
                                                store.set_playback_rate(r);
                                            }
                                        })
                                        .child(
                                            text(lbl)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .text_color(move || {
                                                    if active {
                                                        theme().accent_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        )
                                }),
                        ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(app_icon(
                                AppIcon::Shared(TvIcon::Volume),
                                16.0,
                                IconColors::muted(is_dark),
                            ))
                            .child(
                                text(move || format!("{}%", store.player_volume.get()))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            ),
                    ),
            )
            // Portrait subtitle track selector (inline track list, no blind cycling!) + local import
            .child(
                view()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                button()
                                    .test_id("mobile-portrait-subtitle")
                                    .h(px(44.0))
                                    .px_3()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || {
                                        if store.player_active_subtitle_index.get().is_some()
                                            || portrait_sub_picker_open.get()
                                        {
                                            theme().accent
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if store.player_active_subtitle_index.get().is_some()
                                            || portrait_sub_picker_open.get()
                                        {
                                            theme().primary
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .on_press(move || {
                                        portrait_sub_picker_open.update(|v| *v = !*v);
                                    })
                                    .child(
                                        text(move || {
                                            let cur = store.player_active_subtitle_index.get();
                                            let subs = store.player_subtitles.get();
                                            match cur.and_then(|i| subs.get(i)) {
                                                Some(s) => format!("字幕：{}", s.name),
                                                None if !subs.is_empty() => {
                                                    format!("字幕 · 关（{}轨）", subs.len())
                                                }
                                                None => "字幕 / 在线搜".to_string(),
                                            }
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(
                                            move || {
                                                if store
                                                    .player_active_subtitle_index
                                                    .get()
                                                    .is_some()
                                                {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("mobile-portrait-subtitle-import")
                                    .h(px(44.0))
                                    .px_3()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .on_press(move || store.pick_local_subtitle_file())
                                    .child(
                                        text("+ 本地字幕")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("mobile-portrait-danmaku")
                                    .h(px(44.0))
                                    .px_3()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || {
                                        if store.danmaku_settings.with(|s| s.enabled) {
                                            theme().accent
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if store.danmaku_settings.with(|s| s.enabled) {
                                            theme().primary
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .on_press(move || store.toggle_danmaku())
                                    .child(
                                        text(move || {
                                            if store.danmaku_settings.with(|s| s.enabled) {
                                                "弹幕 · 开"
                                            } else {
                                                "弹幕 · 关"
                                            }
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(
                                            move || {
                                                if store.danmaku_settings.with(|s| s.enabled) {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            },
                                        ),
                                    ),
                            ),
                    )
                    .child(when(portrait_sub_picker_open, move || {
                        let subs = store.player_subtitles.get();
                        let active_sub = store.player_active_subtitle_index.get();
                        view()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .overflow_hidden()
                                    .child(
                                        button()
                                            .min_h(px(44.0))
                                            .px_3()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .bg(move || {
                                                if active_sub.is_none() {
                                                    theme().accent
                                                } else {
                                                    AdaptiveColor::TRANSPARENT
                                                }
                                            })
                                            .on_press(move || {
                                                store.select_subtitle_track(None);
                                                portrait_sub_picker_open.set(false);
                                            })
                                            .child(
                                                text("关闭字幕")
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        if active_sub.is_none() {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                            .child(active_sub.is_none().then(|| {
                                                app_icon(
                                                    AppIcon::Shared(TvIcon::Check),
                                                    14.0,
                                                    IconColors::primary(is_dark),
                                                )
                                            })),
                                    )
                                    .children(subs.into_iter().enumerate().map(
                                        move |(idx, sub)| {
                                            let selected = active_sub == Some(idx);
                                            button()
                                                .min_h(px(44.0))
                                                .px_3()
                                                .border_t_1()
                                                .border_color(move || theme().border)
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .bg(move || {
                                                    if selected {
                                                        theme().accent
                                                    } else {
                                                        AdaptiveColor::TRANSPARENT
                                                    }
                                                })
                                                .on_press(move || {
                                                    store.select_subtitle_track(Some(idx));
                                                    portrait_sub_picker_open.set(false);
                                                })
                                                .child(
                                                    text(sub.name)
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .text_xs()
                                                        .number_of_lines(1)
                                                        .font_weight(if selected {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(move || {
                                                            if selected {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                )
                                                .child(selected.then(|| {
                                                    app_icon(
                                                        AppIcon::Shared(TvIcon::Check),
                                                        14.0,
                                                        IconColors::primary(is_dark),
                                                    )
                                                }))
                                        },
                                    )),
                            )
                            .child(subtitle_url_row(store, "mobile-pt", true))
                            .child(subtitle_style_controls(store))
                            .child(online_subtitle_search_section(store, "mobile-pt", true))
                    })),
            )
            .child(skip_marker_card(store, "mobile-pt", true))
            // Quick source switcher + 20-ep range tabs + episode grid
            .child(dynamic(move || {
                let detail = store.active_vod_play_target.get()?.detail_snapshot;
                let active_flag = store
                    .active_vod_play_target
                    .with(|a| a.as_ref().map(|a| a.play_flag.clone()).unwrap_or_default());
                let active_src = detail
                    .play_sources
                    .iter()
                    .find(|s| s.flag == active_flag)
                    .or_else(|| detail.play_sources.first())
                    .cloned();
                let total_eps = active_src.as_ref().map(|s| s.episodes.len()).unwrap_or(0);
                let range_count = episode_range_count(total_eps);
                let range_idx = store.tv_episode_range_idx.get();
                let reverse = store.tv_episode_reverse.get();
                let rendered_gen = store.player_ui_stream_gen.get();
                let visible_eps = store.visible_player_episodes();
                let ep_gap = 8.0;
                let ep_cols = if u < 400.0 { 3 } else { 4 };
                let ep_w = ((u - ep_gap * (ep_cols as f32 - 1.0)) / ep_cols as f32).floor();

                Some(
                    view()
                        .gap(px(12.0))
                        .child(
                            text("切换线路（自动续播）")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(scroll().horizontal().child(
                            view().flex_row().gap(px(8.0)).children(
                                detail.play_sources.iter().enumerate().map(move |(i, s)| {
                                    let flag = s.flag.clone();
                                    let label = friendly_line_name(&flag, i);
                                    let selected = flag == active_flag;
                                    let click_f = flag.clone();
                                    button()
                                        .test_id(&format!("mobile-player-src-{flag}"))
                                        .selected(selected)
                                        .h(px(44.0))
                                        .px_3()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(Radius::PILL))
                                        .border_1()
                                        .border_color(move || {
                                            if selected {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if selected {
                                                theme().accent
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .on_press(move || {
                                            store.switch_player_source_preserve_episode(
                                                click_f.clone(),
                                            );
                                        })
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if selected {
                                                        theme().accent_foreground
                                                    } else {
                                                        theme().card_foreground
                                                    }
                                                }),
                                        )
                                }),
                            ),
                        ))
                        .child(
                            text("选集")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child((range_count > 1).then(|| {
                            scroll()
                                .horizontal()
                                .child(view().flex_row().gap(px(8.0)).children(
                                    (0..range_count).map(move |r| {
                                        let lbl = episode_range_label(total_eps, r, reverse);
                                        let active_r = r == range_idx;
                                        button()
                                            .selected(active_r)
                                            .h(px(44.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .rounded(px(Radius::PILL))
                                            .bg(move || {
                                                if active_r {
                                                    theme().accent
                                                } else {
                                                    theme().card
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || {
                                                if active_r {
                                                    theme().primary
                                                } else {
                                                    theme().border
                                                }
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.tv_episode_range_idx.set(r);
                                            })
                                            .child(
                                                text(lbl)
                                                    .text_xs()
                                                    .font_weight(if active_r {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .tabular_nums()
                                                    .text_color(move || {
                                                        if active_r {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().muted_foreground
                                                        }
                                                    }),
                                            )
                                    }),
                                ))
                        }))
                        .child(if let Some(src) = active_src {
                            let f = src.flag;
                            view().flex_row().flex_wrap().gap(px(ep_gap)).children(
                                visible_eps.into_iter().map(move |(real_idx, ep)| {
                                    let flag_ep = f.clone();
                                    let is_active = store
                                        .active_vod_play_target
                                        .with(|a| a.as_ref().map_or(0, |a| a.episode_index))
                                        == real_idx;
                                    episode_pill_sized(
                                        ep,
                                        real_idx,
                                        format!("mobile-player-ep-{real_idx}"),
                                        is_active,
                                        Some(ep_w),
                                        is_dark,
                                        move |idx, _| {
                                            store.play_active_vod_episode(
                                                rendered_gen,
                                                flag_ep.clone(),
                                                idx,
                                            );
                                        },
                                    )
                                }),
                            )
                        } else {
                            view()
                        }),
                )
            }))
    }))
}

/// Adaptive fullscreen landscape overlays (HUD, unified Left Lock/Unlock, Right PiP,
/// tune popover & 3-tab right drawer) rendered cleanly ABOVE the persistent video stage!
fn landscape_overlays(
    store: AppStore,
    win_w: Signal<f32>,
    scrub_preview_ms: Signal<Option<u64>>,
    drawer_tab: Signal<&'static str>,
    unlock_btn_visible: Signal<bool>,
    unlock_btn_nonce: Signal<u64>,
) -> impl IntoElement {
    let ep_drawer_open = store.mobile_player_drawer_open;
    let tune_panel_open = store.mobile_player_tune_open;

    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        // HUD Overlay (auto-hides after 4s while playing and stays hidden while locked!)
        .child(when(
            move || !store.mobile_screen_locked.get() && store.mobile_player_hud_visible.get(),
            move || {
            dynamic(move || {
                let cfg = GlassConfig::from_store(store);
                let solid = cfg.reduce_transparency;
                let is_dark = true; // Video HUD stays high-contrast dark over black video stage
                let insets = safe_area();
                let narrow = win_w.get() < 600.0;

                let (has_prev, has_next, next_source_flag) = {
                    let active_flag = store.active_vod_play_target.with(|a| a.as_ref().map(|a| a.play_flag.clone()).unwrap_or_default());
                    let cur_idx = store.active_vod_play_target.with(|a| a.as_ref().map_or(0, |a| a.episode_index));
                    store.active_vod_play_target.with(|active| { let d = active.as_ref().map(|a| &a.detail_snapshot);
                        let Some(det) = d.as_ref() else {
                            return (false, false, None);
                        };
                        let len = det
                            .play_sources
                            .iter()
                            .find(|s| s.flag == active_flag)
                            .or_else(|| det.play_sources.first())
                            .map(|s| s.episodes.len())
                            .unwrap_or(0);
                        let next_src = if det.play_sources.len() > 1 {
                            let cur_si = det
                                .play_sources
                                .iter()
                                .position(|s| s.flag == active_flag)
                                .unwrap_or(0);
                            Some(
                                det.play_sources[(cur_si + 1) % det.play_sources.len()]
                                    .flag
                                    .clone(),
                            )
                        } else {
                            None
                        };
                        (
                            cur_idx > 0 && len > 1,
                            len > 1 && cur_idx + 1 < len,
                            next_src,
                        )
                    })
                };

                let hud_cfg = GlassConfig {
                    is_dark: true,
                    ..cfg
                };

                // Apple TV corner-floating top pills (independent 44pt containers, zero overlapping hit slop — HIG-77)
                let top_left_pill = apply_liquid_glass(
                    view()
                        .self_start()
                        .max_w(px(if narrow { 248.0 } else { 420.0 }))
                        .h(px(48.0))
                        .pl(px(2.0))
                        .pr(px(14.0))
                        .rounded(px(Radius::PILL))
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(compact_glass_circle_btn(
                            "mobile-btn-exit-landscape",
                            "退出横屏",
                            AppIcon::ExitFullscreen,
                            solid,
                            move || {
                                ep_drawer_open.set(false);
                                tune_panel_open.set(false);
                                store.set_mobile_landscape(false);
                            },
                        ))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    text(move || store.player_title.get())
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .number_of_lines(1)
                                        .text_color(white()),
                                )
                                .child(
                                    text(move || store.player_subtitle.get())
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_xs()
                                        .number_of_lines(1)
                                        .text_color(rgba(0xffffffb8)),
                                ),
                        ),
                    GlassKind::MediaGlass,
                    hud_cfg,
                );

                let top_right_pill = apply_liquid_glass(
                    view()
                        .self_end()
                        .h(px(48.0))
                        .px(px(2.0))
                        .rounded(px(Radius::PILL))
                        .flex_row()
                        .items_center()
                        .gap(px(2.0))
                        .child(compact_glass_circle_btn(
                            "mobile-ls-flip-orientation",
                            "翻转横屏方向",
                            AppIcon::Shared(TvIcon::Refresh),
                            solid,
                            move || {
                                store.flip_mobile_landscape_side();
                                store.flash_mobile_player_hud(true);
                            },
                        ))
                        .child(store.supports_ios_native_controls().then(|| compact_glass_circle_btn(
                            "mobile-btn-ios-native-pip", "原生画中画 / AirPlay",
                            AppIcon::PictureInPicture, solid, move || store.set_ios_native_pip_controls(true)
                        )))
                        .child(compact_glass_circle_btn(
                            "mobile-ls-tune",
                            "画面与音量调节",
                            AppIcon::Brightness,
                            solid,
                            move || {
                                tune_panel_open.update(|v| *v = !*v);
                                store.flash_mobile_player_hud(true);
                            },
                        ))
                        .child(store.supports_system_cast().then(|| {
                            compact_glass_circle_btn(
                                "mobile-ls-cast",
                                "投屏",
                                AppIcon::Cast,
                                solid,
                                move || {
                                    store.trigger_cast();
                                    store.flash_mobile_player_hud(true);
                                },
                            )
                        })),
                    GlassKind::MediaGlass,
                    hud_cfg,
                );

                let top_row = view()
                    .w_full()
                    .flex_row()
                    .justify_between()
                    .items_start()
                    .gap(px(8.0))
                    .pointer_events(PointerEvents::BoxNone)
                    .child(top_left_pill)
                    .child(
                        view()
                            .items_end()
                            .gap(px(8.0))
                            .pointer_events(PointerEvents::BoxNone)
                            .child(top_right_pill)
                            // Compact floating Brightness/Volume popover ONLY when user taps Tune icon
                            .child(when(tune_panel_open, move || {
                                let popover = view()
                                    .test_id("mobile-ls-tune-popover")
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .gap(px(8.0))
                                    .rounded(px(Radius::CARD))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(app_icon(AppIcon::Brightness, 14.0, "#7CC0FF"))
                                            .child(
                                                text(move || {
                                                    format!(
                                                        "亮度 {}%",
                                                        store.mobile_brightness.get()
                                                    )
                                                })
                                                .test_id("mobile-brightness-label")
                                                .w(px(66.0))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .text_color(white()),
                                            )
                                            .child(compact_stage_btn(
                                                "mobile-gesture-bright-down",
                                                "亮度减",
                                                AppIcon::Minus,
                                                solid,
                                                move || {
                                                    store.adjust_mobile_brightness(-10);
                                                    store.flash_mobile_player_hud(true);
                                                },
                                            ))
                                            .child(compact_stage_btn(
                                                "mobile-gesture-bright-up",
                                                "亮度加",
                                                AppIcon::Plus,
                                                solid,
                                                move || {
                                                    store.adjust_mobile_brightness(10);
                                                    store.flash_mobile_player_hud(true);
                                                },
                                            )),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Volume),
                                                14.0,
                                                "#7CC0FF",
                                            ))
                                            .child(
                                                text(move || {
                                                    format!("音量 {}%", store.player_volume.get())
                                                })
                                                .test_id("mobile-volume-label")
                                                .w(px(66.0))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .text_color(white()),
                                            )
                                            .child(compact_stage_btn(
                                                "mobile-gesture-vol-down",
                                                "音量减",
                                                AppIcon::Minus,
                                                solid,
                                                move || {
                                                    store.adjust_volume(-10);
                                                    store.flash_mobile_player_hud(true);
                                                },
                                            ))
                                            .child(compact_stage_btn(
                                                "mobile-gesture-vol-up",
                                                "音量加",
                                                AppIcon::Plus,
                                                solid,
                                                move || {
                                                    store.adjust_volume(10);
                                                    store.flash_mobile_player_hud(true);
                                                },
                                            )),
                                    )
                                    .child(store.supports_ios_native_controls().then(|| ios_options(
                                        store, "mobile-ls-native-controls", "mobile-ls-background-playback", true,
                                    )));
                                apply_liquid_glass(popover, GlassKind::MediaGlass, hud_cfg)
                            })),
                    );

                // Slim centered Apple TV floating Clear Liquid Glass transport dock (~72px tall!)
                let bottom_bar = view()
                    .w_full()
                    .max_w(px(760.0))
                    .px(px(14.0))
                    .py(px(7.0))
                    .gap(px(4.0))
                    .rounded(px(24.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                text(move || {
                                    let cur = scrub_preview_ms
                                        .get()
                                        .unwrap_or_else(|| store.player_position_ms.get());
                                    format_duration_ms(cur)
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .tabular_nums()
                                .text_color(white()),
                            )
                            .child(view().flex_1().child(scrub_bar(
                                "mobile-ls-scrub",
                                store,
                                scrub_preview_ms,
                                rgba(0xffffff42),
                            )))
                            .child(
                                text(move || format_duration_ms(store.player_duration_ms.get()))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(rgba(0xffffffb8)),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(compact_glass_circle_btn_disabled(
                                        "mobile-ls-prev",
                                        "上一集",
                                        AppIcon::Shared(TvIcon::SkipPrev),
                                        solid,
                                        !has_prev,
                                        move || {
                                            store.step_vod_episode(-1);
                                            store.flash_mobile_player_hud(true);
                                        },
                                    ))
                                    .child(compact_glass_circle_btn(
                                        "mobile-ls-seek-back",
                                        "快退 10 秒",
                                        AppIcon::Shared(TvIcon::Rewind),
                                        solid,
                                        move || {
                                            store.seek_relative(-10_000);
                                            store.flash_mobile_player_hud(true);
                                        },
                                    ))
                                    .child(
                                        button()
                                            .test_id("mobile-ls-toggle")
                                            .accessibility_label("播放或暂停")
                                            .w(px(44.0))
                                            .h(px(44.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(AdaptiveColor::TRANSPARENT)
                                            .active(|s| s.opacity(0.86).scale(0.95))
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.toggle_play_pause();
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(
                                                view()
                                                    .w(px(38.0))
                                                    .h(px(38.0))
                                                    .rounded(px(Radius::PILL))
                                                    .bg(rgb(0x4a9eff))
                                                    .items_center()
                                                    .justify_center()
                                                    .child(dynamic(move || {
                                                        let playing = matches!(
                                                            store.player_state.get(),
                                                            PlayerState::Playing
                                                        );
                                                        app_icon(
                                                            AppIcon::Shared(if playing {
                                                                TvIcon::Pause
                                                            } else {
                                                                TvIcon::Play
                                                            }),
                                                            18.0,
                                                            IconColors::primary_fg(is_dark),
                                                        )
                                                    })),
                                            ),
                                    )
                                    .child(compact_glass_circle_btn(
                                        "mobile-ls-seek-fwd",
                                        "快进 30 秒",
                                        AppIcon::Shared(TvIcon::FastForward),
                                        solid,
                                        move || {
                                            store.seek_relative(30_000);
                                            store.flash_mobile_player_hud(true);
                                        },
                                    ))
                                    .child(compact_glass_circle_btn_disabled(
                                        "mobile-ls-next",
                                        "下一集",
                                        AppIcon::Shared(TvIcon::SkipNext),
                                        solid,
                                        !has_next,
                                        move || {
                                            store.step_vod_episode(1);
                                            store.flash_mobile_player_hud(true);
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        button()
                                            .test_id("mobile-gesture-2x")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(move || {
                                                if store.mobile_long_press_2x.get() {
                                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                                } else if solid {
                                                    AdaptiveColor::rgb(0x262832, 0x262832)
                                                } else {
                                                    AdaptiveColor::new(
                                                        rgba(0xffffff22),
                                                        rgba(0xffffff22),
                                                    )
                                                }
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                let next =
                                                    !store.mobile_long_press_2x.get_untracked();
                                                store.set_mobile_2x(next);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(
                                                text(move || {
                                                    if store.mobile_long_press_2x.get() {
                                                        "2.0× 倍速"
                                                    } else {
                                                        "2.0×"
                                                    }
                                                })
                                                .test_id("mobile-speed-label")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(move || {
                                                    if store.mobile_long_press_2x.get() {
                                                        AdaptiveColor::rgb(0x06111e, 0x06111e)
                                                    } else {
                                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                    }
                                                }),
                                            ),
                                    )
                                    .child(next_source_flag.map(|nf| {
                                        button()
                                            .test_id("mobile-ls-switch-source")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff22)
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.switch_player_source_preserve_episode(
                                                    nf.clone(),
                                                );
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(text("换线").text_xs().text_color(white()))
                                    }))
                                    .child(
                                        button()
                                            .test_id("mobile-ls-rate")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff22)
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                let r = store.player_rate.get_untracked();
                                                let next = if r < 1.25 {
                                                    1.25
                                                } else if r < 1.5 {
                                                    1.5
                                                } else if r < 1.95 {
                                                    2.0
                                                } else {
                                                    1.0
                                                };
                                                store.mobile_long_press_2x.set(false);
                                                store.set_playback_rate(next);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(
                                                text(move || {
                                                    format!("{:.2}×", store.player_rate.get())
                                                })
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(white()),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("mobile-ls-subtitle")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff22)
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                tune_panel_open.set(false);
                                                drawer_tab.set("subtitles");
                                                ep_drawer_open.set(true);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(text("字幕").text_xs().text_color(white())),
                                    )
                                    .child(
                                        button()
                                            .test_id("mobile-ls-danmaku")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(move || {
                                                if store.danmaku_settings.with(|s| s.enabled)
                                                    && !store
                                                        .player_danmaku_comments
                                                        .with(Vec::is_empty)
                                                {
                                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                                } else if solid {
                                                    AdaptiveColor::rgb(0x262832, 0x262832)
                                                } else {
                                                    AdaptiveColor::new(
                                                        rgba(0xffffff22),
                                                        rgba(0xffffff22),
                                                    )
                                                }
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                tune_panel_open.set(false);
                                                drawer_tab.set("danmaku");
                                                ep_drawer_open.set(true);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(
                                                text(move || {
                                                    if store.danmaku_settings.with(|s| s.enabled) {
                                                        "弹幕"
                                                    } else {
                                                        "弹幕·关"
                                                    }
                                                })
                                                .text_xs()
                                                .text_color(white()),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("mobile-ls-episodes")
                                            .h(px(44.0))
                                            .px(px(10.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff22)
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                tune_panel_open.set(false);
                                                drawer_tab.set("episodes");
                                                ep_drawer_open.update(|v| *v = !*v);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(text("选集").text_xs().text_color(white())),
                                    ),
                            ),
                    );

                view()
                    .test_id("mobile-player-hud")
                    .absolute()
                    .inset_0()
                    .pl(px(insets.left.0 + 14.0))
                    .pr(px(insets.right.0 + 14.0))
                    .pt(px(insets.top.0 + 10.0))
                    .pb(px(insets.bottom.0 + 10.0))
                    .justify_between()
                    .items_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(top_row)
                    .child(apply_liquid_glass(
                        bottom_bar,
                        GlassKind::MediaGlass,
                        hud_cfg,
                    ))
            })
        }))
        // Unified Left Vertical-Center Lock / Unlock button (identical coordinates for both states!)
        .child(dynamic(move || {
            let locked = store.mobile_screen_locked.get();
            let visible = if locked {
                unlock_btn_visible.get()
            } else {
                store.mobile_player_hud_visible.get()
            };
            if !visible {
                return None;
            }
            let solid = store.reduce_transparency.get();
            let insets = safe_area();
            Some(
                view()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(insets.left.0 + 16.0))
                    .justify_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(
                        button()
                            .test_id(if locked {
                                "mobile-ls-unlock"
                            } else {
                                "mobile-ls-lock"
                            })
                            .accessibility_label(if locked { "解锁屏幕" } else { "锁定屏幕" })
                            .hit_slop(hit_slop_touch())
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(Radius::PILL))
                            .bg(if locked {
                                rgba(0x4a9effcc)
                            } else if solid {
                                rgb(0x1e2028)
                            } else {
                                rgba(0x101218b8)
                            })
                            .border_1()
                            .border_color(if locked {
                                rgba(0x93c5fdff)
                            } else {
                                rgba(0xffffff2c)
                            })
                            .items_center()
                            .justify_center()
                            .on_press(move || {
                                trigger_haptic(Haptic::Impact(HapticImpact::Light));
                                let locking = !store.mobile_screen_locked.get_untracked();
                                store.toggle_mobile_screen_lock();
                                if locking {
                                    flash_unlock_button(unlock_btn_visible, unlock_btn_nonce);
                                } else {
                                    unlock_btn_visible.set(false);
                                }
                            })
                            .child(app_icon(
                                if locked {
                                    AppIcon::Lock
                                } else {
                                    AppIcon::Unlock
                                },
                                18.0,
                                "#FFFFFF",
                            )),
                    ),
            )
        }))
        // Right Vertical-Center Picture-in-Picture button (only when host supports system PiP — HIG-20!)
        .child(dynamic(move || {
            if !store.supports_system_pip()
                || store.mobile_screen_locked.get()
                || !store.mobile_player_hud_visible.get()
            {
                return None;
            }
            let solid = store.reduce_transparency.get();
            let insets = safe_area();
            Some(
                view()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(insets.right.0 + 16.0))
                    .justify_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(
                        button()
                            .test_id("mobile-ls-pip")
                            .accessibility_label("画中画")
                            .hit_slop(hit_slop_touch())
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(Radius::PILL))
                            .bg(if solid {
                                rgb(0x1e2028)
                            } else {
                                rgba(0x101218b8)
                            })
                            .border_1()
                            .border_color(rgba(0xffffff2c))
                            .items_center()
                            .justify_center()
                            .on_press(move || {
                                trigger_haptic(Haptic::Impact(HapticImpact::Light));
                                store.toggle_pip();
                                store.flash_mobile_player_hud(true);
                            })
                            .child(app_icon(AppIcon::PictureInPicture, 18.0, "#FFFFFF")),
                    ),
            )
        }))
        // Apple HIG Safe-Area Right-Edge Inspector Drawer: 选集 | 字幕 (tracks + style + online search) | 弹幕
        .child(when(ep_drawer_open, move || {
            view()
                .absolute()
                .inset_0()
                .z_index(45)
                .flex_row()
                .justify_end()
                .bg(rgba(0x00000066))
                .on_press(move || ep_drawer_open.set(false))
                .child(dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let is_dark = cfg.is_dark;
                    let insets = safe_area();
                    let w = win_w.get().max(320.0);
                    let drawer_w = (308.0 + insets.right.0).min(w * 0.78).max(264.0);
                    let tab = drawer_tab.get();
                    let rendered_gen = store.player_ui_stream_gen.get();
                let visible_eps = store.visible_player_episodes();
                    let active_flag = store.active_vod_play_target.with(|a| a.as_ref().map(|a| a.play_flag.clone()).unwrap_or_default());
                    let total_eps = store.active_vod_play_target.with(|active| { let d = active.as_ref().map(|a| &a.detail_snapshot);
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
                    let range_count = episode_range_count(total_eps);
                    let range_idx = store.tv_episode_range_idx.get();
                    let reverse = store.tv_episode_reverse.get();
                    let subs = store.player_subtitles.get();
                    let active_sub = store.player_active_subtitle_index.get();

                    let panel = view()
                        .test_id("mobile-ls-ep-drawer")
                        .w(px(drawer_w))
                        .h_full()
                        .pt(px(insets.top.0 + 10.0))
                        .pb(px(insets.bottom.0 + 10.0))
                        .pl(px(14.0))
                        .pr(px(insets.right.0 + 14.0))
                        .gap(px(10.0))
                        .on_press(|| {})
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    view()
                                        .flex_1()
                                        .flex_row()
                                        .gap(px(6.0))
                                        .child(
                                            button()
                                                .flex_1()
                                                .h(px(44.0))
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if tab == "episodes" {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || drawer_tab.set("episodes"))
                                                .child(
                                                    text(format!("选集 ({total_eps})"))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .tabular_nums()
                                                        .text_color(move || {
                                                            if tab == "episodes" {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .flex_1()
                                                .h(px(44.0))
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if tab == "subtitles" {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || drawer_tab.set("subtitles"))
                                                .child(
                                                    text(format!("字幕 ({})", subs.len()))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .tabular_nums()
                                                        .text_color(move || {
                                                            if tab == "subtitles" {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .flex_1()
                                                .h(px(44.0))
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if tab == "danmaku" {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || drawer_tab.set("danmaku"))
                                                .child(
                                                    text("弹幕")
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            if tab == "danmaku" {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    button()
                                        .accessibility_label("关闭抽屉")
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .flex_shrink_0()
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().secondary)
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || ep_drawer_open.set(false))
                                        .child(app_icon(
                                            AppIcon::Close,
                                            15.0,
                                            IconColors::fg(is_dark),
                                        )),
                                ),
                        )
                        .child(if tab == "danmaku" {
                            scroll()
                                .flex_1()
                                .min_h(px(0.0))
                                .child(danmaku_panel_section(store, "mobile-ls", is_dark, true))
                                .into_element()
                        } else if tab == "subtitles" {
                            view()
                                .flex_1()
                                .min_h(px(0.0))
                                .gap(px(8.0))
                                .child(
                                    view()
                                        .flex_row()
                                        .gap(px(6.0))
                                        .child(
                                            button()
                                                .test_id("mobile-ls-subtitle-import")
                                                .flex_1()
                                                .h(px(44.0))
                                                .px_2()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || theme().secondary)
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || {
                                                    ep_drawer_open.set(false);
                                                    store.pick_local_subtitle_file();
                                                })
                                                .child(
                                                    text("+ 导入本地字幕")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .test_id("mobile-ls-external")
                                                .flex_1()
                                                .h(px(44.0))
                                                .px_2()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || theme().secondary)
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || {
                                                    ep_drawer_open.set(false);
                                                    store.open_in_external_player();
                                                })
                                                .child(
                                                    text("外部播放")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        ),
                                )
                                .child(
                                    scroll().flex_1().child(
                                        view()
                                            .gap(px(10.0))
                                            .child(
                                                view()
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().card)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .overflow_hidden()
                                                    .child(
                                                        button()
                                                            .h(px(44.0))
                                                            .px_3()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .bg(move || {
                                                                if active_sub.is_none() {
                                                                    theme().accent
                                                                } else {
                                                                    AdaptiveColor::TRANSPARENT
                                                                }
                                                            })
                                                            .on_press(move || {
                                                                store.select_subtitle_track(None);
                                                            })
                                                            .child(
                                                                text("关闭字幕")
                                                                    .text_sm()
                                                                    .text_color(move || {
                                                                        if active_sub.is_none() {
                                                                            theme()
                                                                                .accent_foreground
                                                                        } else {
                                                                            theme().foreground
                                                                        }
                                                                    }),
                                                            )
                                                            .child(active_sub.is_none().then(
                                                                || {
                                                                    app_icon(
                                                                        AppIcon::Shared(
                                                                            TvIcon::Check,
                                                                        ),
                                                                        15.0,
                                                                        IconColors::primary(
                                                                            is_dark,
                                                                        ),
                                                                    )
                                                                },
                                                            )),
                                                    )
                                                    .children(subs.into_iter().enumerate().map(
                                                        move |(idx, sub)| {
                                                            let selected = active_sub == Some(idx);
                                                            button()
                                                                .h(px(44.0))
                                                                .px_3()
                                                                .border_t_1()
                                                                .border_color(move || {
                                                                    theme().border
                                                                })
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_between()
                                                                .bg(move || {
                                                                    if selected {
                                                                        theme().accent
                                                                    } else {
                                                                        AdaptiveColor::TRANSPARENT
                                                                    }
                                                                })
                                                                .on_press(move || {
                                                                    store.select_subtitle_track(
                                                                        Some(idx),
                                                                    );
                                                                })
                                                                .child(
                                                                    text(sub.name)
                                                                        .flex_1()
                                                                        .min_w(px(0.0))
                                                                        .text_sm()
                                                                        .number_of_lines(1)
                                                                        .text_color(move || {
                                                                            if selected {
                                                                                theme()
                                                                                    .accent_foreground
                                                                            } else {
                                                                                theme().foreground
                                                                            }
                                                                        }),
                                                                )
                                                                .child(selected.then(|| {
                                                                    app_icon(
                                                                        AppIcon::Shared(
                                                                            TvIcon::Check,
                                                                        ),
                                                                        15.0,
                                                                        IconColors::primary(
                                                                            is_dark,
                                                                        ),
                                                                    )
                                                                }))
                                                        },
                                                    )),
                                            )
                                            .child(subtitle_url_row(store, "mobile-ls", true))
                                            .child(subtitle_style_controls(store))
                                            .child(online_subtitle_search_section(
                                                store,
                                                "mobile-ls",
                                                true,
                                            )),
                                    ),
                                )
                                .into_element()
                        } else {
                            let inner_w = (drawer_w - insets.right.0 - 28.0).max(220.0);
                            let pill_w = ((inner_w - 8.0) * 0.5).floor().max(100.0);
                            view()
                                .flex_1()
                                .min_h(px(0.0))
                                .gap(px(8.0))
                                .child((range_count > 1 || total_eps > 1).then(|| {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(scroll().horizontal().flex_1().child(
                                            view().flex_row().gap(px(6.0)).children(
                                                (0..range_count).map(move |r| {
                                                    let lbl =
                                                        episode_range_label(total_eps, r, reverse);
                                                    let active_r = r == range_idx;
                                                    button()
                                                        .min_w(px(44.0))
                                                        .h(px(44.0))
                                                        .px_3()
                                                        .flex_shrink_0()
                                                        .rounded(px(Radius::PILL))
                                                        .bg(move || {
                                                            if active_r {
                                                                theme().accent
                                                            } else {
                                                                theme().card
                                                            }
                                                        })
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            store.tv_episode_range_idx.set(r);
                                                        })
                                                        .child(
                                                            text(lbl)
                                                                .text_xs()
                                                                .tabular_nums()
                                                                .text_color(move || {
                                                                    if active_r {
                                                                        theme().accent_foreground
                                                                    } else {
                                                                        theme().muted_foreground
                                                                    }
                                                                }),
                                                        )
                                                }),
                                            ),
                                        ))
                                        .child(
                                            button()
                                                .min_w(px(44.0))
                                                .h(px(44.0))
                                                .px_3()
                                                .flex_shrink_0()
                                                .rounded(px(Radius::PILL))
                                                .bg(move || theme().secondary)
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || {
                                                    store.tv_episode_reverse.update(|v| *v = !*v);
                                                    store.tv_episode_range_idx.set(0);
                                                })
                                                .child(
                                                    text(if reverse { "倒序" } else { "正序" })
                                                        .text_xs()
                                                        .text_color(move || theme().foreground),
                                                ),
                                        )
                                }))
                                .child(scroll().flex_1().child(view().gap(px(10.0))
                                    .child(skip_marker_card(store, "mobile-ls", true))
                                    .child(view().flex_row().flex_wrap().gap(px(8.0)).children(
                                        visible_eps.into_iter().map(move |(real_idx, ep)| {
                                            let f = active_flag.clone();
                                            let is_active =
                                                store.active_vod_play_target.with(|a| a.as_ref().map_or(0, |a| a.episode_index)) == real_idx;
                                            episode_pill_sized(
                                                ep,
                                                real_idx,
                                                format!("mobile-ls-ep-{real_idx}"),
                                                is_active,
                                                Some(pill_w),
                                                is_dark,
                                                move |idx, _| {
                                                    ep_drawer_open.set(false);
                                                    store.play_active_vod_episode(rendered_gen, f.clone(), idx);
                                                },
                                            )
                                        }),
                                    )),
                                ))
                                .into_element()
                        });
                    apply_liquid_glass(panel, GlassKind::Sidebar, cfg)
                }))
        }))
}

fn compact_glass_circle_btn(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    solid: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    compact_glass_circle_btn_disabled(tid, a11y, icon, solid, false, on_press)
}

/// HIG-77: Independent 44×44pt container with visual 34×34pt pill inside and ZERO overlapping hit_slop.
fn compact_glass_circle_btn_disabled(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    solid: bool,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .accessibility_label(a11y)
        .disabled(disabled)
        .w(px(44.0))
        .h(px(44.0))
        .flex_shrink_0()
        .rounded(px(Radius::PILL))
        .bg(AdaptiveColor::TRANSPARENT)
        .opacity(if disabled { 0.35 } else { 1.0 })
        .transition_all()
        .duration(Motion::dur(Motion::DUR_FAST))
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .active(|s| s.opacity(0.84).scale(0.92))
        .items_center()
        .justify_center()
        .on_press(move || {
            trigger_haptic(Haptic::Impact(HapticImpact::Light));
            on_press();
        })
        .child(
            view()
                .w(px(34.0))
                .h(px(34.0))
                .rounded(px(Radius::PILL))
                .bg(if solid {
                    rgb(0x262832)
                } else {
                    rgba(0xffffff14)
                })
                .items_center()
                .justify_center()
                .child(app_icon(icon, 16.0, "#FFFFFF")),
        )
}

/// HIG-77: Independent 44×44pt container for tune +/- controls with ZERO overlapping hit_slop.
fn compact_stage_btn(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    solid: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .accessibility_label(a11y)
        .w(px(44.0))
        .h(px(44.0))
        .flex_shrink_0()
        .rounded(px(Radius::PILL))
        .bg(AdaptiveColor::TRANSPARENT)
        .transition_all()
        .duration(Motion::dur(Motion::DUR_FAST))
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .active(|s| s.opacity(0.84).scale(0.92))
        .items_center()
        .justify_center()
        .on_press(move || {
            trigger_haptic(Haptic::Impact(HapticImpact::Light));
            on_press();
        })
        .child(
            view()
                .w(px(34.0))
                .h(px(34.0))
                .rounded(px(Radius::PILL))
                .bg(if solid {
                    rgb(0x262832)
                } else {
                    rgba(0xffffff1f)
                })
                .border_1()
                .border_color(if solid {
                    rgb(0x3a3d4c)
                } else {
                    rgba(0xffffff26)
                })
                .items_center()
                .justify_center()
                .child(app_icon(icon, 15.0, "#FFFFFF")),
        )
}

fn stage_icon_btn(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    solid: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    stage_icon_btn_disabled(tid, a11y, icon, solid, false, on_press)
}

fn stage_icon_btn_disabled(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    solid: bool,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .accessibility_label(a11y)
        .disabled(disabled)
        .w(px(44.0))
        .h(px(44.0))
        .rounded(px(Radius::PILL))
        .bg(if solid {
            rgb(0x16171d)
        } else {
            rgba(0x09090ba8)
        })
        .border_1()
        .border_color(if solid {
            rgb(0x3a3d4c)
        } else {
            rgba(0xffffff26)
        })
        .opacity(if disabled { 0.35 } else { 1.0 })
        .items_center()
        .justify_center()
        .on_press(on_press)
        .child(app_icon(icon, 18.0, "#FFFFFF"))
}

fn portrait_icon_btn(
    tid: &str,
    a11y: &'static str,
    icon: AppIcon,
    is_dark: bool,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .accessibility_label(a11y)
        .disabled(disabled)
        .w(px(44.0))
        .h(px(44.0))
        .rounded(px(Radius::PILL))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .items_center()
        .justify_center()
        .opacity(if disabled { 0.35 } else { 1.0 })
        .on_press(on_press)
        .child(app_icon(
            icon,
            20.0,
            if disabled {
                IconColors::muted(is_dark)
            } else {
                IconColors::fg(is_dark)
            },
        ))
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn second_down_drag_hold_cancel_and_inactive_cancel_single_tap() {
        assert!(super::can_dispatch_tap(1, 1, false, true));
        assert!(!super::can_dispatch_tap(1, 2, true, true));
        assert!(!super::can_dispatch_tap(1, 2, false, true));
        assert!(!super::can_dispatch_tap(2, 2, true, true));
        assert!(!super::can_dispatch_tap(2, 2, false, false));
    }

    #[test]
    fn double_tap_boundaries_are_in_the_middle_zone() {
        for (x, expected) in [
            (0., -10),
            (29.99, -10),
            (30., 0),
            (70., 0),
            (70.01, 10),
            (100., 10),
        ] {
            assert_eq!(mobile_double_tap_zone(x, 100.), expected);
        }
        assert_eq!(mobile_double_tap_zone(0., 0.), 0);
        assert_eq!(mobile_double_tap_zone(f32::NAN, 390.), 0);
    }

    #[test]
    fn boost_scales_from_the_current_rate() {
        for rate in [0.75, 1.0, 1.5, 1.949] {
            assert_eq!(mobile_hold_boost_rate(rate), 2.0);
        }
        for rate in [1.95, 2.0, 2.5] {
            assert_eq!(mobile_hold_boost_rate(rate), 3.0);
        }
    }
}
