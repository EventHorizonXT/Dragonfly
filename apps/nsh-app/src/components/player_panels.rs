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

fn wrap_subtitle_lines(line: &str, avail_w: f32, font_px: f32) -> Vec<String> {
    let safe_w = avail_w.max(60.0);
    let safe_font = font_px.max(10.0);
    let mut wrapped: Vec<String> = Vec::new();
    for seg in line.lines() {
        if seg.is_empty() {
            wrapped.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        for ch in seg.chars() {
            let cw = if ch.is_ascii() { 0.62 } else { 1.05 } * safe_font;
            if !cur.is_empty() && cur_w + cw > safe_w {
                wrapped.push(std::mem::take(&mut cur));
                cur_w = 0.0;
            }
            cur.push(ch);
            cur_w += cw;
        }
        if !cur.is_empty() {
            wrapped.push(cur);
        }
    }
    wrapped
}

/// HIG-25 + R4-HIG-06: Wraps `line` into visual lines for `(avail_w, font_px)` without loss and
/// slices into time-paged windows of at most `max_lines` using `cue_progress` (`0.0..=1.0`).
/// Guarantees that multi-line cues exceeding compact stage heights (e.g. 11 lines on a 180px stage
/// or 8 lines on a 400×280 TV with OSD open) never silently truncate trailing dialogue.
pub fn paginate_subtitle_text(
    line: &str,
    max_lines: usize,
    avail_w: f32,
    font_px: f32,
    cue_progress: f32,
) -> (String, usize) {
    let cap = max_lines.max(1);
    let wrapped = wrap_subtitle_lines(line, avail_w, font_px);
    if wrapped.is_empty() {
        return (String::new(), 0);
    }
    if wrapped.len() <= cap {
        let count = wrapped.len();
        return (wrapped.join("\n"), count);
    }
    let page_count = wrapped.len().div_ceil(cap);
    let p = cue_progress.clamp(0.0, 1.0);
    let page_idx = ((p * page_count as f32).floor() as usize).min(page_count - 1);
    let start = page_idx * cap;
    let end = (start + cap).min(wrapped.len());
    let slice = &wrapped[start..end];
    (slice.join("\n"), slice.len())
}

/// R5-HIG-07: Paginates overlapping subtitle cues independently with shortest-duration priority
/// so a short 1-2s cue (e.g. Cue B) is ALWAYS reserved at least 1 line and NEVER starved by a
/// concurrent 10-line long cue (e.g. Cue A), while each long cue paginates over its own timeline.
pub fn compose_paginated_subtitles(
    cues: &[core_player::ActiveSubtitleCue],
    max_lines: usize,
    avail_w: f32,
    font_px: f32,
) -> (String, usize) {
    if cues.is_empty() {
        return (String::new(), 0);
    }
    if cues.len() == 1 {
        return paginate_subtitle_text(
            &cues[0].text,
            max_lines,
            avail_w,
            font_px,
            cues[0].progress,
        );
    }
    let cap = max_lines.max(1);
    let wrapped_per_cue: Vec<Vec<String>> = cues
        .iter()
        .map(|c| wrap_subtitle_lines(&c.text, avail_w, font_px))
        .collect();
    let total_lines: usize = wrapped_per_cue.iter().map(Vec::len).sum();
    if total_lines <= cap {
        let joined = wrapped_per_cue
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        return (joined, total_lines);
    }

    // R5-HIG-07: Allocate lines tier-by-tier in shortest-duration priority order against the ACTUAL
    // `remaining` line budget. Whenever a priority tier has more cues than remaining lines
    // (`tier.len() > remaining`), partition THAT contended tier into `num_slots = ceil(tier.len() / remaining)`
    // equal slices across the shared overlap window of ALL active non-empty cues (including higher-priority
    // shorter cues that created the contention!), rescaling `local_p ∈ [0, 1)` inside each active slot
    // so EVERY line of EVERY multi-line cue in that tier receives a full visible display window!
    let mut non_empty_order: Vec<usize> = (0..cues.len())
        .filter(|&i| !wrapped_per_cue[i].is_empty())
        .collect();
    non_empty_order.sort_by(|&a, &b| {
        cues[a]
            .duration_ms
            .cmp(&cues[b].duration_ms)
            .then_with(|| cues[b].start_ms.cmp(&cues[a].start_ms))
            .then_with(|| a.cmp(&b))
    });

    let mut effective_progress: Vec<f32> =
        cues.iter().map(|c| c.progress.clamp(0.0, 1.0)).collect();
    let mut budgets = vec![0usize; cues.len()];
    let mut remaining = cap;
    let mut pass2_priority: Vec<usize> = Vec::with_capacity(non_empty_order.len());

    // Compute shared overlap window of ALL active non-empty cues so contended lower-priority tiers
    // finish cycling ALL lines before higher-priority cues end, while clamping slot count against
    // `MIN_SLOT_MS = 600ms` so brief urgent cues NEVER shrink below a 250ms / 2x-speed (500ms) tick!
    let (active_overlap_p, overlap_ms) = if let Some(&ref_idx) = non_empty_order.first() {
        let ref_cue = &cues[ref_idx];
        let now_ms = ref_cue.start_ms as f64
            + ref_cue.progress.clamp(0.0, 1.0) as f64 * ref_cue.duration_ms as f64;
        let overlap_start = non_empty_order
            .iter()
            .map(|&i| cues[i].start_ms)
            .max()
            .unwrap_or(ref_cue.start_ms) as f64;
        let overlap_end = non_empty_order
            .iter()
            .map(|&i| cues[i].start_ms.saturating_add(cues[i].duration_ms))
            .min()
            .unwrap_or(ref_cue.start_ms.saturating_add(ref_cue.duration_ms))
            as f64;
        if overlap_end > overlap_start {
            (
                ((now_ms - overlap_start) / (overlap_end - overlap_start)).clamp(0.0, 0.9999)
                    as f32,
                overlap_end - overlap_start,
            )
        } else {
            (ref_cue.progress.clamp(0.0, 0.9999), 0.0)
        }
    } else {
        (0.0, 0.0)
    };

    // Pass 1: When all active non-empty cues fit (`len <= cap`), every cue gets >= 1 line with
    // surplus distributed shortest-first. When `len > cap` (true line contention across ANY mix
    // of durations), enforce `MIN_SLOT_MS = 600ms` per time slot so that:
    // - When `overlap_ms` is long enough (e.g. C 0..5s + A 0..8s @ cap=1), ALL active cues share
    //   `num_slots = ceil(len / cap)` equal slices >= 600ms each with slot-local `local_p`.
    // - When `overlap_ms` is short (e.g. S 1010..1910ms over three 0..10s long cues @ cap=1),
    //   only the `max_safe_slots * cap` most urgent (shortest-duration) cues rotate during the
    //   brief overlap so `S` gets a >= 600ms window guaranteed to hit 250ms & 2x (500ms) ticks at
    //   EVERY start phase, while the longer cues display before and after `S`!
    if non_empty_order.len() <= cap {
        for &idx in &non_empty_order {
            budgets[idx] = 1;
            remaining -= 1;
            pass2_priority.push(idx);
        }
    } else {
        const MIN_SLOT_MS: f64 = 600.0;
        let ideal_slots = non_empty_order.len().div_ceil(cap);
        let max_safe_slots = (overlap_ms / MIN_SLOT_MS).floor().max(1.0) as usize;
        let num_slots = ideal_slots.min(max_safe_slots);
        let eligible_len = (num_slots * cap).min(non_empty_order.len());
        let scaled = active_overlap_p * num_slots as f32;
        let slot = (scaled.floor() as usize).min(num_slots - 1);
        let local_p = (scaled - slot as f32).clamp(0.0, 0.9999);
        let slot_start = slot * cap;
        let slot_end = (slot_start + cap).min(eligible_len);
        for &idx in &non_empty_order[slot_start..slot_end] {
            effective_progress[idx] = local_p;
            budgets[idx] = 1;
            remaining -= 1;
            pass2_priority.push(idx);
        }
    }

    // Pass 2: Distribute any remaining capacity to prioritized active cues up to their line count.
    for &idx in &pass2_priority {
        if remaining == 0 {
            break;
        }
        let need = wrapped_per_cue[idx].len().saturating_sub(budgets[idx]);
        let give = need.min(remaining);
        budgets[idx] += give;
        remaining -= give;
    }

    let mut out_lines: Vec<String> = Vec::with_capacity(cap);
    for idx in 0..cues.len() {
        let budget = budgets[idx];
        if budget == 0 {
            continue;
        }
        let lines = &wrapped_per_cue[idx];
        if lines.len() <= budget {
            out_lines.extend(lines.iter().cloned());
        } else {
            let page_count = lines.len().div_ceil(budget);
            let p = effective_progress[idx].clamp(0.0, 1.0);
            let page_idx = ((p * page_count as f32).floor() as usize).min(page_count - 1);
            let start = page_idx * budget;
            let end = (start + budget).min(lines.len());
            out_lines.extend(lines[start..end].iter().cloned());
        }
    }
    let count = out_lines.len();
    (out_lines.join("\n"), count)
}

/// Renders the active external subtitle line using the user's persisted `SubtitleStyleConfig`.
pub fn styled_subtitle_overlay(
    test_id: &'static str,
    line: String,
    style: SubtitleStyleConfig,
    base_size_px: f32,
    side_pad: f32,
    bottom_base: f32,
    stage_bounds: Option<(f32, f32)>,
) -> AnyElement {
    styled_subtitle_overlay_timed(
        test_id,
        line,
        0.0,
        style,
        base_size_px,
        side_pad,
        bottom_base,
        stage_bounds,
    )
}

/// HIG-25: Time-aware subtitle overlay delegating to `styled_subtitle_overlay_cues`.
#[allow(clippy::too_many_arguments)]
pub fn styled_subtitle_overlay_timed(
    test_id: &'static str,
    line: String,
    cue_progress: f32,
    style: SubtitleStyleConfig,
    base_size_px: f32,
    side_pad: f32,
    bottom_base: f32,
    stage_bounds: Option<(f32, f32)>,
) -> AnyElement {
    styled_subtitle_overlay_cues(
        test_id,
        &[core_player::ActiveSubtitleCue {
            text: line,
            start_ms: 0,
            duration_ms: 1_000,
            progress: cue_progress,
        }],
        style,
        base_size_px,
        side_pad,
        bottom_base,
        stage_bounds,
    )
}

/// HIG-25 + R5-HIG-07: Multi-cue subtitle overlay that scales font proportionally on short stages
/// AND paginates overlapping cues independently by each cue's own duration & progress so short cues
/// are never starved by concurrent long cues!
#[allow(clippy::too_many_arguments)]
pub fn styled_subtitle_overlay_cues(
    test_id: &'static str,
    cues: &[core_player::ActiveSubtitleCue],
    style: SubtitleStyleConfig,
    base_size_px: f32,
    side_pad: f32,
    bottom_base: f32,
    stage_bounds: Option<(f32, f32)>,
) -> AnyElement {
    let line = cues
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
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
    let mut pad_x: f32 = if base_size_px >= 15.0 { 14.0 } else { 10.0 };
    let mut pad_y: f32 = if base_size_px >= 15.0 { 6.0 } else { 4.0 };
    let rad = if base_size_px >= 15.0 { 8.0 } else { 6.0 };
    let mut eff_font_px = font_px;
    let mut max_fit_lines: Option<u32> = None;
    let mut max_pill_h: Option<f32> = None;
    // HIG-25: Merge style offset FIRST, then compute UNCLAMPED line wrapping inside measured
    // stage bounds. On short stages (e.g. 180px height with 7-line XL subtitles), shrink font
    // proportionally down to 11px and cap rendered lines + box height strictly inside the stage.
    let raw_bottom = (bottom_base + pos_shift).max(8.0);
    let mut rendered_text = line.clone();
    let bottom_off = if let Some((stage_w, stage_h)) = stage_bounds {
        let max_box_h = (stage_h - 12.0).max(24.0);
        if stage_h < 220.0 {
            pad_y = pad_y.min(3.0);
            pad_x = pad_x.min(10.0);
        }
        let avail_w = (stage_w - side_pad * 2.0 - pad_x * 2.0 - 4.0).max(80.0);
        let estimate_lines = |fpx: f32| -> f32 {
            line.lines()
                .map(|seg| {
                    let vis_w: f32 = seg
                        .chars()
                        .map(|c| if c.is_ascii() { 0.62 } else { 1.05 })
                        .sum::<f32>()
                        * fpx;
                    (vis_w / avail_w).ceil().max(1.0)
                })
                .sum::<f32>()
                .max(1.0)
        };
        let mut raw_lines = estimate_lines(eff_font_px);
        let needed_h = raw_lines * eff_font_px * 1.42 + pad_y * 2.0 + 4.0;
        if needed_h > max_box_h {
            let text_budget = (max_box_h - pad_y * 2.0 - 4.0).max(14.0);
            let scaled = (text_budget / (raw_lines * 1.42))
                .floor()
                .clamp(11.0, eff_font_px);
            eff_font_px = scaled;
            raw_lines = estimate_lines(eff_font_px);
        }
        let fit_lines =
            (((max_box_h - pad_y * 2.0 - 4.0) / (eff_font_px * 1.42)).floor() as u32).max(1);
        let (paged, paged_lines) =
            compose_paginated_subtitles(cues, fit_lines as usize, avail_w, eff_font_px);
        rendered_text = paged;
        max_fit_lines = Some(fit_lines);
        max_pill_h = Some(max_box_h);
        let rendered_lines = (paged_lines as f32)
            .max(1.0)
            .min(raw_lines.min(fit_lines as f32));
        let est_box_h = (eff_font_px * 1.42 * rendered_lines + pad_y * 2.0 + 4.0)
            .ceil()
            .min(max_box_h);
        let max_bottom = (stage_h - est_box_h - 6.0).max(4.0);
        raw_bottom.min(max_bottom)
    } else {
        raw_bottom
    };

    let mut label = text(rendered_text)
        .text_size(px(eff_font_px))
        .font_family(font_fam)
        .font_weight(weight)
        .text_color(rgb(style.text_color_rgb));
    if let Some(lines_cap) = max_fit_lines {
        label = label.number_of_lines(lines_cap);
    }
    if !glyph_shadows.is_empty() {
        label = label.text_shadow(glyph_shadows);
    }

    let mut pill = view()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(rad))
        .bg(bg_color)
        .border_1()
        .border_color(border_col)
        .overflow_hidden()
        .child(label);
    if let Some(mh) = max_pill_h {
        pill = pill.max_h(px(mh));
    }

    view()
        .test_id(test_id)
        .absolute()
        .left(px(side_pad))
        .right(px(side_pad))
        .bottom(px(bottom_off))
        .items_center()
        .pointer_events(PointerEvents::None)
        .child(pill)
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
    // HIG-74: Never force a lane when actual headroom between top_pad and bottom_pad is smaller
    // than 1 lane (e.g. 400x280 preview with OSD + subtitle open) — skip cleanly to prevent overlap!
    let available_stage_h = stage_h - top_pad - bottom_pad;
    if available_stage_h < lane_h {
        return None;
    }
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
            .map(|c| {
                if c.is_ascii() {
                    font_px * 0.6
                } else {
                    font_px * 1.05
                }
            })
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
                if let Some((lane, spans)) = lane_occupied
                    .iter_mut()
                    .enumerate()
                    .find(|(_, spans)| spans.iter().all(|&(l, r)| x_right <= l || x >= r))
                {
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
                                .accessibility_state(AccessibilityState {
                                    selected: active,
                                    ..Default::default()
                                })
                                .min_h(px(44.0))
                                .px(px(10.0))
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
                        .accessibility_label("重置字幕时间偏移")
                        .flex_1()
                        .min_w(px(44.0))
                        .min_h(px(44.0))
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

pub fn subtitle_url_row(store: AppStore, prefix: &'static str, touch: bool) -> impl IntoElement {
    let height = px(if touch { 44.0 } else { 34.0 });
    view()
        .flex_row()
        .gap(px(6.0))
        .items_center()
        .child(
            input()
                .test_id(&format!("{prefix}-subtitle-url"))
                .flex_1()
                .min_w(px(0.0))
                .h(height)
                .px_2()
                .rounded(px(Radius::BADGE))
                .bg(move || theme().muted)
                .value(store.subtitle_url_input)
                .on_change(move |value: &str| store.subtitle_url_input.set(value.to_owned()))
                .on_submit(move |value: &str| store.add_external_subtitle_url(value.to_owned()))
                .placeholder("粘贴字幕链接 https://…")
                .text_xs()
                .text_color(move || theme().foreground),
        )
        .child(
            button()
                .test_id(&format!("{prefix}-subtitle-url-import"))
                .accessibility_label("导入字幕链接")
                .h(height)
                .px_3()
                .rounded(px(Radius::BADGE))
                .bg(move || theme().accent)
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_press(move || {
                    store.add_external_subtitle_url(store.subtitle_url_input.get_untracked())
                })
                .child(
                    text("导入")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().accent_foreground),
                ),
        )
}

pub fn skip_marker_card(store: AppStore, prefix: &'static str, touch: bool) -> impl IntoElement {
    use crate::state::format_duration_ms;
    view()
        .test_id(&format!("{prefix}-skip-markers"))
        .p(px(10.0))
        .gap(px(6.0))
        .rounded(px(Radius::CONTROL))
        .bg(move || theme().muted)
        .child(
            text("跳过片头片尾")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(move || {
                format!(
                    "片头 {} · 片尾 {}",
                    format_duration_ms(store.player_intro_skip_ms.get()),
                    format_duration_ms(store.player_outro_skip_ms.get())
                )
            })
            .test_id(&format!("{prefix}-skip-times"))
            .text_xs()
            .tabular_nums()
            .text_color(move || theme().muted_foreground),
        )
        .child(dynamic(move || {
            let generation = store.player_ui_stream_gen.get();
            if store.player_stream_switching.get() {
                return text("正在切换播放，稍后可编辑").text_xs().into_element();
            }
            view()
                .flex_row()
                .gap(px(5.0))
                .children(
                    [
                        (
                            "intro",
                            "设为片头",
                            AppStore::set_intro_skip_current as fn(&AppStore),
                        ),
                        ("outro", "设为片尾", AppStore::set_outro_skip_current),
                        ("clear", "清除", AppStore::clear_intro_outro_skip),
                    ]
                    .into_iter()
                    .map(move |(id, title, action)| {
                        button()
                            .test_id(&format!("{prefix}-skip-{id}"))
                            .h(px(if touch { 44.0 } else { 34.0 }))
                            .flex_1()
                            .rounded(px(Radius::BADGE))
                            .bg(move || theme().card)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || {
                                if !store.player_stream_switching.get_untracked()
                                    && store.player_ui_stream_gen.get_untracked() == generation
                                {
                                    action(&store);
                                }
                            })
                            .child(text(title).text_xs().text_color(move || theme().foreground))
                    }),
                )
                .into_element()
        }))
}

/// Reusable In-App Online Subtitle Search panel (OpenSubtitles REST + SubtitleCat).
/// HIG-19: `touch_mode = true` enforces >=44pt hit heights on iOS/iPadOS touch layouts while
/// preserving compact desktop sizing.
pub fn online_subtitle_search_section(
    store: AppStore,
    id_prefix: &'static str,
    touch_mode: bool,
) -> AnyElement {
    let loading = store.online_subtitle_loading.get();
    let error = store.online_subtitle_error.get();
    let results = store.online_subtitle_results.get();
    let ctrl_h = if touch_mode { 44.0 } else { 34.0 };
    let retry_min_h = if touch_mode { 44.0 } else { 28.0 };
    let row_min_h = if touch_mode { 44.0 } else { 36.0 };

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
                        .h(px(ctrl_h))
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
                        .min_w(px(if touch_mode { 56.0 } else { 44.0 }))
                        .h(px(ctrl_h))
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
                        .min_w(px(if touch_mode { 56.0 } else { 44.0 }))
                        .min_h(px(retry_min_h))
                        .px(px(12.0))
                        .py(px(4.0))
                        .rounded(px(Radius::BADGE))
                        .bg(move || theme().accent)
                        .items_center()
                        .justify_center()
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
                                .min_h(px(row_min_h))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(Radius::BADGE))
                                .bg(move || theme().muted)
                                .border_1()
                                .border_color(move || theme().border)
                                .justify_center()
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
/// HIG-19: `touch_mode = true` enforces >=44pt hit heights on mobile/tablet touch panels.
pub fn danmaku_panel_section(
    store: AppStore,
    id_prefix: &'static str,
    is_dark: bool,
    touch_mode: bool,
) -> AnyElement {
    let settings = store.danmaku_settings.get();
    let sources = store.player_danmaku_sources.get();
    let active_idx = store.player_active_danmaku_index.get();
    let loaded_count = store.player_danmaku_comments.with(Vec::len);
    let row_h = if touch_mode { 44.0 } else { 38.0 };
    let input_h = if touch_mode { 44.0 } else { 34.0 };

    view()
        .gap(px(10.0))
        // Master toggle + loaded count
        .child(
            button()
                .test_id(&format!("{id_prefix}-danmaku-toggle"))
                .min_h(px(row_h))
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
                        .min_h(px(row_h))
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
                        .min_h(px(row_h))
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
                        .h(px(input_h))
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
                        .min_w(px(if touch_mode { 56.0 } else { 44.0 }))
                        .h(px(input_h))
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
        .accessibility_label(label)
        .accessibility_state(AccessibilityState {
            selected: active,
            ..Default::default()
        })
        .min_w(px(44.0))
        .min_h(px(44.0))
        .px(px(10.0))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hig_25_short_stage_11_line_cue_paginates_without_losing_last_line() {
        let lines: Vec<String> = (1..=11).map(|i| format!("第{i}句测试字幕")).collect();
        let full = lines.join("\n");
        // On a 180px stage with min font 11px, inner budget 158px holds floor(158/15.62)=10 lines.
        let (p0, count0) = paginate_subtitle_text(&full, 10, 520.0, 11.0, 0.1);
        assert_eq!(count0, 10);
        assert!(p0.contains("第1句测试字幕"));
        assert!(p0.contains("第10句测试字幕"));
        assert!(!p0.contains("第11句测试字幕"));

        let (p1, count1) = paginate_subtitle_text(&full, 10, 520.0, 11.0, 0.95);
        assert_eq!(count1, 1);
        assert_eq!(p1, "第11句测试字幕");
    }

    #[test]
    fn r5_hig_07_overlapping_short_cue_b_never_starved_by_long_cue_a() {
        let cues = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: (1..=10)
                    .map(|i| format!("长句{i}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            core_player::SubtitleCue {
                start_ms: 1_000,
                end_ms: 2_000,
                text: "短字幕B".to_string(),
            },
        ];
        // At t=1.5s, both A (10 lines, 0..10s) and B (1 line, 1..2s) are active on a 10-line stage:
        // B MUST be visible immediately, not pushed to a page that never arrives before 2s!
        let active_mid = core_player::active_subtitle_cues_with_offset(&cues, 1_500, 0);
        let (rendered_mid, count_mid) = compose_paginated_subtitles(&active_mid, 10, 520.0, 11.0);
        assert!(count_mid <= 10);
        assert!(
            rendered_mid.contains("短字幕B"),
            "short overlapping cue B must remain visible at t=1.5s: {rendered_mid}"
        );

        // Across 0..10s, EVERY line of A (1..=10) also receives a visible display window!
        let mut seen = String::new();
        for t in [500u64, 1_500, 5_500, 9_500] {
            let active = core_player::active_subtitle_cues_with_offset(&cues, t, 0);
            let (txt, cnt) = compose_paginated_subtitles(&active, 10, 520.0, 11.0);
            assert!(cnt <= 10);
            seen.push('\n');
            seen.push_str(&txt);
        }
        assert!(seen.contains("短字幕B"));
        for i in 1..=10 {
            assert!(
                seen.contains(&format!("长句{i}")),
                "missing line 长句{i} across cue A lifetime"
            );
        }

        // R5-HIG-07 (Round 6): 3 concurrent 10s long cues + 4th 1s short cue -> short cue MUST NOT
        // be dropped by an upstream cap before priority selection!
        let four_cues = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长A1\n长A2\n长A3".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长B1\n长B2\n长B3".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长C1\n长C2\n长C3".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 1_000,
                end_ms: 2_000,
                text: "第四条短对白D".to_string(),
            },
        ];
        let active4 = core_player::active_subtitle_cues_with_offset(&four_cues, 1_500, 0);
        assert_eq!(active4.len(), 4);
        let (rendered4, cnt4) = compose_paginated_subtitles(&active4, 10, 520.0, 11.0);
        assert!(cnt4 <= 10);
        assert!(
            rendered4.contains("第四条短对白D"),
            "4th short cue must survive 3 concurrent long cues: {rendered4}"
        );

        // Equal-priority 1-line contention with MULTI-LINE cues: 2 same-span 2-line cues MUST show
        // ALL 4 lines (甲1, 甲2, 乙1, 乙2) across their 0..4s timeline via slot-local progress!
        let tied = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 4_000,
                text: "同权甲1\n同权甲2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 4_000,
                text: "同权乙1\n同权乙2".to_string(),
            },
        ];
        let mut tied_seen = Vec::new();
        for t in [500u64, 1_500, 2_500, 3_500] {
            let (line, c) = compose_paginated_subtitles(
                &core_player::active_subtitle_cues_with_offset(&tied, t, 0),
                1,
                520.0,
                11.0,
            );
            assert_eq!(c, 1);
            tied_seen.push(line);
        }
        for expected in ["同权甲1", "同权甲2", "同权乙1", "同权乙2"] {
            assert!(
                tied_seen.iter().any(|s| s == expected),
                "R5-HIG-07: missing multi-line equal-priority line {expected} in {tied_seen:?}"
            );
        }

        // Staggered equal-duration multi-line overlap ([0..4s] & [2s..6s]) under 1-line capacity:
        // shared overlap progress sweeps [0..1) across [2s..4s] so ALL 4 lines remain visible!
        let staggered = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 4_000,
                text: "错峰甲1\n错峰甲2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 2_000,
                end_ms: 6_000,
                text: "错峰乙1\n错峰乙2".to_string(),
            },
        ];
        let mut staggered_seen = Vec::new();
        for t in [500u64, 2_250, 2_750, 3_250, 3_750, 5_000] {
            let (line, c) = compose_paginated_subtitles(
                &core_player::active_subtitle_cues_with_offset(&staggered, t, 0),
                1,
                520.0,
                11.0,
            );
            assert_eq!(c, 1);
            staggered_seen.push(line);
        }
        for expected in ["错峰甲1", "错峰甲2", "错峰乙1", "错峰乙2"] {
            assert!(
                staggered_seen.iter().any(|s| s == expected),
                "R5-HIG-07: missing staggered multi-line equal-priority line {expected} in {staggered_seen:?}"
            );
        }

        // R5-HIG-07 (Round 8): Mixed-priority 3-cue contention at 2-line capacity:
        // C (0..5s, 1 line) takes 1 line while A (0..8s, 2 lines) & B (0..8s, 2 lines) share
        // the remaining 1 line during 0..5s -> EVERY line (C1, A1, A2, B1, B2) MUST appear!
        let mixed3 = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 8_000,
                text: "混权A1\n混权A2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 8_000,
                text: "混权B1\n混权B2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 5_000,
                text: "短C1".to_string(),
            },
        ];
        let mut mixed_seen = String::new();
        for t in [600u64, 1_800, 3_100, 4_300, 6_000, 7_500] {
            let (txt, cnt) = compose_paginated_subtitles(
                &core_player::active_subtitle_cues_with_offset(&mixed3, t, 0),
                2,
                520.0,
                11.0,
            );
            assert!(cnt <= 2);
            mixed_seen.push('\n');
            mixed_seen.push_str(&txt);
        }
        for expected in ["短C1", "混权A1", "混权A2", "混权B1", "混权B2"] {
            assert!(
                mixed_seen.contains(expected),
                "R5-HIG-07: mixed-priority 2-line contention lost {expected} in:\n{mixed_seen}"
            );
        }

        // R5-HIG-07 (Round 9): Full-budget starvation cases:
        // Case 1 (`cap = 1`): Short C (0..5s, 1 line) + Long A (0..8s, 2 lines) -> A1 MUST NOT be lost!
        let starve_cap1 = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 8_000,
                text: "长字幕A1\n长字幕A2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 5_000,
                text: "短字幕C1".to_string(),
            },
        ];
        let mut s1_seen = String::new();
        for t in [500u64, 2_000, 3_000, 4_200, 6_000, 7_500] {
            let (txt, cnt) = compose_paginated_subtitles(
                &core_player::active_subtitle_cues_with_offset(&starve_cap1, t, 0),
                1,
                520.0,
                11.0,
            );
            assert!(cnt <= 1);
            s1_seen.push('\n');
            s1_seen.push_str(&txt);
        }
        for expected in ["短字幕C1", "长字幕A1", "长字幕A2"] {
            assert!(
                s1_seen.contains(expected),
                "R5-HIG-07: cap=1 full-budget contention lost {expected} in:\n{s1_seen}"
            );
        }

        // Case 2 (`cap = 2`): Two short cues C1/C2 (0..5s, 1 line each) + Long A (0..8s, 2 lines) ->
        // ALL 4 lines (C1, C2, A1, A2) MUST appear!
        let starve_cap2 = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 8_000,
                text: "双槽长A1\n双槽长A2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 5_000,
                text: "双槽短C1".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 5_000,
                text: "双槽短C2".to_string(),
            },
        ];
        let mut s2_seen = String::new();
        for t in [500u64, 1_800, 3_000, 4_300, 6_000, 7_500] {
            let (txt, cnt) = compose_paginated_subtitles(
                &core_player::active_subtitle_cues_with_offset(&starve_cap2, t, 0),
                2,
                520.0,
                11.0,
            );
            assert!(cnt <= 2);
            s2_seen.push('\n');
            s2_seen.push_str(&txt);
        }
        for expected in ["双槽短C1", "双槽短C2", "双槽长A1", "双槽长A2"] {
            assert!(
                s2_seen.contains(expected),
                "R5-HIG-07: cap=2 full-budget contention lost {expected} in:\n{s2_seen}"
            );
        }

        // R5-HIG-07 (Round 10): Phase-sweep under realistic 250ms (1x) AND 500ms (2x speed) ticks!
        // Three 0..10s long cues + one 1010..1910ms (900ms) short dialogue at `cap = 1`:
        // At EVERY starting phase `0..250` (step 250ms) and `0..500` (step 500ms), the short cue
        // MUST appear at least once AND all three long cues MUST appear!
        let tick_phase_cues = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长台词L1".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长台词L2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 10_000,
                text: "长台词L3".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 1_010,
                end_ms: 1_910,
                text: "短对白S".to_string(),
            },
        ];
        for (step, phases) in [
            (250u64, vec![0u64, 50, 100, 125, 190, 240]),
            (500u64, vec![0u64, 100, 200, 300, 400, 490]),
        ] {
            for phase in phases {
                let mut seen = String::new();
                let mut t = phase;
                while t <= 10_000 {
                    let active = core_player::active_subtitle_cues_with_unblocked_window(
                        &tick_phase_cues,
                        t,
                        0,
                        1,
                    );
                    let (txt, cnt) = compose_paginated_subtitles(&active, 1, 520.0, 11.0);
                    assert!(cnt <= 1);
                    seen.push('\n');
                    seen.push_str(&txt);
                    t += step;
                }
                for expected in ["短对白S", "长台词L1", "长台词L2", "长台词L3"] {
                    assert!(
                        seen.contains(expected),
                        "R5-HIG-07: step={step}ms phase={phase}ms missed {expected} in:\n{seen}"
                    );
                }
            }
        }

        // Brief saturating cue `0..1000ms` followed by 2-line cue `A` `0..2200ms` at `cap = 1`:
        // After `S` finishes at 1000ms, `A` MUST start cleanly at Page 1 (`A1`) then Page 2 (`A2`)!
        let brief_sat = vec![
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 2_200,
                text: "释放后首行A1\n释放后次行A2".to_string(),
            },
            core_player::SubtitleCue {
                start_ms: 0,
                end_ms: 1_000,
                text: "极短占满S".to_string(),
            },
        ];
        let mut sat_seen = String::new();
        for t in (250u64..=2_000).step_by(250) {
            let active =
                core_player::active_subtitle_cues_with_unblocked_window(&brief_sat, t, 0, 1);
            let (txt, cnt) = compose_paginated_subtitles(&active, 1, 520.0, 11.0);
            assert!(cnt <= 1);
            sat_seen.push('\n');
            sat_seen.push_str(&txt);
        }
        for expected in ["极短占满S", "释放后首行A1", "释放后次行A2"] {
            assert!(
                sat_seen.contains(expected),
                "R5-HIG-07: post-brief-saturation release missed {expected} in:\n{sat_seen}"
            );
        }
    }
}
