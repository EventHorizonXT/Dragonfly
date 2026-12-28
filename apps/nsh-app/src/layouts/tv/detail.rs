//! Authentic FongMi TV (蜂蜜TV) 10-foot Leanback Detail Screen.
//!
//! Layout:
//! - Upper-left: `440×248` 16:9 focusable preview video stage (`OK` enters fullscreen playback)
//! - Upper-right: Clean structured metadata (title, year/area/type, director, actors, stripped
//!   synopsis) + 4 vector-icon action buttons (`全屏播放 / 收藏 / 换源搜片 / 正序倒序`)
//! - Middle: Horizontal Play Sources row + 20-episode Range tabs (`1–20`, `21–40`, ...)
//! - Lower: 6-column 2D focusable Episode grid with automatic scroll-into-view

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::design::Motion;
use crate::state::AppStore;

use super::focus::{
    EPISODE_RANGE_SIZE, TvFocus, TvZone, active_play_flag, compute_grid_cols,
    episode_range_count, tv_focus_ref, visible_detail_episodes,
};
use super::poster::cinema_poster_art_svg;
use super::tv_safe_insets;

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

pub fn tv_detail_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    let (pad_x, pad_y) = tv_safe_insets(store);
    scroll().flex_1().child(
        view()
            .test_id("tv-detail-scroll")
            .px(px(pad_x))
            .pt(px(pad_y))
            .pb(px(pad_y.max(56.0)))
            .gap(px(24.0))
            .child(dynamic(move || {
                let Some(detail) = store.current_detail.get() else {
                    // HIG-09: Distinguish loading / error / empty with D-Pad focusable Retry & Back
                    let err = store.detail_load_error.get();
                    let is_loading = store.loading.get() && err.is_none();
                    let retry_focused = move || focus.is(TvZone::DetailError, 0);
                    let back_focused = move || focus.is(TvZone::DetailError, 1);
                    let r_retry = tv_focus_ref(retry_focused);
                    let r_back = tv_focus_ref(back_focused);

                    let heading = if is_loading {
                        "正在加载影片详情...".to_string()
                    } else if let Some(ref msg) = err {
                        format!("详情加载失败：{}", AppStore::humanize_error_message(msg))
                    } else {
                        "暂未获取到该影片详情".to_string()
                    };

                    return view()
                        .test_id("tv-detail-fallback")
                        .p(px(32.0))
                        .rounded(px(18.0))
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(if err.is_some() {
                            rgb(0x7f1d1d)
                        } else {
                            rgb(0x232b3e)
                        })
                        .gap(px(18.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(12.0))
                                .child(tv_icon(
                                    TvIcon::Refresh,
                                    24.0,
                                    if err.is_some() { "#FCA5A5" } else { "#4A9EFF" },
                                ))
                                .child(
                                    text(heading)
                                        .text_size(px(18.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if err.is_some() {
                                            rgb(0xfca5a5)
                                        } else {
                                            rgb(0xe2e8f0)
                                        }),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap(px(14.0))
                                .child(
                                    view()
                                        .test_id("tv-detail-retry")
                                        .element_ref(&r_retry)
                                        .px(px(22.0))
                                        .py(px(12.0))
                                        .rounded(px(12.0))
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
                                        .on_press(move || {
                                            if let crate::router::Route::Detail {
                                                site_key,
                                                vod_id,
                                            } = store.route.get_untracked()
                                            {
                                                store.open_detail(site_key, vod_id);
                                            }
                                        })
                                        .child(
                                            text(if is_loading { "重新加载" } else { "重试加载" })
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(0x06111e)),
                                        ),
                                )
                                .child(
                                    view()
                                        .test_id("tv-detail-error-back")
                                        .element_ref(&r_back)
                                        .px(px(22.0))
                                        .py(px(12.0))
                                        .rounded(px(12.0))
                                        .cursor_pointer()
                                        .bg(rgb(0x1b2234))
                                        .border_2()
                                        .border_color(move || {
                                            if back_focused() {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                            }
                                        })
                                        .on_press(move || focus.back(store))
                                        .child(
                                            text("返回上页")
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xf1f5f9)),
                                        ),
                                ),
                        )
                        .into_element();
                };

                let title_for_art = detail.summary.title.clone();
                let title_for_search = detail.summary.title.clone();
                let preview_art = cinema_poster_art_svg(&title_for_art, 440, 248);
                let preview_real_cover = crate::components::media_art::is_fetchable_cover(
                    &detail.summary.poster,
                )
                .then(|| crate::components::media_art::resolve_cover_url(&detail.summary.poster));
                let synopsis = strip_html_tags(detail.content.as_deref().unwrap_or(""));

                let meta_parts: Vec<String> = [
                    detail.summary.year.clone().unwrap_or_default(),
                    detail.area.clone().unwrap_or_default(),
                    detail.summary.remarks.clone(),
                ]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect();
                let meta_line = meta_parts.join("  ·  ");

                let director_text = detail
                    .director
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|d| format!("导演：{d}"))
                    .unwrap_or_default();
                let actor_text = detail
                    .actors
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|a| format!("主演：{a}"))
                    .unwrap_or_default();

                let preview_focused = move || focus.is_zone(TvZone::DetailPreview);
                let preview_ref = tv_focus_ref(preview_focused);
                let act0_ref = tv_focus_ref(move || focus.is(TvZone::DetailActions, 0));
                let act1_ref = tv_focus_ref(move || focus.is(TvZone::DetailActions, 1));
                let act2_ref = tv_focus_ref(move || focus.is(TvZone::DetailActions, 2));
                let act3_ref = tv_focus_ref(move || focus.is(TvZone::DetailActions, 3));

                let ease = Motion::EASE_OUT_STRONG;
                let dur = Motion::dur(Motion::DUR_FAST);
                let reduced = reduce_motion();

                let sources_list = detail.play_sources.clone();

                view()
                    .gap(px(24.0))
                    // Upper Split: 440x248 Preview Player + Right Metadata & 4 Icon Actions
                    .child(
                        view()
                            .flex_row()
                            .gap(px(28.0))
                            .items_start()
                            .child(
                                // FongMi 16:9 Focusable Preview Video Player Window
                                view()
                                    .test_id("tv-detail-preview")
                                    .element_ref(&preview_ref)
                                    .relative()
                                    .w(px(440.0))
                                    .h(px(248.0))
                                    .rounded(px(16.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .bg(rgb(0x090b10))
                                    .border_2()
                                    .border_color(move || {
                                        if preview_focused() {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x283146, 0x283146)
                                        }
                                    })
                                    .outline(px(2.5))
                                    .outline_color(move || {
                                        if preview_focused() {
                                            AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .outline_offset(px(3.0))
                                    .transition_transform()
                                    .duration(dur)
                                    .ease_bezier(ease.0, ease.1, ease.2, ease.3)
                                    .scale(move || {
                                        if preview_focused() && !reduced {
                                            1.03_f32
                                        } else {
                                            1.0_f32
                                        }
                                    })
                                    .on_press(move || {
                                        // HIG-05 + R10-HIG-12: Resolve clamped (flag, actual_idx, ep) together!
                                        if let Some((flag, actual_idx, ep)) =
                                            super::focus::resolve_tv_detail_primary_episode(store)
                                        {
                                            store.play_episode(flag, actual_idx, ep);
                                        }
                                    })
                                    .child(
                                        svg(ImageSrc::svg_markup(&preview_art))
                                            .absolute()
                                            .inset_0()
                                            .w(px(440.0))
                                            .h(px(248.0)),
                                    )
                                    .child(preview_real_cover.map(|cover_url| {
                                        image(cover_url)
                                            .absolute()
                                            .inset_0()
                                            .w(px(440.0))
                                            .h(px(248.0))
                                            .object_fit(ResizeMode::Cover)
                                    }))
                                    .child(
                                        view()
                                            .absolute()
                                            .inset_0()
                                            .bg(rgba(0x06080d8a))
                                            .p(px(14.0))
                                            .justify_between()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .justify_between()
                                                    .items_center()
                                                    .child(
                                                        view()
                                                            .px_2()
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .bg(rgba(0x0b0e14cc))
                                                            .child(
                                                                text(move || {
                                                                    let f = active_play_flag(store);
                                                                    if f.is_empty() {
                                                                        "预览窗口".to_string()
                                                                    } else {
                                                                        format!("线路 · {f}")
                                                                    }
                                                                })
                                                                .text_size(px(11.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(0x7cc0ff)),
                                                            ),
                                                    )
                                                    .child(
                                                        view()
                                                            .w(px(30.0))
                                                            .h(px(30.0))
                                                            .rounded(px(8.0))
                                                            .bg(rgba(0x0b0e14cc))
                                                            .items_center()
                                                            .justify_center()
                                                            .child(tv_icon(
                                                                TvIcon::Maximize,
                                                                16.0,
                                                                "#FFFFFF",
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                view().items_center().justify_center().child(
                                                    view()
                                                        .w(px(60.0))
                                                        .h(px(60.0))
                                                        .rounded(px(99.0))
                                                        .bg(rgba(0x4a9effeb))
                                                        .items_center()
                                                        .justify_center()
                                                        .child(tv_icon(
                                                            TvIcon::Play,
                                                            28.0,
                                                            "#06111E",
                                                        )),
                                                ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .justify_between()
                                                    .items_center()
                                                    .child(
                                                        text("按 OK 进入全屏播放")
                                                            .text_size(px(13.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0xf8fafc)),
                                                    )
                                                    .child(
                                                        text(detail.summary.remarks.clone())
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(rgb(0x7cc0ff)),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                // Right Metadata Panel
                                view()
                                    .flex_1()
                                    .gap(px(10.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(12.0))
                                            .child(
                                                text(detail.summary.title.clone())
                                                    .test_id("tv-detail-title")
                                                    .text_size(px(32.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(0xffffff)),
                                            )
                                            .child(
                                                view()
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(8.0))
                                                    .bg(rgb(0x1a2234))
                                                    .border_1()
                                                    .border_color(rgb(0x2a354d))
                                                    .child(
                                                        text(
                                                            store.sites.with(|list| {
                                                                crate::components::media_art::friendly_site(
                                                                    list,
                                                                    &detail.summary.site_key,
                                                                )
                                                            }),
                                                        )
                                                        .text_size(px(14.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0x98a4bc)),
                                                    ),
                                            ),
                                    )
                                    .child(if !meta_line.is_empty() {
                                        text(meta_line)
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0x7cc0ff))
                                            .into_element()
                                    } else {
                                        view().into_element()
                                    })
                                    .child(
                                        view()
                                            .gap(px(4.0))
                                            .child(if !director_text.is_empty() {
                                                text(director_text)
                                                    .text_size(px(14.0))
                                                    .number_of_lines(1)
                                                    .text_color(rgb(0xcbd5e1))
                                                    .into_element()
                                            } else {
                                                view().into_element()
                                            })
                                            .child(if !actor_text.is_empty() {
                                                text(actor_text)
                                                    .text_size(px(14.0))
                                                    .number_of_lines(1)
                                                    .text_color(rgb(0x94a3b8))
                                                    .into_element()
                                            } else {
                                                view().into_element()
                                            }),
                                    )
                                    .child(if !synopsis.is_empty() {
                                        text(synopsis)
                                            .text_size(px(14.0))
                                            .number_of_lines(3)
                                            .text_color(rgb(0x94a3b8))
                                            .into_element()
                                    } else {
                                        view().into_element()
                                    })
                                    .child(dynamic(move || {
                                        let hint = store.detail_resume_hint.get()?;
                                        Some(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(tv_icon(TvIcon::History, 15.0, "#34D399"))
                                                .child(
                                                    text(hint)
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0x34d399)),
                                                ),
                                        )
                                    }))
                                    // 4 FongMi Vector-Icon Action Buttons
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap(px(12.0))
                                            .pt(px(6.0))
                                            .child(detail_action_btn(
                                                "tv-detail-play",
                                                &act0_ref,
                                                true,
                                                move || focus.is(TvZone::DetailActions, 0),
                                                TvIcon::Play,
                                                "#0B0E14",
                                                "全屏播放",
                                                move || {
                                                    if let Some((flag, actual_idx, ep)) =
                                                        super::focus::resolve_tv_detail_primary_episode(store)
                                                    {
                                                        store.play_episode(flag, actual_idx, ep);
                                                    }
                                                },
                                            ))
                                            .child(
                                                view()
                                                    .test_id("tv-detail-fav")
                                                    .element_ref(&act1_ref)
                                                    .flex_row()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(8.0))
                                                    .px(px(18.0))
                                                    .py(px(11.0))
                                                    .overflow_hidden()
                                                    .rounded(px(10.0))
                                                    .cursor_pointer()
                                                    .bg(move || {
                                                        if focus.is(TvZone::DetailActions, 1) {
                                                            AdaptiveColor::rgb(0x263147, 0x263147)
                                                        } else {
                                                            AdaptiveColor::rgb(0x161c2a, 0x161c2a)
                                                        }
                                                    })
                                                    .border_2()
                                                    .border_color(move || {
                                                        if focus.is(TvZone::DetailActions, 1) {
                                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                        } else {
                                                            AdaptiveColor::rgb(0x283146, 0x283146)
                                                        }
                                                    })
                                                    .on_press(move || store.toggle_favorite())
                                                    .child(dynamic(move || {
                                                        if store.is_current_favorite.get() {
                                                            tv_icon(
                                                                TvIcon::FavoriteFilled,
                                                                18.0,
                                                                "#FB7185",
                                                            )
                                                            .into_element()
                                                        } else {
                                                            tv_icon(
                                                                TvIcon::Favorite,
                                                                18.0,
                                                                "#E2E8F0",
                                                            )
                                                            .into_element()
                                                        }
                                                    }))
                                                    .child(
                                                        text(move || {
                                                            if store.is_current_favorite.get() {
                                                                "已收藏"
                                                            } else {
                                                                "收藏"
                                                            }
                                                        })
                                                        .text_size(px(15.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .number_of_lines(1)
                                                        .text_color(rgb(0xf8fafc)),
                                                    ),
                                            )
                                            .child(detail_action_btn(
                                                "tv-detail-change-source",
                                                &act2_ref,
                                                false,
                                                move || focus.is(TvZone::DetailActions, 2),
                                                TvIcon::SwitchSource,
                                                "#38BDF8",
                                                "换源搜片",
                                                move || {
                                                    store.run_aggregate_search(
                                                        title_for_search.clone(),
                                                    );
                                                    focus.set_zone(store, TvZone::SearchResults);
                                                },
                                            ))
                                            .child(
                                                view()
                                                    .test_id("tv-detail-sort")
                                                    .element_ref(&act3_ref)
                                                    .flex_row()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(8.0))
                                                    .px(px(18.0))
                                                    .py(px(11.0))
                                                    .overflow_hidden()
                                                    .rounded(px(10.0))
                                                    .cursor_pointer()
                                                    .bg(move || {
                                                        if focus.is(TvZone::DetailActions, 3) {
                                                            AdaptiveColor::rgb(0x263147, 0x263147)
                                                        } else {
                                                            AdaptiveColor::rgb(0x161c2a, 0x161c2a)
                                                        }
                                                    })
                                                    .border_2()
                                                    .border_color(move || {
                                                        if focus.is(TvZone::DetailActions, 3) {
                                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                        } else {
                                                            AdaptiveColor::rgb(0x283146, 0x283146)
                                                        }
                                                    })
                                                    .on_press(move || {
                                                        store.toggle_episode_reverse();
                                                        focus.detail_range_idx.set(0);
                                                        focus.detail_ep_idx.set(0);
                                                    })
                                                    .child(tv_icon(
                                                        TvIcon::SortOrder,
                                                        18.0,
                                                        "#CBD5E1",
                                                    ))
                                                    .child(
                                                        text(move || {
                                                            if store.tv_episode_reverse.get() {
                                                                "倒序"
                                                            } else {
                                                                "正序"
                                                            }
                                                        })
                                                        .text_size(px(15.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .number_of_lines(1)
                                                        .text_color(rgb(0xf8fafc)),
                                                    ),
                                            ),
                                    ),
                            ),
                    )
                    // Auto-matched cross-site playable alternatives (e.g. from Douban)
                    .child({
                        let has_play_sources = !sources_list.is_empty();
                        dynamic(move || {
                            let alts = store.detail_alt_sources.get();
                            let searching_alts = store.detail_alt_searching.get();
                            if has_play_sources && alts.is_empty() && !searching_alts {
                                return None;
                            }
                            let all_sites = store.sites.get();
                            Some(
                                view()
                                    .test_id("tv-detail-alt-sources")
                                    .p(px(16.0))
                                    .gap(px(10.0))
                                    .rounded(px(12.0))
                                    .bg(rgb(0x121723))
                                    .border_1()
                                    .border_color(rgb(0x232d42))
                                    .child(
                                        text(if searching_alts {
                                            "正在全站自动搜索可播放片源..."
                                        } else if !alts.is_empty() {
                                            "全站一键换源（自动匹配到以下可播站点）"
                                        } else {
                                            "当前站点无直接播放线路，请按「换源搜片」检索其他站源。"
                                        })
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x7cc0ff)),
                                    )
                                    .child((!alts.is_empty()).then(|| {
                                        view().flex_row().flex_wrap().gap(px(10.0)).children(
                                            alts.into_iter().map(move |alt| {
                                                let sk = alt.site_key.clone();
                                                let vid = alt.vod_id.clone();
                                                let sname =
                                                    crate::components::media_art::friendly_site(
                                                        &all_sites, &sk,
                                                    );
                                                let label = if alt.remarks.is_empty() {
                                                    format!("{sname} · {}", alt.title)
                                                } else {
                                                    format!("{sname} · {}", alt.remarks)
                                                };
                                                view()
                                                    .px(px(14.0))
                                                    .py(px(8.0))
                                                    .rounded(px(10.0))
                                                    .bg(rgb(0x16243a))
                                                    .border_1()
                                                    .border_color(rgb(0x4a9eff))
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        store.open_detail(sk.clone(), vid.clone());
                                                        focus
                                                            .set_zone(store, TvZone::DetailPreview);
                                                    })
                                                    .child(
                                                        text(label)
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0xf1f5f9)),
                                                    )
                                            }),
                                        )
                                    })),
                            )
                        })
                    })
                    // Play Sources Horizontal Strip
                    .child(
                        view()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(tv_icon(TvIcon::Sliders, 16.0, "#7CC0FF"))
                                    .child(
                                        text("播放线路")
                                            .text_size(px(17.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xf1f5f9)),
                                    ),
                            )
                            .child(scroll().horizontal().child(
                                view().flex_row().gap(px(12.0)).py(px(4.0)).children(
                                    sources_list.into_iter().enumerate().map(move |(i, src)| {
                                        let flag = src.flag.clone();
                                        let flag_bg = flag.clone();
                                        let flag_border = flag.clone();
                                        let flag_text = flag.clone();
                                        let flag_press = flag.clone();
                                        let is_focused = move || focus.is(TvZone::DetailSources, i);
                                        let src_ref = tv_focus_ref(is_focused);
                                        let ep_count = src.episodes.len();

                                        view()
                                            .test_id(&format!("tv-source-{i}"))
                                            .element_ref(&src_ref)
                                            .flex_row()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(8.0))
                                            .px(px(18.0))
                                            .py(px(10.0))
                                            .overflow_hidden()
                                            .rounded(px(10.0))
                                            .cursor_pointer()
                                            .bg(move || {
                                                if is_focused() {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                } else if store.selected_play_flag.get() == flag_bg
                                                {
                                                    AdaptiveColor::rgb(0x122238, 0x122238)
                                                } else {
                                                    AdaptiveColor::rgb(0x141824, 0x141824)
                                                }
                                            })
                                            .border_2()
                                            .border_color(move || {
                                                if is_focused()
                                                    || store.selected_play_flag.get() == flag_border
                                                {
                                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                                } else {
                                                    AdaptiveColor::rgb(0x22293b, 0x22293b)
                                                }
                                            })
                                            .on_press(move || {
                                                focus.detail_src_idx.set(i);
                                                store.select_detail_play_flag(flag_press.clone());
                                                focus.detail_range_idx.set(0);
                                                focus.detail_ep_idx.set(0);
                                            })
                                            .child(
                                                text(flag)
                                                    .text_size(px(15.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || {
                                                        if is_focused() {
                                                            AdaptiveColor::rgb(0x06111e, 0x06111e)
                                                        } else if store.selected_play_flag.get()
                                                            == flag_text
                                                        {
                                                            AdaptiveColor::rgb(0x7cc0ff, 0x7cc0ff)
                                                        } else {
                                                            AdaptiveColor::rgb(0xe2e8f0, 0xe2e8f0)
                                                        }
                                                    }),
                                            )
                                            .child(
                                                text(format!("{ep_count}集"))
                                                    .text_size(px(12.0))
                                                    .tabular_nums()
                                                    .text_color(move || {
                                                        if is_focused() {
                                                            AdaptiveColor::rgb(0x334155, 0x334155)
                                                        } else {
                                                            AdaptiveColor::rgb(0x64748b, 0x64748b)
                                                        }
                                                    }),
                                            )
                                    }),
                                ),
                            )),
                    )
                    // 20-Episode Range Tabs (FongMi pattern, auto-shown for >20 episodes)
                    .child(dynamic(move || {
                        let _flag = store.selected_play_flag.get();
                        let reverse = store.tv_episode_reverse.get();
                        let total = super::focus::active_detail_episode_count(store);
                        if total <= EPISODE_RANGE_SIZE {
                            return None;
                        }
                        let num_ranges = episode_range_count(total);
                        Some(
                            view()
                                .test_id("tv-detail-ranges")
                                .flex_row()
                                .gap(px(10.0))
                                .children((0..num_ranges).map(move |r_idx| {
                                    let is_focused = move || focus.is(TvZone::DetailRanges, r_idx);
                                    let range_ref = tv_focus_ref(is_focused);
                                    let is_selected =
                                        move || store.tv_episode_range_idx.get() == r_idx;
                                    let start = r_idx * EPISODE_RANGE_SIZE + 1;
                                    let end = ((r_idx + 1) * EPISODE_RANGE_SIZE).min(total);
                                    let label = if reverse {
                                        let rev_start = total + 1 - start;
                                        let rev_end = total + 1 - end;
                                        format!("{rev_start} - {rev_end}")
                                    } else {
                                        format!("{start} - {end}")
                                    };

                                    view()
                                        .test_id(&format!("tv-range-{r_idx}"))
                                        .element_ref(&range_ref)
                                        .px(px(16.0))
                                        .py(px(7.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else if is_selected() {
                                                AdaptiveColor::rgb(0x212a3d, 0x212a3d)
                                            } else {
                                                AdaptiveColor::rgb(0x131722, 0x131722)
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if is_focused() || is_selected() {
                                                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                            } else {
                                                AdaptiveColor::rgb(0x232a3c, 0x232a3c)
                                            }
                                        })
                                        .on_press(move || {
                                            focus.detail_range_idx.set(r_idx);
                                            store.select_detail_episode_range(r_idx);
                                            focus.detail_ep_idx.set(0);
                                        })
                                        .child(
                                            text(label)
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::BOLD)
                                                .tabular_nums()
                                                .text_color(move || {
                                                    if is_focused() {
                                                        AdaptiveColor::rgb(0x06111e, 0x06111e)
                                                    } else if is_selected() {
                                                        AdaptiveColor::rgb(0x7cc0ff, 0x7cc0ff)
                                                    } else {
                                                        AdaptiveColor::rgb(0x94a3b8, 0x94a3b8)
                                                    }
                                                }),
                                        )
                                })),
                        )
                    }))
                    // 6-Column 2D Episode Grid
                    .child(
                        view()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(tv_icon(TvIcon::Vod, 16.0, "#38BDF8"))
                                    .child(
                                        text("选集列表")
                                            .text_size(px(17.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xf1f5f9)),
                                    ),
                            )
                            .child(dynamic(move || {
                                let episodes = visible_detail_episodes(store);
                                let play_flag = active_play_flag(store);
                                view()
                                    .test_id("tv-detail-episodes-grid")
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(16.0))
                                    // HIG-12: Measure live column count for exact D-Pad Up/Down stepping
                                    .on_layout(move |bounds: &Bounds<Points>| {
                                        let cols = compute_grid_cols(bounds.size.width.0, 186.0, 16.0);
                                        if store.tv_grid_cols_episodes.get_untracked() != cols {
                                            store.tv_grid_cols_episodes.set(cols);
                                        }
                                    })
                                    .children(episodes.into_iter().enumerate().map(
                                        move |(vis_i, (real_idx, ep))| {
                                            let is_focused =
                                                move || focus.is(TvZone::DetailEpisodes, vis_i);
                                            let ep_ref = tv_focus_ref(is_focused);
                                            let is_current = move || {
                                                store.active_episode_index.get() == real_idx
                                            };
                                            let f = play_flag.clone();
                                            let ep_name = ep.name.clone();

                                            view()
                                                .test_id(&format!("tv-episode-{vis_i}"))
                                                .element_ref(&ep_ref)
                                                .w(px(186.0))
                                                .h(px(48.0))
                                                .px(px(14.0))
                                                .overflow_hidden()
                                                .rounded(px(10.0))
                                                .border_curve(BorderCurve::Continuous)
                                                .flex_row()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(6.0))
                                                .cursor_pointer()
                                                .bg(move || {
                                                    if is_focused() {
                                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                    } else if is_current() {
                                                        AdaptiveColor::rgb(0x122238, 0x122238)
                                                    } else {
                                                        AdaptiveColor::rgb(0x141824, 0x141824)
                                                    }
                                                })
                                                .border_2()
                                                .border_color(move || {
                                                    if is_focused() || is_current() {
                                                        AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                                    } else {
                                                        AdaptiveColor::rgb(0x22293b, 0x22293b)
                                                    }
                                                })
                                                .on_press(move || {
                                                    focus.detail_ep_idx.set(vis_i);
                                                    store.play_episode(
                                                        f.clone(),
                                                        real_idx,
                                                        ep.clone(),
                                                    );
                                                })
                                                .child(
                                                    text(ep_name)
                                                        .text_size(px(15.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .tabular_nums()
                                                        .number_of_lines(1)
                                                        .text_color(move || {
                                                            if is_focused() {
                                                                AdaptiveColor::rgb(
                                                                    0x06111e, 0x06111e,
                                                                )
                                                            } else if is_current() {
                                                                AdaptiveColor::rgb(
                                                                    0x7cc0ff, 0x7cc0ff,
                                                                )
                                                            } else {
                                                                AdaptiveColor::rgb(
                                                                    0xe2e8f0, 0xe2e8f0,
                                                                )
                                                            }
                                                        }),
                                                )
                                        },
                                    ))
                            })),
                    )
                    .into_element()
            })),
    )
}

#[allow(clippy::too_many_arguments)]
fn detail_action_btn(
    tid: &'static str,
    el_ref: &ElementRef,
    primary: bool,
    is_focused: impl Fn() -> bool + Copy + 'static,
    icon: TvIcon,
    icon_hex: &'static str,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .test_id(tid)
        .element_ref(el_ref)
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .px(px(18.0))
        .py(px(11.0))
        .overflow_hidden()
        .rounded(px(10.0))
        .cursor_pointer()
        .bg(move || {
            if primary {
                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
            } else if is_focused() {
                AdaptiveColor::rgb(0x263147, 0x263147)
            } else {
                AdaptiveColor::rgb(0x161c2a, 0x161c2a)
            }
        })
        .border_2()
        .border_color(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xffffff, 0xffffff)
            } else if primary {
                AdaptiveColor::TRANSPARENT
            } else {
                AdaptiveColor::rgb(0x283146, 0x283146)
            }
        })
        .on_press(on_press)
        .child(tv_icon(icon, 18.0, icon_hex))
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::BOLD)
                .number_of_lines(1)
                .text_color(if primary {
                    rgb(0x0b0e14)
                } else {
                    rgb(0xf8fafc)
                }),
        )
}
