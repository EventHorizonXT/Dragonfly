//! Mobile VOD Player (spec §3.4):
//! - Portrait (`mobile-player-portrait`): 16:9 black stage with touch gestures (horizontal seek,
//!   left vertical brightness, right vertical volume, 450ms hold temporary 2.0×), auto-hiding HUD
//!   (`mobile-player-hud`), scrubbable progress bar, 5-button transport, rate/2× toggle,
//!   source switch (`switch_player_source_preserve_episode`), 20-ep ranges & episode grid.
//! - Landscape (`mobile-player-landscape`): adapts cleanly to BOTH true `844×390` landscape
//!   AND narrow `390×844` immersive fullscreen! Features dimmed brightness overlay,
//!   gesture-equivalent controls, episode subtitle, prev/next, source switcher, playback rate,
//!   episode drawer, PiP, Cast, and auto-hiding HUD (`mobile-player-hud`).

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{episode_range_label, friendly_line_name, media_art_frame};
use crate::components::native_video_surface;
use crate::design::{GlassConfig, GlassKind, Radius, apply_liquid_glass};
use crate::layouts::tv::focus::{episode_range_count, visible_detail_episodes};
use crate::state::{AppStore, format_duration_ms};

#[derive(Clone, Copy, PartialEq, Eq)]
enum GestureMode {
    None,
    Seek,
    Brightness,
    Volume,
    Hold2x,
}

pub fn mobile_player_view(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.mobile_landscape.get() {
            landscape_player(store).into_element()
        } else {
            portrait_player(store).into_element()
        }
    })
}

/// Attaches horizontal-seek / left-brightness / right-volume / 450ms hold-2x touch responder
/// to a video stage surface.
fn attach_stage_gestures(
    stage: View,
    store: AppStore,
    stage_w_sig: Signal<f32>,
    scrub_preview_ms: Signal<Option<u64>>,
    gesture_hint: Signal<Option<String>>,
) -> View {
    let mode = signal(GestureMode::None);
    let start_x = signal(0.0f32);
    let start_y = signal(0.0f32);
    let start_pos_ms = signal(0u64);
    let start_bright = signal(80i32);
    let start_vol = signal(80i32);
    let hold_nonce = signal(0u64);

    let finish_gesture = move |commit_seek: bool| {
        hold_nonce.update(|n| *n = n.wrapping_add(1));
        let m = mode.get_untracked();
        mode.set(GestureMode::None);
        store.mobile_hud_interacting.set(false);
        gesture_hint.set(None);
        let preview = scrub_preview_ms.get_untracked();
        scrub_preview_ms.set(None);
        match m {
            GestureMode::Seek => {
                if commit_seek && let Some(target_ms) = preview {
                    let cur = store.player_position_ms.get_untracked();
                    let delta = target_ms as i64 - cur as i64;
                    if delta != 0 {
                        store.seek_relative(delta);
                    }
                }
                store.flash_mobile_player_hud(true);
            }
            GestureMode::Hold2x => {
                store.set_mobile_2x(false);
                store.flash_mobile_player_hud(true);
            }
            GestureMode::Brightness | GestureMode::Volume => {
                store.flash_mobile_player_hud(true);
            }
            GestureMode::None => {
                let next = !store.mobile_player_hud_visible.get_untracked();
                store.mobile_player_hud_visible.set(next);
                if next {
                    store.flash_mobile_player_hud(true);
                }
            }
        }
    };

    stage
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |ev: &ResponderEvent| {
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
                if hold_nonce.get_untracked() == token && mode.get_untracked() == GestureMode::None
                {
                    mode.set(GestureMode::Hold2x);
                    store.set_mobile_2x(true);
                    gesture_hint.set(Some("2.0× 倍速播放中".to_string()));
                }
            });
        })
        .on_responder_move(move |ev: &ResponderEvent| {
            let dx = ev.location.x.0 - start_x.get_untracked();
            let dy = ev.location.y.0 - start_y.get_untracked();
            let cur_mode = mode.get_untracked();
            if cur_mode == GestureMode::Hold2x {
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
        .on_responder_release(move |_: &ResponderEvent| finish_gesture(true))
        .on_responder_terminate(move |_: &ResponderEvent| finish_gesture(false))
}

/// Interactive scrubbable progress bar committing a single seek on release.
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
        .h(px(28.0))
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
                .child(view().h_full().bg(rgb(0xe5a93c)).w(move || {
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

fn portrait_player(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);
    let win_h = signal(844.0f32);
    let scrub_preview_ms = signal(None::<u64>);
    let gesture_hint = signal(None::<String>);

    view()
        .test_id("mobile-player-portrait")
        .flex_1()
        .bg(move || theme().background)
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
        .child(dynamic(move || {
            let top_inset = safe_area().top.0;
            let w = win_w.get().max(280.0);
            let h = win_h.get().max(280.0);
            let solid = store.reduce_transparency.get();
            let stage_h = (w * 9.0 / 16.0).min((h - top_inset) * 0.56).round();

            let stage_gesture_layer = attach_stage_gestures(
                view()
                    .test_id("mobile-player-stage-hit")
                    .absolute()
                    .inset_0(),
                store,
                win_w,
                scrub_preview_ms,
                gesture_hint,
            );

            let stage_base = view()
                .relative()
                .w(px(w))
                .h(px(stage_h))
                .bg(rgb(0x000000))
                .overflow_hidden()
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .opacity(0.35)
                        .pointer_events(PointerEvents::None)
                        .child(media_art_frame(
                            &store.player_title.get(),
                            None,
                            w,
                            stage_h,
                            0.0,
                            false,
                        )),
                )
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .pointer_events(PointerEvents::None)
                        .bg_linear_to_b()
                        .gradient_from(rgba(0x00000077))
                        .gradient_to(rgba(0x000000aa)),
                )
                // Native hardware video surface renders cleanly above fallback art, behind gestures & HUD
                .child(native_video_surface(store))
                // Background gesture responder layer BEHIND the HUD buttons so tapping HUD
                // controls NEVER triggers the stage tap-to-hide handler!
                .child(stage_gesture_layer)
                // Live gesture feedback pill (seek / brightness / volume / 2x)
                .child(when(
                    move || gesture_hint.with(Option::is_some),
                    move || {
                        view()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .pointer_events(PointerEvents::None)
                            .child(
                                view()
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::PILL))
                                    .bg(if solid {
                                        rgb(0x16171d)
                                    } else {
                                        rgba(0x09090bd0)
                                    })
                                    .child(
                                        text(move || gesture_hint.get().unwrap_or_default())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(white()),
                                    ),
                            )
                    },
                ))
                // Overlaid stage HUD controls (auto-hide after 4s while playing)
                .child(when(store.mobile_player_hud_visible, move || {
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
                                        .child(stage_icon_btn(
                                            "mobile-btn-pip",
                                            "画中画",
                                            AppIcon::PictureInPicture,
                                            solid,
                                            move || {
                                                store.toggle_pip();
                                                store.flash_mobile_player_hud(true);
                                            },
                                        ))
                                        .child(stage_icon_btn(
                                            "mobile-btn-cast",
                                            "投屏",
                                            AppIcon::Cast,
                                            solid,
                                            move || {
                                                store.trigger_cast();
                                                store.flash_mobile_player_hud(true);
                                            },
                                        )),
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
                                    .text_color(rgb(0xf4c76b)),
                                )
                                .child(stage_icon_btn(
                                    "mobile-btn-landscape",
                                    "全屏横屏",
                                    AppIcon::Shared(TvIcon::Maximize),
                                    solid,
                                    move || {
                                        store.mobile_player_hud_visible.set(true);
                                        store.mobile_landscape.set(true);
                                        store.flash_mobile_player_hud(true);
                                    },
                                )),
                        )
                }));

            view().pt(px(top_inset)).bg(rgb(0x000000)).child(stage_base)
        }))
        // 2. Scrollable portrait transport controls, source switcher, 20-ep ranges & episodes
        .child(scroll().flex_1().child(dynamic(move || {
            let bottom_inset = safe_area().bottom.0;
            let w = win_w.get().max(280.0);
            let u = (w - 32.0).max(240.0);
            let is_dark = store.appearance_mode.with(|m| m != "light");

            let (has_prev, has_next) = {
                let active_flag = store.selected_play_flag.get();
                let cur_idx = store.active_episode_index.get();
                store.current_detail.with(|d| {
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
                                    text(move || {
                                        format_duration_ms(store.player_duration_ms.get())
                                    })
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
                                            .h(px(36.0))
                                            .px_3()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(Radius::PILL))
                                            .bg(
                                                move || {
                                                    if active {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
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
                // Quick source switcher + 20-ep range tabs + episode grid
                .child(dynamic(move || {
                    let detail = store.current_detail.get()?;
                    let active_flag = store.selected_play_flag.get();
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
                    let visible_eps = visible_detail_episodes(store);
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
                                            .h(px(36.0))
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
                                view()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        text("选集")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child((range_count > 1).then(|| {
                                        view().flex_row().gap(px(8.0)).children(
                                            (0..range_count).map(move |r| {
                                                let lbl =
                                                    episode_range_label(total_eps, r, reverse);
                                                let active_r = r == range_idx;
                                                button()
                                                    .h(px(30.0))
                                                    .px_2()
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
                                        )
                                    })),
                            )
                            .child(if let Some(src) = active_src {
                                let f = src.flag;
                                view().flex_row().flex_wrap().gap(px(ep_gap)).children(
                                    visible_eps.into_iter().map(move |(real_idx, ep)| {
                                        let flag_ep = f.clone();
                                        let is_active =
                                            store.active_episode_index.get() == real_idx;
                                        episode_pill_sized(
                                            ep,
                                            real_idx,
                                            format!("mobile-player-ep-{real_idx}"),
                                            is_active,
                                            Some(ep_w),
                                            is_dark,
                                            move |idx, obj| {
                                                store.play_episode(flag_ep.clone(), idx, obj)
                                            },
                                        )
                                    }),
                                )
                            } else {
                                view()
                            }),
                    )
                }))
        })))
}

/// Adaptive fullscreen landscape player handling BOTH true `844×390` landscape
/// and narrow `390×844` immersive fullscreen (spec §3.4).
fn landscape_player(store: AppStore) -> impl IntoElement {
    let win_w = signal(844.0f32);
    let scrub_preview_ms = signal(None::<u64>);
    let gesture_hint = signal(None::<String>);
    let ep_drawer_open = signal(false);

    let stage_bg = attach_stage_gestures(
        view().absolute().inset_0(),
        store,
        win_w,
        scrub_preview_ms,
        gesture_hint,
    );

    view()
        .test_id("mobile-player-landscape")
        .relative()
        .flex_1()
        .bg(rgb(0x000000))
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            if w > 120.0 {
                win_w.set(w);
            }
        })
        // Native hardware video surface behind transparent touch-gesture layer & HUD
        .child(native_video_surface(store))
        // Touch-gesture stage layer (tap toggles HUD, drag seeks/bright/vol, hold=2x)
        .child(stage_bg)
        // Dimming layer reflecting simulated brightness (`0..=100`)
        .child(
            view()
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
                .bg(move || {
                    let dim = (1.0 - store.mobile_brightness.get() as f32 / 100.0).clamp(0.0, 0.72);
                    rgba(0x000000ff).to_hsla().alpha(dim)
                }),
        )
        // Live gesture feedback pill
        .child(when(
            move || gesture_hint.with(Option::is_some),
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
        // HUD Overlay (auto-hides after 4s while playing!)
        .child(when(store.mobile_player_hud_visible, move || {
            dynamic(move || {
                let cfg = GlassConfig::from_store(store);
                let solid = cfg.reduce_transparency;
                let is_dark = true; // Video HUD stays high-contrast dark over black video stage
                let insets = safe_area();
                let narrow = win_w.get() < 600.0;

                let (has_prev, has_next, next_source_flag) = {
                    let active_flag = store.selected_play_flag.get();
                    let cur_idx = store.active_episode_index.get();
                    store.current_detail.with(|d| {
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

                let top_bar = view()
                    .px_3()
                    .py_2()
                    .rounded(px(Radius::DOCK))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(stage_icon_btn(
                                "mobile-btn-exit-landscape",
                                "退出横屏",
                                AppIcon::ExitFullscreen,
                                solid,
                                move || {
                                    ep_drawer_open.set(false);
                                    store.mobile_landscape.set(false);
                                },
                            ))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        text(move || store.player_title.get())
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(white()),
                                    )
                                    .child(
                                        text(move || store.player_subtitle.get())
                                            .text_xs()
                                            .number_of_lines(1)
                                            .text_color(rgb(0xc7c9d4)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap(px(8.0))
                            .child(stage_icon_btn(
                                "mobile-ls-pip",
                                "画中画",
                                AppIcon::PictureInPicture,
                                solid,
                                move || {
                                    store.toggle_pip();
                                    store.flash_mobile_player_hud(true);
                                },
                            ))
                            .child(stage_icon_btn(
                                "mobile-ls-cast",
                                "投屏",
                                AppIcon::Cast,
                                solid,
                                move || {
                                    store.trigger_cast();
                                    store.flash_mobile_player_hud(true);
                                },
                            )),
                    );

                // Compact, content-hugging auxiliary controls (Brightness / 2.0x / Volume)
                // anchored cleanly without hogging the video canvas center!
                let aux_controls = view()
                    .flex_row()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(px(if narrow { 8.0 } else { 12.0 }))
                    .pointer_events(PointerEvents::BoxNone)
                    // Compact Brightness capsule
                    .child(
                        view()
                            .self_start()
                            .px(px(10.0))
                            .py(px(6.0))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(Radius::PILL))
                            .bg(if solid {
                                rgb(0x16171d)
                            } else {
                                rgba(0x16171dd0)
                            })
                            .border_1()
                            .border_color(if solid {
                                rgb(0x3a3d4c)
                            } else {
                                rgba(0xffffff24)
                            })
                            .child(app_icon(AppIcon::Brightness, 14.0, "#F4C76B"))
                            .child(
                                text(move || format!("亮度 {}%", store.mobile_brightness.get()))
                                    .test_id("mobile-brightness-label")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .number_of_lines(1)
                                    .text_color(rgb(0xf4c76b)),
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
                    // Compact 2.0x Speed capsule
                    .child(
                        view()
                            .self_start()
                            .px(px(10.0))
                            .py(px(6.0))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(Radius::PILL))
                            .bg(if solid {
                                rgb(0x16171d)
                            } else {
                                rgba(0x16171dd0)
                            })
                            .border_1()
                            .border_color(if solid {
                                rgb(0x3a3d4c)
                            } else {
                                rgba(0xffffff24)
                            })
                            .child(
                                text(move || {
                                    if store.mobile_long_press_2x.get() {
                                        "2.0× 倍速".to_string()
                                    } else {
                                        format!("{:.1}× 倍速", store.player_rate.get())
                                    }
                                })
                                .test_id("mobile-speed-label")
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .tabular_nums()
                                .number_of_lines(1)
                                .text_color(white()),
                            )
                            .child(
                                button()
                                    .test_id("mobile-gesture-2x")
                                    .h(px(34.0))
                                    .px_3()
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .rounded(px(Radius::PILL))
                                    .bg(rgb(0xe5a93c))
                                    .items_center()
                                    .justify_center()
                                    .on_press(move || {
                                        let next = !store.mobile_long_press_2x.get_untracked();
                                        store.set_mobile_2x(next);
                                        store.flash_mobile_player_hud(true);
                                    })
                                    .child(
                                        text(move || {
                                            if store.mobile_long_press_2x.get() {
                                                "恢复原速"
                                            } else {
                                                "2.0× 加速"
                                            }
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1)
                                        .text_color(rgb(0x0d0b07)),
                                    ),
                            ),
                    )
                    // Compact Volume capsule
                    .child(
                        view()
                            .self_start()
                            .px(px(10.0))
                            .py(px(6.0))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(Radius::PILL))
                            .bg(if solid {
                                rgb(0x16171d)
                            } else {
                                rgba(0x16171dd0)
                            })
                            .border_1()
                            .border_color(if solid {
                                rgb(0x3a3d4c)
                            } else {
                                rgba(0xffffff24)
                            })
                            .child(app_icon(AppIcon::Shared(TvIcon::Volume), 14.0, "#F4C76B"))
                            .child(
                                text(move || format!("音量 {}%", store.player_volume.get()))
                                    .test_id("mobile-volume-label")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .number_of_lines(1)
                                    .text_color(rgb(0xf4c76b)),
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
                    );

                let bottom_bar = view()
                    .px_3()
                    .py_2()
                    .gap(px(4.0))
                    .rounded(px(Radius::DOCK))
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
                                .tabular_nums()
                                .text_color(white()),
                            )
                            .child(view().flex_1().child(scrub_bar(
                                "mobile-ls-scrub",
                                store,
                                scrub_preview_ms,
                                rgba(0xffffff38),
                            )))
                            .child(
                                text(move || format_duration_ms(store.player_duration_ms.get()))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(rgb(0xc7c9d4)),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(stage_icon_btn_disabled(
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
                                    .child(stage_icon_btn(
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
                                            .bg(rgb(0xe5a93c))
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.toggle_play_pause();
                                                store.flash_mobile_player_hud(true);
                                            })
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
                                                    20.0,
                                                    IconColors::primary_fg(is_dark),
                                                )
                                            })),
                                    )
                                    .child(stage_icon_btn(
                                        "mobile-ls-seek-fwd",
                                        "快进 30 秒",
                                        AppIcon::Shared(TvIcon::FastForward),
                                        solid,
                                        move || {
                                            store.seek_relative(30_000);
                                            store.flash_mobile_player_hud(true);
                                        },
                                    ))
                                    .child(stage_icon_btn_disabled(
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
                                    .child(next_source_flag.map(|nf| {
                                        button()
                                            .test_id("mobile-ls-switch-source")
                                            .h(px(36.0))
                                            .px_3()
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff1f)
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
                                            .h(px(36.0))
                                            .px_3()
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff1f)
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
                                            .test_id("mobile-ls-episodes")
                                            .h(px(36.0))
                                            .px_3()
                                            .rounded(px(Radius::PILL))
                                            .bg(if solid {
                                                rgb(0x262832)
                                            } else {
                                                rgba(0xffffff1f)
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                ep_drawer_open.update(|v| *v = !*v);
                                                store.flash_mobile_player_hud(true);
                                            })
                                            .child(text("选集").text_xs().text_color(white())),
                                    ),
                            ),
                    );

                let hud_cfg = GlassConfig {
                    is_dark: true,
                    ..cfg
                };
                view()
                    .test_id("mobile-player-hud")
                    .absolute()
                    .inset_0()
                    .pl(px(insets.left.0 + 12.0))
                    .pr(px(insets.right.0 + 12.0))
                    .pt(px(insets.top.0 + 10.0))
                    .pb(px(insets.bottom.0 + 10.0))
                    .justify_between()
                    .pointer_events(PointerEvents::BoxNone)
                    .child(apply_liquid_glass(top_bar, GlassKind::Hud, hud_cfg))
                    .child(aux_controls)
                    .child(apply_liquid_glass(bottom_bar, GlassKind::Hud, hud_cfg))
            })
        }))
        // Slide-over landscape episode drawer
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
                    let visible_eps = visible_detail_episodes(store);
                    let active_flag = store.selected_play_flag.get();
                    let panel = view()
                        .test_id("mobile-ls-ep-drawer")
                        .w(px(280.0))
                        .h_full()
                        .p(px(14.0))
                        .gap(px(10.0))
                        .on_press(|| {})
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("选集")
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    button()
                                        .accessibility_label("关闭选集")
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .rounded(px(Radius::PILL))
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || ep_drawer_open.set(false))
                                        .child(app_icon(
                                            AppIcon::Close,
                                            16.0,
                                            IconColors::fg(is_dark),
                                        )),
                                ),
                        )
                        .child(scroll().flex_1().child(
                            view().flex_row().flex_wrap().gap(px(8.0)).children(
                                visible_eps.into_iter().map(move |(real_idx, ep)| {
                                    let f = active_flag.clone();
                                    let is_active = store.active_episode_index.get() == real_idx;
                                    episode_pill_sized(
                                        ep,
                                        real_idx,
                                        format!("mobile-ls-ep-{real_idx}"),
                                        is_active,
                                        Some(120.0),
                                        is_dark,
                                        move |idx, obj| {
                                            ep_drawer_open.set(false);
                                            store.play_episode(f.clone(), idx, obj);
                                        },
                                    )
                                }),
                            ),
                        ));
                    apply_liquid_glass(panel, GlassKind::Sidebar, cfg)
                }))
        }))
}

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
        .w(px(34.0))
        .h(px(34.0))
        .flex_shrink_0()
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
        .on_press(on_press)
        .child(app_icon(icon, 15.0, "#FFFFFF"))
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
