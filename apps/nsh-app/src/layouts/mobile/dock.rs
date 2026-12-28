//! Adaptive Pocket / iPadOS Floating Liquid Glass Tab Bar (Apple HIG Tab Bars):
//! - iPhone Compact Width: bottom-anchored floating capsule (`R=32`, `h=64`, stacked icon + label)
//!   inside the single-hand thumb reach zone.
//! - iPad Regular Width (`w >= 700 && h >= 540`): iPadOS 26 top-center floating Liquid Glass
//!   capsule (`R=23`, `h=46`, side-by-side icon + label), completely freeing the bottom canvas!
//! - Automatically hidden on Detail, Player, landscape Live, modals, and soft keyboard.

use nsh_base::{button, theme};
use nsh_core::GlassEffect;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{GlassConfig, GlassKind, Motion, apply_liquid_glass, trigger_haptic};
use crate::layouts::mobile::is_mobile_dock_visible;
use crate::router::Route;
use crate::state::AppStore;

pub fn mobile_dock(store: AppStore, is_ipad_top_tabs: Signal<bool>) -> impl IntoElement {
    when(
        move || is_mobile_dock_visible(store),
        move || {
            dynamic(move || {
                let top_ipad = is_ipad_top_tabs.get();
                let cfg = GlassConfig::from_store(store);
                let is_dark = cfg.is_dark;
                let tabs = [
                    (
                        "mobile-tab-discover",
                        AppIcon::Shared(TvIcon::Vod),
                        "发现",
                        Route::Discover,
                    ),
                    (
                        "mobile-tab-search",
                        AppIcon::Shared(TvIcon::Search),
                        "搜索",
                        Route::Search,
                    ),
                    (
                        "mobile-tab-live",
                        AppIcon::Shared(TvIcon::Live),
                        "直播",
                        Route::Live,
                    ),
                    ("mobile-tab-mine", AppIcon::Person, "我的", Route::Settings),
                ];

                if top_ipad {
                    // iPadOS 26 Regular-Width Top Floating Liquid Glass Capsule (44pt primary tabs — HIG-18!)
                    let capsule = view()
                        .h(px(52.0))
                        .p(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .rounded(px(26.0))
                        .pointer_events(PointerEvents::Auto)
                        .children(tabs.into_iter().map(move |(tid, icon, label, target)| {
                            let nav_key = target.nav_key();
                            let is_mine_tab = matches!(target, Route::Settings);
                            let is_active = move || {
                                let cur = store.route.get();
                                if is_mine_tab {
                                    matches!(
                                        cur,
                                        Route::History | Route::Favorites | Route::Settings
                                    )
                                } else {
                                    cur.nav_key() == nav_key
                                }
                            };
                            let click_route = target;
                            button()
                                .test_id(tid)
                                .accessibility_label(label)
                                .selected(is_active())
                                .h(px(44.0))
                                .px(px(16.0))
                                .rounded(px(22.0))
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .bg(move || {
                                    if is_active() {
                                        theme().accent
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .cursor_pointer()
                                .transition_all()
                                .duration(Motion::dur(Motion::DUR_FAST))
                                .ease_bezier(
                                    Motion::EASE_OUT_STRONG.0,
                                    Motion::EASE_OUT_STRONG.1,
                                    Motion::EASE_OUT_STRONG.2,
                                    Motion::EASE_OUT_STRONG.3,
                                )
                                .active(|s| s.scale(0.95).opacity(0.88))
                                .on_press(move || {
                                    trigger_haptic(Haptic::Selection);
                                    if matches!(click_route, Route::Settings) {
                                        store.refresh_library();
                                        store.refresh_logs();
                                    }
                                    store.set_mobile_landscape(false);
                                    store.navigate_root(click_route.clone());
                                })
                                .child(dynamic(move || {
                                    let active = is_active();
                                    let color = if active {
                                        IconColors::accent_fg(is_dark)
                                    } else {
                                        IconColors::muted(is_dark)
                                    };
                                    app_icon(icon, 17.0, color)
                                }))
                                .child(
                                    text(label)
                                        .text_sm()
                                        .font_weight(if is_active() {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .number_of_lines(1)
                                        .text_color(move || {
                                            if is_active() {
                                                theme().accent_foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                        }));

                    let styled = apply_liquid_glass(capsule, GlassKind::Hud, cfg);
                    let final_bar = if cfg.reduce_transparency {
                        styled
                    } else {
                        styled.glass_effect(GlassEffect::Regular.interactive())
                    };

                    return view()
                        .test_id("mobile-dock")
                        .absolute()
                        .top(move || px(safe_area().top.0 + 10.0))
                        .left(px(24.0))
                        .right(px(24.0))
                        .z_index(50)
                        .items_center()
                        .pointer_events(PointerEvents::BoxNone)
                        .scroll_edge_element(store.active_scroll_ref, ScrollEdge::Top)
                        .child(final_bar)
                        .into_element();
                }

                // iPhone Compact-Width Bottom Floating Liquid Glass Dock (thumb-zone)
                let dock = view()
                    .w_full()
                    .max_w(px(440.0))
                    .h(px(64.0))
                    .p(px(8.0))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .rounded(px(32.0))
                    .pointer_events(PointerEvents::Auto)
                    .children(tabs.into_iter().map(move |(tid, icon, label, target)| {
                        let nav_key = target.nav_key();
                        let is_mine_tab = matches!(target, Route::Settings);
                        let is_active = move || {
                            let cur = store.route.get();
                            if is_mine_tab {
                                matches!(cur, Route::History | Route::Favorites | Route::Settings)
                            } else {
                                cur.nav_key() == nav_key
                            }
                        };
                        let click_route = target;
                        button()
                            .test_id(tid)
                            .accessibility_label(label)
                            .selected(is_active())
                            .flex_1()
                            .h(px(48.0))
                            .rounded(px(24.0))
                            .items_center()
                            .justify_center()
                            .bg(move || {
                                if is_active() {
                                    theme().accent
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .cursor_pointer()
                            .transition_all()
                            .duration(Motion::dur(Motion::DUR_FAST))
                            .ease_bezier(
                                Motion::EASE_OUT_STRONG.0,
                                Motion::EASE_OUT_STRONG.1,
                                Motion::EASE_OUT_STRONG.2,
                                Motion::EASE_OUT_STRONG.3,
                            )
                            .active(|s| s.scale(0.94).opacity(0.88))
                            .on_press(move || {
                                trigger_haptic(Haptic::Selection);
                                if matches!(click_route, Route::Settings) {
                                    store.refresh_library();
                                    store.refresh_logs();
                                }
                                store.set_mobile_landscape(false);
                                store.navigate_root(click_route.clone());
                            })
                            .child(
                                view()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(2.0))
                                    .child(dynamic(move || {
                                        let active = is_active();
                                        let color = if active {
                                            IconColors::accent_fg(is_dark)
                                        } else {
                                            IconColors::muted(is_dark)
                                        };
                                        app_icon(icon, 22.0, color)
                                    }))
                                    .child(
                                        text(label)
                                            .text_xs()
                                            .line_height(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if is_active() {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    ),
                            )
                    }));

                let styled = apply_liquid_glass(dock, GlassKind::Hud, cfg);
                let final_bar = if cfg.reduce_transparency {
                    styled
                } else {
                    styled.glass_effect(GlassEffect::Regular.interactive())
                };

                view()
                    .test_id("mobile-dock")
                    .absolute()
                    .bottom(move || px(safe_area().bottom.0 + 12.0))
                    .left(px(24.0))
                    .right(px(24.0))
                    .z_index(50)
                    .items_center()
                    .pointer_events(PointerEvents::BoxNone)
                    .scroll_edge_element(store.active_scroll_ref, ScrollEdge::Bottom)
                    .child(final_bar)
                    .into_element()
            })
        },
    )
}
