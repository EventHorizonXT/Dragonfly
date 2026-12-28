//! Floating Atelier Liquid Glass player transport HUD (spec §2.5).
//! Vector iconography, interactive progress scrubbing (preview during drag, single commit on release),
//! tabular progress readout (`player-progress-label`), notice line (`player-notice-label`),
//! prev/next episode, seek -10s/+30s, volume/mute, speed selector, inspector/mini/ontop/fullscreen,
//! and inline source-switching pills using strict non-first-episode resume.

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_core::{AccessibilityActionDef, AccessibilityValue};

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::friendly_line_name;
use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, inner_radius, segmented_control,
    ui_tooltip,
};
use crate::state::{AppStore, format_duration_ms};

/// Renders the floating Liquid Glass transport and source-switching HUD for Desktop VOD playback.
pub fn player_overlay(store: AppStore) -> impl IntoElement {
    player_overlay_with_stage_h(store, || 600.0)
}

/// Renders the floating Desktop VOD HUD while folding secondary rows on very short stages (HIG-25).
pub fn player_overlay_with_stage_h(
    store: AppStore,
    stage_h_fn: impl Fn() -> f32 + Copy + 'static,
) -> impl IntoElement {
    let scrub_width = signal(600.0f32);
    let scrub_preview_ms = signal(None::<u64>);

    let toggle_fullscreen = move || {
        let next = !store.player_fullscreen.get_untracked();
        store.player_fullscreen.set(next);
        store.flash_desktop_player_hud(true);
        store.player_notice.set(
            if next {
                "已进入全屏模式"
            } else {
                "已退出全屏模式"
            }
            .to_string(),
        );
    };

    let toggle_ontop = move || {
        if store.is_demo_or_headless() {
            let next = !store.player_always_on_top.get_untracked();
            store.player_always_on_top.set(next);
            store.player_notice.set(
                if next {
                    "窗口置顶（演示状态）：开启"
                } else {
                    "窗口置顶（演示状态）：关闭"
                }
                .to_string(),
            );
        } else {
            store
                .player_notice
                .set("当前宿主暂不支持系统窗口置顶".to_string());
        }
    };

    let toggle_mini = move || {
        let next = !store.player_mini_mode.get_untracked();
        if next {
            store.enter_mini_player();
        } else {
            store.player_mini_mode.set(false);
            store.player_notice.set("已恢复标准窗口".to_string());
        }
    };

    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let dock_r = Radius::DOCK; // 20
        let pad = 10.0;
        let inner_r = inner_radius(dock_r, 8.0); // 12

        // HIG-65: Unified 5-step playback rate palette matching keyboard `[` / `]` shortcuts identically.
        let rate_options = vec![
            (
                "0.75".to_string(),
                "0.75×".to_string(),
                "btn-player-rate-075x".to_string(),
            ),
            (
                "1.0".to_string(),
                "1.0×".to_string(),
                "btn-player-rate-1x".to_string(),
            ),
            (
                "1.25".to_string(),
                "1.25×".to_string(),
                "btn-player-rate-125x".to_string(),
            ),
            (
                "1.5".to_string(),
                "1.5×".to_string(),
                "btn-player-rate-15x".to_string(),
            ),
            (
                "2.0".to_string(),
                "2.0×".to_string(),
                "btn-player-rate-2x".to_string(),
            ),
        ];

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

        let hud = view()
            .test_id("desktop-player-hud")
            .p(px(pad))
            .gap(px(6.0))
            .rounded(px(dock_r))
            .on_press(move || {
                // Keep HUD alive on interaction inside HUD
                store.flash_desktop_player_hud(true);
            })
            .child(
                // Interactive scrubbable progress track (preview during drag, single commit on release)
                // Exposes native Adjustable slider semantics + increment/decrement actions (HIG-19).
                view()
                    .test_id("desktop-player-scrub")
                    .accessible(true)
                    .focusable(true)
                    .role(AccessibilityRole::Adjustable)
                    .label("播放进度")
                    .accessibility_value(move || {
                        let pos = scrub_preview_ms
                            .get()
                            .unwrap_or_else(|| store.player_position_ms.get());
                        let dur = store.player_duration_ms.get();
                        Some(AccessibilityValue {
                            min: Some(0.0),
                            max: Some((dur as f32 / 1000.0).max(0.0)),
                            now: Some((pos as f32 / 1000.0).max(0.0)),
                            text: Some(
                                format!(
                                    "{} / {}",
                                    format_duration_ms(pos),
                                    format_duration_ms(dur)
                                )
                                .into(),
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
                            store.flash_desktop_player_hud(true);
                        }
                        "decrement" => {
                            store.seek_relative(-10_000);
                            store.flash_desktop_player_hud(true);
                        }
                        _ => {}
                    })
                    .w_full()
                    .h(px(28.0))
                    .justify_center()
                    .cursor_pointer()
                    .on_layout(move |b: &Bounds<Points>| {
                        if b.size.width.0 > 40.0 {
                            scrub_width.set(b.size.width.0);
                        }
                    })
                    .claim_touches(TouchClaim::on_start())
                    .on_responder_grant(move |ev: &ResponderEvent| {
                        let dur = store.player_duration_ms.get_untracked();
                        if dur == 0 {
                            return;
                        }
                        store.desktop_hud_interacting.set(true);
                        let w = scrub_width.get_untracked().max(1.0);
                        let ratio = (ev.location.x.0 / w).clamp(0.0, 1.0);
                        scrub_preview_ms.set(Some((dur as f32 * ratio).round() as u64));
                    })
                    .on_responder_move(move |ev: &ResponderEvent| {
                        let dur = store.player_duration_ms.get_untracked();
                        if dur == 0 {
                            return;
                        }
                        let w = scrub_width.get_untracked().max(1.0);
                        let ratio = (ev.location.x.0 / w).clamp(0.0, 1.0);
                        let target = (dur as f32 * ratio).round() as u64;
                        scrub_preview_ms.set(Some(target));
                        store
                            .player_notice
                            .set(format!("跳转预览：{}", format_duration_ms(target)));
                    })
                    .on_responder_release(move |ev: &ResponderEvent| {
                        store.desktop_hud_interacting.set(false);
                        let dur = store.player_duration_ms.get_untracked();
                        if dur > 0 {
                            let w = scrub_width.get_untracked().max(1.0);
                            let ratio = (ev.location.x.0 / w).clamp(0.0, 1.0);
                            let target = (dur as f32 * ratio).round() as u64;
                            scrub_preview_ms.set(None);
                            store.seek_to_ms(target);
                        } else {
                            scrub_preview_ms.set(None);
                        }
                        store.flash_desktop_player_hud(true);
                    })
                    .on_responder_terminate(move |_: &ResponderEvent| {
                        store.desktop_hud_interacting.set(false);
                        scrub_preview_ms.set(None);
                    })
                    .child(
                        view()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(Radius::PILL))
                            .bg(if cfg.reduce_transparency {
                                AdaptiveColor::rgb(0xd4d0c7, 0x2c2e3a)
                            } else {
                                AdaptiveColor::new(rgba(0x14141822), rgba(0xffffff22))
                            })
                            .overflow_hidden()
                            .child(
                                view()
                                    .h_full()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().primary)
                                    .w(move || {
                                        let dur = store.player_duration_ms.get();
                                        let pos = scrub_preview_ms
                                            .get()
                                            .unwrap_or_else(|| store.player_position_ms.get());
                                        let pct = if dur > 0 {
                                            (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                        } else {
                                            0.0
                                        };
                                        relative(pct)
                                    }),
                            ),
                    ),
            )
            .child(
                // Progress readout + notice (tabular numerals -> zero jitter)
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        text(move || {
                            let pos = scrub_preview_ms
                                .get()
                                .unwrap_or_else(|| store.player_position_ms.get());
                            let state_label = match store.player_state.get() {
                                PlayerState::Idle => "就绪".to_string(),
                                PlayerState::Buffering => "缓冲中".to_string(),
                                PlayerState::Playing => "播放中".to_string(),
                                PlayerState::Paused => "已暂停".to_string(),
                                PlayerState::Ended => "已播完".to_string(),
                                PlayerState::Error(msg) => {
                                    if msg.trim().is_empty() {
                                        "播放异常".to_string()
                                    } else {
                                        format!("播放异常：{msg}")
                                    }
                                }
                            };
                            format!(
                                "进度 {} / {} · 状态 {state_label}",
                                format_duration_ms(pos),
                                format_duration_ms(store.player_duration_ms.get()),
                            )
                        })
                        .test_id("player-progress-label")
                        .min_w(px(0.0))
                        .number_of_lines(1)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(move || theme().foreground),
                    )
                    .child(
                        text(move || store.player_notice.get())
                            .test_id("player-notice-label")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().accent_foreground),
                    ),
            )
            .child(
                // Main transport row with crisp vector icons
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(hud_icon_btn(
                                "desktop-player-prev",
                                "上一集",
                                AppIcon::Shared(TvIcon::SkipPrev),
                                is_dark,
                                !has_prev,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.step_vod_episode(-1);
                                },
                            ))
                            .child(hud_icon_btn(
                                "btn-player-seek-back",
                                "快退 10 秒",
                                AppIcon::Shared(TvIcon::Rewind),
                                is_dark,
                                false,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.seek_relative(-10_000);
                                },
                            ))
                            .child(
                                button()
                                    .test_id("btn-player-toggle")
                                    .accessibility_label(match store.player_state.get() {
                                        PlayerState::Playing => "暂停",
                                        _ => "播放",
                                    })
                                    .w(px(40.0))
                                    .h(px(40.0))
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
                                    .cursor_pointer()
                                    .transition_opacity()
                                    .duration(Motion::dur(Motion::DUR_FAST))
                                    .active(|s| s.opacity(0.82))
                                    .on_press(move || {
                                        store.toggle_play_pause();
                                        store.flash_desktop_player_hud(true);
                                    })
                                    .child(dynamic(move || {
                                        let playing = matches!(
                                            store.player_state.get(),
                                            PlayerState::Playing
                                        );
                                        let color = if is_dark {
                                            IconColors::primary_fg(true)
                                        } else {
                                            IconColors::white()
                                        };
                                        app_icon(
                                            AppIcon::Shared(if playing {
                                                TvIcon::Pause
                                            } else {
                                                TvIcon::Play
                                            }),
                                            20.0,
                                            color,
                                        )
                                    })),
                            )
                            .child(hud_icon_btn(
                                "btn-player-seek-forward",
                                "快进 30 秒",
                                AppIcon::Shared(TvIcon::FastForward),
                                is_dark,
                                false,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.seek_relative(30_000);
                                },
                            ))
                            .child(hud_icon_btn(
                                "desktop-player-next",
                                "下一集",
                                AppIcon::Shared(TvIcon::SkipNext),
                                is_dark,
                                !has_next,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.step_vod_episode(1);
                                },
                            ))
                            .child(view().w(px(1.0)).h(px(20.0)).bg(move || theme().border))
                            .child(hud_icon_btn(
                                "btn-player-vol-down",
                                "音量减",
                                AppIcon::Minus,
                                is_dark,
                                false,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.adjust_volume(-10);
                                },
                            ))
                            .child(
                                button()
                                    .test_id("btn-player-mute")
                                    .accessibility_label(if store.player_muted.get() {
                                        "取消静音"
                                    } else {
                                        "静音"
                                    })
                                    .h(px(36.0))
                                    .px_2()
                                    .gap(px(4.0))
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || {
                                        store.flash_desktop_player_hud(true);
                                        store.toggle_mute();
                                    })
                                    .child(dynamic(move || {
                                        let muted = store.player_muted.get();
                                        app_icon(
                                            if muted {
                                                AppIcon::VolumeMuted
                                            } else {
                                                AppIcon::Shared(TvIcon::Volume)
                                            },
                                            16.0,
                                            IconColors::fg(is_dark),
                                        )
                                    }))
                                    .child(
                                        text(move || {
                                            if store.player_muted.get() {
                                                "静音".to_string()
                                            } else {
                                                format!("{}%", store.player_volume.get())
                                            }
                                        })
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().secondary_foreground),
                                    ),
                            )
                            .child(hud_icon_btn(
                                "btn-player-vol-up",
                                "音量加",
                                AppIcon::Plus,
                                is_dark,
                                false,
                                move || {
                                    store.flash_desktop_player_hud(true);
                                    store.adjust_volume(10);
                                },
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(segmented_control(
                                rate_options,
                                move || {
                                    let r = store.player_rate.get();
                                    if (r - 0.75).abs() < 0.05 {
                                        "0.75".to_string()
                                    } else if (r - 1.25).abs() < 0.05 {
                                        "1.25".to_string()
                                    } else {
                                        format!("{r:.1}")
                                    }
                                },
                                move |val| {
                                    store.flash_desktop_player_hud(true);
                                    if let Ok(r) = val.parse::<f32>() {
                                        store.set_playback_rate(r);
                                    }
                                },
                            ))
                            .child(
                                button()
                                    .test_id("btn-player-subtitles")
                                    .accessibility_label("字幕选择")
                                    .tooltip(ui_tooltip("字幕选择"))
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .flex_shrink_0()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || {
                                        if store.player_active_subtitle_index.get().is_some() {
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_press(move || {
                                        let open =
                                            store.desktop_player_inspector_open.get_untracked();
                                        let on_sub_tab =
                                            store.desktop_inspector_tab.get_untracked() == 1;
                                        if open && on_sub_tab {
                                            store.desktop_player_inspector_open.set(false);
                                        } else {
                                            store.desktop_inspector_tab.set(1);
                                            store.desktop_player_inspector_open.set(true);
                                        }
                                        store.flash_desktop_player_hud(true);
                                    })
                                    .child(
                                        text(move || {
                                            if store.player_active_subtitle_index.get().is_some() {
                                                "字幕·开"
                                            } else {
                                                "字幕"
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
                                                    theme().primary_foreground
                                                } else {
                                                    theme().secondary_foreground
                                                }
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("btn-player-danmaku")
                                    .accessibility_label("弹幕设置")
                                    .tooltip(ui_tooltip("弹幕设置"))
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .flex_shrink_0()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || {
                                        if store.danmaku_settings.with(|s| s.enabled)
                                            && !store.player_danmaku_comments.with(Vec::is_empty)
                                        {
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_press(move || {
                                        let open =
                                            store.desktop_player_inspector_open.get_untracked();
                                        let on_dm_tab =
                                            store.desktop_inspector_tab.get_untracked() == 2;
                                        if open && on_dm_tab {
                                            store.desktop_player_inspector_open.set(false);
                                        } else {
                                            store.desktop_inspector_tab.set(2);
                                            store.desktop_player_inspector_open.set(true);
                                        }
                                        store.flash_desktop_player_hud(true);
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
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(
                                            move || {
                                                if store.danmaku_settings.with(|s| s.enabled)
                                                    && !store
                                                        .player_danmaku_comments
                                                        .with(Vec::is_empty)
                                                {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().secondary_foreground
                                                }
                                            },
                                        ),
                                    ),
                            )
                            .child(store.is_demo_or_headless().then(|| {
                                hud_icon_btn(
                                    "btn-player-ontop",
                                    "窗口置顶",
                                    AppIcon::Pin,
                                    is_dark,
                                    false,
                                    toggle_ontop,
                                )
                            }))
                            .child(hud_icon_btn(
                                "btn-player-mini",
                                "小窗播放",
                                AppIcon::MiniPlayer,
                                is_dark,
                                false,
                                toggle_mini,
                            ))
                            .child(hud_icon_btn(
                                "btn-player-inspector",
                                "剧集与参数",
                                AppIcon::Playlist,
                                is_dark,
                                false,
                                move || {
                                    store.desktop_player_inspector_open.update(|v| *v = !*v);
                                    store.flash_desktop_player_hud(true);
                                },
                            ))
                            .child(hud_icon_btn(
                                "btn-player-fullscreen",
                                if store.player_fullscreen.get() {
                                    "退出全屏"
                                } else {
                                    "全屏"
                                },
                                if store.player_fullscreen.get() {
                                    AppIcon::ExitFullscreen
                                } else {
                                    AppIcon::Shared(TvIcon::Maximize)
                                },
                                is_dark,
                                false,
                                toggle_fullscreen,
                            )),
                    ),
            )
            .child(
                // Inline source-switch row carrying over episode, position_ms, paused state, and rate
                // HIG-25: Fold secondary source row on very short windowed stages (<240px) to preserve subtitle legibility
                dynamic(move || {
                    if stage_h_fn() < 240.0 && !store.player_fullscreen.get() {
                        return None;
                    }
                    let detail = store.current_detail.get()?;
                    if detail.play_sources.len() <= 1 || store.player_is_live.get() {
                        return None;
                    }
                    let active_flag = store.selected_play_flag.get();
                    Some(
                        view()
                            .pt_2()
                            .border_t_1()
                            .border_color(move || theme().border.opacity(0.5))
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(view().flex_shrink_0().child(app_icon(
                                AppIcon::Shared(TvIcon::SwitchSource),
                                14.0,
                                IconColors::muted(is_dark),
                            )))
                            .child(
                                text("线路")
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(scroll().horizontal().flex_1().child(
                                view().flex_row().items_center().gap_2().children(
                                    detail.play_sources.into_iter().enumerate().map(
                                        move |(idx, src)| {
                                            let flag = src.flag.clone();
                                            let label = friendly_line_name(&flag, idx);
                                            let is_active = flag == active_flag;
                                            let tid = format!("player-switch-source-{flag}");
                                            let click_flag = flag;
                                            button()
                                                .test_id(&tid)
                                                .max_w(px(180.0))
                                                .px_3()
                                                .py(px(4.0))
                                                .flex_shrink_0()
                                                .items_center()
                                                .justify_center()
                                                .overflow_hidden()
                                                .rounded(px(Radius::BADGE))
                                                .border_curve(BorderCurve::Continuous)
                                                .border_1()
                                                .border_color(move || {
                                                    if is_active {
                                                        theme().primary
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .bg(move || {
                                                    if is_active {
                                                        theme().primary
                                                    } else {
                                                        theme().secondary
                                                    }
                                                })
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    store.flash_desktop_player_hud(true);
                                                    store.switch_player_source_preserve_episode(
                                                        click_flag.clone(),
                                                    );
                                                })
                                                .child(
                                                    text(label)
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .number_of_lines(1)
                                                        .text_color(move || {
                                                            if is_active {
                                                                theme().primary_foreground
                                                            } else {
                                                                theme().secondary_foreground
                                                            }
                                                        }),
                                                )
                                        },
                                    ),
                                ),
                            )),
                    )
                }),
            );

        apply_liquid_glass(hud, GlassKind::Hud, cfg)
    })
}

fn hud_icon_btn(
    tid: &str,
    a11y_label: &'static str,
    icon: AppIcon,
    is_dark: bool,
    disabled: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .accessibility_label(a11y_label)
        .tooltip(ui_tooltip(a11y_label))
        .disabled(disabled)
        .w(px(36.0))
        .h(px(36.0))
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .bg(AdaptiveColor::TRANSPARENT)
        .items_center()
        .justify_center()
        .cursor_pointer()
        .opacity(if disabled { 0.35 } else { 1.0 })
        .transition_all()
        .duration(Motion::dur(Motion::DUR_FAST))
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .hover(|s| s.bg(move || theme().accent.opacity(0.75)))
        .active(|s| s.opacity(0.80).scale(0.93))
        .on_press(on_press)
        .child(app_icon(
            icon,
            18.0,
            if disabled {
                IconColors::muted(is_dark)
            } else {
                IconColors::fg(is_dark)
            },
        ))
}
