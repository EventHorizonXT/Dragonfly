//! FongMi TV History & Favorites 4-column Leanback Grid Screens.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvZone, tv_focus_ref};
use super::poster::cinema_poster_art_svg;
use super::top_rail::tv_subpage_header;

pub fn tv_history_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let clear_focused = move || focus.is(TvZone::LibraryHeader, 1);
    let clear_ref = tv_focus_ref(clear_focused);

    scroll().flex_1().child(
        view()
            .test_id("tv-history-root")
            .px(px(36.0))
            .py(px(28.0))
            .gap(px(24.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(tv_subpage_header(
                        store,
                        focus,
                        TvIcon::History,
                        "#34D399",
                        "观看历史",
                        TvZone::LibraryHeader,
                        0,
                    ))
                    .child(
                        view()
                            .test_id("tv-btn-clear-history")
                            .element_ref(&clear_ref)
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(16.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .cursor_pointer()
                            .bg(move || {
                                if clear_focused() {
                                    AdaptiveColor::rgb(0xef4444, 0xef4444)
                                } else {
                                    AdaptiveColor::rgb(0x171d2b, 0x171d2b)
                                }
                            })
                            .border_2()
                            .border_color(move || {
                                if clear_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::rgb(0x273147, 0x273147)
                                }
                            })
                            .on_press(move || store.clear_history())
                            .child(tv_icon(TvIcon::Trash, 16.0, "#F8FAFC"))
                            .child(
                                text("清空历史")
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xf8fafc)),
                            ),
                    ),
            )
            .child(dynamic(move || {
                let items = store.history_items.get();
                if items.is_empty() {
                    return view()
                        .py(px(80.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(tv_icon(TvIcon::History, 42.0, "#334155"))
                        .child(
                            text("暂无观看记录，播放任意影片后将自动记录续播进度")
                                .text_size(px(16.0))
                                .text_color(rgb(0x64748b)),
                        )
                        .into_element();
                }

                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    .children(items.into_iter().enumerate().map(move |(idx, item)| {
                        let is_focused = move || focus.is(TvZone::LibraryGrid, idx);
                        let card_ref = tv_focus_ref(is_focused);
                        let sk = item.site_key.clone();
                        let vid = item.vod_id.clone();
                        let art = cinema_poster_art_svg(&item.title, 282, 160);
                        let real_cover = item
                            .poster
                            .as_deref()
                            .filter(|u| crate::components::media_art::is_fetchable_cover(u))
                            .map(crate::components::media_art::resolve_cover_url);
                        let progress_ratio = if item.duration_ms > 0 {
                            (item.position_ms.max(0) as f32 / item.duration_ms as f32)
                                .clamp(0.05, 1.0)
                        } else {
                            0.12
                        };
                        let meta = format!(
                            "{} · {} ({})",
                            item.play_flag,
                            item.episode_name,
                            format_duration_ms(item.position_ms.max(0) as u64)
                        );

                        view()
                            .test_id(&format!("tv-history-{}", item.vod_id))
                            .element_ref(&card_ref)
                            .w(px(282.0))
                            .rounded(px(14.0))
                            .border_curve(BorderCurve::Continuous)
                            .overflow_hidden()
                            .cursor_pointer()
                            .bg(rgb(0x141824))
                            .border_2()
                            .border_color(move || {
                                if is_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::rgb(0x232a3c, 0x232a3c)
                                }
                            })
                            .outline(px(2.5))
                            .outline_color(move || {
                                if is_focused() {
                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .outline_offset(px(2.0))
                            .on_press(move || {
                                focus.library_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailPreview);
                            })
                            .child(
                                view()
                                    .relative()
                                    .w(px(282.0))
                                    .h(px(156.0))
                                    .child(
                                        svg(ImageSrc::svg_markup(&art))
                                            .absolute()
                                            .inset_0()
                                            .w(px(282.0))
                                            .h(px(156.0)),
                                    )
                                    .child(real_cover.map(|cover_url| {
                                        image(cover_url)
                                            .absolute()
                                            .inset_0()
                                            .w(px(282.0))
                                            .h(px(156.0))
                                            .object_fit(ResizeMode::Cover)
                                    }))
                                    .child(
                                        view()
                                            .absolute()
                                            .bottom_0()
                                            .left_0()
                                            .right_0()
                                            .h(px(5.0))
                                            .bg(rgba(0x00000088))
                                            .child(
                                                view()
                                                    .h_full()
                                                    .w(relative(progress_ratio))
                                                    .bg(rgb(0x4a9eff)),
                                            ),
                                    ),
                            )
                            .child(
                                view()
                                    .p(px(14.0))
                                    .gap(px(4.0))
                                    .child(
                                        text(item.title)
                                            .text_size(px(16.0))
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0xffffff)),
                                    )
                                    .child(
                                        text(meta)
                                            .text_xs()
                                            .tabular_nums()
                                            .number_of_lines(1)
                                            .text_color(rgb(0x94a3b8)),
                                    ),
                            )
                    }))
                    .into_element()
            })),
    )
}

pub fn tv_favorites_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .test_id("tv-favorites-root")
            .px(px(36.0))
            .py(px(28.0))
            .gap(px(24.0))
            .child(tv_subpage_header(
                store,
                focus,
                TvIcon::FavoriteFilled,
                "#FB7185",
                "我的收藏",
                TvZone::LibraryHeader,
                0,
            ))
            .child(dynamic(move || {
                let items = store.favorite_items.get();
                if items.is_empty() {
                    return view()
                        .py(px(80.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(tv_icon(TvIcon::Favorite, 42.0, "#334155"))
                        .child(
                            text("收藏夹为空，在影片详情页点击「收藏」即可追剧")
                                .text_size(px(16.0))
                                .text_color(rgb(0x64748b)),
                        )
                        .into_element();
                }

                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    .children(items.into_iter().enumerate().map(move |(idx, item)| {
                        let is_focused = move || focus.is(TvZone::LibraryGrid, idx);
                        let card_ref = tv_focus_ref(is_focused);
                        let sk = item.site_key.clone();
                        let vid = item.vod_id.clone();
                        let art = cinema_poster_art_svg(&item.title, 282, 160);
                        let real_cover = item
                            .poster
                            .as_deref()
                            .filter(|u| crate::components::media_art::is_fetchable_cover(u))
                            .map(crate::components::media_art::resolve_cover_url);
                        let remarks = item.remarks.unwrap_or_else(|| "已收藏".to_string());

                        view()
                            .test_id(&format!("tv-favorite-{}", item.vod_id))
                            .element_ref(&card_ref)
                            .w(px(282.0))
                            .rounded(px(14.0))
                            .border_curve(BorderCurve::Continuous)
                            .overflow_hidden()
                            .cursor_pointer()
                            .bg(rgb(0x141824))
                            .border_2()
                            .border_color(move || {
                                if is_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::rgb(0x232a3c, 0x232a3c)
                                }
                            })
                            .outline(px(2.5))
                            .outline_color(move || {
                                if is_focused() {
                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .outline_offset(px(2.0))
                            .on_press(move || {
                                focus.library_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailPreview);
                            })
                            .child(
                                view()
                                    .relative()
                                    .w(px(282.0))
                                    .h(px(156.0))
                                    .child(
                                        svg(ImageSrc::svg_markup(&art))
                                            .absolute()
                                            .inset_0()
                                            .w(px(282.0))
                                            .h(px(156.0)),
                                    )
                                    .child(real_cover.map(|cover_url| {
                                        image(cover_url)
                                            .absolute()
                                            .inset_0()
                                            .w(px(282.0))
                                            .h(px(156.0))
                                            .object_fit(ResizeMode::Cover)
                                    })),
                            )
                            .child(
                                view()
                                    .p(px(14.0))
                                    .gap(px(4.0))
                                    .child(
                                        text(item.title)
                                            .text_size(px(16.0))
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0xffffff)),
                                    )
                                    .child(
                                        text(format!("{} · {remarks}", item.site_key))
                                            .text_xs()
                                            .number_of_lines(1)
                                            .text_color(rgb(0xfb7185)),
                                    ),
                            )
                    }))
                    .into_element()
            })),
    )
}
