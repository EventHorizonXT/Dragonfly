//! Desktop Cinema VOD Player view (spec §2.5):
//! clean pure-black 16:9 stage with zero permanent URL / hwdec / shortcut clutter on canvas,
//! floating bottom Liquid Glass HUD (`player_overlay`), fullscreen & mini modes,
//! and optional collapsible right Inspector drawer housing `player-backend-badge` & safe stream summary.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{friendly_line_name, media_art_frame, safe_url_summary};
use crate::components::{native_video_surface, player_overlay};
use crate::design::{GlassConfig, GlassKind, Radius, apply_liquid_glass, is_store_dark};
use crate::layouts::desktop::desktop_content_width;
use crate::state::AppStore;

pub fn player_view(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let is_fullscreen = store.player_fullscreen.get();
        let inspector_open = store.desktop_player_inspector_open.get();
        let is_dark = is_store_dark(store);

        if is_fullscreen {
            return view()
                .relative()
                .flex_1()
                .bg(rgb(0x000000))
                .child(
                    view()
                        .test_id("desktop-player-stage-hit")
                        .relative()
                        .flex_1()
                        .bg(rgb(0x000000))
                        .cursor_pointer()
                        .on_press(move || {
                            let visible = !store.desktop_player_hud_visible.get_untracked();
                            store.desktop_player_hud_visible.set(visible);
                            if visible {
                                store.flash_desktop_player_hud(true);
                            }
                        })
                        .child(
                            view()
                                .test_id("player-video-stage")
                                .absolute()
                                .inset_0()
                                .pointer_events(PointerEvents::None)
                                .child(native_video_surface(store)),
                        )
                        // Real-time external subtitle overlay in fullscreen (lifts cleanly above HUD)
                        .child(dynamic(move || {
                            let line = store.active_subtitle_line()?;
                            let bottom_pad = if store.desktop_player_hud_visible.get() {
                                158.0
                            } else {
                                28.0
                            };
                            Some(
                                view()
                                    .test_id("desktop-subtitle-overlay")
                                    .absolute()
                                    .left(px(44.0))
                                    .right(px(44.0))
                                    .bottom(px(bottom_pad))
                                    .items_center()
                                    .pointer_events(PointerEvents::None)
                                    .child(
                                        view()
                                            .px(px(14.0))
                                            .py(px(6.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0x080b12b8))
                                            .child(
                                                text(line)
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xf8fafc)),
                                            ),
                                    ),
                            )
                        }))
                        .child(when(store.desktop_player_hud_visible, move || {
                            view()
                                .absolute()
                                .top(px(16.0))
                                .left(px(20.0))
                                .right(px(20.0))
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            button()
                                                .test_id("btn-player-back")
                                                .accessibility_label("退出全屏")
                                                .h(px(36.0))
                                                .px_3()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(rgba(0x101116cc))
                                                .border_1()
                                                .border_color(rgba(0xffffff26))
                                                .on_press(move || {
                                                    store.player_fullscreen.set(false)
                                                })
                                                .child(app_icon(
                                                    AppIcon::ExitFullscreen,
                                                    16.0,
                                                    "#FFFFFF",
                                                ))
                                                .child(
                                                    text("退出全屏")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(white()),
                                                ),
                                        )
                                        .child(
                                            text(move || store.player_title.get())
                                                .test_id("player-title")
                                                .text_base()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(white()),
                                        ),
                                )
                                .child(
                                    view()
                                        .px_3()
                                        .py(px(4.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(rgba(0x101116cc))
                                        .border_1()
                                        .border_color(rgba(0xffffff26))
                                        .child(
                                            text("全屏")
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0x7cc0ff)),
                                        ),
                                )
                        })),
                )
                .child(when(store.desktop_player_hud_visible, move || {
                    view()
                        .absolute()
                        .left(px(24.0))
                        .right(px(24.0))
                        .bottom(px(20.0))
                        .items_center()
                        .child(
                            view()
                                .w_full()
                                .max_w(px(920.0))
                                .child(player_overlay(store)),
                        )
                }))
                .child(when(
                    move || inspector_open,
                    move || {
                        view()
                            .absolute()
                            .top(px(64.0))
                            .right(px(20.0))
                            .bottom(px(164.0))
                            .w(px(320.0))
                            .pointer_events(PointerEvents::Auto)
                            .child(scroll().flex_1().child(player_inspector(store)))
                    },
                ))
                .into_element();
        }

        let content_w = desktop_content_width(store);
        let stage_w = if inspector_open && content_w > 780.0 {
            content_w - 336.0
        } else {
            content_w
        };
        let stage_h = (stage_w * 9.0 / 16.0).clamp(320.0, 900.0);

        view()
            .flex_1()
            .flex_row()
            .px(px(24.0))
            .pt(px(78.0))
            .pb(px(20.0))
            .gap(px(16.0))
            .justify_center()
            .child(
                scroll().flex_1().child(
                    view()
                        .w(px(stage_w))
                        .gap(px(12.0))
                        // Top bar (h=48): back, title, subtitle, window state, inspector toggle
                        .child(
                            view()
                                .h(px(48.0))
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .gap(px(12.0))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_row()
                                        .items_center()
                                        .gap(px(12.0))
                                        .child(
                                            button()
                                                .test_id("btn-player-back")
                                                .h(px(36.0))
                                                .px_3()
                                                .flex_shrink_0()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || theme().card)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .cursor_pointer()
                                                .on_press(move || store.go_back())
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::Back),
                                                    16.0,
                                                    IconColors::fg(is_dark),
                                                ))
                                                .child(
                                                    text("返回详情")
                                                        .text_sm()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        )
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap(px(2.0))
                                                .child(
                                                    text(move || store.player_title.get())
                                                        .test_id("player-title")
                                                        .text_base()
                                                        .font_weight(FontWeight::BOLD)
                                                        .number_of_lines(1)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    text(move || store.player_subtitle.get())
                                                        .test_id("player-subtitle")
                                                        .text_xs()
                                                        .number_of_lines(1)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            view()
                                                .px_3()
                                                .py(px(4.0))
                                                .rounded(px(Radius::BADGE))
                                                .bg(move || theme().card)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    text(move || {
                                                        if store.player_mini_mode.get() {
                                                            "小窗"
                                                        } else if store.player_always_on_top.get() {
                                                            "置顶窗口"
                                                        } else {
                                                            "标准窗口"
                                                        }
                                                    })
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().accent_foreground),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .test_id("btn-external-player")
                                                .h(px(36.0))
                                                .px_3()
                                                .flex_shrink_0()
                                                .flex_row()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(6.0))
                                                .overflow_hidden()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || theme().card)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .cursor_pointer()
                                                .on_press(move || store.open_in_external_player())
                                                .child(
                                                    text("外部播放")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .number_of_lines(1)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .accessibility_label("展开或收起检查器")
                                                .h(px(36.0))
                                                .px_3()
                                                .flex_shrink_0()
                                                .flex_row()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(6.0))
                                                .overflow_hidden()
                                                .rounded(px(Radius::CONTROL))
                                                .bg(move || {
                                                    if inspector_open {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
                                                })
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    store
                                                        .desktop_player_inspector_open
                                                        .update(|v| *v = !*v)
                                                })
                                                .child(app_icon(
                                                    AppIcon::Playlist,
                                                    16.0,
                                                    IconColors::fg(is_dark),
                                                ))
                                                .child(
                                                    text("选集与参数")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .number_of_lines(1)
                                                        .text_color(move || theme().foreground),
                                                ),
                                        ),
                                ),
                        )
                        // Clean 16:9 black cinema stage with subtle widescreen poster backdrop
                        .child(
                            view()
                                .relative()
                                .w(px(stage_w))
                                .h(px(stage_h))
                                .rounded(px(Radius::CARD))
                                .border_curve(BorderCurve::Continuous)
                                .overflow_hidden()
                                .bg(rgb(0x000000))
                                .border_1()
                                .border_color(rgba(0xffffff1a))
                                .child(
                                    view()
                                        .test_id("player-video-stage")
                                        .absolute()
                                        .inset_0()
                                        .pointer_events(PointerEvents::None),
                                )
                                .child(
                                    view()
                                        .absolute()
                                        .inset_0()
                                        .opacity(0.42)
                                        .pointer_events(PointerEvents::None)
                                        .child(media_art_frame(
                                            &store.player_title.get(),
                                            None,
                                            stage_w,
                                            stage_h,
                                            Radius::CARD,
                                            false,
                                        )),
                                )
                                .child(
                                    view()
                                        .absolute()
                                        .inset_0()
                                        .pointer_events(PointerEvents::None)
                                        .bg_linear_to_b()
                                        .gradient_from(rgba(0x00000066))
                                        .gradient_to(rgba(0x000000dd)),
                                )
                                // Native hardware video surface renders cleanly above fallback art, behind HUD
                                .child(native_video_surface(store))
                                // Real-time external subtitle overlay (SRT / VTT / ASS)
                                .child(dynamic(move || {
                                    let line = store.active_subtitle_line()?;
                                    let bottom_pad = if store.desktop_player_hud_visible.get() {
                                        158.0
                                    } else {
                                        26.0
                                    };
                                    Some(
                                        view()
                                            .test_id("desktop-subtitle-overlay")
                                            .absolute()
                                            .left(px(36.0))
                                            .right(px(36.0))
                                            .bottom(px(bottom_pad))
                                            .items_center()
                                            .pointer_events(PointerEvents::None)
                                            .child(
                                                view()
                                                    .px(px(14.0))
                                                    .py(px(6.0))
                                                    .rounded(px(8.0))
                                                    .bg(rgba(0x080b12b8))
                                                    .child(
                                                        text(line)
                                                            .text_base()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0xf8fafc)),
                                                    ),
                                            ),
                                    )
                                }))
                                // Stage tap hitbox placed BEHIND HUD host so clicking HUD buttons never toggles HUD off!
                                .child(
                                    view()
                                        .test_id("desktop-player-stage-hit")
                                        .absolute()
                                        .inset_0()
                                        .cursor_pointer()
                                        .on_press(move || {
                                            let visible =
                                                !store.desktop_player_hud_visible.get_untracked();
                                            store.desktop_player_hud_visible.set(visible);
                                            if visible {
                                                store.flash_desktop_player_hud(true);
                                            }
                                        }),
                                )
                                // Floating HUD anchored at bottom of stage (sibling above stage hit layer)
                                .child(when(store.desktop_player_hud_visible, move || {
                                    view()
                                        .test_id("desktop-player-hud-host")
                                        .absolute()
                                        .left(px(14.0))
                                        .right(px(14.0))
                                        .bottom(px(14.0))
                                        .items_center()
                                        .pointer_events(PointerEvents::BoxNone)
                                        .child(
                                            view()
                                                .w_full()
                                                .max_w(px((stage_w - 28.0).min(920.0)))
                                                .pointer_events(PointerEvents::Auto)
                                                .child(player_overlay(store)),
                                        )
                                })),
                        ),
                ),
            )
            // Optional collapsible right Inspector drawer (spec §2.5)
            .child(when(
                move || inspector_open,
                move || player_inspector(store),
            ))
            .into_element()
    })
}

fn player_inspector(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let detail = store.current_detail.get();
        let active_flag = store.selected_play_flag.get();
        let active_ep = store.active_episode_index.get();

        let panel = view()
            .test_id("desktop-player-inspector")
            .w(px(320.0))
            .flex_shrink_0()
            .p(px(16.0))
            .gap(px(14.0))
            .rounded(px(Radius::DOCK))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("剧集与播放参数")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        button()
                            .accessibility_label("关闭检查器")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(Radius::BADGE))
                            .items_center()
                            .justify_center()
                            .on_press(move || store.desktop_player_inspector_open.set(false))
                            .child(app_icon(AppIcon::Close, 14.0, IconColors::muted(is_dark))),
                    ),
            )
            .child(
                view()
                    .p_3()
                    .gap(px(6.0))
                    .rounded(px(Radius::CONTROL))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            format!(
                                "后端引擎：{} · {:.2}×",
                                store.player_backend_name.get(),
                                store.player_rate.get()
                            )
                        })
                        .test_id("player-backend-badge")
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || theme().foreground),
                    )
                    .child(
                        text(move || safe_url_summary(&store.player_stream_url.get(), 42))
                            .test_id("player-stream-url")
                            .text_xs()
                            .number_of_lines(2)
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            // Unified Player Engine & Decoder selector
            .child(
                view()
                    .gap(px(6.0))
                    .child(
                        text("播放器内核与解码")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child({
                                let compat = store.player_compat_remux.get();
                                button()
                                    .test_id("inspector-engine-native")
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || {
                                        if !compat {
                                            theme().primary
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.set_compat_remux_mode(false))
                                    .child(
                                        text("原生硬解")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if !compat {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().card_foreground
                                                }
                                            }),
                                    )
                            })
                            .child({
                                let compat = store.player_compat_remux.get();
                                button()
                                    .test_id("inspector-engine-ffmpeg")
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || {
                                        if compat {
                                            theme().primary
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.set_compat_remux_mode(true))
                                    .child(
                                        text("FFmpeg兼容")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if compat {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().card_foreground
                                                }
                                            }),
                                    )
                            })
                            .child(
                                button()
                                    .test_id("inspector-engine-external")
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.open_in_external_player())
                                    .child(
                                        text("外部播放")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().card_foreground),
                                    ),
                            ),
                    ),
            )
            // External & Local Subtitle selector
            .child(
                view()
                    .gap(px(6.0))
                    .child(
                        text("字幕选择（外挂 / 本地）")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child({
                        let subs = store.player_subtitles.get();
                        let active_sub = store.player_active_subtitle_index.get();
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                button()
                                    .test_id("inspector-sub-off")
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || {
                                        if active_sub.is_none() {
                                            theme().primary
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.select_subtitle_track(None))
                                    .child(
                                        text("关闭")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if active_sub.is_none() {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().card_foreground
                                                }
                                            }),
                                    ),
                            )
                            .children(subs.into_iter().enumerate().map(move |(idx, sub)| {
                                let selected = active_sub == Some(idx);
                                button()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || {
                                        if selected {
                                            theme().primary
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.select_subtitle_track(Some(idx)))
                                    .child(
                                        text(sub.name)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || {
                                                if selected {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().card_foreground
                                                }
                                            }),
                                    )
                            }))
                            .child(
                                button()
                                    .test_id("inspector-sub-local")
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || store.pick_local_subtitle_file())
                                    .child(
                                        text("+ 导入本地字幕")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().accent_foreground),
                                    ),
                            )
                    }),
            )
            .child(detail.map(|det| {
                let active_src = det
                    .play_sources
                    .iter()
                    .find(|s| s.flag == active_flag)
                    .or_else(|| det.play_sources.first())
                    .cloned();
                scroll().flex_1().child(
                    view()
                        .gap(px(12.0))
                        .child(
                            view().flex_row().flex_wrap().gap(px(6.0)).children(
                                det.play_sources
                                    .into_iter()
                                    .enumerate()
                                    .map(move |(i, src)| {
                                        let flag = src.flag;
                                        let label = friendly_line_name(&flag, i);
                                        let selected = flag == active_flag;
                                        let click_flag = flag.clone();
                                        button()
                                            .px_3()
                                            .py(px(5.0))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .rounded(px(Radius::BADGE))
                                            .bg(move || {
                                                if selected {
                                                    theme().primary
                                                } else {
                                                    theme().card
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .on_press(move || {
                                                store.switch_player_source_preserve_episode(
                                                    click_flag.clone(),
                                                );
                                            })
                                            .child(
                                                text(label)
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        if selected {
                                                            theme().primary_foreground
                                                        } else {
                                                            theme().card_foreground
                                                        }
                                                    }),
                                            )
                                    }),
                            ),
                        )
                        .child(active_src.map(|src| {
                            let flag_eps = src.flag;
                            view().flex_row().flex_wrap().gap(px(8.0)).children(
                                src.episodes.into_iter().enumerate().map(move |(idx, ep)| {
                                    let f = flag_eps.clone();
                                    episode_pill_sized(
                                        ep,
                                        idx,
                                        format!("inspector-ep-{idx}"),
                                        idx == active_ep,
                                        Some(134.0),
                                        is_dark,
                                        move |ep_idx, ep_obj| {
                                            store.play_episode(f.clone(), ep_idx, ep_obj);
                                        },
                                    )
                                }),
                            )
                        })),
                )
            }));

        apply_liquid_glass(panel, GlassKind::Sidebar, cfg)
    })
}
