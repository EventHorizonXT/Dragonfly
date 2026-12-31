//! Desktop Cinema VOD Player view (spec §2.5):
//! Single persistent native `<video>` stage shared seamlessly across Standard Window,
//! Fullscreen, Mini PiP, Inspector open/close, Subtitle switching, Theme changes, and Window resize
//! — ZERO `AVPlayer` / Media Foundation teardown or rebuffering on any layout transition!

use core_player::PlayerState;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::episode_pill::episode_pill_sized;
use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::media_art::{
    episode_range_label, friendly_line_name, media_art_frame, safe_url_summary,
};
use crate::components::player_panels::{skip_marker_card, subtitle_url_row};
use crate::components::{
    danmaku_panel_section, danmaku_stage_overlay, native_video_surface,
    online_subtitle_search_section, styled_subtitle_overlay_cues, subtitle_style_controls,
};
use crate::design::{
    GlassConfig, GlassKind, Motion, Radius, apply_liquid_glass, is_store_dark,
    segmented_control_full_width,
};
use crate::layouts::desktop::desktop_content_width;
use crate::layouts::tv::focus::episode_range_count;
use crate::router::Route;
use crate::state::AppStore;

#[derive(Clone, Copy, PartialEq)]
struct DesktopVodLayout {
    stage_left: f32,
    stage_top: f32,
    stage_w: f32,
    stage_h: f32,
    stage_radius: f32,
    overlay_inspector: bool,
    inspector_left: f32,
    inspector_h: f32,
}

fn compute_desktop_vod_layout(
    store: AppStore,
    pane_w_sig: Signal<f32>,
    pane_h_sig: Signal<f32>,
) -> DesktopVodLayout {
    let pw = pane_w_sig.get().max(320.0);
    let ph = pane_h_sig.get().max(320.0);
    let is_player_route = store.route.get() == Route::Player;
    let is_fullscreen = is_player_route && store.player_fullscreen.get();
    let is_mini = !is_player_route && store.player_mini_mode.get();

    if is_fullscreen {
        return DesktopVodLayout {
            stage_left: 0.0,
            stage_top: 0.0,
            stage_w: pw,
            stage_h: ph,
            stage_radius: 0.0,
            overlay_inspector: true,
            inspector_left: (pw - 340.0).max(20.0),
            inspector_h: (ph - 248.0).max(260.0),
        };
    }

    if is_mini {
        let w = 320.0f32.min((pw - 32.0).max(200.0));
        let h = 180.0f32.min((ph - 32.0).max(120.0));
        return DesktopVodLayout {
            stage_left: (pw - w - 24.0).max(12.0).round(),
            stage_top: (ph - h - 24.0).max(12.0).round(),
            stage_w: w.round(),
            stage_h: h.round(),
            stage_radius: Radius::CARD,
            overlay_inspector: false,
            inspector_left: 0.0,
            inspector_h: 0.0,
        };
    }

    let inspector_open = store.desktop_player_inspector_open.get();
    let content_w = desktop_content_width(store).min((pw - 48.0).max(240.0));
    let overlay_inspector = inspector_open && content_w <= 780.0;
    let stage_w = if inspector_open && !overlay_inspector {
        (content_w - 336.0).max(320.0)
    } else {
        content_w
    };
    let max_stage_h = (ph - 160.0).clamp(180.0, 900.0);
    let stage_h = (stage_w * 9.0 / 16.0).clamp(180.0, max_stage_h).round();
    let total_w = if inspector_open && !overlay_inspector {
        stage_w + 16.0 + 320.0
    } else {
        stage_w
    };
    let stage_left = ((pw - total_w) * 0.5).max(24.0).round();
    let inspector_left = (stage_left + stage_w + 16.0).round();
    let inspector_h = (ph - 98.0).clamp(240.0, 820.0).round();

    DesktopVodLayout {
        stage_left,
        stage_top: 138.0,
        stage_w: stage_w.round(),
        stage_h,
        stage_radius: Radius::CARD,
        overlay_inspector,
        inspector_left,
        inspector_h,
    }
}

/// Persistent VOD player + mini-PiP host mounted inside the desktop content pane.
/// Survives Standard Window <-> Fullscreen <-> Mini PiP <-> Inspector <-> Resize with ZERO video reload!
pub fn persistent_desktop_vod_host(
    store: AppStore,
    pane_w_sig: Signal<f32>,
    pane_h_sig: Signal<f32>,
) -> impl IntoElement {
    let layout_memo = computed(move || compute_desktop_vod_layout(store, pane_w_sig, pane_h_sig));

    view()
        .absolute()
        .inset_0()
        .z_index(20)
        .pointer_events(PointerEvents::BoxNone)
        // 1. Opaque stage backdrop + windowed top header (ONLY when Route::Player)
        .child(when(
            move || store.route.get() == Route::Player,
            move || {
                view()
                    .absolute()
                    .inset_0()
                    .bg(move || {
                        if store.player_fullscreen.get() {
                            AdaptiveColor::new(rgb(0x000000), rgb(0x000000))
                        } else {
                            theme().background
                        }
                    })
                    .child(when(
                        move || !store.player_fullscreen.get(),
                        move || windowed_header_bar(store, pane_w_sig, pane_h_sig),
                    ))
            },
        ))
        // 2. SINGLE PERSISTENT VIDEO STAGE BOX — NEVER unmounted across Windowed / Fullscreen / Mini / Inspector / Resize!
        .child(
            view()
                .test_id("player-video-stage")
                .absolute()
                .left(move || px(layout_memo.get().stage_left))
                .top(move || px(layout_memo.get().stage_top))
                .w(move || px(layout_memo.get().stage_w))
                .h(move || px(layout_memo.get().stage_h))
                .rounded(move || px(layout_memo.get().stage_radius))
                .border_curve(BorderCurve::Continuous)
                .overflow_hidden()
                .bg(rgb(0x000000))
                .border(move || {
                    px(
                        if store.route.get() == Route::Player && store.player_fullscreen.get() {
                            0.0
                        } else {
                            1.0
                        },
                    )
                })
                .border_color(move || {
                    if store.route.get() == Route::Player && store.player_fullscreen.get() {
                        rgba(0x00000000).to_hsla()
                    } else {
                        rgba(0xffffff1a).to_hsla()
                    }
                })
                .pointer_events(PointerEvents::Auto)
                // Subtle fallback poster backdrop (isolated inside its own small dynamic so title changes NEVER touch video)
                .child(dynamic(move || {
                    if store.route.get() != Route::Player || store.player_fullscreen.get() {
                        return None;
                    }
                    let layout = layout_memo.get();
                    Some(
                        view()
                            .absolute()
                            .inset_0()
                            .opacity(0.42)
                            .pointer_events(PointerEvents::None)
                            .child(media_art_frame(
                                &store.player_title.get(),
                                None,
                                layout.stage_w,
                                layout.stage_h,
                                Radius::CARD,
                                false,
                            )),
                    )
                }))
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .pointer_events(PointerEvents::None)
                        .bg_linear_to_b()
                        .gradient_from(rgba(0x00000044))
                        .gradient_to(rgba(0x000000aa)),
                )
                // THE ONE AND ONLY PERSISTENT NATIVE VIDEO SURFACE
                .child(native_video_surface(store))
                // Real-time Danmaku overlay (scrolling / top / bottom lanes)
                .child(dynamic(move || {
                    if store.route.get() != Route::Player {
                        return None;
                    }
                    let layout = layout_memo.get();
                    let top_pad = if store.player_fullscreen.get() {
                        58.0
                    } else {
                        14.0
                    };
                    danmaku_stage_overlay(store, layout.stage_w, layout.stage_h, top_pad)
                }))
                // Real-time external subtitle overlay honoring full SubtitleStyleConfig
                .child(dynamic(move || {
                    if store.route.get() != Route::Player {
                        return None;
                    }
                    let cues = store.active_subtitle_cues();
                    if cues.is_empty() {
                        return None;
                    }
                    let style = store.subtitle_style.get();
                    let is_fullscreen = store.player_fullscreen.get();
                    let layout = layout_memo.get();
                    let stage_w = layout.stage_w;
                    let stage_h = layout.stage_h;
                    let wrapped_hud = stage_w < 780.0;
                    let has_sources_row = store
                        .active_vod_play_target
                        .with(|d| d.as_ref().is_some_and(|x| x.detail_snapshot.play_sources.len() > 1))
                        && !store.player_is_live.get()
                        && (is_fullscreen || stage_h >= 240.0);
                    // HIG-25: Pass measured (stage_w, stage_h) into styled_subtitle_overlay so
                    // style.bottom_position (+26 high shift), multi-line wrapping, and font scaling
                    // are ALL clamped inside the visible stage bounds!
                    let desired_pad: f32 = if store.desktop_player_hud_visible.get() {
                        match (wrapped_hud, has_sources_row) {
                            (true, true) => 226.0,
                            (true, false) => 192.0,
                            (false, true) => 176.0,
                            (false, false) => 144.0,
                        }
                    } else if is_fullscreen {
                        28.0
                    } else {
                        26.0
                    };
                    let side_pad = if is_fullscreen { 44.0 } else { (stage_w * 0.06).clamp(16.0, 36.0) };
                    let base_size = if is_fullscreen {
                        18.0
                    } else if stage_h < 260.0 {
                        13.5
                    } else {
                        15.5
                    };
                    Some(styled_subtitle_overlay_cues(
                        "desktop-subtitle-overlay",
                        &cues,
                        style,
                        base_size,
                        side_pad,
                        desired_pad,
                        Some((stage_w, stage_h)),
                    ))
                }))
                // Stage click hitbox (placed behind HUD so HUD button clicks never hide HUD)
                .child(when(
                    move || store.route.get() == Route::Player,
                    move || {
                        view()
                            .test_id("desktop-player-stage-hit")
                            .absolute()
                            .inset_0()
                            .cursor_pointer()
                            .on_press(move || {
                                let visible = !store.desktop_player_hud_visible.get_untracked();
                                store.desktop_player_hud_visible.set(visible);
                                if visible {
                                    store.flash_desktop_player_hud(true);
                                }
                            })
                    },
                ))
                // Fullscreen floating top bar
                .child(when(
                    move || {
                        store.route.get() == Route::Player
                            && store.player_fullscreen.get()
                            && store.desktop_player_hud_visible.get()
                    },
                    move || fullscreen_top_bar(store),
                ))
                // Floating Liquid Glass HUD (windowed & fullscreen)
                .child(when(
                    move || {
                        store.route.get() == Route::Player && store.desktop_player_hud_visible.get()
                    },
                    move || {
                        view()
                            .test_id("desktop-player-hud-host")
                            .absolute()
                            .left(move || {
                                px(if store.player_fullscreen.get() {
                                    24.0
                                } else {
                                    14.0
                                })
                            })
                            .right(move || {
                                px(if store.player_fullscreen.get() {
                                    24.0
                                } else {
                                    14.0
                                })
                            })
                            .bottom(move || {
                                px(if store.player_fullscreen.get() {
                                    20.0
                                } else {
                                    14.0
                                })
                            })
                            .items_center()
                            .pointer_events(PointerEvents::BoxNone)
                            .child(
                                view()
                                    .w_full()
                                    .max_w(move || {
                                        let sw = compute_desktop_vod_layout(
                                            store, pane_w_sig, pane_h_sig,
                                        )
                                        .stage_w;
                                        px((sw - 28.0).clamp(260.0, 920.0))
                                    })
                                    .pointer_events(PointerEvents::Auto)
                                    .child(crate::components::player_overlay::player_overlay_with_stage_h(
                                        store,
                                        move || {
                                            compute_desktop_vod_layout(store, pane_w_sig, pane_h_sig)
                                                .stage_h
                                        },
                                    )),
                            )
                    },
                ))
                // Mini-player PiP controls rendered cleanly over the same persistent video surface
                .child(when(
                    move || store.route.get() != Route::Player && store.player_mini_mode.get(),
                    move || mini_player_overlay(store),
                )),
        )
        // 3. Collapsible right Inspector drawer (docked side-by-side on wide windows, overlay on narrow/fullscreen)
        .child(when(
            move || store.route.get() == Route::Player && store.desktop_player_inspector_open.get(),
            move || desktop_inspector_host(store, pane_w_sig, pane_h_sig),
        ))
}

fn fullscreen_top_bar(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .top(px(16.0))
        .left(px(20.0))
        .right(px(20.0))
        .flex_row()
        .justify_between()
        .items_center()
        .pointer_events(PointerEvents::BoxNone)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .pointer_events(PointerEvents::Auto)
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
                        .cursor_pointer()
                        .on_press(move || store.player_fullscreen.set(false))
                        .child(app_icon(AppIcon::ExitFullscreen, 16.0, "#FFFFFF"))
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
}

fn windowed_header_bar(
    store: AppStore,
    pane_w_sig: Signal<f32>,
    pane_h_sig: Signal<f32>,
) -> impl IntoElement {
    dynamic(move || {
        let is_dark = is_store_dark(store);
        let inspector_open = store.desktop_player_inspector_open.get();
        let layout = compute_desktop_vod_layout(store, pane_w_sig, pane_h_sig);

        view()
            .absolute()
            .left(px(layout.stage_left))
            .top(px(78.0))
            .w(px(layout.stage_w))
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
                                    .text_color(move || theme().muted_foreground),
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
                                store.desktop_player_inspector_open.update(|v| *v = !*v)
                            })
                            .child(app_icon(AppIcon::Playlist, 16.0, IconColors::fg(is_dark)))
                            .child(
                                text("选集与参数")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            ),
                    ),
            )
    })
}

fn desktop_inspector_host(
    store: AppStore,
    pane_w_sig: Signal<f32>,
    pane_h_sig: Signal<f32>,
) -> impl IntoElement {
    dynamic(move || {
        let is_fullscreen = store.player_fullscreen.get();
        let layout = compute_desktop_vod_layout(store, pane_w_sig, pane_h_sig);

        if is_fullscreen {
            return view()
                .absolute()
                .top(px(64.0))
                .right(px(20.0))
                .bottom(px(184.0))
                .w(px(320.0))
                .pointer_events(PointerEvents::Auto)
                .child(player_inspector(store, None))
                .into_element();
        }

        if layout.overlay_inspector {
            return view()
                .absolute()
                .inset_0()
                .z_index(35)
                .pt(px(78.0))
                .pb(px(20.0))
                .pr(px(24.0))
                .flex_row()
                .justify_end()
                .bg(rgba(0x00000044))
                .pointer_events(PointerEvents::Auto)
                .on_press(move || store.desktop_player_inspector_open.set(false))
                .child(
                    view()
                        .on_press(|| {})
                        .child(player_inspector(store, Some(layout.inspector_h))),
                )
                .into_element();
        }

        view()
            .absolute()
            .left(px(layout.inspector_left))
            .top(px(78.0))
            .w(px(320.0))
            .h(px(layout.inspector_h))
            .pointer_events(PointerEvents::Auto)
            .child(player_inspector(store, Some(layout.inspector_h)))
            .into_element()
    })
}

fn mini_player_overlay(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let card = view()
            .test_id("desktop-mini-player")
            .absolute()
            .inset_0()
            .p_3()
            .justify_between()
            .rounded(px(Radius::CARD))
            .bg(rgba(0x090b1070))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        text(move || store.player_title.get())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .number_of_lines(1)
                            .flex_1()
                            .text_color(white()),
                    )
                    .child(
                        button()
                            .test_id("btn-mini-close")
                            .accessibility_label("关闭小窗")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(Radius::BADGE))
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || store.stop_mini_player())
                            .child(app_icon(AppIcon::Close, 14.0, "#FFFFFF")),
                    ),
            )
            .child(
                text(move || store.player_subtitle.get())
                    .text_xs()
                    .number_of_lines(1)
                    .text_color(rgba(0xffffffcc)),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        button()
                            .accessibility_label("播放或暂停")
                            .h(px(32.0))
                            .px_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().primary)
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .on_press(move || store.toggle_play_pause())
                            .child(dynamic(move || {
                                let playing =
                                    matches!(store.player_state.get(), PlayerState::Playing);
                                app_icon(
                                    AppIcon::Shared(if playing {
                                        TvIcon::Pause
                                    } else {
                                        TvIcon::Play
                                    }),
                                    14.0,
                                    IconColors::primary_fg(is_dark),
                                )
                            }))
                            .child(
                                text(move || match store.player_state.get() {
                                    PlayerState::Playing => "暂停",
                                    _ => "播放",
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().primary_foreground),
                            ),
                    )
                    .child(
                        button()
                            .test_id("btn-mini-restore")
                            .h(px(32.0))
                            .px_3()
                            .rounded(px(Radius::CONTROL))
                            .bg(rgba(0x161922cc))
                            .border_1()
                            .border_color(rgba(0xffffff2e))
                            .cursor_pointer()
                            .transition_colors()
                            .duration(Motion::dur(Motion::DUR_FAST))
                            .on_press(move || {
                                store.restore_mini_player_to_full_window();
                            })
                            .child(
                                text("恢复窗口")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(white()),
                            ),
                    ),
            );
        apply_liquid_glass(card, GlassKind::Hud, cfg)
    })
}

fn player_inspector(store: AppStore, fixed_height: Option<f32>) -> impl IntoElement {
    dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let (detail, active_flag, active_ep) = store.active_vod_play_target.with(|active| {
            active
                .as_ref()
                .map(|a| {
                    (
                        Some(a.detail_snapshot.clone()),
                        a.play_flag.clone(),
                        a.episode_index,
                    )
                })
                .unwrap_or_else(|| (None, String::new(), 0))
        });
        let active_tab = store.desktop_inspector_tab.get().min(3);
        let sub_count = store.player_subtitles.with(Vec::len);

        let tab_opts = vec![
            (
                "0".to_string(),
                "选集".to_string(),
                "inspector-tab-episodes".to_string(),
            ),
            (
                "1".to_string(),
                if sub_count > 0 {
                    format!("字幕({sub_count})")
                } else {
                    "字幕".to_string()
                },
                "inspector-tab-subtitles".to_string(),
            ),
            (
                "2".to_string(),
                "弹幕".to_string(),
                "inspector-tab-danmaku".to_string(),
            ),
            (
                "3".to_string(),
                "解码".to_string(),
                "inspector-tab-decoder".to_string(),
            ),
        ];

        let base = view()
            .test_id("desktop-player-inspector")
            .w(px(320.0))
            .flex_shrink_0()
            .p(px(14.0))
            .gap(px(12.0))
            .rounded(px(Radius::DOCK));
        let sized = if let Some(h) = fixed_height {
            base.h(px(h))
        } else {
            base.h_full()
        };

        let tab_body = match active_tab {
            1 => {
                // Tab 1: Subtitles (pinned import bar + clean Inset Grouped scrollable track list)
                let subs = store.player_subtitles.get();
                let active_sub = store.player_active_subtitle_index.get();
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(10.0))
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                text(format!("可用字幕轨（{}）", subs.len()))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                button()
                                    .test_id("inspector-sub-local")
                                    .h(px(30.0))
                                    .px_3()
                                    .rounded(px(Radius::BADGE))
                                    .bg(move || theme().accent)
                                    .border_1()
                                    .border_color(move || theme().primary.opacity(0.4))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_press(move || store.pick_local_subtitle_file())
                                    .child(
                                        text("+ 导入本地字幕")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().accent_foreground),
                                    ),
                            ),
                    )
                    .child(subtitle_url_row(store, "inspector", false))
                    .child(
                        scroll().flex_1().min_h(px(0.0)).child(
                            view()
                                .gap(px(10.0))
                                .child(
                                    view()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().muted.opacity(0.75))
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .overflow_hidden()
                                        .child(
                                            button()
                                                .test_id("inspector-sub-off")
                                                .h(px(40.0))
                                                .px_3()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .bg(move || {
                                                    if active_sub.is_none() {
                                                        theme().accent
                                                    } else {
                                                        AdaptiveColor::TRANSPARENT
                                                    }
                                                })
                                                .cursor_pointer()
                                                .on_press(move || store.select_subtitle_track(None))
                                                .child(
                                                    text("关闭字幕")
                                                        .text_xs()
                                                        .font_weight(if active_sub.is_none() {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(move || {
                                                            if active_sub.is_none() {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                )
                                                .child(active_sub.is_none().then(|| {
                                                    app_icon(
                                                        AppIcon::Shared(TvIcon::Check),
                                                        14.0,
                                                        IconColors::primary(is_dark),
                                                    )
                                                })),
                                        )
                                        .children(subs.into_iter().enumerate().map(
                                            move |(idx, sub)| {
                                                let selected = active_sub == Some(idx);
                                                button()
                                                    .test_id(&format!("inspector-sub-{idx}"))
                                                    .h(px(40.0))
                                                    .px_3()
                                                    .border_t_1()
                                                    .border_color(move || {
                                                        theme().border.opacity(0.55)
                                                    })
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .bg(move || {
                                                        if selected {
                                                            theme().accent
                                                        } else {
                                                            AdaptiveColor::TRANSPARENT
                                                        }
                                                    })
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        store.select_subtitle_track(Some(idx))
                                                    })
                                                    .child(
                                                        text(sub.name)
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .text_xs()
                                                            .font_weight(if selected {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .number_of_lines(1)
                                                            .text_color(move || {
                                                                if selected {
                                                                    theme().accent_foreground
                                                                } else {
                                                                    theme().foreground
                                                                }
                                                            }),
                                                    )
                                                    .child(selected.then(|| {
                                                        app_icon(
                                                            AppIcon::Shared(TvIcon::Check),
                                                            14.0,
                                                            IconColors::primary(is_dark),
                                                        )
                                                    }))
                                            },
                                        )),
                                )
                                .child(subtitle_style_controls(store))
                                .child(online_subtitle_search_section(store, "desktop", false)),
                        ),
                    )
                    .into_element()
            }
            2 => {
                // Tab 2: Danmaku Controls & Track Selector
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(danmaku_panel_section(store, "desktop", is_dark, false))
                    .into_element()
            }
            3 => {
                // Tab 3: Engine, Decoder, Auto-PiP & Stream Diagnostics
                let compat = store.player_compat_remux.get();
                let auto_pip = store.auto_pip_enabled.get();
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(
                        view()
                            .gap(px(12.0))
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
                                            .child(
                                                button()
                                                    .test_id("inspector-engine-native")
                                                    .px_3()
                                                    .py(px(6.0))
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
                                                    .on_press(move || {
                                                        store.set_compat_remux_mode(false)
                                                    })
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
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .test_id("inspector-engine-ffmpeg")
                                                    .px_3()
                                                    .py(px(6.0))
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
                                                    .on_press(move || {
                                                        store.set_compat_remux_mode(true)
                                                    })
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
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .test_id("inspector-engine-external")
                                                    .px_3()
                                                    .py(px(6.0))
                                                    .rounded(px(Radius::BADGE))
                                                    .bg(move || theme().card)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        store.open_in_external_player()
                                                    })
                                                    .child(
                                                        text("外部播放")
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                theme().card_foreground
                                                            }),
                                                    ),
                                            ),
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
                                        text(move || {
                                            safe_url_summary(&store.player_stream_url.get(), 42)
                                        })
                                        .test_id("player-stream-url")
                                        .text_xs()
                                        .number_of_lines(2)
                                        .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(skip_marker_card(store, "inspector", false))
                            .child(dynamic(move || {
                                let tracks = store.player_audio_tracks.get();
                                let generation = store.audio_tracks_stream_gen.get();
                                (tracks.len() > 1).then(|| {
                                    view()
                                        .test_id("inspector-audio-tracks")
                                        .gap(px(5.0))
                                        .child(
                                            text("音轨切换")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .children(tracks.into_iter().map(move |track| {
                                            let id = track.id;
                                            let mut label = [track.title.trim(), track.lang.trim()]
                                                .into_iter()
                                                .filter(|s| !s.is_empty())
                                                .collect::<Vec<_>>()
                                                .join(" · ");
                                            if label.is_empty() {
                                                label = format!("音轨 {id}");
                                            }
                                            button()
                                                .test_id(&format!("inspector-audio-{id}"))
                                                .selected(track.selected)
                                                .h(px(36.0))
                                                .px_3()
                                                .rounded(px(Radius::BADGE))
                                                .bg(move || {
                                                    if track.selected {
                                                        theme().accent
                                                    } else {
                                                        theme().card
                                                    }
                                                })
                                                .flex_row()
                                                .items_center()
                                                .cursor_pointer()
                                                .on_press({
                                                    let rendered = track.clone();
                                                    move || {
                                                        store.select_audio_track(
                                                            generation,
                                                            rendered.clone(),
                                                        )
                                                    }
                                                })
                                                .child(
                                                    text(label)
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .number_of_lines(1)
                                                        .text_xs()
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(track.selected.then(|| {
                                                    app_icon(
                                                        AppIcon::Shared(TvIcon::Check),
                                                        14.0,
                                                        IconColors::primary(is_dark),
                                                    )
                                                }))
                                        }))
                                })
                            }))
                            // HIG-59: Only display Auto-PiP preference when host actually supports system PiP
                            .child(store.supports_system_pip().then(|| {
                                button()
                                    .test_id("inspector-auto-pip")
                                    .h(px(36.0))
                                    .px_3()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || {
                                        if auto_pip {
                                            theme().accent
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_press(move || store.set_auto_pip_enabled(!auto_pip))
                                    .child(
                                        text("自动画中画偏好")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(if auto_pip { "已开启" } else { "已关闭" })
                                            .text_xs()
                                            .text_color(move || {
                                                if auto_pip {
                                                    theme().accent_foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    )
                            })),
                    )
                    .into_element()
            }
            _ => {
                // Tab 0: Play Sources + 20-ep Range Tabs + Reverse Sort + 2-col Episode Grid
                let reverse = store.tv_episode_reverse.get();
                let range_idx = store.tv_episode_range_idx.get();
                let rendered_gen = store.player_ui_stream_gen.get();
                let visible_eps = store.visible_player_episodes();
                match detail {
                    Some(det) => {
                        let active_src = det
                            .play_sources
                            .iter()
                            .find(|s| s.flag == active_flag)
                            .or_else(|| det.play_sources.first())
                            .cloned();
                        let total_eps = active_src.as_ref().map(|s| s.episodes.len()).unwrap_or(0);
                        let range_count = episode_range_count(total_eps);
                        let play_flag = active_src
                            .as_ref()
                            .map(|s| s.flag.clone())
                            .unwrap_or_default();

                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .gap(px(10.0))
                            .child((det.play_sources.len() > 1).then(|| {
                                scroll().horizontal().child(
                                    view().flex_row().gap(px(6.0)).children(
                                        det.play_sources.into_iter().enumerate().map(
                                            move |(i, src)| {
                                                let flag = src.flag;
                                                let label = friendly_line_name(&flag, i);
                                                let selected = flag == active_flag;
                                                let click_flag = flag.clone();
                                                button()
                                                    .h(px(30.0))
                                                    .px_3()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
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
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        store
                                                            .switch_player_source_preserve_episode(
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
                                            },
                                        ),
                                    ),
                                )
                            }))
                            .child(
                                view()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        text(format!("选集（共 {total_eps} 集）"))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        button()
                                            .test_id("inspector-ep-sort")
                                            .h(px(28.0))
                                            .px_2()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.0))
                                            .rounded(px(Radius::BADGE))
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .cursor_pointer()
                                            .on_press(move || store.toggle_episode_reverse())
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::SortOrder),
                                                12.0,
                                                IconColors::fg(is_dark),
                                            ))
                                            .child(
                                                text(if reverse { "倒序" } else { "正序" })
                                                    .text_xs()
                                                    .text_color(move || theme().foreground),
                                            ),
                                    ),
                            )
                            .child((range_count > 1).then(|| {
                                scroll().horizontal().child(
                                    view()
                                        .flex_row()
                                        .gap(px(6.0))
                                        .children((0..range_count).map(move |r| {
                                            let lbl = episode_range_label(total_eps, r, reverse);
                                            let active_r = r == range_idx;
                                            button()
                                                .test_id(&format!("inspector-ep-range-{r}"))
                                                .h(px(28.0))
                                                .px_2()
                                                .flex_shrink_0()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(Radius::BADGE))
                                                .bg(move || {
                                                    if active_r {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .border_1()
                                                .border_color(move || {
                                                    if active_r {
                                                        theme().primary.opacity(0.6)
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    store.tv_episode_range_idx.set(r);
                                                })
                                                .child(
                                                    text(lbl)
                                                        .text_xs()
                                                        .tabular_nums()
                                                        .font_weight(if active_r {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(move || {
                                                            if active_r {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                )
                                        })),
                                )
                            }))
                            .child(scroll().flex_1().min_h(px(0.0)).child(
                                view().flex_row().flex_wrap().gap(px(8.0)).children(
                                    visible_eps.into_iter().map(move |(real_idx, ep)| {
                                        let f = play_flag.clone();
                                        episode_pill_sized(
                                            ep,
                                            real_idx,
                                            format!("inspector-ep-{real_idx}"),
                                            real_idx == active_ep,
                                            Some(124.0),
                                            is_dark,
                                            move |ep_idx, _| {
                                                store.play_active_vod_episode(
                                                    rendered_gen,
                                                    f.clone(),
                                                    ep_idx,
                                                );
                                            },
                                        )
                                    }),
                                ),
                            ))
                            .into_element()
                    }
                    None => view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(
                            text("当前为单视频播放，无剧集列表")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element(),
                }
            }
        };

        let panel = sized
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
                            .cursor_pointer()
                            .on_press(move || store.desktop_player_inspector_open.set(false))
                            .child(app_icon(AppIcon::Close, 14.0, IconColors::muted(is_dark))),
                    ),
            )
            .child(segmented_control_full_width(
                tab_opts,
                move || store.desktop_inspector_tab.get().min(3).to_string(),
                move |val| {
                    if let Ok(idx) = val.parse::<u8>() {
                        store.desktop_inspector_tab.set(idx);
                    }
                },
                false,
            ))
            .child(tab_body);

        apply_liquid_glass(panel, GlassKind::Sidebar, cfg)
    })
}
