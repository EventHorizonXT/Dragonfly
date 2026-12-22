//! FongMi TV Flat Settings Screen (zero blur, 100% D-Pad navigable, vector iconography).

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, brand_logo, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};
use super::top_rail::tv_subpage_header;

struct SettingRowSpec {
    test_id: &'static str,
    icon: TvIcon,
    icon_hex: &'static str,
    title: &'static str,
    subtitle: &'static str,
    layout_tag: Option<&'static str>,
}

const SETTINGS_ROWS: [SettingRowSpec; 9] = [
    SettingRowSpec {
        test_id: "tv-settings-push",
        icon: TvIcon::PushQr,
        icon_hex: "#22D3EE",
        title: "手机扫码推送配置与搜片",
        subtitle: "打开局域网二维码推送服务（推荐，无需遥控器打字）",
        layout_tag: None,
    },
    SettingRowSpec {
        test_id: "tv-settings-repo",
        icon: TvIcon::Folder,
        icon_hex: "#FBBF24",
        title: "手动配置订阅接口",
        subtitle: "输入 TVBox / CatVod JSON 仓库地址或切换多仓",
        layout_tag: None,
    },
    SettingRowSpec {
        test_id: "tv-settings-demo",
        icon: TvIcon::Sparkles,
        icon_hex: "#34D399",
        title: "载入内置测试订阅片库",
        subtitle: "一键加载多协议点播与央视卫视直播演示数据",
        layout_tag: None,
    },
    SettingRowSpec {
        test_id: "btn-layout-tv",
        icon: TvIcon::Live,
        icon_hex: "#38BDF8",
        title: "TV 遥控大屏模式",
        subtitle: "当前：蜂蜜TV 风格 10-foot 扁平高对比遥控界面",
        layout_tag: Some("tv"),
    },
    SettingRowSpec {
        test_id: "btn-layout-desktop",
        icon: TvIcon::Sliders,
        icon_hex: "#C084FC",
        title: "切换至桌面端模式 (Desktop)",
        subtitle: "适合 macOS / Windows 键鼠窗口操作",
        layout_tag: Some("desktop"),
    },
    SettingRowSpec {
        test_id: "btn-layout-mobile",
        icon: TvIcon::Vod,
        icon_hex: "#FB7185",
        title: "切换至移动端模式 (Mobile)",
        subtitle: "适合手机竖屏手势触控操作",
        layout_tag: Some("mobile"),
    },
    SettingRowSpec {
        test_id: "btn-layout-auto",
        icon: TvIcon::Refresh,
        icon_hex: "#94A3B8",
        title: "恢复自动适配模式 (Auto)",
        subtitle: "按设备类型与视口尺寸自动选择界面形态",
        layout_tag: Some("auto"),
    },
    SettingRowSpec {
        test_id: "tv-settings-export-logs",
        icon: TvIcon::Clock,
        icon_hex: "#CBD5E1",
        title: "导出脱敏运行日志",
        subtitle: "导出本地滚动日志便于排查接口或播放问题",
        layout_tag: None,
    },
    SettingRowSpec {
        test_id: "tv-settings-back",
        icon: TvIcon::Back,
        icon_hex: "#E2E8F0",
        title: "返回首页",
        subtitle: "回到 Dragonfly TV 首页",
        layout_tag: None,
    },
];

pub fn tv_settings_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-settings-root")
        .flex_1()
        .px(px(36.0))
        .py(px(28.0))
        .gap(px(22.0))
        .child(tv_subpage_header(
            store,
            focus,
            TvIcon::Settings,
            "#CBD5E1",
            "系统设置",
            TvZone::SettingsList,
            8,
        ))
        .child(
            view()
                .flex_1()
                .flex_row()
                .gap(px(28.0))
                // Left column: 9 D-Pad Focusable Action Rows
                .child(
                    scroll()
                        .flex_1()
                        .child(view().gap(px(10.0)).pb(px(36.0)).children(
                            SETTINGS_ROWS.iter().enumerate().map(move |(idx, spec)| {
                                let is_focused = move || focus.is(TvZone::SettingsList, idx);
                                let row_ref = tv_focus_ref(is_focused);
                                let tag = spec.layout_tag;

                                view()
                                    .test_id(spec.test_id)
                                    .element_ref(&row_ref)
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(18.0))
                                    .py(px(14.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0x222c42, 0x222c42)
                                        } else {
                                            AdaptiveColor::rgb(0x141824, 0x141824)
                                        }
                                    })
                                    .border_2()
                                    .border_color(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x22293b, 0x22293b)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.set_zone(store, TvZone::SettingsList);
                                        focus.activate_settings_item(store, idx);
                                    })
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(14.0))
                                            .flex_1()
                                            .child(
                                                view()
                                                    .w(px(38.0))
                                                    .h(px(38.0))
                                                    .rounded(px(10.0))
                                                    .bg(rgb(0x1b2234))
                                                    .items_center()
                                                    .justify_center()
                                                    .child(tv_icon(spec.icon, 19.0, spec.icon_hex)),
                                            )
                                            .child(
                                                view()
                                                    .gap(px(3.0))
                                                    .flex_1()
                                                    .child(
                                                        text(spec.title)
                                                            .text_size(px(16.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(rgb(0xf8fafc)),
                                                    )
                                                    .child(
                                                        text(spec.subtitle)
                                                            .text_xs()
                                                            .number_of_lines(1)
                                                            .text_color(rgb(0x94a3b8)),
                                                    ),
                                            ),
                                    )
                                    .child(dynamic(move || {
                                        if let Some(expected) = tag
                                            && store.layout_override.get() == expected
                                        {
                                            return tv_icon(TvIcon::Check, 18.0, "#FBBF24")
                                                .into_element();
                                        }
                                        tv_icon(TvIcon::ChevronRight, 16.0, "#64748B")
                                            .into_element()
                                    }))
                            }),
                        )),
                )
                // Right column: System Info & Runtime Status Card
                .child(
                    view()
                        .w(px(400.0))
                        .p(px(24.0))
                        .rounded(px(16.0))
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x232b3e))
                        .gap(px(18.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(14.0))
                                .child(brand_logo(52.0))
                                .child(
                                    view()
                                        .gap(px(3.0))
                                        .child(
                                            text("Dragonfly TV（蜻蜓）")
                                                .text_size(px(19.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(0xffffff)),
                                        )
                                        .child(
                                            text("10-foot Leanback 遥控引擎 · 零模糊 60fps")
                                                .text_xs()
                                                .text_color(rgb(0x94a3b8)),
                                        ),
                                ),
                        )
                        .child(
                            view()
                                .gap(px(10.0))
                                .p(px(14.0))
                                .rounded(px(12.0))
                                .bg(rgb(0x0d1018))
                                .border_1()
                                .border_color(rgb(0x1f2738))
                                .child(info_row("当前订阅仓", move || {
                                    store
                                        .active_repo
                                        .with(|r| r.as_ref().map(|x| x.name.clone()))
                                        .unwrap_or_else(|| "未配置".to_string())
                                }))
                                .child(info_row("可用点播源", move || {
                                    format!("{} 个站点", store.sites.with(Vec::len))
                                }))
                                .child(info_row("播放内核", move || {
                                    store.player_backend_name.get()
                                }))
                                .child(info_row("推送服务", move || {
                                    store
                                        .tv_lan_push_url
                                        .get()
                                        .unwrap_or_else(|| "按推送自动启动".to_string())
                                })),
                        )
                        .child(
                            view()
                                .flex_1()
                                .gap(px(6.0))
                                .child(
                                    text("最近运行日志")
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0x94a3b8)),
                                )
                                .child(dynamic(move || {
                                    let logs = store.recent_logs.get();
                                    view().gap(px(4.0)).children(
                                        logs.into_iter().rev().take(6).map(|line| {
                                            text(line)
                                                .text_size(px(11.0))
                                                .number_of_lines(1)
                                                .text_color(rgb(0x64748b))
                                        }),
                                    )
                                })),
                        ),
                ),
        )
}

fn info_row(label: &'static str, value: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .flex_row()
        .justify_between()
        .items_center()
        .child(text(label).text_xs().text_color(rgb(0x94a3b8)))
        .child(
            text(value)
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .tabular_nums()
                .text_color(rgb(0xe2e8f0)),
        )
}
