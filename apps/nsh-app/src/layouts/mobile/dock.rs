//! Floating Pocket Liquid Glass bottom 4-tab dock (`R=32`, `h=64`, spec §3.1).
//! Uses crisp 24px vector SVG icons (`Vod`, `Search`, `Live`, `Person`) + labels.
//! Hidden automatically on Detail, Player, landscape Live, modals, and soft keyboard.

use nsh_base::{button, theme};
use nsh_core::GlassEffect;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{GlassConfig, GlassKind, Motion, apply_liquid_glass};
use crate::layouts::mobile::is_mobile_dock_visible;
use crate::router::Route;
use crate::state::AppStore;

pub fn mobile_dock(store: AppStore) -> impl IntoElement {
    when(
        move || is_mobile_dock_visible(store),
        move || {
            view()
                .test_id("mobile-dock")
                .absolute()
                .bottom(move || px(safe_area().bottom.0 + 12.0))
                .left(px(24.0))
                .right(px(24.0))
                .z_index(50)
                .items_center()
                .child(dynamic(move || {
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
                    let dock = view()
                        .w_full()
                        .max_w(px(440.0))
                        .h(px(64.0))
                        .p(px(8.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .rounded(px(32.0))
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
                                .transition_colors()
                                .duration(Motion::DUR_FAST)
                                .ease_bezier(
                                    Motion::EASE_IN_OUT.0,
                                    Motion::EASE_IN_OUT.1,
                                    Motion::EASE_IN_OUT.2,
                                    Motion::EASE_IN_OUT.3,
                                )
                                .on_press(move || {
                                    if matches!(click_route, Route::Settings) {
                                        store.refresh_library();
                                        store.refresh_logs();
                                    }
                                    store.mobile_landscape.set(false);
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
                    if cfg.reduce_transparency {
                        styled
                    } else {
                        styled.glass_effect(GlassEffect::Regular.interactive())
                    }
                }))
        },
    )
}
