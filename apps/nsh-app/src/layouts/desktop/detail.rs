//! Desktop VOD Detail screen (spec §2.4):
//! - Full-width hero with 16:9 widescreen theatrical backdrop + dark left scrim + 176×264 real 2:3 poster.
//! - Friendly site name badge, structured `year · area · remarks`, director/actors, HTML-stripped synopsis.
//! - 4 vector-icon actions: Play/Resume, Favorite (`已收藏`/`收藏`), Change-Source Search, Sort Order (`正序`/`倒序`).
//! - Play Sources row with real episode counts + 20-episode Range tabs (`1-20`, `21-24`, reversed `24-5`, `4-1`).
//! - Responsive 8-col episode grid reusing `crate::layouts::tv::focus::{episode_range_count, visible_detail_episodes}`.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    content_badge, episode_range_label, format_vod_meta, friendly_line_name, friendly_site,
    media_art_frame, plain_synopsis,
};
use crate::design::{ButtonVariant, Motion, Radius, app_button, is_store_dark, skeleton_rows};
use crate::layouts::desktop::desktop_content_width;
use crate::layouts::tv::focus::{episode_range_count, visible_detail_episodes};
use crate::state::AppStore;

pub fn detail_view(store: AppStore) -> impl IntoElement {
    let synopsis_expanded = signal(false);
    let scroll_ref = element_ref();
    store.active_scroll_ref.set(Some(scroll_ref));

    scroll().element_ref(&scroll_ref).flex_1().child(
        view()
            .px(px(24.0))
            .pt(px(80.0))
            .pb(px(32.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let is_dark = is_store_dark(store);

                if let Some(err) = store.detail_load_error.get() {
                    return view()
                        .w(px(content_w))
                        .gap_4()
                        .child(back_button(store, is_dark))
                        .child(
                            view()
                                .p_6()
                                .gap_3()
                                .rounded(px(Radius::CARD))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(text(err).text_sm().text_color(move || theme().foreground))
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .child(app_button(
                                            "btn-detail-retry",
                                            ButtonVariant::Primary,
                                            "重试加载",
                                            move || store.retry_current_detail(),
                                        ))
                                        .child(app_button(
                                            "btn-detail-error-back",
                                            ButtonVariant::Secondary,
                                            "返回上一页",
                                            move || store.go_back(),
                                        )),
                                ),
                        )
                        .into_element();
                }

                let Some(detail) = store.current_detail.get() else {
                    return view()
                        .w(px(content_w))
                        .gap_4()
                        .child(back_button(store, is_dark))
                        .child(
                            text("正在加载影片详情...")
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(skeleton_rows(4))
                        .into_element();
                };

                let sites = store.sites.get();
                let site_label = friendly_site(&sites, &detail.summary.site_key);
                let active_flag = store.selected_play_flag.get();
                let active_source = detail
                    .play_sources
                    .iter()
                    .find(|s| s.flag == active_flag)
                    .or_else(|| detail.play_sources.first())
                    .cloned();
                let total_eps = active_source
                    .as_ref()
                    .map(|s| s.episodes.len())
                    .unwrap_or(0);
                let play_flag = active_source
                    .as_ref()
                    .map(|s| s.flag.clone())
                    .unwrap_or_default();
                let resume_idx = store.active_episode_index.get();
                let primary_idx = if total_eps > 0 && resume_idx < total_eps {
                    resume_idx
                } else {
                    0
                };
                let primary_ep = active_source
                    .as_ref()
                    .and_then(|s| s.episodes.get(primary_idx).cloned());
                let active_eps = active_source
                    .as_ref()
                    .map(|s| s.episodes.as_slice())
                    .unwrap_or(&[]);
                let detail_history = store.detail_history_snapshot.get();
                let (primary_play_label, _) = AppStore::resolve_detail_primary_action(
                    detail_history.as_ref(),
                    &play_flag,
                    active_eps,
                    primary_idx,
                );

                let meta_line = format_vod_meta(
                    detail.summary.year.as_deref(),
                    detail.area.as_deref(),
                    &detail.summary.remarks,
                );
                let director_text = detail
                    .director
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|d| format!("导演：{d}"))
                    .unwrap_or_default();
                let actors_text = detail
                    .actors
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|a| format!("主演：{a}"))
                    .unwrap_or_default();
                let synopsis = plain_synopsis(detail.content.as_deref().unwrap_or(""));
                let title_for_search = detail.summary.title.clone();
                let title_for_art = detail.summary.title.clone();
                let poster_url = detail.summary.poster.clone();
                let reverse = store.tv_episode_reverse.get();
                let range_idx = store.tv_episode_range_idx.get();
                let range_count = episode_range_count(total_eps);
                let visible_eps = visible_detail_episodes(store);
                let narrow = content_w < 720.0;
                let poster_w = if narrow { 112.0 } else { 176.0 };
                let poster_h = if narrow { 168.0 } else { 264.0 };
                let ep_gap = 10.0;
                let ep_cols = ((content_w + ep_gap) / 118.0).floor().clamp(2.0, 9.0) as usize;
                let ep_w = ((content_w - ep_gap * (ep_cols as f32 - 1.0)) / ep_cols as f32).floor();

                let solid = store.reduce_transparency.get();
                let hero_btn_bg = if solid {
                    AdaptiveColor::rgb(0x262832, 0x262832)
                } else {
                    AdaptiveColor::new(rgba(0xffffff22), rgba(0xffffff22))
                };
                let hero_btn_border = if solid {
                    AdaptiveColor::rgb(0x3a3d4c, 0x3a3d4c)
                } else {
                    AdaptiveColor::new(rgba(0xffffff38), rgba(0xffffff38))
                };
                let hero_info = view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(10.0))
                    .child(content_badge(
                        site_label,
                        AdaptiveColor::new(rgba(0x4a9eff30), rgba(0x4a9eff30)),
                        AdaptiveColor::rgb(0x80c2ff, 0x80c2ff),
                        Some(AdaptiveColor::new(rgba(0x4a9eff66), rgba(0x4a9eff66))),
                        Radius::BADGE,
                    ))
                    .child(
                        text(detail.summary.title.clone())
                            .test_id("detail-title")
                            .text_size(px(28.0))
                            .line_height(px(36.0))
                            .font_weight(FontWeight::BOLD)
                            .number_of_lines(2)
                            .text_color(white()),
                    )
                    .child((!meta_line.is_empty()).then(|| {
                        text(meta_line)
                            .text_sm()
                            .tabular_nums()
                            .text_color(rgb(0xd4d4dc))
                    }))
                    .child(
                        (!director_text.is_empty())
                            .then(|| text(director_text).text_sm().text_color(rgb(0xe8e8ef))),
                    )
                    .child((!actors_text.is_empty()).then(|| {
                        text(actors_text)
                            .text_sm()
                            .number_of_lines(1)
                            .text_color(rgb(0xbec0ce))
                    }))
                    .child(
                        view()
                            .gap(px(4.0))
                            .child(
                                text(synopsis.clone())
                                    .test_id("desktop-detail-synopsis")
                                    .text_sm()
                                    .line_height(px(22.0))
                                    .number_of_lines(if synopsis_expanded.get() { 16 } else { 2 })
                                    .text_color(rgb(0xd0d2de)),
                            )
                            .child((synopsis.chars().count() > 64).then(|| {
                                button()
                                    .self_start()
                                    .on_press(move || {
                                        synopsis_expanded.update(|v| *v = !*v);
                                    })
                                    .child(
                                        text(if synopsis_expanded.get() {
                                            "收起简介"
                                        } else {
                                            "展开全文"
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(0x7cc0ff)),
                                    )
                            })),
                    )
                    .child(dynamic(move || {
                        store.detail_resume_hint.get().map(|hint| {
                            view()
                                .self_start()
                                .px_3()
                                .py(px(4.0))
                                .rounded(px(Radius::BADGE))
                                .bg(rgba(0x4a9eff28))
                                .border_1()
                                .border_color(rgba(0x4a9eff55))
                                .child(
                                    text(hint)
                                        .test_id("detail-resume-hint")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(rgb(0x7cc0ff)),
                                )
                        })
                    }))
                    .child(
                        // 4 vector-icon action buttons row
                        view()
                            .pt_1()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                button()
                                    .test_id("btn-play-primary")
                                    .disabled(primary_ep.is_none())
                                    .h(px(40.0))
                                    .px_5()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(rgb(0x4a9eff))
                                    .opacity(if primary_ep.is_some() { 1.0 } else { 0.45 })
                                    .cursor_pointer()
                                    .active(|s| s.opacity(0.86).scale(0.97))
                                    .on_press({
                                        let pf = play_flag.clone();
                                        let ep_opt = primary_ep.clone();
                                        move || {
                                            if let Some(ep) = ep_opt.clone() {
                                                store.play_episode(pf.clone(), primary_idx, ep);
                                            }
                                        }
                                    })
                                    .child(app_icon(AppIcon::Shared(TvIcon::Play), 16.0, "#06111E"))
                                    .child(
                                        text(primary_play_label)
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0x06111e)),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("btn-toggle-favorite")
                                    .h(px(40.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(hero_btn_bg)
                                    .border_1()
                                    .border_color(hero_btn_border)
                                    .cursor_pointer()
                                    .on_press(move || store.toggle_favorite())
                                    .child(dynamic(move || {
                                        let fav = store.is_current_favorite.get();
                                        app_icon(
                                            AppIcon::Shared(if fav {
                                                TvIcon::FavoriteFilled
                                            } else {
                                                TvIcon::Favorite
                                            }),
                                            16.0,
                                            if fav { "#7CC0FF" } else { "#FFFFFF" },
                                        )
                                    }))
                                    .child(
                                        text(move || {
                                            if store.is_current_favorite.get() {
                                                "已收藏"
                                            } else {
                                                "收藏"
                                            }
                                        })
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(white()),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("desktop-detail-change-source")
                                    .h(px(40.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(hero_btn_bg)
                                    .border_1()
                                    .border_color(hero_btn_border)
                                    .cursor_pointer()
                                    .on_press(move || {
                                        store.run_aggregate_search(title_for_search.clone());
                                    })
                                    .child(app_icon(
                                        AppIcon::Shared(TvIcon::SwitchSource),
                                        16.0,
                                        "#FFFFFF",
                                    ))
                                    .child(
                                        text("换源搜片")
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(white()),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id("desktop-detail-sort")
                                    .h(px(40.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .rounded(px(Radius::CONTROL))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(hero_btn_bg)
                                    .border_1()
                                    .border_color(hero_btn_border)
                                    .cursor_pointer()
                                    .on_press(move || store.toggle_episode_reverse())
                                    .child(app_icon(
                                        AppIcon::Shared(TvIcon::SortOrder),
                                        16.0,
                                        "#FFFFFF",
                                    ))
                                    .child(
                                        text(if reverse { "倒序" } else { "正序" })
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(white()),
                                    ),
                            ),
                    );

                let hero_card = view()
                    .relative()
                    .w(px(content_w))
                    .min_h(px(312.0))
                    .rounded(px(Radius::DOCK))
                    .border_curve(BorderCurve::Continuous)
                    .overflow_hidden()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(rgb(0x0b0e17))
                    // Widescreen backdrop artwork (uses real remote cover when reachable)
                    .child(view().absolute().inset_0().child(media_art_frame(
                        &title_for_art,
                        Some(poster_url.as_str()),
                        content_w,
                        360.0,
                        Radius::DOCK,
                        true,
                    )))
                    // Strong left-to-right dark gradient scrim for crisp legibility
                    .child(
                        view()
                            .absolute()
                            .inset_0()
                            .bg_linear_to_r()
                            .gradient_from(rgba(0x09090be8))
                            .gradient_to(rgba(0x09090b99)),
                    )
                    // Foreground poster + info
                    .child(
                        view()
                            .relative()
                            .p(px(24.0))
                            .gap(px(24.0))
                            .flex_row()
                            .items_center()
                            .child(
                                view()
                                    .cursor_pointer()
                                    .on_press({
                                        let pf = play_flag.clone();
                                        let ep_opt = primary_ep.clone();
                                        move || {
                                            if let Some(ep) = ep_opt.clone() {
                                                store.play_episode(pf.clone(), primary_idx, ep);
                                            }
                                        }
                                    })
                                    .child(media_art_frame(
                                        &title_for_art,
                                        Some(&poster_url),
                                        poster_w,
                                        poster_h,
                                        Radius::CONTROL,
                                        true,
                                    )),
                            )
                            .child(hero_info),
                    );

                view()
                    .w(px(content_w))
                    .gap(px(20.0))
                    .child(back_button(store, is_dark))
                    .child(hero_card)
                    // Play sources row
                    .child({
                        let has_play_sources = !detail.play_sources.is_empty();
                        // Auto-searched cross-site playable alternatives when current site has no play lines (e.g., Douban)
                        dynamic(move || {
                            let alts = store.detail_alt_sources.get();
                            let searching_alts = store.detail_alt_searching.get();
                            if has_play_sources && alts.is_empty() {
                                return None;
                            }
                            let all_sites = store.sites.get();
                            Some(
                                view()
                                    .test_id("detail-alt-sources")
                                    .p_4()
                                    .gap(px(10.0))
                                    .rounded(px(Radius::CARD))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text(if searching_alts {
                                            "正在全站自动搜索可播放片源..."
                                        } else if !alts.is_empty() {
                                            "自动匹配到以下可播放片源（点击一键换源）"
                                        } else {
                                            "当前站点无直接播放线路，且未在开放协议站点搜到同名片源（可在「设置 → 局域网安卓爬虫桥」接入安卓 JAR 站点，或点击上方换源搜片）"
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().muted_foreground),
                                    )
                                    .child((!alts.is_empty()).then(|| {
                                        view().flex_row().flex_wrap().gap(px(8.0)).children(
                                            alts.into_iter().map(move |alt| {
                                                let sk = alt.site_key.clone();
                                                let vid = alt.vod_id.clone();
                                                let sname = friendly_site(&all_sites, &sk);
                                                let label = if alt.remarks.is_empty() {
                                                    format!("{sname} · {}", alt.title)
                                                } else {
                                                    format!("{sname} · {}", alt.remarks)
                                                };
                                                button()
                                                    .h(px(36.0))
                                                    .px_3()
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        store.open_detail(sk.clone(), vid.clone())
                                                    })
                                                    .child(
                                                        text(label)
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .number_of_lines(1)
                                                            .text_color(move || {
                                                                theme().secondary_foreground
                                                            }),
                                                    )
                                            }),
                                        )
                                    })),
                            )
                        })
                    })
                    .child(
                        view()
                            .gap(px(12.0))
                            .child(
                                text("播放线路")
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(view().flex_row().flex_wrap().gap(px(10.0)).children(
                                detail.play_sources.iter().enumerate().map(move |(i, src)| {
                                    let flag = src.flag.clone();
                                    let ep_count = src.episodes.len();
                                    let label = format!(
                                        "{} · {}集",
                                        friendly_line_name(&flag, i),
                                        ep_count
                                    );
                                    let selected = flag == active_flag;
                                    let tid = format!("source-tab-{flag}");
                                    let set_flag = flag;
                                    button()
                                        .test_id(&tid)
                                        .h(px(40.0))
                                        .max_w(px(240.0))
                                        .px_4()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if selected {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if selected {
                                                theme().accent
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .cursor_pointer()
                                        .transition_colors()
                                        .duration(Motion::DUR_FAST)
                                        .on_press(move || {
                                            store.select_detail_play_flag(set_flag.clone());
                                        })
                                        .child(
                                            text(label)
                                                .text_sm()
                                                .font_weight(if selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .tabular_nums()
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if selected {
                                                        theme().accent_foreground
                                                    } else {
                                                        theme().card_foreground
                                                    }
                                                }),
                                        )
                                }),
                            )),
                    )
                    // Episode section with 20-episode range tabs + responsive 8-col grid
                    .child(
                        view()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        text(format!("选集（共 {total_eps} 集）"))
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child((range_count > 1).then(|| {
                                        scroll().horizontal().child(
                                            view().flex_row().items_center().gap(px(8.0)).children(
                                                (0..range_count).map(move |r| {
                                                    let lbl =
                                                        episode_range_label(total_eps, r, reverse);
                                                    let active_r = r == range_idx;
                                                    let tid = format!("desktop-detail-range-{r}");
                                                    button()
                                                        .test_id(&tid)
                                                        .h(px(36.0))
                                                        .px_3()
                                                        .flex_shrink_0()
                                                        .justify_between()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .on_press(move || {
                                                            store.select_detail_episode_range(r);
                                                        })
                                                        .child(view().h(px(2.0)))
                                                        .child(
                                                            text(lbl)
                                                                .text_sm()
                                                                .font_weight(if active_r {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .tabular_nums()
                                                                .text_color(move || {
                                                                    if active_r {
                                                                        theme().foreground
                                                                    } else {
                                                                        theme().muted_foreground
                                                                    }
                                                                }),
                                                        )
                                                        .child(
                                                            view()
                                                                .w_full()
                                                                .h(px(2.0))
                                                                .rounded(px(Radius::PILL))
                                                                .bg(move || {
                                                                    if active_r {
                                                                        theme().primary
                                                                    } else {
                                                                        AdaptiveColor::TRANSPARENT
                                                                    }
                                                                }),
                                                        )
                                                }),
                                            ),
                                        )
                                    })),
                            )
                            .child(if !visible_eps.is_empty() {
                                let flag_eps = play_flag.clone();
                                view().flex_row().flex_wrap().gap(px(ep_gap)).children(
                                    visible_eps.into_iter().map(move |(real_idx, ep)| {
                                        let f = flag_eps.clone();
                                        let tid = format!("episode-btn-{real_idx}");
                                        let is_active =
                                            store.active_episode_index.get() == real_idx;
                                        episode_pill_sized(
                                            ep,
                                            real_idx,
                                            tid,
                                            is_active,
                                            Some(ep_w),
                                            is_dark,
                                            move |ep_idx, ep_obj| {
                                                store.play_episode(f.clone(), ep_idx, ep_obj);
                                            },
                                        )
                                    }),
                                )
                            } else {
                                view()
                                    .p_4()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        text("暂无可播放剧集，请切换线路或换源搜片")
                                            .text_sm()
                                            .text_color(move || theme().muted_foreground),
                                    )
                            }),
                    )
                    .into_element()
            })),
    )
}

fn back_button(store: AppStore, is_dark: bool) -> impl IntoElement {
    button()
        .test_id("btn-detail-back")
        .self_start()
        .h(px(36.0))
        .px_3()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .on_press(move || store.go_back())
        .child(app_icon(
            AppIcon::Shared(TvIcon::Back),
            16.0,
            IconColors::fg(is_dark),
        ))
        .child(
            text("返回")
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}
