//! Desktop cinema playback view backed by `core-player` (`libmpv` / headless)
//! with deep theater vignette stage and floating Atelier Liquid Glass HUD.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::components::player_overlay;
use crate::design::{ButtonVariant, Radius, app_button, middle_truncate};
use crate::state::AppStore;

pub fn player_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(app_button(
                                "btn-player-back",
                                ButtonVariant::Secondary,
                                "← 返回详情",
                                move || store.go_back(),
                            ))
                            .child(
                                view()
                                    .gap(px(2.0))
                                    .child(
                                        text(move || store.player_title.get())
                                            .test_id("player-title")
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || store.player_subtitle.get())
                                            .test_id("player-subtitle")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .px_3()
                            .py(px(6.0))
                            .rounded(px(Radius::BADGE))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                text(move || {
                                    format!(
                                        "引擎：{} · hwdec=auto-safe · {:.2}x",
                                        store.player_backend_name.get(),
                                        store.player_rate.get()
                                    )
                                })
                                .test_id("player-backend-badge")
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().secondary_foreground),
                            ),
                    ),
            )
            .child(
                // Deep cinema viewport stage with subtle atmospheric vignette
                view()
                    .test_id("player-video-stage")
                    .h(move || {
                        if store.player_mini_mode.get() {
                            px(220.0)
                        } else if store.player_fullscreen.get() {
                            px(480.0)
                        } else {
                            px(360.0)
                        }
                    })
                    .rounded(px(Radius::DOCK))
                    .border_curve(BorderCurve::Continuous)
                    .bg_linear_to_b()
                    .gradient_from(AdaptiveColor::rgb(0x0d0e14, 0x0d0e14))
                    .gradient_to(AdaptiveColor::rgb(0x050507, 0x050507))
                    .border_1()
                    .border_color(AdaptiveColor::new(rgba(0x14141833), rgba(0xffffff1a)))
                    .p_5()
                    .justify_between()
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                view()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(AdaptiveColor::new(rgba(0xffffff14), rgba(0xffffff12)))
                                    .child(
                                        text(move || {
                                            if store.player_always_on_top.get() {
                                                "置顶模式已开启"
                                            } else {
                                                "桌面原生播放视图"
                                            }
                                        })
                                        .text_xs()
                                        .text_color(AdaptiveColor::rgb(0xc7c9d4, 0xc7c9d4)),
                                    ),
                            )
                            .child(
                                view()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(AdaptiveColor::new(rgba(0xffffff14), rgba(0xffffff12)))
                                    .child(
                                        text(move || {
                                            if store.player_fullscreen.get() {
                                                "全屏"
                                            } else if store.player_mini_mode.get() {
                                                "小窗"
                                            } else {
                                                "标准窗口"
                                            }
                                        })
                                        .text_xs()
                                        .text_color(AdaptiveColor::rgb(0xf4c76b, 0xf4c76b)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                view()
                                    .w(px(56.0))
                                    .h(px(56.0))
                                    .rounded(px(Radius::PILL))
                                    .bg(AdaptiveColor::new(rgba(0xe5a93c28), rgba(0xe5a93c28)))
                                    .border_1()
                                    .border_color(AdaptiveColor::new(
                                        rgba(0xe5a93c66),
                                        rgba(0xe5a93c66),
                                    ))
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text("▶")
                                            .text_size(px(20.0))
                                            .text_color(AdaptiveColor::rgb(0xe5a93c, 0xe5a93c)),
                                    ),
                            )
                            .child(
                                text(move || format!("▶ {}", store.player_title.get()))
                                    .text_size(px(22.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white()),
                            )
                            .child(
                                text(move || middle_truncate(&store.player_stream_url.get(), 68))
                                    .test_id("player-stream-url")
                                    .text_xs()
                                    .text_color(AdaptiveColor::rgb(0x9a9baa, 0x9a9baa)),
                            ),
                    )
                    .child(
                        text("快捷键：Space 播放/暂停 · ←/→ 快退/快进 · ↑/↓ 音量 · F 全屏 · Esc 返回")
                            .text_xs()
                            .text_color(AdaptiveColor::rgb(0x6e7080, 0x6e7080)),
                    ),
            )
            .child(player_overlay(store)),
    )
}
