//! Desktop aggregate search results screen with tabular count badge,
//! skeleton poster cards while querying, and unified EmptyState (Kubai 017 + 022).

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::components::poster_card;
use crate::design::{EmptySize, Radius, empty_state, skeleton_poster_grid};
use crate::state::AppStore;

pub fn search_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(
                view()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                text(move || {
                                    let q = store.search_query.get();
                                    if q.is_empty() {
                                        "聚合搜索".to_string()
                                    } else {
                                        format!("聚合搜索：「{q}」")
                                    }
                                })
                                .text_size(px(20.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                            )
                            .child(dynamic(move || {
                                let count = store.search_results.with(Vec::len);
                                if count == 0 && !store.searching.get() {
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
                                            text(format!("{count} 条结果"))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .text_color(move || theme().accent_foreground),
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
            .child(dynamic(move || {
                let items = store.search_results.get();
                if items.is_empty() {
                    if store.searching.get() {
                        return skeleton_poster_grid(6).into_element();
                    }
                    let q = store.search_query.get();
                    let title = if q.is_empty() {
                        "输入片名并发起多源聚合搜索".to_string()
                    } else {
                        format!("未找到与「{q}」匹配的影片")
                    };
                    return empty_state(
                        EmptySize::Page,
                        "搜",
                        title,
                        Some("系统将并发请求全部已启用的站点，单站点超时会自动熔断。"),
                        None,
                        None,
                    )
                    .into_element();
                }
                let reduce_tx = store.reduce_transparency.get();
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_4()
                    .children(items.into_iter().map(move |vod| {
                        let tid = format!("search-card-{}-{}", vod.site_key, vod.vod_id);
                        poster_card(vod, tid, true, reduce_tx, move |site_key, vod_id| {
                            store.open_detail(site_key, vod_id);
                        })
                    }))
                    .into_element()
            })),
    )
}
