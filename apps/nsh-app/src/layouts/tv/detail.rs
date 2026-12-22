//! Flat 10-foot TV VOD detail screen with D-Pad focusable Actions, Sources, and Episodes.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, StatusBadgeKind, status_badge, surface_elevated};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_detail_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XL))
            .child(dynamic(move || {
                let Some(detail) = store.current_detail.get() else {
                    return view()
                        .p_8()
                        .child(
                            text("正在加载影片详情...")
                                .text_base()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element();
                };

                let zone = focus.zone.get();
                let act_idx = focus.detail_action_idx.get();
                let src_idx = focus.detail_src_idx.get();
                let ep_idx_focused = focus.detail_ep_idx.get();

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

                view()
                    .gap(px(Spacing::XL))
                    .child(
                        view()
                            .p(px(Spacing::XXL))
                            .gap(px(Spacing::MD))
                            .rounded(px(Radius::DOCK))
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(Spacing::MD))
                                    .child(
                                        text(detail.summary.title)
                                            .test_id("tv-detail-title")
                                            .text_size(px(34.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(status_badge(StatusBadgeKind::Source(
                                        detail.summary.site_key,
                                    ))),
                            )
                            .child(
                                text(detail.content.unwrap_or_default())
                                    .text_base()
                                    .number_of_lines(3)
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(Spacing::MD))
                                    .child(
                                        button()
                                            .test_id("tv-detail-play")
                                            .px_6()
                                            .py_3()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().primary)
                                            .outline(px(2.5))
                                            .outline_color(move || {
                                                if zone == TvZone::DetailActions && act_idx == 0 {
                                                    theme().foreground
                                                } else {
                                                    AdaptiveColor::TRANSPARENT
                                                }
                                            })
                                            .outline_offset(px(4.0))
                                            .on_press(move || {
                                                if let Some(ep) = first_ep.clone() {
                                                    store.play_episode(first_flag.clone(), 0, ep);
                                                    focus.set_zone(store, TvZone::PlayerControls);
                                                }
                                            })
                                            .child(
                                                text("立即播放")
                                                    .text_base()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || theme().primary_foreground),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("tv-detail-fav")
                                            .px_6()
                                            .py_3()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .outline(px(2.5))
                                            .outline_color(move || {
                                                if zone == TvZone::DetailActions && act_idx == 1 {
                                                    theme().primary
                                                } else {
                                                    AdaptiveColor::TRANSPARENT
                                                }
                                            })
                                            .outline_offset(px(4.0))
                                            .on_press(move || store.toggle_favorite())
                                            .child(
                                                text(move || {
                                                    if store.is_current_favorite.get() {
                                                        "★ 已收藏"
                                                    } else {
                                                        "☆ 收藏"
                                                    }
                                                })
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .gap(px(Spacing::SM))
                            .child(
                                text("播放线路")
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(view().flex_row().flex_wrap().gap(px(Spacing::MD)).children(
                                detail.play_sources.iter().enumerate().map(move |(i, src)| {
                                    let flag = src.flag.clone();
                                    let selected = flag == active_flag;
                                    let focused = zone == TvZone::DetailSources && src_idx == i;
                                    let set_f = flag.clone();
                                    button()
                                        .test_id(&format!("tv-source-{i}"))
                                        .px_5()
                                        .py_2()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || {
                                            if selected {
                                                theme().primary
                                            } else if focused {
                                                surface_elevated()
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if focused || selected {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .on_press(move || {
                                            focus.detail_src_idx.set(i);
                                            store.selected_play_flag.set(set_f.clone());
                                        })
                                        .child(
                                            text(flag)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || {
                                                    if selected {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        )
                                }),
                            )),
                    )
                    .child(
                        view()
                            .gap(px(Spacing::SM))
                            .child(
                                text("选集列表")
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(if let Some(src) = active_source {
                                let flag_eps = src.flag.clone();
                                view().flex_row().flex_wrap().gap(px(Spacing::MD)).children(
                                    src.episodes.into_iter().enumerate().map(move |(i, ep)| {
                                        let focused =
                                            zone == TvZone::DetailEpisodes && ep_idx_focused == i;
                                        let f = flag_eps.clone();
                                        let name = ep.name.clone();
                                        button()
                                            .test_id(&format!("tv-episode-{i}"))
                                            .px_5()
                                            .py_3()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || {
                                                if focused {
                                                    theme().primary
                                                } else {
                                                    theme().card
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || {
                                                if focused {
                                                    theme().primary
                                                } else {
                                                    theme().border
                                                }
                                            })
                                            .on_press(move || {
                                                focus.detail_ep_idx.set(i);
                                                store.play_episode(f.clone(), i, ep.clone());
                                                focus.set_zone(store, TvZone::PlayerControls);
                                            })
                                            .child(
                                                text(name)
                                                    .text_base()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .tabular_nums()
                                                    .text_color(move || {
                                                        if focused {
                                                            theme().primary_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                    }),
                                )
                            } else {
                                view()
                            }),
                    )
                    .into_element()
            })),
    )
}
