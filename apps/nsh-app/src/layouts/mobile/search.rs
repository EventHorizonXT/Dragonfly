//! Mobile Aggregate Search view (spec §3.2):
//! Chrome search bar (`R=20`, `h=56`), always-mounted status row, recent & hot chips,
//! site filter pills, and 2-col `media_poster_card` grid with friendly Chinese site badges.

use std::collections::BTreeSet;

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{friendly_site, media_poster_card};
use crate::design::{GlassConfig, GlassKind, Radius, apply_liquid_glass};
use crate::state::AppStore;

const HOT_KEYWORDS: [&str; 4] = ["三体", "流浪地球2", "沙丘2", "繁花"];

pub fn mobile_search_view(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);

    scroll()
        .flex_1()
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            if w > 120.0 {
                win_w.set(w);
            }
        })
        .child(dynamic(move || {
            let top_inset = safe_area().top.0;
            let bottom_inset = safe_area().bottom.0;
            let w = win_w.get().max(280.0);
            let is_dark = store.appearance_mode.with(|m| m != "light");
            let u = (w - 32.0).max(240.0);
            let gap = 12.0;
            let card_w = ((u - gap) / 2.0).floor();
            let cfg = GlassConfig::from_store(store);

            let bar = view()
                .h(px(56.0))
                .px(px(6.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .rounded(px(Radius::DOCK))
                .child(view().pl_2().child(app_icon(
                    AppIcon::Shared(TvIcon::Search),
                    18.0,
                    IconColors::muted(is_dark),
                )))
                .child(
                    input()
                        .test_id("mobile-input-search")
                        .flex_1()
                        .min_w(px(0.0))
                        .value(store.search_input_draft)
                        .on_change(move |v: &str| store.search_input_draft.set(v.to_string()))
                        .on_submit(move |v: &str| store.run_aggregate_search(v.to_string()))
                        .placeholder("输入片名并发起全源搜索...")
                        .px_2()
                        .py_2()
                        .text_sm()
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .test_id("mobile-btn-search")
                        .h(px(44.0))
                        .px_4()
                        .flex_shrink_0()
                        .rounded(px(14.0))
                        .bg(move || {
                            if is_dark {
                                theme().primary
                            } else {
                                theme().accent_foreground
                            }
                        })
                        .items_center()
                        .justify_center()
                        .on_press(move || {
                            store.run_aggregate_search(store.search_input_draft.get_untracked());
                        })
                        .child(
                            text("搜索")
                                .text_sm()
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

            view()
                .px(px(16.0))
                .pt(px(top_inset + 8.0))
                .pb(px(bottom_inset + 12.0 + 64.0 + 20.0))
                .gap(px(14.0))
                .child(
                    text("聚合搜索")
                        .text_size(px(26.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(apply_liquid_glass(bar, GlassKind::Chrome, cfg))
                .child(
                    text(move || {
                        let q = store.search_query.get();
                        let s = store.search_status.get();
                        if q.is_empty() {
                            s
                        } else {
                            format!("「{q}」· {s}")
                        }
                    })
                    .test_id("search-status-label")
                    .text_xs()
                    .tabular_nums()
                    .text_color(move || theme().muted_foreground),
                )
                // Site filter strip when >= 2 sites returned
                .child(dynamic(move || {
                    let items = store.search_results.get();
                    let unique: Vec<String> = items
                        .iter()
                        .map(|i| i.site_key.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    if unique.len() < 2 {
                        return None;
                    }
                    let active = store.search_site_filter.get();
                    let sites = store.sites.get();
                    Some(
                        scroll().horizontal().child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(filter_pill("全部", active.is_none(), move || {
                                    store.search_site_filter.set(None);
                                }))
                                .children(unique.into_iter().map(move |key| {
                                    let selected = active.as_deref() == Some(key.as_str());
                                    let label = friendly_site(&sites, &key);
                                    filter_pill(label, selected, move || {
                                        store.search_site_filter.set(Some(key.clone()));
                                    })
                                })),
                        ),
                    )
                }))
                .child(dynamic(move || {
                    let items = store.search_results.get();
                    if items.is_empty() {
                        if store.searching.get() {
                            return view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(gap))
                                .children((0..4).map(|_| {
                                    view()
                                        .w(px(card_w))
                                        .gap(px(8.0))
                                        .animate_pulse()
                                        .child(
                                            view()
                                                .w(px(card_w))
                                                .h(px((card_w * 1.5).round()))
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || theme().muted),
                                        )
                                        .child(
                                            view()
                                                .h(px(14.0))
                                                .w(px(card_w * 0.7))
                                                .rounded(px(4.0))
                                                .bg(move || theme().muted),
                                        )
                                }))
                                .into_element();
                        }

                        let recent = store.app_recent_searches.get();
                        let hot_filtered: Vec<&'static str> = HOT_KEYWORDS
                            .into_iter()
                            .filter(|k| !recent.iter().any(|r| r == k))
                            .collect();

                        return view()
                            .gap(px(20.0))
                            .child((!recent.is_empty()).then(|| {
                                view()
                                    .gap(px(10.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                text("最近搜索")
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                button()
                                                    .test_id("mobile-search-clear-recent")
                                                    .on_press(move || {
                                                        store.clear_app_recent_searches();
                                                    })
                                                    .child(text("清空").text_xs().text_color(
                                                        move || theme().muted_foreground,
                                                    )),
                                            ),
                                    )
                                    .child(view().flex_row().flex_wrap().gap_2().children(
                                        recent.into_iter().enumerate().map(move |(i, kw)| {
                                            keyword_pill(
                                                &format!("mobile-search-recent-{i}"),
                                                kw.clone(),
                                                move || store.run_aggregate_search(kw.clone()),
                                            )
                                        }),
                                    ))
                            }))
                            .child((!hot_filtered.is_empty()).then(|| {
                                view()
                                    .gap(px(10.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Sparkles),
                                                16.0,
                                                IconColors::primary(is_dark),
                                            ))
                                            .child(
                                                text("热门推荐")
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            ),
                                    )
                                    .child(view().flex_row().flex_wrap().gap_2().children(
                                        hot_filtered.into_iter().enumerate().map(move |(i, kw)| {
                                            keyword_pill(
                                                &format!("mobile-search-hot-{i}"),
                                                kw,
                                                move || store.run_aggregate_search(kw.to_string()),
                                            )
                                        }),
                                    ))
                            }))
                            .into_element();
                    }

                    let filter = store.search_site_filter.get();
                    let reduce_tx = store.reduce_transparency.get();
                    let sites = store.sites.get();
                    let filtered: Vec<_> = items
                        .into_iter()
                        .filter(|i| filter.as_deref().is_none_or(|f| i.site_key == f))
                        .collect();

                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(gap))
                        .children(filtered.into_iter().map(move |vod| {
                            let tid = format!("mobile-search-card-{}-{}", vod.site_key, vod.vod_id);
                            media_poster_card(
                                vod,
                                &sites,
                                tid,
                                card_w,
                                Radius::CONTROL,
                                true,
                                reduce_tx,
                                true,
                                move |sk, vid| store.open_detail(sk, vid),
                            )
                        }))
                        .into_element()
                }))
        }))
}

fn keyword_pill<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    label: L,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .test_id(tid)
        .min_h(px(36.0))
        .px_3()
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(px(Radius::PILL))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .items_center()
        .justify_center()
        .on_press(on_press)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || theme().foreground),
        )
}

fn filter_pill<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    label: L,
    selected: bool,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .h(px(32.0))
        .max_w(px(180.0))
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
