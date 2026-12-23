//! Mobile "我的" hub (spec §3.6):
//! - Header: 3D `brand_logo(32)` + "我的" + Folder `mobile-mine-open-repo`.
//! - Compact History (1st item `mobile-history-{vod_id}` + "全部") & Favorites (up to 3 mini posters + "全部").
//! - First-screen `界面形态与外观` (with `btn-layout-desktop` directly reachable!),
//!   glass intensity, and `reduce_transparency` toggle.
//! - LAN QR push trigger (`mobile-push-open`), encrypted WebDAV sync, and Rolling Logs.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo};
use crate::components::media_art::{friendly_site, media_art_frame};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    segmented_control_full_width, toggle_switch,
};
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_mine_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(dynamic(move || {
        let top_inset = safe_area().top.0;
        let bottom_inset = safe_area().bottom.0;
        let route = store.route.get();
        let is_dark = store.appearance_mode.with(|m| m != "light");

        match route {
            Route::History => {
                full_history_subview(store, top_inset, bottom_inset, is_dark).into_element()
            }
            Route::Favorites => {
                full_favorites_subview(store, top_inset, bottom_inset, is_dark).into_element()
            }
            _ => mine_home(store, top_inset, bottom_inset, is_dark).into_element(),
        }
    }))
}

fn mine_home(
    store: AppStore,
    top_inset: f32,
    bottom_inset: f32,
    is_dark: bool,
) -> impl IntoElement {
    let cfg = GlassConfig::from_store(store);
    let solid = cfg.reduce_transparency;

    view()
        .px(px(16.0))
        .pt(px(top_inset + 6.0))
        .pb(px(bottom_inset + 112.0))
        .gap(px(14.0))
        // Header
        .child(
            view()
                .h(px(48.0))
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(brand_logo(32.0))
                        .child(
                            text("我的")
                                .text_size(px(24.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    button()
                        .test_id("mobile-mine-open-repo")
                        .accessibility_label("仓库配置")
                        .h(px(36.0))
                        .px_3()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .rounded(px(Radius::PILL))
                        .bg(move || {
                            if is_dark {
                                theme().primary
                            } else {
                                theme().accent_foreground
                            }
                        })
                        .on_press(move || {
                            store.app_push_modal_open.set(false);
                            store.repo_modal_open.set(true);
                        })
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Folder),
                            15.0,
                            if is_dark {
                                IconColors::primary_fg(true)
                            } else {
                                IconColors::white()
                            },
                        ))
                        .child(
                            text("仓库配置")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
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
        )
        // Compact History summary (keeps Appearance & Layout controls on the FIRST screen!)
        .child(dynamic(move || {
            let items = store.history_items.get();
            view()
                .p(px(12.0))
                .gap(px(10.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text("观看历史")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child((!items.is_empty()).then(|| {
                            button()
                                .on_press(move || {
                                    store.refresh_library();
                                    store.navigate_root(Route::History);
                                })
                                .child(
                                    text("全部")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                )
                        })),
                )
                .child(if let Some(first) = items.into_iter().next() {
                    let sk = first.site_key.clone();
                    let vid = first.vod_id.clone();
                    let pos = first.position_ms.max(0) as u64;
                    let dur = first.duration_ms.max(0) as u64;
                    let pct = if dur > 0 {
                        (pos as f32 / dur as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    view()
                        .test_id(&format!("mobile-history-{}", first.vod_id))
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                        .child(
                            view()
                                .relative()
                                .w(px(96.0))
                                .h(px(54.0))
                                .rounded(px(Radius::BADGE))
                                .overflow_hidden()
                                .child(media_art_frame(
                                    &first.title,
                                    None,
                                    96.0,
                                    54.0,
                                    Radius::BADGE,
                                    false,
                                ))
                                .child((dur > 0).then(|| {
                                    view()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(3.0))
                                        .bg(rgba(0xffffff38))
                                        .child(view().h_full().w(relative(pct)).bg(rgb(0xe5a93c)))
                                })),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(2.0))
                                .child(
                                    text(first.title)
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(format!(
                                        "{} · {}",
                                        first.episode_name,
                                        format_duration_ms(pos)
                                    ))
                                    .text_xs()
                                    .tabular_nums()
                                    .number_of_lines(1)
                                    .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .into_element()
                } else {
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::History),
                            16.0,
                            IconColors::muted(is_dark),
                        ))
                        .child(
                            text("还没有观看记录")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element()
                })
        }))
        // Compact Favorites summary (up to 3 mini 68×102 posters)
        .child(dynamic(move || {
            let items = store.favorite_items.get();
            view()
                .p(px(12.0))
                .gap(px(10.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text("我的收藏")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child((!items.is_empty()).then(|| {
                            button()
                                .on_press(move || {
                                    store.refresh_library();
                                    store.navigate_root(Route::Favorites);
                                })
                                .child(
                                    text("全部")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                )
                        })),
                )
                .child(if items.is_empty() {
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Favorite),
                            16.0,
                            IconColors::muted(is_dark),
                        ))
                        .child(
                            text("还没有收藏影片")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element()
                } else {
                    view()
                        .flex_row()
                        .gap(px(10.0))
                        .children(items.into_iter().take(3).map(move |item| {
                            let sk = item.site_key.clone();
                            let vid = item.vod_id.clone();
                            view()
                                .test_id(&format!("mobile-fav-{}", item.vod_id))
                                .w(px(68.0))
                                .gap(px(4.0))
                                .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                                .child(media_art_frame(
                                    &item.title,
                                    item.poster.as_deref(),
                                    68.0,
                                    102.0,
                                    Radius::BADGE,
                                    true,
                                ))
                                .child(
                                    text(item.title)
                                        .text_xs()
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                )
                        }))
                        .into_element()
                })
        }))
        // FIRST-SCREEN Layout & Appearance & Liquid Glass Controls
        .child({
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
            let panel = view()
                .p(px(14.0))
                .gap(px(10.0))
                .rounded(px(Radius::CARD))
                .child(
                    text("界面形态与外观")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(segmented_control_full_width(
                    layout_opts,
                    move || store.layout_override.get(),
                    move |mode| store.set_layout_override(&mode),
                    false,
                ))
                .child(segmented_control_full_width(
                    appearance_opts,
                    move || store.appearance_mode.get(),
                    move |mode| store.set_appearance_mode(&mode),
                    false,
                ))
                .child(segmented_control_full_width(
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
                ))
                .child(solid.then(|| {
                    text("减弱透明度已开启，浓度设置已保留（暂不可调）。")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                }))
                .child(toggle_switch(
                    "toggle-reduce-transparency",
                    move || store.reduce_transparency.get(),
                    "减弱透明度",
                    "切换为实色高对比面板。",
                    move |enabled| store.set_reduce_transparency(enabled),
                ));
            apply_liquid_glass(panel, GlassKind::Panel, cfg)
        })
        // LAN Push trigger button
        .child(
            button()
                .test_id("mobile-push-open")
                .h(px(48.0))
                .px_4()
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .flex_row()
                .items_center()
                .justify_between()
                .on_press(move || store.open_app_push_modal())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::PushQr),
                            18.0,
                            IconColors::primary(is_dark),
                        ))
                        .child(
                            text("局域网扫码推送")
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(app_icon(
                    AppIcon::Shared(TvIcon::ChevronRight),
                    16.0,
                    IconColors::muted(is_dark),
                )),
        )
        // Cloud-Drive Pre-Configuration (Quark / UC / Aliyun / 115 / Bili) with plaintext toggle
        .child({
            let reveal_secrets = signal(false);
            dynamic(move || {
                let masked = !reveal_secrets.get();
                view()
                    .p(px(14.0))
                    .gap(px(8.0))
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                text("网盘预配置（夸克 / UC / 阿里 / 115 / B站）")
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(app_button(
                                        "btn-toggle-cloud-reveal",
                                        ButtonVariant::Secondary,
                                        if masked { "明文" } else { "隐藏" },
                                        move || reveal_secrets.update(|v| *v = !*v),
                                    ))
                                    .child(app_button(
                                        "btn-save-cloud-drive",
                                        ButtonVariant::Primary,
                                        "保存",
                                        move || store.save_cloud_drive_settings(),
                                    )),
                            ),
                    )
                    .child(
                        input()
                            .test_id("input-cloud-quark")
                            .masked(masked)
                            .value(store.cloud_quark_cookie)
                            .on_change(move |v: &str| store.cloud_quark_cookie.set(v.to_string()))
                            .placeholder("夸克网盘 Cookie")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        input()
                            .test_id("input-cloud-uc")
                            .masked(masked)
                            .value(store.cloud_uc_cookie)
                            .on_change(move |v: &str| store.cloud_uc_cookie.set(v.to_string()))
                            .placeholder("UC 网盘 Cookie")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        input()
                            .test_id("input-cloud-ali")
                            .masked(masked)
                            .value(store.cloud_ali_token)
                            .on_change(move |v: &str| store.cloud_ali_token.set(v.to_string()))
                            .placeholder("阿里云盘 Refresh Token")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        input()
                            .test_id("input-cloud-115")
                            .masked(masked)
                            .value(store.cloud_115_cookie)
                            .on_change(move |v: &str| store.cloud_115_cookie.set(v.to_string()))
                            .placeholder("115 网盘 Cookie")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        input()
                            .test_id("input-cloud-bili")
                            .masked(masked)
                            .value(store.cloud_bili_cookie)
                            .on_change(move |v: &str| store.cloud_bili_cookie.set(v.to_string()))
                            .placeholder("哔哩哔哩 Cookie（SESSDATA）")
                            .px_3()
                            .py_2()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().muted)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(move || store.cloud_drive_status.get())
                            .test_id("cloud-drive-status")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            })
        })
        // WebDAV sync
        .child(
            view()
                .p(px(14.0))
                .gap(px(8.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            text("WebDAV 跨端同步")
                                .flex_1()
                                .min_w(px(0.0))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .number_of_lines(1)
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
                        .on_change(move |v: &str| store.webdav_remote_path.set(v.to_string()))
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
                        .test_id("webdav-sync-status")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        // Rolling Logs
        .child(
            view()
                .p(px(14.0))
                .gap(px(8.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text("运行日志")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap(px(8.0))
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
                })),
        )
}

fn full_history_subview(
    store: AppStore,
    top_inset: f32,
    bottom_inset: f32,
    is_dark: bool,
) -> impl IntoElement {
    let items = store.history_items.get();
    let sites = store.sites.get();
    let mut seen_ids = std::collections::HashSet::new();
    view()
        .px(px(16.0))
        .pt(px(top_inset + 6.0))
        .pb(px(bottom_inset + 12.0 + 64.0 + 24.0))
        .gap(px(14.0))
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            button()
                                .accessibility_label("返回我的")
                                .w(px(44.0))
                                .h(px(44.0))
                                .rounded(px(Radius::PILL))
                                .bg(move || theme().card)
                                .items_center()
                                .justify_center()
                                .on_press(move || store.navigate_root(Route::Settings))
                                .child(app_icon(
                                    AppIcon::Shared(TvIcon::Back),
                                    18.0,
                                    IconColors::fg(is_dark),
                                )),
                        )
                        .child(
                            text("全部观看历史")
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(app_button(
                    "btn-clear-history",
                    ButtonVariant::Secondary,
                    "清空",
                    move || store.confirm_clear_history_open.set(true),
                )),
        )
        .children(items.into_iter().map(move |item| {
            let sk = item.site_key.clone();
            let vid = item.vod_id.clone();
            let sk_del = item.site_key.clone();
            let vid_del = item.vod_id.clone();
            let title_del = item.title.clone();
            let site_lbl = if sk == "local_file" {
                "本地文件".to_string()
            } else {
                friendly_site(&sites, &sk)
            };
            let tid = if seen_ids.insert(item.vod_id.clone()) {
                format!("mobile-history-{}", item.vod_id)
            } else {
                format!("mobile-history-{}-{}", item.vod_id, item.site_key)
            };
            let pos = item.position_ms.max(0) as u64;
            let dur = item.duration_ms.max(0) as u64;
            let pct = if dur > 0 {
                (pos as f32 / dur as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            view()
                .test_id(&tid)
                .p(px(10.0))
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                .child(
                    view()
                        .relative()
                        .w(px(96.0))
                        .h(px(54.0))
                        .rounded(px(Radius::BADGE))
                        .overflow_hidden()
                        .child(media_art_frame(
                            &item.title,
                            None,
                            96.0,
                            54.0,
                            Radius::BADGE,
                            false,
                        ))
                        .child((dur > 0).then(|| {
                            view()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(3.0))
                                .bg(rgba(0xffffff38))
                                .child(view().h_full().w(relative(pct)).bg(rgb(0xe5a93c)))
                        })),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            text(item.title)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .number_of_lines(1)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(format!(
                                "{site_lbl} · {} · {}",
                                item.episode_name,
                                format_duration_ms(pos)
                            ))
                            .text_xs()
                            .tabular_nums()
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    button()
                        .accessibility_label("删除记录")
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(Radius::PILL))
                        .items_center()
                        .justify_center()
                        .on_press(move || {
                            store.confirm_delete_history.set(Some((
                                sk_del.clone(),
                                vid_del.clone(),
                                title_del.clone(),
                            )));
                        })
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Trash),
                            16.0,
                            IconColors::muted(is_dark),
                        )),
                )
        }))
        .child(when(store.history_has_more, move || {
            view().pt_2().items_center().child(app_button(
                "mobile-history-load-more",
                ButtonVariant::Secondary,
                "加载更多历史",
                move || store.load_more_history(),
            ))
        }))
}

fn full_favorites_subview(
    store: AppStore,
    top_inset: f32,
    bottom_inset: f32,
    is_dark: bool,
) -> impl IntoElement {
    let items = store.favorite_items.get();
    let mut seen_ids = std::collections::HashSet::new();
    view()
        .px(px(16.0))
        .pt(px(top_inset + 6.0))
        .pb(px(bottom_inset + 12.0 + 64.0 + 24.0))
        .gap(px(14.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    button()
                        .accessibility_label("返回我的")
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().card)
                        .items_center()
                        .justify_center()
                        .on_press(move || store.navigate_root(Route::Settings))
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Back),
                            18.0,
                            IconColors::fg(is_dark),
                        )),
                )
                .child(
                    text("全部收藏")
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .children(items.into_iter().map(move |item| {
                    let sk = item.site_key.clone();
                    let vid = item.vod_id.clone();
                    let sk_rm = item.site_key.clone();
                    let vid_rm = item.vod_id.clone();
                    let title_rm = item.title.clone();
                    let tid = if seen_ids.insert(item.vod_id.clone()) {
                        format!("mobile-fav-{}", item.vod_id)
                    } else {
                        format!("mobile-fav-{}-{}", item.vod_id, item.site_key)
                    };
                    view()
                        .test_id(&tid)
                        .w(px(108.0))
                        .gap(px(6.0))
                        .child(
                            view()
                                .relative()
                                .w(px(108.0))
                                .h(px(162.0))
                                .rounded(px(Radius::CONTROL))
                                .overflow_hidden()
                                .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                                .child(media_art_frame(
                                    &item.title,
                                    item.poster.as_deref(),
                                    108.0,
                                    162.0,
                                    Radius::CONTROL,
                                    true,
                                ))
                                .child(
                                    button()
                                        .accessibility_label("移出收藏")
                                        .absolute()
                                        .top(px(2.0))
                                        .right(px(2.0))
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || {
                                            store.confirm_remove_favorite.set(Some((
                                                sk_rm.clone(),
                                                vid_rm.clone(),
                                                title_rm.clone(),
                                            )));
                                        })
                                        .child(
                                            view()
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .rounded(px(Radius::PILL))
                                                .bg(rgba(0x09090bc0))
                                                .items_center()
                                                .justify_center()
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::FavoriteFilled),
                                                    13.0,
                                                    "#F4C76B",
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            text(item.title)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .number_of_lines(2)
                                .text_color(move || theme().foreground),
                        )
                })),
        )
        .child(when(store.favorites_has_more, move || {
            view().pt_2().items_center().child(app_button(
                "mobile-favorites-load-more",
                ButtonVariant::Secondary,
                "加载更多收藏",
                move || store.load_more_favorites(),
            ))
        }))
}
