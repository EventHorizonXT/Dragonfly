//! Mobile Live IPTV view:
//! - Portrait mode: 16:9 live stage + EPG + grouped channel list below.
//! - Landscape mode: full-bleed stage + right-edge Liquid Glass channel drawer.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, empty_state, status_badge,
};
use crate::state::AppStore;

pub fn mobile_live_view(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.mobile_landscape.get() {
            landscape_live(store).into_element()
        } else {
            portrait_live(store).into_element()
        }
    })
}

fn portrait_live(store: AppStore) -> impl IntoElement {
    view()
        .flex_1()
        .child(
            view()
                .h(px(220.0))
                .bg(rgb(0x050507))
                .p_3()
                .justify_between()
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(status_badge(StatusBadgeKind::Live))
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(app_button(
                                    "mobile-live-probe",
                                    ButtonVariant::Glass,
                                    "测速",
                                    move || store.probe_active_live_channel(),
                                ))
                                .child(app_button(
                                    "mobile-live-landscape",
                                    ButtonVariant::Primary,
                                    "横屏",
                                    move || store.mobile_landscape.set(true),
                                )),
                        ),
                )
                .child(
                    view().items_center().child(
                        text(move || {
                            store
                                .active_live_channel
                                .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                                .unwrap_or_else(|| "请选择直播频道".to_string())
                        })
                        .test_id("mobile-live-channel-name")
                        .text_size(px(22.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(white()),
                    ),
                )
                .child(
                    text(move || {
                        store
                            .live_epg_current
                            .with(|p| p.as_ref().map(|e| format!("正在播出：{}", e.title)))
                            .unwrap_or_else(|| "正在播出：暂无 EPG".to_string())
                    })
                    .text_xs()
                    .text_color(rgb(0xf2f2f5)),
                ),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .p_4()
                    .pb(px(88.0))
                    .gap_3()
                    .child(dynamic(move || {
                        let groups = store.live_groups.get();
                        let active = store.active_live_group.get();
                        view().flex_row().flex_wrap().gap_2().children(
                            groups.into_iter().enumerate().map(move |(i, g)| {
                                let selected = g.name == active;
                                let click_n = g.name.clone();
                                button()
                                    .test_id(&format!("mobile-live-group-{i}"))
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(move || {
                                        if selected {
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .on_press(move || store.select_live_group(click_n.clone()))
                                    .child(text(g.name).text_xs().text_color(move || {
                                        if selected {
                                            theme().primary_foreground
                                        } else {
                                            theme().secondary_foreground
                                        }
                                    }))
                            }),
                        )
                    }))
                    .child(dynamic(move || {
                        let groups = store.live_groups.get();
                        let active_g = store.active_live_group.get();
                        let active_ch = store
                            .active_live_channel
                            .with(|c| c.as_ref().map(|x| x.name.clone()));
                        let channels = groups
                            .into_iter()
                            .find(|g| g.name == active_g)
                            .map(|g| g.channels)
                            .unwrap_or_default();
                        if channels.is_empty() {
                            return empty_state(
                                EmptySize::Card,
                                "直",
                                "暂无直播频道，请先导入订阅",
                                None,
                                None,
                                None,
                            )
                            .into_element();
                        }
                        view()
                            .gap_2()
                            .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                                let is_curr = active_ch.as_deref() == Some(ch.name.as_str());
                                let name = ch.name.clone();
                                button()
                                    .test_id(&format!("mobile-live-ch-{idx}"))
                                    .px_4()
                                    .py_3()
                                    .rounded(px(Radius::CONTROL))
                                    .flex_row()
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
                                    .on_press(move || store.select_live_channel(ch.clone()))
                                    .child(text(name).text_sm().text_color(move || {
                                        if is_curr {
                                            theme().accent_foreground
                                        } else {
                                            theme().card_foreground
                                        }
                                    }))
                            }))
                            .into_element()
                    })),
            ),
        )
}

fn landscape_live(store: AppStore) -> impl IntoElement {
    view()
        .relative()
        .flex_1()
        .bg(rgb(0x050507))
        .p_4()
        .justify_between()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .child(app_button(
                    "mobile-live-exit-ls",
                    ButtonVariant::Glass,
                    "退出横屏",
                    move || {
                        store.mobile_live_drawer_open.set(false);
                        store.mobile_landscape.set(false);
                    },
                ))
                .child(app_button(
                    "mobile-btn-live-drawer",
                    ButtonVariant::Primary,
                    "频道抽屉",
                    move || store.mobile_live_drawer_open.update(|v| *v = !*v),
                )),
        )
        .child(
            view().items_center().child(
                text(move || {
                    store
                        .active_live_channel
                        .with(|c| c.as_ref().map(|ch| ch.name.clone()))
                        .unwrap_or_default()
                })
                .text_size(px(28.0))
                .font_weight(FontWeight::BOLD)
                .text_color(white()),
            ),
        )
        .child(view())
        .child(when(store.mobile_live_drawer_open, move || {
            let cfg = GlassConfig::from_store(store);
            let drawer = view()
                .test_id("mobile-live-drawer")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .right_0()
                .w(px(260.0))
                .z_index(45)
                .p_4()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text("频道切台")
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(app_button(
                            "mobile-close-live-drawer",
                            ButtonVariant::Ghost,
                            "关闭",
                            move || store.mobile_live_drawer_open.set(false),
                        )),
                )
                .child(scroll().flex_1().child(dynamic(move || {
                    let groups = store.live_groups.get();
                    let active_g = store.active_live_group.get();
                    let channels = groups
                        .into_iter()
                        .find(|g| g.name == active_g)
                        .map(|g| g.channels)
                        .unwrap_or_default();
                    view()
                        .gap_2()
                        .children(channels.into_iter().enumerate().map(move |(idx, ch)| {
                            let name = ch.name.clone();
                            button()
                                .test_id(&format!("mobile-drawer-ch-{idx}"))
                                .px_3()
                                .py_2()
                                .rounded(px(Radius::CONTROL))
                                .bg(move || theme().card)
                                .on_press(move || {
                                    store.select_live_channel(ch.clone());
                                    store.mobile_live_drawer_open.set(false);
                                })
                                .child(text(name).text_sm().text_color(move || theme().foreground))
                        }))
                })));
            apply_liquid_glass(drawer, GlassKind::Sidebar, cfg)
        }))
}
