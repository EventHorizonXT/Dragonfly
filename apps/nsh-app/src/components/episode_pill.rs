//! Reusable concentric episode selection pill button with optional vector Play indicator.
//! Uses tight padding, `overflow_hidden`, and single-line ellipsis so episode names never
//! overflow button borders across macOS, Windows, iOS, and Android font metrics.

use core_model::Episode;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{Motion, Radius};

/// Renders a selectable episode capsule button with continuous `r = 12` corners and tabular digits.
pub fn episode_pill(
    episode: Episode,
    index: usize,
    test_id_str: String,
    is_active: bool,
    on_select: impl Fn(usize, Episode) + 'static,
) -> impl IntoElement {
    episode_pill_sized(
        episode,
        index,
        test_id_str,
        is_active,
        None,
        true,
        on_select,
    )
}

/// Renders an episode button with optional fixed width and theme-aware Play icon for the active episode.
pub fn episode_pill_sized(
    episode: Episode,
    index: usize,
    test_id_str: String,
    is_active: bool,
    width: Option<f32>,
    is_dark: bool,
    on_select: impl Fn(usize, Episode) + 'static,
) -> impl IntoElement {
    let label = episode.name.clone();
    let a11y_label = label.clone();
    let compact = width.is_some_and(|w| w < 108.0);
    let mut b = button()
        .test_id(&test_id_str)
        .accessibility_label(a11y_label)
        .accessibility_state(AccessibilityState {
            selected: is_active,
            ..Default::default()
        })
        .h(px(44.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .overflow_hidden()
        .rounded(px(Radius::CONTROL))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || {
            if is_active {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if is_active {
                theme().accent
            } else {
                theme().card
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
        .hover(|s| {
            s.bg(move || theme().accent)
                .border_color(move || theme().primary.opacity(0.6))
        })
        .active(|s| s.opacity(0.78))
        .on_press(move || on_select(index, episode.clone()));

    if let Some(w) = width {
        b = b.w(px(w)).flex_shrink_0();
    } else {
        b = b.px_3().flex_shrink_0();
    }

    let lbl = if compact {
        text(label).text_xs()
    } else {
        text(label).text_sm()
    };

    b.child(is_active.then(|| {
        view().flex_shrink_0().child(app_icon(
            AppIcon::Shared(TvIcon::Play),
            11.0,
            IconColors::primary(is_dark),
        ))
    }))
    .child(
        lbl.font_weight(if is_active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .tabular_nums()
        .number_of_lines(1)
        .min_w(px(0.0))
        .text_color(move || {
            if is_active {
                theme().accent_foreground
            } else {
                theme().card_foreground
            }
        }),
    )
}
