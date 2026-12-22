//! Desktop IPTV Live screen: Cinema Live stage with On-Air Crimson LIVE pill,
//! EPG Current + Next + progress bar, tabular latency probe results,
//! and collapsible translucent right channel sidebar.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Motion, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, empty_state, middle_truncate, status_badge,
};
use crate::state::AppStore;

pub fn live_view(store: AppStore) -> impl IntoElement {
    view()
        .flex_1()
        .flex_row()
        .child(
            // Main live player area
            scroll().flex_1().child(
                view()
                    .p_5()
                    .gap_4()
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .flex_wrap()
                            .gap_3()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(status_badge(StatusBadgeKind::Live))
                                    .child(
                                        text(move || {
                                            store
                                                .active_live_channel
                                                .with(|c| {
                                                    c.as_ref()
                                                        .map(|ch| format!("直播：{}", ch.name))
                                                })
                                                .unwrap_or_else(|| "电视直播".to_string())
                                        })
                                        .test_id("live-active-channel")
                                        .text_size(px(20.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(app_button(
                                        "btn-live-prev",
                                        ButtonVariant::Secondary,
                                        "上一频道 (↑)",
                                        move || store.step_live_channel(-1),
                                    ))
                                    .child(app_button(
                                        "btn-live-next",
                                        ButtonVariant::Secondary,
                                        "下一频道 (↓)",
                                        move || store.step_live_channel(1),
                                    ))
                                    .child(app_button(
                                        "btn-probe-channel",
                                        ButtonVariant::Primary,
                                        "线路测速",
                                        move || store.probe_active_live_channel(),
                                    ))
                                    .child(app_button(
                                        "btn-toggle-live-sidebar",
                                        ButtonVariant::Secondary,
                                        move || {
                                            if store.live_sidebar_open.get() {
                                                "收起频道栏"
                                            } else {
                                                "展开频道栏"
                                            }
                                        },
                                        move || store.live_sidebar_open.update(|v| *v = !*v),
                                    )),
                            ),
                    )
                    .child(
                        // Deep cinema live stage + EPG readout
                        view()
                            .h(px(340.0))
                            .p_5()
                            .rounded(px(Radius::DOCK))
                            .border_curve(BorderCurve::Continuous)
                            .bg_linear_to_b()
                            .gradient_from(AdaptiveColor::rgb(0x0d0e14, 0x0d0e14))
                            .gradient_to(AdaptiveColor::rgb(0x050507, 0x050507))
                            .border_1()
                            .border_color(AdaptiveColor::new(rgba(0x14141833), rgba(0xffffff1a)))
                            .justify_between()
                            .child(
                                view()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        text(move || {
                                            format!(
                                                "状态：{:?} · 引擎：{}",
                                                store.player_state.get(),
                                                store.player_backend_name.get()
                                            )
                                        })
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(AdaptiveColor::rgb(0x9a9baa, 0x9a9baa)),
                                    )
                                    .child(status_badge(StatusBadgeKind::Live)),
                            )
                            .child(
                                view()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text(move || {
                                            store
                                                .active_live_channel
                                                .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                                .unwrap_or_else(|| {
                                                    "请选择右侧直播频道或拖入 M3U/TXT 文件"
                                                        .to_string()
                                                })
                                        })
                                        .text_size(px(24.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(white()),
                                    )
                                    .child(
                                        text(move || {
                                            middle_truncate(&store.player_stream_url.get(), 64)
                                        })
                                        .text_xs()
                                        .text_color(AdaptiveColor::rgb(0x9a9baa, 0x9a9baa)),
                                    ),
                            )
                            .child(
                                // EPG Current + Next + progress bar
                                view()
                                    .p_3()
                                    .gap_2()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(AdaptiveColor::new(rgba(0x16171da8), rgba(0x16171da8)))
                                    .border_1()
                                    .border_color(AdaptiveColor::new(
                                        rgba(0xffffff1a),
                                        rgba(0xffffff1a),
                                    ))
                                    .child(
                                        view()
                                            .flex_row()
                                            .justify_between()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                text(move || {
                                                    store
                                                        .live_epg_current
                                                        .with(|p| {
                                                            p.as_ref().map(|e| {
                                                                format!("正在播出：{}", e.title)
                                                            })
                                                        })
                                                        .unwrap_or_else(|| {
                                                            "正在播出：暂无 EPG 节目单".to_string()
                                                        })
                                                })
                                                .test_id("live-epg-current")
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(AdaptiveColor::rgb(0xf2f2f5, 0xf2f2f5)),
                                            )
                                            .child(
                                                text(move || {
                                                    store
                                                        .live_epg_next
                                                        .with(|p| {
                                                            p.as_ref().map(|e| {
                                                                format!("即将播出：{}", e.title)
                                                            })
                                                        })
                                                        .unwrap_or_default()
                                                })
                                                .test_id("live-epg-next")
                                                .text_xs()
                                                .text_color(AdaptiveColor::rgb(0x9a9baa, 0x9a9baa)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .w_full()
                                            .h(px(4.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(AdaptiveColor::new(
                                                rgba(0xffffff1f),
                                                rgba(0xffffff1f),
                                            ))
                                            .overflow_hidden()
                                            .child(
                                                view()
                                                    .h_full()
                                                    .w(relative(0.42))
                                                    .rounded(px(Radius::PILL))
                                                    .bg(move || theme().primary),
                                            ),
                                    ),
                            ),
                    )
                    .child(dynamic(move || {
                        let probes = store.live_probe_results.get();
                        if probes.is_empty() {
                            return None;
                        }
                        let cfg = GlassConfig::from_store(store);
                        let card = view()
                            .p_4()
                            .gap_3()
                            .rounded(px(Radius::CARD))
                            .child(
                                text("并发测速结果（按首包耗时升序）")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .children(probes.into_iter().map(|r| {
                                let badge = StatusBadgeKind::Latency {
                                    ms: if r.reachable { r.latency_ms } else { None },
                                    error: if r.reachable {
                                        None
                                    } else {
                                        Some(r.error.unwrap_or_else(|| "error".into()))
                                    },
                                };
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .py_1()
                                    .child(
                                        text(middle_truncate(&r.url, 56))
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(status_badge(badge))
                            }));
                        Some(apply_liquid_glass(card, GlassKind::Panel, cfg))
                    })),
            ),
        )
        .child(when(store.live_sidebar_open, move || {
            dynamic(move || {
                let cfg = GlassConfig::from_store(store);
                let side = view()
                    .w(px(304.0))
                    .border_l_1()
                    .border_color(move || theme().sidebar_border)
                    .p_4()
                    .gap_3()
                    .child(
                        text("频道列表与分组")
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        // Group chips
                        dynamic(move || {
                            let groups = store.live_groups.get();
                            let active = store.active_live_group.get();
                            view().flex_row().flex_wrap().gap_2().children(
                                groups.into_iter().enumerate().map(move |(idx, g)| {
                                    let name = g.name.clone();
                                    let selected = name == active;
                                    let tid = format!("live-group-{idx}");
                                    let click_name = name.clone();
                                    button()
                                        .test_id(&tid)
                                        .px_3()
                                        .py(px(5.0))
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
                                                theme().secondary
                                            }
                                        })
                                        .cursor_pointer()
                                        .transition_colors()
                                        .duration(Motion::DUR_FAST)
                                        .ease_bezier(
                                            Motion::EASE_OUT_STRONG.0,
                                            Motion::EASE_OUT_STRONG.1,
                                            Motion::EASE_OUT_STRONG.2,
                                            Motion::EASE_OUT_STRONG.3,
                                        )
                                        .on_press(move || {
                                            store.select_live_group(click_name.clone());
                                        })
                                        .child(
                                            text(name)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if selected {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().secondary_foreground
                                                    }
                                                }),
                                        )
                                }),
                            )
                        }),
                    )
                    .child(
                        // Channel list in active group
                        scroll().flex_1().child(dynamic(move || {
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

                            if channels.is_empty() {
                                return empty_state(
                                    EmptySize::Card,
                                    "直",
                                    "请先导入含直播源的订阅或拖放 M3U 文件",
                                    None,
                                    None,
                                    None,
                                )
                                .into_element();
                            }

                            view()
                                .gap_2()
                                .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                                    let is_curr =
                                        active_ch_name.as_deref() == Some(ch.name.as_str());
                                    let tid = format!("live-channel-{idx}");
                                    let label = ch.name.clone();
                                    let lines_badge = format!("{}路", ch.urls.len());
                                    button()
                                        .test_id(&tid)
                                        .px_3()
                                        .py_2()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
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
                                                theme().primary.opacity(0.45)
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .cursor_pointer()
                                        .transition_colors()
                                        .duration(Motion::DUR_FAST)
                                        .ease_bezier(
                                            Motion::EASE_OUT_STRONG.0,
                                            Motion::EASE_OUT_STRONG.1,
                                            Motion::EASE_OUT_STRONG.2,
                                            Motion::EASE_OUT_STRONG.3,
                                        )
                                        .on_press(move || store.select_live_channel(ch.clone()))
                                        .child(
                                            text(label)
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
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
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(move || theme().muted_foreground),
                                        )
                                }))
                                .into_element()
                        })),
                    );
                apply_liquid_glass(side, GlassKind::Sidebar, cfg)
            })
        }))
}
