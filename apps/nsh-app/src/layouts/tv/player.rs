//! Fullscreen-first flat TV VOD playback stage with D-Pad control bar.

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, surface_elevated};
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvZone};

pub fn tv_player_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-player-stage")
        .flex_1()
        .bg(rgb(0x050507))
        .justify_between()
        .child(
            view()
                .p(px(Spacing::TV_SAFE))
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    text(move || store.player_title.get())
                        .text_size(px(28.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(white()),
                )
                .child(
                    text(move || {
                        format!(
                            "{} / {} · {:.2}x",
                            format_duration_ms(store.player_position_ms.get()),
                            format_duration_ms(store.player_duration_ms.get()),
                            store.player_rate.get()
                        )
                    })
                    .text_base()
                    .tabular_nums()
                    .text_color(rgb(0xf4c76b)),
                ),
        )
        .child(
            view().items_center().gap_2().child(
                text(move || format!("{:?}", store.player_state.get()))
                    .text_size(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x9a9baa)),
            ),
        )
        .child(
            view()
                .p(px(Spacing::TV_SAFE))
                .gap(px(Spacing::MD))
                .bg(rgb(0x0e0f13))
                .border_t_1()
                .border_color(rgb(0x22232c))
                .child(
                    view()
                        .w_full()
                        .h(px(6.0))
                        .rounded(px(Radius::PILL))
                        .bg(rgb(0x22232c))
                        .overflow_hidden()
                        .child(
                            view()
                                .h_full()
                                .rounded(px(Radius::PILL))
                                .bg(move || theme().primary)
                                .w(move || {
                                    let dur = store.player_duration_ms.get();
                                    let pos = store.player_position_ms.get();
                                    relative(if dur > 0 {
                                        (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                    } else {
                                        0.0
                                    })
                                }),
                        ),
                )
                .child(dynamic(move || {
                    let focused = focus.zone.get() == TvZone::PlayerControls;
                    let idx = focus.player_idx.get();
                    let play_label = match store.player_state.get() {
                        PlayerState::Playing => "暂停",
                        _ => "播放",
                    };
                    type PlayerBtn<'a> = (&'a str, String, Box<dyn Fn() + 'static>);
                    let btns: [PlayerBtn<'_>; 5] = [
                        (
                            "tv-player-toggle",
                            play_label.to_string(),
                            Box::new(move || store.toggle_play_pause()),
                        ),
                        (
                            "tv-player-back10",
                            "快退 10s".to_string(),
                            Box::new(move || store.seek_relative(-10_000)),
                        ),
                        (
                            "tv-player-fwd30",
                            "快进 30s".to_string(),
                            Box::new(move || store.seek_relative(30_000)),
                        ),
                        (
                            "tv-player-rate",
                            format!("倍速 {:.1}x", store.player_rate.get()),
                            Box::new(move || {
                                let cur = store.player_rate.get_untracked();
                                let next = if cur < 1.2 {
                                    1.5
                                } else if cur < 1.8 {
                                    2.0
                                } else {
                                    1.0
                                };
                                store.set_playback_rate(next);
                            }),
                        ),
                        (
                            "tv-player-exit",
                            "返回详情".to_string(),
                            Box::new(move || {
                                store.go_back();
                                focus.set_zone(store, TvZone::DetailEpisodes);
                            }),
                        ),
                    ];
                    view().flex_row().gap(px(Spacing::MD)).children(
                        btns.into_iter()
                            .enumerate()
                            .map(move |(i, (tid, label, cb))| {
                                let active = focused && idx == i;
                                button()
                                    .test_id(tid)
                                    .px_5()
                                    .py_3()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || {
                                        if active {
                                            theme().primary
                                        } else {
                                            surface_elevated()
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if active {
                                            theme().primary
                                        } else {
                                            rgb(0x22232c).into()
                                        }
                                    })
                                    .on_press(cb)
                                    .child(
                                        text(label)
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(move || {
                                                if active {
                                                    theme().primary_foreground
                                                } else {
                                                    rgb(0xf2f2f5).into()
                                                }
                                            }),
                                    )
                            }),
                    )
                })),
        )
}
