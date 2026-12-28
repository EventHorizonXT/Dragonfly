//! Authentic FongMi TV Fullscreen Live IPTV View.
//!
//! Features:
//! - Unobstructed fullscreen live stage (center channel banner auto-hides when left drawer opens,
//!   eliminating overlap!)
//! - Direct remote controls when drawer is closed: `↑/↓` or `PgUp/PgDn` channel zap, `←/→` backup
//!   stream line switch, `0-9` direct numeric channel jump, `OK` opens 3-column drawer.
//! - Timed bottom info bar (channel #, name, active line `1/2`, current & next EPG).
//! - Full-height 3-column Left Drawer: `分组` | `频道列表` | `EPG 与备用线路 / 测速`.

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::components::media_art::format_epg_time_range;
use crate::components::native_video_surface_live;
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};
use super::tv_safe_insets;

pub fn tv_live_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let (pad_x, pad_y) = tv_safe_insets(store);

    view()
        .test_id("tv-live-stage")
        .relative()
        .flex_1()
        .bg(rgb(0x04060a))
        .justify_between()
        .child(native_video_surface_live(store))
        // Top Status Row: Honest LIVE / 待机 pill (HIG-72) + live clock & numeric digit zap HUD (HIG-33)
        .child(
            view()
                .px(px(pad_x))
                .pt(px(pad_y))
                .flex_row()
                .justify_between()
                .items_center()
                .child(dynamic(move || {
                    let is_live_playing = store.player_is_live.get();
                    view()
                        .test_id("tv-live-status-pill")
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(14.0))
                        .py(px(6.0))
                        .rounded(px(99.0))
                        .bg(rgba(0x161b26d9))
                        .border_1()
                        .border_color(if is_live_playing {
                            rgb(0xef4444)
                        } else {
                            rgb(0x2a3347)
                        })
                        .child(view().w(px(8.0)).h(px(8.0)).rounded(px(99.0)).bg(
                            if is_live_playing {
                                rgb(0xef4444)
                            } else {
                                rgb(0x94a3b8)
                            },
                        ))
                        .child(
                            text(if is_live_playing { "LIVE" } else { "待机" })
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xffffff)),
                        )
                }))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(16.0))
                        .child(dynamic(move || {
                            let buf = store.tv_digit_buffer.get();
                            if buf.is_empty() {
                                return None;
                            }
                            Some(
                                view()
                                    .test_id("tv-digit-zap-badge")
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(18.0))
                                    .py(px(8.0))
                                    .rounded(px(12.0))
                                    .bg(rgb(0x131824))
                                    .border_2()
                                    .border_color(rgb(0x4a9eff))
                                    .child(
                                        text(format!("频道直达: {buf}"))
                                            .text_size(px(22.0))
                                            .font_weight(FontWeight::BOLD)
                                            .tabular_nums()
                                            .text_color(rgb(0x7cc0ff)),
                                    )
                                    .child(
                                        text("按 OK 确认")
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0x98a4bc)),
                                    ),
                            )
                        }))
                        .child(
                            text(move || store.tv_clock_text.get())
                                .text_size(px(22.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(rgb(0xe2e8f0)),
                        ),
                ),
        )
        // HIG-60 & R2-HIG-12: Non-blocking debounced buffering pill shown ONLY when active live stream
        // is truly in PlayerState::Buffering (never coexists with Standby or lingers after channel switch).
        .child(when(
            move || {
                store.player_is_live.get()
                    && store.player_buffering_visible.get()
                    && matches!(
                        store.player_state.get(),
                        core_player::PlayerState::Buffering
                    )
                    && !store.player_stream_url.with(String::is_empty)
                    && !store.tv_live_drawer_open.get()
            },
            move || {
                view()
                    .test_id("tv-live-buffering-pill")
                    .absolute()
                    .top(px(pad_y + 46.0))
                    .left(px(pad_x))
                    .z_index(12)
                    .px(px(14.0))
                    .py(px(7.0))
                    .rounded(px(99.0))
                    .bg(rgba(0x0c111de0))
                    .border_1()
                    .border_color(rgb(0x4a9eff))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(tv_icon(TvIcon::Refresh, 15.0, "#7CC0FF"))
                    .child(
                        text("缓冲中...")
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff)),
                    )
            },
        ))
        // Center Channel Watermark — only for Standby/Paused/Idle/Error, NEVER brief Buffering (HIG-60)
        .child(when(
            move || {
                !store.tv_live_drawer_open.get()
                    && (!store.player_is_live.get()
                        || matches!(
                            store.player_state.get(),
                            core_player::PlayerState::Paused
                                | core_player::PlayerState::Idle
                                | core_player::PlayerState::Error(_)
                        ))
            },
            move || {
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .child(
                        view()
                            .w(px(68.0))
                            .h(px(68.0))
                            .rounded(px(20.0))
                            .bg(rgb(0x111726))
                            .border_1()
                            .border_color(rgb(0x232d42))
                            .items_center()
                            .justify_center()
                            .child(tv_icon(TvIcon::Live, 32.0, "#38BDF8")),
                    )
                    .child(
                        text(move || {
                            store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                .unwrap_or_else(|| "按 OK 展开直播节目单".to_string())
                        })
                        .test_id("tv-live-channel-name")
                        .text_size(px(36.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff)),
                    )
                    .child(
                        text(move || {
                            let line_idx = store.tv_live_line_index.get();
                            store.active_live_channel.with(|c| {
                                if let Some(ch) = c {
                                    format!(
                                        "{}  ·  线路 {}/{}",
                                        ch.group,
                                        line_idx + 1,
                                        ch.urls.len().max(1)
                                    )
                                } else {
                                    "尚未载入直播源".to_string()
                                }
                            })
                        })
                        .text_size(px(15.0))
                        .tabular_nums()
                        .text_color(rgb(0x94a3b8)),
                    )
                    // M04: Clear TV standby instruction + clickable Play CTA when live_auto_play is off
                    .child(when(
                        move || {
                            !store.player_is_live.get()
                                && store.active_live_channel.with(Option::is_some)
                        },
                        move || {
                            view()
                                .test_id("tv-live-standby-cta")
                                .mt(px(8.0))
                                .px(px(22.0))
                                .py(px(11.0))
                                .rounded(px(12.0))
                                .bg(rgb(0x4a9eff))
                                .cursor_pointer()
                                .on_press(move || store.play_active_live_channel())
                                .child(
                                    text("按 空格/播放键 立即起播 · 按 OK 打开频道列表")
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0x06111e)),
                                )
                        },
                    ))
            },
        ))
        // Timed FongMi Bottom Info Card (auto-hides after 4s or when drawer is open)
        .child(when(
            move || store.tv_live_info_visible.get() && !store.tv_live_drawer_open.get(),
            move || {
                view()
                    .test_id("tv-live-info-bar")
                    .mx(px(pad_x))
                    .mb(px(pad_y))
                    .px(px(26.0))
                    .py(px(18.0))
                    .rounded(px(16.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgba(0x0f1420eb))
                    .border_1()
                    .border_color(rgb(0x252f44))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(24.0))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(6.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        text(move || {
                                            store
                                                .active_live_channel
                                                .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                                .unwrap_or_else(|| "电视直播".to_string())
                                        })
                                        .text_size(px(22.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff)),
                                    )
                                    .child(
                                        view()
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(0x1b263b))
                                            .child(
                                                text(move || {
                                                    let idx = store.tv_live_line_index.get();
                                                    let total = store
                                                        .active_live_channel
                                                        .with(|c| {
                                                            c.as_ref()
                                                                .map(|ch| ch.urls.len().max(1))
                                                                .unwrap_or(1)
                                                        });
                                                    format!("线路 {}/{total}", idx + 1)
                                                })
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .tabular_nums()
                                                .text_color(rgb(0x38bdf8)),
                                            ),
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
                                        .unwrap_or_else(|| "正在播出：暂无 EPG 节目单".to_string())
                                })
                                .text_size(px(15.0))
                                .font_weight(FontWeight::MEDIUM)
                                .tabular_nums()
                                .text_color(rgb(0x7cc0ff)),
                            )
                            .child(
                                text(move || {
                                    let is_demo = store.live_epg_is_demo.get();
                                    store
                                        .live_epg_next
                                        .with(|p| {
                                            p.as_ref().map(|e| {
                                                let range = format_epg_time_range(e, is_demo);
                                                if range.is_empty() {
                                                    format!("即将播出：{}", e.title)
                                                } else {
                                                    format!("即将播出：{range} {}", e.title)
                                                }
                                            })
                                        })
                                        .unwrap_or_else(|| {
                                            "↑/↓ 切台  ·  ←/→ 切备用线路  ·  0-9 数字选台  ·  OK 节目单"
                                                .to_string()
                                        })
                                })
                                .text_size(px(13.0))
                                .tabular_nums()
                                .text_color(rgb(0x94a3b8)),
                            ),
                    )
                    .child(
                        view()
                            .test_id("tv-btn-toggle-drawer")
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(18.0))
                            .py(px(11.0))
                            .rounded(px(10.0))
                            .cursor_pointer()
                            .bg(rgb(0x4a9eff))
                            .on_press(move || {
                                store.clear_tv_digit_buffer();
                                store.tv_live_drawer_open.set(true);
                                focus.set_zone(store, TvZone::LiveChannels);
                            })
                            .child(tv_icon(TvIcon::Menu, 17.0, "#06111E"))
                            .child(
                                text("节目单 (OK)")
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x06111e)),
                            ),
                    )
            },
        ))
        // FongMi 3-Column Full-Height Left Drawer: Groups | Channels | EPG & Lines
        .child(when(store.tv_live_drawer_open, move || {
            fongmi_live_drawer(store, focus)
        }))
}

fn fongmi_live_drawer(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-live-drawer")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(820.0))
        .z_index(40)
        .flex_row()
        .bg(rgb(0x0e121b))
        .border_r_1()
        .border_color(rgb(0x232d42))
        // Column 1: Channel Groups
        .child(
            view()
                .w(px(190.0))
                .border_r_1()
                .border_color(rgb(0x1e2638))
                .p(px(18.0))
                .gap(px(12.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(tv_icon(TvIcon::Folder, 16.0, "#94A3B8"))
                        .child(
                            text("分组")
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0x94a3b8)),
                        ),
                )
                .child(scroll().flex_1().child(dynamic(move || {
                    let groups = store.live_groups.get();
                    let active = store.active_live_group.get();
                    view()
                        .gap(px(8.0))
                        .children(groups.into_iter().enumerate().map(move |(idx, g)| {
                            let is_active = g.name == active;
                            let is_focused = move || focus.is(TvZone::LiveGroups, idx);
                            let grp_ref = tv_focus_ref(is_focused);
                            let name_press = g.name.clone();
                            let count = g.channels.len();

                            view()
                                .test_id(&format!("tv-live-group-{idx}"))
                                .element_ref(&grp_ref)
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(12.0))
                                .py(px(11.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else if is_active {
                                        AdaptiveColor::rgb(0x1d2638, 0x1d2638)
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if is_focused() || is_active {
                                        AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .on_press(move || {
                                    focus.live_group_idx.set(idx);
                                    store.select_live_group(name_press.clone());
                                    focus.live_ch_idx.set(0);
                                    focus.set_zone(store, TvZone::LiveChannels);
                                })
                                .child(
                                    text(g.name)
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1)
                                        .text_color(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0x06111e, 0x06111e)
                                            } else if is_active {
                                                AdaptiveColor::rgb(0x7cc0ff, 0x7cc0ff)
                                            } else {
                                                AdaptiveColor::rgb(0xdbe2f0, 0xdbe2f0)
                                            }
                                        }),
                                )
                                .child(
                                    text(format!("{count}"))
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0x475569, 0x475569)
                                            } else {
                                                AdaptiveColor::rgb(0x64748b, 0x64748b)
                                            }
                                        }),
                                )
                        }))
                }))),
        )
        // Column 2: Channels in Active Group
        .child(
            view()
                .w(px(300.0))
                .border_r_1()
                .border_color(rgb(0x1e2638))
                .p(px(18.0))
                .gap(px(12.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(tv_icon(TvIcon::Live, 16.0, "#38BDF8"))
                        .child(
                            text("频道列表")
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0x94a3b8)),
                        ),
                )
                .child(scroll().flex_1().child(dynamic(move || {
                    let groups = store.live_groups.get();
                    let active_group = store.active_live_group.get();
                    let active_ch_name = store
                        .active_live_channel
                        .with(|c| c.as_ref().map(|ch| ch.name.clone()));

                    let channels = groups
                        .into_iter()
                        .find(|g| g.name == active_group)
                        .map(|g| g.channels)
                        .unwrap_or_default();

                    view()
                        .gap(px(8.0))
                        .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                            let is_curr = active_ch_name.as_deref() == Some(ch.name.as_str());
                            let is_focused = move || focus.is(TvZone::LiveChannels, idx);
                            let ch_ref = tv_focus_ref(is_focused);
                            let num = format!("{:02}", idx + 1);
                            let name = ch.name.clone();
                            let url_count = ch.urls.len();

                            view()
                                .test_id(&format!("tv-live-channel-{idx}"))
                                .element_ref(&ch_ref)
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(14.0))
                                .py(px(12.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else if is_curr {
                                        AdaptiveColor::rgb(0x122238, 0x122238)
                                    } else {
                                        AdaptiveColor::rgb(0x141926, 0x141926)
                                    }
                                })
                                .border_2()
                                .border_color(move || {
                                    if is_focused() || is_curr {
                                        AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                    } else {
                                        AdaptiveColor::rgb(0x1e2638, 0x1e2638)
                                    }
                                })
                                .on_press(move || {
                                    focus.live_ch_idx.set(idx);
                                    store.select_live_channel(ch.clone());
                                    store.tv_live_drawer_open.set(false);
                                    focus.set_zone(store, TvZone::LiveStage);
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(10.0))
                                        .flex_1()
                                        .child(
                                            text(num)
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .tabular_nums()
                                                .text_color(move || {
                                                    if is_focused() {
                                                        AdaptiveColor::rgb(0x0058b3, 0x0058b3)
                                                    } else {
                                                        AdaptiveColor::rgb(0x7cc0ff, 0x7cc0ff)
                                                    }
                                                }),
                                        )
                                        .child(
                                            text(name)
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if is_focused() {
                                                        AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                                    } else {
                                                        AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                                                    }
                                                }),
                                        ),
                                )
                                .child(if url_count > 1 {
                                    text(format!("{url_count}线"))
                                        .text_size(px(14.0))
                                        .tabular_nums()
                                        .text_color(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0x334155, 0x334155)
                                            } else {
                                                AdaptiveColor::rgb(0x38bdf8, 0x38bdf8)
                                            }
                                        })
                                        .into_element()
                                } else {
                                    view().into_element()
                                })
                        }))
                }))),
        )
        // Column 3: EPG Schedule + Backup Stream Lines + Latency Probe
        .child(
            view()
                .flex_1()
                .p(px(18.0))
                .gap(px(16.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(tv_icon(TvIcon::Clock, 16.0, "#7CC0FF"))
                        .child(
                            text("节目单与备用线路")
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0x94a3b8)),
                        ),
                )
                // Current & Next EPG Card
                .child(
                    view()
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x141926))
                        .border_1()
                        .border_color(rgb(0x232d42))
                        .gap(px(8.0))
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
                                    .unwrap_or_else(|| "正在播出：暂无节目预告".to_string())
                            })
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .tabular_nums()
                            .text_color(rgb(0x7cc0ff)),
                        )
                        .child(
                            text(move || {
                                let is_demo = store.live_epg_is_demo.get();
                                store
                                    .live_epg_next
                                    .with(|p| {
                                        p.as_ref().map(|e| {
                                            let range = format_epg_time_range(e, is_demo);
                                            if range.is_empty() {
                                                format!("即将播出：{}", e.title)
                                            } else {
                                                format!("即将播出：{range} {}", e.title)
                                            }
                                        })
                                    })
                                    .unwrap_or_else(|| "即将播出：—".to_string())
                            })
                            .text_size(px(13.0))
                            .tabular_nums()
                            .text_color(rgb(0x94a3b8)),
                        ),
                )
                // Backup stream lines + Probe action
                .child(dynamic(move || {
                    let ch = store.active_live_channel.get();
                    let active_line = store.tv_live_line_index.get();
                    let urls = ch.as_ref().map(|c| c.urls.clone()).unwrap_or_default();
                    let line_count = urls.len();
                    let probe_focused = move || focus.is(TvZone::LiveEpg, line_count);
                    let probe_ref = tv_focus_ref(probe_focused);

                    view()
                        .gap(px(8.0))
                        .children(urls.into_iter().enumerate().map(move |(idx, _u)| {
                            let is_active = active_line == idx;
                            let is_focused = move || focus.is(TvZone::LiveEpg, idx);
                            let line_ref = tv_focus_ref(is_focused);

                            view()
                                .test_id(&format!("tv-live-line-{idx}"))
                                .element_ref(&line_ref)
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(14.0))
                                .py(px(10.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else if is_active {
                                        AdaptiveColor::rgb(0x1b273b, 0x1b273b)
                                    } else {
                                        AdaptiveColor::rgb(0x141926, 0x141926)
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if is_focused() || is_active {
                                        AdaptiveColor::rgb(0x38bdf8, 0x38bdf8)
                                    } else {
                                        AdaptiveColor::rgb(0x232d42, 0x232d42)
                                    }
                                })
                                .on_press(move || {
                                    store.switch_live_line_to(idx);
                                })
                                .child(
                                    text(format!("高清线路 {}", idx + 1))
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                            } else {
                                                AdaptiveColor::rgb(0xe2e8f0, 0xe2e8f0)
                                            }
                                        }),
                                )
                                .child(if is_active {
                                    tv_icon(
                                        TvIcon::Check,
                                        15.0,
                                        if is_focused() { "#0B0E14" } else { "#38BDF8" },
                                    )
                                    .into_element()
                                } else {
                                    view().into_element()
                                })
                        }))
                        .child(
                            view()
                                .test_id("tv-live-probe")
                                .element_ref(&probe_ref)
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(8.0))
                                .mt(px(4.0))
                                .py(px(11.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .bg(move || {
                                    if probe_focused() {
                                        AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                    } else {
                                        AdaptiveColor::rgb(0x1a2234, 0x1a2234)
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if probe_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else {
                                        AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                    }
                                })
                                .on_press(move || store.probe_active_live_channel())
                                .child(tv_icon(TvIcon::Wifi, 16.0, "#38BDF8"))
                                .child(
                                    text("并发测速优选线路")
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || {
                                            if probe_focused() {
                                                AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                            } else {
                                                AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                                            }
                                        }),
                                ),
                        )
                }))
                // Probe latency list if measured
                .child(dynamic(move || {
                    let results = store.live_probe_results.get();
                    if results.is_empty() {
                        return None;
                    }
                    Some(
                        view()
                            .gap(px(6.0))
                            .children(results.into_iter().enumerate().map(|(i, r)| {
                                let label = if r.reachable {
                                    format!("线路 {} · {} ms", i + 1, r.latency_ms.unwrap_or(0))
                                } else {
                                    format!("线路 {} · 不可达", i + 1)
                                };
                                text(label)
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(if r.reachable {
                                        rgb(0x34d399)
                                    } else {
                                        rgb(0xf87171)
                                    })
                            })),
                    )
                })),
        )
}
