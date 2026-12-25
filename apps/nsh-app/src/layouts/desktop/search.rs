//! Desktop Aggregate Search screen (spec §2.3):
//! always-mounted `search-status-label`, recent & hot search chips, site filter pills,
//! responsive 2:3 `media_poster_card` grid with friendly Chinese site badges.

use std::collections::BTreeSet;

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{friendly_site, icon_empty_box, media_poster_card_with_menu};
use crate::design::{ButtonVariant, Radius, app_button, is_store_dark};
use crate::layouts::desktop::desktop_content_width;
use crate::router::Route;
use crate::state::AppStore;

const HOT_KEYWORDS: [&str; 4] = ["三体", "流浪地球2", "沙丘2", "繁花"];

pub fn search_view(store: AppStore) -> impl IntoElement {
    let scroll_ref = element_ref();
    store.active_scroll_ref.set(Some(scroll_ref));

    scroll().element_ref(&scroll_ref).flex_1().child(
        view()
            .px(px(24.0))
            .pt(px(80.0))
            .pb(px(24.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let is_dark = is_store_dark(store);
                let gap_x = 16.0;
                let cols = ((content_w + gap_x) / 176.0).floor().clamp(2.0, 8.0) as usize;
                let card_w = ((content_w - gap_x * (cols as f32 - 1.0)) / cols as f32).floor();

                view()
                    .w(px(content_w))
                    .gap(px(16.0))
                    // Header + count badge + always-mounted search status row
                    .child(
                        view()
                            .gap(px(6.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        text(move || {
                                            let q = store.search_query.get();
                                            if q.is_empty() {
                                                "聚合搜索".to_string()
                                            } else {
                                                format!("聚合搜索：「{q}」")
                                            }
                                        })
                                        .text_size(px(26.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                    )
                                    .child(dynamic(move || {
                                        let all_items = store.search_results.get();
                                        let filter = store.search_site_filter.get();
                                        let visible = all_items
                                            .iter()
                                            .filter(|i| {
                                                filter.as_deref().is_none_or(|f| i.site_key == f)
                                            })
                                            .count();
                                        if visible == 0 && !store.searching.get() {
                                            return None;
                                        }
                                        Some(
                                            view()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded(px(Radius::PILL))
                                                .bg(move || theme().accent)
                                                .border_1()
                                                .border_color(move || theme().primary.opacity(0.32))
                                                .child(
                                                    text(format!("{visible} 条结果"))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .tabular_nums()
                                                        .text_color(move || {
                                                            theme().accent_foreground
                                                        }),
                                                ),
                                        )
                                    })),
                            )
                            .child(
                                text(move || store.search_status.get())
                                    .test_id("search-status-label")
                                    .text_sm()
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    // Site filter bar when >= 2 distinct sites returned
                    .child(dynamic(move || {
                        let items = store.search_results.get();
                        let unique_keys: Vec<String> = items
                            .iter()
                            .map(|i| i.site_key.clone())
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect();
                        if unique_keys.len() < 2 {
                            return None;
                        }
                        let active_filter = store.search_site_filter.get();
                        let sites = store.sites.get();
                        let all_active = active_filter.is_none();
                        Some(
                            scroll().horizontal().child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(filter_chip("全部站点", all_active, move || {
                                        store.search_site_filter.set(None);
                                    }))
                                    .children(unique_keys.into_iter().map(move |key| {
                                        let label = friendly_site(&sites, &key);
                                        let selected =
                                            active_filter.as_deref() == Some(key.as_str());
                                        filter_chip(label, selected, move || {
                                            store.search_site_filter.set(Some(key.clone()));
                                        })
                                    })),
                            ),
                        )
                    }))
                    // Results or Recent + Hot suggestions
                    .child(dynamic(move || {
                        let items = store.search_results.get();
                        if items.is_empty() {
                            if store.searching.get() {
                                let reduced = reduce_motion();
                                return view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(gap_x))
                                    .children((0..cols.max(5)).map(move |_| {
                                        let skel = view()
                                            .w(px(card_w))
                                            .gap(px(8.0))
                                            .child(
                                                view()
                                                    .w(px(card_w))
                                                    .h(px((card_w * 1.5).round()))
                                                    .rounded(px(Radius::CARD))
                                                    .bg(move || theme().muted),
                                            )
                                            .child(
                                                view()
                                                    .h(px(14.0))
                                                    .w(px(card_w * 0.7))
                                                    .rounded(px(4.0))
                                                    .bg(move || theme().muted),
                                            );
                                        if reduced { skel } else { skel.animate_pulse() }
                                    }))
                                    .into_element();
                            }

                            let recent = store.app_recent_searches.get();
                            let hot_filtered: Vec<&'static str> = HOT_KEYWORDS
                                .into_iter()
                                .filter(|k| !recent.iter().any(|r| r == k))
                                .collect();
                            let q = store.search_query.get();
                            let android_jar_count = store.sites.with(|list| {
                                list.iter()
                                    .filter(|s| core_spider::is_android_only_jar_site(s))
                                    .count()
                            });
                            let has_bridge =
                                !store.remote_jar_bridge_url.get().trim().is_empty();

                            return view()
                                .gap(px(20.0))
                                .pt_2()
                                .child((!q.is_empty()).then(|| {
                                    view()
                                        .p_5()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap_4()
                                        .rounded(px(Radius::CARD))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(220.0))
                                                .flex_row()
                                                .items_center()
                                                .gap_4()
                                                .child(icon_empty_box(
                                                    AppIcon::Shared(TvIcon::Search),
                                                    is_dark,
                                                    48.0,
                                                ))
                                                .child(
                                                    view()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .gap_1()
                                                        .child(
                                                            text(format!(
                                                                "未找到与「{q}」匹配的影片"
                                                            ))
                                                            .text_base()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                        )
                                                        .child(
                                                            text(if android_jar_count > 0 && !has_bridge {
                                                                format!(
                                                                    "当前订阅包含 {android_jar_count} 个安卓专属 JAR 源（桌面无法直接加载 ARM .so），连接局域网安卓爬虫桥即可全量检索。"
                                                                )
                                                            } else {
                                                                "可尝试更换关键词，或点击下方热门推荐快速检索。".to_string()
                                                            })
                                                            .text_xs()
                                                            .text_color(move || theme().muted_foreground),
                                                        ),
                                                ),
                                        )
                                        .child((android_jar_count > 0 && !has_bridge).then(|| {
                                            app_button(
                                                "btn-search-open-bridge",
                                                ButtonVariant::Primary,
                                                "配置局域网爬虫桥",
                                                move || store.navigate_root(Route::Settings),
                                            )
                                        }))
                                }))
                                .child((!recent.is_empty()).then(|| {
                                    view()
                                        .gap(px(12.0))
                                        .child(
                                            view()
                                                .flex_row()
                                                .justify_between()
                                                .items_center()
                                                .child(
                                                    text("最近搜索")
                                                        .text_size(px(18.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    button()
                                                        .test_id("desktop-search-clear-recent")
                                                        .on_press(move || {
                                                            store.clear_app_recent_searches();
                                                        })
                                                        .child(
                                                            text("清空最近")
                                                                .text_xs()
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        ),
                                                ),
                                        )
                                        .child(view().flex_row().flex_wrap().gap_2().children(
                                            recent.into_iter().enumerate().map(move |(i, kw)| {
                                                let tid = format!("desktop-search-recent-{i}");
                                                keyword_chip(&tid, kw.clone(), move || {
                                                    store.run_aggregate_search(kw.clone());
                                                })
                                            }),
                                        ))
                                }))
                                .child((!hot_filtered.is_empty()).then(|| {
                                    view()
                                        .gap(px(12.0))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::Sparkles),
                                                    18.0,
                                                    IconColors::primary(is_dark),
                                                ))
                                                .child(
                                                    text("热门推荐")
                                                        .text_size(px(18.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        )
                                        .child(view().flex_row().flex_wrap().gap_2().children(
                                            hot_filtered.into_iter().enumerate().map(
                                                move |(i, kw)| {
                                                    let tid = format!("desktop-search-hot-{i}");
                                                    keyword_chip(&tid, kw, move || {
                                                        store.run_aggregate_search(kw.to_string());
                                                    })
                                                },
                                            ),
                                        ))
                                }))
                                .into_element();
                        }

                        let filter = store.search_site_filter.get();
                        let reduce_tx = store.reduce_transparency.get();
                        let sites = store.sites.get();
                        let filtered_items: Vec<_> = items
                            .into_iter()
                            .filter(|i| filter.as_deref().is_none_or(|f| i.site_key == f))
                            .collect();

                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(gap_x))
                            .children(filtered_items.into_iter().map(move |vod| {
                                let tid = format!("search-card-{}-{}", vod.site_key, vod.vod_id);
                                media_poster_card_with_menu(
                                    store,
                                    vod,
                                    &sites,
                                    tid,
                                    card_w,
                                    Radius::CARD,
                                    true,
                                    reduce_tx,
                                    true,
                                    move |site_key, vod_id| {
                                        store.open_detail(site_key, vod_id);
                                    },
                                )
                            }))
                            .into_element()
                    }))
                    .into_element()
            })),
    )
}

fn keyword_chip<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    label: L,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .test_id(tid)
        .h(px(32.0))
        .px_3()
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(px(Radius::PILL))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| {
            s.bg(move || theme().accent)
                .border_color(move || theme().primary.opacity(0.45))
        })
        .on_press(on_press)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || theme().foreground),
        )
}

fn filter_chip<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    label: L,
    selected: bool,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .h(px(32.0))
        .max_w(px(200.0))
        .px_3()
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(px(Radius::PILL))
        .bg(move || {
            if selected {
                theme().primary
            } else {
                theme().card
            }
        })
        .border_1()
        .border_color(move || {
            if selected {
                theme().primary
            } else {
                theme().border
            }
        })
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_press(on_press)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || {
                    if selected {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}
