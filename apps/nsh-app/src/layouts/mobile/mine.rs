//! Mobile "我的" hub (spec §3.6):
//! - Header: 3D `brand_logo(32)` + "我的" + Folder `mobile-mine-open-repo`.
//! - Compact History (1st item `mobile-history-{vod_id}` + "全部") & Favorites (up to 3 mini posters + "全部").
//! - First-screen `界面形态与外观` (with `btn-layout-desktop` directly reachable!),
//!   glass intensity, and `reduce_transparency` toggle.
//! - LAN QR push trigger (`mobile-push-open`), encrypted WebDAV sync, and Rolling Logs.

use core_spider::CloudQrProvider;
use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo};
use crate::components::media_art::{friendly_site, media_art_frame};
use crate::components::update_modal::{
    update_inline_panel, update_route_description, update_route_selector,
};
use crate::design::{
    ButtonVariant, GlassConfig, Radius, app_button, is_store_dark, segmented_control_full_width,
    signal_success, toggle_switch,
};
use crate::layouts::mobile::is_ipad_top_tabs_layout;
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_mine_view(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);
    let scroll_ref = element_ref();
    store.active_scroll_ref.set(Some(scroll_ref));

    scroll()
        .element_ref(&scroll_ref)
        .flex_1()
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            if w > 120.0 {
                win_w.set(w);
            }
        })
        .child(dynamic(move || {
            let top_inset = safe_area().top.0;
            let bottom_inset = safe_area().bottom.0;
            let w = win_w.get().max(280.0);
            let h = store.window_height.get().max(280.0);
            let is_ipad_tabs = is_ipad_top_tabs_layout(w, h);
            let is_wide = w >= 740.0;
            let content_w = if is_wide { w.min(1080.0) } else { w };
            let side_pad = if is_wide {
                ((w - content_w) * 0.5).max(24.0).floor()
            } else {
                16.0
            };
            let top_pad = top_inset
                + if is_ipad_tabs && w < 960.0 {
                    62.0
                } else if is_ipad_tabs {
                    7.0
                } else {
                    6.0
                };
            let bottom_pad = bottom_inset + if is_ipad_tabs { 28.0 } else { 112.0 };
            let usable_w = (w - side_pad * 2.0).max(240.0);
            let route = store.route.get();
            let is_dark = is_store_dark(store);

            match route {
                Route::History => {
                    full_history_subview(store, top_pad, bottom_pad, side_pad, is_dark)
                        .into_element()
                }
                Route::Favorites => full_favorites_subview(
                    store,
                    top_pad,
                    bottom_pad,
                    side_pad,
                    usable_w,
                    is_ipad_tabs,
                    is_dark,
                )
                .into_element(),
                _ => {
                    mine_home(store, top_pad, bottom_pad, side_pad, is_wide, is_dark).into_element()
                }
            }
        }))
}

fn mine_home(
    store: AppStore,
    top_pad: f32,
    bottom_pad: f32,
    side_pad: f32,
    is_wide: bool,
    is_dark: bool,
) -> impl IntoElement {
    let cfg = GlassConfig::from_store(store);
    let solid = cfg.reduce_transparency;

    let primary_col = view()
        .gap(px(14.0))
        // Compact History summary (HIG-30: distinguishes load error vs empty; R8-HIG-06: persistent unsaved retry)
        .child(dynamic(move || {
            let items = store.history_items.get();
            let hist_err = store.history_load_error.get();
            let unsaved_entries = store.pending_unsaved_histories.get();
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
                                .min_h(px(44.0))
                                .px_2()
                                .items_center()
                                .justify_center()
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
                .child((!unsaved_entries.is_empty()).then(|| {
                    let count = unsaved_entries.len();
                    let label = unsaved_entries
                        .first()
                        .map(|e| {
                            format!(
                                "有 {count} 条进度暂未保存（{}）",
                                format_duration_ms(e.record.position_ms.max(0) as u64)
                            )
                        })
                        .unwrap_or_else(|| format!("有 {count} 条进度暂未保存"));
                    view()
                        .test_id("mobile-mine-unsaved-banner")
                        .p(px(10.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .rounded(px(Radius::CONTROL))
                        .bg(move || theme().accent.opacity(0.18))
                        .border_1()
                        .border_color(move || theme().primary.opacity(0.55))
                        .child(
                            text(label)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(crate::design::app_button_touch(
                            "mobile-mine-btn-retry-save-unsaved",
                            ButtonVariant::Primary,
                            "重试保存",
                            move || store.retry_save_pending_history(None),
                        ))
                }))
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
                                    first.poster.as_deref(),
                                    96.0,
                                    54.0,
                                    Radius::BADGE,
                                    true,
                                ))
                                .child((dur > 0).then(|| {
                                    view()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(3.0))
                                        .bg(rgba(0xffffff38))
                                        .child(view().h_full().w(relative(pct)).bg(rgb(0x4a9eff)))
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
                } else if let Some(err) = hist_err {
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            text(format!("读取失败：{err}"))
                                .flex_1()
                                .min_w(px(0.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(app_button(
                            "mobile-mine-history-retry",
                            ButtonVariant::Secondary,
                            "重试",
                            move || store.refresh_library(),
                        ))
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
        // Compact Favorites summary (up to 3 mini 68×102 posters — HIG-30)
        .child(dynamic(move || {
            let items = store.favorite_items.get();
            let fav_err = store.favorites_load_error.get();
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
                                .min_h(px(44.0))
                                .px_2()
                                .items_center()
                                .justify_center()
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
                    if let Some(err) = fav_err {
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                text(format!("读取失败：{err}"))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(app_button(
                                "mobile-mine-favorites-retry",
                                ButtonVariant::Secondary,
                                "重试",
                                move || store.refresh_library(),
                            ))
                            .into_element()
                    } else {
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
                    }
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
        // FIRST-SCREEN Appearance & Liquid Glass Controls (clean consumer settings)
        .child({
            let appearance_opts = vec![
                (
                    "system".to_string(),
                    "跟随系统".to_string(),
                    "btn-appearance-system".to_string(),
                ),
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
            view()
                .p(px(14.0))
                .gap(px(10.0))
                .rounded(px(Radius::CARD))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    text("外观与显示")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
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
                ))
                .child(view().h(px(1.0)).bg(move || theme().border.opacity(0.6)))
                .child(toggle_switch(
                    "mobile-toggle-live-auto-play",
                    move || store.live_auto_play.get(),
                    "进入直播页自动播放",
                    "关闭后点进直播页不自动出声，手动选台后再开始播放。",
                    move |enabled| store.set_live_auto_play(enabled),
                ))
        })
        // In-App Update Card (current version, auto-check, 3 parallel download routes, check button)
        .child(mobile_update_card(store))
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
        );

    let secondary_col = view()
        .gap(px(14.0))
        // Android LAN T4 Spider Bridge (Progressive Disclosure standard content card)
        .child({
            let bridge_open = signal(false);
            dynamic(move || {
                let open = bridge_open.get();
                view()
                    .p(px(14.0))
                    .gap(px(8.0))
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        button()
                            .test_id("btn-toggle-jar-bridge-card")
                            .w_full()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .on_press(move || bridge_open.update(|v| *v = !*v))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text("局域网爬虫桥（T4）")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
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
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(
                                        text(move || {
                                            if open {
                                                "收起"
                                            } else if store.remote_jar_bridge_connected.get() {
                                                "已连接"
                                            } else if store.remote_jar_bridge_pending_verify.get() {
                                                "待验证"
                                            } else if !store
                                                .remote_jar_bridge_url
                                                .with(|s| s.trim().is_empty())
                                                || store
                                                    .remote_jar_bridge_read_error
                                                    .with(Option::is_some)
                                            {
                                                "已断开"
                                            } else {
                                                "展开"
                                            }
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                    )
                                    .child(app_icon(
                                        if open {
                                            AppIcon::ChevronDown
                                        } else {
                                            AppIcon::Shared(TvIcon::ChevronRight)
                                        },
                                        14.0,
                                        IconColors::muted(is_dark),
                                    )),
                            ),
                    )
                    .child(open.then(|| {
                        view()
                            .pt_1()
                            .gap(px(8.0))
                            .child(
                                input()
                                    .test_id("input-jar-bridge-url")
                                    .value(store.remote_jar_bridge_url)
                                    .on_change(move |v: &str| {
                                        store.remote_jar_bridge_url.set(v.to_string())
                                    })
                                    .placeholder("http://192.168.1.8:9978/t4（安卓端局域网桥地址）")
                                    .min_h(px(44.0))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                input()
                                    .test_id("input-jar-bridge-pin")
                                    .masked(true)
                                    .value(store.remote_jar_bridge_pin)
                                    .on_change(move |v: &str| {
                                        store.remote_jar_bridge_pin.set(v.to_string())
                                    })
                                    .placeholder("输入新 PIN 可更新，同节点留空保留，换节点会自动清除")
                                    .min_h(px(44.0))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(move || {
                                    if store.remote_jar_bridge_legacy_unbound.get()
                                        && !store.can_confirm_legacy_bridge_pin()
                                    {
                                        "节点地址已变更，无法绑定旧版 PIN；请直接输入新节点 PIN 后启用，或恢复原地址后再确认绑定。"
                                    } else if store.remote_jar_bridge_has_pin.get() {
                                        "已保存 PIN；同节点留空启用会保留原 PIN，更换节点地址时会自动清除，不会发往新节点。"
                                    } else {
                                        "未保存 PIN，如安卓端开启了配对码请在此填写。"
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
                                    .gap(px(6.0))
                                    .child(dynamic(move || {
                                        store
                                            .remote_jar_bridge_read_error
                                            .with(Option::is_some)
                                            .then(|| {
                                                crate::design::app_button_touch(
                                                    "btn-retry-jar-bridge-load",
                                                    ButtonVariant::Secondary,
                                                    "重试读取",
                                                    move || {
                                                        store.retry_load_remote_jar_bridge_settings(
                                                        )
                                                    },
                                                )
                                            })
                                    }))
                                    .child(dynamic(move || {
                                        store.can_confirm_legacy_bridge_pin().then(|| {
                                            crate::design::app_button_touch(
                                                "btn-confirm-legacy-bridge-pin",
                                                ButtonVariant::Secondary,
                                                "确认绑定节点",
                                                move || store.confirm_bind_legacy_bridge_pin(),
                                            )
                                        })
                                    }))
                                    .child(dynamic(move || {
                                        store.remote_jar_bridge_has_pin.get().then(|| {
                                            crate::design::app_button_touch(
                                                "btn-clear-jar-bridge-pin",
                                                ButtonVariant::Secondary,
                                                "清除 PIN",
                                                move || {
                                                    store.confirm_clear_bridge_pin_open.set(true)
                                                },
                                            )
                                        })
                                    }))
                                    .child(crate::design::app_button_touch(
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
                                    .child(crate::design::app_button_touch(
                                        "btn-clear-jar-bridge",
                                        ButtonVariant::Secondary,
                                        "断开",
                                        move || store.disconnect_remote_jar_bridge(),
                                    ))
                                    .child(dynamic(move || {
                                        // HIG-23: Disable save/enable when URL is blank without rebuilding the parent input card!
                                        let url_empty = store
                                            .remote_jar_bridge_url
                                            .with(|s| s.trim().is_empty());
                                        button()
                                            .test_id("btn-save-jar-bridge")
                                            .disabled(url_empty)
                                            .h(px(44.0))
                                            .px_4()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().primary)
                                            .opacity(if url_empty { 0.45 } else { 1.0 })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.save_remote_jar_bridge_settings()
                                            })
                                            .child(
                                                text("启用")
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().primary_foreground),
                                            )
                                    })),
                            )
                    }))
            })
        })
        // Cloud-Drive Pre-Configuration (Progressive Disclosure standard content card)
        .child({
            let cloud_open = signal(false);
            let reveal_secrets = signal(false);
            dynamic(move || {
                let open = cloud_open.get();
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
                view()
                    .p(px(14.0))
                    .gap(px(8.0))
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        button()
                            .test_id("btn-toggle-cloud-drive-card")
                            .w_full()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .on_press(move || cloud_open.update(|v| *v = !*v))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text("网盘账号（扫码 / Cookie）")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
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
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(
                                        text(if open {
                                            "收起".to_string()
                                        } else if configured_count > 0 {
                                            format!("已配 {configured_count} 项")
                                        } else {
                                            "展开".to_string()
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(move || theme().accent_foreground),
                                    )
                                    .child(app_icon(
                                        if open {
                                            AppIcon::ChevronDown
                                        } else {
                                            AppIcon::Shared(TvIcon::ChevronRight)
                                        },
                                        14.0,
                                        IconColors::muted(is_dark),
                                    )),
                            ),
                    )
                    .child(open.then(|| {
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
                            .gap(px(8.0))
                            .child(
                                view()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().muted.opacity(0.7))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text("一键扫码登录（自动获取并加密保存）")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(view().flex_row().flex_wrap().gap(px(8.0)).children(
                                        qr_providers.into_iter().map(
                                            move |(provider, configured)| {
                                                let tid = format!("btn-qr-cloud-{}", provider.id());
                                                button()
                                                    .test_id(&tid)
                                                    .h(px(44.0))
                                                    .px_3()
                                                    .flex_shrink_0()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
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
                                                    .on_press(move || {
                                                        store.start_cloud_qr_login(provider)
                                                    })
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
                                                            if configured { " ✓" } else { "" }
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
                                            },
                                        ),
                                    )),
                            )
                            .child(
                                input()
                                    .test_id("input-cloud-quark")
                                    .masked(masked)
                                    .value(store.cloud_quark_cookie)
                                    .on_change(move |v: &str| {
                                        store.cloud_quark_cookie.set(v.to_string())
                                    })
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
                                    .on_change(move |v: &str| {
                                        store.cloud_uc_cookie.set(v.to_string())
                                    })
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
                                    .on_change(move |v: &str| {
                                        store.cloud_ali_token.set(v.to_string())
                                    })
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
                                    .on_change(move |v: &str| {
                                        store.cloud_115_cookie.set(v.to_string())
                                    })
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
                                    .on_change(move |v: &str| {
                                        store.cloud_bili_cookie.set(v.to_string())
                                    })
                                    .placeholder("哔哩哔哩 Cookie（SESSDATA）")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .justify_end()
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
                            )
                    }))
            })
        })
        // WebDAV sync (Progressive Disclosure on Mobile to eliminate empty-form scroll wall)
        .child({
            let webdav_open = signal(false);
            dynamic(move || {
                let open = webdav_open.get();
                let configured = !store.webdav_endpoint.get().trim().is_empty();
                view()
                    .p(px(14.0))
                    .gap(px(8.0))
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        button()
                            .test_id("btn-toggle-webdav-card")
                            .w_full()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .on_press(move || webdav_open.update(|v| *v = !*v))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text("WebDAV 跨端同步")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || store.webdav_sync_status.get())
                                            .test_id("webdav-sync-status")
                                            .text_xs()
                                            .number_of_lines(6)
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(
                                        text(if open {
                                            "收起"
                                        } else if configured {
                                            "已配置"
                                        } else {
                                            "展开"
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                    )
                                    .child(app_icon(
                                        if open {
                                            AppIcon::ChevronDown
                                        } else {
                                            AppIcon::Shared(TvIcon::ChevronRight)
                                        },
                                        14.0,
                                        IconColors::muted(is_dark),
                                    )),
                            ),
                    )
                    .child(open.then(|| {
                        view()
                            .pt_1()
                            .gap(px(8.0))
                            .child(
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
                                    .on_change(move |v: &str| {
                                        store.webdav_username.set(v.to_string())
                                    })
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
                                    .on_change(move |v: &str| {
                                        store.webdav_password.set(v.to_string())
                                    })
                                    .placeholder("密码 / 令牌")
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().muted)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(view().flex_row().justify_end().child(app_button(
                                "btn-webdav-sync",
                                ButtonVariant::Primary,
                                "立即同步",
                                move || store.sync_webdav_now(),
                            )))
                    }))
            })
        })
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
                                    ButtonVariant::Secondary,
                                    "导出",
                                    move || store.export_logs(),
                                )),
                        ),
                )
                .child(crate::components::privacy::controls(store))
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
        // Collapsed developer layout preview disclosure (hidden from casual users)
        .child({
            let dev_open = signal(false);
            dynamic(move || {
                let open = dev_open.get();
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
                view()
                    .p(px(12.0))
                    .gap(px(10.0))
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card.opacity(0.65))
                    .border_1()
                    .border_color(move || theme().border.opacity(0.6))
                    .child(
                        button()
                            .test_id("btn-toggle-dev-layout")
                            .w_full()
                            .min_h(px(44.0))
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .on_press(move || dev_open.update(|v| *v = !*v))
                            .child(
                                text("高级 · 开发者布局预览（临时生效，重启自动恢复）")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(app_icon(
                                if open {
                                    AppIcon::ChevronDown
                                } else {
                                    AppIcon::Shared(TvIcon::ChevronRight)
                                },
                                14.0,
                                IconColors::muted(is_dark),
                            )),
                    )
                    .child(open.then(|| {
                        view()
                            .gap(px(8.0))
                            .child(segmented_control_full_width(
                                layout_opts,
                                move || store.layout_override.get(),
                                move |mode| store.set_layout_override(&mode),
                                false,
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
        });

    let body = if is_wide {
        view()
            .flex_row()
            .items_start()
            .gap(px(16.0))
            .child(primary_col.flex_1().min_w(px(0.0)))
            .child(secondary_col.flex_1().min_w(px(0.0)))
            .into_element()
    } else {
        view()
            .gap(px(14.0))
            .child(primary_col)
            .child(secondary_col)
            .into_element()
    };

    view()
        .px(px(side_pad))
        .pt(px(top_pad))
        .pb(px(bottom_pad))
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
                        .h(px(44.0))
                        .px_3()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(move || {
                            store.app_push_modal_open.set(false);
                            store.repo_modal_open.set(true);
                        })
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Folder),
                            15.0,
                            IconColors::fg(is_dark),
                        ))
                        .child(
                            text("仓库配置")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .number_of_lines(1)
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
        .child(body)
}

fn full_history_subview(
    store: AppStore,
    top_pad: f32,
    bottom_pad: f32,
    side_pad: f32,
    is_dark: bool,
) -> impl IntoElement {
    let items = store.history_items.get();
    let hist_err = store.history_load_error.get();
    let unsaved_entries = store.pending_unsaved_histories.get();
    let sites = store.sites.get();
    let mut seen_ids = std::collections::HashSet::new();
    view()
        .px(px(side_pad))
        .pt(px(top_pad))
        .pb(px(bottom_pad))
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
        .child((!unsaved_entries.is_empty()).then(|| {
            let count = unsaved_entries.len();
            let summary = unsaved_entries
                .first()
                .map(|e| {
                    format!(
                        "有 {count} 条观看进度暂未保存（如《{}》{}）",
                        e.record.title,
                        format_duration_ms(e.record.position_ms.max(0) as u64)
                    )
                })
                .unwrap_or_else(|| format!("有 {count} 条观看进度暂未保存"));
            view()
                .test_id("mobile-history-unsaved-banner")
                .p_3()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().accent.opacity(0.18))
                .border_1()
                .border_color(move || theme().primary.opacity(0.55))
                .child(
                    text(summary)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(crate::design::app_button_touch(
                    "mobile-btn-retry-save-unsaved",
                    ButtonVariant::Primary,
                    "重试保存",
                    move || store.retry_save_pending_history(None),
                ))
        }))
        .child(hist_err.map(|err| {
            view()
                .test_id("mobile-history-load-error")
                .p_3()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().destructive.opacity(0.14))
                .border_1()
                .border_color(move || theme().destructive.opacity(0.55))
                .child(
                    text(format!("读取历史失败：{err}"))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(app_button(
                    "mobile-history-retry",
                    ButtonVariant::Secondary,
                    "重试",
                    move || store.refresh_library(),
                ))
        }))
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
                            item.poster.as_deref(),
                            96.0,
                            54.0,
                            Radius::BADGE,
                            true,
                        ))
                        .child((dur > 0).then(|| {
                            view()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(3.0))
                                .bg(rgba(0xffffff38))
                                .child(view().h_full().w(relative(pct)).bg(rgb(0x4a9eff)))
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
    top_pad: f32,
    bottom_pad: f32,
    side_pad: f32,
    usable_w: f32,
    is_ipad_tabs: bool,
    is_dark: bool,
) -> impl IntoElement {
    let items = store.favorite_items.get();
    let fav_err = store.favorites_load_error.get();
    let mut seen_ids = std::collections::HashSet::new();
    let gap_x = 12.0;
    let cols = if is_ipad_tabs {
        ((usable_w + gap_x) / 140.0).floor().clamp(4.0, 7.0) as usize
    } else if usable_w >= 520.0 {
        ((usable_w + gap_x) / 128.0).floor().clamp(4.0, 6.0) as usize
    } else {
        3
    };
    let card_w = ((usable_w - gap_x * (cols as f32 - 1.0)) / cols as f32).floor();
    let card_h = (card_w * 1.5).round();
    view()
        .px(px(side_pad))
        .pt(px(top_pad))
        .pb(px(bottom_pad))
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
        .child(fav_err.map(|err| {
            view()
                .test_id("mobile-favorites-load-error")
                .p_3()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().destructive.opacity(0.14))
                .border_1()
                .border_color(move || theme().destructive.opacity(0.55))
                .child(
                    text(format!("读取收藏失败：{err}"))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(app_button(
                    "mobile-favorites-retry",
                    ButtonVariant::Secondary,
                    "重试",
                    move || store.refresh_library(),
                ))
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(gap_x))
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
                        .w(px(card_w))
                        .gap(px(6.0))
                        .child(
                            view()
                                .relative()
                                .w(px(card_w))
                                .h(px(card_h))
                                .rounded(px(Radius::CONTROL))
                                .overflow_hidden()
                                .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                                .child(media_art_frame(
                                    &item.title,
                                    item.poster.as_deref(),
                                    card_w,
                                    card_h,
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
                                                    "#7CC0FF",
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

fn mobile_update_card(store: AppStore) -> impl IntoElement {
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

        view()
            .test_id("mobile-update-card")
            .p(px(14.0))
            .gap(px(10.0))
            .rounded(px(Radius::CARD))
            .bg(move || theme().card)
            .border_1()
            .border_color(move || theme().border)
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
                                17.0,
                                IconColors::primary(is_dark),
                            ))
                            .child(
                                text("应用更新")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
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
                                            .test_id("mobile-current-version")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(latest_tag.map(|tag| {
                                view()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(AdaptiveColor::new(rgba(0x10b98122), rgba(0x10b9812b)))
                                    .child(
                                        text(format!("新版本 {tag}"))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(signal_success()),
                                    )
                            })),
                    ),
            )
            .child(toggle_switch(
                "mobile-toggle-update-auto-check",
                move || store.update_prefs.with(|p| p.auto_check),
                "自动检查更新",
                "启动时静默检测新版本，不打断播放。",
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(format!(
                                    "当前：{} — {}",
                                    selected_route.display_name(),
                                    update_route_description(selected_route)
                                ))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(update_route_selector(
                        store,
                        "mobile-update-route",
                        is_downloading,
                    )),
            )
            .child(update_inline_panel(store))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(app_button(
                        "mobile-check-update-btn",
                        ButtonVariant::Primary,
                        if checking {
                            "检查中..."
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
                            "mobile-open-update-modal-btn",
                            ButtonVariant::Secondary,
                            if is_downloading {
                                "弹窗进度"
                            } else {
                                "弹窗详情"
                            },
                            move || store.open_update_modal(),
                        )
                    })),
            )
    })
}
