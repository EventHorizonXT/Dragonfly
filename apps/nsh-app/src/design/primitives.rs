//! Unified, reusable design-system primitives enforcing Kubai 004 / 011 / 016 / 017 / 020 / 022 / 028 / 029.

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_core::Checked;

use crate::design::surface::{GlassKind, apply_liquid_glass};
use crate::design::tokens::{
    GlassConfig, Motion, Radius, inner_radius, signal_info, signal_live, signal_success,
    signal_warning,
};
use crate::state::AppStore;

/// Visual button variants mapped strictly to Nocturne Cinema tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Glass,
    Destructive,
}

/// Styled pressable button with Kubai 011 transition (`140ms EASE_OUT_STRONG`) and zero layout shift.
pub fn app_button<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    variant: ButtonVariant,
    label: L,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    let text_color = move || match variant {
        ButtonVariant::Primary => theme().primary_foreground,
        ButtonVariant::Secondary => theme().secondary_foreground,
        ButtonVariant::Ghost => theme().muted_foreground,
        ButtonVariant::Glass => theme().foreground,
        ButtonVariant::Destructive => AdaptiveColor::rgb(0xffffff, 0xffffff),
    };
    app_button_content(
        tid,
        variant,
        text(label)
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .number_of_lines(1)
            .text_color(text_color),
        on_press,
    )
}

/// Touch-target guaranteed (`>= 44×44 pt`, Apple HIG / R4-HIG-09) button variant for mobile
/// controls, confirmation dialogs, and narrow touch surfaces regardless of preview platform.
pub fn app_button_touch<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    variant: ButtonVariant,
    label: L,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    let text_color = move || match variant {
        ButtonVariant::Primary => theme().primary_foreground,
        ButtonVariant::Secondary => theme().secondary_foreground,
        ButtonVariant::Ghost => theme().muted_foreground,
        ButtonVariant::Glass => theme().foreground,
        ButtonVariant::Destructive => AdaptiveColor::rgb(0xffffff, 0xffffff),
    };
    app_button_content_sized(
        tid,
        variant,
        44.0,
        text(label)
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .number_of_lines(1)
            .text_color(text_color),
        on_press,
    )
}

/// Styled pressable button accepting custom content children.
/// Automatically upgrades minimum hit target to `44×44 pt` on touch platforms (iOS / iPadOS / Android).
pub fn app_button_content<C: IntoElement, F: Fn() + 'static>(
    tid: &str,
    variant: ButtonVariant,
    child: C,
    on_press: F,
) -> impl IntoElement + use<C, F> {
    let min_h = if matches!(
        nsh_core::element::try_os(),
        Some(nsh_core::platform::Os::Ios | nsh_core::platform::Os::Android)
    ) {
        44.0
    } else {
        36.0
    };
    app_button_content_sized(tid, variant, min_h, child, on_press)
}

fn app_button_content_sized<C: IntoElement, F: Fn() + 'static>(
    tid: &str,
    variant: ButtonVariant,
    min_h_px: f32,
    child: C,
    on_press: F,
) -> impl IntoElement + use<C, F> {
    let base = button()
        .test_id(tid)
        .min_h(px(min_h_px))
        .min_w(px(min_h_px))
        .px_3()
        .py_2()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .cursor_pointer()
        .transition_all()
        .duration(Motion::dur(Motion::DUR_FAST))
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .active(|s| s.opacity(0.88).scale(0.97))
        .on_press(on_press);

    let styled = match variant {
        ButtonVariant::Primary => base
            .bg(move || theme().primary)
            .border_color(move || theme().primary.opacity(0.35))
            .hover(|s| s.bg(move || theme().primary.map(|c| c.lighten(0.08)))),
        ButtonVariant::Secondary => base
            .bg(move || theme().secondary)
            .border_color(move || theme().border)
            .hover(|s| {
                s.bg(move || theme().accent)
                    .border_color(move || theme().primary.opacity(0.4))
            }),
        ButtonVariant::Ghost => base
            .bg(AdaptiveColor::TRANSPARENT)
            .border_color(AdaptiveColor::TRANSPARENT)
            .hover(|s| s.bg(move || theme().accent.opacity(0.75))),
        ButtonVariant::Glass => base
            .bg(move || theme().card.opacity(0.62))
            .border_color(AdaptiveColor::new(rgba(0x14141820), rgba(0xffffff22)))
            .hover(|s| s.bg(move || theme().accent.opacity(0.72))),
        ButtonVariant::Destructive => base
            .bg(move || theme().destructive)
            .border_color(move || theme().destructive.opacity(0.45))
            .hover(|s| s.bg(move || theme().destructive.map(|c| c.darken(0.06)))),
    };

    styled.child(child)
}

/// Kubai 020 segmented control for 2–5 short mutually-exclusive options.
/// Every option stays visible with fixed font weight to prevent layout shift (Kubai 028).
pub fn segmented_control(
    options: Vec<(String, String, String)>, // (value, label, test_id)
    active_value: impl Fn() -> String + Clone + 'static,
    on_select: impl Fn(String) + Clone + 'static,
) -> impl IntoElement {
    segmented_control_inner(options, active_value, on_select, false, false)
}

/// Segmented control variant that supports genuine `disabled` state (e.g. glass intensity when
/// `reduce_transparency` is active) while preserving readable contrast on surrounding labels.
pub fn segmented_control_enabled(
    options: Vec<(String, String, String)>, // (value, label, test_id)
    active_value: impl Fn() -> String + Clone + 'static,
    on_select: impl Fn(String) + Clone + 'static,
    disabled: bool,
) -> impl IntoElement {
    segmented_control_inner(options, active_value, on_select, disabled, false)
}

/// Full-width evenly distributed segmented control for Mobile panels (zero awkward empty right cavity).
pub fn segmented_control_full_width(
    options: Vec<(String, String, String)>, // (value, label, test_id)
    active_value: impl Fn() -> String + Clone + 'static,
    on_select: impl Fn(String) + Clone + 'static,
    disabled: bool,
) -> impl IntoElement {
    segmented_control_inner(options, active_value, on_select, disabled, true)
}

fn segmented_control_inner(
    options: Vec<(String, String, String)>, // (value, label, test_id)
    active_value: impl Fn() -> String + Clone + 'static,
    on_select: impl Fn(String) + Clone + 'static,
    disabled: bool,
    full_width: bool,
) -> impl IntoElement {
    let track_r = Radius::CONTROL;
    let pad = 4.0;
    let thumb_r = inner_radius(track_r, pad);

    let track = if full_width {
        view().w_full().flex_row().items_center()
    } else {
        view().self_start().flex_row().flex_wrap().items_center()
    };

    track
        .role(AccessibilityRole::Radiogroup)
        .p(px(pad))
        .gap_1()
        .rounded(px(track_r))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .children(options.into_iter().map(move |(val, label, tid)| {
            let active_fn = active_value.clone();
            let active_fn_text = active_value.clone();
            let active_fn_a11y = active_value.clone();
            let select_fn = on_select.clone();
            let val_cmp = val.clone();
            let val_cmp_text = val.clone();
            let val_cmp_a11y = val.clone();
            let val_click = val;
            let a11y_label = label.clone();
            let mut seg = button()
                .test_id(&tid)
                .accessibility_label(a11y_label)
                .accessibility_state(move || AccessibilityState {
                    selected: active_fn_a11y() == val_cmp_a11y,
                    disabled,
                    ..Default::default()
                })
                .disabled(disabled)
                .py(px(6.0))
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded(px(thumb_r))
                .border_curve(BorderCurve::Continuous)
                .cursor_pointer()
                .opacity(if disabled { 0.55 } else { 1.0 })
                .transition_all()
                .duration(Motion::dur(Motion::DUR_FAST))
                .ease_bezier(
                    Motion::EASE_OUT_STRONG.0,
                    Motion::EASE_OUT_STRONG.1,
                    Motion::EASE_OUT_STRONG.2,
                    Motion::EASE_OUT_STRONG.3,
                )
                .active(|s| s.scale(0.97))
                .bg(move || {
                    if active_fn() == val_cmp {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .on_press(move || {
                    if !disabled {
                        haptic(Haptic::Selection);
                        select_fn(val_click.clone());
                    }
                });
            seg = if full_width {
                seg.flex_1().min_w(px(0.0)).min_h(px(36.0)).px_2()
            } else {
                seg.flex_shrink_0().px_3()
            };
            seg.child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .number_of_lines(1)
                    .text_color(move || {
                        if active_fn_text() == val_cmp_text {
                            theme().primary_foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            )
        }))
}

/// Kubai 020 immediate toggle switch (saves on its own, no Save button needed).
/// Exposes full native `AccessibilityRole::Switch` + label + description + `Checked` state (HIG-17).
pub fn toggle_switch(
    tid: &str,
    checked: impl Fn() -> bool + Copy + 'static,
    label: &'static str,
    description: &'static str,
    on_toggle: impl Fn(bool) + Clone + 'static,
) -> impl IntoElement {
    let on_toggle_key = on_toggle.clone();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().card_foreground),
                )
                .child(
                    text(description)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .test_id(tid)
                .accessible(true)
                .focusable(true)
                .role(AccessibilityRole::Switch)
                .label(label)
                .accessibility_description(description)
                .accessibility_state(move || AccessibilityState {
                    checked: Some(if checked() {
                        Checked::True
                    } else {
                        Checked::False
                    }),
                    ..Default::default()
                })
                .hit_slop(Edges::all(px(9.0)))
                .w(px(44.0))
                .h(px(26.0))
                .p(px(3.0))
                .rounded(px(Radius::PILL))
                .border_1()
                .border_color(move || {
                    if checked() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if checked() {
                        theme().primary
                    } else {
                        theme().muted
                    }
                })
                .cursor_pointer()
                .transition_colors()
                .duration(Motion::dur(Motion::DUR_FAST))
                .ease_bezier(
                    Motion::EASE_OUT_STRONG.0,
                    Motion::EASE_OUT_STRONG.1,
                    Motion::EASE_OUT_STRONG.2,
                    Motion::EASE_OUT_STRONG.3,
                )
                .on_key_down(move |ev: &KeyEvent| {
                    if matches!(ev.key.as_str(), " " | "Space" | "Enter") {
                        haptic(Haptic::Selection);
                        on_toggle_key(!checked());
                    }
                })
                .on_press(move || {
                    haptic(Haptic::Selection);
                    on_toggle(!checked());
                })
                .child(
                    view()
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(Radius::PILL))
                        .bg(AdaptiveColor::rgb(0xffffff, 0xffffff))
                        .transition_transform()
                        .duration(Motion::dur(Motion::DUR_SM))
                        .ease_bezier(
                            Motion::EASE_OVERSHOOT.0,
                            Motion::EASE_OVERSHOOT.1,
                            Motion::EASE_OVERSHOOT.2,
                            Motion::EASE_OVERSHOOT.3,
                        )
                        .translate_x(move || if checked() { px(18.0) } else { px(0.0) }),
                ),
        )
}

/// Floating top-center Liquid Glass toast pill (Kubai 016 + 028).
/// Positioned with `absolute()` so showing/dismissing NEVER shifts page layout.
pub fn floating_toast(store: AppStore) -> impl IntoElement {
    floating_toast_at(store, true, 12.0)
}

/// Floating bottom-center Liquid Glass toast pill (for narrow Mobile viewports,
/// clear of top player controls and positioned above the floating bottom dock).
pub fn floating_toast_bottom(store: AppStore, bottom_offset: f32) -> impl IntoElement {
    floating_toast_at(store, false, bottom_offset)
}

fn floating_toast_at(store: AppStore, anchor_top: bool, offset_px: f32) -> impl IntoElement {
    let base = view()
        .absolute()
        .left_0()
        .right_0()
        .z_index(60)
        .items_center()
        .pointer_events(PointerEvents::BoxNone);
    let positioned = if anchor_top {
        base.top(px(offset_px))
    } else {
        base.bottom(px(offset_px))
    };
    positioned.child(dynamic(move || {
        let msg = store.status_banner.get()?;
        let cfg = GlassConfig::from_store(store);
        let outer_r = Radius::CARD;
        let pad = 6.0;
        let icon_r = inner_radius(outer_r, pad);
        let toast_el = view()
            .test_id("status-banner")
            .h(px(40.0))
            .px(px(pad))
            .gap_2()
            .flex_row()
            .items_center()
            .rounded(px(outer_r))
            .pointer_events(PointerEvents::Auto)
            .child(
                view()
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(icon_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || theme().accent)
                    .items_center()
                    .justify_center()
                    .child(
                        text("•")
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().primary),
                    ),
            )
            .child(
                text(msg)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .number_of_lines(1)
                    .text_color(move || theme().foreground),
            )
            .child(
                button()
                    .test_id("btn-dismiss-toast")
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(icon_r))
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(move || theme().secondary))
                    .on_press(move || store.dismiss_status_banner())
                    .child(
                        text("×")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    ),
            );
        Some(apply_liquid_glass(toast_el, GlassKind::Toast, cfg))
    }))
}

/// Kubai 017 skeleton poster grid matching exact `poster_card` dimensions (zero CLS).
pub fn skeleton_poster_grid(count: usize) -> impl IntoElement {
    let reduced = reduce_motion();
    view()
        .flex_row()
        .flex_wrap()
        .gap_4()
        .children((0..count).map(move |_| {
            let mut card = view()
                .w(px(176.0))
                .rounded(px(Radius::CARD))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .overflow_hidden();
            if !reduced {
                card = card.animate_pulse();
            }
            card.child(view().h(px(210.0)).bg(move || theme().muted))
                .child(
                    view()
                        .p_3()
                        .gap_2()
                        .child(
                            view()
                                .h(px(14.0))
                                .w(px(124.0))
                                .rounded(px(4.0))
                                .bg(move || theme().muted),
                        )
                        .child(
                            view()
                                .h(px(10.0))
                                .w(px(76.0))
                                .rounded(px(4.0))
                                .bg(move || theme().muted.opacity(0.6)),
                        ),
                )
        }))
}

/// Kubai 017 skeleton list rows for history / detail / logs loading states.
pub fn skeleton_rows(count: usize) -> impl IntoElement {
    let reduced = reduce_motion();
    view().gap_3().children((0..count).map(move |idx| {
        let title_w = if idx % 2 == 0 { 220.0 } else { 170.0 };
        let mut row = view()
            .p_4()
            .gap_2()
            .rounded(px(Radius::CARD))
            .border_curve(BorderCurve::Continuous)
            .bg(move || theme().card)
            .border_1()
            .border_color(move || theme().border);
        if !reduced {
            row = row.animate_pulse();
        }
        row.child(
            view()
                .h(px(14.0))
                .w(px(title_w))
                .rounded(px(4.0))
                .bg(move || theme().muted),
        )
        .child(
            view()
                .h(px(10.0))
                .w(px(300.0))
                .rounded(px(4.0))
                .bg(move || theme().muted.opacity(0.6)),
        )
    }))
}

/// Empty state sizing tiers (Kubai 022).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptySize {
    Page,
    Card,
    Row,
}

/// Empty state action button tuple: `(test_id, label, callback)`.
pub type EmptyAction = (&'static str, &'static str, Box<dyn Fn() + 'static>);

/// Unified empty state component (Kubai 022) — zero "暂无数据" stubs, zero emojis.
pub fn empty_state(
    size: EmptySize,
    glyph: &'static str,
    title: impl IntoReactive<SharedString>,
    description: Option<&'static str>,
    primary_action: Option<EmptyAction>,
    secondary_action: Option<EmptyAction>,
) -> impl IntoElement {
    match size {
        EmptySize::Page => {
            let mut col = view()
                .p_8()
                .gap_4()
                .items_center()
                .justify_center()
                .rounded(px(Radius::DOCK))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().card.opacity(0.74))
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .w(px(56.0))
                        .h(px(56.0))
                        .rounded(px(Radius::CARD))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().accent)
                        .border_1()
                        .border_color(move || theme().primary.opacity(0.32))
                        .items_center()
                        .justify_center()
                        .child(
                            text(glyph)
                                .text_size(px(24.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().primary),
                        ),
                )
                .child(
                    view()
                        .gap_2()
                        .items_center()
                        .child(
                            text(title)
                                .text_size(px(22.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(description.map(|desc| {
                            text(desc)
                                .text_sm()
                                .text_color(move || theme().muted_foreground)
                        })),
                );

            if primary_action.is_some() || secondary_action.is_some() {
                let mut row = view().flex_row().gap_3();
                if let Some((tid, label, cb)) = primary_action {
                    row = row.child(app_button(tid, ButtonVariant::Primary, label, cb));
                }
                if let Some((tid, label, cb)) = secondary_action {
                    row = row.child(app_button(tid, ButtonVariant::Secondary, label, cb));
                }
                col = col.child(row);
            }
            col
        }
        EmptySize::Card => {
            let mut row = view()
                .p_4()
                .gap_3()
                .flex_row()
                .items_center()
                .rounded(px(Radius::CARD))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .w(px(40.0))
                        .h(px(40.0))
                        .rounded(px(Radius::CONTROL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().muted)
                        .items_center()
                        .justify_center()
                        .child(
                            text(glyph)
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view().flex_1().child(
                        text(title)
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    ),
                );
            if let Some((tid, label, cb)) = primary_action {
                row = row.child(app_button(tid, ButtonVariant::Ghost, label, cb));
            }
            row
        }
        EmptySize::Row => {
            let mut row = view()
                .px_3()
                .py_2()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(title)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                );
            if let Some((tid, label, cb)) = primary_action {
                row = row.child(app_button(tid, ButtonVariant::Ghost, label, cb));
            }
            row
        }
    }
}

/// Semantic status pills using Nocturne Cinema signal tokens and tabular numerals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusBadgeKind {
    Live,
    Quality(String),
    Source(String),
    Latency {
        ms: Option<u64>,
        error: Option<String>,
    },
}

/// Renders a crisp semantic badge pill.
pub fn status_badge(kind: StatusBadgeKind) -> impl IntoElement {
    match kind {
        StatusBadgeKind::Live => view()
            .px_2()
            .py(px(3.0))
            .rounded(px(Radius::PILL))
            .bg(signal_live)
            .flex_row()
            .items_center()
            .gap_1()
            .child(
                view()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded(px(Radius::PILL))
                    .bg(AdaptiveColor::rgb(0xffffff, 0xffffff)),
            )
            .child(
                text("LIVE")
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(AdaptiveColor::rgb(0xffffff, 0xffffff)),
            ),
        StatusBadgeKind::Quality(label) => view()
            .px_2()
            .py(px(3.0))
            .rounded(px(Radius::BADGE))
            .border_curve(BorderCurve::Continuous)
            .bg(move || theme().accent)
            .border_1()
            .border_color(move || theme().primary.opacity(0.32))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().accent_foreground),
            ),
        StatusBadgeKind::Source(label) => view()
            .px_2()
            .py(px(3.0))
            .rounded(px(Radius::BADGE))
            .border_curve(BorderCurve::Continuous)
            .bg(move || theme().primary)
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().primary_foreground),
            ),
        StatusBadgeKind::Latency { ms, error } => {
            let (label, color_fn): (String, fn() -> AdaptiveColor) = match (ms, error) {
                (Some(val), _) if val < 150 => (format!("{val} ms"), signal_success),
                (Some(val), _) if val <= 600 => (format!("{val} ms"), signal_warning),
                (Some(val), _) => (format!("{val} ms"), signal_live),
                (None, Some(_)) => ("不可用".to_string(), signal_live),
                (None, None) => ("检测中".to_string(), signal_info),
            };
            view()
                .px_2()
                .py(px(2.0))
                .rounded(px(Radius::BADGE))
                .border_curve(BorderCurve::Continuous)
                .bg(move || color_fn().opacity(0.16))
                .border_1()
                .border_color(move || color_fn().opacity(0.35))
                .child(
                    text(label)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(color_fn),
                )
        }
    }
}

/// Unicode scalar-safe middle truncation for long URLs, paths, and identifiers (Kubai 029).
pub fn middle_truncate(input: &str, max_chars: usize) -> String {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return input.to_string();
    }
    let keep = max_chars - 1;
    let head_len = (keep as f32 * 0.56).round() as usize;
    let tail_len = keep.saturating_sub(head_len);
    let head: String = chars[..head_len].iter().collect();
    let tail: String = chars[chars.len() - tail_len..].iter().collect();
    format!("{head}…{tail}")
}
