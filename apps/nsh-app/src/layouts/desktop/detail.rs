//! Desktop VOD detail screen: Cinema hero header card with Liquid Glass styling,
//! resume hint in Cinema Amber, favorite toggle, source line pills, and episode grid.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, skeleton_rows, status_badge,
};
use crate::state::AppStore;

pub fn detail_view(store: AppStore) -> impl IntoElement {
    scroll()
        .flex_1()
        .child(view().p_5().gap_5().child(dynamic(move || {
            let Some(detail) = store.current_detail.get() else {
                return view()
                    .gap_3()
                    .child(
                        text("正在加载影片详情...")
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(skeleton_rows(3))
                    .into_element();
            };

            let cfg = GlassConfig::from_store(store);
            let active_flag = store.selected_play_flag.get();
            let active_source = detail
                .play_sources
                .iter()
                .find(|s| s.flag == active_flag)
                .or_else(|| detail.play_sources.first())
                .cloned();
            let play_first_flag = active_source
                .as_ref()
                .map(|s| s.flag.clone())
                .unwrap_or_default();
            let play_first_ep = active_source
                .as_ref()
                .and_then(|s| s.episodes.first().cloned());

            let meta_line = [
                detail.summary.year.clone().unwrap_or_default(),
                detail.area.clone().unwrap_or_default(),
                detail.summary.remarks.clone(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");

            let director_text = detail
                .director
                .clone()
                .map(|d| format!("导演：{d}"))
                .unwrap_or_default();
            let actors_text = detail
                .actors
                .clone()
                .map(|a| format!("主演：{a}"))
                .unwrap_or_default();
            let synopsis = detail
                .content
                .clone()
                .unwrap_or_else(|| "暂无剧情简介".to_string());
            let initial = detail
                .summary
                .title
                .chars()
                .next()
                .unwrap_or('影')
                .to_string();

            let hero_card = view()
                .p_6()
                .gap_5()
                .flex_row()
                .rounded(px(Radius::DOCK))
                .child(
                    // Mini poster emblem box (fixed 2:3 ratio)
                    view()
                        .w(px(140.0))
                        .h(px(196.0))
                        .rounded(px(Radius::CONTROL))
                        .border_curve(BorderCurve::Continuous)
                        .bg_linear_to_b()
                        .gradient_from(AdaptiveColor::rgb(0x2b2013, 0x2b2013))
                        .gradient_to(AdaptiveColor::rgb(0x111116, 0x111116))
                        .border_1()
                        .border_color(AdaptiveColor::new(rgba(0xffffff24), rgba(0xffffff1a)))
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(
                            text(initial)
                                .text_size(px(48.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(AdaptiveColor::rgb(0xf4c76b, 0xf4c76b)),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_3()
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(detail.summary.title.clone())
                                        .test_id("detail-title")
                                        .text_size(px(26.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().card_foreground),
                                )
                                .child(status_badge(StatusBadgeKind::Source(
                                    detail.summary.site_key.clone(),
                                ))),
                        )
                        .child(
                            text(meta_line)
                                .text_sm()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child((!director_text.is_empty()).then(|| {
                            text(director_text)
                                .text_sm()
                                .text_color(move || theme().foreground)
                        }))
                        .child((!actors_text.is_empty()).then(|| {
                            text(actors_text)
                                .text_sm()
                                .number_of_lines(2)
                                .text_color(move || theme().muted_foreground)
                        }))
                        .child(
                            text(synopsis)
                                .text_sm()
                                .number_of_lines(4)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(dynamic(move || {
                            store.detail_resume_hint.get().map(|hint| {
                                view()
                                    .self_start()
                                    .px_3()
                                    .py_1()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().accent)
                                    .border_1()
                                    .border_color(move || theme().primary.opacity(0.32))
                                    .child(
                                        text(hint)
                                            .test_id("detail-resume-hint")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(move || theme().accent_foreground),
                                    )
                            })
                        }))
                        .child(view().flex_row().gap_3().child(app_button(
                            "btn-play-primary",
                            ButtonVariant::Primary,
                            "立即播放",
                            move || {
                                if let Some(ep) = play_first_ep.clone() {
                                    store.play_episode(play_first_flag.clone(), 0, ep);
                                }
                            },
                        ))),
                );

            view()
                .gap_5()
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(app_button(
                            "btn-detail-back",
                            ButtonVariant::Secondary,
                            "← 返回",
                            move || store.go_back(),
                        ))
                        .child(app_button(
                            "btn-toggle-favorite",
                            ButtonVariant::Secondary,
                            move || {
                                if store.is_current_favorite.get() {
                                    "★ 已收藏"
                                } else {
                                    "☆ 加入收藏"
                                }
                            },
                            move || store.toggle_favorite(),
                        )),
                )
                .child(apply_liquid_glass(hero_card, GlassKind::Panel, cfg))
                .child(
                    // Play source line tabs
                    view()
                        .gap_3()
                        .child(
                            text("播放线路")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_row().flex_wrap().gap_2().children(
                            detail.play_sources.iter().map(move |src| {
                                let flag = src.flag.clone();
                                let selected = flag == active_flag;
                                let tid = format!("source-tab-{flag}");
                                let set_flag = flag.clone();
                                button()
                                    .test_id(&tid)
                                    .px_4()
                                    .py_2()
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
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .cursor_pointer()
                                    .transition_colors()
                                    .duration(Motion::DUR_FAST)
                                    .ease_bezier(
                                        Motion::EASE_OUT_STRONG.0,
                                        Motion::EASE_OUT_STRONG.1,
                                        Motion::EASE_OUT_STRONG.2,
                                        Motion::EASE_OUT_STRONG.3,
                                    )
                                    .on_press(move || {
                                        store.selected_play_flag.set(set_flag.clone());
                                    })
                                    .child(
                                        text(flag)
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if selected {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().secondary_foreground
                                                }
                                            }),
                                    )
                            }),
                        )),
                )
                .child(
                    // Episodes grid
                    view()
                        .gap_3()
                        .child(
                            text("选集列表")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(if let Some(source) = active_source {
                            let flag_for_eps = source.flag.clone();
                            view().flex_row().flex_wrap().gap_2().children(
                                source
                                    .episodes
                                    .into_iter()
                                    .enumerate()
                                    .map(move |(idx, ep)| {
                                        let f = flag_for_eps.clone();
                                        let tid = format!("episode-btn-{idx}");
                                        let is_active = store.active_episode_index.get() == idx;
                                        episode_pill(
                                            ep,
                                            idx,
                                            tid,
                                            is_active,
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
                )
                .into_element()
        })))
}
