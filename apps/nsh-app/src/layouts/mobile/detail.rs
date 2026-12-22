//! Mobile VOD detail view: full-bleed hero card with gradient scrim,
//! Cinema Amber primary play CTA, favorite glass button, source line pills, and episode grid.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, StatusBadgeKind, app_button, apply_liquid_glass,
    skeleton_rows, status_badge,
};
use crate::state::AppStore;

pub fn mobile_detail_view(store: AppStore) -> impl IntoElement {
    scroll()
        .flex_1()
        .child(view().px_4().pt_4().pb_8().gap_4().child(dynamic(move || {
            let Some(detail) = store.current_detail.get() else {
                return skeleton_rows(4).into_element();
            };
            let cfg = GlassConfig::from_store(store);
            let active_flag = store.selected_play_flag.get();
            let active_source = detail
                .play_sources
                .iter()
                .find(|s| s.flag == active_flag)
                .or_else(|| detail.play_sources.first())
                .cloned();
            let first_flag = active_source
                .as_ref()
                .map(|s| s.flag.clone())
                .unwrap_or_default();
            let first_ep = active_source
                .as_ref()
                .and_then(|s| s.episodes.first().cloned());

            let hero = view()
                .p_5()
                .gap_3()
                .rounded(px(Radius::DOCK))
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(app_button(
                            "mobile-detail-back",
                            ButtonVariant::Glass,
                            "← 返回",
                            move || store.go_back(),
                        ))
                        .child(app_button(
                            "mobile-detail-fav",
                            ButtonVariant::Glass,
                            move || {
                                if store.is_current_favorite.get() {
                                    "★ 已收藏"
                                } else {
                                    "☆ 收藏"
                                }
                            },
                            move || store.toggle_favorite(),
                        )),
                )
                .child(status_badge(StatusBadgeKind::Source(
                    detail.summary.site_key,
                )))
                .child(
                    text(detail.summary.title)
                        .test_id("mobile-detail-title")
                        .text_size(px(24.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(detail.content.unwrap_or_default())
                        .text_sm()
                        .number_of_lines(4)
                        .text_color(move || theme().muted_foreground),
                )
                .child(dynamic(move || {
                    store.detail_resume_hint.get().map(|h| {
                        text(h)
                            .text_xs()
                            .tabular_nums()
                            .text_color(move || theme().primary)
                    })
                }))
                .child(app_button(
                    "mobile-btn-play-primary",
                    ButtonVariant::Primary,
                    "立即播放",
                    move || {
                        if let Some(ep) = first_ep.clone() {
                            store.play_episode(first_flag.clone(), 0, ep);
                        }
                    },
                ));

            view()
                .gap_4()
                .child(apply_liquid_glass(hero, GlassKind::Panel, cfg))
                .child(
                    view()
                        .gap_2()
                        .child(
                            text("播放线路")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_row().flex_wrap().gap_2().children(
                            detail.play_sources.iter().map(move |src| {
                                let flag = src.flag.clone();
                                let selected = flag == active_flag;
                                let set_f = flag.clone();
                                button()
                                    .test_id(&format!("mobile-source-{flag}"))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(Radius::PILL))
                                    .bg(move || {
                                        if selected {
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .on_press(move || store.selected_play_flag.set(set_f.clone()))
                                    .child(text(flag).text_xs().text_color(move || {
                                        if selected {
                                            theme().primary_foreground
                                        } else {
                                            theme().secondary_foreground
                                        }
                                    }))
                            }),
                        )),
                )
                .child(
                    view()
                        .gap_2()
                        .child(
                            text("选集")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(if let Some(src) = active_source {
                            let flag_eps = src.flag.clone();
                            view().flex_row().flex_wrap().gap_2().children(
                                src.episodes.into_iter().enumerate().map(move |(i, ep)| {
                                    let f = flag_eps.clone();
                                    let tid = format!("mobile-episode-{i}");
                                    let is_active = store.active_episode_index.get() == i;
                                    episode_pill(ep, i, tid, is_active, move |ep_idx, ep_obj| {
                                        store.play_episode(f.clone(), ep_idx, ep_obj);
                                    })
                                }),
                            )
                        } else {
                            view()
                        }),
                )
                .into_element()
        })))
}
