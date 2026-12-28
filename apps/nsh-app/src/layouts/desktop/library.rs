//! Desktop Watch History & Favorites library screens (spec §2.7):
//! - History rows with `144×81` 16:9 widescreen art, real progress bar, friendly site name,
//!   resume & delete buttons, and a destructive confirmation dialog for Clear All.
//! - Favorites grid with 2:3 real cover / theatrical SVG posters and independent remove action.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{friendly_site, icon_empty_box, media_art_frame};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    is_store_dark,
};
use crate::layouts::desktop::desktop_content_width;
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn history_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px(px(24.0))
            .pt(px(80.0))
            .pb(px(24.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let is_dark = is_store_dark(store);
                let items = store.history_items.get();
                let sites = store.sites.get();
                let hist_err = store.history_load_error.get();
                let lib_loading = store.history_loading.get();
                let unsaved_entries = store.pending_unsaved_histories.get();

                view()
                    .w(px(content_w))
                    .gap(px(16.0))
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        text("观看历史")
                                            .text_size(px(26.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(format!("{} 条", items.len()))
                                            .text_sm()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(app_button(
                                "btn-clear-history",
                                ButtonVariant::Secondary,
                                "清空历史",
                                move || store.confirm_clear_history_open.set(true),
                            )),
                    )
                    // R8-HIG-06: Persistent, keyboard/VoiceOver-focusable retry banner whenever any
                    // exit-flush progress snapshot awaits retry (survives 3.6s ephemeral Toast).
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
                            .test_id("desktop-history-unsaved-banner")
                            .p_3()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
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
                            .child(app_button(
                                "desktop-btn-retry-save-unsaved",
                                ButtonVariant::Primary,
                                "重试保存",
                                move || store.retry_save_pending_history(None),
                            ))
                    }))
                    // HIG-30: Preserve loaded history on error and display explicit retry banner
                    .child(hist_err.clone().filter(|_| !items.is_empty()).map(|err| {
                        view()
                            .test_id("desktop-history-load-error-banner")
                            .p_3()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().destructive.opacity(0.14))
                            .border_1()
                            .border_color(move || theme().destructive.opacity(0.55))
                            .child(
                                text(format!("刷新观看历史失败：{err}（已保留上次数据）"))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(move || theme().foreground),
                            )
                            .child(app_button(
                                "btn-history-retry-banner",
                                ButtonVariant::Secondary,
                                "重试",
                                move || store.refresh_library(),
                            ))
                    }))
                    .child(if items.is_empty() {
                        if let Some(err) = hist_err {
                            view()
                                .test_id("desktop-history-load-error")
                                .p_8()
                                .items_center()
                                .gap_4()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().destructive.opacity(0.55))
                                .child(icon_empty_box(AppIcon::Alert, is_dark, 56.0))
                                .child(
                                    text("读取观看历史失败")
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(err)
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(app_button(
                                    "btn-history-retry",
                                    ButtonVariant::Primary,
                                    "重新读取",
                                    move || store.refresh_library(),
                                ))
                                .into_element()
                        } else if lib_loading {
                            view()
                                .p_8()
                                .items_center()
                                .gap_3()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text("正在读取观看历史...")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            view()
                                .p_8()
                                .items_center()
                                .gap_4()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(icon_empty_box(
                                    AppIcon::Shared(TvIcon::History),
                                    is_dark,
                                    56.0,
                                ))
                                .child(
                                    text("还没有观看记录")
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("播放影片后，系统会自动记录线路、集数与续播进度。")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(app_button(
                                    "btn-history-go-discover",
                                    ButtonVariant::Primary,
                                    "去发现片库",
                                    move || store.navigate_root(Route::Discover),
                                ))
                                .into_element()
                        }
                    } else {
                        let mut seen_ids = std::collections::HashSet::new();
                        view()
                            .gap(px(12.0))
                            .children(items.into_iter().map(move |item| {
                                let site_key = item.site_key.clone();
                                let vod_id = item.vod_id.clone();
                                let title_del = item.title.clone();
                                let sk_play = item.site_key.clone();
                                let vid_play = item.vod_id.clone();
                                let sk_del = item.site_key.clone();
                                let vid_del = item.vod_id.clone();
                                let is_local = site_key == "local_file";
                                let site_label = if is_local {
                                    "本地文件".to_string()
                                } else {
                                    friendly_site(&sites, &site_key)
                                };
                                let tid = if seen_ids.insert(item.vod_id.clone()) {
                                    format!("history-item-{}", item.vod_id)
                                } else {
                                    format!("history-item-{}-{}", item.vod_id, item.site_key)
                                };
                                let pos_ms = item.position_ms.max(0) as u64;
                                let dur_ms = item.duration_ms.max(0) as u64;
                                let ratio = if dur_ms > 0 {
                                    (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                let subtitle = format!(
                                    "{site_label} · {} · {} · {} / {}",
                                    item.play_flag,
                                    item.episode_name,
                                    format_duration_ms(pos_ms),
                                    format_duration_ms(dur_ms)
                                );

                                view()
                                    .test_id(&tid)
                                    .min_h(px(108.0))
                                    .p(px(12.0))
                                    .gap(px(16.0))
                                    .flex_row()
                                    .items_center()
                                    .rounded(px(Radius::CARD))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .transition_colors()
                                    .duration(Motion::dur(Motion::DUR_FAST))
                                    .hover(|s| s.border_color(move || theme().primary))
                                    .on_press(move || {
                                        store.open_detail(site_key.clone(), vod_id.clone());
                                    })
                                    .child(
                                        view()
                                            .relative()
                                            .w(px(144.0))
                                            .h(px(81.0))
                                            .rounded(px(Radius::CONTROL))
                                            .overflow_hidden()
                                            .flex_shrink_0()
                                            .child(media_art_frame(
                                                &item.title,
                                                item.poster.as_deref(),
                                                144.0,
                                                81.0,
                                                Radius::CONTROL,
                                                true,
                                            ))
                                            .child((dur_ms > 0).then(|| {
                                                view()
                                                    .absolute()
                                                    .left_0()
                                                    .right_0()
                                                    .bottom_0()
                                                    .h(px(4.0))
                                                    .bg(rgba(0xffffff38))
                                                    .child(
                                                        view()
                                                            .h_full()
                                                            .w(relative(ratio))
                                                            .bg(rgb(0x4a9eff)),
                                                    )
                                            })),
                                    )
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap(px(6.0))
                                            .child(
                                                text(item.title)
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().card_foreground),
                                            )
                                            .child(
                                                text(subtitle)
                                                    .text_xs()
                                                    .tabular_nums()
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                button()
                                                    .h(px(36.0))
                                                    .px_3()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().accent)
                                                    .on_press(move || {
                                                        if sk_play == "local_file" {
                                                            store.open_detail(
                                                                sk_play.clone(),
                                                                vid_play.clone(),
                                                            );
                                                        } else {
                                                            // R6-HIG-09 + R7-HIG-01: Resolve resume target strictly in `open_detail`!
                                                            store.quick_play_vod(
                                                                sk_play.clone(),
                                                                vid_play.clone(),
                                                            );
                                                        }
                                                    })
                                                    .child(app_icon(
                                                        AppIcon::Shared(TvIcon::Play),
                                                        13.0,
                                                        IconColors::accent_fg(is_dark),
                                                    ))
                                                    .child(
                                                        text("续播")
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                theme().accent_foreground
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .accessibility_label("删除记录")
                                                    .w(px(36.0))
                                                    .h(px(36.0))
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().muted)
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
                                                        15.0,
                                                        IconColors::muted(is_dark),
                                                    )),
                                            ),
                                    )
                            }))
                            .child(when(store.history_has_more, move || {
                                view().pt_2().items_center().child(app_button(
                                    "btn-history-load-more",
                                    ButtonVariant::Secondary,
                                    "加载更多历史",
                                    move || store.load_more_history(),
                                ))
                            }))
                            .into_element()
                    })
                    .into_element()
            })),
    )
}

pub fn favorites_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px(px(24.0))
            .pt(px(80.0))
            .pb(px(24.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let is_dark = is_store_dark(store);
                let items = store.favorite_items.get();
                let fav_err = store.favorites_load_error.get();
                let lib_loading = store.favorites_loading.get();
                let gap_x = 16.0;
                let cols = ((content_w + gap_x) / 176.0).floor().clamp(2.0, 8.0) as usize;
                let card_w = ((content_w - gap_x * (cols as f32 - 1.0)) / cols as f32).floor();

                view()
                    .w(px(content_w))
                    .gap(px(16.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                text("我的收藏")
                                    .text_size(px(26.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(format!("{} 部", items.len()))
                                    .text_sm()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(fav_err.clone().filter(|_| !items.is_empty()).map(|err| {
                        view()
                            .test_id("desktop-favorites-load-error-banner")
                            .p_3()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().destructive.opacity(0.14))
                            .border_1()
                            .border_color(move || theme().destructive.opacity(0.55))
                            .child(
                                text(format!("刷新收藏列表失败：{err}（已保留上次数据）"))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(move || theme().foreground),
                            )
                            .child(app_button(
                                "btn-favorites-retry-banner",
                                ButtonVariant::Secondary,
                                "重试",
                                move || store.refresh_library(),
                            ))
                    }))
                    .child(if items.is_empty() {
                        if let Some(err) = fav_err {
                            view()
                                .test_id("desktop-favorites-load-error")
                                .p_8()
                                .items_center()
                                .gap_4()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().destructive.opacity(0.55))
                                .child(icon_empty_box(AppIcon::Alert, is_dark, 56.0))
                                .child(
                                    text("读取收藏列表失败")
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(err)
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(app_button(
                                    "btn-favorites-retry",
                                    ButtonVariant::Primary,
                                    "重新读取",
                                    move || store.refresh_library(),
                                ))
                                .into_element()
                        } else if lib_loading {
                            view()
                                .p_8()
                                .items_center()
                                .gap_3()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text("正在读取收藏列表...")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            view()
                                .p_8()
                                .items_center()
                                .gap_4()
                                .rounded(px(Radius::DOCK))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(icon_empty_box(
                                    AppIcon::Shared(TvIcon::Favorite),
                                    is_dark,
                                    56.0,
                                ))
                                .child(
                                    text("还没有收藏影片")
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("在影片详情页点击“收藏”，喜爱的片源会集中呈现在这里。")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(app_button(
                                    "btn-favorites-go-discover",
                                    ButtonVariant::Primary,
                                    "去发现片库",
                                    move || store.navigate_root(Route::Discover),
                                ))
                                .into_element()
                        }
                    } else {
                        let mut seen_ids = std::collections::HashSet::new();
                        view()
                            .gap(px(16.0))
                            .child(view().flex_row().flex_wrap().gap(px(gap_x)).children(
                                items.into_iter().map(move |item| {
                                    let site_key = item.site_key.clone();
                                    let vod_id = item.vod_id.clone();
                                    let title_rm = item.title.clone();
                                    let sk_rm = item.site_key.clone();
                                    let vid_rm = item.vod_id.clone();
                                    let tid = if seen_ids.insert(item.vod_id.clone()) {
                                        format!("favorite-item-{}", item.vod_id)
                                    } else {
                                        format!("favorite-item-{}-{}", item.vod_id, item.site_key)
                                    };
                                    let poster_h = (card_w * 1.5).round();

                                    view()
                                        .test_id(&tid)
                                        .w(px(card_w))
                                        .gap(px(8.0))
                                        .child(
                                            view()
                                                .relative()
                                                .w(px(card_w))
                                                .h(px(poster_h))
                                                .rounded(px(Radius::CARD))
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    store.open_detail(
                                                        site_key.clone(),
                                                        vod_id.clone(),
                                                    );
                                                })
                                                .child(media_art_frame(
                                                    &item.title,
                                                    item.poster.as_deref(),
                                                    card_w,
                                                    poster_h,
                                                    Radius::CARD,
                                                    true,
                                                ))
                                                .child(
                                                    button()
                                                        .accessibility_label("移出收藏")
                                                        .absolute()
                                                        .top(px(8.0))
                                                        .right(px(8.0))
                                                        .w(px(30.0))
                                                        .h(px(30.0))
                                                        .rounded(px(Radius::PILL))
                                                        .bg(rgba(0x09090bc0))
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            store.confirm_remove_favorite.set(
                                                                Some((
                                                                    sk_rm.clone(),
                                                                    vid_rm.clone(),
                                                                    title_rm.clone(),
                                                                )),
                                                            );
                                                        })
                                                        .child(app_icon(
                                                            AppIcon::Shared(TvIcon::FavoriteFilled),
                                                            14.0,
                                                            "#7CC0FF",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            text(item.title)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(2)
                                                .text_color(move || theme().foreground),
                                        )
                                }),
                            ))
                            .child(when(store.favorites_has_more, move || {
                                view().pt_2().items_center().child(app_button(
                                    "btn-favorites-load-more",
                                    ButtonVariant::Secondary,
                                    "加载更多收藏",
                                    move || store.load_more_favorites(),
                                ))
                            }))
                            .into_element()
                    })
                    .into_element()
            })),
    )
}

/// Confirmation dialog before removing a single watch history item or favorite.
pub fn confirm_delete_item_dialog(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        if let Some((sk, vid, title)) = store.confirm_delete_history.get() {
            let card = view()
                .w(px(400.0))
                .max_w(relative(0.92))
                .p(px(20.0))
                .gap(px(14.0))
                .rounded(px(Radius::MODAL))
                .on_press(|| {})
                .child(
                    text("删除观看记录？")
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(format!("确定要删除「{title}」的本地观看进度吗？"))
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap(px(10.0))
                        .child(app_button(
                            "btn-cancel-delete-item",
                            ButtonVariant::Secondary,
                            "取消",
                            move || store.confirm_delete_history.set(None),
                        ))
                        .child(app_button(
                            "btn-confirm-delete-item",
                            ButtonVariant::Destructive,
                            "删除",
                            move || {
                                store.confirm_delete_history.set(None);
                                store.delete_history_entry(sk.clone(), vid.clone());
                            },
                        )),
                );
            return Some(
                view()
                    .absolute()
                    .inset_0()
                    .z_index(74)
                    .bg(rgba(0x05070bcc))
                    .items_center()
                    .justify_center()
                    .on_press(move || store.confirm_delete_history.set(None))
                    .child(apply_liquid_glass(card, GlassKind::Modal, cfg)),
            );
        }

        if let Some((sk, vid, title)) = store.confirm_remove_favorite.get() {
            let card = view()
                .w(px(400.0))
                .max_w(relative(0.92))
                .p(px(20.0))
                .gap(px(14.0))
                .rounded(px(Radius::MODAL))
                .on_press(|| {})
                .child(
                    text("移出我的收藏？")
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(format!("确定要取消收藏「{title}」吗？"))
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap(px(10.0))
                        .child(app_button(
                            "btn-cancel-remove-fav",
                            ButtonVariant::Secondary,
                            "取消",
                            move || store.confirm_remove_favorite.set(None),
                        ))
                        .child(app_button(
                            "btn-confirm-remove-fav",
                            ButtonVariant::Destructive,
                            "移出",
                            move || {
                                store.confirm_remove_favorite.set(None);
                                store.remove_favorite_entry(sk.clone(), vid.clone());
                            },
                        )),
                );
            return Some(
                view()
                    .absolute()
                    .inset_0()
                    .z_index(74)
                    .bg(rgba(0x05070bcc))
                    .items_center()
                    .justify_center()
                    .on_press(move || store.confirm_remove_favorite.set(None))
                    .child(apply_liquid_glass(card, GlassKind::Modal, cfg)),
            );
        }

        None
    })
}

/// Confirmation dialog before irreversibly clearing all watch history.
pub fn confirm_clear_history_dialog(store: AppStore) -> impl IntoElement {
    when(store.confirm_clear_history_open, move || {
        let cfg = GlassConfig::from_store(store);
        let card = view()
            .w(px(400.0))
            .max_w(relative(0.92))
            .p(px(20.0))
            .gap(px(14.0))
            .rounded(px(Radius::MODAL))
            .on_press(|| {})
            .child(
                text("清空观看历史？")
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                text("将删除全部本地观看历史与续播进度记录，此操作无法撤销。")
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap(px(10.0))
                    .child(app_button(
                        "btn-cancel-clear-history",
                        ButtonVariant::Secondary,
                        "取消",
                        move || store.confirm_clear_history_open.set(false),
                    ))
                    .child(app_button(
                        "btn-confirm-clear-history",
                        ButtonVariant::Destructive,
                        "清空",
                        move || store.clear_history(),
                    )),
            );
        view()
            .absolute()
            .inset_0()
            .z_index(74)
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .on_press(move || store.confirm_clear_history_open.set(false))
            .child(apply_liquid_glass(card, GlassKind::Modal, cfg))
    })
}

/// HIG-02: Confirmation dialog before deleting a saved subscription repository (mounted above repo_modal).
pub fn confirm_delete_repo_dialog(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let (repo_id, repo_name, is_active) = store.confirm_delete_repo.get()?;
        let cfg = GlassConfig::from_store(store);
        let other_count = store
            .repos
            .with(|list| list.iter().filter(|r| r.id != repo_id).count());
        let impact = if is_active && other_count > 0 {
            format!(
                "确定要删除当前正在使用的订阅配置「{repo_name}」吗？删除后将自动切换至其他已保存的订阅配置。"
            )
        } else if is_active {
            format!(
                "确定要删除当前唯一的订阅配置「{repo_name}」吗？删除后将清空当前点播站点与直播列表。"
            )
        } else {
            format!("确定要永久删除订阅配置「{repo_name}」吗？此操作无法撤销。")
        };
        let card = view()
            .test_id("confirm-delete-repo-dialog")
            .w(px(420.0))
            .max_w(relative(0.92))
            .p(px(20.0))
            .gap(px(14.0))
            .rounded(px(Radius::MODAL))
            .on_press(|| {})
            .child(
                text("删除订阅配置？")
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                text(impact)
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap(px(10.0))
                    .child(app_button(
                        "btn-cancel-delete-repo",
                        ButtonVariant::Secondary,
                        "取消",
                        move || store.confirm_delete_repo.set(None),
                    ))
                    .child(app_button(
                        "btn-confirm-delete-repo",
                        ButtonVariant::Destructive,
                        "确认删除",
                        move || {
                            store.confirm_delete_repo.set(None);
                            store.delete_saved_repo(repo_id.clone());
                        },
                    )),
            );
        Some(
            view()
                .absolute()
                .inset_0()
                .z_index(76)
                .bg(rgba(0x05070bcc))
                .items_center()
                .justify_center()
                .on_press(move || store.confirm_delete_repo.set(None))
                .child(apply_liquid_glass(card, GlassKind::Modal, cfg)),
        )
    })
}

/// HIG-23: Confirmation dialog before permanently forgetting saved LAN JAR bridge URL & PIN.
pub fn confirm_forget_bridge_dialog(store: AppStore) -> impl IntoElement {
    when(store.confirm_forget_bridge_open, move || {
        let cfg = GlassConfig::from_store(store);
        let card = view()
            .test_id("confirm-forget-bridge-dialog")
            .w(px(420.0))
            .max_w(relative(0.92))
            .p(px(20.0))
            .gap(px(14.0))
            .rounded(px(Radius::MODAL))
            .on_press(|| {})
            .child(
                text("忘记局域网爬虫桥配置？")
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                text("将断开连接并永久清除已保存的局域网桥地址与安全配对码（PIN），下次需要重新输入。若仅临时停用，可选择「断开」。")
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap(px(10.0))
                    .child(app_button(
                        "btn-cancel-forget-bridge",
                        ButtonVariant::Secondary,
                        "取消",
                        move || store.confirm_forget_bridge_open.set(false),
                    ))
                    .child(app_button(
                        "btn-confirm-forget-bridge",
                        ButtonVariant::Destructive,
                        "忘记并清除",
                        move || store.forget_remote_jar_bridge_settings(),
                    )),
            );
        view()
            .absolute()
            .inset_0()
            .z_index(75)
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .on_press(move || store.confirm_forget_bridge_open.set(false))
            .child(apply_liquid_glass(card, GlassKind::Modal, cfg))
    })
}

/// HIG-23: Confirmation dialog before clearing only the saved LAN JAR bridge PIN.
pub fn confirm_clear_bridge_pin_dialog(store: AppStore) -> impl IntoElement {
    when(store.confirm_clear_bridge_pin_open, move || {
        let cfg = GlassConfig::from_store(store);
        let card = view()
            .test_id("confirm-clear-bridge-pin-dialog")
            .w(px(420.0))
            .max_w(relative(0.92))
            .p(px(20.0))
            .gap(px(14.0))
            .rounded(px(Radius::MODAL))
            .on_press(|| {})
            .child(
                text("清除安全配对码（PIN）？")
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                text("将移除已保存的局域网爬虫桥 PIN，保留节点地址。若安卓端仍开启 PIN，请重新填写后再连接。")
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap(px(10.0))
                    .child(app_button(
                        "btn-cancel-clear-bridge-pin",
                        ButtonVariant::Secondary,
                        "取消",
                        move || store.confirm_clear_bridge_pin_open.set(false),
                    ))
                    .child(app_button(
                        "btn-confirm-clear-bridge-pin",
                        ButtonVariant::Destructive,
                        "确认清除 PIN",
                        move || store.clear_remote_jar_bridge_pin(),
                    )),
            );
        view()
            .absolute()
            .inset_0()
            .z_index(75)
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .on_press(move || store.confirm_clear_bridge_pin_open.set(false))
            .child(apply_liquid_glass(card, GlassKind::Modal, cfg))
    })
}
