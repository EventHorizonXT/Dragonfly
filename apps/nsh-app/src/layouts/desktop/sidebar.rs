//! Collapsible Atelier Liquid Glass / native macOS sidebar (`220px` ↔ `68px`, spec §2.1).
//! Uses official 3D `brand_logo(32)` and crisp 20px vector SVG icons — zero single-char hacks.
//! Toggle control lives in the Command Bar (`topbar.rs`) as `btn-toggle-sidebar`.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo};
use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, apply_native_sidebar_backdrop,
    inner_radius,
};
use crate::layouts::desktop::is_sidebar_collapsed;
use crate::router::Route;
use crate::state::AppStore;

pub fn desktop_sidebar(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let collapsed = is_sidebar_collapsed(store);
        desktop_sidebar_inner(store, collapsed, false)
    })
}

/// Overlay drawer variant rendered on narrow viewports (`< 760px`) without reserving layout width.
pub fn desktop_sidebar_drawer(store: AppStore) -> impl IntoElement {
    dynamic(move || desktop_sidebar_inner(store, false, true))
}

fn desktop_sidebar_inner(store: AppStore, collapsed: bool, is_drawer: bool) -> impl IntoElement {
    let cfg = GlassConfig::from_store(store);
    let is_dark = cfg.is_dark;
    let sidebar_w = if collapsed { 68.0 } else { 220.0 };

    let shell = view()
        .w(px(sidebar_w))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .p(px(12.0))
        .gap(px(16.0))
        .justify_between()
        .bg(move || {
            if cfg.reduce_transparency || is_drawer {
                theme().sidebar
            } else {
                theme().sidebar.opacity(0.78)
            }
        })
        .child(
            view()
                .gap(px(20.0))
                .child(
                    // Top brand header row (h=48): 3D Dragonfly logo + wordmark
                    view()
                        .h(px(48.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .px(px(if collapsed { 0.0 } else { 4.0 }))
                        .child(brand_logo(32.0))
                        .child((!collapsed).then(|| {
                            view().flex_1().min_w(px(0.0)).child(
                                text("Dragonfly · 蜻蜓")
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            )
                        })),
                )
                .child(
                    view()
                        .gap(px(16.0))
                        .child(
                            // Primary navigation group
                            view()
                                .gap(px(4.0))
                                .child(nav_item(
                                    store,
                                    "nav-discover",
                                    "发现",
                                    AppIcon::Shared(TvIcon::Vod),
                                    Route::Discover,
                                    collapsed,
                                    is_dark,
                                ))
                                .child(nav_item(
                                    store,
                                    "nav-search",
                                    "聚合搜索",
                                    AppIcon::Shared(TvIcon::Search),
                                    Route::Search,
                                    collapsed,
                                    is_dark,
                                ))
                                .child(nav_item(
                                    store,
                                    "nav-live",
                                    "电视直播",
                                    AppIcon::Shared(TvIcon::Live),
                                    Route::Live,
                                    collapsed,
                                    is_dark,
                                )),
                        )
                        .child(view().h(px(1.0)).bg(move || theme().sidebar_border))
                        .child(
                            // Library group
                            view()
                                .gap(px(4.0))
                                .child(nav_item(
                                    store,
                                    "nav-history",
                                    "观看历史",
                                    AppIcon::Shared(TvIcon::History),
                                    Route::History,
                                    collapsed,
                                    is_dark,
                                ))
                                .child(nav_item(
                                    store,
                                    "nav-favorites",
                                    "我的收藏",
                                    AppIcon::Shared(TvIcon::Favorite),
                                    Route::Favorites,
                                    collapsed,
                                    is_dark,
                                )),
                        ),
                ),
        )
        .child(
            // Bottom section: Settings + Active Repo card
            view()
                .gap(px(10.0))
                .child(nav_item(
                    store,
                    "nav-settings",
                    "设置",
                    AppIcon::Shared(TvIcon::Settings),
                    Route::Settings,
                    collapsed,
                    is_dark,
                ))
                .child(if collapsed {
                    button()
                        .test_id("btn-open-repo-modal")
                        .accessibility_label("管理订阅")
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(Radius::CONTROL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().primary)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_press(move || {
                            store.app_push_modal_open.set(false);
                            store.repo_modal_open.set(true);
                        })
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Folder),
                            20.0,
                            IconColors::primary_fg(is_dark),
                        ))
                        .into_element()
                } else {
                    let card_r = Radius::CARD;
                    let pad = 10.0;
                    let btn_r = inner_radius(card_r, pad);
                    let repo_card = view()
                        .p(px(pad))
                        .gap_2()
                        .rounded(px(card_r))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(app_icon(
                                    AppIcon::Shared(TvIcon::Folder),
                                    16.0,
                                    IconColors::accent_fg(is_dark),
                                ))
                                .child(
                                    text(move || {
                                        store
                                            .active_repo
                                            .with(|r| r.as_ref().map(|repo| repo.name.clone()))
                                            .unwrap_or_else(|| "未配置仓库".to_string())
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .flex_1()
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            button()
                                .test_id("btn-open-repo-modal")
                                .accessibility_label("管理订阅")
                                .h(px(36.0))
                                .px_3()
                                .rounded(px(btn_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || {
                                    if is_dark {
                                        theme().primary
                                    } else {
                                        theme().accent_foreground
                                    }
                                })
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .transition_colors()
                                .duration(Motion::DUR_FAST)
                                .active(|s| s.opacity(0.82))
                                .on_press(move || {
                                    store.app_push_modal_open.set(false);
                                    store.repo_modal_open.set(true);
                                })
                                .child(
                                    text("管理订阅")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if is_dark {
                                                theme().primary_foreground
                                            } else {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            }
                                        }),
                                ),
                        );
                    apply_liquid_glass(repo_card, GlassKind::Panel, cfg).into_element()
                }),
        );

    if is_drawer {
        shell.into_element()
    } else {
        apply_native_sidebar_backdrop(shell, cfg.reduce_transparency).into_element()
    }
}

fn nav_item(
    store: AppStore,
    tid: &'static str,
    label: &'static str,
    icon: AppIcon,
    target: Route,
    collapsed: bool,
    is_dark: bool,
) -> impl IntoElement {
    let nav_key = target.nav_key();
    let click_target = target.clone();
    let is_active = move || store.route.with(|r| r.nav_key() == nav_key);

    button()
        .test_id(tid)
        .accessibility_label(label)
        .h(px(44.0))
        .px(px(if collapsed { 0.0 } else { 10.0 }))
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .border_1()
        .border_color(move || {
            if is_active() {
                theme().primary.opacity(0.26)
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
            store.desktop_site_picker_open.set(false);
            store.desktop_sidebar_drawer_open.set(false);
            if matches!(click_target, Route::History | Route::Favorites) {
                store.refresh_library();
            } else if matches!(click_target, Route::Settings) {
                store.refresh_logs();
            }
            store.navigate_root(click_target.clone());
        })
        .child(when(
            move || !collapsed && is_active(),
            move || {
                view()
                    .w(px(3.0))
                    .h(px(16.0))
                    .rounded(px(Radius::PILL))
                    .bg(move || theme().primary)
                    .flex_shrink_0()
            },
        ))
        .child(dynamic(move || {
            let color = if is_active() {
                IconColors::accent_fg(is_dark)
            } else {
                IconColors::muted(is_dark)
            };
            app_icon(icon, 20.0, color)
        }))
        .child((!collapsed).then(|| {
            text(label)
                .flex_1()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || {
                    if is_active() {
                        theme().sidebar_accent_foreground
                    } else {
                        theme().sidebar_foreground
                    }
                })
        }))
}
