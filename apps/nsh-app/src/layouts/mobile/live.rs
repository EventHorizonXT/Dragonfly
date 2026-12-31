//! Mobile Live IPTV view (spec §3.5):
//! - Portrait: 16:9 live stage (`LIVE` pill, `mobile-live-channel-name`, probe, landscape),
//!   EPG current + next (`mobile-live-epg-next`) + REAL clamped progress bar,
//!   backup line switcher (`mobile-live-line-status`, `mobile-live-line-{i}`), probe results
//!   (`mobile-probe-result-{i}` matched to TRUE URL index), group chips, and channel rows clearing Dock.
//! - Landscape: full-bleed stage + right-edge slide-over Liquid Glass drawer (`mobile-live-drawer`)
//!   switching between `频道` and `节目单与线路`.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::player::{ios_options, return_to_custom_hud};
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    epg_progress_ratio, format_epg_time_range, icon_empty_box, resolve_live_probe_indices,
    safe_url_summary,
};
use crate::components::native_video_surface_live;
use crate::design::{
    GlassConfig, GlassKind, Radius, StatusBadgeKind, apply_liquid_glass, hit_slop_touch,
    is_store_dark, status_badge,
};
use crate::state::{AppStore, LIVE_FAVORITES_GROUP};

#[derive(Clone, Copy, PartialEq)]
struct MobileLiveStageRect {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radius: f32,
}

fn compute_mobile_live_stage_rect(
    store: AppStore,
    win_w: Signal<f32>,
    win_h: Signal<f32>,
) -> MobileLiveStageRect {
    let w = win_w.get().max(280.0);
    let h = win_h.get().max(280.0);
    if store.mobile_landscape.get() {
        return MobileLiveStageRect {
            left: 0.0,
            top: 0.0,
            width: w,
            height: h,
            radius: 0.0,
        };
    }
    let top_inset = safe_area().top.0;
    let bottom_inset = safe_area().bottom.0;
    let is_tablet = w >= 740.0 && h >= 540.0;
    if is_tablet {
        let rail_w = if w >= 1000.0 { 340.0 } else { 296.0 };
        let pad = 20.0;
        let gap = 16.0;
        let stage_w = (w - rail_w - pad * 2.0 - gap).max(320.0);
        let stage_h = (stage_w * 9.0 / 16.0)
            .min((h - top_inset - bottom_inset - 96.0) * 0.68)
            .max(220.0)
            .round();
        MobileLiveStageRect {
            left: pad,
            top: top_inset + 68.0,
            width: stage_w,
            height: stage_h,
            radius: Radius::CARD,
        }
    } else {
        let stage_h = (w * 9.0 / 16.0).min((h - top_inset) * 0.56).round();
        MobileLiveStageRect {
            left: 0.0,
            top: top_inset,
            width: w,
            height: stage_h,
            radius: 0.0,
        }
    }
}

pub fn mobile_live_view(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);
    let win_h = signal(844.0f32);
    let stage_rect = computed(move || compute_mobile_live_stage_rect(store, win_w, win_h));

    view()
        .relative()
        .flex_1()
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
        // 1. Portrait / iPad Split surrounding content (channel list, EPG, probes)
        .child(when(
            move || !store.mobile_landscape.get(),
            move || {
                dynamic(move || {
                    let w = win_w.get().max(280.0);
                    let h = win_h.get().max(280.0);
                    let is_tablet = w >= 740.0 && h >= 540.0;
                    if is_tablet {
                        tablet_split_live_chrome(store, w, h).into_element()
                    } else {
                        phone_portrait_live_chrome(store, w, h).into_element()
                    }
                })
            },
        ))
        // 2. SINGLE PERSISTENT LIVE VIDEO STAGE — NEVER unmounted across Portrait <-> iPad Split <-> Fullscreen!
        .child(
            view()
                .absolute()
                .left(move || px(stage_rect.get().left))
                .top(move || px(stage_rect.get().top))
                .w(move || px(stage_rect.get().width))
                .h(move || px(stage_rect.get().height))
                .rounded(move || px(stage_rect.get().radius))
                .overflow_hidden()
                .bg(rgb(0x050507))
                // THE ONE AND ONLY PERSISTENT NATIVE VIDEO SURFACE (live-scoped so standby never leaks VOD)
                .child(native_video_surface_live(store))
                // Portrait / iPad stage overlay
                .child(when(
                    move || !store.ios_native_pip_controls.get() && !store.mobile_landscape.get(),
                    move || live_stage_portrait_overlay(store),
                ))
                // Fullscreen landscape overlay & drawer
                .child(when(
                    move || !store.ios_native_pip_controls.get() && store.mobile_landscape.get(),
                    move || landscape_live_overlay(store, win_w),
                ))
                .child(when(store.ios_native_pip_controls, move || {
                    return_to_custom_hud(store)
                })),
        )
}

fn live_stage_portrait_overlay(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .pt(px(12.0))
        .pb(px(12.0))
        .pl(move || px(12.0 + safe_area().left.0))
        .pr(move || px(12.0 + safe_area().right.0))
        .justify_between()
        // Apple HIG Live Viewing Apps: instant channel-switch confirmation capsule
        .child(dynamic(move || {
            let banner = store.live_switching_banner.get()?;
            Some(
                view()
                    .test_id("mobile-live-switching-pill")
                    .absolute()
                    .bottom(px(34.0))
                    .left_0()
                    .right_0()
                    .items_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px(px(12.0))
                            .py(px(5.0))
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
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(dynamic(move || {
                            if store.player_is_live.get() {
                                status_badge(StatusBadgeKind::Live).into_element()
                            } else {
                                view()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(rgba(0xffffff22))
                                    .child(
                                        text("待机")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0xd4d4dc)),
                                    )
                                    .into_element()
                            }
                        }))
                        .child(
                            text(move || {
                                store
                                    .active_live_channel
                                    .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                    .unwrap_or_else(|| "请选择直播频道".to_string())
                            })
                            .test_id("mobile-live-channel-name")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .number_of_lines(1)
                            .text_color(white()),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            button()
                                .test_id("mobile-live-autoplay-toggle")
                                .accessibility_label(move || {
                                    Some(SharedString::from(if store.live_auto_play.get() {
                                        "进入直播自动播放：已开启"
                                    } else {
                                        "进入直播自动播放：已关闭"
                                    }))
                                })
                                .h(px(44.0))
                                .px_3()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .rounded(px(Radius::PILL))
                                .bg(move || {
                                    if store.live_auto_play.get() {
                                        rgba(0x10b98133).to_hsla()
                                    } else {
                                        rgba(0xffffff22).to_hsla()
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if store.live_auto_play.get() {
                                        rgba(0x34d39966).to_hsla()
                                    } else {
                                        rgba(0xffffff26).to_hsla()
                                    }
                                })
                                .on_press(move || {
                                    store.set_live_auto_play(!store.live_auto_play.get_untracked())
                                })
                                .child(
                                    text(move || {
                                        if store.live_auto_play.get() {
                                            "自动播:开"
                                        } else {
                                            "自动播:关"
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(1)
                                    .text_color(white()),
                                ),
                        )
                        .child(
                            button()
                                .test_id("mobile-live-probe")
                                .accessibility_label("测速")
                                .h(px(44.0))
                                .px_3()
                                .flex_shrink_0()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .overflow_hidden()
                                .rounded(px(Radius::PILL))
                                .bg(rgba(0xffffff22))
                                .on_press(move || store.probe_active_live_channel())
                                .child(app_icon(AppIcon::Shared(TvIcon::Wifi), 14.0, "#FFFFFF"))
                                .child(
                                    text(move || {
                                        if store.live_probe_pending.get() {
                                            "测速中"
                                        } else {
                                            "测速"
                                        }
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .text_color(white()),
                                ),
                        )
                        .child(
                            button()
                                .test_id("mobile-live-landscape")
                                .accessibility_label("横屏")
                                .h(px(44.0))
                                .px_3()
                                .flex_shrink_0()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .overflow_hidden()
                                .rounded(px(Radius::PILL))
                                .bg(move || theme().primary)
                                .active(|s| s.scale(0.95).opacity(0.88))
                                .on_press(move || store.set_mobile_landscape(true))
                                .child(app_icon(
                                    AppIcon::Shared(TvIcon::Maximize),
                                    14.0,
                                    if is_store_dark(store) {
                                        "#06111E"
                                    } else {
                                        "#FFFFFF"
                                    },
                                ))
                                .child(
                                    text("横屏")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        ),
                ),
        )
        // HIG-60: Separate standby / paused state from transient buffering!
        .child(when(
            move || {
                !store.player_is_live.get()
                    || matches!(
                        store.player_state.get(),
                        core_player::PlayerState::Paused
                            | core_player::PlayerState::Error(_)
                            | core_player::PlayerState::Idle
                    )
            },
            move || {
                dynamic(move || {
                    let is_live_active = store.player_is_live.get();
                    let ch_name = store
                        .active_live_channel
                        .with(|c| c.as_ref().map(|ch| ch.name.clone()));
                    let show_standby_play = !is_live_active && ch_name.is_some();
                    view()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            text(
                                ch_name
                                    .clone()
                                    .unwrap_or_else(|| "请选择直播频道".to_string()),
                            )
                            .text_size(px(20.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(white()),
                        )
                        .child(show_standby_play.then(|| {
                            button()
                                .test_id("mobile-live-manual-play")
                                .accessibility_label("播放当前频道")
                                .h(px(44.0))
                                .px(px(20.0))
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .rounded(px(Radius::PILL))
                                .bg(rgb(0x4a9eff))
                                .on_press(move || store.play_active_live_channel())
                                .child(app_icon(AppIcon::Shared(TvIcon::Play), 14.0, "#06111E"))
                                .child(
                                    text("点击开始播放")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x06111e)),
                                )
                        }))
                        .into_element()
                })
            },
        ))
        // HIG-60 & R2-HIG-12: Subtle non-blocking buffering pill shown only after sustained (>=380ms) buffering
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
            },
            move || {
                view()
                    .test_id("mobile-live-buffering-pill")
                    .self_center()
                    .px_3()
                    .py(px(6.0))
                    .rounded(px(Radius::PILL))
                    .bg(rgba(0x0c111de6))
                    .border_1()
                    .border_color(rgba(0xffffff26))
                    .child(
                        text("正在缓冲...")
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(white()),
                    )
            },
        ))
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
                    .unwrap_or_else(|| "正在播出：暂无节目单".to_string())
            })
            .text_xs()
            .number_of_lines(1)
            .text_color(rgb(0xd4d4dc)),
        )
}

fn tablet_split_live_chrome(store: AppStore, w: f32, h: f32) -> impl IntoElement {
    let top_inset = safe_area().top.0;
    let bottom_inset = safe_area().bottom.0;
    let is_dark = is_store_dark(store);
    let rail_w = if w >= 1000.0 { 340.0 } else { 296.0 };
    let pad = 20.0;
    let gap = 16.0;
    let stage_w = (w - rail_w - pad * 2.0 - gap).max(320.0);
    let stage_h = (stage_w * 9.0 / 16.0)
        .min((h - top_inset - bottom_inset - 96.0) * 0.68)
        .max(220.0)
        .round();

    view()
        .flex_1()
        .flex_row()
        .pt(px(top_inset + 68.0))
        .pb(px(bottom_inset + 20.0))
        .px(px(pad))
        .gap(px(gap))
        // Left: transparent spacer matching persistent video stage + EPG & Probe results below
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(14.0))
                .child(view().h(px(stage_h)).pointer_events(PointerEvents::None))
                .child(scroll().flex_1().child(live_epg_and_probes(store))),
        )
        // Right: Channel groups + Channel directory rail
        .child(
            view()
                .w(px(rail_w))
                .flex_shrink_0()
                .p(px(14.0))
                .gap(px(10.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    text("频道列表")
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(live_groups_strip(store))
                .child(scroll().flex_1().child(live_channels_list(store, is_dark))),
        )
}

fn phone_portrait_live_chrome(store: AppStore, w: f32, h: f32) -> impl IntoElement {
    let top_inset = safe_area().top.0;
    let bottom_inset = safe_area().bottom.0;
    let is_dark = is_store_dark(store);
    let stage_h = (w * 9.0 / 16.0).min((h - top_inset) * 0.56).round();

    view()
        .flex_1()
        .child(
            view()
                .h(px(top_inset + stage_h))
                .bg(rgb(0x000000))
                .pointer_events(PointerEvents::None),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .px(px(16.0))
                    .pt(px(12.0))
                    .pb(px(bottom_inset + 12.0 + 64.0 + 20.0))
                    .gap(px(12.0))
                    .child(live_epg_and_probes(store))
                    .child(live_groups_strip(store))
                    .child(live_channels_list(store, is_dark)),
            ),
        )
}

fn live_epg_and_probes(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let is_demo = store.live_epg_is_demo.get();
        let now_ts = store.live_epg_query_ts.get();
        let curr_epg = store.live_epg_current.get();
        let next_epg = store.live_epg_next.get();
        let progress = curr_epg
            .as_ref()
            .and_then(|p| epg_progress_ratio(p, now_ts));
        let ch_urls = store
            .active_live_channel
            .with(|c| c.as_ref().map(|x| x.urls.clone()))
            .unwrap_or_default();
        let cur_line = store.tv_live_line_index.get();
        let probes = store.live_probe_results.get();

        view()
            .gap(px(12.0))
            .child(store.supports_ios_native_controls().then(|| {
                ios_options(
                    store,
                    "mobile-live-ios-native-pip",
                    "mobile-live-background-playback",
                    false,
                )
            }))
            // EPG Card + backup stream line switchers
            .child(
                view()
                    .p_3()
                    .gap(px(8.0))
                    .rounded(px(Radius::CONTROL))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                text(
                                    curr_epg
                                        .as_ref()
                                        .map(|e| {
                                            let range = format_epg_time_range(e, is_demo);
                                            if range.is_empty() {
                                                format!("正在播出：{}", e.title)
                                            } else {
                                                format!("正在播出：{range} {}", e.title)
                                            }
                                        })
                                        .unwrap_or_else(|| "暂无节目单".to_string()),
                                )
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .number_of_lines(1)
                                .flex_1()
                                .text_color(move || theme().foreground),
                            )
                            .child(
                                text(if ch_urls.is_empty() {
                                    "无可用线路".to_string()
                                } else {
                                    format!(
                                        "线路 {}/{}",
                                        cur_line.min(ch_urls.len() - 1) + 1,
                                        ch_urls.len()
                                    )
                                })
                                .test_id("mobile-live-line-status")
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().accent_foreground),
                            ),
                    )
                    .child(progress.map(|pct| {
                        view()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().border)
                            .overflow_hidden()
                            .child(view().h_full().w(relative(pct)).bg(move || theme().primary))
                    }))
                    .child(
                        text(
                            next_epg
                                .as_ref()
                                .map(|e| {
                                    let range = format_epg_time_range(e, is_demo);
                                    if range.is_empty() {
                                        format!("即将播出：{}", e.title)
                                    } else {
                                        format!("即将播出：{range} {}", e.title)
                                    }
                                })
                                .unwrap_or_else(|| "即将播出：暂无预告".to_string()),
                        )
                        .test_id("mobile-live-epg-next")
                        .text_xs()
                        .number_of_lines(1)
                        .text_color(move || theme().muted_foreground),
                    )
                    .child((ch_urls.len() > 1).then(|| {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(8.0))
                            .children((0..ch_urls.len()).map(move |i| {
                                let active = i == cur_line;
                                button()
                                    .test_id(&format!("mobile-live-line-{i}"))
                                    .selected(active)
                                    .h(px(44.0))
                                    .px_3()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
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
                                            theme().muted
                                        }
                                    })
                                    .on_press(move || store.switch_live_line_to(i))
                                    .child(
                                        text(format!("线路 {}", i + 1))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if active {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            }),
                                    )
                            }))
                    })),
            )
            // Probe results matched back to TRUE URL indices
            .child((!probes.is_empty()).then(|| {
                let matched = resolve_live_probe_indices(&ch_urls, &probes);
                view()
                    .p_3()
                    .gap(px(6.0))
                    .rounded(px(Radius::CONTROL))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("测速结果（点击切换）")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .children(matched.into_iter().map(|(true_idx, r)| {
                        let reachable = r.reachable;
                        let badge = StatusBadgeKind::Latency {
                            ms: if reachable { r.latency_ms } else { None },
                            error: if reachable {
                                None
                            } else {
                                Some(r.error.unwrap_or_else(|| "err".into()))
                            },
                        };
                        button()
                            .test_id(&format!("mobile-probe-result-{true_idx}"))
                            .disabled(!reachable)
                            .min_h(px(44.0))
                            .px_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .on_press(move || {
                                if reachable {
                                    store.switch_live_line_to(true_idx);
                                }
                            })
                            .child(
                                text(format!(
                                    "线路 {} · {}",
                                    true_idx + 1,
                                    safe_url_summary(&r.url, 22)
                                ))
                                .text_xs()
                                .number_of_lines(1)
                                .flex_1()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(status_badge(badge))
                    }))
            }))
    })
}

fn live_groups_strip(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let groups = store.live_groups.get();
        if groups.is_empty() {
            return None;
        }
        let fav_count = store.live_favorite_channels.with(Vec::len);
        let active = store.active_live_group.get();
        let fav_selected = active == LIVE_FAVORITES_GROUP;
        Some(
            scroll().horizontal().child(
                view()
                    .flex_row()
                    .gap(px(8.0))
                    .child((fav_count > 0).then(|| {
                        button()
                            .test_id("mobile-live-group-favorites")
                            .selected(fav_selected)
                            .min_w(px(44.0))
                            .h(px(44.0))
                            .px_3()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded(px(Radius::PILL))
                            .bg(move || {
                                if fav_selected {
                                    theme().primary
                                } else {
                                    theme().card
                                }
                            })
                            .border_1()
                            .border_color(move || {
                                if fav_selected {
                                    theme().primary
                                } else {
                                    theme().border
                                }
                            })
                            .on_press(move || {
                                store.select_live_group(LIVE_FAVORITES_GROUP.to_string())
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
                                            theme().foreground
                                        }
                                    }),
                            )
                    }))
                    .children(groups.into_iter().enumerate().map(move |(i, g)| {
                        let selected = g.name == active;
                        let click_n = g.name.clone();
                        button()
                            .test_id(&format!("mobile-live-group-{i}"))
                            .selected(selected)
                            .min_w(px(44.0))
                            .h(px(44.0))
                            .px_3()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded(px(Radius::PILL))
                            .bg(move || {
                                if selected {
                                    theme().primary
                                } else {
                                    theme().card
                                }
                            })
                            .border_1()
                            .border_color(move || {
                                if selected {
                                    theme().primary
                                } else {
                                    theme().border
                                }
                            })
                            .on_press(move || store.select_live_group(click_n.clone()))
                            .child(
                                text(g.name)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(1)
                                    .text_color(move || {
                                        if selected {
                                            theme().primary_foreground
                                        } else {
                                            theme().foreground
                                        }
                                    }),
                            )
                    })),
            ),
        )
    })
}

fn live_channels_list(store: AppStore, is_dark: bool) -> impl IntoElement {
    dynamic(move || {
        let groups = store.live_groups.get();
        let active_g = store.active_live_group.get();
        let active_ch = store
            .active_live_channel
            .with(|c| c.as_ref().map(|x| x.name.clone()));
        let channels = if active_g == LIVE_FAVORITES_GROUP {
            store.favorite_live_channel_list()
        } else {
            groups
                .into_iter()
                .find(|g| g.name == active_g)
                .map(|g| g.channels)
                .unwrap_or_default()
        };
        if channels.is_empty() {
            return view()
                .p_5()
                .items_center()
                .gap_3()
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(icon_empty_box(AppIcon::Shared(TvIcon::Live), is_dark, 48.0))
                .child(
                    text("暂无直播频道，请先导入订阅")
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .into_element();
        }
        view()
            .gap(px(8.0))
            .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                let is_curr = active_ch.as_deref() == Some(ch.name.as_str());
                let is_fav = store.is_live_favorite(&ch.name);
                let name = ch.name.clone();
                let fav_name = ch.name.clone();
                let lines = format!("{}线", ch.urls.len());
                view()
                    .h(px(52.0))
                    .pl(px(14.0))
                    .pr(px(10.0))
                    .rounded(px(Radius::CONTROL))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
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
                            .test_id(&format!("mobile-live-ch-{idx}"))
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .on_press(move || store.select_live_channel(ch.clone()))
                            .child(
                                text(format!("{:02}", idx + 1))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                text(name)
                                    .flex_1()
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
                                text(lines)
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(is_curr.then(|| {
                                app_icon(
                                    AppIcon::Shared(TvIcon::Check),
                                    15.0,
                                    IconColors::primary(is_dark),
                                )
                            })),
                    )
                    .child(
                        button()
                            .test_id(&format!("mobile-live-fav-{idx}"))
                            .accessibility_label(if is_fav {
                                "取消收藏频道"
                            } else {
                                "收藏频道"
                            })
                            .w(px(44.0))
                            .h(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(Radius::BADGE))
                            .items_center()
                            .justify_center()
                            .active(|s| s.scale(0.90))
                            .on_press(move || store.toggle_live_favorite(fav_name.clone()))
                            .child(app_icon(
                                if is_fav {
                                    AppIcon::FavoriteFilled
                                } else {
                                    AppIcon::Shared(TvIcon::Favorite)
                                },
                                15.0,
                                if is_fav {
                                    IconColors::primary(is_dark)
                                } else {
                                    IconColors::muted(is_dark)
                                },
                            )),
                    )
            }))
            .into_element()
    })
}

fn landscape_live_overlay(store: AppStore, win_w: Signal<f32>) -> impl IntoElement {
    let drawer_tab = signal("channels");
    let hud_visible = signal(true);
    let hud_nonce = signal(0u64);

    let flash_hud = move || {
        hud_visible.set(true);
        let token = hud_nonce.get_untracked().wrapping_add(1);
        hud_nonce.set(token);
        set_timeout(std::time::Duration::from_secs(5), move || {
            if hud_nonce.get_untracked() == token && !store.mobile_live_drawer_open.get_untracked()
            {
                hud_visible.set(false);
            }
        });
    };
    // Schedule initial 5s auto-hide on entering landscape live view.
    flash_hud();

    view()
        .test_id("mobile-live-landscape")
        .absolute()
        .inset_0()
        // Tap stage to toggle HUD (Apple HIG Live Viewing Deference)
        .child(view().absolute().inset_0().on_press(move || {
            let next = !hud_visible.get_untracked();
            hud_visible.set(next);
            if next {
                flash_hud();
            }
        }))
        .child(when(hud_visible, move || {
            dynamic(move || {
                let insets = safe_area();
                view()
                    .absolute()
                    .inset_0()
                    .pointer_events(PointerEvents::BoxNone)
                    .pl(px(insets.left.0 + 12.0))
                    .pr(px(insets.right.0 + 12.0))
                    .pt(px(insets.top.0 + 12.0))
                    .pb(px(insets.bottom.0 + 12.0))
                    .justify_between()
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .pointer_events(PointerEvents::BoxNone)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        button()
                                            .test_id("mobile-live-exit-ls")
                                            .hit_slop(hit_slop_touch())
                                            .h(px(44.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::PILL))
                                            .bg(rgba(0x09090ba8))
                                            .border_1()
                                            .border_color(rgba(0xffffff26))
                                            .on_press(move || {
                                                store.mobile_live_drawer_open.set(false);
                                                store.set_mobile_landscape(false);
                                            })
                                            .child(app_icon(
                                                AppIcon::ExitFullscreen,
                                                16.0,
                                                "#FFFFFF",
                                            ))
                                            .child(
                                                text("退出横屏")
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(white()),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("mobile-live-flip-orientation")
                                            .accessibility_label("翻转横屏方向")
                                            .hit_slop(hit_slop_touch())
                                            .h(px(44.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(5.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::PILL))
                                            .bg(rgba(0x09090ba8))
                                            .border_1()
                                            .border_color(rgba(0xffffff26))
                                            .on_press(move || {
                                                store.flip_mobile_landscape_side();
                                                flash_hud();
                                            })
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Refresh),
                                                15.0,
                                                "#FFFFFF",
                                            ))
                                            .child(
                                                text("翻转")
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(white()),
                                            ),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("mobile-btn-live-drawer")
                                    .hit_slop(hit_slop_touch())
                                    .h(px(44.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.0))
                                    .overflow_hidden()
                                    .rounded(px(Radius::PILL))
                                    .bg(rgb(0x4a9eff))
                                    .on_press(move || {
                                        store.mobile_live_drawer_open.update(|v| *v = !*v);
                                        flash_hud();
                                    })
                                    .child(app_icon(AppIcon::Shared(TvIcon::Menu), 16.0, "#06111E"))
                                    .child(
                                        text("频道")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0x06111e)),
                                    ),
                            ),
                    )
                    .child(store.supports_ios_native_controls().then(|| {
                        ios_options(
                            store,
                            "mobile-live-ios-native-pip",
                            "mobile-live-background-playback",
                            true,
                        )
                    }))
                    // HIG-60: Landscape center overlay only for standby / paused, not short buffers
                    .child(when(
                        move || {
                            !store.mobile_live_drawer_open.get()
                                && (!store.player_is_live.get()
                                    || matches!(
                                        store.player_state.get(),
                                        core_player::PlayerState::Paused
                                            | core_player::PlayerState::Error(_)
                                            | core_player::PlayerState::Idle
                                    ))
                        },
                        move || {
                            view()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    text(move || {
                                        store
                                            .active_live_channel
                                            .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                            .unwrap_or_default()
                                    })
                                    .text_size(px(28.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white()),
                                )
                                // M04: Keep labeled Play CTA in Mobile Live landscape standby!
                                .child(when(
                                    move || {
                                        !store.player_is_live.get()
                                            && store.active_live_channel.with(Option::is_some)
                                    },
                                    move || {
                                        button()
                                            .test_id("mobile-live-landscape-manual-play")
                                            .accessibility_label("播放当前频道")
                                            .hit_slop(hit_slop_touch())
                                            .h(px(44.0))
                                            .px(px(20.0))
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(rgb(0x4a9eff))
                                            .on_press(move || store.play_active_live_channel())
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Play),
                                                14.0,
                                                "#06111E",
                                            ))
                                            .child(
                                                text("点击开始播放")
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x06111e)),
                                            )
                                    },
                                ))
                        },
                    ))
                    // HIG-60 & R2-HIG-12: Lightweight landscape buffering pill shown only when drawer is closed
                    // AND live stream has sustained (>=380ms) buffering in PlayerState::Buffering.
                    .child(when(
                        move || {
                            !store.mobile_live_drawer_open.get()
                                && store.player_is_live.get()
                                && store.player_buffering_visible.get()
                                && matches!(
                                    store.player_state.get(),
                                    core_player::PlayerState::Buffering
                                )
                                && !store.player_stream_url.with(String::is_empty)
                        },
                        move || {
                            view()
                                .test_id("mobile-live-landscape-buffering-pill")
                                .self_center()
                                .px_3()
                                .py(px(6.0))
                                .rounded(px(Radius::PILL))
                                .bg(rgba(0x0c111de6))
                                .border_1()
                                .border_color(rgba(0xffffff26))
                                .pointer_events(PointerEvents::None)
                                .child(
                                    text("正在缓冲直播流...")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(white()),
                                )
                        },
                    ))
                    .child(when(
                        move || !store.mobile_live_drawer_open.get(),
                        move || {
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .gap(px(12.0))
                                .child(
                                    text(move || {
                                        store
                                            .live_epg_current
                                            .with(|p| {
                                                p.as_ref().map(|e| format!("正在播出：{}", e.title))
                                            })
                                            .unwrap_or_else(|| "暂无节目单".to_string())
                                    })
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .number_of_lines(1)
                                    .text_xs()
                                    .text_color(rgb(0xd4d4dc)),
                                )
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
                                    .flex_shrink_0()
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(rgb(0x7cc0ff)),
                                )
                        },
                    ))
            })
        }))
        // Close on an explicit selection. A pending autoplay or retry can finish
        // after the user opens the drawer and must not dismiss it.
        .child(when(store.mobile_live_drawer_open, move || {
            let close_drawer = move || {
                flash_hud();
                store.mobile_live_drawer_open.set(false);
            };
            view()
                .absolute()
                .inset_0()
                .z_index(45)
                .flex_row()
                .justify_end()
                .bg(rgba(0x00000055))
                .on_press(close_drawer)
                .child(dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let is_dark = cfg.is_dark;
                    let insets = safe_area();
                    let tab = drawer_tab.get();
                    let drawer_w = (win_w.get().max(280.0) * 0.78).min(320.0);
                    let drawer = view()
                        .test_id("mobile-live-drawer")
                        .w(px(drawer_w))
                        .h_full()
                        .pt(px(insets.top.0 + 12.0))
                        .pb(px(insets.bottom.0 + 12.0))
                        .pl(px(16.0))
                        .pr(px(insets.right.0 + 16.0))
                        .gap(px(10.0))
                        .on_press(|| {})
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("频道与节目单")
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    button()
                                        .test_id("mobile-close-live-drawer")
                                        .accessibility_label("关闭抽屉")
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().secondary)
                                        .items_center()
                                        .justify_center()
                                        .on_press(close_drawer)
                                        .child(app_icon(
                                            AppIcon::Close,
                                            16.0,
                                            IconColors::fg(is_dark),
                                        )),
                                ),
                        )
                        // Drawer tab switcher: 频道 / 节目单与线路 (44pt targets — HIG-18)
                        .child(
                            view()
                                .flex_row()
                                .gap(px(8.0))
                                .child(
                                    button()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .selected(tab == "channels")
                                        .h(px(44.0))
                                        .px_2()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || {
                                            if tab == "channels" {
                                                theme().accent
                                            } else {
                                                theme().muted
                                            }
                                        })
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || drawer_tab.set("channels"))
                                        .child(
                                            text("频道")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if tab == "channels" {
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
                                        .min_w(px(0.0))
                                        .selected(tab == "epg")
                                        .h(px(44.0))
                                        .px_2()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || {
                                            if tab == "epg" {
                                                theme().accent
                                            } else {
                                                theme().muted
                                            }
                                        })
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || drawer_tab.set("epg"))
                                        .child(
                                            text("节目单与线路")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if tab == "epg" {
                                                        theme().accent_foreground
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                }),
                                        ),
                                ),
                        )
                        .child(scroll().flex_1().child(if tab == "epg" {
                            let ch_urls = store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|x| x.urls.clone()))
                                .unwrap_or_default();
                            let cur_line = store.tv_live_line_index.get();
                            let curr = store.live_epg_current.get();
                            let next = store.live_epg_next.get();
                            let is_demo = store.live_epg_is_demo.get();
                            let probing = store.live_probe_pending.get();
                            let probes = store.live_probe_results.get();
                            let matched_probes = resolve_live_probe_indices(&ch_urls, &probes);
                            view()
                                .gap(px(10.0))
                                .child(
                                    view()
                                        .p_3()
                                        .gap(px(4.0))
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().card)
                                        .child(
                                            text(
                                                curr.as_ref()
                                                    .map(|e| {
                                                        let range =
                                                            format_epg_time_range(e, is_demo);
                                                        if range.is_empty() {
                                                            format!("正在播出：{}", e.title)
                                                        } else {
                                                            format!("正在播出：{range} {}", e.title)
                                                        }
                                                    })
                                                    .unwrap_or_else(|| "暂无节目单".to_string()),
                                            )
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(
                                                next.as_ref()
                                                    .map(|e| {
                                                        let range =
                                                            format_epg_time_range(e, is_demo);
                                                        if range.is_empty() {
                                                            format!("即将播出：{}", e.title)
                                                        } else {
                                                            format!("即将播出：{range} {}", e.title)
                                                        }
                                                    })
                                                    .unwrap_or_else(|| "暂无预告".to_string()),
                                            )
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("mobile-drawer-probe")
                                        .h(px(44.0))
                                        .px_3()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().primary)
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || store.probe_active_live_channel())
                                        .child(
                                            text(if probing {
                                                "线路测速中..."
                                            } else {
                                                "线路测速"
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().primary_foreground),
                                        ),
                                )
                                .child((!matched_probes.is_empty()).then(|| {
                                    view().gap(px(4.0)).children(matched_probes.into_iter().map(
                                        |(true_idx, r)| {
                                            let reachable = r.reachable;
                                            button()
                                                .test_id(&format!(
                                                    "mobile-drawer-probe-result-{true_idx}"
                                                ))
                                                .disabled(!reachable)
                                                .min_h(px(44.0))
                                                .px_2()
                                                .rounded(px(Radius::BADGE))
                                                .bg(move || theme().muted)
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .on_press(move || {
                                                    if reachable {
                                                        store.switch_live_line_to(true_idx);
                                                        close_drawer();
                                                    }
                                                })
                                                .child(
                                                    text(format!("线路 {}", true_idx + 1))
                                                        .text_xs()
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(status_badge(StatusBadgeKind::Latency {
                                                    ms: if reachable { r.latency_ms } else { None },
                                                    error: if reachable {
                                                        None
                                                    } else {
                                                        Some(
                                                            r.error.unwrap_or_else(|| "err".into()),
                                                        )
                                                    },
                                                }))
                                        },
                                    ))
                                }))
                                .child(view().gap(px(6.0)).children((0..ch_urls.len()).map(
                                    move |i| {
                                        let active = i == cur_line;
                                        button()
                                            .min_h(px(44.0))
                                            .px_3()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(
                                                move || {
                                                    if active {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
                                                },
                                            )
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .on_press(move || {
                                                store.switch_live_line_to(i);
                                                close_drawer();
                                            })
                                            .child(
                                                text(format!("线路 {}", i + 1))
                                                    .text_sm()
                                                    .tabular_nums()
                                                    .text_color(move || {
                                                        if active {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                            .child(active.then(|| {
                                                app_icon(
                                                    AppIcon::Shared(TvIcon::Check),
                                                    15.0,
                                                    IconColors::primary(is_dark),
                                                )
                                            }))
                                    },
                                )))
                                .into_element()
                        } else {
                            let groups = store.live_groups.get();
                            let active_g = store.active_live_group.get();
                            let fav_names = store.live_favorite_channels.get();
                            let channels = if active_g == LIVE_FAVORITES_GROUP {
                                store.favorite_live_channel_list()
                            } else {
                                groups
                                    .iter()
                                    .find(|g| g.name == active_g)
                                    .map(|g| g.channels.clone())
                                    .unwrap_or_default()
                            };
                            let has_favs = !fav_names.is_empty();
                            let fav_selected = active_g == LIVE_FAVORITES_GROUP;
                            view()
                                .gap(px(8.0))
                                .child(
                                    scroll().horizontal().child(
                                        view()
                                            .flex_row()
                                            .gap(px(6.0))
                                            .child(has_favs.then(|| {
                                                button()
                                                    .test_id("mobile-drawer-group-fav")
                                                    .selected(fav_selected)
                                                    .h(px(44.0))
                                                    .px_3()
                                                    .flex_shrink_0()
                                                    .overflow_hidden()
                                                    .rounded(px(Radius::PILL))
                                                    .bg(move || {
                                                        if fav_selected {
                                                            theme().primary
                                                        } else {
                                                            theme().card
                                                        }
                                                    })
                                                    .items_center()
                                                    .justify_center()
                                                    .on_press(move || {
                                                        store.select_live_group(
                                                            LIVE_FAVORITES_GROUP.to_string(),
                                                        )
                                                    })
                                                    .child(
                                                        text(format!(
                                                            "★ 收藏 ({})",
                                                            fav_names.len()
                                                        ))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .number_of_lines(1)
                                                        .text_color(move || {
                                                            if fav_selected {
                                                                theme().primary_foreground
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                    )
                                            }))
                                            .children(groups.into_iter().enumerate().map(
                                                move |(gi, g)| {
                                                    let selected = g.name == active_g;
                                                    let click_n = g.name.clone();
                                                    button()
                                                        .test_id(&format!(
                                                            "mobile-drawer-group-{gi}"
                                                        ))
                                                        .selected(selected)
                                                        .h(px(44.0))
                                                        .px_3()
                                                        .flex_shrink_0()
                                                        .overflow_hidden()
                                                        .rounded(px(Radius::PILL))
                                                        .bg(move || {
                                                            if selected {
                                                                theme().primary
                                                            } else {
                                                                theme().card
                                                            }
                                                        })
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            store.select_live_group(click_n.clone())
                                                        })
                                                        .child(
                                                            text(g.name)
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .number_of_lines(1)
                                                                .text_color(move || {
                                                                    if selected {
                                                                        theme().primary_foreground
                                                                    } else {
                                                                        theme().foreground
                                                                    }
                                                                }),
                                                        )
                                                },
                                            )),
                                    ),
                                )
                                .child(view().gap(px(6.0)).children(
                                    channels.into_iter().enumerate().map(move |(idx, ch)| {
                                        // Keep the group buttons mounted when autoplay completes.
                                        let current_name = ch.name.clone();
                                        let is_curr = computed(move || {
                                            store.active_live_channel.with(|c| {
                                                c.as_ref().is_some_and(|c| c.name == current_name)
                                            })
                                        });
                                        let name = ch.name.clone();
                                        button()
                                            .test_id(&format!("mobile-drawer-ch-{idx}"))
                                            .h(px(44.0))
                                            .px_3()
                                            .overflow_hidden()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || {
                                                if is_curr.get() {
                                                    theme().accent
                                                } else {
                                                    theme().card
                                                }
                                            })
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .on_press(move || {
                                                store.select_live_channel(ch.clone());
                                                close_drawer();
                                            })
                                            .child(
                                                text(name)
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_sm()
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        if is_curr.get() {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                            .child(when(
                                                move || is_curr.get(),
                                                move || {
                                                    app_icon(
                                                        AppIcon::Shared(TvIcon::Check),
                                                        14.0,
                                                        IconColors::primary(is_dark),
                                                    )
                                                },
                                            ))
                                    }),
                                ))
                                .into_element()
                        }));

                    apply_liquid_glass(drawer, GlassKind::Sidebar, cfg)
                }))
        }))
}
