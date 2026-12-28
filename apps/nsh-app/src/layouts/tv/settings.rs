//! FongMi TV Flat Settings Screen (zero blur, 100% D-Pad navigable, vector iconography).
//!
//! - HIG-03: Exposes a focusable `"退出布局预览（恢复默认）"` row whenever TV layout is an active
//!   temporary preview (`store.is_previewing_layout()`).
//! - HIG-15: Uses 5% overscan-safe padding (`tv_safe_insets`).
//! - HIG-21: Humanizes update check errors cleanly.
//! - HIG-69: Header Back uses `TvZone::SettingsHeader` (distinct from `TvZone::SettingsList`),
//!   eliminating the dual focus highlight bug.

use core_model::UpdateDownloadRoute;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, brand_logo, tv_icon};
use crate::components::update_modal::{update_route_description, update_route_test_id_suffix};
use crate::state::AppStore;

use super::focus::{TvFocus, TvSettingsAction, TvZone, tv_focus_ref, tv_settings_actions};
use super::top_rail::tv_subpage_header;
use super::tv_safe_insets;

pub fn tv_settings_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    dynamic(move || {
        let (pad_x, pad_y) = tv_safe_insets(store);
        let show_info_column = store.desktop_window_width.get() >= 780.0;
        let actions = tv_settings_actions(store);
        // Track preview mode reactively so row list updates live
        let _preview_mode = store.layout_override.get();

        view()
            .test_id("tv-settings-root")
            .flex_1()
            .px(px(pad_x))
            .py(px(pad_y))
            .gap(px(20.0))
            .child(tv_subpage_header(
                store,
                focus,
                TvIcon::Settings,
                "#CBD5E1",
                "系统设置",
                TvZone::SettingsHeader,
                0,
            ))
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .gap(px(28.0))
                    // Left column: Dynamic D-Pad Focusable Action Rows
                    .child(
                        scroll().flex_1().min_w(px(0.0)).child(
                            view().gap(px(10.0)).pb(px(36.0)).children(
                                actions.into_iter().enumerate().map(move |(idx, action)| {
                                    match action {
                                        TvSettingsAction::ExitLayoutPreview => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "btn-tv-exit-layout-preview",
                                            TvIcon::SwitchSource,
                                            "#F59E0B",
                                            "退出布局预览（恢复默认）",
                                            "当前为临时 TV 布局预览，按确认立即切回当前设备默认界面",
                                            true,
                                        )
                                        .into_element(),
                                        TvSettingsAction::PushModal => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "tv-settings-push",
                                            TvIcon::PushQr,
                                            "#22D3EE",
                                            "手机扫码推送配置与搜片",
                                            "打开局域网二维码推送服务（推荐，无需遥控器打字）",
                                            false,
                                        )
                                        .into_element(),
                                        TvSettingsAction::RepoModal => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "tv-settings-repo",
                                            TvIcon::Folder,
                                            "#7CC0FF",
                                            "手动配置订阅接口",
                                            "输入 TVBox / CatVod JSON 仓库地址或切换多仓",
                                            false,
                                        )
                                        .into_element(),
                                        TvSettingsAction::LoadDemo => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "tv-settings-demo",
                                            TvIcon::Sparkles,
                                            "#34D399",
                                            "载入内置测试订阅片库",
                                            "一键加载多协议点播与央视卫视直播演示数据",
                                            false,
                                        )
                                        .into_element(),
                                        TvSettingsAction::CheckUpdate => {
                                            tv_update_check_row(store, focus, idx).into_element()
                                        }
                                        TvSettingsAction::UpdateRoute => {
                                            tv_update_route_row(store, focus, idx).into_element()
                                        }
                                        TvSettingsAction::LiveAutoPlay => {
                                            tv_live_autoplay_row(store, focus, idx).into_element()
                                        }
                                        TvSettingsAction::ExportLogs => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "tv-settings-export-logs",
                                            TvIcon::Clock,
                                            "#CBD5E1",
                                            "导出脱敏运行日志",
                                            "导出本地滚动日志便于排查接口或播放问题",
                                            false,
                                        )
                                        .into_element(),
                                        TvSettingsAction::BackHome => simple_settings_row(
                                            store,
                                            focus,
                                            idx,
                                            "tv-settings-back",
                                            TvIcon::Back,
                                            "#E2E8F0",
                                            "返回首页",
                                            "回到 Dragonfly TV 首页",
                                            false,
                                        )
                                        .into_element(),
                                    }
                                }),
                            ),
                        ),
                    )
                    // Right column: System Info & Runtime Status Card (hidden on narrow TV preview windows <780px so action rows keep full width, HIG-71)
                    .child(show_info_column.then(|| {
                        view()
                            .w(px(380.0))
                            .p(px(22.0))
                            .rounded(px(16.0))
                            .bg(rgb(0x131722))
                            .border_1()
                            .border_color(rgb(0x232b3e))
                            .gap(px(16.0))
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
                                                    .text_size(px(14.0))
                                                    .text_color(rgb(0x98a4bc)),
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
                                    .child(info_row("当前版本", move || {
                                        store.current_version_display()
                                    }))
                                    .child(info_row("安装包下载线路", move || {
                                        store
                                            .update_prefs
                                            .with(|p| p.download_route.short_name().to_string())
                                    }))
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
                                            .unwrap_or_else(|| "未启动".to_string())
                                    })),
                            )
                            .child(
                                view()
                                    .flex_1()
                                    .gap(px(6.0))
                                    .child(
                                        text("最近运行日志")
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0x98a4bc)),
                                    )
                                    .child(dynamic(move || {
                                        let logs = store.recent_logs.get();
                                        view().gap(px(4.0)).children(
                                            logs.into_iter().rev().take(6).map(|line| {
                                                text(line)
                                                    .text_size(px(13.0))
                                                    .number_of_lines(1)
                                                    .text_color(rgb(0x98a4bc))
                                            }),
                                        )
                                    })),
                            )
                    })),
            )
    })
}

#[allow(clippy::too_many_arguments)]
fn simple_settings_row(
    store: AppStore,
    focus: TvFocus,
    idx: usize,
    test_id: &'static str,
    icon: TvIcon,
    icon_hex: &'static str,
    title: &'static str,
    subtitle: &'static str,
    highlight_tint: bool,
) -> impl IntoElement {
    let is_focused = move || focus.is(TvZone::SettingsList, idx);
    let row_ref = tv_focus_ref(is_focused);

    view()
        .test_id(test_id)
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
            } else if highlight_tint {
                AdaptiveColor::rgb(0x231d12, 0x231d12)
            } else {
                AdaptiveColor::rgb(0x141824, 0x141824)
            }
        })
        .border_2()
        .border_color(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xffffff, 0xffffff)
            } else if highlight_tint {
                AdaptiveColor::rgb(0x92400e, 0x92400e)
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
                        .child(tv_icon(icon, 19.0, icon_hex)),
                )
                .child(
                    view()
                        .gap(px(3.0))
                        .flex_1()
                        .child(
                            text(title)
                                .text_size(px(17.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xf8fafc)),
                        )
                        .child(
                            text(subtitle)
                                .text_size(px(14.0))
                                .number_of_lines(1)
                                .text_color(rgb(0x98a4bc)),
                        ),
                ),
        )
        .child(tv_icon(TvIcon::ChevronRight, 16.0, "#98A4BC"))
}

fn tv_update_check_row(store: AppStore, focus: TvFocus, idx: usize) -> impl IntoElement {
    let is_focused = move || focus.is(TvZone::SettingsList, idx);
    let row_ref = tv_focus_ref(is_focused);

    view()
        .test_id("tv-settings-update")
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
                        .child(tv_icon(TvIcon::Download, 19.0, "#4A9EFF")),
                )
                .child(
                    view()
                        .gap(px(3.0))
                        .flex_1()
                        .child(
                            text("应用更新")
                                .text_size(px(17.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xf8fafc)),
                        )
                        .child(
                            text(move || {
                                let cur = store.current_version_display();
                                if let Some(prog) = store.update_download_progress.get() {
                                    match prog.state {
                                        core_model::UpdateDownloadState::Queued
                                        | core_model::UpdateDownloadState::Downloading
                                        | core_model::UpdateDownloadState::Verifying
                                        | core_model::UpdateDownloadState::SwitchingRoute => {
                                            let pct = if prog.total_bytes > 0 {
                                                ((prog.downloaded_bytes as f64
                                                    / prog.total_bytes as f64)
                                                    * 100.0)
                                                    .round()
                                                    .clamp(0.0, 100.0)
                                                    as u32
                                            } else {
                                                0
                                            };
                                            return format!(
                                                "正在下载更新 {pct}%（{}）· 按确认查看进度或取消",
                                                prog.active_route.short_name()
                                            );
                                        }
                                        core_model::UpdateDownloadState::Completed => {
                                            if prog.verified_sha256.is_some() {
                                                return format!(
                                                    "安装包已就绪（{}）· 按确认打开更新详情并安装",
                                                    prog.asset_name
                                                );
                                            }
                                            return "下载完成但缺少官方 SHA-256 校验 · 按确认打开更新详情"
                                                .to_string();
                                        }
                                        core_model::UpdateDownloadState::Failed => {
                                            return "更新下载失败 · 按确认打开详情重试或切换线路"
                                                .to_string();
                                        }
                                        core_model::UpdateDownloadState::Cancelled => {
                                            return "已取消更新下载 · 按确认打开详情重新下载"
                                                .to_string();
                                        }
                                    }
                                }
                                if store.update_checking.get() {
                                    let route = store.update_prefs.with(|p| p.download_route);
                                    return format!(
                                        "正在通过 {} 检查最新版本...",
                                        route.short_name()
                                    );
                                }
                                if let Some(err) = store.update_error.get() {
                                    let friendly = AppStore::humanize_error_message(&err);
                                    return format!("检查失败：{friendly} · 按确认重试");
                                }
                                match store.update_check_result.get() {
                                    Some(res) if res.has_update => {
                                        format!(
                                            "当前 {cur} · 发现新版本 {}，按确认查看并下载",
                                            res.latest_tag
                                        )
                                    }
                                    Some(res) => format!(
                                        "当前 {cur} · 已是最新版本（{}），按确认重新检查",
                                        res.resolved_route.short_name()
                                    ),
                                    None => format!("当前版本 {cur} · 按确认检查最新版本"),
                                }
                            })
                            .text_size(px(14.0))
                            .number_of_lines(1)
                            .text_color(rgb(0x98a4bc)),
                        ),
                ),
        )
        .child(tv_icon(TvIcon::ChevronRight, 16.0, "#98A4BC"))
}

fn tv_update_route_row(store: AppStore, focus: TvFocus, idx: usize) -> impl IntoElement {
    let is_focused = move || focus.is(TvZone::SettingsList, idx);
    let row_ref = tv_focus_ref(is_focused);

    view()
        .test_id("tv-settings-update-route")
        .element_ref(&row_ref)
        .px(px(18.0))
        .py(px(14.0))
        .gap(px(10.0))
        .rounded(px(12.0))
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
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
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
                                .child(tv_icon(TvIcon::SwitchSource, 19.0, "#38D9C0")),
                        )
                        .child(
                            view()
                                .gap(px(3.0))
                                .flex_1()
                                .child(
                                    text("安装包下载线路")
                                        .text_size(px(17.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xf8fafc)),
                                )
                                .child(
                                    text(move || {
                                        let r = store.update_prefs.with(|p| p.download_route);
                                        update_route_description(r).to_string()
                                    })
                                    .text_size(px(14.0))
                                    .number_of_lines(1)
                                    .text_color(rgb(0x98a4bc)),
                                ),
                        ),
                )
                .child(
                    text("◀ 左右切换 ▶")
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0x7cc0ff)),
                ),
        )
        .child(dynamic(move || {
            let selected_route = store.update_prefs.with(|p| p.download_route);
            view()
                .flex_row()
                .gap(px(8.0))
                .children(UpdateDownloadRoute::ALL.into_iter().map(move |route| {
                    let active = selected_route == route;
                    let tid = format!("tv-update-route-{}", update_route_test_id_suffix(route));
                    view()
                        .test_id(&tid)
                        .flex_1()
                        .min_w(px(0.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .cursor_pointer()
                        .bg(if active { rgb(0x4a9eff) } else { rgb(0x0d1018) })
                        .border_1()
                        .border_color(if active { rgb(0x7cc0ff) } else { rgb(0x232b3e) })
                        .on_press(move || {
                            focus.set_zone(store, TvZone::SettingsList);
                            focus.settings_idx.set(idx);
                            store.set_update_download_route(route);
                        })
                        .child(active.then(|| tv_icon(TvIcon::Check, 13.0, "#06111E")))
                        .child(
                            text(route.display_name())
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .number_of_lines(1)
                                .text_color(if active { rgb(0x06111e) } else { rgb(0xcbd5e1) }),
                        )
                }))
        }))
}

fn tv_live_autoplay_row(store: AppStore, focus: TvFocus, idx: usize) -> impl IntoElement {
    let is_focused = move || focus.is(TvZone::SettingsList, idx);
    let row_ref = tv_focus_ref(is_focused);

    view()
        .test_id("tv-settings-live-autoplay")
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
                        .child(tv_icon(TvIcon::Live, 19.0, "#38D9C0")),
                )
                .child(
                    view()
                        .gap(px(3.0))
                        .flex_1()
                        .child(
                            text("进入直播页自动播放")
                                .text_size(px(17.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xf8fafc)),
                        )
                        .child(
                            text(move || {
                                if store.live_auto_play.get() {
                                    "当前已开启 · 进入直播页立即播放上次频道"
                                } else {
                                    "当前已关闭 · 进入直播页后按确认选台播放"
                                }
                            })
                            .text_size(px(14.0))
                            .number_of_lines(1)
                            .text_color(rgb(0x98a4bc)),
                        ),
                ),
        )
        .child(
            view()
                .px(px(12.0))
                .py(px(5.0))
                .rounded(px(99.0))
                .bg(move || {
                    if store.live_auto_play.get() {
                        AdaptiveColor::rgb(0x14532d, 0x14532d)
                    } else {
                        AdaptiveColor::rgb(0x1e293b, 0x1e293b)
                    }
                })
                .child(
                    text(move || {
                        if store.live_auto_play.get() {
                            "已开启"
                        } else {
                            "已关闭"
                        }
                    })
                    .text_size(px(14.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || {
                        if store.live_auto_play.get() {
                            AdaptiveColor::rgb(0x4ade80, 0x4ade80)
                        } else {
                            AdaptiveColor::rgb(0xcbd5e1, 0xcbd5e1)
                        }
                    }),
                ),
        )
}

fn info_row(label: &'static str, value: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .flex_row()
        .justify_between()
        .items_center()
        .child(text(label).text_size(px(14.0)).text_color(rgb(0x98a4bc)))
        .child(
            text(value)
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .tabular_nums()
                .text_color(rgb(0xe2e8f0)),
        )
}
