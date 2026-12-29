//! Desktop IPTV Live screen (spec §2.6):
//! - Main column: LIVE header (`live-active-channel`), 16:9 stage with bottom controls,
//!   backup stream line switcher (`desktop-live-line-status`, `desktop-live-line-{i}`),
//!   prev/next channel, probe trigger (`btn-probe-channel`), and latency results matched to TRUE URL indices.
//! - Right Sidebar (`336px`, `GlassKind::Sidebar`): groups (`live-group-{i}`),
//!   channels (`live-channel-{i}`), EPG current/next (`live-epg-current`, `live-epg-next`) + REAL progress bar.

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    epg_progress_ratio, format_epg_time_range, icon_empty_box, resolve_live_probe_indices,
    safe_url_summary,
};
use crate::components::native_video_surface_live;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, is_store_dark, status_badge, ui_tooltip,
};
use crate::layouts::desktop::desktop_content_width;
use crate::state::{AppStore, LIVE_FAVORITES_GROUP};

pub(crate) fn live_overlay_sidebar(store: AppStore) -> bool {
    store.player_fullscreen.get() || store.desktop_window_width.get() < 960.0
}

pub(crate) fn live_overlay_sidebar_untracked(store: AppStore) -> bool {
    store.player_fullscreen.get_untracked() || store.desktop_window_width.get_untracked() < 960.0
}

fn live_stage_height(store: AppStore) -> f32 {
    if store.player_fullscreen.get() {
        return store.window_height.get().max(320.0);
    }
    let content_w = desktop_content_width(store);
    let overlay_sidebar = live_overlay_sidebar(store);
    let live_stage_w = if store.live_sidebar_open.get() && !overlay_sidebar {
        (content_w - 320.0).max(480.0)
    } else {
        content_w
    };
    let max_stage_h = (store.window_height.get() - 250.0).clamp(300.0, 520.0);
    (live_stage_w * 9.0 / 16.0)
        .clamp(300.0, max_stage_h)
        .round()
}

pub fn live_view(store: AppStore) -> impl IntoElement {
    view()
        .relative()
        .flex_1()
        .flex_row()
        .px(move || {
            px(if store.player_fullscreen.get() {
                0.0
            } else {
                24.0
            })
        })
        .pt(move || {
            px(if store.player_fullscreen.get() {
                0.0
            } else {
                78.0
            })
        })
        .pb(move || {
            px(if store.player_fullscreen.get() {
                0.0
            } else {
                20.0
            })
        })
        .gap(move || {
            px(if store.player_fullscreen.get() {
                0.0
            } else {
                16.0
            })
        })
        // Persistent main live column: `<video>` NEVER unmounts across fullscreen / sidebar / resize!
        .child(live_main_column(store))
        // Docked right sidebar on wide windowed screens; overlay slide-over drawer in fullscreen or <960px
        .child(when(
            move || store.live_sidebar_open.get() && !live_overlay_sidebar(store),
            move || live_sidebar_panel(store, false),
        ))
        .child(when(
            move || store.live_sidebar_open.get() && live_overlay_sidebar(store),
            move || {
                view()
                    .absolute()
                    .inset_0()
                    .z_index(40)
                    .bg(rgba(0x00000055))
                    .on_press(move || store.live_sidebar_open.set(false))
                    .child(
                        view()
                            .absolute()
                            .top(move || {
                                px(if store.player_fullscreen.get() {
                                    16.0
                                } else {
                                    78.0
                                })
                            })
                            .right(px(16.0))
                            .bottom(px(16.0))
                            .on_press(|| {})
                            .child(live_sidebar_panel(store, true)),
                    )
            },
        ))
}

fn live_main_column(store: AppStore) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .gap(move || {
            px(if store.player_fullscreen.get() {
                0.0
            } else {
                12.0
            })
        })
        // Header row (h=48, hidden in fullscreen)
        .child(when(
            move || !store.player_fullscreen.get(),
            move || {
                dynamic(move || {
                    let is_dark = is_store_dark(store);
                    view()
                        .min_h(px(48.0))
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(180.0))
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(status_badge(StatusBadgeKind::Live))
                                .child(
                                    text(move || {
                                        store
                                            .active_live_channel
                                            .with(|c| {
                                                c.as_ref().map(|ch| format!("直播：{}", ch.name))
                                            })
                                            .unwrap_or_else(|| "电视直播".to_string())
                                    })
                                    .test_id("live-active-channel")
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .number_of_lines(1)
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    button()
                                        .test_id("desktop-live-autoplay-toggle")
                                        .accessibility_label(move || {
                                            Some(SharedString::from(
                                                if store.live_auto_play.get() {
                                                    "进入直播页自动播放：已开启"
                                                } else {
                                                    "进入直播页自动播放：已关闭"
                                                },
                                            ))
                                        })
                                        .tooltip(ui_tooltip("切换进入直播页是否自动播放"))
                                        .h(px(36.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || {
                                            if store.live_auto_play.get() {
                                                theme().accent
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if store.live_auto_play.get() {
                                                theme().primary.opacity(0.55)
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .cursor_pointer()
                                        .on_press(move || {
                                            store.set_live_auto_play(
                                                !store.live_auto_play.get_untracked(),
                                            )
                                        })
                                        .child(
                                            text(move || {
                                                if store.live_auto_play.get() {
                                                    "自动播放：开"
                                                } else {
                                                    "自动播放：关"
                                                }
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if store.live_auto_play.get() {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            }),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("btn-live-external-player")
                                        .h(px(36.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .cursor_pointer()
                                        .on_press(move || store.open_in_external_player())
                                        .child(
                                            text("外部播放")
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("btn-toggle-live-sidebar")
                                        .h(px(36.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .cursor_pointer()
                                        .on_press(move || {
                                            store.live_sidebar_open.update(|v| *v = !*v)
                                        })
                                        .child(app_icon(
                                            if store.live_sidebar_open.get() {
                                                AppIcon::SidebarCollapse
                                            } else {
                                                AppIcon::SidebarExpand
                                            },
                                            16.0,
                                            IconColors::fg(is_dark),
                                        ))
                                        .child(
                                            text(if store.live_sidebar_open.get() {
                                                "收起频道栏"
                                            } else {
                                                "展开频道栏"
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .accessibility_label("全屏直播")
                                        .tooltip(ui_tooltip("全屏直播 (F)"))
                                        .w(px(36.0))
                                        .h(px(36.0))
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .transition_all()
                                        .duration(Motion::dur(Motion::DUR_FAST))
                                        .ease_bezier(
                                            Motion::EASE_OUT_STRONG.0,
                                            Motion::EASE_OUT_STRONG.1,
                                            Motion::EASE_OUT_STRONG.2,
                                            Motion::EASE_OUT_STRONG.3,
                                        )
                                        .active(|s| s.scale(0.95).opacity(0.86))
                                        .on_press(move || {
                                            store.player_fullscreen.update(|v| *v = !*v)
                                        })
                                        .child(app_icon(
                                            if store.player_fullscreen.get() {
                                                AppIcon::ExitFullscreen
                                            } else {
                                                AppIcon::Shared(TvIcon::Maximize)
                                            },
                                            16.0,
                                            IconColors::fg(is_dark),
                                        )),
                                ),
                        )
                })
            },
        ))
        // SINGLE PERSISTENT 16:9 black cinema live stage (expands edge-to-edge in fullscreen without recreating `<video>`!)
        .child(
            view()
                .relative()
                .w_full()
                .h(move || px(live_stage_height(store)))
                .overflow_hidden()
                .p_5()
                .rounded(move || {
                    px(if store.player_fullscreen.get() {
                        0.0
                    } else {
                        Radius::CARD
                    })
                })
                .border_curve(BorderCurve::Continuous)
                .bg(rgb(0x050507))
                .border(move || {
                    px(if store.player_fullscreen.get() {
                        0.0
                    } else {
                        1.0
                    })
                })
                .border_color(move || {
                    if store.player_fullscreen.get() {
                        rgba(0x00000000).to_hsla()
                    } else {
                        rgba(0xffffff1a).to_hsla()
                    }
                })
                .justify_between()
                .child(native_video_surface_live(store))
                // Apple HIG Live Viewing Apps: instant visual channel-switch confirmation while stream connects
                .child(dynamic(move || {
                    let banner = store.live_switching_banner.get()?;
                    Some(
                        view()
                            .test_id("live-switching-pill")
                            .absolute()
                            .top(px(16.0))
                            .left_0()
                            .right_0()
                            .items_center()
                            .pointer_events(PointerEvents::None)
                            .child(
                                view()
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(rgba(0x0b0f1ad9))
                                    .border_1()
                                    .border_color(rgba(0xffffff26))
                                    .child(
                                        text(banner)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(white()),
                                    ),
                            ),
                    )
                }))
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(when(store.player_fullscreen, || {
                                    status_badge(StatusBadgeKind::Live)
                                }))
                                .child(when(store.player_fullscreen, move || {
                                    text(move || {
                                        store
                                            .active_live_channel
                                            .with(|c| {
                                                c.as_ref().map(|ch| format!("直播：{}", ch.name))
                                            })
                                            .unwrap_or_else(|| "电视直播".to_string())
                                    })
                                    .test_id("live-active-channel")
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white())
                                })),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(move || {
                                        store.active_live_channel.with(|c| {
                                            let total =
                                                c.as_ref().map(|x| x.urls.len()).unwrap_or(0);
                                            let cur = store.tv_live_line_index.get();
                                            if total == 0 {
                                                "无可用线路".to_string()
                                            } else {
                                                format!("线路 {}/{total}", cur.min(total - 1) + 1)
                                            }
                                        })
                                    })
                                    .test_id("desktop-live-line-status")
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(rgb(0x7cc0ff)),
                                )
                                .child(when(store.player_fullscreen, move || {
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .child(
                                            button()
                                                .test_id("btn-toggle-live-sidebar")
                                                .h(px(32.0))
                                                .px_3()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if store.reduce_transparency.get() {
                                                        rgb(0x262832).to_hsla()
                                                    } else {
                                                        rgba(0xffffff1f).to_hsla()
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || {
                                                    store.live_sidebar_open.update(|v| *v = !*v)
                                                })
                                                .child(
                                                    text(move || {
                                                        if store.live_sidebar_open.get() {
                                                            "收起频道"
                                                        } else {
                                                            "频道栏"
                                                        }
                                                    })
                                                    .text_xs()
                                                    .text_color(white()),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .accessibility_label("退出全屏")
                                                .h(px(32.0))
                                                .px_3()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if store.reduce_transparency.get() {
                                                        rgb(0x262832).to_hsla()
                                                    } else {
                                                        rgba(0xffffff1f).to_hsla()
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .on_press(move || {
                                                    store.player_fullscreen.set(false)
                                                })
                                                .child(
                                                    text("退出全屏").text_xs().text_color(white()),
                                                ),
                                        )
                                })),
                        ),
                )
                // HIG-60: Separate standby / paused overlay from transient buffering so short buffers
                // never flash the centered standby card.
                .child(when(
                    move || {
                        let is_live_active = store.player_is_live.get();
                        let st = store.player_state.get();
                        store.is_headless_runtime.get()
                            || !is_live_active
                            || matches!(
                                st,
                                PlayerState::Paused | PlayerState::Error(_) | PlayerState::Idle
                            )
                            || store.active_live_channel.with(Option::is_none)
                    },
                    move || {
                        dynamic(move || {
                            let is_live_active = store.player_is_live.get();
                            let st = store.player_state.get();
                            let ch_name = store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|ch| ch.name.clone()));
                            let show_standby_cta = !is_live_active && ch_name.is_some();
                            let show_resume_cta = is_live_active
                                && matches!(st, PlayerState::Paused)
                                && ch_name.is_some();
                            view()
                                .items_center()
                                .gap(px(12.0))
                                .child(
                                    text(ch_name.unwrap_or_else(|| {
                                        "请选择右侧频道或拖入 M3U/TXT 文件".to_string()
                                    }))
                                    .text_size(px(28.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white()),
                                )
                                .child(show_standby_cta.then(|| {
                                    view()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            button()
                                                .test_id("desktop-live-manual-play")
                                                .accessibility_label("播放当前频道")
                                                .h(px(42.0))
                                                .px(px(22.0))
                                                .flex_row()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(8.0))
                                                .rounded(px(Radius::PILL))
                                                .bg(rgb(0x4a9eff))
                                                .cursor_pointer()
                                                .on_press(move || store.play_active_live_channel())
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::Play),
                                                    15.0,
                                                    "#06111E",
                                                ))
                                                .child(
                                                    text("点击开始播放")
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0x06111e)),
                                                ),
                                        )
                                        .child(
                                            text("已关闭进入直播自动播放 · 点击播放或选择右侧频道")
                                                .text_xs()
                                                .text_color(rgba(0xffffffa8)),
                                        )
                                }))
                                .child(show_resume_cta.then(|| {
                                    button()
                                        .test_id("desktop-live-resume-play")
                                        .accessibility_label("继续播放当前频道")
                                        .h(px(40.0))
                                        .px(px(18.0))
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(8.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(rgb(0x4a9eff))
                                        .cursor_pointer()
                                        .on_press(move || store.toggle_play_pause())
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::Play),
                                            14.0,
                                            "#06111E",
                                        ))
                                        .child(
                                            text("已暂停 · 点击继续")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x06111e)),
                                        )
                                }))
                        })
                    },
                ))
                // HIG-60 & R2-HIG-12: Non-blocking subtle pill shown ONLY after sustained buffering (>=380ms)
                // AND while the active live stream is currently in PlayerState::Buffering.
                .child(when(
                    move || {
                        store.player_is_live.get()
                            && store.player_buffering_visible.get()
                            && matches!(
                                store.player_state.get(),
                                core_player::PlayerState::Buffering
                            )
                            && !store.player_stream_url.with(String::is_empty)
                            && !store.is_headless_runtime.get()
                    },
                    move || {
                        view()
                            .test_id("desktop-live-buffering-pill")
                            .px_3()
                            .py(px(6.0))
                            .rounded(px(Radius::PILL))
                            .bg(rgba(0x0c111de6))
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .child(
                                text("正在缓冲直播流...")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(white()),
                            )
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            button()
                                .test_id("desktop-live-bottom-play")
                                .accessibility_label("播放或暂停直播")
                                .h(px(36.0))
                                .px_3()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .rounded(px(Radius::CONTROL))
                                .bg(move || {
                                    if store.reduce_transparency.get() {
                                        rgb(0x262832).to_hsla()
                                    } else {
                                        rgba(0xffffff1f).to_hsla()
                                    }
                                })
                                .cursor_pointer()
                                .on_press(move || {
                                    if !store.player_is_live.get_untracked() {
                                        store.play_active_live_channel();
                                    } else {
                                        store.toggle_play_pause();
                                    }
                                })
                                .child(dynamic(move || {
                                    let playing =
                                        matches!(store.player_state.get(), PlayerState::Playing);
                                    app_icon(
                                        AppIcon::Shared(if playing {
                                            TvIcon::Pause
                                        } else {
                                            TvIcon::Play
                                        }),
                                        16.0,
                                        "#FFFFFF",
                                    )
                                }))
                                .child(
                                    text(move || match store.player_state.get() {
                                        PlayerState::Playing => "暂停",
                                        _ => "播放",
                                    })
                                    .text_xs()
                                    .text_color(white()),
                                ),
                        )
                        .child(
                            text(move || {
                                let is_demo = store.live_epg_is_demo.get();
                                store
                                    .live_epg_current
                                    .with(|p| {
                                        p.as_ref().map(|e| {
                                            let range = format_epg_time_range(e, is_demo);
                                            if range.is_empty() {
                                                format!("正在播出：{}", e.title)
                                            } else {
                                                format!("正在播出：{range} {}", e.title)
                                            }
                                        })
                                    })
                                    .unwrap_or_else(|| "暂无节目单".to_string())
                            })
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(rgb(0xd4d4dc)),
                        ),
                ),
        )
        // Below-stage scrollable controls + probe results (hidden in fullscreen without unmounting stage!)
        .child(when(
            move || !store.player_fullscreen.get(),
            move || {
                scroll().flex_1().child(
                    view()
                        .gap(px(12.0))
                        // Action bar: line switch buttons + prev/next + probe
                        .child(dynamic(move || {
                            let ch_urls = store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|x| x.urls.clone()))
                                .unwrap_or_default();
                            let cur_line = store.tv_live_line_index.get();
                            let probing = store.live_probe_pending.get();

                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(app_button(
                                            "btn-live-prev",
                                            ButtonVariant::Secondary,
                                            "上一频道",
                                            move || store.step_live_channel(-1),
                                        ))
                                        .child(app_button(
                                            "btn-live-next",
                                            ButtonVariant::Secondary,
                                            "下一频道",
                                            move || store.step_live_channel(1),
                                        ))
                                        .child(app_button(
                                            "btn-probe-channel",
                                            ButtonVariant::Secondary,
                                            if probing {
                                                "测速中..."
                                            } else {
                                                "线路测速"
                                            },
                                            move || store.probe_active_live_channel(),
                                        )),
                                )
                                .child((ch_urls.len() > 1).then(|| {
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .children((0..ch_urls.len()).map(move |i| {
                                            let active = i == cur_line;
                                            let tid = format!("desktop-live-line-{i}");
                                            button()
                                                .test_id(&tid)
                                                .h(px(34.0))
                                                .px_3()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(Radius::PILL))
                                                .border_1()
                                                .border_color(move || {
                                                    if active {
                                                        theme().primary
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .bg(move || {
                                                    if active {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
                                                })
                                                .cursor_pointer()
                                                .on_press(move || store.switch_live_line_to(i))
                                                .child(
                                                    text(format!("线路 {}", i + 1))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .tabular_nums()
                                                        .text_color(move || {
                                                            if active {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().card_foreground
                                                            }
                                                        }),
                                                )
                                        }))
                                }))
                        }))
                        // Concurrent probe results mapped back to TRUE URL indices
                        .child(dynamic(move || {
                            let probes = store.live_probe_results.get();
                            if probes.is_empty() {
                                return None;
                            }
                            let ch_urls = store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|x| x.urls.clone()))
                                .unwrap_or_default();
                            let matched = resolve_live_probe_indices(&ch_urls, &probes);
                            let card = view()
                                .p_4()
                                .gap_3()
                                .rounded(px(Radius::CARD))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text("并发测速结果（按首包耗时升序）")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .children(matched.into_iter().map(|(true_idx, r)| {
                                    let badge = StatusBadgeKind::Latency {
                                        ms: if r.reachable { r.latency_ms } else { None },
                                        error: if r.reachable {
                                            None
                                        } else {
                                            Some(r.error.unwrap_or_else(|| "error".into()))
                                        },
                                    };
                                    let reachable = r.reachable;
                                    let tid = format!("desktop-probe-result-{true_idx}");
                                    button()
                                        .test_id(&tid)
                                        .disabled(!reachable)
                                        .min_h(px(40.0))
                                        .px_3()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().muted)
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .on_press(move || {
                                            if reachable {
                                                store.switch_live_line_to(true_idx);
                                            }
                                        })
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .child(
                                                    text(format!("线路 {}", true_idx + 1))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .tabular_nums()
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    text(safe_url_summary(&r.url, 44))
                                                        .text_xs()
                                                        .number_of_lines(1)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                        .child(status_badge(badge))
                                }));
                            Some(card)
                        })),
                )
            },
        ))
}

fn live_sidebar_panel(store: AppStore, _overlay: bool) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let now_ts = store.live_epg_query_ts.get();
        let is_demo = store.live_epg_is_demo.get();

        let side = view()
            .w(px(304.0))
            .h_full()
            .flex_shrink_0()
            .p(px(16.0))
            .gap(px(12.0))
            .rounded(px(Radius::DOCK))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("频道与节目单")
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        button()
                            .accessibility_label("收起频道栏")
                            .tooltip(ui_tooltip("收起频道栏"))
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(Radius::BADGE))
                            .items_center()
                            .justify_center()
                            .on_press(move || store.live_sidebar_open.set(false))
                            .child(app_icon(AppIcon::Close, 15.0, IconColors::muted(is_dark))),
                    ),
            )
            // Live source switcher when repo provides multiple IPTV playlists (FongMi parity)
            .child(dynamic(move || {
                let sources = store.live_sources.get();
                if sources.len() <= 1 {
                    return None;
                }
                let active_idx = store.active_live_source_index.get();
                Some(
                    scroll()
                        .horizontal()
                        .child(view().flex_row().gap(px(6.0)).children(
                            sources.into_iter().enumerate().map(move |(i, src)| {
                                let selected = i == active_idx;
                                button()
                                    .test_id(&format!("desktop-live-source-{i}"))
                                    .h(px(28.0))
                                    .px_2()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || {
                                        if selected {
                                            theme().accent
                                        } else {
                                            theme().muted
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if selected {
                                            theme().primary.opacity(0.6)
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .cursor_pointer()
                                    .on_press(move || store.select_live_source_index(i))
                                    .child(
                                        text(src.name)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if selected {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    )
                            }),
                        )),
                )
            }))
            // EPG Current + Next + real clamped progress bar placed directly under header
            // so sparse channel lists NEVER create a huge empty chasm above EPG!
            .child(dynamic(move || {
                let curr = store.live_epg_current.get();
                let next = store.live_epg_next.get();
                let progress = curr.as_ref().and_then(|p| epg_progress_ratio(p, now_ts));
                view()
                    .p_3()
                    .gap_2()
                    .rounded(px(Radius::CONTROL))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(curr.as_ref().and_then(|e| {
                                let range = format_epg_time_range(e, is_demo);
                                (!range.is_empty()).then(|| {
                                    text(range)
                                        .text_xs()
                                        .tabular_nums()
                                        .flex_shrink_0()
                                        .text_color(move || theme().primary)
                                })
                            }))
                            .child(
                                text(
                                    curr.as_ref()
                                        .map(|e| format!("正在播出：{}", e.title))
                                        .unwrap_or_else(|| "正在播出：暂无节目单".to_string()),
                                )
                                .test_id("live-epg-current")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .number_of_lines(1)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_color(move || theme().foreground),
                            ),
                    )
                    .child(progress.map(|pct| {
                        view()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().border)
                            .overflow_hidden()
                            .child(
                                view()
                                    .h_full()
                                    .w(relative(pct))
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().primary),
                            )
                    }))
                    .child(
                        view()
                            .test_id("desktop-live-epg-next")
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(next.as_ref().and_then(|e| {
                                let range = format_epg_time_range(e, is_demo);
                                (!range.is_empty()).then(|| {
                                    text(range)
                                        .text_xs()
                                        .tabular_nums()
                                        .flex_shrink_0()
                                        .text_color(move || theme().muted_foreground)
                                })
                            }))
                            .child(
                                text(
                                    next.as_ref()
                                        .map(|e| format!("即将播出：{}", e.title))
                                        .unwrap_or_else(|| "即将播出：暂无预告".to_string()),
                                )
                                .test_id("live-epg-next")
                                .text_xs()
                                .number_of_lines(1)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_color(move || theme().muted_foreground),
                            ),
                    )
            }))
            // Groups strip (pins `★ 收藏` first whenever user has favorited channels — Apple HIG Live Viewing)
            .child(dynamic(move || {
                let groups = store.live_groups.get();
                let fav_count = store.live_favorite_channels.with(Vec::len);
                let active = store.active_live_group.get();
                let fav_selected = active == LIVE_FAVORITES_GROUP;
                scroll().horizontal().child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child((fav_count > 0).then(|| {
                            button()
                                .test_id("live-group-favorites")
                                .h(px(34.0))
                                .px_3()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .rounded(px(Radius::PILL))
                                .border_1()
                                .border_color(move || {
                                    if fav_selected {
                                        theme().primary
                                    } else {
                                        theme().border
                                    }
                                })
                                .bg(move || {
                                    if fav_selected {
                                        theme().primary
                                    } else {
                                        theme().card
                                    }
                                })
                                .cursor_pointer()
                                .on_press(move || {
                                    store.select_live_group(LIVE_FAVORITES_GROUP.to_string());
                                })
                                .child(
                                    text(format!("{LIVE_FAVORITES_GROUP} ({fav_count})"))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .number_of_lines(1)
                                        .text_color(move || {
                                            if fav_selected {
                                                theme().primary_foreground
                                            } else {
                                                theme().card_foreground
                                            }
                                        }),
                                )
                        }))
                        .children(groups.into_iter().enumerate().map(move |(idx, g)| {
                            let name = g.name.clone();
                            let selected = name == active;
                            let tid = format!("live-group-{idx}");
                            let click_name = name.clone();
                            button()
                                .test_id(&tid)
                                .h(px(34.0))
                                .px_3()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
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
                                        theme().primary
                                    } else {
                                        theme().card
                                    }
                                })
                                .cursor_pointer()
                                .on_press(move || {
                                    store.select_live_group(click_name.clone());
                                })
                                .child(
                                    text(name)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(move || {
                                            if selected {
                                                theme().primary_foreground
                                            } else {
                                                theme().card_foreground
                                            }
                                        }),
                                )
                        })),
                )
            }))
            // Channel list
            .child(scroll().flex_1().child(dynamic(move || {
                let groups = store.live_groups.get();
                let active_group = store.active_live_group.get();
                let active_ch_name = store
                    .active_live_channel
                    .with(|c| c.as_ref().map(|ch| ch.name.clone()));

                let channels = if active_group == LIVE_FAVORITES_GROUP {
                    store.favorite_live_channel_list()
                } else {
                    groups
                        .into_iter()
                        .find(|g| g.name == active_group)
                        .map(|g| g.channels)
                        .unwrap_or_default()
                };

                if channels.is_empty() {
                    return view()
                        .p_4()
                        .items_center()
                        .gap_3()
                        .child(icon_empty_box(AppIcon::Shared(TvIcon::Live), is_dark, 44.0))
                        .child(
                            text("请导入含直播源的订阅或拖入 M3U")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element();
                }

                view()
                    .gap(px(6.0))
                    .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                        let is_curr = active_ch_name.as_deref() == Some(ch.name.as_str());
                        let is_fav = store.is_live_favorite(&ch.name);
                        let tid = format!("live-channel-{idx}");
                        let fav_tid = format!("live-fav-channel-{idx}");
                        let label = ch.name.clone();
                        let fav_name = ch.name.clone();
                        let lines_badge = format!("{}线", ch.urls.len());
                        view()
                            .h(px(46.0))
                            .px(px(10.0))
                            .rounded(px(Radius::CONTROL))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .overflow_hidden()
                            .bg(move || {
                                if is_curr {
                                    theme().accent
                                } else {
                                    theme().card
                                }
                            })
                            .border_1()
                            .border_color(move || {
                                if is_curr {
                                    theme().primary.opacity(0.55)
                                } else {
                                    theme().border
                                }
                            })
                            .child(
                                button()
                                    .test_id(&tid)
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h_full()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_press(move || store.select_live_channel(ch.clone()))
                                    .child(
                                        text(format!("{:02}", idx + 1))
                                            .flex_shrink_0()
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        text(label)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_sm()
                                            .font_weight(if is_curr {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if is_curr {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().card_foreground
                                                }
                                            }),
                                    )
                                    .child(
                                        text(lines_badge)
                                            .flex_shrink_0()
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(is_curr.then(|| {
                                        view().flex_shrink_0().child(app_icon(
                                            AppIcon::Shared(TvIcon::Check),
                                            14.0,
                                            IconColors::primary(is_dark),
                                        ))
                                    })),
                            )
                            .child(
                                button()
                                    .test_id(&fav_tid)
                                    .accessibility_label(if is_fav {
                                        "取消收藏频道"
                                    } else {
                                        "收藏频道"
                                    })
                                    .tooltip(ui_tooltip(if is_fav {
                                        "取消收藏频道"
                                    } else {
                                        "收藏到常用频道"
                                    }))
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .flex_shrink_0()
                                    .rounded(px(Radius::BADGE))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(move || theme().secondary))
                                    .active(|s| s.scale(0.90))
                                    .on_press(move || store.toggle_live_favorite(fav_name.clone()))
                                    .child(app_icon(
                                        if is_fav {
                                            AppIcon::FavoriteFilled
                                        } else {
                                            AppIcon::Shared(TvIcon::Favorite)
                                        },
                                        14.0,
                                        if is_fav {
                                            IconColors::primary(is_dark)
                                        } else {
                                            IconColors::muted(is_dark)
                                        },
                                    )),
                            )
                    }))
                    .into_element()
            })));

        apply_liquid_glass(side, GlassKind::Sidebar, cfg)
    })
}
