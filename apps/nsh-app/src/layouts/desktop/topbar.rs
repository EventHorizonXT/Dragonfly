//! Single-row floating Atelier Liquid Glass desktop Command Bar (`h=56`, `R=20`, spec §2.1):
//! sidebar toggle (`btn-toggle-sidebar` with vector icon & accessible label) ->
//! friendly site selector dropdown (`desktop-site-picker` -> `desktop-site-option-{key}`) ->
//! elastic search bar (`input-global-search` + `⌘K`) -> Search CTA -> open local file -> repo trigger.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    friendly_site, is_site_playable, site_protocol_label, site_protocol_short,
};
use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, inner_radius, shortcut_badge,
    ui_tooltip,
};
use crate::layouts::desktop::is_sidebar_collapsed;
use crate::router::Route;
use crate::state::AppStore;

pub fn desktop_topbar(store: AppStore) -> impl IntoElement {
    let search_input_ref = element_ref();
    store.desktop_search_input_ref.set(Some(search_input_ref));
    let k_hint = shortcut_badge("mod+k");
    let o_hint = shortcut_badge("mod+o");

    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let collapsed = is_sidebar_collapsed(store);
        let win_w = store.desktop_window_width.get();
        let narrow = win_w < 760.0;
        let uses_overlay_drawer = win_w < 1100.0;
        let compact = win_w < 1080.0;
        let pad_x = if narrow { 12.0 } else { 24.0 };
        let chrome_r = Radius::DOCK; // 20
        let pad = 8.0;
        let inner_r = inner_radius(chrome_r, pad); // 12

        let k_hint_inner = k_hint.clone();
        let o_hint_inner = o_hint.clone();
        // HIG-58: On <1100px (narrow or medium auto-collapsed band), toggle the overlay sidebar drawer
        // instead of mutating wide-window `sidebar_collapsed` without visible feedback!
        let sidebar_tip = if uses_overlay_drawer {
            if store.desktop_sidebar_drawer_open.get() {
                "收起侧栏"
            } else {
                "展开侧栏"
            }
        } else if collapsed {
            "展开侧栏"
        } else {
            "收起侧栏"
        };

        let bar = view()
            .h(px(56.0))
            .px(px(pad))
            .flex_row()
            .items_center()
            .gap(px(if narrow { 6.0 } else { 8.0 }))
            .rounded(px(chrome_r))
            .pointer_events(PointerEvents::Auto)
            // 1. Sidebar collapse/expand button (single source of truth for auto-collapse & drawer!)
            .child(
                button()
                    .test_id("btn-toggle-sidebar")
                    .accessibility_label(sidebar_tip)
                    .tooltip(ui_tooltip(sidebar_tip))
                    .w(px(40.0))
                    .h(px(40.0))
                    .flex_shrink_0()
                    .rounded(px(inner_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(AdaptiveColor::TRANSPARENT)
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(move || theme().accent.opacity(0.75)))
                    .on_press(move || {
                        if store.desktop_window_width.get_untracked() < 1100.0 {
                            store.desktop_sidebar_drawer_open.update(|v| *v = !*v);
                        } else {
                            store.sidebar_collapsed.update(|c| *c = !*c);
                        }
                    })
                    .child(app_icon(
                        if narrow {
                            AppIcon::Shared(TvIcon::Menu)
                        } else if uses_overlay_drawer {
                            if store.desktop_sidebar_drawer_open.get() {
                                AppIcon::SidebarCollapse
                            } else {
                                AppIcon::SidebarExpand
                            }
                        } else if collapsed {
                            AppIcon::SidebarExpand
                        } else {
                            AppIcon::SidebarCollapse
                        },
                        18.0,
                        IconColors::fg(is_dark),
                    )),
            )
            // 2. Friendly Site Picker Dropdown trigger
            .child(when(
                move || !narrow,
                move || {
                    dynamic(move || {
                        let sites = store.sites.get();
                        let active_key = store.active_site_key.get();
                        if sites.is_empty() {
                            return button()
                                .test_id("desktop-site-picker")
                                .accessibility_label("配置站点")
                                .h(px(40.0))
                                .px_3()
                                .flex_shrink_0()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded(px(inner_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().secondary)
                                .border_1()
                                .border_color(move || theme().border)
                                .cursor_pointer()
                                .on_press(move || store.repo_modal_open.set(true))
                                .child(
                                    text("配置站点")
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().secondary_foreground),
                                )
                                .into_element();
                        }
                        let label = active_key
                            .as_deref()
                            .map(|k| friendly_site(&sites, k))
                            .unwrap_or_else(|| "选择站点".to_string());
                        let proto = active_key
                            .as_deref()
                            .and_then(|k| sites.iter().find(|s| s.key == k))
                            .map(site_protocol_short)
                            .unwrap_or("");
                        button()
                            .test_id("desktop-site-picker")
                            .accessibility_label(format!("切换站点：{label}"))
                            .h(px(40.0))
                            .max_w(px(210.0))
                            .px_3()
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .overflow_hidden()
                            .rounded(px(inner_r))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .cursor_pointer()
                            .hover(|s| s.bg(move || theme().accent))
                            .on_press(move || {
                                let next = !store.desktop_site_picker_open.get_untracked();
                                if !next {
                                    store.site_picker_filter.set(String::new());
                                }
                                store.desktop_site_picker_open.set(next);
                            })
                            .child(
                                text(label)
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(1)
                                    .text_color(move || theme().secondary_foreground),
                            )
                            .child((!compact && !proto.is_empty()).then(|| {
                                view().flex_shrink_0().child(
                                    text(proto)
                                        .text_xs()
                                        .number_of_lines(1)
                                        .text_color(move || theme().muted_foreground),
                                )
                            }))
                            .child(view().flex_shrink_0().child(app_icon(
                                AppIcon::ChevronDown,
                                14.0,
                                IconColors::muted(is_dark),
                            )))
                            .into_element()
                    })
                },
            ))
            // 3. Elastic global search input with Search icon, darker light-mode placeholder, & `⌘K` keycap
            .child(
                view()
                    .flex_1()
                    .min_w(px(100.0))
                    .max_w(px(520.0))
                    .h(px(40.0))
                    .px_3()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .rounded(px(inner_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || {
                        if cfg.reduce_transparency {
                            theme().muted
                        } else {
                            theme().muted.opacity(0.85)
                        }
                    })
                    .border_1()
                    .border_color(move || theme().input)
                    .child(app_icon(
                        AppIcon::Shared(TvIcon::Search),
                        16.0,
                        IconColors::muted(is_dark),
                    ))
                    .child(
                        input()
                            .element_ref(&search_input_ref)
                            .test_id("input-global-search")
                            .flex_1()
                            .min_w(px(0.0))
                            .value(store.search_input_draft)
                            .on_change(move |val: &str| {
                                store.search_input_draft.set(val.to_string())
                            })
                            .on_submit(move |val: &str| {
                                store.desktop_site_picker_open.set(false);
                                store.run_aggregate_search(val.to_string());
                            })
                            .placeholder("搜索影片、剧集或跨源换片...")
                            .placeholder_color(move || {
                                if is_dark {
                                    rgb(0x9b9ca6).to_hsla()
                                } else {
                                    rgb(0x52525e).to_hsla()
                                }
                            })
                            .py(px(6.0))
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    // Apple HIG Search Fields: inline Clear `×` when text is present; shortcut badge when empty
                    .child(dynamic(move || {
                        let has_text = !store.search_input_draft.with(String::is_empty);
                        if has_text {
                            Some(
                                button()
                                    .test_id("btn-clear-search")
                                    .accessibility_label("清除搜索内容")
                                    .tooltip(ui_tooltip("清除"))
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .flex_shrink_0()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().secondary)
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.scale(0.90))
                                    .on_press(move || store.clear_search_input())
                                    .child(app_icon(
                                        AppIcon::Close,
                                        11.0,
                                        IconColors::muted(is_dark),
                                    ))
                                    .into_element(),
                            )
                        } else if !compact {
                            Some(
                                view()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(6.0))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .flex_shrink_0()
                                    .child(
                                        text(k_hint_inner.clone())
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .into_element(),
                            )
                        } else {
                            None
                        }
                    })),
            )
            // 4. Calm monochrome Search button (Apple HIG: reserve solid accent fill for Hero primary CTA!)
            .child(
                button()
                    .test_id("btn-global-search")
                    .accessibility_label("聚合搜索")
                    .h(px(40.0))
                    .px_4()
                    .flex_shrink_0()
                    .rounded(px(inner_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || theme().secondary)
                    .border_1()
                    .border_color(move || theme().border)
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.86).scale(0.97))
                    .on_press(move || {
                        store.desktop_site_picker_open.set(false);
                        let kw = store.search_input_draft.get_untracked();
                        store.run_aggregate_search(kw);
                    })
                    .child(
                        text("搜索")
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    ),
            )
            // Spacer pushing utility buttons to the right edge
            .child(view().flex_1().min_w(px(0.0)))
            // 5. Open local media / M3U file button (hidden on very narrow widths)
            .child(when(
                move || !narrow,
                move || {
                    button()
                        .test_id("btn-open-local-file")
                        .accessibility_label("打开本地视频或直播源")
                        .tooltip(ui_tooltip(format!("打开本地文件… ({o_hint_inner})")))
                        .w(px(40.0))
                        .h(px(40.0))
                        .flex_shrink_0()
                        .rounded(px(inner_r))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .transition_all()
                        .duration(Motion::dur(Motion::DUR_FAST))
                        .ease_bezier(
                            Motion::EASE_OUT_STRONG.0,
                            Motion::EASE_OUT_STRONG.1,
                            Motion::EASE_OUT_STRONG.2,
                            Motion::EASE_OUT_STRONG.3,
                        )
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.scale(0.95).opacity(0.86))
                        .on_press(move || store.open_local_file_dialog())
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Folder),
                            18.0,
                            IconColors::fg(is_dark),
                        ))
                },
            ))
            // 6. Repository modal trigger button (single authoritative repo entry on Desktop)
            .child(when(
                move || !narrow,
                move || {
                    button()
                        .test_id("btn-open-repo-modal")
                        .accessibility_label("管理订阅仓库")
                        .tooltip(ui_tooltip("管理订阅仓库…"))
                        .h(px(40.0))
                        .max_w(px(176.0))
                        .px_3()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .rounded(px(inner_r))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .cursor_pointer()
                        .hover(|s| s.bg(move || theme().accent))
                        .on_press(move || {
                            store.app_push_modal_open.set(false);
                            store.repo_modal_open.set(true);
                        })
                        .child(view().flex_shrink_0().child(app_icon(
                            AppIcon::Shared(TvIcon::Sliders),
                            16.0,
                            IconColors::fg(is_dark),
                        )))
                        .child((!compact).then(|| {
                            text(move || {
                                store
                                    .active_repo
                                    .with(|r| r.as_ref().map(|repo| repo.name.clone()))
                                    .unwrap_or_else(|| "配置源".to_string())
                            })
                            .min_w(px(0.0))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .number_of_lines(1)
                            .text_color(move || theme().secondary_foreground)
                        }))
                },
            ));

        view()
            .px(px(pad_x))
            .pt(px(12.0))
            .pb(px(10.0))
            .pointer_events(PointerEvents::BoxNone)
            .child(apply_liquid_glass(bar, GlassKind::Chrome, cfg))
    })
}

/// Anchored Liquid Glass site switcher dropdown listing friendly Chinese names & protocol tags.
pub fn site_picker_popover(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(50)
        .on_press(move || {
            store.site_picker_filter.set(String::new());
            store.desktop_site_picker_open.set(false);
        })
        .child(dynamic(move || {
            let cfg = GlassConfig::from_store(store);
            let is_dark = cfg.is_dark;
            let sites = store.sites.get();
            let active_key = store.active_site_key.get();
            let win_w = store.desktop_window_width.get();
            let win_h = store.window_height.get().max(360.0);
            let max_pop_h = (win_h - 104.0).clamp(220.0, 460.0);
            let max_list_h = (max_pop_h - 130.0).clamp(110.0, 330.0);
            let popover_w = (win_w - 32.0).clamp(240.0, 336.0);
            let desired_left: f32 = if win_w < 760.0 {
                16.0
            } else if is_sidebar_collapsed(store) {
                140.0
            } else {
                292.0
            };
            let left_offset = desired_left.min((win_w - popover_w - 16.0).max(16.0));

            let panel = view()
                .absolute()
                .top(px(80.0))
                .left(px(left_offset))
                .w(px(popover_w))
                .max_h(px(max_pop_h))
                .p(px(12.0))
                .gap(px(8.0))
                .rounded(px(Radius::DOCK))
                .on_press(|| {})
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .px_2()
                        .child(
                            text("切换首页数据源")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            button()
                                .h(px(28.0))
                                .px_2()
                                .rounded(px(Radius::BADGE))
                                .on_press(move || {
                                    store.site_picker_filter.set(String::new());
                                    store.desktop_site_picker_open.set(false);
                                    store.repo_modal_open.set(true);
                                })
                                .child(
                                    text("管理订阅")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                ),
                        ),
                )
                .child(
                    input()
                        .test_id("input-site-filter")
                        .h(px(34.0))
                        .px_3()
                        .rounded(px(Radius::CONTROL))
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store.site_picker_filter)
                        .on_change(move |v: &str| store.site_picker_filter.set(v.to_string()))
                        .placeholder("筛选站点名称...")
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(
                    scroll()
                        .max_h(px(max_list_h))
                        .child(view().gap_1().children({
                            let q = store.site_picker_filter.get().trim().to_ascii_lowercase();
                            let home_key = store.home_site_key.get();
                            sites
                                .clone()
                                .into_iter()
                                .filter(move |site| {
                                    if q.is_empty() {
                                        return true;
                                    }
                                    let disp =
                                        friendly_site(&sites, &site.key).to_ascii_lowercase();
                                    disp.contains(&q) || site.key.to_ascii_lowercase().contains(&q)
                                })
                                .map(move |site| {
                                    let key = site.key.clone();
                                    let all_s = store.sites.get_untracked();
                                    let display = friendly_site(&all_s, &key);
                                    let proto = site_protocol_label(&site);
                                    let supported = is_site_playable(&site);
                                    let selected = active_key.as_deref() == Some(key.as_str());
                                    let is_home = home_key.as_deref() == Some(key.as_str());
                                    let tid = format!("desktop-site-option-{key}");

                                    button()
                                        .test_id(&tid)
                                        .disabled(!supported)
                                        .h(px(48.0))
                                        .px_3()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(move || {
                                            if selected {
                                                theme().accent
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .opacity(if supported { 1.0 } else { 0.45 })
                                        .cursor_pointer()
                                        .transition_colors()
                                        .duration(Motion::dur(Motion::DUR_FAST))
                                        .hover(|s| s.bg(move || theme().accent.opacity(0.75)))
                                        .on_press(move || {
                                            store.desktop_site_picker_open.set(false);
                                            store.site_picker_filter.set(String::new());
                                            store.set_home_site(key.clone());
                                            if store.route.get_untracked() != Route::Discover {
                                                store.navigate_root(Route::Discover);
                                            }
                                        })
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap(px(2.0))
                                                .child(
                                                    text(if is_home {
                                                        format!("{display} · 首页")
                                                    } else {
                                                        display
                                                    })
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        if selected {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                                )
                                                .child(
                                                    text(if supported {
                                                        proto.to_string()
                                                    } else {
                                                        format!("{proto} · 需连安卓局域网桥")
                                                    })
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                                ),
                                        )
                                        .child(selected.then(|| {
                                            app_icon(
                                                AppIcon::Shared(TvIcon::Check),
                                                16.0,
                                                IconColors::primary(is_dark),
                                            )
                                        }))
                                })
                        })),
                );

            apply_liquid_glass(panel, GlassKind::Modal, cfg)
        }))
}
