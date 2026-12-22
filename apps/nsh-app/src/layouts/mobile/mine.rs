//! Mobile "我的" hub (Infuse / VidHub style): History, Favorites, Repo trigger,
//! encrypted WebDAV sync, Appearance / Liquid Glass / Reduce Transparency / Layout Mode,
//! and Rolling Log viewer/exporter.

use nsh_base::{input, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    empty_state, segmented_control, toggle_switch,
};
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_mine_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px_4()
            .pt_4()
            .pb(px(92.0))
            .gap_4()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("我的")
                            .text_size(px(26.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(app_button(
                        "mobile-mine-open-repo",
                        ButtonVariant::Primary,
                        "仓库配置",
                        move || store.repo_modal_open.set(true),
                    )),
            )
            .child(
                // Watch History section
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let items = store.history_items.get();
                    let panel = view()
                        .p_4()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            text("观看历史")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(if items.is_empty() {
                            empty_state(EmptySize::Card, "史", "暂无观看记录", None, None, None)
                                .into_element()
                        } else {
                            view()
                                .gap_2()
                                .children(items.into_iter().take(5).map(move |item| {
                                    let sk = item.site_key.clone();
                                    let vid = item.vod_id.clone();
                                    view()
                                        .test_id(&format!("mobile-history-{}", item.vod_id))
                                        .p_3()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().muted)
                                        .on_press(move || {
                                            store.open_detail(sk.clone(), vid.clone())
                                        })
                                        .child(
                                            text(item.title)
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(format!(
                                                "{} · {}",
                                                item.episode_name,
                                                format_duration_ms(item.position_ms.max(0) as u64)
                                            ))
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                        )
                                }))
                                .into_element()
                        });
                    apply_liquid_glass(panel, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // Favorites section
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let items = store.favorite_items.get();
                    let panel = view()
                        .p_4()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            text("我的收藏")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(if items.is_empty() {
                            empty_state(EmptySize::Card, "藏", "暂无收藏影片", None, None, None)
                                .into_element()
                        } else {
                            view()
                                .gap_2()
                                .children(items.into_iter().take(5).map(move |item| {
                                    let sk = item.site_key.clone();
                                    let vid = item.vod_id.clone();
                                    view()
                                        .test_id(&format!("mobile-fav-{}", item.vod_id))
                                        .p_3()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().muted)
                                        .on_press(move || {
                                            store.open_detail(sk.clone(), vid.clone())
                                        })
                                        .child(
                                            text(item.title)
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                }))
                                .into_element()
                        });
                    apply_liquid_glass(panel, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // Layout & Appearance & Liquid Glass Controls
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let layout_opts = vec![
                        (
                            "auto".to_string(),
                            "自动".to_string(),
                            "btn-layout-auto".to_string(),
                        ),
                        (
                            "desktop".to_string(),
                            "桌面".to_string(),
                            "btn-layout-desktop".to_string(),
                        ),
                        (
                            "tv".to_string(),
                            "TV".to_string(),
                            "btn-layout-tv".to_string(),
                        ),
                        (
                            "mobile".to_string(),
                            "移动".to_string(),
                            "btn-layout-mobile".to_string(),
                        ),
                    ];
                    let appearance_opts = vec![
                        (
                            "dark".to_string(),
                            "深色".to_string(),
                            "btn-appearance-dark".to_string(),
                        ),
                        (
                            "light".to_string(),
                            "浅色".to_string(),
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
                    let panel = view()
                        .p_4()
                        .gap_3()
                        .rounded(px(Radius::CARD))
                        .child(
                            text("界面形态与外观")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(segmented_control(
                            layout_opts,
                            move || store.layout_override.get(),
                            move |mode| store.set_layout_override(&mode),
                        ))
                        .child(segmented_control(
                            appearance_opts,
                            move || store.appearance_mode.get(),
                            move |mode| store.set_appearance_mode(&mode),
                        ))
                        .child(segmented_control(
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
                        ))
                        .child(toggle_switch(
                            "toggle-reduce-transparency",
                            move || store.reduce_transparency.get(),
                            "减弱透明度",
                            "切换为实色高对比面板。",
                            move |enabled| store.set_reduce_transparency(enabled),
                        ));
                    apply_liquid_glass(panel, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // Encrypted WebDAV sync
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let panel = view()
                        .p_4()
                        .gap_2()
                        .rounded(px(Radius::CARD))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("WebDAV 跨端同步")
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(app_button(
                                    "btn-webdav-sync",
                                    ButtonVariant::Primary,
                                    "立即同步",
                                    move || store.sync_webdav_now(),
                                )),
                        )
                        .child(
                            input()
                                .test_id("input-webdav-endpoint")
                                .value(store.webdav_endpoint)
                                .on_change(move |v: &str| store.webdav_endpoint.set(v.to_string()))
                                .placeholder("https://dav.example.com/dav")
                                .px_3()
                                .py_2()
                                .rounded(px(Radius::BADGE))
                                .bg(move || theme().muted)
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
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
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            input()
                                .test_id("input-webdav-username")
                                .value(store.webdav_username)
                                .on_change(move |v: &str| store.webdav_username.set(v.to_string()))
                                .placeholder("用户名")
                                .px_3()
                                .py_2()
                                .rounded(px(Radius::BADGE))
                                .bg(move || theme().muted)
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            input()
                                .test_id("input-webdav-password")
                                .masked(true)
                                .value(store.webdav_password)
                                .on_change(move |v: &str| store.webdav_password.set(v.to_string()))
                                .placeholder("密码 / 令牌")
                                .px_3()
                                .py_2()
                                .rounded(px(Radius::BADGE))
                                .bg(move || theme().muted)
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || store.webdav_sync_status.get())
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        );
                    apply_liquid_glass(panel, GlassKind::Panel, cfg)
                }),
            )
            .child(
                // Rolling Logs
                dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let panel = view()
                        .p_4()
                        .gap_2()
                        .rounded(px(Radius::CARD))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text("运行日志")
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .child(app_button(
                                            "btn-refresh-logs",
                                            ButtonVariant::Secondary,
                                            "刷新",
                                            move || store.refresh_logs(),
                                        ))
                                        .child(app_button(
                                            "btn-export-logs",
                                            ButtonVariant::Primary,
                                            "导出",
                                            move || store.export_logs(),
                                        )),
                                ),
                        )
                        .child(dynamic(move || {
                            let lines = store.recent_logs.get();
                            view().gap_1().children(lines.into_iter().take(6).map(|l| {
                                text(l)
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground)
                            }))
                        }));
                    apply_liquid_glass(panel, GlassKind::Panel, cfg)
                }),
            ),
    )
}
