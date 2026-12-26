//! Shared cross-layout player UI panels & stage overlays:
//! - Styled subtitle overlay honoring `SubtitleStyleConfig` (size, font family, bold, color, bg, position)
//! - 60fps-friendly Danmaku overlay honoring `DanmakuSettings` (scroll / top / bottom lanes, opacity, area, speed)
//! - Reusable Subtitle Style controls, In-App Online Subtitle Search panel, and Danmaku controls panel.

use core_model::SubtitleStyleConfig;
use core_player::DanmakuMode;
use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::Radius;
use crate::state::AppStore;

/// Renders the active external subtitle line using the user's persisted `SubtitleStyleConfig`.
pub fn styled_subtitle_overlay(
    test_id: &'static str,
    line: String,
    style: SubtitleStyleConfig,
    base_size_px: f32,
    side_pad: f32,
    bottom_base: f32,
) -> AnyElement {
    let font_px = match style.size_preset {
        0 => (base_size_px * 0.85).round(),
        2 => (base_size_px * 1.22).round(),
        3 => (base_size_px * 1.42).round(),
        _ => base_size_px.round(),
    };
    let font_fam = match style.font_family {
        1 => "serif",
        2 => "monospace",
        _ => "sans-serif",
    };
    let weight = if style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let bg_color = match style.bg_opacity {
        0 => rgba(0x00000000),
        2 => rgba(0x05070ae8),
        _ => rgba(0x080b12bd),
    };
    let border_col = if style.bg_opacity == 0 {
        rgba(0x00000000)
    } else {
        rgba(0xffffff18)
    };
    // M08: Render actual glyph outline / drop shadow via `TextShadow` instead of mutating box border!
    let glyph_shadows: Vec<nsh_core::TextShadow> = match style.edge_style {
        // 1 = Crisp 4-direction glyph outline (stroke emulation)
        1 => {
            let stroke = nsh_core::Color::rgba(0, 0, 0, 235);
            vec![
                nsh_core::TextShadow {
                    color: stroke,
                    offset_x: px(-1.2),
                    offset_y: px(0.0),
                    radius: px(0.8),
                },
                nsh_core::TextShadow {
                    color: stroke,
                    offset_x: px(1.2),
                    offset_y: px(0.0),
                    radius: px(0.8),
                },
                nsh_core::TextShadow {
                    color: stroke,
                    offset_x: px(0.0),
                    offset_y: px(-1.2),
                    radius: px(0.8),
                },
                nsh_core::TextShadow {
                    color: stroke,
                    offset_x: px(0.0),
                    offset_y: px(1.2),
                    radius: px(0.8),
                },
            ]
        }
        // 2 = Soft cinema drop shadow
        2 => vec![nsh_core::TextShadow {
            color: nsh_core::Color::rgba(0, 0, 0, 215),
            offset_x: px(0.0),
            offset_y: px(2.0),
            radius: px(4.0),
        }],
        // 0 = Subtle legibility shadow when transparent background is selected, else none
        _ => {
            if style.bg_opacity == 0 {
                vec![nsh_core::TextShadow {
                    color: nsh_core::Color::rgba(0, 0, 0, 180),
                    offset_x: px(0.0),
                    offset_y: px(1.0),
                    radius: px(2.5),
                }]
            } else {
                Vec::new()
            }
        }
    };
    let pos_shift = match style.bottom_position {
        0 => -10.0,
        2 => 26.0,
        _ => 0.0,
    };
    let bottom_off = (bottom_base + pos_shift).max(8.0);
    let pad_x = if base_size_px >= 15.0 { 14.0 } else { 10.0 };
    let pad_y = if base_size_px >= 15.0 { 6.0 } else { 4.0 };
    let rad = if base_size_px >= 15.0 { 8.0 } else { 6.0 };

    let mut label = text(line)
        .text_size(px(font_px))
        .font_family(font_fam)
        .font_weight(weight)
        .text_color(rgb(style.text_color_rgb));
    if !glyph_shadows.is_empty() {
        label = label.text_shadow(glyph_shadows);
    }

    view()
        .test_id(test_id)
        .absolute()
        .left(px(side_pad))
        .right(px(side_pad))
        .bottom(px(bottom_off))
        .items_center()
        .pointer_events(PointerEvents::None)
        .child(
            view()
                .px(px(pad_x))
                .py(px(pad_y))
                .rounded(px(rad))
                .bg(bg_color)
                .border_1()
                .border_color(border_col)
                .child(label),
        )
        .into_element()
}

/// Renders active bullet-comments (scrolling / top / bottom) over the video stage.
pub fn danmaku_stage_overlay(
    store: AppStore,
    stage_w: f32,
    stage_h: f32,
    top_pad: f32,
) -> Option<AnyElement> {
    let settings = store.danmaku_settings.get();
    if !settings.enabled {
        return None;
    }
    let pos_ms = store.interpolated_danmaku_position_ms();
    let items = store.active_danmaku_items_at(pos_ms);
    if items.is_empty() {
        return None;
    }
    let font_px = (14.5 * settings.font_scale.clamp(0.75, 1.5)).round();
    let lane_h = (font_px * 1.55).max(22.0);
    let bottom_pad = 58.0f32;
    let available_stage_h = (stage_h - top_pad - bottom_pad).max(lane_h);
    let usable_h = (available_stage_h * settings.area_fraction.clamp(0.25, 0.85))
        .clamp(lane_h, available_stage_h);
    let total_lanes = ((usable_h / lane_h).floor() as usize).clamp(1, 10);
    let scroll_dur_ms = (8000.0 / settings.speed_scale.clamp(0.7, 1.5)).max(2400.0);
    let opacity = settings.opacity.clamp(0.25, 1.0);

    // M10: Unified physical lane occupancy across Scroll, Top, and Bottom modes so top/bottom
    // pinned comments NEVER share y-coordinates with scrolling comments or clamp onto each other!
    let mut lane_occupied: Vec<Vec<(f32, f32)>> = vec![Vec::new(); total_lanes];
    let mut placed: Vec<AnyElement> = Vec::with_capacity(items.len());
    let text_shadow_layer = [nsh_core::TextShadow {
        color: nsh_core::Color::rgba(0, 0, 0, 210),
        offset_x: px(0.0),
        offset_y: px(1.0),
        radius: px(2.0),
    }];

    for (_idx, dm) in items {
        let elapsed = pos_ms.saturating_sub(dm.time_ms) as f32;
        let est_w = dm
            .text
            .chars()
            .map(|c| if c.is_ascii() { font_px * 0.6 } else { font_px * 1.05 })
            .sum::<f32>()
            + 20.0;
        let pill = view()
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .bg(rgba(0x00000052))
            .opacity(opacity)
            .child(
                text(dm.text)
                    .text_size(px(font_px))
                    .font_weight(FontWeight::SEMIBOLD)
                    .number_of_lines(1)
                    .text_color(rgb(dm.color))
                    .text_shadow(text_shadow_layer),
            );

        match dm.mode {
            DanmakuMode::Scroll => {
                let travel = stage_w + est_w;
                let frac = (elapsed / scroll_dur_ms).clamp(0.0, 1.05);
                let x = stage_w - frac * travel;
                let x_right = x + est_w + 24.0;
                if let Some((lane, spans)) = lane_occupied.iter_mut().enumerate().find(|(_, spans)| {
                    spans.iter().all(|&(l, r)| x_right <= l || x >= r)
                }) {
                    spans.push((x, x_right));
                    let y = top_pad + lane as f32 * lane_h;
                    placed.push(
                        view()
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .pointer_events(PointerEvents::None)
                            .child(pill)
                            .into_element(),
                    );
                }
            }
            DanmakuMode::Top => {
                let cx_left = ((stage_w - est_w) * 0.5).max(0.0);
                let cx_right = (cx_left + est_w + 16.0).min(stage_w);
                if let Some((lane, spans)) = lane_occupied
                    .iter_mut()
                    .enumerate()
                    .take(total_lanes.min(4))
                    .find(|(_, spans)| spans.iter().all(|&(l, r)| cx_right <= l || cx_left >= r))
                {
                    spans.push((0.0, stage_w));
                    let y = top_pad + lane as f32 * lane_h;
                    placed.push(
                        view()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(y))
                            .items_center()
                            .pointer_events(PointerEvents::None)
                            .child(pill)
                            .into_element(),
                    );
                }
            }
            DanmakuMode::Bottom => {
                // Allocate from the lowest free physical lane upwards so bottom comments never
                // overlap scrolling/top lanes and never clamp onto the same y-coordinate!
                let bottom_limit = total_lanes.min(3);
                if let Some((lane, spans)) = lane_occupied
                    .iter_mut()
                    .enumerate()
                    .rev()
                    .take(bottom_limit)
                    .find(|(_, spans)| spans.is_empty())
                {
                    spans.push((0.0, stage_w));
                    let y = top_pad + lane as f32 * lane_h;
                    placed.push(
                        view()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(y))
                            .items_center()
                            .pointer_events(PointerEvents::None)
                            .child(pill)
                            .into_element(),
                    );
                }
            }
        }
    }

    if placed.is_empty() {
        return None;
    }

    Some(
        view()
            .test_id("danmaku-overlay")
            .absolute()
            .inset_0()
            .overflow_hidden()
            .pointer_events(PointerEvents::None)
            .children(placed)
            .into_element(),
    )
}

/// Compact persisted Subtitle Style + Timing Sync controls shared across Mobile & Desktop.
pub fn subtitle_style_controls(store: AppStore) -> AnyElement {
    let style = store.subtitle_style.get();
    let colors: [(u32, &str); 5] = [
        (0xF8FAFC, "纯白"),
        (0xFFE066, "暖黄"),
        (0x7DD3FC, "天蓝"),
        (0x86EFAC, "薄荷"),
        (0xFBCFE8, "淡粉"),
    ];

    view()
        .p(px(10.0))
        .gap(px(8.0))
        .rounded(px(Radius::CONTROL))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text("字幕格式与样式")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        // Size row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("字号")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view().flex_1().flex_row().gap(px(4.0)).children(
                        [(0u8, "小"), (1, "标准"), (2, "大"), (3, "超大")]
                            .into_iter()
                            .map(move |(val, lbl)| {
                                let active = style.size_preset == val;
                                compact_option_chip(lbl, active, move || {
                                    let mut next = style;
                                    next.size_preset = val;
                                    store.set_subtitle_style(next);
                                })
                            }),
                    ),
                ),
        )
        // Font family + Bold row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("字体")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children([(0u8, "黑体"), (1, "宋体"), (2, "等宽")].into_iter().map(
                            move |(val, lbl)| {
                                let active = style.font_family == val;
                                compact_option_chip(lbl, active, move || {
                                    let mut next = style;
                                    next.font_family = val;
                                    store.set_subtitle_style(next);
                                })
                            },
                        ))
                        .child({
                            let is_bold = style.bold;
                            compact_option_chip("粗体", is_bold, move || {
                                let mut next = style;
                                next.bold = !next.bold;
                                store.set_subtitle_style(next);
                            })
                        }),
                ),
        )
        // Text color swatches row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("颜色")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(colors.into_iter().map(move |(hex, lbl)| {
                            let active = style.text_color_rgb == hex;
                            button()
                                .accessibility_label(lbl)
                                .h(px(26.0))
                                .px(px(8.0))
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .rounded(px(Radius::PILL))
                                .bg(move || {
                                    if active {
                                        theme().accent
                                    } else {
                                        theme().muted
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if active {
                                        theme().primary
                                    } else {
                                        theme().border
                                    }
                                })
                                .cursor_pointer()
                                .on_press(move || {
                                    let mut next = style;
                                    next.text_color_rgb = hex;
                                    store.set_subtitle_style(next);
                                })
                                .child(
                                    view()
                                        .w(px(10.0))
                                        .h(px(10.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(rgb(hex))
                                        .border_1()
                                        .border_color(rgba(0x00000055)),
                                )
                                .child(
                                    text(lbl)
                                        .text_size(px(11.0))
                                        .text_color(move || theme().foreground),
                                )
                        })),
                ),
        )
        // Background opacity row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("背景")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view().flex_1().flex_row().gap(px(4.0)).children(
                        [(0u8, "透明"), (1, "半透"), (2, "深黑")].into_iter().map(
                            move |(val, lbl)| {
                                let active = style.bg_opacity == val;
                                compact_option_chip(lbl, active, move || {
                                    let mut next = style;
                                    next.bg_opacity = val;
                                    store.set_subtitle_style(next);
                                })
                            },
                        ),
                    ),
                ),
        )
        // Vertical position row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("位置")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view().flex_1().flex_row().gap(px(4.0)).children(
                        [(0u8, "偏低"), (1, "标准"), (2, "偏高")].into_iter().map(
                            move |(val, lbl)| {
                                let active = style.bottom_position == val;
                                compact_option_chip(lbl, active, move || {
                                    let mut next = style;
                                    next.bottom_position = val;
                                    store.set_subtitle_style(next);
                                })
                            },
                        ),
                    ),
                ),
        )
        // Timing offset row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text("同步")
                        .w(px(34.0))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(compact_option_chip("-0.5s", false, move || {
                    store.adjust_subtitle_offset_ms(-500);
                }))
                .child(
                    button()
                        .flex_1()
                        .h(px(28.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().muted)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_press(move || store.reset_subtitle_offset())
                        .child(
                            text(format!("{:+.1}s", style.offset_ms as f64 / 1000.0))
                                .text_xs()
                                .tabular_nums()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(compact_option_chip("+0.5s", false, move || {
                    store.adjust_subtitle_offset_ms(500);
                })),
        )
        .into_element()
}

/// Reusable In-App Online Subtitle Search panel (OpenSubtitles REST + SubtitleCat).
pub fn online_subtitle_search_section(store: AppStore, id_prefix: &'static str) -> AnyElement {
    let loading = store.online_subtitle_loading.get();
    let error = store.online_subtitle_error.get();
    let results = store.online_subtitle_results.get();

    view()
        .p(px(10.0))
        .gap(px(8.0))
        .rounded(px(Radius::CONTROL))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text("在线搜索字幕（OpenSubtitles / SubtitleCat）")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    input()
                        .test_id(&format!("{id_prefix}-online-sub-input"))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(34.0))
                        .px(px(10.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store.online_subtitle_query)
                        .on_change(move |v: &str| store.online_subtitle_query.set(v.to_string()))
                        .on_submit(move |v: &str| store.search_online_subtitles(v.to_string()))
                        .placeholder("输入片名 / 英文名...")
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .test_id(&format!("{id_prefix}-online-sub-btn"))
                        .h(px(34.0))
                        .px(px(12.0))
                        .flex_shrink_0()
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().primary)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_press(move || {
                            let q = store.online_subtitle_query.get_untracked();
                            store.search_online_subtitles(q);
                        })
                        .child(
                            text(if loading { "搜索中" } else { "搜索" })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().primary_foreground),
                        ),
                ),
        )
        .child(error.map(|err| {
            let is_failure = err.starts_with("搜索失败");
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    text(err)
                        .flex_1()
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(is_failure.then(|| {
                    button()
                        .test_id(&format!("{id_prefix}-online-sub-retry"))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().accent)
                        .cursor_pointer()
                        .on_press(move || {
                            let q = store.online_subtitle_query.get_untracked();
                            store.search_online_subtitles(q);
                        })
                        .child(
                            text("重试")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().accent_foreground),
                        )
                }))
        }))
        .child((!results.is_empty()).then(|| {
            view()
                .gap(px(4.0))
                .children(
                    results
                        .into_iter()
                        .take(12)
                        .enumerate()
                        .map(move |(i, item)| {
                            let click_item = item.clone();
                            let meta =
                                format!("{} · {} · {}", item.language, item.format, item.source);
                            button()
                                .test_id(&format!("{id_prefix}-online-sub-hit-{i}"))
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(Radius::BADGE))
                                .bg(move || theme().muted)
                                .border_1()
                                .border_color(move || theme().border)
                                .cursor_pointer()
                                .on_press(move || store.apply_online_subtitle(click_item.clone()))
                                .child(
                                    view()
                                        .gap(px(2.0))
                                        .child(
                                            text(item.title)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(meta)
                                                .text_size(px(10.5))
                                                .number_of_lines(1)
                                                .text_color(move || theme().accent_foreground),
                                        ),
                                )
                        }),
                )
        }))
        .into_element()
}

/// Reusable Danmaku settings, track picker & custom URL loader panel.
pub fn danmaku_panel_section(
    store: AppStore,
    id_prefix: &'static str,
    is_dark: bool,
) -> AnyElement {
    let settings = store.danmaku_settings.get();
    let sources = store.player_danmaku_sources.get();
    let active_idx = store.player_active_danmaku_index.get();
    let loaded_count = store.player_danmaku_comments.with(Vec::len);

    view()
        .gap(px(10.0))
        // Master toggle + loaded count
        .child(
            button()
                .test_id(&format!("{id_prefix}-danmaku-toggle"))
                .h(px(38.0))
                .px(px(12.0))
                .rounded(px(Radius::CONTROL))
                .bg(move || {
                    if settings.enabled {
                        theme().primary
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
                .on_press(move || store.toggle_danmaku())
                .child(
                    text(if settings.enabled {
                        "弹幕显示：已开启"
                    } else {
                        "弹幕显示：已关闭"
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if settings.enabled {
                            theme().primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
                )
                .child(
                    text(format!("{loaded_count} 条"))
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || {
                            if settings.enabled {
                                theme().primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        // Danmaku source list
        .child(
            view()
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .overflow_hidden()
                .child(
                    button()
                        .h(px(38.0))
                        .px_3()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .bg(move || {
                            if active_idx.is_none() {
                                theme().accent
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .cursor_pointer()
                        .on_press(move || store.select_danmaku_source(None))
                        .child(
                            text(if sources.is_empty() {
                                "当前源未提供弹幕轨（可在下方粘贴链接）"
                            } else {
                                "不使用弹幕轨"
                            })
                            .text_xs()
                            .text_color(move || theme().foreground),
                        )
                        .child(active_idx.is_none().then(|| {
                            app_icon(
                                AppIcon::Shared(TvIcon::Check),
                                13.0,
                                IconColors::primary(is_dark),
                            )
                        })),
                )
                .children(sources.into_iter().enumerate().map(move |(idx, src)| {
                    let selected = active_idx == Some(idx);
                    button()
                        .h(px(38.0))
                        .px_3()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .bg(move || {
                            if selected {
                                theme().accent
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .cursor_pointer()
                        .on_press(move || store.select_danmaku_source(Some(idx)))
                        .child(
                            text(src.name)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_xs()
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
                                13.0,
                                IconColors::primary(is_dark),
                            )
                        }))
                })),
        )
        // Custom Danmaku URL input
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    input()
                        .test_id(&format!("{id_prefix}-danmaku-url-input"))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(34.0))
                        .px(px(10.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store.custom_danmaku_url_draft)
                        .on_change(move |v: &str| store.custom_danmaku_url_draft.set(v.to_string()))
                        .on_submit(move |v: &str| store.add_custom_danmaku_url(v.to_string()))
                        .placeholder("粘贴 XML / JSON 弹幕 URL...")
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .h(px(34.0))
                        .px(px(12.0))
                        .flex_shrink_0()
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_press(move || {
                            let url = store.custom_danmaku_url_draft.get_untracked();
                            store.add_custom_danmaku_url(url);
                        })
                        .child(
                            text("加载")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
        // Display parameter presets
        .child(
            view()
                .p(px(10.0))
                .gap(px(8.0))
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            text("透明")
                                .w(px(34.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view().flex_1().flex_row().gap(px(4.0)).children(
                                [
                                    (0.40f32, "40%"),
                                    (0.70, "70%"),
                                    (0.85, "85%"),
                                    (1.0, "100%"),
                                ]
                                .into_iter()
                                .map(move |(val, lbl)| {
                                    let active = (settings.opacity - val).abs() < 0.06;
                                    compact_option_chip(lbl, active, move || {
                                        let mut next = settings;
                                        next.opacity = val;
                                        store.set_danmaku_settings(next);
                                    })
                                }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            text("字号")
                                .w(px(34.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view().flex_1().flex_row().gap(px(4.0)).children(
                                [(0.82f32, "小"), (1.0, "标准"), (1.25, "大")]
                                    .into_iter()
                                    .map(move |(val, lbl)| {
                                        let active = (settings.font_scale - val).abs() < 0.08;
                                        compact_option_chip(lbl, active, move || {
                                            let mut next = settings;
                                            next.font_scale = val;
                                            store.set_danmaku_settings(next);
                                        })
                                    }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            text("区域")
                                .w(px(34.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view().flex_1().flex_row().gap(px(4.0)).children(
                                [(0.25f32, "1/4屏"), (0.50, "半屏"), (0.75, "3/4屏")]
                                    .into_iter()
                                    .map(move |(val, lbl)| {
                                        let active = (settings.area_fraction - val).abs() < 0.08;
                                        compact_option_chip(lbl, active, move || {
                                            let mut next = settings;
                                            next.area_fraction = val;
                                            store.set_danmaku_settings(next);
                                        })
                                    }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            text("速度")
                                .w(px(34.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view().flex_1().flex_row().gap(px(4.0)).children(
                                [(0.78f32, "慢"), (1.0, "标准"), (1.30, "快")]
                                    .into_iter()
                                    .map(move |(val, lbl)| {
                                        let active = (settings.speed_scale - val).abs() < 0.1;
                                        compact_option_chip(lbl, active, move || {
                                            let mut next = settings;
                                            next.speed_scale = val;
                                            store.set_danmaku_settings(next);
                                        })
                                    }),
                            ),
                        ),
                ),
        )
        .into_element()
}

fn compact_option_chip(
    label: &'static str,
    active: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(Radius::BADGE))
        .bg(move || {
            if active {
                theme().accent
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || {
            if active {
                theme().primary
            } else {
                theme().border
            }
        })
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(move || {
                    if active {
                        theme().accent_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}
