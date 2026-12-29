//! Desktop "Atelier Liquid Glass" shell layout (spec §2):
//! ambient cinema glow + collapsible Liquid Glass sidebar + single-row floating Command Bar
//! + routed content + bottom-right Toast (clear of Topbar search!) + repo/LAN push modal
//! + desktop keyboard shortcuts (`Cmd/Ctrl+K`, `Space`, `←/→`, `↑/↓`, `F`, `Esc`).

pub mod detail;
pub mod discover;
pub mod library;
pub mod live;
pub mod player;
pub mod repo_modal;
pub mod search;
pub mod settings;
pub mod sidebar;
pub mod topbar;

use std::path::PathBuf;

use nsh_base::{button, theme};
use nsh_core::LiveRegion;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::poster_context_menu_overlay;
use crate::components::{cloud_qr_login_modal, jar_qr_auth_modal, update_modal};
use crate::design::{
    GlassConfig, GlassKind, Radius, apply_liquid_glass, cinema_backdrop_layer, inner_radius,
    is_store_dark,
};
use crate::router::Route;
use crate::state::AppStore;

/// Renders the Atelier Liquid Glass desktop shell (macOS / Windows / Linux).
pub fn desktop_shell(store: AppStore) -> impl IntoElement {
    bind_desktop_shortcuts(store);

    let content_pane_w = signal(1060.0f32);
    let content_pane_h = signal(820.0f32);

    let is_fullscreen_player = move || {
        store.player_fullscreen.get()
            && matches!(store.route.get(), Route::Player | Route::Live)
            && !store.player_mini_mode.get()
    };

    view()
        .test_id("desktop-root")
        .relative()
        .flex_1()
        .flex_row()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .overflow_hidden()
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            let h = bounds.size.height.0;
            if w > 100.0 {
                store.desktop_window_width.set(w);
                // R2-HIG-09: Auto-dismiss narrow overlay sidebar drawer when crossing >=1100px breakpoint
                if w >= 1100.0 && store.desktop_sidebar_drawer_open.get_untracked() {
                    store.desktop_sidebar_drawer_open.set(false);
                }
            }
            if h > 100.0 {
                store.window_height.set(h);
            }
        })
        .on_file_drag_enter(move |_: &FileDragEvent| {
            if !store.repo_modal_open.get_untracked() {
                store.desktop_file_dragging.set(true);
            }
        })
        .on_file_drag_leave(move |_: &()| {
            store.desktop_file_dragging.set(false);
        })
        .on_file_drop(move |ev: &FileDropEvent| {
            store.desktop_file_dragging.set(false);
            if store.repo_modal_open.get_untracked() {
                return;
            }
            if let Some(uri) = ev.uris.first() {
                let path = uri
                    .strip_prefix("file://")
                    .map(|p| p.replace("%20", " "))
                    .unwrap_or_else(|| uri.clone());
                store.open_local_file(PathBuf::from(path));
            }
        })
        // Ambient multi-stop glow so Liquid Glass refracts warm/cool theater depth
        .child(when(
            move || !store.reduce_transparency.get() && !is_fullscreen_player(),
            cinema_backdrop_layer,
        ))
        // Collapsible left navigation sidebar (hidden in fullscreen player or narrow overlay mode)
        .child(when(
            move || !is_fullscreen_player() && store.desktop_window_width.get() >= 760.0,
            move || sidebar::desktop_sidebar(store),
        ))
        .child(
            view()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .on_layout(move |bounds: &Bounds<Points>| {
                    let w = bounds.size.width.0;
                    let h = bounds.size.height.0;
                    if w > 100.0 {
                        content_pane_w.set(w);
                    }
                    if h > 100.0 {
                        content_pane_h.set(h);
                    }
                })
                // Full-height routed content extends BEHIND the floating Liquid Glass Command Bar
                // (Apple HIG Materials & Layout: content scrolls smoothly under floating chrome!)
                .child(view().flex_1().min_w(px(0.0)).child(dynamic(
                    move || match store.route.get() {
                        Route::Discover => discover::discover_view(store).into_element(),
                        Route::Search => search::search_view(store).into_element(),
                        Route::Detail { .. } => detail::detail_view(store).into_element(),
                        // Rendered by persistent_desktop_vod_host below so `<video>` NEVER unmounts!
                        Route::Player => view().flex_1().into_element(),
                        Route::Live => live::live_view(store).into_element(),
                        Route::History => library::history_view(store).into_element(),
                        Route::Favorites => library::favorites_view(store).into_element(),
                        Route::Settings => settings::settings_view(store).into_element(),
                    },
                )))
                // Single persistent VOD player + Mini PiP layer: Standard <-> Fullscreen <-> Mini <-> Inspector
                // all reuse the exact same live `<video>` surface with 0ms reload!
                .child(when(
                    move || {
                        store.route.get() == Route::Player
                            || (store.player_mini_mode.get() && store.route.get() != Route::Live)
                    },
                    move || {
                        player::persistent_desktop_vod_host(store, content_pane_w, content_pane_h)
                    },
                ))
                // Subtle top scroll-edge gradient + native ScrollEdgeEffect + floating Liquid Glass Command Bar
                .child(when(
                    move || !is_fullscreen_player(),
                    move || {
                        let is_dark = is_store_dark(store);
                        let solid = store.reduce_transparency.get();
                        let edge_from = if is_dark {
                            rgba(0x080a0fe6)
                        } else {
                            rgba(0xeef2f7eb)
                        };
                        let edge_to = if is_dark {
                            rgba(0x080a0f00)
                        } else {
                            rgba(0xeef2f700)
                        };
                        view()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .z_index(35)
                            .pointer_events(PointerEvents::BoxNone)
                            .scroll_edge_element(store.active_scroll_ref, ScrollEdge::Top)
                            .child((!solid).then(|| {
                                view()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(86.0))
                                    .pointer_events(PointerEvents::None)
                                    .bg_linear_to_b()
                                    .gradient_from(edge_from)
                                    .gradient_to(edge_to)
                            }))
                            .child(topbar::desktop_topbar(store))
                    },
                )),
        )
        // Floating bottom-right Liquid Glass toast (completely clear of Topbar search input!)
        .child(desktop_toast(store))
        // Narrow/medium-viewport overlay sidebar drawer (< 1100px takes 0 extra layout width — HIG-58)
        .child(when(
            move || {
                !is_fullscreen_player()
                    && store.desktop_window_width.get() < 1100.0
                    && store.desktop_sidebar_drawer_open.get()
            },
            move || {
                view()
                    .absolute()
                    .inset_0()
                    .z_index(55)
                    .flex_row()
                    .child(sidebar::desktop_sidebar_drawer(store))
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .bg(rgba(0x00000066))
                            .on_press(move || store.desktop_sidebar_drawer_open.set(false)),
                    )
            },
        ))
        // Site picker popover scrim & dropdown anchored under command bar
        .child(when(store.desktop_site_picker_open, move || {
            topbar::site_picker_popover(store)
        }))
        .child(poster_context_menu_overlay(store))
        // Apple HIG Drag-and-Drop: clean sapphire-hairline dropzone shown ONLY while files hover over window
        .child(when(store.desktop_file_dragging, move || {
            let is_dark = is_store_dark(store);
            view()
                .test_id("desktop-file-dropzone")
                .absolute()
                .inset_0()
                .z_index(78)
                .p(px(28.0))
                .bg(if is_dark {
                    rgba(0x080a0fc4)
                } else {
                    rgba(0xeef2f7cc)
                })
                .items_center()
                .justify_center()
                .pointer_events(PointerEvents::None)
                .child(
                    view()
                        .w(px(420.0))
                        .p(px(28.0))
                        .gap(px(12.0))
                        .items_center()
                        .rounded(px(Radius::MODAL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_2()
                        .border_color(move || theme().primary.opacity(0.72))
                        .child(
                            view()
                                .w(px(52.0))
                                .h(px(52.0))
                                .rounded(px(Radius::CARD))
                                .bg(move || theme().accent)
                                .items_center()
                                .justify_center()
                                .child(app_icon(
                                    AppIcon::Shared(TvIcon::Folder),
                                    24.0,
                                    IconColors::primary(is_dark),
                                )),
                        )
                        .child(
                            text("松开以打开或导入")
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("支持本地视频、M3U/TXT 直播源或 TVBox 订阅配置文件")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
        }))
        .child(repo_modal::repo_config_modal(store))
        .child(cloud_qr_login_modal(store))
        .child(jar_qr_auth_modal(store))
        .child(update_modal(store))
        .child(library::confirm_clear_history_dialog(store))
        .child(library::confirm_delete_item_dialog(store))
        .child(library::confirm_delete_repo_dialog(store))
        .child(library::confirm_forget_bridge_dialog(store))
        .child(library::confirm_clear_bridge_pin_dialog(store))
}

/// Computes the single source of truth for whether the desktop sidebar is collapsed.
pub fn is_sidebar_collapsed(store: AppStore) -> bool {
    let win_w = store.desktop_window_width.get();
    store.sidebar_collapsed.get() || win_w < 1100.0
}

/// Computes the usable centered content width `C = min(1536, W - sidebar - 48)` (spec §2.1).
pub fn desktop_content_width(store: AppStore) -> f32 {
    let win_w = store.desktop_window_width.get().max(280.0);
    let collapsed = is_sidebar_collapsed(store);
    let sidebar_w = if win_w < 760.0 {
        0.0
    } else if collapsed {
        68.0
    } else {
        220.0
    };
    let h_pad = if win_w < 760.0 { 24.0 } else { 48.0 };
    (win_w - sidebar_w - h_pad).clamp(240.0, 1536.0)
}

/// Toast host (spec §2.1 & Kubai Tip 026 Overlay Avoidance):
/// - On `Route::Player`: anchors cleanly in the upper-right cinema stage (`top=140` windowed / `top=68` fullscreen),
///   100% clear of Topbar, Player header (`选集与参数`), and the entire bottom Liquid Glass HUD.
/// - On all other routes: anchors bottom-right (`right=24`, `bottom=24`), clearing Live sidebar and mini player.
fn desktop_toast(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.repo_modal_open.get() {
            return None;
        }
        let msg = store.status_banner.get()?;
        let route = store.route.get();
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let outer_r = Radius::CARD;
        let inner_r = inner_radius(outer_r, 6.0);
        let is_err = msg.contains("失败")
            || msg.contains("错误")
            || msg.contains("出错")
            || msg.contains("异常")
            || msg.contains("移除")
            || msg.contains("暂未保存");
        let show_retry_save =
            msg.contains("暂未保存") && !store.pending_unsaved_histories.with(Vec::is_empty);

        let win_w = store.desktop_window_width.get().max(280.0);
        // HIG-66: Only shift toast for DOCKED sidebars/inspectors (never when inspector floats over narrow stage!)
        let inspector_docked = route == Route::Player
            && store.desktop_player_inspector_open.get()
            && !store.player_fullscreen.get()
            && desktop_content_width(store) > 780.0;
        let right_offset = if route == Route::Live
            && store.live_sidebar_open.get()
            && !store.player_fullscreen.get()
            && win_w >= 960.0
        {
            336.0
        } else if inspector_docked {
            360.0
        } else {
            24.0
        };

        let centered_narrow = win_w < 760.0 || (win_w - right_offset) < 320.0;
        let toast_max_w = if centered_narrow {
            (win_w - 24.0).clamp(180.0, 400.0)
        } else {
            (win_w - right_offset - 24.0).clamp(180.0, 400.0)
        };

        let toast_el = view()
            .test_id("status-banner")
            .accessibility_live_region(move || LiveRegion::Polite)
            .min_h(px(48.0))
            .max_w(px(toast_max_w))
            .px_3()
            .py_2()
            .gap_3()
            .flex_row()
            .items_center()
            .rounded(px(outer_r))
            .pointer_events(PointerEvents::BoxNone)
            .on_mouse_enter(move |_: &MouseEvent| store.set_toast_paused(true))
            .on_mouse_leave(move |_: &MouseEvent| store.set_toast_paused(false))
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
                    .line_height(px(20.0))
                    .number_of_lines(2)
                    .flex_1()
                    .min_w(px(0.0))
                    .text_color(move || theme().foreground),
            )
            .child(show_retry_save.then(|| {
                button()
                    .test_id("btn-retry-save-history-toast")
                    .px(px(10.0))
                    .h(px(30.0))
                    .flex_shrink_0()
                    .rounded(px(inner_r))
                    .bg(move || theme().primary)
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .pointer_events(PointerEvents::Auto)
                    .on_press(move || store.retry_save_pending_history(None))
                    .child(
                        text("重试保存")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().primary_foreground),
                    )
            }))
            .child(
                button()
                    .test_id("btn-dismiss-toast")
                    .accessibility_label("关闭提示")
                    .w(px(32.0))
                    .h(px(32.0))
                    .flex_shrink_0()
                    .rounded(px(inner_r))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(move || theme().secondary))
                    .pointer_events(PointerEvents::Auto)
                    .on_press(move || store.dismiss_status_banner())
                    .child(app_icon(AppIcon::Close, 16.0, IconColors::muted(is_dark))),
            );

        let host = if centered_narrow {
            view()
                .absolute()
                .left(px(12.0))
                .right(px(12.0))
                .items_center()
                .z_index(60)
                .pointer_events(PointerEvents::BoxNone)
                .child(apply_liquid_glass(toast_el, GlassKind::Toast, cfg))
        } else {
            view()
                .absolute()
                .right(px(right_offset))
                .z_index(60)
                .pointer_events(PointerEvents::BoxNone)
                .child(apply_liquid_glass(toast_el, GlassKind::Toast, cfg))
        };

        if route == Route::Player {
            let top_offset = if store.player_fullscreen.get() {
                68.0
            } else {
                142.0
            };
            Some(host.top(px(top_offset)))
        } else {
            let bottom_offset = if store.player_mini_mode.get() {
                220.0
            } else {
                24.0
            };
            Some(host.bottom(px(bottom_offset)))
        }
    })
}

/// Returns true when any blocking modal or confirmation dialog is active on desktop (HIG-22).
fn desktop_has_blocking_modal(store: AppStore) -> bool {
    store.update_modal_open.get_untracked()
        || store.cloud_qr_modal.with_untracked(Option::is_some)
        || store.pending_jar_qr.with_untracked(Option::is_some)
        || store.confirm_clear_history_open.get_untracked()
        || store.confirm_delete_history.with_untracked(Option::is_some)
        || store
            .confirm_remove_favorite
            .with_untracked(Option::is_some)
        || store.confirm_delete_repo.with_untracked(Option::is_some)
        || store.confirm_forget_bridge_open.get_untracked()
        || store.confirm_clear_bridge_pin_open.get_untracked()
        || store.repo_modal_open.get_untracked()
}

/// Returns true ONLY when the narrow overlay sidebar drawer is actually visible on screen (R2-HIG-09).
fn desktop_drawer_visible(store: AppStore) -> bool {
    let is_fullscreen = store.player_fullscreen.get_untracked()
        && matches!(store.route.get_untracked(), Route::Player | Route::Live)
        && !store.player_mini_mode.get_untracked();
    !is_fullscreen
        && store.desktop_window_width.get_untracked() < 1100.0
        && store.desktop_sidebar_drawer_open.get_untracked()
}

fn desktop_has_any_overlay(store: AppStore) -> bool {
    desktop_has_blocking_modal(store)
        || store.poster_context_menu.with_untracked(Option::is_some)
        || store.desktop_site_picker_open.get_untracked()
        || desktop_drawer_visible(store)
}

fn bind_desktop_shortcuts(store: AppStore) {
    let not_editing = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };

    // Cmd+K / Cmd+F (macOS) or Ctrl+K / Ctrl+F (Windows/Linux): jump directly to aggregate search and focus input
    for key in ["mod+k", "mod+f"] {
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                ..not_editing
            },
            move |_| {
                if !desktop_has_blocking_modal(store) {
                    store.desktop_site_picker_open.set(false);
                    store.desktop_sidebar_drawer_open.set(false);
                    store.poster_context_menu.set(None);
                    store.navigate_root(Route::Search);
                    if let Some(el) = store.desktop_search_input_ref.get_untracked() {
                        el.focus();
                    }
                }
            },
        );
    }

    // Apple HIG macOS Settings standard shortcut: Cmd+, (Ctrl+,) opens Settings when no blocking modal is open (HIG-22)
    on_key_with(
        "mod+,",
        KeyOptions {
            when: When::Always,
            ..not_editing
        },
        move |_| {
            if !desktop_has_blocking_modal(store) {
                store.desktop_site_picker_open.set(false);
                store.desktop_sidebar_drawer_open.set(false);
                store.poster_context_menu.set(None);
                store.refresh_logs();
                store.navigate_root(Route::Settings);
            }
        },
    );

    // Apple HIG File Management standard shortcut: Cmd+O opens local media / M3U / config file picker
    on_key_with(
        "mod+o",
        KeyOptions {
            when: When::Always,
            ..not_editing
        },
        move |_| {
            if !desktop_has_blocking_modal(store) {
                store.open_local_file_dialog();
            }
        },
    );

    // Apple HIG standard reload shortcut: Cmd+R refreshes active VOD site
    on_key_with("mod+r", not_editing, move |_| {
        if !desktop_has_blocking_modal(store) && store.route.get_untracked() == Route::Discover {
            store.refresh_active_site();
        }
    });

    // Cmd+1..5 root navigation shortcuts across primary sidebar destinations
    for (key, target) in [
        ("mod+1", Route::Discover),
        ("mod+2", Route::Search),
        ("mod+3", Route::Live),
        ("mod+4", Route::History),
        ("mod+5", Route::Favorites),
    ] {
        let route_target = target.clone();
        on_key_with(key, not_editing, move |_| {
            if !desktop_has_blocking_modal(store) {
                store.desktop_site_picker_open.set(false);
                store.desktop_sidebar_drawer_open.set(false);
                store.poster_context_menu.set(None);
                if matches!(route_target, Route::History | Route::Favorites) {
                    store.refresh_library();
                }
                store.navigate_root(route_target.clone());
            }
        });
    }

    // M: Mute / Unmute during playback
    on_key_with("m", not_editing, move |_| {
        if !desktop_has_any_overlay(store)
            && matches!(store.route.get_untracked(), Route::Player | Route::Live)
        {
            store.toggle_mute();
            store.flash_desktop_player_hud(true);
        }
    });

    // [ / ]: Step playback rate down / up in Player
    on_key_with("[", not_editing, move |_| {
        if !desktop_has_any_overlay(store) && store.route.get_untracked() == Route::Player {
            store.step_playback_rate(-1);
            store.flash_desktop_player_hud(true);
        }
    });
    on_key_with("]", not_editing, move |_| {
        if !desktop_has_any_overlay(store) && store.route.get_untracked() == Route::Player {
            store.step_playback_rate(1);
            store.flash_desktop_player_hud(true);
        }
    });

    // N / P: Next / Previous episode (Player) or channel (Live)
    on_key_with("n", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => store.step_episode(1),
            Route::Live => store.step_live_channel(1),
            _ => {}
        }
    });
    on_key_with("p", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => store.step_episode(-1),
            Route::Live => store.step_live_channel(-1),
            _ => {}
        }
    });

    // Space: toggle play/pause on Player or Live screens
    on_key_with("space", not_editing, move |_| {
        if !desktop_has_any_overlay(store)
            && matches!(store.route.get_untracked(), Route::Player | Route::Live)
        {
            store.toggle_play_pause();
            store.flash_desktop_player_hud(true);
        }
    });

    // Left / Right: seek -10s / +10s during VOD playback, or switch backup line in Live
    on_key_with("left", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => {
                store.seek_relative(-10_000);
                store.flash_desktop_player_hud(true);
            }
            Route::Live => store.step_live_line(-1),
            _ => {}
        }
    });
    on_key_with("right", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => {
                store.seek_relative(10_000);
                store.flash_desktop_player_hud(true);
            }
            Route::Live => store.step_live_line(1),
            _ => {}
        }
    });

    // Up / Down: adjust volume in Player, or switch channel in Live
    on_key_with("up", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => {
                store.adjust_volume(10);
                store.flash_desktop_player_hud(true);
            }
            Route::Live => store.step_live_channel(-1),
            _ => {}
        }
    });
    on_key_with("down", not_editing, move |_| {
        if desktop_has_any_overlay(store) {
            return;
        }
        match store.route.get_untracked() {
            Route::Player => {
                store.adjust_volume(-10);
                store.flash_desktop_player_hud(true);
            }
            Route::Live => store.step_live_channel(1),
            _ => {}
        }
    });

    // F / Cmd+Shift+F: toggle fullscreen mode (Apple HIG Going Full Screen)
    for key in ["f", "mod+shift+f"] {
        on_key_with(key, not_editing, move |_| {
            if !desktop_has_any_overlay(store)
                && matches!(store.route.get_untracked(), Route::Player | Route::Live)
            {
                let next = !store.player_fullscreen.get_untracked();
                store.player_fullscreen.set(next);
                store.flash_desktop_player_hud(true);
            }
        });
    }

    // Escape (When::Always so Esc works even while focused inside modal/filter inputs):
    // strictly closes top-most confirmation/QR/modal/popover/drawer one layer at a time (HIG-22, HIG-24)
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..not_editing
        },
        move |_| {
            if store.confirm_delete_repo.with_untracked(Option::is_some) {
                store.confirm_delete_repo.set(None);
            } else if store.confirm_forget_bridge_open.get_untracked() {
                store.confirm_forget_bridge_open.set(false);
            } else if store.confirm_clear_bridge_pin_open.get_untracked() {
                store.confirm_clear_bridge_pin_open.set(false);
            } else if store.confirm_clear_history_open.get_untracked() {
                store.confirm_clear_history_open.set(false);
            } else if store.confirm_delete_history.with_untracked(Option::is_some)
                || store
                    .confirm_remove_favorite
                    .with_untracked(Option::is_some)
            {
                store.confirm_delete_history.set(None);
                store.confirm_remove_favorite.set(None);
            } else if store.update_modal_open.get_untracked() {
                store.close_update_modal();
            } else if store.cloud_qr_modal.with_untracked(Option::is_some) {
                store.close_cloud_qr_login();
            } else if store.pending_jar_qr.with_untracked(Option::is_some) {
                store.dismiss_jar_qr();
            } else if store.poster_context_menu.with_untracked(Option::is_some) {
                store.poster_context_menu.set(None);
            } else if store.repo_modal_open.get_untracked() {
                if store.app_push_modal_open.get_untracked() {
                    store.close_app_push_modal();
                } else {
                    store.repo_modal_error.set(None);
                    store.editing_repo_id.set(None);
                    store.repo_modal_open.set(false);
                }
            } else if desktop_drawer_visible(store) {
                store.desktop_sidebar_drawer_open.set(false);
            } else if store.desktop_site_picker_open.get_untracked() {
                store.site_picker_filter.set(String::new());
                store.desktop_site_picker_open.set(false);
            } else if store.route.get_untracked() == Route::Live
                && store.live_sidebar_open.get_untracked()
                && live::live_overlay_sidebar_untracked(store)
            {
                // HIG-24: Dismiss Live overlay channel drawer before exiting fullscreen or navigating back!
                store.live_sidebar_open.set(false);
            } else if store.desktop_player_inspector_open.get_untracked()
                && store.route.get_untracked() == Route::Player
            {
                store.desktop_player_inspector_open.set(false);
            } else if store.player_fullscreen.get_untracked() {
                store.player_fullscreen.set(false);
            } else if store.player_mini_mode.get_untracked() {
                store.stop_mini_player();
            } else {
                store.go_back();
            }
        },
    );
}
