//! Collapsible translucent Liquid Glass / native macOS sidebar (`220px` ↔ `68px`).

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, apply_native_sidebar_backdrop,
    inner_radius,
};
use crate::router::Route;
use crate::state::AppStore;

pub fn desktop_sidebar(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let collapsed = store.sidebar_collapsed.get();
        let cfg = GlassConfig::from_store(store);
        let sidebar_w = if collapsed { 68.0 } else { 220.0 };

        let shell = view()
            .w(px(sidebar_w))
            .border_r_1()
            .border_color(move || theme().sidebar_border)
            .p_3()
            .gap_3()
            .justify_between()
            .bg(move || {
                if cfg.reduce_transparency {
                    theme().sidebar
                } else {
                    theme().sidebar.opacity(0.76)
                }
            })
            .child(
                view()
                    .gap_2()
                    .child(
                        // Cinema Amber Brand Header
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .py_1()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        view()
                                            .w(px(28.0))
                                            .h(px(28.0))
                                            .rounded(px(Radius::BADGE))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().primary)
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                text("D")
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || theme().primary_foreground),
                                            ),
                                    )
                                    .child((!collapsed).then(|| {
                                        view().gap(px(1.0)).child(
                                            text("Dragonfly · 蜻蜓")
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                    })),
                            )
                            .child(
                                button()
                                    .test_id("btn-toggle-sidebar")
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(Radius::BADGE))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().secondary.opacity(0.85))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .on_press(move || store.sidebar_collapsed.update(|c| *c = !*c))
                                    .child(
                                        text(if collapsed { "»" } else { "«" })
                                            .text_sm()
                                            .text_color(move || theme().secondary_foreground),
                                    ),
                            ),
                    )
                    .child(view().h(px(1.0)).bg(move || theme().sidebar_border))
                    .child(
                        view()
                            .gap_1()
                            .child(nav_item(
                                store,
                                "nav-discover",
                                "发现",
                                "发",
                                Route::Discover,
                                collapsed,
                            ))
                            .child(nav_item(
                                store,
                                "nav-search",
                                "聚合搜索",
                                "搜",
                                Route::Search,
                                collapsed,
                            ))
                            .child(nav_item(
                                store,
                                "nav-live",
                                "电视直播",
                                "直",
                                Route::Live,
                                collapsed,
                            ))
                            .child(nav_item(
                                store,
                                "nav-history",
                                "观看历史",
                                "史",
                                Route::History,
                                collapsed,
                            ))
                            .child(nav_item(
                                store,
                                "nav-favorites",
                                "我的收藏",
                                "藏",
                                Route::Favorites,
                                collapsed,
                            ))
                            .child(nav_item(
                                store,
                                "nav-settings",
                                "设置",
                                "设",
                                Route::Settings,
                                collapsed,
                            )),
                    ),
            )
            .child(
                // Bottom glass repo status card
                {
                    let card_r = Radius::CARD;
                    let pad = 8.0;
                    let btn_r = inner_radius(card_r, pad);
                    let repo_card = view()
                        .p(px(pad))
                        .gap_2()
                        .rounded(px(card_r))
                        .child((!collapsed).then(|| {
                            view()
                                .px_1()
                                .gap(px(2.0))
                                .child(
                                    text("当前订阅仓")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text(move || {
                                        store
                                            .active_repo
                                            .with(|r| r.as_ref().map(|repo| repo.name.clone()))
                                            .unwrap_or_else(|| "未导入".to_string())
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                                )
                        }))
                        .child(
                            button()
                                .test_id("btn-open-repo-modal")
                                .px_3()
                                .py_2()
                                .rounded(px(btn_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().primary)
                                .items_center()
                                .cursor_pointer()
                                .transition_colors()
                                .duration(Motion::DUR_FAST)
                                .ease_bezier(
                                    Motion::EASE_OUT_STRONG.0,
                                    Motion::EASE_OUT_STRONG.1,
                                    Motion::EASE_OUT_STRONG.2,
                                    Motion::EASE_OUT_STRONG.3,
                                )
                                .hover(|s| s.bg(move || theme().primary.map(|c| c.lighten(0.08))))
                                .active(|s| s.opacity(0.82))
                                .on_press(move || store.repo_modal_open.set(true))
                                .child(
                                    text(if collapsed { "仓" } else { "仓库配置" })
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        );
                    apply_liquid_glass(repo_card, GlassKind::Panel, cfg)
                },
            );

        apply_native_sidebar_backdrop(shell, cfg.reduce_transparency)
    })
}

fn nav_item(
    store: AppStore,
    tid: &'static str,
    label: &'static str,
    compact_label: &'static str,
    target: Route,
    collapsed: bool,
) -> impl IntoElement {
    let nav_key = target.nav_key();
    let click_target = target.clone();
    let is_active = move || store.route.with(|r| r.nav_key() == nav_key);

    button()
        .test_id(tid)
        .px_3()
        .py_2()
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || {
            if is_active() {
                theme().primary.opacity(0.28)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .bg(move || {
            if is_active() {
                theme().sidebar_accent
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .cursor_pointer()
        .transition_colors()
        .duration(Motion::DUR_FAST)
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .hover(|s| s.bg(move || theme().sidebar_accent.opacity(0.75)))
        .on_press(move || {
            if matches!(click_target, Route::History | Route::Favorites) {
                store.refresh_library();
            } else if matches!(click_target, Route::Settings) {
                store.refresh_logs();
            }
            store.navigate_root(click_target.clone());
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(when(is_active, move || {
                    view()
                        .w(px(3.0))
                        .h(px(14.0))
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().primary)
                }))
                .child(
                    text(if collapsed { compact_label } else { label })
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if is_active() {
                                theme().sidebar_accent_foreground
                            } else {
                                theme().sidebar_foreground
                            }
                        }),
                ),
        )
}
