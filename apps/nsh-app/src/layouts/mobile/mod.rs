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

use nsh_base::{button, theme};
use nsh_core::LiveRegion;
use nsh_core::element::screen;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::poster_context_menu_overlay;
use crate::components::{cloud_qr_login_modal, jar_qr_auth_modal, update_modal};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
    cinema_backdrop_layer, hit_slop_touch, inner_radius,
};
use crate::router::Route;
use crate::state::AppStore;

/// Canonical iPad top-tabs layout predicate shared by dock, toast, and every mobile view
/// so landscape iPhones (`844×390`) NEVER lose bottom dock padding and iPad portrait NEVER collides.
pub fn is_ipad_top_tabs_layout(w: f32, h: f32) -> bool {
    w >= 740.0 && h >= 540.0
}

/// Renders the complete Mobile & iPad shell (iOS / iPadOS / Android / manual `"mobile"` override).
/// Shell-independent iOS hardware orientation & status-bar controller (H10/H11):
/// 1) In landscape fullscreen: forces true hardware `LandscapeLeft` / `LandscapeRight` even when
///    iOS Portrait Orientation Lock is enabled, hiding the status bar.
/// 2) On fullscreen exit (`mobile_portrait_restore_active == true`): explicitly requests
///    `Orientation::Portrait` + visible status bar until portrait geometry is confirmed, even if
///    the user exited via route navigation, shortcut, or layout override switch.
pub fn ios_orientation_guard_overlay(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let is_ios = cfg!(target_os = "ios")
            || matches!(nsh_core::element::try_os(), Some(nsh_core::platform::Os::Ios));
        if !is_ios {
            return None;
        }
        let is_media = matches!(store.route.get(), Route::Player | Route::Live);
        let landscape = store.mobile_landscape.get();
        let restore_active = store.mobile_portrait_restore_active.get();
        if is_media && landscape {
            let side = match store.mobile_landscape_side.get() {
                2 => 2u8,
                _ => 1u8,
            };
            let orientation = if side == 2 {
                Orientation::LandscapeRight
            } else {
                Orientation::LandscapeLeft
            };
            return Some(
                nsh_core::element::stack()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(0.0))
                    .h(px(0.0))
                    .overflow_hidden()
                    .opacity(0.0)
                    .pointer_events(PointerEvents::None)
                    .child(
                        screen()
                            .test_id(&format!("ios-landscape-orientation-guard-{side}"))
                            .header_visible(false)
                            .content_background(false)
                            .supported_orientations([orientation])
                            .status_bar(StatusBarSetting::default().hidden(true).animated(true))
                            .pointer_events(PointerEvents::None),
                    ),
            );
        }
        if restore_active {
            return Some(
                nsh_core::element::stack()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(0.0))
                    .h(px(0.0))
                    .overflow_hidden()
                    .opacity(0.0)
                    .pointer_events(PointerEvents::None)
                    .child(
                        screen()
                            .test_id("ios-portrait-restore-guard")
                            .header_visible(false)
                            .content_background(false)
                            .supported_orientations([Orientation::Portrait])
                            .status_bar(StatusBarSetting::default().hidden(false).animated(true))
                            .pointer_events(PointerEvents::None),
                    ),
            );
        }
        None
    })
}

pub fn mobile_shell(store: AppStore) -> impl IntoElement {
    let is_ipad_top_tabs = signal(false);

    // Apple HIG iPadOS Magic Keyboard global shortcuts (matching macOS muscle memory!)
    let kb_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };
    for key in ["mod+k", "mod+f"] {
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                ..kb_opts
            },
            move |_| {
                store.poster_context_menu.set(None);
                store.mobile_site_picker_open.set(false);
                store.navigate_root(Route::Search);
            },
        );
    }
    on_key_with(
        "mod+,",
        KeyOptions {
            when: When::Always,
            ..kb_opts
        },
        move |_| {
            store.poster_context_menu.set(None);
            store.mobile_site_picker_open.set(false);
            store.refresh_library();
            store.refresh_logs();
            store.navigate_root(Route::Settings);
        },
    );
    for (key, target) in [
        ("mod+1", Route::Discover),
        ("mod+2", Route::Search),
        ("mod+3", Route::Live),
        ("mod+4", Route::Settings),
    ] {
        let rt_target = target.clone();
        on_key_with(key, kb_opts, move |_| {
            if !store.repo_modal_open.get_untracked() {
                store.poster_context_menu.set(None);
                store.mobile_site_picker_open.set(false);
                if matches!(rt_target, Route::Settings) {
                    store.refresh_library();
                    store.refresh_logs();
                }
                store.set_mobile_landscape(false);
                store.navigate_root(rt_target.clone());
            }
        });
    }
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..kb_opts
        },
        move |_| {
            if store.update_modal_open.get_untracked() {
                store.close_update_modal();
                return;
            }
            if store.cloud_qr_modal.with(Option::is_some) {
                store.close_cloud_qr_login();
                return;
            }
            if store.pending_jar_qr.with(Option::is_some) {
                store.dismiss_jar_qr();
                return;
            }
            if store.poster_context_menu.with(Option::is_some) {
                store.poster_context_menu.set(None);
            } else if store.confirm_clear_history_open.get_untracked() {
                store.confirm_clear_history_open.set(false);
            } else if store.confirm_delete_history.with(Option::is_some)
                || store.confirm_remove_favorite.with(Option::is_some)
            {
                store.confirm_delete_history.set(None);
                store.confirm_remove_favorite.set(None);
            } else if store.repo_modal_open.get_untracked() {
                store.app_push_modal_open.set(false);
                store.repo_modal_open.set(false);
            } else if store.mobile_site_picker_open.get_untracked() {
                store.mobile_site_picker_open.set(false);
            } else if store.mobile_live_drawer_open.get_untracked() {
                store.mobile_live_drawer_open.set(false);
            } else if store.mobile_player_drawer_open.get_untracked() {
                store.mobile_player_drawer_open.set(false);
            } else if store.mobile_player_hud_visible.get_untracked()
                && store.mobile_player_tune_open.get_untracked()
            {
                store.mobile_player_tune_open.set(false);
            } else if matches!(store.route.get_untracked(), Route::Detail { .. }) {
                store.go_back();
            }
        },
    );

    on_back_press(move || {
        if store.update_modal_open.get_untracked() {
            store.close_update_modal();
            return true;
        }
        if store.cloud_qr_modal.with(Option::is_some) {
            store.close_cloud_qr_login();
            return true;
        }
        if store.pending_jar_qr.with(Option::is_some) {
            store.dismiss_jar_qr();
            return true;
        }
        if store.poster_context_menu.with(Option::is_some) {
            store.poster_context_menu.set(None);
            return true;
        }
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
        if store.mobile_player_drawer_open.get_untracked() {
            store.mobile_player_drawer_open.set(false);
            return true;
        }
        if store.mobile_player_hud_visible.get_untracked()
            && store.mobile_player_tune_open.get_untracked()
        {
            store.mobile_player_tune_open.set(false);
            return true;
        }
        if store.mobile_landscape.get_untracked() {
            store.set_mobile_landscape(false);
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
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            let h = bounds.size.height.0;
            if w > 120.0 && h > 120.0 {
                store.desktop_window_width.set(w);
                store.window_height.set(h);
                is_ipad_top_tabs.set(is_ipad_top_tabs_layout(w, h));
            }
        })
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
        .child(mobile_toast(store, is_ipad_top_tabs))
        .child(dock::mobile_dock(store, is_ipad_top_tabs))
        .child(when(store.mobile_site_picker_open, move || {
            discover::mobile_site_picker_sheet(store)
        }))
        .child(poster_context_menu_overlay(store))
        .child(repo_modal::mobile_repo_modal(store))
        .child(cloud_qr_login_modal(store))
        .child(jar_qr_auth_modal(store))
        .child(update_modal(store))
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
        && !store.update_modal_open.get()
        && !store.mobile_site_picker_open.get()
        && !matches!(route, Route::Player | Route::Detail { .. })
}

/// Toast clearing Dock, visible Player HUD, keyboard, and safe area (spec §3.1).
fn mobile_toast(store: AppStore, is_ipad_top_tabs: Signal<bool>) -> impl IntoElement {
    dynamic(move || {
        if store.repo_modal_open.get() {
            return None;
        }
        let msg = store.status_banner.get()?;
        let insets = safe_area();
        let route = store.route.get();
        let is_landscape_media =
            store.mobile_landscape.get() && matches!(route, Route::Player | Route::Live);
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let outer_r = Radius::CARD;
        let inner_r = inner_radius(outer_r, 6.0);
        let is_err = msg.contains("失败")
            || msg.contains("错误")
            || msg.contains("出错")
            || msg.contains("异常")
            || msg.contains("移除");

        let toast_el = view()
            .test_id("status-banner")
            .accessibility_live_region(move || LiveRegion::Polite)
            .min_h(px(44.0))
            .max_w(px(400.0))
            .px_3()
            .py(px(6.0))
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
                    .hit_slop(hit_slop_touch())
                    .w(px(36.0))
                    .h(px(36.0))
                    .flex_shrink_0()
                    .rounded(px(inner_r))
                    .items_center()
                    .justify_center()
                    .pointer_events(PointerEvents::Auto)
                    .on_press(move || store.dismiss_status_banner())
                    .child(app_icon(AppIcon::Close, 16.0, IconColors::muted(is_dark))),
            );

        let host = view()
            .absolute()
            .left(px(16.0))
            .right(px(16.0))
            .z_index(60)
            .items_center()
            .pointer_events(PointerEvents::BoxNone)
            .child(apply_liquid_glass(toast_el, GlassKind::Toast, cfg));

        if is_landscape_media {
            // Sit cleanly in the empty band below the top bar and above middle gesture capsules
            Some(host.top(px(insets.top.0 + 78.0)))
        } else {
            let kb = keyboard_height().0;
            let base = insets.bottom.0.max(kb);
            let bottom_offset = if route == Route::Player && store.mobile_player_hud_visible.get() {
                insets.bottom.0 + 220.0
            } else if is_mobile_dock_visible(store) && !is_ipad_top_tabs.get() {
                insets.bottom.0 + 12.0 + 64.0 + 14.0
            } else {
                base + 16.0
            };
            Some(host.bottom(px(bottom_offset)))
        }
    })
}

fn mobile_confirm_delete_item_dialog(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        if let Some((sk, vid, title)) = store.confirm_delete_history.get() {
            let card = view()
                .w(px(328.0))
                .max_w(relative(0.9))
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
                .w(px(328.0))
                .max_w(relative(0.9))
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

fn mobile_confirm_clear_dialog(store: AppStore) -> impl IntoElement {
    when(store.confirm_clear_history_open, move || {
        let cfg = GlassConfig::from_store(store);
        let card = view()
            .w(px(336.0))
            .max_w(relative(0.9))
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
