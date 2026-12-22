//! Flat 10-foot TV Settings view (layout mode override, appearance, repo config, logs).

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, surface_elevated};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_settings_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XL))
            .child(
                text("TV 大屏设置")
                    .text_size(px(28.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(dynamic(move || {
                let in_settings = focus.zone.get() == TvZone::SettingsList;
                let f_idx = focus.settings_idx.get();
                let cur_layout = store.layout_override.get();
                let cur_appearance = store.appearance_mode.get();

                type SettingItem = (&'static str, String, bool, Box<dyn Fn() + 'static>);
                let rows: Vec<SettingItem> = vec![
                    (
                        "btn-layout-auto",
                        "界面形态：自动检测".to_string(),
                        cur_layout == "auto",
                        Box::new(move || store.set_layout_override("auto")),
                    ),
                    (
                        "btn-layout-desktop",
                        "界面形态：桌面端".to_string(),
                        cur_layout == "desktop",
                        Box::new(move || store.set_layout_override("desktop")),
                    ),
                    (
                        "btn-layout-tv",
                        "界面形态：TV 大屏".to_string(),
                        cur_layout == "tv",
                        Box::new(move || store.set_layout_override("tv")),
                    ),
                    (
                        "btn-layout-mobile",
                        "界面形态：移动端".to_string(),
                        cur_layout == "mobile",
                        Box::new(move || store.set_layout_override("mobile")),
                    ),
                    (
                        "btn-appearance-dark",
                        "外观主题：深色影院".to_string(),
                        cur_appearance == "dark",
                        Box::new(move || store.set_appearance_mode("dark")),
                    ),
                    (
                        "btn-appearance-light",
                        "外观主题：浅色画廊".to_string(),
                        cur_appearance == "light",
                        Box::new(move || store.set_appearance_mode("light")),
                    ),
                    (
                        "tv-settings-open-repo",
                        "管理订阅仓库配置".to_string(),
                        false,
                        Box::new(move || store.repo_modal_open.set(true)),
                    ),
                ];

                view()
                    .gap(px(Spacing::MD))
                    .children(rows.into_iter().enumerate().map(
                        move |(idx, (tid, label, active, cb))| {
                            let focused = in_settings && f_idx == idx;
                            button()
                                .test_id(tid)
                                .px_5()
                                .py_4()
                                .rounded(px(Radius::CONTROL))
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .bg(move || {
                                    if focused {
                                        surface_elevated()
                                    } else {
                                        theme().card
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if focused || active {
                                        theme().primary
                                    } else {
                                        theme().border
                                    }
                                })
                                .on_press(cb)
                                .child(
                                    text(label)
                                        .text_base()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if focused || active {
                                                theme().primary
                                            } else {
                                                theme().foreground
                                            }
                                        }),
                                )
                                .child(
                                    text(if active { "当前" } else { "" })
                                        .text_xs()
                                        .text_color(move || theme().primary),
                                )
                        },
                    ))
            })),
    )
}
