//! Flat zero-blur TV Search view with 4-column D-Pad focus grid.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::design::{EmptySize, Radius, Spacing, apply_flat_tv_surface, empty_state};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_search_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XL))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(Spacing::MD))
                    .child(
                        input()
                            .test_id("tv-input-search")
                            .flex_1()
                            .value(store.search_query)
                            .on_change(move |v: &str| store.search_query.set(v.to_string()))
                            .on_submit(move |v: &str| store.run_aggregate_search(v.to_string()))
                            .placeholder("输入关键词发起多源聚合搜索...")
                            .px_4()
                            .py_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .text_base()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        button()
                            .test_id("tv-btn-search")
                            .px_6()
                            .py_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().primary)
                            .on_press(move || {
                                store.run_aggregate_search(store.search_query.get_untracked())
                            })
                            .child(
                                text("聚合搜索")
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    ),
            )
            .child(dynamic(move || {
                let items = store.search_results.get();
                if items.is_empty() {
                    return empty_state(
                        EmptySize::Page,
                        "搜",
                        "TV 聚合搜索",
                        Some("输入片名并发起多站点并发搜索，使用方向键选取结果。"),
                        None,
                        None,
                    )
                    .into_element();
                }
                let in_search = focus.zone.get() == TvZone::SearchGrid;
                let f_idx = focus.search_idx.get();
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(Spacing::XL))
                    .children(items.into_iter().enumerate().map(move |(idx, vod)| {
                        let focused = in_search && f_idx == idx;
                        let sk = vod.site_key.clone();
                        let vid = vod.vod_id.clone();
                        let tid = format!("tv-search-card-{idx}");
                        let card = view()
                            .test_id(&tid)
                            .w(px(270.0))
                            .p(px(Spacing::LG))
                            .gap(px(Spacing::SM))
                            .on_press(move || {
                                focus.search_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailEpisodes);
                            })
                            .child(
                                text(vod.site_key)
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary),
                            )
                            .child(
                                text(vod.title)
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(vod.remarks)
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            );
                        apply_flat_tv_surface(card, focused)
                    }))
                    .into_element()
            })),
    )
}
