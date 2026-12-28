//! Mobile VOD Detail view (spec §3.3):
//! full-bleed 16:9 theatrical backdrop + dark bottom scrim + overlaid 44×44 Back & Favorite icons,
//! overlapping 88×132 real 2:3 poster beside friendly site badge, title & structured metadata,
//! content-hugging Play & Change-Source buttons, HTML-stripped synopsis, play sources,
//! 20-episode Range tabs (`1-20`, `21-24`, reversed `24-5`, `4-1`), and 4-column episode grid.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    content_badge, episode_range_label, format_vod_meta, friendly_line_name, friendly_site,
    media_art_frame, plain_synopsis,
};
use crate::design::{Radius, is_store_dark, skeleton_rows};
use crate::layouts::mobile::is_ipad_top_tabs_layout;
use crate::layouts::tv::focus::{episode_range_count, visible_detail_episodes};
use crate::state::AppStore;

pub fn mobile_detail_view(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);
    let synopsis_expanded = signal(false);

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
            let is_dark = is_store_dark(store);
            let solid = store.reduce_transparency.get();

            if let Some(err) = store.detail_load_error.get() {
                return view()
                    .px(px(16.0))
                    .pt(px(top_inset + 12.0))
                    .gap(px(12.0))
                    .child(
                        button()
                            .test_id("mobile-detail-back")
                            .self_start()
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().card)
                            .items_center()
                            .justify_center()
                            .on_press(move || store.go_back())
                            .child(app_icon(
                                AppIcon::Shared(TvIcon::Back),
                                20.0,
                                IconColors::fg(is_dark),
                            )),
                    )
                    .child(text(err).text_sm().text_color(move || theme().foreground))
                    .into_element();
            }

            let Some(detail) = store.current_detail.get() else {
                return view()
                    .px(px(16.0))
                    .pt(px(top_inset + 16.0))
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

            let h = store.window_height.get().max(280.0);
            let is_tablet = is_ipad_top_tabs_layout(w, h);
            let compact_landscape = h < 500.0 && w >= 480.0;
            let content_w = if is_tablet { w.min(1120.0) } else { w };
            let side_pad = if is_tablet {
                ((w - content_w) * 0.5).max(28.0).floor()
            } else {
                16.0
            };
            let backdrop_h = if compact_landscape {
                top_inset + 178.0
            } else if is_tablet {
                top_inset + (w * 0.34).clamp(240.0, 340.0).round()
            } else {
                top_inset + (w * 9.0 / 16.0).max(206.0).round()
            };
            let (poster_w, poster_h) = if compact_landscape {
                (72.0, 108.0)
            } else if is_tablet {
                (124.0, 186.0)
            } else {
                (88.0, 132.0)
            };
            let u = (w - side_pad * 2.0).max(240.0);
            let ep_gap = if is_tablet { 10.0 } else { 8.0 };
            let ep_cols = if w >= 1000.0 {
                8
            } else if is_tablet || compact_landscape {
                6
            } else if u < 400.0 {
                3
            } else {
                4
            };
            let ep_w = ((u - ep_gap * (ep_cols as f32 - 1.0)) / ep_cols as f32).floor();

            view()
                .pb(px(bottom_inset + 24.0))
                .gap(px(14.0))
                // 1. Full-bleed 16:9 backdrop with overlapping 88×132 portrait poster
                .child(
                    view()
                        .relative()
                        .w(px(w))
                        .h(px(backdrop_h))
                        .overflow_hidden()
                        .bg(rgb(0x0b0e17))
                        .child(view().absolute().inset_0().child(media_art_frame(
                            &title_for_art,
                            Some(&poster_url),
                            w,
                            backdrop_h,
                            0.0,
                            true,
                        )))
                        .child(
                            view()
                                .absolute()
                                .inset_0()
                                .bg_linear_to_b()
                                .gradient_from(rgba(0x080a0f44))
                                .gradient_to(rgba(0x080a0ff0)),
                        )
                        // Top Back & Favorite buttons
                        .child(
                            view()
                                .absolute()
                                .top(px(top_inset + 6.0))
                                .left(px(if is_tablet { side_pad } else { 12.0 }))
                                .right(px(if is_tablet { side_pad } else { 12.0 }))
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    button()
                                        .test_id("mobile-detail-back")
                                        .accessibility_label("返回")
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(if solid {
                                            rgb(0x16171d)
                                        } else {
                                            rgba(0x09090ba8)
                                        })
                                        .border_1()
                                        .border_color(if solid {
                                            rgb(0x3a3d4c)
                                        } else {
                                            rgba(0xffffff26)
                                        })
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || store.go_back())
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::Back),
                                            20.0,
                                            "#FFFFFF",
                                        )),
                                )
                                .child(
                                    button()
                                        .test_id("mobile-detail-fav")
                                        .accessibility_label(if store.is_current_favorite.get() {
                                            "已收藏"
                                        } else {
                                            "收藏"
                                        })
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(if solid {
                                            rgb(0x16171d)
                                        } else {
                                            rgba(0x09090ba8)
                                        })
                                        .border_1()
                                        .border_color(if solid {
                                            rgb(0x3a3d4c)
                                        } else {
                                            rgba(0xffffff26)
                                        })
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || store.toggle_favorite())
                                        .child(dynamic(move || {
                                            let fav = store.is_current_favorite.get();
                                            app_icon(
                                                AppIcon::Shared(if fav {
                                                    TvIcon::FavoriteFilled
                                                } else {
                                                    TvIcon::Favorite
                                                }),
                                                20.0,
                                                if fav { "#7CC0FF" } else { "#FFFFFF" },
                                            )
                                        })),
                                ),
                        )
                        // Bottom-left portrait poster + info beside it (scaled up cleanly on iPad)
                        .child(
                            view()
                                .absolute()
                                .left(px(side_pad))
                                .right(px(side_pad))
                                .bottom(px(if is_tablet { 18.0 } else { 12.0 }))
                                .flex_row()
                                .items_end()
                                .gap(px(if is_tablet { 18.0 } else { 12.0 }))
                                .child(media_art_frame(
                                    &title_for_art,
                                    Some(&poster_url),
                                    poster_w,
                                    poster_h,
                                    Radius::CONTROL,
                                    true,
                                ))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .items_start()
                                        .gap(px(6.0))
                                        .child(content_badge(
                                            site_label,
                                            AdaptiveColor::new(rgba(0x4a9eff33), rgba(0x4a9eff33)),
                                            AdaptiveColor::rgb(0x80c2ff, 0x80c2ff),
                                            Some(AdaptiveColor::new(
                                                rgba(0x4a9eff66),
                                                rgba(0x4a9eff66),
                                            )),
                                            Radius::BADGE,
                                        ))
                                        .child(
                                            text(detail.summary.title.clone())
                                                .test_id("mobile-detail-title")
                                                .text_size(px(if is_tablet { 28.0 } else { 22.0 }))
                                                .line_height(px(if is_tablet {
                                                    34.0
                                                } else {
                                                    28.0
                                                }))
                                                .font_weight(FontWeight::BOLD)
                                                .number_of_lines(2)
                                                .text_color(white()),
                                        )
                                        .child((!meta_line.is_empty()).then(|| {
                                            text(meta_line)
                                                .text_xs()
                                                .tabular_nums()
                                                .number_of_lines(1)
                                                .text_color(rgb(0xd4d4dc))
                                        })),
                                ),
                        ),
                )
                // 2. Primary Play & Change-Source action row + synopsis + sources + episodes
                .child(
                    view()
                        .px(px(side_pad))
                        .gap(px(14.0))
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    button()
                                        .test_id("mobile-btn-play-primary")
                                        .self_start()
                                        .disabled(primary_ep.is_none())
                                        .h(px(44.0))
                                        .px_5()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .overflow_hidden()
                                        .rounded(px(Radius::PILL))
                                        .bg(move || {
                                            if is_dark {
                                                theme().primary
                                            } else {
                                                theme().accent_foreground
                                            }
                                        })
                                        .opacity(if primary_ep.is_some() { 1.0 } else { 0.45 })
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
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::Play),
                                            16.0,
                                            if is_dark {
                                                IconColors::primary_fg(true)
                                            } else {
                                                IconColors::white()
                                            },
                                        ))
                                        .child(
                                            text(primary_play_label)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if is_dark {
                                                        theme().primary_foreground
                                                    } else {
                                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                    }
                                                }),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("mobile-detail-change-source")
                                        .self_start()
                                        .h(px(44.0))
                                        .px_4()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .overflow_hidden()
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .on_press(move || {
                                            store.run_aggregate_search(title_for_search.clone());
                                        })
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::SwitchSource),
                                            16.0,
                                            IconColors::fg(is_dark),
                                        ))
                                        .child(
                                            text("换源搜片")
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().foreground),
                                        ),
                                ),
                        )
                        .child(dynamic(move || {
                            store.detail_resume_hint.get().map(|h| {
                                text(h)
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().accent_foreground)
                            })
                        }))
                        .child(
                            (!director_text.is_empty() || !actors_text.is_empty()).then(|| {
                                view()
                                    .gap(px(4.0))
                                    .child((!director_text.is_empty()).then(|| {
                                        text(director_text)
                                            .text_xs()
                                            .text_color(move || theme().foreground)
                                    }))
                                    .child((!actors_text.is_empty()).then(|| {
                                        text(actors_text)
                                            .text_xs()
                                            .number_of_lines(1)
                                            .text_color(move || theme().muted_foreground)
                                    }))
                            }),
                        )
                        .child(
                            view()
                                .gap(px(4.0))
                                .child(
                                    text(synopsis.clone())
                                        .test_id("mobile-detail-synopsis")
                                        .text_sm()
                                        .line_height(px(21.0))
                                        .number_of_lines(if synopsis_expanded.get() {
                                            18
                                        } else {
                                            3
                                        })
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child((synopsis.chars().count() > 54).then(|| {
                                    button()
                                        .self_start()
                                        .min_w(px(44.0))
                                        .min_h(px(44.0))
                                        .px_2()
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || {
                                            synopsis_expanded.update(|v| *v = !*v);
                                        })
                                        .child(
                                            text(if synopsis_expanded.get() {
                                                "收起"
                                            } else {
                                                "展开全文"
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().accent_foreground),
                                        )
                                })),
                        )
                        // Inline FongMi cross-site alternative source switcher
                        .child({
                            let has_play_sources = !detail.play_sources.is_empty();
                            dynamic(move || {
                                let alts = store.detail_alt_sources.get();
                                let searching_alts = store.detail_alt_searching.get();
                                if has_play_sources && alts.is_empty() && !searching_alts {
                                    return None;
                                }
                                let all_sites = store.sites.get();
                                Some(
                                    view()
                                        .test_id("mobile-detail-alt-sources")
                                        .p_3()
                                        .gap(px(8.0))
                                        .rounded(px(Radius::CARD))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .child(
                                            text(if searching_alts {
                                                "正在全站自动匹配可播片源..."
                                            } else if !alts.is_empty() {
                                                "全站一键换源（自动匹配同名片源）"
                                            } else {
                                                "当前站点无播放线路；可在「我的 → 局域网爬虫桥」接入安卓 JAR 站点，或点击上方换源搜片。"
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().muted_foreground),
                                        )
                                        .child((!alts.is_empty()).then(|| {
                                            scroll().horizontal().child(
                                                view().flex_row().gap(px(8.0)).children(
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
                                                            .h(px(44.0))
                                                            .max_w(px(220.0))
                                                            .px_3()
                                                            .flex_shrink_0()
                                                            .overflow_hidden()
                                                            .rounded(px(Radius::PILL))
                                                            .bg(move || theme().accent)
                                                            .border_1()
                                                            .border_color(move || {
                                                                theme().primary.opacity(0.45)
                                                            })
                                                            .items_center()
                                                            .justify_center()
                                                            .active(|s| s.opacity(0.84).scale(0.97))
                                                            .on_press(move || {
                                                                store.open_detail(
                                                                    sk.clone(),
                                                                    vid.clone(),
                                                                )
                                                            })
                                                            .child(
                                                                text(label)
                                                                    .text_xs()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .number_of_lines(1)
                                                                    .text_color(move || {
                                                                        theme().accent_foreground
                                                                    }),
                                                            )
                                                    }),
                                                ),
                                            )
                                        })),
                                )
                            })
                        })
                        // Play sources horizontal strip
                        .child(
                            view()
                                .gap(px(8.0))
                                .child(
                                    text("播放线路")
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(scroll().horizontal().child(
                                    view().flex_row().gap(px(8.0)).children(
                                        detail.play_sources.iter().enumerate().map(
                                            move |(i, src)| {
                                                let flag = src.flag.clone();
                                                let label = format!(
                                                    "{} · {}集",
                                                    friendly_line_name(&flag, i),
                                                    src.episodes.len()
                                                );
                                                let selected = flag == active_flag;
                                                let set_f = flag.clone();
                                                button()
                                                    .test_id(&format!("mobile-source-{flag}"))
                                                    .selected(selected)
                                                    .h(px(44.0))
                                                    .max_w(px(220.0))
                                                    .px_4()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .overflow_hidden()
                                                    .rounded(px(Radius::PILL))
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
                                                    .on_press(move || {
                                                        store.select_detail_play_flag(set_f.clone());
                                                    })
                                                    .child(
                                                        text(label)
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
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
                                            },
                                        ),
                                    ),
                                )),
                        )
                        // Episodes header + Sort button + 20-ep range tabs + 4-col grid
                        .child(
                            view()
                                .gap(px(10.0))
                                .child(
                                    view()
                                        .flex_row()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            text(format!("选集（{total_eps}）"))
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            button()
                                                .test_id("mobile-detail-sort")
                                                .min_w(px(44.0))
                                                .h(px(44.0))
                                                .px_3()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(4.0))
                                                .rounded(px(Radius::PILL))
                                                .bg(move || theme().card)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .on_press(move || store.toggle_episode_reverse())
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::SortOrder),
                                                    14.0,
                                                    IconColors::fg(is_dark),
                                                ))
                                                .child(
                                                    text(if reverse { "倒序" } else { "正序" })
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        ),
                                )
                                .child((range_count > 1).then(|| {
                                    scroll().horizontal().child(
                                        view().flex_row().gap(px(8.0)).children(
                                            (0..range_count).map(move |r| {
                                                let lbl =
                                                    episode_range_label(total_eps, r, reverse);
                                                let active_r = r == range_idx;
                                                button()
                                                    .test_id(&format!("mobile-detail-range-{r}"))
                                                    .selected(active_r)
                                                    .min_w(px(44.0))
                                                    .h(px(44.0))
                                                    .px_3()
                                                    .justify_between()
                                                    .items_center()
                                                    .on_press(move || {
                                                        store.select_detail_episode_range(r);
                                                    })
                                                    .child(view().h(px(2.0)))
                                                    .child(
                                                        text(lbl)
                                                            .text_xs()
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
                                }))
                                .child(if !visible_eps.is_empty() {
                                    let flag_eps = play_flag.clone();
                                    view().flex_row().flex_wrap().gap(px(ep_gap)).children(
                                        visible_eps.into_iter().map(move |(real_idx, ep)| {
                                            let f = flag_eps.clone();
                                            episode_pill_sized(
                                                ep,
                                                real_idx,
                                                format!("mobile-episode-{real_idx}"),
                                                store.active_episode_index.get() == real_idx,
                                                Some(ep_w),
                                                is_dark,
                                                move |ep_idx, ep_obj| {
                                                    store.play_episode(f.clone(), ep_idx, ep_obj);
                                                },
                                            )
                                        }),
                                    )
                                } else {
                                    view().child(
                                        text("暂无可播放剧集")
                                            .text_sm()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                }),
                        ),
                )
                .into_element()
        }))
}
