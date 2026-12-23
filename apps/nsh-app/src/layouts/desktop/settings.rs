//! Desktop Settings screen (spec §2.8): responsive 2-column layout (`C >= 960`)
//! - Left column: Morphology/Appearance/Liquid Glass + Player/Subscription/LAN Push
//! - Right column: Encrypted WebDAV sync + Rolling Logs viewer/exporter

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    segmented_control, segmented_control_enabled, toggle_switch,
};
use crate::layouts::desktop::desktop_content_width;
use crate::state::AppStore;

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
            .pb(px(24.0))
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
                    .child(status_and_push_card(store));

                let right_col = view()
                    .w(px(col_w))
                    .gap(px(20.0))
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

fn appearance_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let solid = cfg.reduce_transparency;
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
        let appearance_opts = vec![
            (
                "dark".to_string(),
                "深色影院".to_string(),
                "btn-appearance-dark".to_string(),
            ),
            (
                "light".to_string(),
                "浅色画廊".to_string(),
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

        let card = view()
            .p(px(18.0))
            .gap(px(14.0))
            .rounded(px(Radius::CARD))
            .child(
                text("界面形态与外观")
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().card_foreground),
            )
            .child(setting_row(
                "界面形态",
                "自动识别或手动切换桌面 / TV / 移动壳。",
                segmented_control(
                    layout_opts,
                    move || store.layout_override.get(),
                    move |mode| store.set_layout_override(&mode),
                ),
            ))
            .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
            .child(setting_row(
                "外观主题",
                "深色影院或浅色画廊。",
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
            ));
        apply_liquid_glass(card, GlassKind::Panel, cfg)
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

        let card = view()
            .p(px(18.0))
            .gap(px(12.0))
            .rounded(px(Radius::CARD))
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
            );
        apply_liquid_glass(card, GlassKind::Panel, cfg)
    })
}

fn cloud_drive_card(store: AppStore) -> impl IntoElement {
    let reveal_secrets = signal(false);
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let masked = !reveal_secrets.get();
        let card = view()
            .p(px(18.0))
            .gap(px(10.0))
            .rounded(px(Radius::CARD))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        text("网盘账号预配置（夸克 / UC / 阿里 / 115 / B站）")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .number_of_lines(1)
                            .text_color(move || theme().card_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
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
                    ),
            )
            .child(
                text(move || store.cloud_drive_status.get())
                    .test_id("cloud-drive-status")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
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
                            .on_change(move |v: &str| store.cloud_ali_token.set(v.to_string()))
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
                            .on_change(move |v: &str| store.cloud_115_cookie.set(v.to_string()))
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
            ));
        apply_liquid_glass(card, GlassKind::Panel, cfg)
    })
}

fn webdav_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let card = view()
            .p(px(18.0))
            .gap(px(12.0))
            .rounded(px(Radius::CARD))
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
                        ButtonVariant::Primary,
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
            );
        apply_liquid_glass(card, GlassKind::Panel, cfg)
    })
}

fn logs_card(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let card = view()
            .p(px(18.0))
            .gap(px(12.0))
            .rounded(px(Radius::CARD))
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
                                    .bg(move || {
                                        if is_dark {
                                            theme().primary
                                        } else {
                                            theme().accent_foreground
                                        }
                                    })
                                    .cursor_pointer()
                                    .on_press(move || store.export_logs())
                                    .child(app_icon(
                                        AppIcon::Export,
                                        15.0,
                                        if is_dark {
                                            IconColors::primary_fg(true)
                                        } else {
                                            IconColors::white()
                                        },
                                    ))
                                    .child(
                                        text("导出日志")
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if is_dark {
                                                    theme().primary_foreground
                                                } else {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                }
                                            }),
                                    ),
                            ),
                    ),
            )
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
            }));
        apply_liquid_glass(card, GlassKind::Panel, cfg)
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
