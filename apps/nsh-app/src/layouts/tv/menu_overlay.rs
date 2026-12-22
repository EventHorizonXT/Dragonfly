//! FongMi TV Quick Menu Drawer (`m` or `F1` key) for fast source switching, LAN Push, and layout mode.

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};

pub fn tv_menu_overlay(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.tv_menu_open, move || {
        view()
            .test_id("tv-menu-overlay")
            .absolute()
            .inset_0()
            .z_index(75)
            .bg(rgba(0x05070bcc))
            .flex_row()
            .justify_end()
            .child(
                view()
                    .w(px(380.0))
                    .h_full()
                    .p(px(26.0))
                    .gap(px(18.0))
                    .bg(rgb(0x111622))
                    .border_l_1()
                    .border_color(rgb(0x253047))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(tv_icon(TvIcon::Menu, 20.0, "#FBBF24"))
                                    .child(
                                        text("快捷菜单")
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("tv-menu-close")
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x1c2334))
                                    .cursor_pointer()
                                    .on_press(move || focus.close_menu(store))
                                    .child(
                                        text("关闭 (Esc)")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xcbd5e1)),
                                    ),
                            ),
                    )
                    .child(scroll().flex_1().child(dynamic(move || {
                        let sites = store.sites.get();
                        let active_key = store.active_site_key.get();
                        let site_len = sites.len();

                        view()
                            .gap(px(8.0))
                            .child(
                                text("切换点播站点")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x94a3b8)),
                            )
                            .children(sites.into_iter().enumerate().map(move |(idx, s)| {
                                let is_active = active_key.as_deref() == Some(s.key.as_str());
                                let is_focused = move || focus.is(TvZone::MenuOverlay, idx);
                                let item_ref = tv_focus_ref(is_focused);
                                let sk = s.key.clone();

                                menu_row(
                                    &format!("tv-menu-site-{}", s.key),
                                    &item_ref,
                                    is_focused,
                                    is_active,
                                    if is_active {
                                        TvIcon::Check
                                    } else {
                                        TvIcon::Vod
                                    },
                                    if is_active { "#FBBF24" } else { "#94A3B8" },
                                    s.name,
                                    move || {
                                        store.select_site(sk.clone());
                                        focus.close_menu(store);
                                    },
                                )
                            }))
                            .child(
                                text("快捷功能与形态切换")
                                    .mt(px(10.0))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x94a3b8)),
                            )
                            .child(menu_action(
                                store,
                                focus,
                                site_len,
                                "tv-menu-push",
                                TvIcon::PushQr,
                                "#22D3EE",
                                "手机扫码推送",
                                move || {
                                    focus.close_menu(store);
                                    focus.open_push_modal(store);
                                },
                            ))
                            .child(menu_action(
                                store,
                                focus,
                                site_len + 1,
                                "tv-menu-repo",
                                TvIcon::Folder,
                                "#FBBF24",
                                "手动配置订阅地址",
                                move || {
                                    focus.close_menu(store);
                                    focus.open_repo_modal(store);
                                },
                            ))
                            .child(menu_action(
                                store,
                                focus,
                                site_len + 2,
                                "tv-menu-layout-desktop",
                                TvIcon::Sliders,
                                "#C084FC",
                                "切换至 Desktop 桌面端",
                                move || {
                                    focus.close_menu(store);
                                    store.set_layout_override("desktop");
                                },
                            ))
                            .child(menu_action(
                                store,
                                focus,
                                site_len + 3,
                                "tv-menu-layout-tv",
                                TvIcon::Live,
                                "#38BDF8",
                                "保持 TV 遥控模式",
                                move || {
                                    focus.close_menu(store);
                                    store.set_layout_override("tv");
                                },
                            ))
                            .child(menu_action(
                                store,
                                focus,
                                site_len + 4,
                                "tv-menu-layout-mobile",
                                TvIcon::Vod,
                                "#FB7185",
                                "切换至 Mobile 移动端",
                                move || {
                                    focus.close_menu(store);
                                    store.set_layout_override("mobile");
                                },
                            ))
                            .child(menu_action(
                                store,
                                focus,
                                site_len + 5,
                                "tv-menu-layout-auto",
                                TvIcon::Refresh,
                                "#94A3B8",
                                "恢复自动适配 (Auto)",
                                move || {
                                    focus.close_menu(store);
                                    store.set_layout_override("auto");
                                },
                            ))
                    }))),
            )
    })
}

#[allow(clippy::too_many_arguments)]
fn menu_action(
    _store: AppStore,
    focus: TvFocus,
    idx: usize,
    tid: &str,
    icon: TvIcon,
    icon_hex: &'static str,
    label: &str,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let is_focused = move || focus.is(TvZone::MenuOverlay, idx);
    let r = tv_focus_ref(is_focused);
    menu_row(
        tid,
        &r,
        is_focused,
        false,
        icon,
        icon_hex,
        label.to_string(),
        on_press,
    )
}

#[allow(clippy::too_many_arguments)]
fn menu_row(
    tid: &str,
    el_ref: &ElementRef,
    is_focused: impl Fn() -> bool + Copy + 'static,
    is_active: bool,
    icon: TvIcon,
    icon_hex: &'static str,
    label: String,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    view()
        .test_id(tid)
        .element_ref(el_ref)
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(10.0))
        .cursor_pointer()
        .bg(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xffffff, 0xffffff)
            } else if is_active {
                AdaptiveColor::rgb(0x232014, 0x232014)
            } else {
                AdaptiveColor::rgb(0x161c2a, 0x161c2a)
            }
        })
        .border_2()
        .border_color(move || {
            if is_focused() || is_active {
                AdaptiveColor::rgb(0xf5a524, 0xf5a524)
            } else {
                AdaptiveColor::rgb(0x232c40, 0x232c40)
            }
        })
        .on_press(on_press)
        .child(dynamic(move || {
            tv_icon(icon, 17.0, if is_focused() { "#0B0E14" } else { icon_hex })
        }))
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                    } else if is_active {
                        AdaptiveColor::rgb(0xfbbf24, 0xfbbf24)
                    } else {
                        AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                    }
                }),
        )
        .into_element()
}
