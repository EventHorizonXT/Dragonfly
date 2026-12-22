//! Floating Atelier Liquid Glass player transport HUD (Kubai 010 + 020 + 028).
//! Includes visual progress bar track + Cinema Amber fill, tabular duration readout,
//! segmented playback rate selector, and inline source-switch pills with resume.

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    inner_radius, segmented_control,
};
use crate::state::{AppStore, format_duration_ms};

/// Renders the Liquid Glass transport and source-switching control bar for VOD playback.
pub fn player_overlay(store: AppStore) -> impl IntoElement {
    let toggle_fullscreen = move || {
        let next = !store.player_fullscreen.get_untracked();
        store.player_fullscreen.set(next);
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
        let next = !store.player_always_on_top.get_untracked();
        store.player_always_on_top.set(next);
        store.player_notice.set(
            if next {
                "窗口置顶：开启"
            } else {
                "窗口置顶：关闭"
            }
            .to_string(),
        );
    };

    let toggle_mini = move || {
        let next = !store.player_mini_mode.get_untracked();
        store.player_mini_mode.set(next);
        store.player_notice.set(
            if next {
                "已切换小窗播放模式"
            } else {
                "已恢复标准窗口"
            }
            .to_string(),
        );
    };

    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let dock_r = Radius::DOCK; // 20
        let pad = 16.0;
        let inner_r = inner_radius(dock_r, 8.0); // 12

        let rate_options = vec![
            (
                "1.0".to_string(),
                "1.0x".to_string(),
                "btn-player-rate-1x".to_string(),
            ),
            (
                "1.5".to_string(),
                "1.5x".to_string(),
                "btn-player-rate-15x".to_string(),
            ),
            (
                "2.0".to_string(),
                "2.0x".to_string(),
                "btn-player-rate-2x".to_string(),
            ),
        ];

        let panel = view()
            .p(px(pad))
            .gap_3()
            .rounded(px(dock_r))
            .child(
                // Progress track bar with Cinema Amber fill
                view()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(Radius::PILL))
                    .bg(AdaptiveColor::new(rgba(0x1414181a), rgba(0xffffff1a)))
                    .overflow_hidden()
                    .child(
                        view()
                            .h_full()
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().primary)
                            .w(move || {
                                let dur = store.player_duration_ms.get();
                                let pos = store.player_position_ms.get();
                                let pct = if dur > 0 {
                                    (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                relative(pct)
                            }),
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
                            format!(
                                "进度 {} / {} · 状态 {:?}",
                                format_duration_ms(store.player_position_ms.get()),
                                format_duration_ms(store.player_duration_ms.get()),
                                store.player_state.get()
                            )
                        })
                        .test_id("player-progress-label")
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(move || theme().foreground),
                    )
                    .child(
                        text(move || store.player_notice.get())
                            .test_id("player-notice-label")
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().accent_foreground),
                    ),
            )
            .child(
                // Primary transport controls row
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                button()
                                    .test_id("btn-player-toggle")
                                    .px_4()
                                    .py_2()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().primary)
                                    .cursor_pointer()
                                    .transition_colors()
                                    .duration(Motion::DUR_FAST)
                                    .ease_bezier(
                                        Motion::EASE_OUT_STRONG.0,
                                        Motion::EASE_OUT_STRONG.1,
                                        Motion::EASE_OUT_STRONG.2,
                                        Motion::EASE_OUT_STRONG.3,
                                    )
                                    .active(|s| s.opacity(0.82))
                                    .on_press(move || store.toggle_play_pause())
                                    .child(
                                        text(move || match store.player_state.get() {
                                            PlayerState::Playing => "暂停 (Space)",
                                            _ => "播放 (Space)",
                                        })
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                    ),
                            )
                            .child(app_button(
                                "btn-player-seek-back",
                                ButtonVariant::Secondary,
                                "快退 10s (←)",
                                move || store.seek_relative(-10_000),
                            ))
                            .child(app_button(
                                "btn-player-seek-forward",
                                ButtonVariant::Secondary,
                                "快进 30s (→)",
                                move || store.seek_relative(30_000),
                            ))
                            .child(app_button(
                                "btn-player-vol-down",
                                ButtonVariant::Ghost,
                                "音量 -",
                                move || store.adjust_volume(-10),
                            ))
                            .child(app_button(
                                "btn-player-vol-up",
                                ButtonVariant::Ghost,
                                "音量 +",
                                move || store.adjust_volume(10),
                            ))
                            .child(
                                button()
                                    .test_id("btn-player-mute")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .on_press(move || store.toggle_mute())
                                    .child(
                                        text(move || {
                                            if store.player_muted.get() {
                                                "已静音".to_string()
                                            } else {
                                                format!("音量 {}%", store.player_volume.get())
                                            }
                                        })
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().secondary_foreground),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(segmented_control(
                                rate_options,
                                move || format!("{:.1}", store.player_rate.get()),
                                move |val| {
                                    if let Ok(r) = val.parse::<f32>() {
                                        store.set_playback_rate(r);
                                    }
                                },
                            ))
                            .child(app_button(
                                "btn-player-fullscreen",
                                ButtonVariant::Secondary,
                                "全屏 (F)",
                                toggle_fullscreen,
                            ))
                            .child(app_button(
                                "btn-player-ontop",
                                ButtonVariant::Ghost,
                                "置顶",
                                toggle_ontop,
                            ))
                            .child(app_button(
                                "btn-player-mini",
                                ButtonVariant::Ghost,
                                "小窗",
                                toggle_mini,
                            )),
                    ),
            )
            .child(
                // Inline source-switch row carrying over position_ms
                dynamic(move || {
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
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                text("快捷换源（自动续播进度）：")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .children(detail.play_sources.into_iter().map(move |src| {
                                let flag = src.flag.clone();
                                let is_active = flag == active_flag;
                                let tid = format!("player-switch-source-{flag}");
                                let click_flag = flag.clone();
                                button()
                                    .test_id(&tid)
                                    .px_3()
                                    .py(px(5.0))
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
                                    .on_press(move || {
                                        store.switch_player_source(click_flag.clone())
                                    })
                                    .child(
                                        text(flag)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if is_active {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().secondary_foreground
                                                }
                                            }),
                                    )
                            })),
                    )
                }),
            );

        apply_liquid_glass(panel, GlassKind::Hud, cfg)
    })
}
