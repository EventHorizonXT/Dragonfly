//! Mobile VOD Player:
//! - Portrait mode: 16:9 top stage + compact glass HUD + scrollable episodes, source switch, PiP, Cast, Landscape toggle.
//! - Landscape fullscreen mode: full-bleed viewport with Liquid Glass gesture HUD pills
//!   (Brightness ±, Volume ±, Seek -10s/+30s, Long-Press 2.0x speed toggle, PiP, Cast, Exit Landscape).

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass,
};
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_player_view(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.mobile_landscape.get() {
            landscape_player(store).into_element()
        } else {
            portrait_player(store).into_element()
        }
    })
}

fn portrait_player(store: AppStore) -> impl IntoElement {
    view()
        .test_id("mobile-player-portrait")
        .flex_1()
        .child(
            // 16:9 Top video stage
            view()
                .h(px(230.0))
                .bg(rgb(0x050507))
                .p_3()
                .justify_between()
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(app_button(
                            "mobile-player-back",
                            ButtonVariant::Glass,
                            "← 返回",
                            move || store.go_back(),
                        ))
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(app_button(
                                    "mobile-btn-pip",
                                    ButtonVariant::Glass,
                                    move || {
                                        if store.player_pip_active.get() {
                                            "画中画中"
                                        } else {
                                            "画中画"
                                        }
                                    },
                                    move || store.toggle_pip(),
                                ))
                                .child(app_button(
                                    "mobile-btn-cast",
                                    ButtonVariant::Glass,
                                    "投屏",
                                    move || store.trigger_cast(),
                                )),
                        ),
                )
                .child(
                    view().items_center().gap_1().child(
                        text(move || store.player_title.get())
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(white()),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text(move || {
                                format!(
                                    "{} / {}",
                                    format_duration_ms(store.player_position_ms.get()),
                                    format_duration_ms(store.player_duration_ms.get()),
                                )
                            })
                            .text_xs()
                            .tabular_nums()
                            .text_color(rgb(0xf4c76b)),
                        )
                        .child(app_button(
                            "mobile-btn-landscape",
                            ButtonVariant::Primary,
                            "横屏全屏",
                            move || store.mobile_landscape.set(true),
                        )),
                ),
        )
        .child(
            // Scrollable lower controls + inline source switch + episodes
            scroll().flex_1().child(
                view()
                    .p_4()
                    .gap_4()
                    .child(dynamic(move || {
                        let cfg = GlassConfig::from_store(store);
                        let row = view()
                            .p_3()
                            .gap_2()
                            .rounded(px(Radius::CARD))
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .child(app_button(
                                "mobile-portrait-toggle",
                                ButtonVariant::Primary,
                                move || match store.player_state.get() {
                                    PlayerState::Playing => "暂停",
                                    _ => "播放",
                                },
                                move || store.toggle_play_pause(),
                            ))
                            .child(app_button(
                                "mobile-portrait-back10",
                                ButtonVariant::Secondary,
                                "-10s",
                                move || store.seek_relative(-10_000),
                            ))
                            .child(app_button(
                                "mobile-portrait-fwd30",
                                ButtonVariant::Secondary,
                                "+30s",
                                move || store.seek_relative(30_000),
                            ))
                            .child(app_button(
                                "mobile-portrait-2x",
                                ButtonVariant::Secondary,
                                move || {
                                    if store.mobile_long_press_2x.get() {
                                        "2.0× 中"
                                    } else {
                                        "2.0×"
                                    }
                                },
                                move || {
                                    let active = !store.mobile_long_press_2x.get_untracked();
                                    store.set_mobile_2x(active);
                                },
                            ));
                        apply_liquid_glass(row, GlassKind::Panel, cfg)
                    }))
                    .child(dynamic(move || {
                        let detail = store.current_detail.get()?;
                        let active_flag = store.selected_play_flag.get();
                        let active_src = detail
                            .play_sources
                            .iter()
                            .find(|s| s.flag == active_flag)
                            .or_else(|| detail.play_sources.first())
                            .cloned();

                        Some(
                            view()
                                .gap_3()
                                .child(
                                    text("切换线路（自动续播）")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(view().flex_row().flex_wrap().gap_2().children(
                                    detail.play_sources.iter().map(move |s| {
                                        let flag = s.flag.clone();
                                        let selected = flag == active_flag;
                                        let click_f = flag.clone();
                                        button()
                                            .test_id(&format!("mobile-player-src-{flag}"))
                                            .px_3()
                                            .py(px(6.0))
                                            .rounded(px(Radius::PILL))
                                            .bg(move || {
                                                if selected {
                                                    theme().primary
                                                } else {
                                                    theme().secondary
                                                }
                                            })
                                            .on_press(move || {
                                                store.switch_player_source(click_f.clone())
                                            })
                                            .child(text(flag).text_xs().text_color(move || {
                                                if selected {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().secondary_foreground
                                                }
                                            }))
                                    }),
                                ))
                                .child(
                                    text("选集")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(if let Some(src) = active_src {
                                    let f = src.flag.clone();
                                    view().flex_row().flex_wrap().gap_2().children(
                                        src.episodes.into_iter().enumerate().map(move |(i, ep)| {
                                            let flag_ep = f.clone();
                                            let is_active = store.active_episode_index.get() == i;
                                            episode_pill(
                                                ep,
                                                i,
                                                format!("mobile-player-ep-{i}"),
                                                is_active,
                                                move |idx, obj| {
                                                    store.play_episode(flag_ep.clone(), idx, obj)
                                                },
                                            )
                                        }),
                                    )
                                } else {
                                    view()
                                }),
                        )
                    })),
            ),
        )
}

fn landscape_player(store: AppStore) -> impl IntoElement {
    let cfg = GlassConfig::from_store(store);
    view()
        .test_id("mobile-player-landscape")
        .flex_1()
        .bg(rgb(0x050507))
        .p_4()
        .justify_between()
        .child(
            // Top glass HUD bar
            {
                let bar = view()
                    .px_4()
                    .py_2()
                    .rounded(px(Radius::DOCK))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(app_button(
                                "mobile-btn-exit-landscape",
                                ButtonVariant::Glass,
                                "退出横屏",
                                move || store.mobile_landscape.set(false),
                            ))
                            .child(
                                text(move || store.player_title.get())
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white()),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(app_button(
                                "mobile-ls-pip",
                                ButtonVariant::Glass,
                                "画中画",
                                move || store.toggle_pip(),
                            ))
                            .child(app_button(
                                "mobile-ls-cast",
                                ButtonVariant::Glass,
                                "投屏",
                                move || store.trigger_cast(),
                            )),
                    );
                apply_liquid_glass(bar, GlassKind::Hud, cfg)
            },
        )
        .child(
            // Interactive gesture readouts: Brightness (left), 2.0x Hold-Speed (center), Volume (right)
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    view()
                        .p_3()
                        .gap_2()
                        .rounded(px(Radius::CARD))
                        .bg(AdaptiveColor::new(rgba(0x16171dcc), rgba(0x16171dcc)))
                        .border_1()
                        .border_color(AdaptiveColor::new(rgba(0xffffff20), rgba(0xffffff20)))
                        .items_center()
                        .child(
                            text(move || format!("亮度 {}%", store.mobile_brightness.get()))
                                .test_id("mobile-brightness-label")
                                .text_xs()
                                .tabular_nums()
                                .text_color(rgb(0xf4c76b)),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(app_button(
                                    "mobile-gesture-bright-down",
                                    ButtonVariant::Glass,
                                    "亮度 -",
                                    move || store.adjust_mobile_brightness(-10),
                                ))
                                .child(app_button(
                                    "mobile-gesture-bright-up",
                                    ButtonVariant::Glass,
                                    "亮度 +",
                                    move || store.adjust_mobile_brightness(10),
                                )),
                        ),
                )
                .child(
                    view()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || {
                                if store.mobile_long_press_2x.get() {
                                    "2.0× 倍速"
                                } else {
                                    "正常倍速"
                                }
                            })
                            .test_id("mobile-speed-label")
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .tabular_nums()
                            .text_color(white()),
                        )
                        .child(app_button(
                            "mobile-gesture-2x",
                            ButtonVariant::Primary,
                            move || {
                                if store.mobile_long_press_2x.get() {
                                    "恢复 1.0×"
                                } else {
                                    "长按 2.0×"
                                }
                            },
                            move || {
                                let next = !store.mobile_long_press_2x.get_untracked();
                                store.set_mobile_2x(next);
                            },
                        )),
                )
                .child(
                    view()
                        .p_3()
                        .gap_2()
                        .rounded(px(Radius::CARD))
                        .bg(AdaptiveColor::new(rgba(0x16171dcc), rgba(0x16171dcc)))
                        .border_1()
                        .border_color(AdaptiveColor::new(rgba(0xffffff20), rgba(0xffffff20)))
                        .items_center()
                        .child(
                            text(move || format!("音量 {}%", store.player_volume.get()))
                                .test_id("mobile-volume-label")
                                .text_xs()
                                .tabular_nums()
                                .text_color(rgb(0xf4c76b)),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(app_button(
                                    "mobile-gesture-vol-down",
                                    ButtonVariant::Glass,
                                    "音量 -",
                                    move || store.adjust_volume(-10),
                                ))
                                .child(app_button(
                                    "mobile-gesture-vol-up",
                                    ButtonVariant::Glass,
                                    "音量 +",
                                    move || store.adjust_volume(10),
                                )),
                        ),
                ),
        )
        .child(
            // Bottom glass transport strip
            {
                let bar = view()
                    .px_4()
                    .py_3()
                    .rounded(px(Radius::DOCK))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        text(move || {
                            format!(
                                "{} / {}",
                                format_duration_ms(store.player_position_ms.get()),
                                format_duration_ms(store.player_duration_ms.get())
                            )
                        })
                        .text_xs()
                        .tabular_nums()
                        .text_color(white()),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(app_button(
                                "mobile-ls-seek-back",
                                ButtonVariant::Glass,
                                "快退 10s",
                                move || store.seek_relative(-10_000),
                            ))
                            .child(app_button(
                                "mobile-ls-toggle",
                                ButtonVariant::Primary,
                                move || match store.player_state.get() {
                                    PlayerState::Playing => "暂停",
                                    _ => "播放",
                                },
                                move || store.toggle_play_pause(),
                            ))
                            .child(app_button(
                                "mobile-ls-seek-fwd",
                                ButtonVariant::Glass,
                                "快进 30s",
                                move || store.seek_relative(30_000),
                            )),
                    );
                apply_liquid_glass(bar, GlassKind::Hud, cfg)
            },
        )
}
