//! Authentic FongMi TV Fullscreen VOD Player with Auto-Hiding OSD.
//!
//! Remote behavior:
//! - OSD hidden (default): `←` seeks -10s, `→` seeks +30s, `OK` toggles Play/Pause, `↓` reveals
//!   bottom icon OSD, `Back` exits fullscreen back to Detail.
//! - OSD visible: `←/→` selects among 6 vector-icon controls (`播放/暂停`, `上一集`, `下一集`,
//!   `切换线路`, `倍速`, `返回详情`), `OK` activates, `↑`/`Back` hides OSD without stopping video.

use core_player::PlayerState;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::components::native_video_surface;
use crate::design::Radius;
use crate::state::{AppStore, format_duration_ms};

use super::focus::{TvFocus, TvZone, tv_focus_ref};

pub fn tv_player_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-player-stage")
        .relative()
        .flex_1()
        .bg(rgb(0x04060a))
        .justify_between()
        .child(native_video_surface(store))
        // Top Bar (shown whenever OSD is visible OR playback is paused)
        .child(when(
            move || {
                store.tv_player_osd_visible.get()
                    || matches!(store.player_state.get(), PlayerState::Paused)
            },
            move || {
                view()
                    .test_id("tv-player-top-bar")
                    .px(px(36.0))
                    .py(px(24.0))
                    .bg(rgba(0x090c14d9))
                    .border_b_1()
                    .border_color(rgb(0x1c2333))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(14.0))
                            .child(
                                text(move || store.player_title.get())
                                    .text_size(px(24.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff)),
                            )
                            .child(
                                view()
                                    .px_3()
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x192030))
                                    .child(
                                        text(move || store.player_subtitle.get())
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xfbbf24)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(18.0))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(tv_icon(TvIcon::Volume, 16.0, "#94A3B8"))
                                    .child(
                                        text(move || format!("{}%", store.player_volume.get()))
                                            .text_sm()
                                            .tabular_nums()
                                            .text_color(rgb(0xcbd5e1)),
                                    ),
                            )
                            .child(
                                view()
                                    .px_3()
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x192030))
                                    .child(
                                        text(move || format!("{:.2}x", store.player_rate.get()))
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .tabular_nums()
                                            .text_color(rgb(0x38bdf8)),
                                    ),
                            )
                            .child(
                                text(move || store.tv_clock_text.get())
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(rgb(0xe2e8f0)),
                            ),
                    )
            },
        ))
        // Center Cinema Stage Status / Pause Indicator
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(dynamic(move || {
                    let state = store.player_state.get();
                    let notice = store.player_notice.get();
                    let is_paused = matches!(state, PlayerState::Paused);
                    let pos = format_duration_ms(store.player_position_ms.get());
                    let dur = format_duration_ms(store.player_duration_ms.get());

                    view()
                        .items_center()
                        .gap(px(14.0))
                        .child(if is_paused {
                            view()
                                .w(px(76.0))
                                .h(px(76.0))
                                .rounded(px(99.0))
                                .bg(rgba(0x121826e6))
                                .border_2()
                                .border_color(rgb(0xf5a524))
                                .items_center()
                                .justify_center()
                                .child(tv_icon(TvIcon::Pause, 32.0, "#FBBF24"))
                                .into_element()
                        } else {
                            view().into_element()
                        })
                        .child(if !notice.is_empty() {
                            view()
                                .px(px(18.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .bg(rgba(0x111622cc))
                                .border_1()
                                .border_color(rgb(0x232c40))
                                .child(
                                    text(format!("{notice}  ·  {pos} / {dur}"))
                                        .test_id("tv-player-hud-notice")
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(rgb(0xe2e8f0)),
                                )
                                .into_element()
                        } else {
                            view().into_element()
                        })
                })),
        )
        // Auto-Hiding Bottom FongMi OSD Control Bar (pure distraction-free cinema when Playing + no notice)
        .child(dynamic(move || {
            if !store.tv_player_osd_visible.get() {
                let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
                let has_notice = !store.player_notice.with(String::is_empty);
                if is_playing && !has_notice {
                    return view().into_element();
                }
                return view()
                    .px(px(36.0))
                    .py(px(18.0))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text(move || {
                            format!(
                                "{} / {}",
                                format_duration_ms(store.player_position_ms.get()),
                                format_duration_ms(store.player_duration_ms.get())
                            )
                        })
                        .test_id("tv-player-mini-time")
                        .text_size(px(14.0))
                        .tabular_nums()
                        .text_color(rgb(0x94a3b8)),
                    )
                    .child(
                        text("←/→ 快退快进  ·  OK 播放/暂停  ·  ↓ 展开控制栏  ·  返回退出")
                            .text_size(px(13.0))
                            .text_color(rgb(0x64748b)),
                    )
                    .into_element();
            }

            let is_playing = matches!(store.player_state.get(), PlayerState::Playing);
            let rate_str = format!("{:.2}x", store.player_rate.get());
            let r0 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 0));
            let r1 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 1));
            let r2 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 2));
            let r3 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 3));
            let r4 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 4));
            let r5 = tv_focus_ref(move || focus.is(TvZone::PlayerOsd, 5));

            view()
                .test_id("tv-player-osd")
                .px(px(36.0))
                .py(px(22.0))
                .gap(px(18.0))
                .bg(rgba(0x0c101ae6))
                .border_t_1()
                .border_color(rgb(0x222a3d))
                // Progress Timeline
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            text(move || format_duration_ms(store.player_position_ms.get()))
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .tabular_nums()
                                .text_color(rgb(0xfbbf24)),
                        )
                        .child(
                            view()
                                .flex_1()
                                .h(px(7.0))
                                .rounded(px(Radius::PILL))
                                .bg(rgb(0x232b3e))
                                .overflow_hidden()
                                .child(
                                    view()
                                        .h_full()
                                        .rounded(px(Radius::PILL))
                                        .bg(rgb(0xf5a524))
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
                        .child(
                            text(move || format_duration_ms(store.player_duration_ms.get()))
                                .text_sm()
                                .tabular_nums()
                                .text_color(rgb(0x94a3b8)),
                        ),
                )
                // 6 Vector-Icon FongMi Control Actions
                .child(
                    view()
                        .flex_row()
                        .gap(px(14.0))
                        .child(osd_action_btn(
                            "tv-player-toggle",
                            &r0,
                            move || focus.is(TvZone::PlayerOsd, 0),
                            if is_playing {
                                TvIcon::Pause
                            } else {
                                TvIcon::Play
                            },
                            if is_playing { "暂停" } else { "播放" },
                            move || focus.activate_player_osd(store, 0),
                        ))
                        .child(osd_action_btn(
                            "tv-player-prev-ep",
                            &r1,
                            move || focus.is(TvZone::PlayerOsd, 1),
                            TvIcon::SkipPrev,
                            "上一集",
                            move || focus.activate_player_osd(store, 1),
                        ))
                        .child(osd_action_btn(
                            "tv-player-next-ep",
                            &r2,
                            move || focus.is(TvZone::PlayerOsd, 2),
                            TvIcon::SkipNext,
                            "下一集",
                            move || focus.activate_player_osd(store, 2),
                        ))
                        .child(osd_action_btn(
                            "tv-player-source",
                            &r3,
                            move || focus.is(TvZone::PlayerOsd, 3),
                            TvIcon::SwitchSource,
                            "切换线路",
                            move || focus.activate_player_osd(store, 3),
                        ))
                        .child(osd_action_btn(
                            "tv-player-rate",
                            &r4,
                            move || focus.is(TvZone::PlayerOsd, 4),
                            TvIcon::Sliders,
                            &format!("倍速 {rate_str}"),
                            move || focus.activate_player_osd(store, 4),
                        ))
                        .child(osd_action_btn(
                            "tv-player-exit",
                            &r5,
                            move || focus.is(TvZone::PlayerOsd, 5),
                            TvIcon::Back,
                            "返回详情",
                            move || focus.activate_player_osd(store, 5),
                        )),
                )
                .into_element()
        }))
}

fn osd_action_btn(
    tid: &'static str,
    el_ref: &ElementRef,
    is_focused: impl Fn() -> bool + Copy + 'static,
    icon: TvIcon,
    label: &str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label = label.to_string();
    view()
        .test_id(tid)
        .element_ref(el_ref)
        .flex_1()
        .h(px(52.0))
        .rounded(px(12.0))
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(9.0))
        .cursor_pointer()
        .bg(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xffffff, 0xffffff)
            } else {
                AdaptiveColor::rgb(0x161c2a, 0x161c2a)
            }
        })
        .border_2()
        .border_color(move || {
            if is_focused() {
                AdaptiveColor::rgb(0xf5a524, 0xf5a524)
            } else {
                AdaptiveColor::rgb(0x263047, 0x263047)
            }
        })
        .on_press(on_press)
        .child(dynamic(move || {
            tv_icon(icon, 18.0, if is_focused() { "#0B0E14" } else { "#F1F5F9" })
        }))
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::BOLD)
                .text_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                    } else {
                        AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                    }
                }),
        )
}
