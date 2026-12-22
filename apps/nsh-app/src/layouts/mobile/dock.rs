//! Floating interactive Liquid Glass bottom 4-tab dock (`R=28`, `h=56`, `44×44pt` touch targets).
//! Hidden automatically during landscape fullscreen playback.

use nsh_base::{button, theme};
use nsh_core::GlassEffect;
use nsh_core::prelude::*;

use crate::design::{GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass};
use crate::router::Route;
use crate::state::AppStore;

pub fn mobile_dock(store: AppStore) -> impl IntoElement {
    when(
        move || {
            let is_landscape_media = store.mobile_landscape.get()
                && matches!(store.route.get(), Route::Player | Route::Live);
            !is_landscape_media
                && !matches!(store.route.get(), Route::Player | Route::Detail { .. })
        },
        move || {
            view()
                .absolute()
                .bottom(px(12.0))
                .left(px(14.0))
                .right(px(14.0))
                .z_index(50)
                .child(dynamic(move || {
                    let cfg = GlassConfig::from_store(store);
                    let tabs = [
                        ("mobile-tab-discover", "发", "发现", Route::Discover),
                        ("mobile-tab-search", "搜", "搜索", Route::Search),
                        ("mobile-tab-live", "直", "直播", Route::Live),
                        ("mobile-tab-mine", "我", "我的", Route::Settings),
                    ];
                    let dock = view()
                        .h(px(56.0))
                        .px(px(6.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .rounded(px(28.0))
                        .children(tabs.into_iter().map(move |(tid, glyph, label, target)| {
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
                                .flex_1()
                                .h(px(44.0))
                                .rounded(px(Radius::PILL))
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
                                        .child(
                                            text(glyph)
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || {
                                                    if is_active() {
                                                        theme().primary
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                }),
                                        )
                                        .child(
                                            text(label)
                                                .text_xs()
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
