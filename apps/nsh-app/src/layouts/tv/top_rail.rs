//! Flat 10-foot TV top navigation rail with Cinema Amber active underline.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, surface_elevated};
use crate::state::AppStore;

use super::focus::{TOP_RAIL_ROUTES, TvFocus, TvZone};

const TAB_LABELS: [&str; 6] = ["发现", "搜索", "直播", "历史", "收藏", "设置"];

pub fn tv_top_rail(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .px(px(Spacing::TV_SAFE))
        .pt(px(Spacing::LG))
        .pb(px(Spacing::MD))
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(Spacing::LG))
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            // Wordmark
            view()
                .flex_row()
                .items_center()
                .gap(px(Spacing::SM))
                .child(
                    view()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().primary)
                        .items_center()
                        .justify_center()
                        .child(
                            text("D")
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().primary_foreground),
                        ),
                )
                .child(
                    text("DRAGONFLY · 蜻蜓")
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().primary),
                ),
        )
        .child(
            // Navigation tabs
            view()
                .flex_row()
                .items_center()
                .gap(px(Spacing::SM))
                .children(TOP_RAIL_ROUTES.iter().enumerate().map(|(idx, route)| {
                    let target = route.clone();
                    let label = TAB_LABELS[idx];
                    let nav_key = target.nav_key();
                    let tid = format!("tv-nav-{nav_key}");
                    let is_active = move || store.route.with(|r| r.nav_key() == nav_key);
                    let is_focused =
                        move || focus.zone.get() == TvZone::TopRail && focus.top_idx.get() == idx;

                    button()
                        .test_id(&tid)
                        .px_4()
                        .py_2()
                        .rounded(px(Radius::CONTROL))
                        .bg(move || {
                            if is_focused() {
                                surface_elevated()
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .border_b_1()
                        .border_color(move || {
                            if is_active() {
                                theme().primary
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .outline(px(2.0))
                        .outline_color(move || {
                            if is_focused() {
                                theme().primary
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .outline_offset(px(2.0))
                        .on_press(move || {
                            focus.top_idx.set(idx);
                            if matches!(
                                target,
                                crate::router::Route::History | crate::router::Route::Favorites
                            ) {
                                store.refresh_library();
                            } else if matches!(target, crate::router::Route::Settings) {
                                store.refresh_logs();
                            }
                            store.navigate_root(target.clone());
                            focus.sync_route_focus(store, &target);
                        })
                        .child(
                            text(label)
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || {
                                    if is_active() || is_focused() {
                                        theme().primary
                                    } else {
                                        theme().foreground
                                    }
                                }),
                        )
                })),
        )
        .child(
            // Active site & Menu hint
            view()
                .flex_row()
                .items_center()
                .gap(px(Spacing::MD))
                .child(
                    text(move || {
                        store
                            .active_site_key
                            .get()
                            .unwrap_or_else(|| "未选源".to_string())
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    button()
                        .test_id("tv-btn-open-menu")
                        .px_3()
                        .py_1()
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(move || focus.open_menu(store))
                        .child(
                            text("MENU 换源")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
}
