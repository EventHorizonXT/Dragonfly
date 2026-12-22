//! TV Quick Menu overlay triggered by the `m` key (source switcher, repo config, layout mode).

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, surface_elevated};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_menu_overlay(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.tv_menu_open, move || {
        view()
            .test_id("tv-menu-overlay")
            .absolute()
            .inset_0()
            .z_index(80)
            .bg(AdaptiveColor::new(rgba(0x09090bcc), rgba(0x09090bcc)))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(520.0))
                    .p(px(Spacing::XXL))
                    .gap(px(Spacing::MD))
                    .rounded(px(Radius::MODAL))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                text("TV 快捷菜单（换源 / 形态切换）")
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                button()
                                    .test_id("tv-menu-close")
                                    .px_3()
                                    .py_1()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().secondary)
                                    .on_press(move || focus.close_menu(store))
                                    .child(
                                        text("关闭 (Esc)")
                                            .text_xs()
                                            .text_color(move || theme().secondary_foreground),
                                    ),
                            ),
                    )
                    .child(dynamic(move || {
                        let sites = store.sites.get();
                        let focused_idx = focus.menu_idx.get();
                        let in_menu = focus.zone.get() == TvZone::Menu;
                        let site_len = sites.len();
                        type MenuRow = (String, String, Box<dyn Fn() + 'static>);
                        let mut rows: Vec<MenuRow> = sites
                            .into_iter()
                            .map(|s| {
                                let key = s.key.clone();
                                let label = format!("切换站点：{}", s.name);
                                let tid = format!("tv-menu-site-{key}");
                                (
                                    tid,
                                    label,
                                    Box::new(move || {
                                        store.select_site(key.clone());
                                        focus.close_menu(store);
                                    })
                                        as Box<dyn Fn() + 'static>,
                                )
                            })
                            .collect();
                        rows.push((
                            "tv-menu-open-repo".to_string(),
                            "管理订阅仓库配置".to_string(),
                            Box::new(move || {
                                focus.close_menu(store);
                                store.repo_modal_open.set(true);
                            }),
                        ));
                        rows.push((
                            "tv-menu-layout-desktop".to_string(),
                            "切换为桌面端布局".to_string(),
                            Box::new(move || {
                                focus.close_menu(store);
                                store.set_layout_override("desktop");
                            }),
                        ));
                        rows.push((
                            "tv-menu-layout-tv".to_string(),
                            "保持 TV 大屏布局".to_string(),
                            Box::new(move || {
                                focus.close_menu(store);
                                store.set_layout_override("tv");
                            }),
                        ));
                        rows.push((
                            "tv-menu-layout-mobile".to_string(),
                            "切换为移动端布局".to_string(),
                            Box::new(move || {
                                focus.close_menu(store);
                                store.set_layout_override("mobile");
                            }),
                        ));
                        rows.push((
                            "tv-menu-layout-auto".to_string(),
                            "恢复自动识别形态".to_string(),
                            Box::new(move || {
                                focus.close_menu(store);
                                store.set_layout_override("auto");
                            }),
                        ));
                        let _ = site_len;

                        view().gap_2().children(rows.into_iter().enumerate().map(
                            move |(idx, (tid, label, cb))| {
                                let selected = in_menu && focused_idx == idx;
                                button()
                                    .test_id(&tid)
                                    .px_4()
                                    .py_3()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || {
                                        if selected {
                                            surface_elevated()
                                        } else {
                                            theme().secondary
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
                                    .on_press(cb)
                                    .child(
                                        text(label)
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if selected {
                                                    theme().primary
                                                } else {
                                                    theme().foreground
                                                }
                                            }),
                                    )
                            },
                        ))
                    })),
            )
    })
}
