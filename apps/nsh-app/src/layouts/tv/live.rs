//! Fullscreen-first TV Live view: full-bleed stage, flat bottom OSD with EPG & digit zap,
//! and flat two-column Left Drawer (Groups -> Channels + EPG).

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, StatusBadgeKind, status_badge, surface_elevated};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_live_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-live-stage")
        .relative()
        .flex_1()
        .bg(rgb(0x050507))
        .justify_between()
        .child(
            // Top-right digit zap readout & status chip
            view()
                .p(px(Spacing::TV_SAFE))
                .flex_row()
                .justify_between()
                .items_center()
                .child(status_badge(StatusBadgeKind::Live))
                .child(dynamic(move || {
                    let buf = store.tv_digit_buffer.get();
                    if buf.is_empty() {
                        return None;
                    }
                    Some(
                        view()
                            .test_id("tv-digit-zap-badge")
                            .px_5()
                            .py_2()
                            .rounded(px(Radius::CONTROL))
                            .bg(rgb(0x121216))
                            .border_1()
                            .border_color(move || theme().primary)
                            .child(
                                text(format!("频道直达: {buf}"))
                                    .text_size(px(22.0))
                                    .font_weight(FontWeight::BOLD)
                                    .tabular_nums()
                                    .text_color(move || theme().primary),
                            ),
                    )
                })),
        )
        .child(
            // Centered channel watermark readout
            view().items_center().gap_3().child(
                text(move || {
                    store
                        .active_live_channel
                        .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                        .unwrap_or_else(|| "按 OK 展开频道抽屉".to_string())
                })
                .test_id("tv-live-channel-name")
                .text_size(px(40.0))
                .font_weight(FontWeight::BOLD)
                .text_color(white()),
            ),
        )
        .child(
            // Flat bottom OSD bar
            view()
                .p(px(Spacing::TV_SAFE))
                .bg(rgb(0x0e0f13))
                .border_t_1()
                .border_color(rgb(0x22232c))
                .flex_row()
                .justify_between()
                .items_center()
                .gap(px(Spacing::XL))
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(
                            text(move || {
                                store
                                    .live_epg_current
                                    .with(|p| p.as_ref().map(|e| format!("正在播出：{}", e.title)))
                                    .unwrap_or_else(|| "正在播出：暂无 EPG 节目单".to_string())
                            })
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xf2f2f5)),
                        )
                        .child(
                            text(move || {
                                store
                                    .live_epg_next
                                    .with(|p| p.as_ref().map(|e| format!("即将播出：{}", e.title)))
                                    .unwrap_or_else(|| {
                                        "提示：OK 频道列表 · ↑/↓ 切台 · 0-9 直达 · M 菜单"
                                            .to_string()
                                    })
                            })
                            .text_sm()
                            .text_color(rgb(0x9a9baa)),
                        ),
                )
                .child(
                    view().flex_row().gap(px(Spacing::MD)).child(
                        button()
                            .test_id("tv-btn-toggle-drawer")
                            .px_4()
                            .py_2()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().primary)
                            .on_press(move || {
                                let open = !store.tv_live_drawer_open.get_untracked();
                                store.tv_live_drawer_open.set(open);
                                if open {
                                    focus.set_zone(store, TvZone::LiveChannels);
                                }
                            })
                            .child(
                                text("频道抽屉 (OK)")
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    ),
                ),
        )
        // Flat Two-Column Left Drawer (Groups -> Channels + EPG)
        .child(when(store.tv_live_drawer_open, move || {
            view()
                .test_id("tv-live-drawer")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left_0()
                .w(px(560.0))
                .z_index(40)
                .flex_row()
                .bg(rgb(0x101014))
                .border_r_1()
                .border_color(rgb(0x22232c))
                .child(
                    // Left column: Channel Groups
                    view()
                        .w(px(200.0))
                        .p(px(Spacing::LG))
                        .gap(px(Spacing::SM))
                        .border_r_1()
                        .border_color(rgb(0x22232c))
                        .child(
                            text("分组")
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0x9a9baa)),
                        )
                        .child(dynamic(move || {
                            let groups = store.live_groups.get();
                            let active = store.active_live_group.get();
                            let in_groups = focus.zone.get() == TvZone::LiveGroups;
                            let f_idx = focus.live_group_idx.get();
                            view().gap_2().children(groups.into_iter().enumerate().map(
                                move |(idx, g)| {
                                    let is_active = g.name == active;
                                    let is_focused = in_groups && f_idx == idx;
                                    let name_click = g.name.clone();
                                    let tid = format!("tv-live-group-{idx}");
                                    button()
                                        .test_id(&tid)
                                        .px_3()
                                        .py_2()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || {
                                            if is_focused {
                                                surface_elevated()
                                            } else if is_active {
                                                theme().accent
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if is_focused {
                                                theme().primary
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .on_press(move || {
                                            focus.live_group_idx.set(idx);
                                            store.select_live_group(name_click.clone());
                                            focus.set_zone(store, TvZone::LiveChannels);
                                        })
                                        .child(
                                            text(g.name)
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_active || is_focused {
                                                        theme().primary
                                                    } else {
                                                        rgb(0xe4e4ec).into()
                                                    }
                                                }),
                                        )
                                },
                            ))
                        })),
                )
                .child(
                    // Right column: Channels + EPG
                    scroll().flex_1().child(
                        view()
                            .p(px(Spacing::LG))
                            .gap(px(Spacing::SM))
                            .child(
                                text("频道列表（←/→ 切换分组与频道）")
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x9a9baa)),
                            )
                            .child(dynamic(move || {
                                let groups = store.live_groups.get();
                                let active_group = store.active_live_group.get();
                                let active_ch_name = store
                                    .active_live_channel
                                    .with(|c| c.as_ref().map(|ch| ch.name.clone()));
                                let in_ch = focus.zone.get() == TvZone::LiveChannels;
                                let f_idx = focus.live_ch_idx.get();

                                let channels = groups
                                    .into_iter()
                                    .find(|g| g.name == active_group)
                                    .map(|g| g.channels)
                                    .unwrap_or_default();

                                view()
                                    .gap_2()
                                    .children(channels.into_iter().enumerate().map(
                                        move |(idx, ch)| {
                                            let is_curr =
                                                active_ch_name.as_deref() == Some(ch.name.as_str());
                                            let is_focused = in_ch && f_idx == idx;
                                            let tid = format!("tv-live-channel-{idx}");
                                            let num = format!("{:02}", idx + 1);
                                            let name = ch.name.clone();
                                            button()
                                                .test_id(&tid)
                                                .px_4()
                                                .py_3()
                                                .rounded(px(Radius::CONTROL))
                                                .flex_row()
                                                .items_center()
                                                .gap(px(Spacing::MD))
                                                .bg(move || {
                                                    if is_focused {
                                                        surface_elevated()
                                                    } else if is_curr {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
                                                })
                                                .border_1()
                                                .border_color(move || {
                                                    if is_focused {
                                                        theme().primary
                                                    } else {
                                                        rgb(0x22232c).into()
                                                    }
                                                })
                                                .on_press(move || {
                                                    focus.live_ch_idx.set(idx);
                                                    store.select_live_channel(ch.clone());
                                                    store.tv_live_drawer_open.set(false);
                                                })
                                                .child(
                                                    text(num)
                                                        .text_sm()
                                                        .font_weight(FontWeight::BOLD)
                                                        .tabular_nums()
                                                        .text_color(move || theme().primary),
                                                )
                                                .child(
                                                    text(name)
                                                        .text_base()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(0xf2f2f5)),
                                                )
                                        },
                                    ))
                            })),
                    ),
                )
        }))
}
