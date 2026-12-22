//! Reusable cinema poster card with fixed 2:3 ratio (zero layout shift),
//! concentric continuous corners (Kubai 004), frosted overlay badges, and
//! deterministic cinema art wash when no cover image is rendered locally.

use core_model::VodSummary;
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::design::{Motion, Radius, inner_radius};

/// Computes a deterministic cinema poster gradient pair from the title hash.
fn poster_palette(title: &str) -> (AdaptiveColor, AdaptiveColor) {
    let mut hash: u64 = 14695981039346656037;
    for b in title.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    match hash % 6 {
        0 => (
            AdaptiveColor::rgb(0x2b2318, 0x2b2013),
            AdaptiveColor::rgb(0x161411, 0x111116),
        ),
        1 => (
            AdaptiveColor::rgb(0x182536, 0x162235),
            AdaptiveColor::rgb(0x10151e, 0x0e1017),
        ),
        2 => (
            AdaptiveColor::rgb(0x2f1b1f, 0x2b171b),
            AdaptiveColor::rgb(0x161214, 0x110f14),
        ),
        3 => (
            AdaptiveColor::rgb(0x172b25, 0x142620),
            AdaptiveColor::rgb(0x0f1614, 0x0e1212),
        ),
        4 => (
            AdaptiveColor::rgb(0x262134, 0x221c30),
            AdaptiveColor::rgb(0x14131a, 0x101016),
        ),
        _ => (
            AdaptiveColor::rgb(0x2d241c, 0x291f17),
            AdaptiveColor::rgb(0x161412, 0x111014),
        ),
    }
}

/// Renders a pressable 2:3 cinema poster card with concentric frosted overlay pills.
/// Honors `reduce_transparency` (Kubai 010 §6) by switching overlay badges to solid surfaces.
pub fn poster_card(
    vod: VodSummary,
    test_id_str: String,
    show_site_badge: bool,
    reduce_transparency: bool,
    on_open: impl Fn(String, String) + 'static,
) -> impl IntoElement {
    let site_key = vod.site_key.clone();
    let vod_id = vod.vod_id.clone();
    let title = vod.title.clone();
    let remarks = vod.remarks.clone();
    let year = vod.year.clone().unwrap_or_default();
    let poster_initial = title.chars().next().unwrap_or('影').to_string();
    let (grad_top, grad_bottom) = poster_palette(&title);

    let card_r = Radius::CARD; // 16
    let inner_pad = 8.0;
    let badge_r = inner_radius(card_r, inner_pad); // 8

    view()
        .test_id(&test_id_str)
        .w(px(176.0))
        .rounded(px(card_r))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .cursor_pointer()
        .transition_colors()
        .duration(Motion::DUR_FAST)
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .hover(|s| s.border_color(move || theme().primary))
        .active(|s| s.opacity(0.84))
        .on_press(move || on_open(site_key.clone(), vod_id.clone()))
        .child(
            // Fixed 2:3 cinema poster cover area (zero CLS)
            view()
                .h(px(210.0))
                .p(px(inner_pad))
                .justify_between()
                .bg_linear_to_b()
                .gradient_from(grad_top)
                .gradient_to(grad_bottom)
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .gap_1()
                        .child(if show_site_badge {
                            view()
                                .px_2()
                                .py(px(3.0))
                                .rounded(px(badge_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().primary)
                                .child(
                                    text(vod.site_key.clone())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1)
                                        .text_color(move || theme().primary_foreground),
                                )
                        } else {
                            view()
                        })
                        .child(if !year.is_empty() {
                            let badge = view()
                                .px_2()
                                .py(px(3.0))
                                .rounded(px(badge_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(if reduce_transparency {
                                    AdaptiveColor::rgb(0x16171d, 0x16171d)
                                } else {
                                    AdaptiveColor::new(rgba(0x0c0d1199), rgba(0x0c0d11a8))
                                })
                                .border_1()
                                .border_color(AdaptiveColor::new(
                                    rgba(0xffffff26),
                                    rgba(0xffffff1f),
                                ))
                                .child(
                                    text(year)
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(AdaptiveColor::rgb(0xf2f2f5, 0xf2f2f5)),
                                );
                            if reduce_transparency {
                                badge.backdrop_filter_none()
                            } else {
                                badge.backdrop_blur(px(10.0))
                            }
                        } else {
                            view()
                        }),
                )
                .child(
                    view().flex_1().items_center().justify_center().child(
                        text(poster_initial)
                            .text_size(px(42.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(AdaptiveColor::new(rgba(0xf4c76b99), rgba(0xf4c76b88))),
                    ),
                )
                .child(if !remarks.is_empty() {
                    let badge = view()
                        .self_start()
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(badge_r))
                        .border_curve(BorderCurve::Continuous)
                        .bg(if reduce_transparency {
                            AdaptiveColor::rgb(0x16171d, 0x16171d)
                        } else {
                            AdaptiveColor::new(rgba(0x0c0d11a8), rgba(0x0c0d11b8))
                        })
                        .border_1()
                        .border_color(AdaptiveColor::new(rgba(0xffffff28), rgba(0xffffff1f)))
                        .child(
                            text(remarks)
                                .text_xs()
                                .number_of_lines(1)
                                .text_color(AdaptiveColor::rgb(0xf2f2f5, 0xf2f2f5)),
                        );
                    if reduce_transparency {
                        badge.backdrop_filter_none()
                    } else {
                        badge.backdrop_blur(px(10.0))
                    }
                } else {
                    view()
                }),
        )
        .child(
            // Fixed-height title footer preventing ragged grid rows
            view().p_3().h(px(58.0)).justify_center().child(
                text(title)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .number_of_lines(2)
                    .text_color(move || theme().card_foreground),
            ),
        )
}
