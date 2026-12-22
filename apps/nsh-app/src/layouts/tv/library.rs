//! Flat 10-foot TV Watch History & Favorites views.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::design::{EmptySize, Spacing, apply_flat_tv_surface, empty_state};
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvZone};

pub fn tv_history_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XL))
            .child(
                text("观看历史")
                    .text_size(px(28.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
            )
            .child(dynamic(move || {
                let items = store.history_items.get();
                if items.is_empty() {
                    return empty_state(
                        EmptySize::Page,
                        "史",
                        "还没有观看记录",
                        Some("播放影片后自动保存线路与续播进度。"),
                        None,
                        None,
                    )
                    .into_element();
                }
                let in_list = focus.zone.get() == TvZone::LibraryList;
                let f_idx = focus.library_idx.get();
                view()
                    .gap(px(Spacing::MD))
                    .children(items.into_iter().enumerate().map(move |(idx, item)| {
                        let focused = in_list && f_idx == idx;
                        let sk = item.site_key.clone();
                        let vid = item.vod_id.clone();
                        let row = view()
                            .test_id(&format!("tv-history-{idx}"))
                            .p_5()
                            .gap_1()
                            .on_press(move || {
                                focus.library_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailEpisodes);
                            })
                            .child(
                                text(item.title)
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(format!(
                                    "{} · {} · {}",
                                    item.play_flag,
                                    item.episode_name,
                                    format_duration_ms(item.position_ms.max(0) as u64)
                                ))
                                .text_sm()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            );
                        apply_flat_tv_surface(row, focused)
                    }))
                    .into_element()
            })),
    )
}

pub fn tv_favorites_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XL))
            .child(
                text("我的收藏")
                    .text_size(px(28.0))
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
                        Some("在详情页点击收藏按钮后会呈现在这里。"),
                        None,
                        None,
                    )
                    .into_element();
                }
                let in_list = focus.zone.get() == TvZone::LibraryList;
                let f_idx = focus.library_idx.get();
                view()
                    .gap(px(Spacing::MD))
                    .children(items.into_iter().enumerate().map(move |(idx, item)| {
                        let focused = in_list && f_idx == idx;
                        let sk = item.site_key.clone();
                        let vid = item.vod_id.clone();
                        let row = view()
                            .test_id(&format!("tv-favorite-{idx}"))
                            .p_5()
                            .gap_1()
                            .on_press(move || {
                                focus.library_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailEpisodes);
                            })
                            .child(
                                text(item.title)
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(item.remarks.unwrap_or_default())
                                    .text_sm()
                                    .text_color(move || theme().muted_foreground),
                            );
                        apply_flat_tv_surface(row, focused)
                    }))
                    .into_element()
            })),
    )
}
