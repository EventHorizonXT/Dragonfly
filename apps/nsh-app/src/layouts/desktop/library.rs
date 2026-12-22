//! Desktop Watch History & Favorites library screens with visual resume bars,
//! tabular timestamps, and unified EmptyState (Kubai 022).

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, Motion, Radius, StatusBadgeKind, app_button, empty_state,
    status_badge,
};
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn history_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("观看历史与续播记录")
                            .text_size(px(20.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(app_button(
                        "btn-clear-history",
                        ButtonVariant::Secondary,
                        "清空历史",
                        move || store.clear_history(),
                    )),
            )
            .child(dynamic(move || {
                let items = store.history_items.get();
                if items.is_empty() {
                    return empty_state(
                        EmptySize::Page,
                        "史",
                        "还没有观看记录",
                        Some("播放影片后，系统会自动记录播放线路、集数与续播进度。"),
                        Some((
                            "btn-history-go-discover",
                            "去发现片库",
                            Box::new(move || store.navigate_root(Route::Discover)),
                        )),
                        None,
                    )
                    .into_element();
                }
                view()
                    .gap_3()
                    .children(items.into_iter().map(move |item| {
                        let site_key = item.site_key.clone();
                        let vod_id = item.vod_id.clone();
                        let tid = format!("history-item-{}", item.vod_id);
                        let pos_ms = item.position_ms.max(0) as u64;
                        let dur_ms = item.duration_ms.max(0) as u64;
                        let ratio = if dur_ms > 0 {
                            (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let progress = format!(
                            "{} · {} · 进度 {} / {}",
                            item.play_flag,
                            item.episode_name,
                            format_duration_ms(pos_ms),
                            format_duration_ms(dur_ms)
                        );
                        view()
                            .test_id(&tid)
                            .p_4()
                            .gap_2()
                            .rounded(px(Radius::CARD))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .cursor_pointer()
                            .transition_colors()
                            .duration(Motion::DUR_FAST)
                            .ease_bezier(
                                Motion::EASE_OUT_STRONG.0,
                                Motion::EASE_OUT_STRONG.1,
                                Motion::EASE_OUT_STRONG.2,
                                Motion::EASE_OUT_STRONG.3,
                            )
                            .hover(|s| s.border_color(move || theme().primary))
                            .on_press(move || store.open_detail(site_key.clone(), vod_id.clone()))
                            .child(
                                view()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text(item.title)
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().card_foreground),
                                    )
                                    .child(status_badge(StatusBadgeKind::Quality(format!(
                                        "{:.0}%",
                                        ratio * 100.0
                                    )))),
                            )
                            .child(
                                text(progress)
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(move || theme().muted)
                                    .overflow_hidden()
                                    .child(
                                        view()
                                            .h_full()
                                            .w(relative(ratio))
                                            .rounded(px(Radius::PILL))
                                            .bg(move || theme().primary),
                                    ),
                            )
                    }))
                    .into_element()
            })),
    )
}

pub fn favorites_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(
                text("我的收藏")
                    .text_size(px(20.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(dynamic(move || {
                let items = store.favorite_items.get();
                if items.is_empty() {
                    return empty_state(
                        EmptySize::Page,
                        "藏",
                        "还没有收藏影片",
                        Some("在影片详情页点击“加入收藏”，喜爱的片源会集中呈现在这里。"),
                        Some((
                            "btn-favorites-go-discover",
                            "去发现片库",
                            Box::new(move || store.navigate_root(Route::Discover)),
                        )),
                        None,
                    )
                    .into_element();
                }
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_4()
                    .children(items.into_iter().map(move |item| {
                        let site_key = item.site_key.clone();
                        let vod_id = item.vod_id.clone();
                        let tid = format!("favorite-item-{}", item.vod_id);
                        let initial = item.title.chars().next().unwrap_or('影').to_string();
                        view()
                            .test_id(&tid)
                            .w(px(240.0))
                            .p_4()
                            .gap_3()
                            .flex_row()
                            .items_center()
                            .rounded(px(Radius::CARD))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .cursor_pointer()
                            .transition_colors()
                            .duration(Motion::DUR_FAST)
                            .ease_bezier(
                                Motion::EASE_OUT_STRONG.0,
                                Motion::EASE_OUT_STRONG.1,
                                Motion::EASE_OUT_STRONG.2,
                                Motion::EASE_OUT_STRONG.3,
                            )
                            .hover(|s| s.border_color(move || theme().primary))
                            .on_press(move || store.open_detail(site_key.clone(), vod_id.clone()))
                            .child(
                                view()
                                    .w(px(48.0))
                                    .h(px(64.0))
                                    .rounded(px(Radius::BADGE))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().accent)
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(
                                        text(initial)
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().primary),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        text(item.title)
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(2)
                                            .text_color(move || theme().card_foreground),
                                    )
                                    .child(
                                        text(item.remarks.unwrap_or_default())
                                            .text_xs()
                                            .number_of_lines(1)
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                    }))
                    .into_element()
            })),
    )
}
