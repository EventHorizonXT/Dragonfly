//! Desktop Settings screen with Atelier Liquid Glass grouped sections:
//! 1. 界面形态 & 外观 (Layout mode, Dark/Light appearance, Glass tint preset, Reduce transparency)
//! 2. WebDAV 跨端同步（加密存储，密码框 masked）
//! 3. 播放器与订阅状态
//! 4. 运行日志（本地滚动日志，自动脱敏凭据）(SPEC Section 8 Redline #4)

use nsh_base::{input, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    segmented_control, toggle_switch,
};
use crate::state::AppStore;

pub fn settings_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_5()
            .child(
                text("应用设置")
                    .text_size(px(20.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                // 1. Morphology & Appearance & Liquid Glass Controls (Kubai 020)
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let layout_opts = vec![
                        (
                            "auto".to_string(),
                            "自动检测".to_string(),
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
                            "清透 0.5".to_string(),
                            "btn-glass-light".to_string(),
                        ),
                        (
                            "1.0".to_string(),
                            "标准 1.0".to_string(),
                            "btn-glass-standard".to_string(),
                        ),
                        (
                            "1.4".to_string(),
                            "浓郁 1.4".to_string(),
                            "btn-glass-rich".to_string(),
                        ),
                    ];

                    let card = view()
                        .p_5()
                        .gap_4()
                        .rounded(px(Radius::CARD))
                        .child(
                            text("界面形态与外观")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().card_foreground),
                        )
                        .child(setting_row(
                            "界面形态偏好",
                            "支持按设备自动识别或手动覆盖桌面 / TV / 移动布局。",
                            segmented_control(
                                layout_opts,
                                move || store.layout_override.get(),
                                move |mode| store.set_layout_override(&mode),
                            ),
                        ))
                        .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
                        .child(setting_row(
                            "外观主题",
                            "切换 Nocturne Cinema 深色影院或 Warm Paper 浅色画廊。",
                            segmented_control(
                                appearance_opts,
                                move || store.appearance_mode.get(),
                                move |mode| store.set_appearance_mode(&mode),
                            ),
                        ))
                        .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
                        .child(setting_row(
                            "液态玻璃着浓度",
                            "调节桌面与移动端悬浮面板的着色与提亮强度（0.5 – 1.4）。",
                            segmented_control(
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
                            ),
                        ))
                        .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
                        .child(toggle_switch(
                            "toggle-reduce-transparency",
                            move || store.reduce_transparency.get(),
                            "减弱透明度（实色高对比回退）",
                            "立即将所有液态玻璃面板切换为实色表面与清晰边框，无模糊开销。",
                            move |enabled| store.set_reduce_transparency(enabled),
                        ));
                    apply_liquid_glass(card, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // 2. WebDAV Cross-Device Sync (Redline #3: masked password, zero plaintext logs)
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let card = view()
                        .p_5()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("WebDAV 跨端同步（加密存储）")
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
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
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_3()
                                .child(form_field(
                                    "WebDAV 地址",
                                    input()
                                        .test_id("input-webdav-endpoint")
                                        .value(store.webdav_endpoint)
                                        .on_change(move |v: &str| {
                                            store.webdav_endpoint.set(v.to_string())
                                        })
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
                                        .on_change(move |v: &str| {
                                            store.webdav_remote_path.set(v.to_string())
                                        })
                                        .placeholder("omnibox/sync_snapshot.json")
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
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_3()
                                .child(form_field(
                                    "用户名",
                                    input()
                                        .test_id("input-webdav-username")
                                        .value(store.webdav_username)
                                        .on_change(move |v: &str| {
                                            store.webdav_username.set(v.to_string())
                                        })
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
                                    "密码 / 应用令牌（掩码输入）",
                                    input()
                                        .test_id("input-webdav-password")
                                        .masked(true)
                                        .value(store.webdav_password)
                                        .on_change(move |v: &str| {
                                            store.webdav_password.set(v.to_string())
                                        })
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
                }),
            )
            .child(
                // 3. Player & subscription summary
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let card = view()
                        .p_5()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            text("播放器与订阅状态")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().card_foreground),
                        )
                        .child(
                            text(move || {
                                format!(
                                    "播放器后端：{}（优先 hwdec=auto-safe，支持外挂 ASS/SRT）",
                                    store.player_backend_name.get()
                                )
                            })
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                        )
                        .child(view().flex_row().child(app_button(
                            "btn-settings-open-repo",
                            ButtonVariant::Primary,
                            "管理订阅仓库",
                            move || store.repo_modal_open.set(true),
                        )));
                    apply_liquid_glass(card, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // 4. Rolling logs viewer & exporter (SPEC Redline #4)
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let card = view()
                        .p_5()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    text("运行日志（本地滚动日志，自动脱敏凭据）")
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().card_foreground),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .child(app_button(
                                            "btn-refresh-logs",
                                            ButtonVariant::Secondary,
                                            "刷新日志",
                                            move || store.refresh_logs(),
                                        ))
                                        .child(app_button(
                                            "btn-export-logs",
                                            ButtonVariant::Primary,
                                            "导出日志",
                                            move || store.export_logs(),
                                        )),
                                ),
                        )
                        .child(dynamic(move || {
                            let lines = store.recent_logs.get();
                            if lines.is_empty() {
                                return view().child(
                                    text("当前尚无运行日志记录")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                );
                            }
                            view()
                                .p_3()
                                .gap_1()
                                .rounded(px(Radius::BADGE))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().muted)
                                .border_1()
                                .border_color(move || theme().border)
                                .children(lines.into_iter().map(|line| {
                                    text(line)
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().muted_foreground)
                                }))
                        }));
                    apply_liquid_glass(card, GlassKind::Panel, cfg)
                }),
            ),
    )
}

fn setting_row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            view()
                .flex_1()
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
        .min_w(px(220.0))
        .gap_1()
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
        .child(control)
}
