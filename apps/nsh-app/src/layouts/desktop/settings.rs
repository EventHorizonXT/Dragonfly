//! Desktop Settings screen (spec §2.8): responsive 2-column layout (`C >= 960`)
//! - Left column: Morphology/Appearance/Liquid Glass + Player/Subscription/LAN Push
//! - Right column: Encrypted WebDAV sync + Rolling Logs viewer/exporter

use core_spider::CloudQrProvider;
use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::update_modal::{
    update_inline_panel, update_route_description, update_route_selector,
};
use crate::design::{
    ButtonVariant, GlassConfig, Radius, app_button, is_store_dark, segmented_control,
    segmented_control_enabled, signal_success, toggle_switch,
};
use crate::layouts::desktop::desktop_content_width;
use crate::state::AppStore;

fn settings_card() -> View {
    view()
        .p(px(18.0))
        .gap(px(12.0))
        .rounded(px(Radius::CARD))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
}

pub fn settings_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px(move || {
                if store.desktop_window_width.get() < 760.0 {
                    px(12.0)
                } else {
                    px(24.0)
                }
            })
            .pt(px(80.0))
            .pb(px(32.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let two_col = content_w >= 860.0;
                let col_w = if two_col {
                    ((content_w - 20.0) / 2.0).floor()
                } else {
                    content_w
                };

                let left_col = view()
                    .w(px(col_w))
                    .gap(px(20.0))
                    .child(appearance_card(store))
                    .child(status_and_push_card(store))
                    .child(lan_jar_bridge_card(store))
                    .child(dev_layout_preview_card(store));

                let right_col = view()
                    .w(px(col_w))
                    .gap(px(20.0))
                    .child(app_update_card(store))
                    .child(cloud_drive_card(store))
                    .child(webdav_card(store))
                    .child(logs_card(store));

                view()
                    .w(px(content_w))
                    .gap(px(16.0))
                    .child(
                        text("应用设置")
                            .text_size(px(26.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(if two_col {
                        view()
                            .flex_row()
                            .items_start()
                            .gap(px(20.0))
                            .child(left_col)
                            .child(right_col)
                    } else {
                        view().gap(px(20.0)).child(left_col).child(right_col)
                    })
                    .into_element()
            })),
    )
}

fn app_update_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let is_dark = is_store_dark(store);
        let current_ver = store.current_version_display();
        let selected_route = store.update_prefs.with(|p| p.download_route);
        let checking = store.update_checking.get();
        let check_result = store.update_check_result.get();
        let is_downloading = store.is_update_download_active();
        let has_update = check_result.as_ref().is_some_and(|r| r.has_update);
        let latest_tag = check_result
            .as_ref()
            .filter(|r| r.has_update)
            .map(|r| r.latest_tag.clone());

        settings_card()
            .test_id("settings-update-card")
            .gap(px(12.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(app_icon(
                                AppIcon::Download,
                                18.0,
                                IconColors::primary(is_dark),
                            ))
                            .child(
                                text("应用更新")
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().card_foreground),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                view()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text(current_ver)
                                            .test_id("settings-current-version")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(latest_tag.map(|tag| {
                                view()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(AdaptiveColor::new(rgba(0x10b98122), rgba(0x10b9812b)))
                                    .child(
                                        text(format!("有新版本 {tag}"))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(signal_success()),
                                    )
                            })),
                    ),
            )
            .child(toggle_switch(
                "toggle-update-auto-check",
                move || store.update_prefs.with(|p| p.auto_check),
                "自动检查更新",
                "启动时静默检测新版本（6 小时冷却，不打断播放）。",
                move |enabled| store.set_update_auto_check(enabled),
            ))
            .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
            .child(
                view()
                    .gap(px(8.0))
                    .child(
                        view()
                            .gap(px(2.0))
                            .child(
                                text("安装包下载线路")
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().card_foreground),
                            )
                            .child(
                                text(format!(
                                    "当前：{} — {}",
                                    selected_route.display_name(),
                                    update_route_description(selected_route)
                                ))
                                .test_id("settings-active-route-summary")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(update_route_selector(store, "update-route", is_downloading)),
            )
            .child(update_inline_panel(store))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(app_button(
                        "settings-check-update-btn",
                        ButtonVariant::Primary,
                        if checking {
                            "正在检查..."
                        } else {
                            "检查更新"
                        },
                        move || {
                            if !store.update_checking.get_untracked() {
                                store.check_for_updates(true);
                            }
                        },
                    ))
                    .child((has_update || is_downloading).then(|| {
                        app_button(
                            "settings-open-update-modal-btn",
                            ButtonVariant::Secondary,
                            if is_downloading {
                                "弹窗查看进度"
                            } else {
                                "弹窗详情"
                            },
                            move || store.open_update_modal(),
                        )
                    })),
            )
    })
}

fn appearance_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let solid = cfg.reduce_transparency;
        let appearance_opts = vec![
            (
                "system".to_string(),
                "跟随系统".to_string(),
                "btn-appearance-system".to_string(),
            ),
            (
                "dark".to_string(),
                "深空钛黑".to_string(),
                "btn-appearance-dark".to_string(),
            ),
            (
                "light".to_string(),
                "冰雾浅色".to_string(),
                "btn-appearance-light".to_string(),
            ),
        ];
        let glass_opts = vec![
            (
                "0.5".to_string(),
                "清透".to_string(),
                "btn-glass-light".to_string(),
            ),
            (
                "1.0".to_string(),
                "标准".to_string(),
                "btn-glass-standard".to_string(),
            ),
            (
                "1.4".to_string(),
                "浓郁".to_string(),
                "btn-glass-rich".to_string(),
            ),
        ];

        settings_card()
            .gap(px(14.0))
            .child(
                text("外观与显示")
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().card_foreground),
            )
            .child(setting_row(
                "外观主题",
                "跟随系统自动昼夜切换，或手动锁定深空钛黑 / 冰雾浅色。",
                segmented_control(
                    appearance_opts,
                    move || store.appearance_mode.get(),
                    move |mode| store.set_appearance_mode(&mode),
                ),
            ))
            .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
            .child(setting_row(
                "液态玻璃浓度",
                if solid {
                    "减弱透明度已开启，浓度设置已保留（暂不可调）。"
                } else {
                    "清透 0.5 / 标准 1.0 / 浓郁 1.4。"
                },
                segmented_control_enabled(
                    glass_opts,
                    move || {
                        let v = store.glass_intensity.get();
                        if v < 0.75 {
                            "0.5".to_string()
                        } else if v > 1.2 {
                            "1.4".to_string()
                        } else {
                            "1.0".to_string()
                        }
                    },
                    move |val| {
                        if let Ok(parsed) = val.parse::<f32>() {
                            store.set_glass_intensity(parsed);
                        }
                    },
                    solid,
                ),
            ))
            .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
            .child(toggle_switch(
                "toggle-reduce-transparency",
                move || store.reduce_transparency.get(),
                "减弱透明度（实色高对比）",
                "移除全部模糊、阴影与原生半透明侧栏。",
                move |enabled| store.set_reduce_transparency(enabled),
            ))
    })
}

fn status_and_push_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let repo_name = store
            .active_repo
            .with(|r| r.as_ref().map(|x| x.name.clone()))
            .unwrap_or_else(|| "未配置".to_string());
        let site_count = store.sites.with(Vec::len);
        let live_count = store
            .active_repo
            .with(|r| r.as_ref().map(|x| x.lives.len()).unwrap_or(0));

        settings_card()
            .child(
                text("播放器与订阅状态")
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().card_foreground),
            )
            .child(
                view()
                    .gap(px(6.0))
                    .child(
                        text(move || format!("播放器后端：{}", store.player_backend_name.get()))
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(format!(
                            "当前仓库：{repo_name}（{site_count} 个站点 · {live_count} 个直播源）"
                        ))
                        .text_sm()
                        .tabular_nums()
                        .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
            .child(toggle_switch(
                "toggle-live-auto-play",
                move || store.live_auto_play.get(),
                "进入直播页自动播放",
                "关闭后点进直播页保持待播状态，手动点击频道或播放键再开始播放。",
                move |enabled| store.set_live_auto_play(enabled),
            ))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(app_button(
                        "btn-settings-open-repo",
                        ButtonVariant::Primary,
                        "管理订阅仓库",
                        move || {
                            store.app_push_modal_open.set(false);
                            store.repo_modal_open.set(true);
                        },
                    ))
                    .child(
                        button()
                            .test_id("desktop-push-open")
                            .h(px(36.0))
                            .px_3()
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .overflow_hidden()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .cursor_pointer()
                            .on_press(move || store.open_app_push_modal())
                            .child(app_icon(
                                AppIcon::Shared(TvIcon::PushQr),
                                16.0,
                                IconColors::fg(is_dark),
                            ))
                            .child(
                                text("局域网推送")
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(1)
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    ),
            )
    })
}

fn lan_jar_bridge_card(store: AppStore) -> impl IntoElement {
    let expanded = signal(false);
    dynamic(move || {
        let is_open = expanded.get();
        let is_dark = is_store_dark(store);
        settings_card()
            .child(
                button()
                    .test_id("btn-toggle-jar-bridge-card")
                    .w_full()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_press(move || expanded.update(|v| *v = !*v))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(3.0))
                            .child(
                                text("局域网安卓爬虫桥（T4 Bridge）")
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().card_foreground),
                            )
                            .child(
                                text(move || store.remote_jar_bridge_header_status())
                                    .test_id("jar-bridge-status")
                                    .text_xs()
                                    .number_of_lines(2)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                text(move || {
                                    if is_open {
                                        "收起"
                                    } else if store.remote_jar_bridge_connected.get() {
                                        "已连接"
                                    } else if store.remote_jar_bridge_pending_verify.get() {
                                        "待验证"
                                    } else if !store.remote_jar_bridge_url.with(|s| s.trim().is_empty())
                                        || store.remote_jar_bridge_read_error.with(Option::is_some)
                                    {
                                        "已断开"
                                    } else {
                                        "展开配置"
                                    }
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().accent_foreground),
                            )
                            .child(app_icon(
                                if is_open {
                                    AppIcon::ChevronDown
                                } else {
                                    AppIcon::Shared(TvIcon::ChevronRight)
                                },
                                14.0,
                                IconColors::muted(is_dark),
                            )),
                    ),
            )
            .child(is_open.then(|| {
                view()
                    .pt_1()
                    .gap(px(10.0))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(form_field(
                                "安卓端桥接地址",
                                input()
                                    .test_id("input-jar-bridge-url")
                                    .value(store.remote_jar_bridge_url)
                                    .on_change(move |v: &str| {
                                        store.remote_jar_bridge_url.set(v.to_string())
                                    })
                                    .placeholder("http://192.168.1.8:9978/t4")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            ))
                            .child(form_field(
                                "安全配对码（PIN，选填）",
                                input()
                                    .test_id("input-jar-bridge-pin")
                                    .masked(true)
                                    .value(store.remote_jar_bridge_pin)
                                    .on_change(move |v: &str| {
                                        store.remote_jar_bridge_pin.set(v.to_string())
                                    })
                                    .placeholder("输入新 PIN 可更新，同节点留空保留，换节点会自动清除")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )),
                    )
                    .child(
                        text(move || {
                            if store.remote_jar_bridge_legacy_unbound.get()
                                && !store.can_confirm_legacy_bridge_pin()
                            {
                                "节点地址已变更，无法将旧版配对码绑定到新节点；请直接输入新节点的 PIN 后保存，或恢复原地址后再确认绑定。"
                            } else if store.remote_jar_bridge_has_pin.get() {
                                "已保存安全配对码（PIN）；同节点留空保存会保留原 PIN，更换节点地址时会自动清除，不会发送给新节点。"
                            } else {
                                "未保存安全配对码（PIN），如安卓端已开启 PIN 请在此填写。"
                            }
                        })
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(dynamic(move || {
                                store.remote_jar_bridge_read_error.with(Option::is_some).then(|| {
                                    app_button(
                                        "btn-retry-jar-bridge-load",
                                        ButtonVariant::Secondary,
                                        "重试读取",
                                        move || store.retry_load_remote_jar_bridge_settings(),
                                    )
                                })
                            }))
                            .child(dynamic(move || {
                                store.can_confirm_legacy_bridge_pin().then(|| {
                                    app_button(
                                        "btn-confirm-legacy-bridge-pin",
                                        ButtonVariant::Secondary,
                                        "确认绑定当前节点",
                                        move || store.confirm_bind_legacy_bridge_pin(),
                                    )
                                })
                            }))
                            .child(dynamic(move || {
                                store.remote_jar_bridge_has_pin.get().then(|| {
                                    app_button(
                                        "btn-clear-jar-bridge-pin",
                                        ButtonVariant::Secondary,
                                        "清除 PIN",
                                        move || store.confirm_clear_bridge_pin_open.set(true),
                                    )
                                })
                            }))
                            .child(app_button(
                                "btn-forget-jar-bridge",
                                ButtonVariant::Destructive,
                                "忘记配置",
                                move || {
                                    if store.remote_jar_bridge_url.with_untracked(|s| !s.trim().is_empty())
                                        || store.remote_jar_bridge_pin.with_untracked(|s| !s.trim().is_empty())
                                        || store.remote_jar_bridge_has_pin.get_untracked()
                                    {
                                        store.confirm_forget_bridge_open.set(true);
                                    } else {
                                        store.show_toast("当前未保存爬虫桥地址或配对码");
                                    }
                                },
                            ))
                            .child(app_button(
                                "btn-clear-jar-bridge",
                                ButtonVariant::Secondary,
                                "断开",
                                move || store.disconnect_remote_jar_bridge(),
                            ))
                            .child(dynamic(move || {
                                // HIG-23: Disable save/enable when URL is blank without rebuilding the parent input card!
                                let url_empty =
                                    store.remote_jar_bridge_url.with(|s| s.trim().is_empty());
                                button()
                                    .test_id("btn-save-jar-bridge")
                                    .disabled(url_empty)
                                    .h(px(36.0))
                                    .px_4()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().primary)
                                    .opacity(if url_empty { 0.45 } else { 1.0 })
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_press(move || store.save_remote_jar_bridge_settings())
                                    .child(
                                        text("保存并启用")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().primary_foreground),
                                    )
                            })),
                    )
            }))
    })
}

fn cloud_drive_card(store: AppStore) -> impl IntoElement {
    let expanded = signal(false);
    let reveal_secrets = signal(false);
    dynamic(move || {
        let is_open = expanded.get();
        let is_dark = is_store_dark(store);
        let masked = !reveal_secrets.get();
        let configured_count = [
            store.cloud_quark_cookie.get(),
            store.cloud_uc_cookie.get(),
            store.cloud_ali_token.get(),
            store.cloud_115_cookie.get(),
            store.cloud_bili_cookie.get(),
        ]
        .iter()
        .filter(|s| !s.trim().is_empty())
        .count();

        settings_card()
            .gap(px(10.0))
            .child(
                button()
                    .test_id("btn-toggle-cloud-drive-card")
                    .w_full()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_press(move || expanded.update(|v| *v = !*v))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(3.0))
                            .child(
                                text("网盘账号预配置（支持扫码登录）")
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().card_foreground),
                            )
                            .child(
                                text(move || store.cloud_drive_status.get())
                                    .test_id("cloud-drive-status")
                                    .text_xs()
                                    .number_of_lines(2)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                text(if is_open {
                                    "收起".to_string()
                                } else if configured_count > 0 {
                                    format!("已配置 {configured_count} 项")
                                } else {
                                    "展开配置".to_string()
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .tabular_nums()
                                .text_color(move || theme().accent_foreground),
                            )
                            .child(app_icon(
                                if is_open {
                                    AppIcon::ChevronDown
                                } else {
                                    AppIcon::Shared(TvIcon::ChevronRight)
                                },
                                14.0,
                                IconColors::muted(is_dark),
                            )),
                    ),
            )
            .child(is_open.then(|| {
                let qr_providers = [
                    (
                        CloudQrProvider::Quark,
                        !store.cloud_quark_cookie.get().trim().is_empty(),
                    ),
                    (
                        CloudQrProvider::Uc,
                        !store.cloud_uc_cookie.get().trim().is_empty(),
                    ),
                    (
                        CloudQrProvider::Ali,
                        !store.cloud_ali_token.get().trim().is_empty(),
                    ),
                    (
                        CloudQrProvider::Pan115,
                        !store.cloud_115_cookie.get().trim().is_empty(),
                    ),
                    (
                        CloudQrProvider::Bili,
                        !store.cloud_bili_cookie.get().trim().is_empty(),
                    ),
                ];
                view()
                    .pt_1()
                    .gap(px(10.0))
                    .child(
                        view()
                            .p_3()
                            .gap(px(8.0))
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().muted.opacity(0.7))
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                text("一键扫码登录（免手动复制 Cookie / Token）")
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(view().flex_row().flex_wrap().gap(px(8.0)).children(
                                qr_providers.into_iter().map(move |(provider, configured)| {
                                    let tid = format!("btn-qr-cloud-{}", provider.id());
                                    button()
                                        .test_id(&tid)
                                        .h(px(34.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || {
                                            if configured {
                                                theme().accent
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if configured {
                                                theme().primary.opacity(0.55)
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.bg(move || theme().accent))
                                        .on_press(move || store.start_cloud_qr_login(provider))
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::PushQr),
                                            13.0,
                                            if configured {
                                                IconColors::primary(is_dark)
                                            } else {
                                                IconColors::fg(is_dark)
                                            },
                                        ))
                                        .child(
                                            text(format!(
                                                "{}扫码{}",
                                                provider.short_label(),
                                                if configured { " · 已配" } else { "" }
                                            ))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if configured {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            }),
                                        )
                                }),
                            )),
                    )
                    .child(form_field(
                        "夸克网盘 Cookie",
                        input()
                            .test_id("input-cloud-quark")
                            .masked(masked)
                            .value(store.cloud_quark_cookie)
                            .on_change(move |v: &str| store.cloud_quark_cookie.set(v.to_string()))
                            .placeholder("粘贴夸克网页端 Cookie（含 __pus / __kp）")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ))
                    .child(form_field(
                        "UC 网盘 Cookie",
                        input()
                            .test_id("input-cloud-uc")
                            .masked(masked)
                            .value(store.cloud_uc_cookie)
                            .on_change(move |v: &str| store.cloud_uc_cookie.set(v.to_string()))
                            .placeholder("粘贴 UC 网盘 Cookie")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(form_field(
                                "阿里云盘 Refresh Token",
                                input()
                                    .test_id("input-cloud-ali")
                                    .masked(masked)
                                    .value(store.cloud_ali_token)
                                    .on_change(move |v: &str| {
                                        store.cloud_ali_token.set(v.to_string())
                                    })
                                    .placeholder("32位 Refresh Token")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            ))
                            .child(form_field(
                                "115 网盘 Cookie",
                                input()
                                    .test_id("input-cloud-115")
                                    .masked(masked)
                                    .value(store.cloud_115_cookie)
                                    .on_change(move |v: &str| {
                                        store.cloud_115_cookie.set(v.to_string())
                                    })
                                    .placeholder("UID / CID / SEID")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )),
                    )
                    .child(form_field(
                        "哔哩哔哩 Cookie（SESSDATA）",
                        input()
                            .test_id("input-cloud-bili")
                            .masked(masked)
                            .value(store.cloud_bili_cookie)
                            .on_change(move |v: &str| store.cloud_bili_cookie.set(v.to_string()))
                            .placeholder("粘贴 B站 Cookie（解锁高画质）")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(app_button(
                                "btn-toggle-cloud-reveal",
                                ButtonVariant::Secondary,
                                if masked {
                                    "显示明文"
                                } else {
                                    "隐藏凭据"
                                },
                                move || reveal_secrets.update(|v| *v = !*v),
                            ))
                            .child(app_button(
                                "btn-save-cloud-drive",
                                ButtonVariant::Primary,
                                "保存凭据",
                                move || store.save_cloud_drive_settings(),
                            )),
                    )
            }))
    })
}

fn webdav_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        settings_card()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        text("WebDAV 跨端同步（加密存储）")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .number_of_lines(1)
                            .text_color(move || theme().card_foreground),
                    )
                    .child(app_button(
                        "btn-webdav-sync",
                        ButtonVariant::Secondary,
                        "立即同步",
                        move || store.sync_webdav_now(),
                    )),
            )
            .child(
                text(move || store.webdav_sync_status.get())
                    .test_id("webdav-sync-status")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(form_field(
                "WebDAV 服务器地址",
                input()
                    .test_id("input-webdav-endpoint")
                    .value(store.webdav_endpoint)
                    .on_change(move |v: &str| store.webdav_endpoint.set(v.to_string()))
                    .placeholder("https://dav.example.com/dav")
                    .px_3()
                    .py_2()
                    .rounded(px(Radius::BADGE))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().input)
                    .text_sm()
                    .text_color(move || theme().foreground),
            ))
            .child(form_field(
                "远端路径",
                input()
                    .test_id("input-webdav-path")
                    .value(store.webdav_remote_path)
                    .on_change(move |v: &str| store.webdav_remote_path.set(v.to_string()))
                    .placeholder("omnibox/sync_snapshot.json")
                    .px_3()
                    .py_2()
                    .rounded(px(Radius::BADGE))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().input)
                    .text_sm()
                    .text_color(move || theme().foreground),
            ))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(form_field(
                        "用户名",
                        input()
                            .test_id("input-webdav-username")
                            .value(store.webdav_username)
                            .on_change(move |v: &str| store.webdav_username.set(v.to_string()))
                            .placeholder("账户名")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ))
                    .child(form_field(
                        "密码 / 应用令牌",
                        input()
                            .test_id("input-webdav-password")
                            .masked(true)
                            .value(store.webdav_password)
                            .on_change(move |v: &str| store.webdav_password.set(v.to_string()))
                            .placeholder("••••••••")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )),
            )
    })
}

fn logs_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let is_dark = is_store_dark(store);
        settings_card()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        text("运行日志（本地滚动日志，自动脱敏凭据）")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w(px(160.0))
                            .number_of_lines(1)
                            .text_color(move || theme().card_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .child(app_button(
                                "btn-refresh-logs",
                                ButtonVariant::Secondary,
                                "刷新",
                                move || store.refresh_logs(),
                            ))
                            .child(
                                button()
                                    .test_id("btn-export-logs")
                                    .h(px(36.0))
                                    .px_3()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.0))
                                    .overflow_hidden()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.export_logs())
                                    .child(app_icon(AppIcon::Export, 15.0, IconColors::fg(is_dark)))
                                    .child(
                                        text("导出日志")
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || theme().secondary_foreground),
                                    ),
                            ),
                    ),
            )
            .child(crate::components::privacy::controls(store))
            .child(dynamic(move || {
                let lines = store.recent_logs.get();
                if lines.is_empty() {
                    return view()
                        .child(
                            text("当前尚无运行日志记录")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element();
                }
                scroll()
                    .h(px(144.0))
                    .rounded(px(Radius::BADGE))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(view().p_3().gap_1().children(lines.into_iter().map(|line| {
                        text(line)
                            .text_xs()
                            .tabular_nums()
                            .text_color(move || theme().muted_foreground)
                    })))
                    .into_element()
            }))
    })
}

fn setting_row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
) -> impl IntoElement {
    view()
        .gap(px(8.0))
        .child(
            view()
                .gap(px(2.0))
                .child(
                    text(title)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().card_foreground),
                )
                .child(
                    text(description)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(control)
}

fn dev_layout_preview_card(store: AppStore) -> impl IntoElement {
    let expanded = signal(false);
    dynamic(move || {
        let is_open = expanded.get();
        let is_dark = is_store_dark(store);
        let layout_opts = vec![
            (
                "auto".to_string(),
                "自动".to_string(),
                "btn-layout-auto".to_string(),
            ),
            (
                "desktop".to_string(),
                "桌面端".to_string(),
                "btn-layout-desktop".to_string(),
            ),
            (
                "tv".to_string(),
                "TV 大屏".to_string(),
                "btn-layout-tv".to_string(),
            ),
            (
                "mobile".to_string(),
                "移动端".to_string(),
                "btn-layout-mobile".to_string(),
            ),
        ];
        view()
            .p(px(14.0))
            .gap(px(10.0))
            .rounded(px(Radius::CARD))
            .bg(move || theme().card.opacity(0.65))
            .border_1()
            .border_color(move || theme().border.opacity(0.6))
            .child(
                button()
                    .test_id("btn-toggle-dev-layout")
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .on_press(move || expanded.update(|v| *v = !*v))
                    .child(
                        text("高级 · 开发者布局预览（仅本次临时生效，重启恢复默认）")
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(app_icon(
                        if is_open {
                            AppIcon::ChevronDown
                        } else {
                            AppIcon::Shared(TvIcon::ChevronRight)
                        },
                        14.0,
                        IconColors::muted(is_dark),
                    )),
            )
            .child(is_open.then(|| {
                view()
                    .gap(px(8.0))
                    .child(segmented_control(
                        layout_opts,
                        move || store.layout_override.get(),
                        move |mode| store.set_layout_override(&mode),
                    ))
                    .child(store.is_previewing_layout().then(|| {
                        app_button(
                            "btn-exit-layout-preview",
                            ButtonVariant::Secondary,
                            "退出预览并恢复默认布局",
                            move || store.set_layout_override("auto"),
                        )
                    }))
            }))
    })
}

fn form_field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(180.0))
        .gap(px(4.0))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
        .child(control)
}
