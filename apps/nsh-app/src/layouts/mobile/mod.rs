//! Mobile "Pocket Liquid Glass" layout shell (spec §3):
//! safe-area aware, ambient cinema glow, dynamic Toast clearing Dock/HUD,
//! floating 4-tab vector-SVG Liquid Glass dock, Android `on_back_press`,
//! site selector sheet, and repo/LAN push bottom sheet.

pub mod detail;
pub mod discover;
pub mod dock;
pub mod live;
pub mod mine;
pub mod player;
pub mod repo_modal;
pub mod search;

use nsh_base::{button, dialog, theme};
use nsh_core::LiveRegion;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    cinema_backdrop_layer, inner_radius,
};
use crate::router::Route;
use crate::state::AppStore;

/// Renders the complete Mobile shell (iOS / Android / manual `"mobile"` override).
pub fn mobile_shell(store: AppStore) -> impl IntoElement {
    on_back_press(move || {
        if store.confirm_clear_history_open.get_untracked() {
            store.confirm_clear_history_open.set(false);
            return true;
        }
        if store.confirm_delete_history.with(Option::is_some)
            || store.confirm_remove_favorite.with(Option::is_some)
        {
            store.confirm_delete_history.set(None);
            store.confirm_remove_favorite.set(None);
            return true;
        }
        if store.repo_modal_open.get_untracked() {
            if store.app_push_modal_open.get_untracked() {
                store.app_push_modal_open.set(false);
                store.app_push_consent_given.set(false);
                store.app_push_error.set(None);
            } else {
                store.repo_modal_error.set(None);
                store.repo_modal_open.set(false);
            }
            return true;
        }
        if store.mobile_site_picker_open.get_untracked() {
            store.mobile_site_picker_open.set(false);
            return true;
        }
        if store.mobile_live_drawer_open.get_untracked() {
            store.mobile_live_drawer_open.set(false);
            return true;
        }
        if store.mobile_landscape.get_untracked() {
            store.mobile_landscape.set(false);
            return true;
        }
        let cur = store.route.get_untracked();
        if matches!(cur, Route::Detail { .. } | Route::Player) {
            store.go_back();
            return true;
        }
        if matches!(cur, Route::History | Route::Favorites) {
            store.navigate_root(Route::Settings);
            return true;
        }
        false
    });

    view()
        .test_id("mobile-root")
        .relative()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .overflow_hidden()
        .child(when(
            move || {
                let is_media = matches!(store.route.get(), Route::Player | Route::Live);
                !store.reduce_transparency.get() && !(is_media && store.mobile_landscape.get())
            },
            cinema_backdrop_layer,
        ))
        .child(
            view()
                .flex_1()
                .child(dynamic(move || match store.route.get() {
                    Route::Discover => discover::mobile_discover_view(store).into_element(),
                    Route::Search => search::mobile_search_view(store).into_element(),
                    Route::Detail { .. } => detail::mobile_detail_view(store).into_element(),
                    Route::Player => player::mobile_player_view(store).into_element(),
                    Route::Live => live::mobile_live_view(store).into_element(),
                    Route::History | Route::Favorites | Route::Settings => {
                        mine::mobile_mine_view(store).into_element()
                    }
                })),
        )
        .child(mobile_toast(store))
        .child(dock::mobile_dock(store))
        .child(when(store.mobile_site_picker_open, move || {
            discover::mobile_site_picker_sheet(store)
        }))
        .child(repo_modal::mobile_repo_modal(store))
        .child(mobile_confirm_clear_dialog(store))
        .child(mobile_confirm_delete_item_dialog(store))
}

/// Computes whether the floating bottom Dock is currently visible.
pub fn is_mobile_dock_visible(store: AppStore) -> bool {
    let route = store.route.get();
    let is_landscape_media =
        store.mobile_landscape.get() && matches!(route, Route::Player | Route::Live);
    let kb_open = keyboard_height().0 > 1.0;
    !is_landscape_media
        && !kb_open
        && !store.repo_modal_open.get()
        && !store.mobile_site_picker_open.get()
        && !matches!(route, Route::Player | Route::Detail { .. })
}

/// Bottom-anchored Toast clearing the Dock, visible Player HUD, keyboard, and safe area (spec §3.1).
fn mobile_toast(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .left(px(16.0))
        .right(px(16.0))
        .bottom(move || {
            let bottom_inset = safe_area().bottom.0;
            let kb = keyboard_height().0;
            let route = store.route.get();
            let base = bottom_inset.max(kb);
            if route == Route::Player && store.mobile_player_hud_visible.get() {
                if store.mobile_landscape.get() {
                    // Clear landscape bottom HUD bar (progress + transport + aux row)
                    px(bottom_inset + 150.0)
                } else {
                    // Anchor near top safely above portrait transport / below stage controls
                    px(bottom_inset + 220.0)
                }
            } else if is_mobile_dock_visible(store) {
                px(bottom_inset + 12.0 + 64.0 + 14.0)
            } else {
                px(base + 16.0)
            }
        })
        .z_index(60)
        .items_center()
        .pointer_events(PointerEvents::BoxNone)
        .child(dynamic(move || {
            if store.repo_modal_open.get() {
                return None;
            }
            let msg = store.status_banner.get()?;
            let cfg = GlassConfig::from_store(store);
            let is_dark = cfg.is_dark;
            let outer_r = Radius::CARD;
            let inner_r = inner_radius(outer_r, 6.0);
            let is_err = msg.contains("失败") || msg.contains("错误") || msg.contains("移除");
            let toast_el = view()
                .test_id("status-banner")
                .accessibility_live_region(move || LiveRegion::Polite)
                .min_h(px(48.0))
                .max_w(px(400.0))
                .px_3()
                .py_2()
                .gap(px(10.0))
                .flex_row()
                .items_center()
                .rounded(px(outer_r))
                .pointer_events(PointerEvents::BoxNone)
                .child(app_icon(
                    if is_err {
                        AppIcon::Alert
                    } else {
                        AppIcon::Shared(TvIcon::Check)
                    },
                    18.0,
                    if is_err {
                        IconColors::warning(is_dark)
                    } else {
                        IconColors::success(is_dark)
                    },
                ))
                .child(
                    text(msg)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .number_of_lines(2)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .test_id("btn-dismiss-toast")
                        .accessibility_label("关闭提示")
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(inner_r))
                        .items_center()
                        .justify_center()
                        .pointer_events(PointerEvents::Auto)
                        .on_press(move || store.dismiss_status_banner())
                        .child(app_icon(AppIcon::Close, 16.0, IconColors::muted(is_dark))),
                );
            Some(apply_liquid_glass(toast_el, GlassKind::Toast, cfg))
        }))
}

fn mobile_confirm_delete_item_dialog(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        if let Some((sk, vid, title)) = store.confirm_delete_history.get() {
            let body = dialog()
                .on_cancel(move || store.confirm_delete_history.set(None))
                .w(px(320.0))
                .p(px(20.0))
                .gap(px(14.0))
                .rounded(px(Radius::MODAL))
                .child(
                    text("删除观看记录？")
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(format!("确定要删除「{title}」的观看进度吗？"))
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
                            "确认删除",
                            move || {
                                store.confirm_delete_history.set(None);
                                store.delete_history_entry(sk.clone(), vid.clone());
                            },
                        )),
                );
            return Some(apply_liquid_glass(body, GlassKind::Modal, cfg));
        }

        if let Some((sk, vid, title)) = store.confirm_remove_favorite.get() {
            let body = dialog()
                .on_cancel(move || store.confirm_remove_favorite.set(None))
                .w(px(320.0))
                .p(px(20.0))
                .gap(px(14.0))
                .rounded(px(Radius::MODAL))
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
                            "确认移出",
                            move || {
                                store.confirm_remove_favorite.set(None);
                                store.remove_favorite_entry(sk.clone(), vid.clone());
                            },
                        )),
                );
            return Some(apply_liquid_glass(body, GlassKind::Modal, cfg));
        }

        None
    })
}

fn mobile_confirm_clear_dialog(store: AppStore) -> impl IntoElement {
    when(store.confirm_clear_history_open, move || {
        let cfg = GlassConfig::from_store(store);
        let body = dialog()
            .on_cancel(move || store.confirm_clear_history_open.set(false))
            .w(px(340.0))
            .p(px(20.0))
            .gap(px(14.0))
            .rounded(px(Radius::MODAL))
            .child(
                text("确认清空观看历史？")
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
                        "确认清空",
                        move || store.clear_history(),
                    )),
            );
        apply_liquid_glass(body, GlassKind::Modal, cfg)
    })
}
