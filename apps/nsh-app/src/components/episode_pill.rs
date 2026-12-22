//! Reusable concentric episode selection pill button (Kubai 004 + 011).

use core_model::Episode;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::Motion;

/// Renders a selectable episode capsule pill with continuous `r = 10` corners.
pub fn episode_pill(
    episode: Episode,
    index: usize,
    test_id_str: String,
    is_active: bool,
    on_select: impl Fn(usize, Episode) + 'static,
) -> impl IntoElement {
    let label = episode.name.clone();
    button()
        .test_id(&test_id_str)
        .px_4()
        .py_2()
        .rounded(px(10.0))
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
                theme().primary
            } else {
                theme().secondary
            }
        })
        .cursor_pointer()
        .transition_colors()
        .duration(Motion::DUR_FAST)
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .hover(|s| {
            s.bg(move || {
                if is_active {
                    theme().primary
                } else {
                    theme().accent
                }
            })
            .border_color(move || theme().primary.opacity(0.5))
        })
        .active(|s| s.opacity(0.78))
        .on_press(move || on_select(index, episode.clone()))
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || {
                    if is_active {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}
