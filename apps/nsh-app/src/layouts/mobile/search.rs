//! Mobile Liquid Glass aggregate search view with 2-column results grid.

use nsh_base::{input, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, empty_state, skeleton_poster_grid, status_badge,
};
use crate::state::AppStore;

pub fn mobile_search_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px_4()
            .pt_4()
            .pb(px(88.0))
            .gap_4()
            .child(
                text("聚合搜索")
                    .text_size(px(26.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(dynamic(move || {
                let cfg = GlassConfig::from_store(store);
                let bar = view()
                    .p_2()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .rounded(px(Radius::CARD))
                    .child(
                        input()
                            .test_id("mobile-input-search")
                            .flex_1()
                            .value(store.search_query)
                            .on_change(move |v: &str| store.search_query.set(v.to_string()))
                            .on_submit(move |v: &str| store.run_aggregate_search(v.to_string()))
                            .placeholder("输入片名并发起全源搜索...")
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(app_button(
                        "mobile-btn-search",
                        ButtonVariant::Primary,
                        "搜索",
                        move || store.run_aggregate_search(store.search_query.get_untracked()),
                    ));
                apply_liquid_glass(bar, GlassKind::Chrome, cfg)
            }))
            .child(
                text(move || store.search_status.get())
                    .text_xs()
                    .tabular_nums()
                    .text_color(move || theme().muted_foreground),
            )
            .child(dynamic(move || {
                let items = store.search_results.get();
                if items.is_empty() {
                    if store.searching.get() {
                        return skeleton_poster_grid(4).into_element();
                    }
                    return empty_state(
                        EmptySize::Page,
                        "搜",
                        "暂无搜索结果",
                        Some("在上方输入框输入片名后点击搜索。"),
                        None,
                        None,
                    )
                    .into_element();
                }
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_3()
                    .children(items.into_iter().map(move |vod| {
                        let sk = vod.site_key.clone();
                        let vid = vod.vod_id.clone();
                        let tid = format!("mobile-search-card-{}-{}", vod.site_key, vod.vod_id);
                        view()
                            .test_id(&tid)
                            .w(px(172.0))
                            .p_3()
                            .gap_2()
                            .rounded(px(Radius::CARD))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                            .child(status_badge(StatusBadgeKind::Source(vod.site_key)))
                            .child(
                                text(vod.title)
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(2)
                                    .text_color(move || theme().card_foreground),
                            )
                            .child(
                                text(vod.remarks)
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                    }))
                    .into_element()
            })),
    )
}
