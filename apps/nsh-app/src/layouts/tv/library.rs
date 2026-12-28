//! FongMi TV History & Favorites Leanback Grid Screens.
//!
//! - HIG-01: Clear History opens focus-trapped confirmation dialog with Cancel focused by default.
//! - HIG-12: Measures visible column count via `.on_layout` into `store.tv_grid_cols_library`.
//! - HIG-15: Applies 5% overscan-safe padding (`tv_safe_insets`).
//! - HIG-28: Focused Clear button `#c81e2b` (>=5.7:1 vs white) and empty copy `#98a4bc` (>=7:1).
//! - HIG-30: Distinguishes Loading / Error (preserving items + Retry) / Empty cleanly.
//! - HIG-31: Appends a focusable "加载更多" card when additional pages exist.
//! - HIG-90: Displays human-friendly site name via `friendly_site`.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvLibraryHeaderAction, TvZone, compute_grid_cols, tv_focus_ref};
use super::poster::cinema_poster_art_svg;
use super::top_rail::tv_subpage_header;
use super::tv_safe_insets;

pub fn tv_history_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let (pad_x, pad_y) = tv_safe_insets(store);

    scroll().flex_1().child(
        view()
            .test_id("tv-history-root")
            .px(px(pad_x))
            .py(px(pad_y))
            .gap(px(22.0))
            .child(dynamic(move || {
                let err = store.history_load_error.get();
                let unsaved_count = store.pending_unsaved_histories.with(Vec::len);
                let has_items = !store.history_items.with(Vec::is_empty);
                // R9-HIG-08: Stack header title & action bar cleanly on narrow viewports (e.g. 400×280)
                // so Retry Save, Retry Load, and Clear History never clip or collide with focus rings!
                let is_narrow = store.desktop_window_width.get().max(1.0) < 720.0;
                let btn_px = if is_narrow { 10.0 } else { 16.0 };
                let btn_py = if is_narrow { 8.0 } else { 10.0 };
                let btn_gap = if is_narrow { 5.0 } else { 8.0 };
                let btn_icon = if is_narrow { 14.0 } else { 16.0 };
                let btn_font = if is_narrow { 13.0 } else { 15.0 };

                // R2-HIG-15 + R8-HIG-06: Key focus strictly by stable TvLibraryHeaderAction identity
                let retry_save_focused =
                    move || focus.is_library_header_action(TvLibraryHeaderAction::RetrySaveUnsaved);
                let retry_save_ref = tv_focus_ref(retry_save_focused);
                let retry_focused =
                    move || focus.is_library_header_action(TvLibraryHeaderAction::Retry);
                let retry_ref = tv_focus_ref(retry_focused);
                let clear_focused =
                    move || focus.is_library_header_action(TvLibraryHeaderAction::ClearHistory);
                let clear_ref = tv_focus_ref(clear_focused);

                let actions_row = view()
                    .test_id("tv-history-header-actions")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(if is_narrow { 8.0 } else { 12.0 }))
                    .child((unsaved_count > 0).then(|| {
                        view()
                            .test_id("tv-library-retry-save")
                            .element_ref(&retry_save_ref)
                            .flex_row()
                            .items_center()
                            .gap(px(btn_gap))
                            .px(px(btn_px))
                            .py(px(btn_py))
                            .rounded(px(10.0))
                            .cursor_pointer()
                            .bg(rgb(0xf59e0b))
                            .border_2()
                            .border_color(move || {
                                if retry_save_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .on_press(move || store.retry_save_pending_history(None))
                            .child(tv_icon(TvIcon::Refresh, btn_icon, "#06111E"))
                            .child(
                                text("重试保存进度")
                                    .text_size(px(btn_font))
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(rgb(0x06111e)),
                            )
                    }))
                    .child(err.is_some().then(|| {
                        view()
                            .test_id("tv-library-retry")
                            .element_ref(&retry_ref)
                            .flex_row()
                            .items_center()
                            .gap(px(btn_gap))
                            .px(px(btn_px))
                            .py(px(btn_py))
                            .rounded(px(10.0))
                            .cursor_pointer()
                            .bg(rgb(0x4a9eff))
                            .border_2()
                            .border_color(move || {
                                if retry_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .on_press(move || store.refresh_library())
                            .child(tv_icon(TvIcon::Refresh, btn_icon, "#06111E"))
                            .child(
                                text("重试加载")
                                    .text_size(px(btn_font))
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(rgb(0x06111e)),
                            )
                    }))
                    .child(has_items.then(|| {
                        view()
                            .test_id("tv-btn-clear-history")
                            .element_ref(&clear_ref)
                            .flex_row()
                            .items_center()
                            .gap(px(btn_gap))
                            .px(px(btn_px))
                            .py(px(btn_py))
                            .rounded(px(10.0))
                            .cursor_pointer()
                            // HIG-28: #c81e2b against #ffffff >= 5.7:1 contrast
                            .bg(move || {
                                if clear_focused() {
                                    AdaptiveColor::rgb(0xc81e2b, 0xc81e2b)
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
                            // HIG-01: Always confirm before clearing history!
                            .on_press(move || focus.open_confirm_clear_history(store))
                            .child(tv_icon(TvIcon::Trash, btn_icon, "#FFFFFF"))
                            .child(
                                text("清空历史")
                                    .text_size(px(btn_font))
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(rgb(0xffffff)),
                            )
                    }));

                let sub_header = tv_subpage_header(
                    store,
                    focus,
                    TvIcon::History,
                    "#34D399",
                    "观看历史",
                    TvZone::LibraryHeader,
                    0,
                );
                if is_narrow {
                    view()
                        .test_id("tv-history-header")
                        .flex_col()
                        .items_start()
                        .gap(px(10.0))
                        .child(sub_header)
                        .child(actions_row)
                        .into_element()
                } else {
                    view()
                        .test_id("tv-history-header")
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(sub_header)
                        .child(actions_row)
                        .into_element()
                }
            }))
            // R8-HIG-06: Persistent TV banner when unsaved progress awaits retry (accessible via D-pad header action)
            .child(dynamic(move || {
                let unsaved = store.pending_unsaved_histories.get();
                let first = unsaved.first()?;
                let count = unsaved.len();
                Some(
                    view()
                        .test_id("tv-history-unsaved-banner")
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x231b0b))
                        .border_1()
                        .border_color(rgb(0xb45309))
                        .child(
                            text(format!(
                                "有 {count} 条观看进度暂未保存（如《{}》{}），可按上方「重试保存进度」",
                                first.record.title,
                                format_duration_ms(first.record.position_ms.max(0) as u64)
                            ))
                            .text_size(px(15.0))
                            .text_color(rgb(0xfde68a)),
                        ),
                )
            }))
            // HIG-30: Error banner preserves previously loaded items
            .child(dynamic(move || {
                let err = store.history_load_error.get()?;
                Some(
                    view()
                        .test_id("tv-history-error-banner")
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x261217))
                        .border_1()
                        .border_color(rgb(0x7f1d1d))
                        .child(
                            text(format!("加载观看历史失败：{err}（可按上方「重试加载」）"))
                                .text_size(px(15.0))
                                .text_color(rgb(0xfca5a5)),
                        ),
                )
            }))
            .child(dynamic(move || {
                let items = store.history_items.get();
                let has_more = store.history_has_more.get();
                let err = store.history_load_error.get();
                if items.is_empty() {
                    if err.is_some() {
                        return view().into_element();
                    }
                    // R2-HIG-08: Observe dedicated `history_loading` instead of unrelated global `loading`
                    let msg = if store.history_loading.get() {
                        "正在加载观看记录..."
                    } else {
                        "暂无观看记录，播放任意影片后将自动记录续播进度"
                    };
                    return view()
                        .py(px(80.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(tv_icon(TvIcon::History, 42.0, "#475569"))
                        .child(
                            text(msg)
                                .text_size(px(17.0))
                                // HIG-28: #98a4bc on #080a0f >= 7:1 contrast
                                .text_color(rgb(0x98a4bc)),
                        )
                        .into_element();
                }

                let more_idx = items.len();
                let more_focused = move || focus.is(TvZone::LibraryGrid, more_idx);
                let more_ref = tv_focus_ref(more_focused);

                view()
                    .test_id("tv-library-grid")
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    // HIG-12: Measure live columns for exact D-Pad Up/Down stepping
                    .on_layout(move |bounds: &Bounds<Points>| {
                        let cols = compute_grid_cols(bounds.size.width.0, 282.0, 20.0);
                        if store.tv_grid_cols_library.get_untracked() != cols {
                            store.tv_grid_cols_library.set(cols);
                        }
                    })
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
                                            .text_size(px(14.0))
                                            .tabular_nums()
                                            .number_of_lines(1)
                                            .text_color(rgb(0x98a4bc)),
                                    ),
                            )
                    }))
                    // HIG-31: Focusable pagination card
                    .child(has_more.then(|| {
                        view()
                            .test_id("tv-history-load-more")
                            .element_ref(&more_ref)
                            .w(px(282.0))
                            .h(px(220.0))
                            .rounded(px(14.0))
                            .border_curve(BorderCurve::Continuous)
                            .bg(rgb(0x141824))
                            .border_2()
                            .border_color(move || {
                                if more_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::rgb(0x232a3c, 0x232a3c)
                                }
                            })
                            .items_center()
                            .justify_center()
                            .gap(px(10.0))
                            .cursor_pointer()
                            .on_press(move || store.load_more_history())
                            .child(tv_icon(TvIcon::Refresh, 28.0, "#4A9EFF"))
                            .child(
                                text("加载更多历史")
                                    .text_size(px(17.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff)),
                            )
                    }))
                    .into_element()
            })),
    )
}

pub fn tv_favorites_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let (pad_x, pad_y) = tv_safe_insets(store);

    scroll().flex_1().child(
        view()
            .test_id("tv-favorites-root")
            .px(px(pad_x))
            .py(px(pad_y))
            .gap(px(22.0))
            .child(dynamic(move || {
                let err = store.favorites_load_error.get();
                let is_narrow = store.desktop_window_width.get().max(1.0) < 720.0;
                let retry_focused =
                    move || focus.is_library_header_action(TvLibraryHeaderAction::Retry);
                let retry_ref = tv_focus_ref(retry_focused);
                let sub_header = tv_subpage_header(
                    store,
                    focus,
                    TvIcon::FavoriteFilled,
                    "#FB7185",
                    "我的收藏",
                    TvZone::LibraryHeader,
                    0,
                );
                let retry_btn = err.is_some().then(|| {
                    view()
                        .test_id("tv-library-retry")
                        .element_ref(&retry_ref)
                        .flex_row()
                        .items_center()
                        .gap(px(if is_narrow { 5.0 } else { 8.0 }))
                        .px(px(if is_narrow { 10.0 } else { 16.0 }))
                        .py(px(if is_narrow { 8.0 } else { 10.0 }))
                        .rounded(px(10.0))
                        .cursor_pointer()
                        .bg(rgb(0x4a9eff))
                        .border_2()
                        .border_color(move || {
                            if retry_focused() {
                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .on_press(move || store.refresh_library())
                        .child(tv_icon(
                            TvIcon::Refresh,
                            if is_narrow { 14.0 } else { 16.0 },
                            "#06111E",
                        ))
                        .child(
                            text("重试加载")
                                .text_size(px(if is_narrow { 13.0 } else { 15.0 }))
                                .font_weight(FontWeight::BOLD)
                                .number_of_lines(1)
                                .text_color(rgb(0x06111e)),
                        )
                });
                if is_narrow {
                    view()
                        .flex_col()
                        .items_start()
                        .gap(px(10.0))
                        .child(sub_header)
                        .child(retry_btn)
                        .into_element()
                } else {
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(sub_header)
                        .child(retry_btn)
                        .into_element()
                }
            }))
            .child(dynamic(move || {
                let err = store.favorites_load_error.get()?;
                Some(
                    view()
                        .test_id("tv-favorites-error-banner")
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x261217))
                        .border_1()
                        .border_color(rgb(0x7f1d1d))
                        .child(
                            text(format!("加载收藏夹失败：{err}（可按上方「重试加载」）"))
                                .text_size(px(15.0))
                                .text_color(rgb(0xfca5a5)),
                        ),
                )
            }))
            .child(dynamic(move || {
                let items = store.favorite_items.get();
                let has_more = store.favorites_has_more.get();
                let err = store.favorites_load_error.get();
                if items.is_empty() {
                    if err.is_some() {
                        return view().into_element();
                    }
                    // R2-HIG-08: Observe dedicated `favorites_loading` instead of unrelated global `loading`
                    let msg = if store.favorites_loading.get() {
                        "正在加载收藏夹..."
                    } else {
                        "收藏夹为空，在影片详情页点击「收藏」即可追剧"
                    };
                    return view()
                        .py(px(80.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(tv_icon(TvIcon::Favorite, 42.0, "#475569"))
                        .child(text(msg).text_size(px(17.0)).text_color(rgb(0x98a4bc)))
                        .into_element();
                }

                let all_sites = store.sites.get();
                let more_idx = items.len();
                let more_focused = move || focus.is(TvZone::LibraryGrid, more_idx);
                let more_ref = tv_focus_ref(more_focused);

                view()
                    .test_id("tv-library-grid")
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    .on_layout(move |bounds: &Bounds<Points>| {
                        let cols = compute_grid_cols(bounds.size.width.0, 282.0, 20.0);
                        if store.tv_grid_cols_library.get_untracked() != cols {
                            store.tv_grid_cols_library.set(cols);
                        }
                    })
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
                        // HIG-90: Human-friendly site name instead of raw site_key
                        let site_label =
                            crate::components::media_art::friendly_site(&all_sites, &item.site_key);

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
                                        text(format!("{site_label} · {remarks}"))
                                            .text_size(px(14.0))
                                            .number_of_lines(1)
                                            .text_color(rgb(0xfb7185)),
                                    ),
                            )
                    }))
                    .child(has_more.then(|| {
                        view()
                            .test_id("tv-favorites-load-more")
                            .element_ref(&more_ref)
                            .w(px(282.0))
                            .h(px(220.0))
                            .rounded(px(14.0))
                            .border_curve(BorderCurve::Continuous)
                            .bg(rgb(0x141824))
                            .border_2()
                            .border_color(move || {
                                if more_focused() {
                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                } else {
                                    AdaptiveColor::rgb(0x232a3c, 0x232a3c)
                                }
                            })
                            .items_center()
                            .justify_center()
                            .gap(px(10.0))
                            .cursor_pointer()
                            .on_press(move || store.load_more_favorites())
                            .child(tv_icon(TvIcon::Refresh, 28.0, "#4A9EFF"))
                            .child(
                                text("加载更多收藏")
                                    .text_size(px(17.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff)),
                            )
                    }))
                    .into_element()
            })),
    )
}
