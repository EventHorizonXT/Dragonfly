//! Authentic FongMi TV Fullscreen VOD Player with Auto-Hiding OSD.
//!
//! - HIG-15: Video stage stays full-bleed edge-to-edge; top/bottom OSD chrome uses 5% overscan-safe insets.
//! - HIG-32: Separates transient auto-clearing `player_notice` from persistent `player_error_message`
//!   with focusable Retry & Back buttons.
//! - HIG-70: 10-foot legible typography (>=15px hints/badges).
//! - HIG-74: 8-item vector OSD adding in-app Subtitle cycling (`字幕`) and Danmaku toggle (`弹幕`)
//!   plus live subtitle cue overlay lifted cleanly above the OSD.

use core_player::PlayerState;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::components::{compose_paginated_subtitles, danmaku_stage_overlay, native_video_surface};
use crate::design::Radius;
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvPlayerOsdAction, TvZone, tv_focus_ref, tv_player_osd_actions};
use super::tv_safe_insets;

pub fn tv_player_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let (pad_x, pad_y) = tv_safe_insets(store);
    let stage_w = signal(0.0f32);
    let stage_h = signal(0.0f32);
    // R4-HIG-06 + R5-HIG-08: Measure ACTUAL stage, top bar, full OSD, AND mini status bar heights
    // via `on_layout` (accepting ALL positive dimensions including <= 120px!) so shrinking windows
    // NEVER reuse stale tall dimensions and overlays hide cleanly before first measurement or when
    // real open headroom is insufficient!
    let top_bar_h = signal(0.0f32);
    let osd_h = signal(0.0f32);
    let mini_bar_h = signal(0.0f32);

    view()
        .test_id("tv-player-stage")
        .relative()
        .flex_1()
        .bg(rgb(0x04060a))
        .justify_between()
        .on_layout(move |bounds: &Bounds<Points>| {
            let (nw, nh) = apply_tv_stage_measurement(
                stage_w.get_untracked(),
                stage_h.get_untracked(),
                bounds.size.width.0,
                bounds.size.height.0,
            );
            stage_w.set(nw);
            stage_h.set(nh);
        })
        // Edge-to-edge full-bleed video surface
        .child(native_video_surface(store))
        // HIG-74 + R4-HIG-06 + R5-HIG-08: Real TV Danmaku overlay kept strictly above measured subtitle top & bottom bar;
        // hides cleanly when stage is not yet measured or headroom is smaller than 1 lane!
        .child(dynamic(move || {
            let sw = stage_w.get();
            let sh = stage_h.get();
            if sw <= 0.0 || sh <= 0.0 {
                return None;
            }
            let osd_open = store.tv_player_osd_visible.get();
            let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
            let has_notice = !store.player_notice.with(String::is_empty);
            let top_open = osd_open || matches!(store.player_state.get(), PlayerState::Paused);
            let bottom_kind = if osd_open {
                TvBottomBarKind::FullOsd
            } else if !is_playing || has_notice {
                TvBottomBarKind::Mini
            } else {
                TvBottomBarKind::Hidden
            };
            let meas_top = if top_open { top_bar_h.get() } else { 0.0 };
            let meas_bottom = match bottom_kind {
                TvBottomBarKind::FullOsd => osd_h.get(),
                TvBottomBarKind::Mini => mini_bar_h.get(),
                TvBottomBarKind::Hidden => 0.0,
            };
            let cues = store.active_subtitle_cues();
            let eff_top = effective_tv_top_bar_height(sh, pad_y, top_open, meas_top);
            let top_pad = eff_top + 6.0;
            let bottom_ceiling = if let Some(lay) = compute_tv_subtitle_layout_cues(
                &cues,
                sw,
                sh,
                pad_x,
                pad_y,
                top_open,
                meas_top,
                bottom_kind,
                meas_bottom,
            ) {
                lay.bottom_offset + lay.box_h + 8.0
            } else {
                effective_tv_bottom_bar_height(sh, pad_y, bottom_kind, meas_bottom) + 10.0
            };
            // Convert bottom_ceiling into `danmaku_stage_overlay`'s expected `stage_h` (which subtracts 58px)
            // WITHOUT clamping up above real headroom!
            let usable_h = sh - bottom_ceiling + 58.0;
            danmaku_stage_overlay(store, sw, usable_h, top_pad).map(|layer| {
                view()
                    .test_id("tv-player-danmaku-overlay")
                    .absolute()
                    .inset_0()
                    .z_index(12)
                    .pointer_events(PointerEvents::None)
                    .child(layer)
            })
        }))
        // Live subtitle overlay lifted strictly above measured full OSD / mini bar and below measured top bar (R4-HIG-06 + R5-HIG-07 + R5-HIG-08)
        .child(dynamic(move || {
            let cues = store.active_subtitle_cues();
            if cues.is_empty() {
                return None;
            }
            let sw = stage_w.get();
            let sh = stage_h.get();
            if sw <= 0.0 || sh <= 0.0 {
                return None;
            }
            let osd_open = store.tv_player_osd_visible.get();
            let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
            let has_notice = !store.player_notice.with(String::is_empty);
            let top_open = osd_open || matches!(store.player_state.get(), PlayerState::Paused);
            let bottom_kind = if osd_open {
                TvBottomBarKind::FullOsd
            } else if !is_playing || has_notice {
                TvBottomBarKind::Mini
            } else {
                TvBottomBarKind::Hidden
            };
            let meas_top = if top_open { top_bar_h.get() } else { 0.0 };
            let meas_bottom = match bottom_kind {
                TvBottomBarKind::FullOsd => osd_h.get(),
                TvBottomBarKind::Mini => mini_bar_h.get(),
                TvBottomBarKind::Hidden => 0.0,
            };
            let lay = compute_tv_subtitle_layout_cues(
                &cues,
                sw,
                sh,
                pad_x,
                pad_y,
                top_open,
                meas_top,
                bottom_kind,
                meas_bottom,
            )?;
            let pad_v = if sh < 320.0 { 4.0 } else { 8.0 };
            Some(
                view()
                    .test_id("tv-player-subtitle-overlay")
                    .absolute()
                    .left(px(pad_x))
                    .right(px(pad_x))
                    .bottom(px(lay.bottom_offset))
                    .z_index(15)
                    .items_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(
                        view()
                            .px(px(16.0))
                            .py(px(pad_v))
                            .max_h(px(lay.box_h))
                            .overflow_hidden()
                            .rounded(px(8.0))
                            .bg(rgba(0x000000b8))
                            .child(
                                text(lay.rendered_text)
                                    .text_size(px(lay.font_px))
                                    .number_of_lines(lay.max_lines)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff)),
                            ),
                    ),
            )
        }))
        // Top Bar (shown whenever OSD is visible OR playback is paused)
        .child(when(
            move || {
                store.tv_player_osd_visible.get()
                    || matches!(store.player_state.get(), PlayerState::Paused)
            },
            move || {
                let compact_bar = stage_h.get() < 360.0;
                view()
                    .test_id("tv-player-top-bar")
                    .px(px(pad_x))
                    .pt(px(pad_y))
                    .pb(px(if compact_bar { 8.0 } else { 18.0 }))
                    .bg(rgba(0x090c14d9))
                    .border_b_1()
                    .border_color(rgb(0x1c2333))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .on_layout(move |b: &Bounds<Points>| {
                        if b.size.height.0 > 1.0 {
                            top_bar_h.set(b.size.height.0);
                        }
                    })
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(14.0))
                            .child(
                                text(move || store.player_title.get())
                                    .text_size(px(24.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff)),
                            )
                            .child(
                                view()
                                    .px_3()
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x192030))
                                    .child(
                                        text(move || store.player_subtitle.get())
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x7cc0ff)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(18.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(tv_icon(TvIcon::Volume, 18.0, "#98A4BC"))
                                    .child(
                                        text(move || format!("{}%", store.player_volume.get()))
                                            .text_size(px(15.0))
                                            .tabular_nums()
                                            .text_color(rgb(0xcbd5e1)),
                                    ),
                            )
                            .child(
                                view()
                                    .px_3()
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x192030))
                                    .child(
                                        text(move || format!("{:.2}x", store.player_rate.get()))
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .tabular_nums()
                                            .text_color(rgb(0x38bdf8)),
                                    ),
                            )
                            .child(
                                text(move || store.tv_clock_text.get())
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(rgb(0xe2e8f0)),
                            ),
                    )
            },
        ))
        // Center Cinema Stage: Persistent Error Card vs Pause Indicator vs Ephemeral Notice Pill (HIG-32)
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(dynamic(move || {
                    if let Some(err_msg) = store.player_error_message.get() {
                        let retry_focused = move || focus.is(TvZone::PlayerError, 0);
                        let back_focused = move || focus.is(TvZone::PlayerError, 1);
                        let r_retry = tv_focus_ref(retry_focused);
                        let r_back = tv_focus_ref(back_focused);
                        return view()
                            .test_id("tv-player-error-card")
                            .max_w(px(560.0))
                            .p(px(26.0))
                            .rounded(px(18.0))
                            .bg(rgba(0x131722f2))
                            .border_1()
                            .border_color(rgb(0x7f1d1d))
                            .items_center()
                            .gap(px(16.0))
                            .child(
                                text(err_msg)
                                    .text_size(px(17.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xfca5a5)),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(14.0))
                                    .child(
                                        view()
                                            .test_id("tv-player-error-retry")
                                            .element_ref(&r_retry)
                                            .px(px(22.0))
                                            .py(px(12.0))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(rgb(0x4a9eff))
                                            .border_2()
                                            .border_color(move || {
                                                if retry_focused() {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                } else {
                                                    AdaptiveColor::TRANSPARENT
                                                }
                                            })
                                            .on_press(move || {
                                                focus.player_err_idx.set(0);
                                                focus.activate(store);
                                            })
                                            .child(
                                                text("重试播放")
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(0x06111e)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .test_id("tv-player-error-back")
                                            .element_ref(&r_back)
                                            .px(px(22.0))
                                            .py(px(12.0))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(rgb(0x1b2234))
                                            .border_2()
                                            .border_color(move || {
                                                if back_focused() {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                } else {
                                                    AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                                }
                                            })
                                            .on_press(move || {
                                                focus.player_err_idx.set(1);
                                                focus.activate(store);
                                            })
                                            .child(
                                                text("返回详情")
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xf1f5f9)),
                                            ),
                                    ),
                            )
                            .into_element();
                    }

                    let state = store.player_state.get();
                    let notice = store.player_notice.get();
                    let is_paused = matches!(state, PlayerState::Paused);
                    let pos = format_duration_ms(store.player_position_ms.get());
                    let dur = format_duration_ms(store.player_duration_ms.get());

                    view()
                        .items_center()
                        .gap(px(14.0))
                        .child(if is_paused {
                            view()
                                .w(px(76.0))
                                .h(px(76.0))
                                .rounded(px(99.0))
                                .bg(rgba(0x121826e6))
                                .border_2()
                                .border_color(rgb(0x4a9eff))
                                .items_center()
                                .justify_center()
                                .child(tv_icon(TvIcon::Pause, 32.0, "#7CC0FF"))
                                .into_element()
                        } else {
                            view().into_element()
                        })
                        .child(if !notice.is_empty() {
                            view()
                                .px(px(18.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .bg(rgba(0x111622d9))
                                .border_1()
                                .border_color(rgb(0x232c40))
                                .child(
                                    text(format!("{notice}  ·  {pos} / {dur}"))
                                        .test_id("tv-player-hud-notice")
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(rgb(0xf1f5f9)),
                                )
                                .into_element()
                        } else {
                            view().into_element()
                        })
                        .into_element()
                })),
        )
        // Auto-Hiding Bottom FongMi OSD Control Bar (pure distraction-free cinema when Playing + no notice)
        .child(dynamic(move || {
            if store.player_error_message.with(Option::is_some) {
                return view().into_element();
            }
            if !store.tv_player_osd_visible.get() {
                let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
                let has_notice = !store.player_notice.with(String::is_empty);
                if is_playing && !has_notice {
                    return view().into_element();
                }
                let compact_mini = stage_w.get() < 680.0;
                return view()
                    .test_id("tv-player-mini-bar")
                    .px(px(pad_x))
                    .pb(px(pad_y))
                    .pt(px(if compact_mini { 6.0 } else { 12.0 }))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(8.0))
                    .on_layout(move |b: &Bounds<Points>| {
                        if b.size.height.0 > 1.0 {
                            mini_bar_h.set(b.size.height.0);
                        }
                    })
                    .child(
                        text(move || {
                            format!(
                                "{} / {}",
                                format_duration_ms(store.player_position_ms.get()),
                                format_duration_ms(store.player_duration_ms.get())
                            )
                        })
                        .test_id("tv-player-mini-time")
                        .text_size(px(16.0))
                        .tabular_nums()
                        .number_of_lines(1)
                        .text_color(rgb(0xcbd5e1)),
                    )
                    .child((!compact_mini).then(|| {
                        text("←/→ 快退快进  ·  OK 播放/暂停  ·  ↓ 展开控制栏  ·  返回退出")
                            .text_size(px(15.0))
                            .number_of_lines(1)
                            .text_color(rgb(0x98a4bc))
                    }))
                    .into_element();
            }

            let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
            let rate_str = format!("{:.2}x", store.player_rate.get());
            let sub_label = match store.player_active_subtitle_index.get() {
                Some(i) => format!("字幕 #{}", i + 1),
                None => "字幕 关".to_string(),
            };
            let dm_label = if store.danmaku_settings.with(|s| s.enabled) {
                "弹幕 开"
            } else {
                "弹幕 关"
            };
            // Track danmaku source availability reactively so Danmaku button hides when unavailable (HIG-74)
            let _dm_src_len = store.player_danmaku_sources.with(Vec::len);
            let _dm_cmt_len = store.player_danmaku_comments.with(Vec::len);
            let actions = tv_player_osd_actions(store);
            let compact_osd = stage_h.get() < 360.0;

            view()
                .test_id("tv-player-osd")
                .px(px(pad_x))
                .pt(px(if compact_osd { 10.0 } else { 20.0 }))
                .pb(px(pad_y))
                .gap(px(if compact_osd { 8.0 } else { 16.0 }))
                .bg(rgba(0x0c101aeb))
                .border_t_1()
                .border_color(rgb(0x222a3d))
                .on_layout(move |b: &Bounds<Points>| {
                    if b.size.height.0 > 1.0 {
                        osd_h.set(b.size.height.0);
                    }
                })
                // Progress Timeline
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            text(move || format_duration_ms(store.player_position_ms.get()))
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .tabular_nums()
                                .text_color(rgb(0x7cc0ff)),
                        )
                        .child(
                            view()
                                .flex_1()
                                .h(px(7.0))
                                .rounded(px(Radius::PILL))
                                .bg(rgb(0x232b3e))
                                .overflow_hidden()
                                .child(
                                    view()
                                        .h_full()
                                        .rounded(px(Radius::PILL))
                                        .bg(rgb(0x4a9eff))
                                        .w(move || {
                                            let dur = store.player_duration_ms.get();
                                            let pos = store.player_position_ms.get();
                                            relative(if dur > 0 {
                                                (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                            } else {
                                                0.0
                                            })
                                        }),
                                ),
                        )
                        .child(
                            text(move || format_duration_ms(store.player_duration_ms.get()))
                                .text_size(px(15.0))
                                .tabular_nums()
                                .text_color(rgb(0x98a4bc)),
                        ),
                )
                // Vector-Icon FongMi Control Actions (HIG-74 + R3-HIG-08: stable action identity)
                .child(
                    view()
                        .flex_row()
                        .gap(px(10.0))
                        .children(actions.into_iter().map(move |act| {
                            let is_focused = move || focus.is_player_osd_action(act);
                            let el_ref = tv_focus_ref(is_focused);
                            let (tid, icon, label): (&'static str, TvIcon, String) = match act {
                                TvPlayerOsdAction::TogglePlay => (
                                    "tv-player-toggle",
                                    if is_playing {
                                        TvIcon::Pause
                                    } else {
                                        TvIcon::Play
                                    },
                                    if is_playing { "暂停" } else { "播放" }.to_string(),
                                ),
                                TvPlayerOsdAction::PrevEp => {
                                    ("tv-player-prev-ep", TvIcon::SkipPrev, "上一集".to_string())
                                }
                                TvPlayerOsdAction::NextEp => {
                                    ("tv-player-next-ep", TvIcon::SkipNext, "下一集".to_string())
                                }
                                TvPlayerOsdAction::SwitchSource => (
                                    "tv-player-source",
                                    TvIcon::SwitchSource,
                                    "切换线路".to_string(),
                                ),
                                TvPlayerOsdAction::Rate => (
                                    "tv-player-rate",
                                    TvIcon::Sliders,
                                    format!("倍速 {rate_str}"),
                                ),
                                TvPlayerOsdAction::Subtitle => {
                                    ("tv-player-subtitle", TvIcon::Sparkles, sub_label.clone())
                                }
                                TvPlayerOsdAction::Danmaku => {
                                    ("tv-player-danmaku", TvIcon::Menu, dm_label.to_string())
                                }
                                TvPlayerOsdAction::Exit => {
                                    ("tv-player-exit", TvIcon::Back, "返回详情".to_string())
                                }
                            };
                            osd_action_btn(tid, &el_ref, is_focused, icon, &label, move || {
                                focus.activate_player_osd_action(store, act)
                            })
                        })),
                )
                .into_element()
        }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TvBottomBarKind {
    Hidden,
    Mini,
    FullOsd,
}

#[derive(Debug, Clone)]
struct TvSubtitleLayout {
    bottom_offset: f32,
    box_h: f32,
    font_px: f32,
    max_lines: u32,
    rendered_text: String,
}

fn effective_tv_top_bar_height(sh: f32, pad_y: f32, top_open: bool, measured_top_h: f32) -> f32 {
    if !top_open {
        return pad_y + 8.0;
    }
    let floor = if sh < 360.0 {
        pad_y + 42.0
    } else {
        pad_y + 62.0
    };
    measured_top_h.max(floor)
}

fn effective_tv_bottom_bar_height(
    sh: f32,
    pad_y: f32,
    kind: TvBottomBarKind,
    measured_h: f32,
) -> f32 {
    match kind {
        TvBottomBarKind::Hidden => pad_y + 12.0,
        // R5-HIG-08: Account for actual measured mini-bar height (time + padding + any wrapped hint)
        TvBottomBarKind::Mini => measured_h.max(pad_y + 34.0),
        // Includes top padding + timeline + gap + 52px button row + bottom overscan safe inset
        TvBottomBarKind::FullOsd => {
            let floor = if sh < 360.0 {
                pad_y + 92.0
            } else {
                pad_y + 114.0
            };
            measured_h.max(floor)
        }
    }
}

/// R4-HIG-06 + R5-HIG-07 + R5-HIG-08: Shared TV subtitle geometry calculator allocating strictly
/// inside the unoccupied band `[effective_top_h + 6, sh - effective_bottom_h - 6]` with ZERO
/// hard minimum floor that could overflow short viewports! Returns `None` if real remaining height
/// cannot fit even a single 11px subtitle line cleanly without touching top/bottom chrome.
#[allow(clippy::too_many_arguments)]
fn compute_tv_subtitle_layout_cues(
    cues: &[core_player::ActiveSubtitleCue],
    sw: f32,
    sh: f32,
    pad_x: f32,
    pad_y: f32,
    top_open: bool,
    measured_top_h: f32,
    bottom_kind: TvBottomBarKind,
    measured_bottom_h: f32,
) -> Option<TvSubtitleLayout> {
    if cues.is_empty() {
        return None;
    }
    let base_font = if sh < 320.0 { 15.0 } else { 22.0 };
    let pad_v = if sh < 320.0 { 4.0 } else { 8.0 };
    let eff_top = effective_tv_top_bar_height(sh, pad_y, top_open, measured_top_h);
    let eff_bottom = effective_tv_bottom_bar_height(sh, pad_y, bottom_kind, measured_bottom_h);
    let bottom_offset = eff_bottom + 6.0;
    let raw_band_h = sh - eff_top - bottom_offset - 6.0;
    let min_one_line_h = (11.0_f32 * 1.42_f32 + pad_v * 2.0_f32 + 4.0_f32).ceil();
    if raw_band_h < min_one_line_h {
        return None;
    }
    let usable_band_h = raw_band_h;
    let avail_w = (sw - pad_x * 2.0 - 36.0).max(80.0);
    let est_lines = |fpx: f32| -> f32 {
        cues.iter()
            .flat_map(|c| c.text.lines())
            .map(|seg| {
                let w: f32 = seg
                    .chars()
                    .map(|c| if c.is_ascii() { 0.62 } else { 1.05 })
                    .sum::<f32>()
                    * fpx;
                (w / avail_w).ceil().max(1.0)
            })
            .sum::<f32>()
            .max(1.0)
    };
    let mut font_px = base_font;
    let raw_lines = est_lines(font_px);
    if raw_lines * font_px * 1.42 + pad_v * 2.0 + 4.0 > usable_band_h {
        let budget = (usable_band_h - pad_v * 2.0 - 4.0).max(11.0 * 1.42);
        font_px = (budget / (raw_lines * 1.42)).floor().clamp(11.0, base_font);
    }
    let max_lines =
        (((usable_band_h - pad_v * 2.0 - 4.0) / (font_px * 1.42)).floor() as u32).max(1);
    let (rendered_text, paged_lines) =
        compose_paginated_subtitles(cues, max_lines as usize, avail_w, font_px);
    let box_h = (font_px * 1.42 * (paged_lines.max(1) as f32) + pad_v * 2.0 + 4.0)
        .ceil()
        .min(usable_band_h);
    Some(TvSubtitleLayout {
        bottom_offset,
        box_h,
        font_px,
        max_lines,
        rendered_text,
    })
}

fn osd_action_btn<T: Fn() -> bool + Copy + 'static, U: Fn() + 'static>(
    tid: &'static str,
    el_ref: &ElementRef,
    is_focused: T,
    icon: TvIcon,
    label: &str,
    on_press: U,
) -> impl IntoElement + use<T, U> {
    let label = label.to_string();
    view()
        .test_id(tid)
        .element_ref(el_ref)
        .flex_1()
        .min_w(px(0.0))
        .h(px(52.0))
        .px(px(6.0))
        .rounded(px(12.0))
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .cursor_pointer()
        .bg(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xffffff, 0xffffff)
            } else {
                AdaptiveColor::rgb(0x161c2a, 0x161c2a)
            }
        })
        .border_2()
        .border_color(move || {
            if is_focused() {
                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
            } else {
                AdaptiveColor::rgb(0x263047, 0x263047)
            }
        })
        .on_press(on_press)
        .child(dynamic(move || {
            tv_icon(icon, 17.0, if is_focused() { "#0B0E14" } else { "#F1F5F9" })
        }))
        .child(
            text(label)
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .number_of_lines(1)
                .text_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                    } else {
                        AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                    }
                }),
        )
}

/// R5-HIG-08: Accepts ALL positive measured stage dimensions (including `<= 120.0`) so shrinking
/// a TV stage never retains stale larger bounds.
pub(crate) fn apply_tv_stage_measurement(
    cur_w: f32,
    cur_h: f32,
    meas_w: f32,
    meas_h: f32,
) -> (f32, f32) {
    let nw = if meas_w.is_finite() && meas_w > 0.0 {
        meas_w
    } else {
        cur_w
    };
    let nh = if meas_h.is_finite() && meas_h > 0.0 {
        meas_h
    } else {
        cur_h
    };
    (nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r4_hig_06_and_r5_hig_08_tv_subtitle_respects_osd_mini_bar_and_short_stage_bounds() {
        let eight_lines = (1..=8)
            .map(|i| format!("第{i}句电视字幕"))
            .collect::<Vec<_>>()
            .join("\n");
        let sh = 280.0;
        let measured_osd = 109.0;
        let measured_top = 56.0;
        let start_cues = vec![core_player::ActiveSubtitleCue {
            text: eight_lines.clone(),
            start_ms: 0,
            duration_ms: 10_000,
            progress: 0.05,
        }];
        let lay_start = compute_tv_subtitle_layout_cues(
            &start_cues,
            400.0,
            sh,
            20.0,
            14.0,
            true,
            measured_top,
            TvBottomBarKind::FullOsd,
            measured_osd,
        )
        .unwrap();
        assert!(
            lay_start.bottom_offset >= measured_osd + 6.0,
            "subtitle bottom {} overlapped OSD {}",
            lay_start.bottom_offset,
            measured_osd
        );
        let top_y = sh - lay_start.bottom_offset - lay_start.box_h;
        assert!(
            top_y >= measured_top,
            "subtitle top {top_y} overlapped top bar {measured_top}"
        );

        let end_cues = vec![core_player::ActiveSubtitleCue {
            text: eight_lines,
            start_ms: 0,
            duration_ms: 10_000,
            progress: 0.95,
        }];
        let lay_end = compute_tv_subtitle_layout_cues(
            &end_cues,
            400.0,
            sh,
            20.0,
            14.0,
            true,
            measured_top,
            TvBottomBarKind::FullOsd,
            measured_osd,
        )
        .unwrap();
        assert!(lay_end.rendered_text.contains("第8句电视字幕"));

        // R5-HIG-08: Paused / notice mini-bar height (e.g. 52px) is honored strictly above mini bar!
        let measured_mini = 52.0;
        let lay_mini = compute_tv_subtitle_layout_cues(
            &start_cues,
            400.0,
            sh,
            20.0,
            14.0,
            true,
            measured_top,
            TvBottomBarKind::Mini,
            measured_mini,
        )
        .unwrap();
        assert!(lay_mini.bottom_offset >= measured_mini + 6.0);
        assert!(sh - lay_mini.bottom_offset - lay_mini.box_h >= measured_top);

        // R5-HIG-08: Ultra-short stage with insufficient vertical gap returns None instead of overflowing 24px!
        let too_short = compute_tv_subtitle_layout_cues(
            &start_cues,
            400.0,
            140.0,
            20.0,
            14.0,
            true,
            56.0,
            TvBottomBarKind::FullOsd,
            80.0,
        );
        assert!(too_short.is_none());

        // R5-HIG-08 (Round 6): Shrinking continuously across 600 -> 121 -> 120 -> 119 updates real
        // stage height (never keeping stale 600!) and hides subtitles cleanly once headroom vanishes!
        let (mut cw, mut ch) = (400.0, 600.0);
        for next_h in [121.0_f32, 120.0_f32, 119.0_f32] {
            (cw, ch) = apply_tv_stage_measurement(cw, ch, 400.0, next_h);
            assert_eq!(
                ch, next_h,
                "stage measurement must accept positive height {next_h}"
            );
            assert!(
                compute_tv_subtitle_layout_cues(
                    &start_cues,
                    cw,
                    ch,
                    20.0,
                    14.0,
                    true,
                    56.0,
                    TvBottomBarKind::Mini,
                    52.0,
                )
                .is_none(),
                "short stage {next_h} must hide subtitles instead of overlapping bars"
            );
        }
    }
}
