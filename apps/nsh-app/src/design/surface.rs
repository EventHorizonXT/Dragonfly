//! Optical surface builders:
//! - Desktop/Mobile Atelier Liquid Glass (Kubai 010) with continuous corners,
//!   native `GlassEffect`, backdrop filters, inset specular rim + outer depth shadows,
//!   and solid high-contrast fallback for `reduce_transparency`.
//! - Flat TV focus surfaces (strictly 0 blur, 0 shadow) for 60fps D-Pad performance.
//! - Ambient cinema glow backdrop so glass genuinely refracts rich color.

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_core::{Color, GlassEffect};

use crate::design::tokens::{GlassConfig, Radius, surface_elevated};

/// Optical glass role calibrating blur, tint density, and specular rim strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassKind {
    /// Floating top toolbar / search header.
    Chrome,
    /// Translucent left/right navigation sidebars.
    Sidebar,
    /// Hero spotlights, settings cards, grouped content panels.
    Panel,
    /// Floating player transport HUD over deep video canvas.
    Hud,
    /// Modal dialog overlay surface.
    Modal,
    /// Floating top-center toast pill.
    Toast,
    /// Small frosted badges overlaid on posters.
    Badge,
}

/// Computes the adaptive surface fill for a glass element under the active `GlassConfig`.
pub fn glass_tint(kind: GlassKind, cfg: GlassConfig) -> AdaptiveColor {
    let cfg = cfg.clamped();
    if cfg.reduce_transparency {
        return match kind {
            GlassKind::Sidebar => theme().sidebar,
            GlassKind::Modal => theme().popover,
            GlassKind::Toast | GlassKind::Hud => surface_elevated(),
            GlassKind::Badge => theme().card,
            GlassKind::Chrome | GlassKind::Panel => theme().card,
        };
    }

    let base_dark_alpha = match kind {
        GlassKind::Chrome => 0.72,
        GlassKind::Sidebar => 0.78,
        GlassKind::Panel => 0.68,
        GlassKind::Hud => 0.66,
        GlassKind::Modal => 0.84,
        GlassKind::Toast => 0.82,
        GlassKind::Badge => 0.62,
    };
    let base_light_alpha = match kind {
        GlassKind::Chrome => 0.74,
        GlassKind::Sidebar => 0.80,
        GlassKind::Panel => 0.76,
        GlassKind::Hud => 0.78,
        GlassKind::Modal => 0.90,
        GlassKind::Toast => 0.88,
        GlassKind::Badge => 0.72,
    };

    // Scale tint by user intensity (0.0 -> almost clear lens, 1.0 -> calibrated, 1.5 -> richer tint)
    let scale = 0.25 + 0.75 * cfg.intensity;
    let dark_a = (base_dark_alpha * scale).clamp(0.08, 0.96);
    let light_a = (base_light_alpha * scale).clamp(0.10, 0.96);

    let (dark_base, light_base) = match kind {
        GlassKind::Sidebar => (0x0e0f13u32, 0xefece5u32),
        GlassKind::Modal => (0x16171du32, 0xffffffu32),
        GlassKind::Toast => (0x181920u32, 0xffffffu32),
        GlassKind::Hud => (0x101116u32, 0xfaf9f6u32),
        GlassKind::Badge => (0x0c0d11u32, 0xffffffu32),
        GlassKind::Chrome | GlassKind::Panel => (0x121218u32, 0xffffffu32),
    };

    let light_hsla = rgb(light_base).to_hsla().alpha(light_a);
    let dark_hsla = rgb(dark_base).to_hsla().alpha(dark_a);
    AdaptiveColor::new(light_hsla, dark_hsla)
}

/// Computes the crisp rim border color for a glass element.
pub fn glass_border(kind: GlassKind, cfg: GlassConfig) -> AdaptiveColor {
    if cfg.reduce_transparency {
        return match kind {
            GlassKind::Sidebar => theme().sidebar_border,
            _ => theme().border,
        };
    }

    let (light_a, dark_a) = match kind {
        GlassKind::Toast | GlassKind::Modal | GlassKind::Hud => (0x24u8, 0x26u8),
        GlassKind::Badge => (0x38u8, 0x2au8),
        GlassKind::Chrome | GlassKind::Panel | GlassKind::Sidebar => (0x1cu8, 0x1cu8),
    };

    let light_col = Color::rgba(0x14, 0x14, 0x18, light_a);
    let dark_col = Color::rgba(0xff, 0xff, 0xff, dark_a);
    AdaptiveColor::new(
        Hsla::from(Rgba::from(light_col)),
        Hsla::from(Rgba::from(dark_col)),
    )
}

/// Builds layered inset specular highlight + outer contact/depth shadows (Kubai 010 §1).
pub fn glass_shadows(kind: GlassKind, cfg: GlassConfig) -> Vec<BoxShadow> {
    if cfg.reduce_transparency {
        return Vec::new();
    }

    let intensity = cfg.clamped().intensity;
    let rim_scale = (0.55 + 0.45 * intensity).clamp(0.4, 1.25);
    let (hi_alpha, lo_alpha, outer_alpha) = if cfg.is_dark {
        (
            (36.0 * rim_scale) as u8,
            (12.0 * rim_scale) as u8,
            match kind {
                GlassKind::Modal => 140u8,
                GlassKind::Toast | GlassKind::Hud => 115u8,
                GlassKind::Panel | GlassKind::Chrome => 72u8,
                GlassKind::Sidebar | GlassKind::Badge => 44u8,
            },
        )
    } else {
        (
            (195.0 * rim_scale) as u8,
            (95.0 * rim_scale) as u8,
            match kind {
                GlassKind::Modal => 46u8,
                GlassKind::Toast | GlassKind::Hud => 32u8,
                GlassKind::Panel | GlassKind::Chrome => 20u8,
                GlassKind::Sidebar | GlassKind::Badge => 14u8,
            },
        )
    };

    let (blur_y, blur_r) = match kind {
        GlassKind::Modal => (18.0, 40.0),
        GlassKind::Toast => (12.0, 28.0),
        GlassKind::Hud => (10.0, 24.0),
        GlassKind::Panel | GlassKind::Chrome => (6.0, 20.0),
        GlassKind::Sidebar | GlassKind::Badge => (2.0, 10.0),
    };

    vec![
        // Top-left thick-slab specular highlight
        BoxShadow {
            offset_x: px(1.0),
            offset_y: px(1.0),
            blur: px(1.0),
            spread: px(-0.5),
            color: Color::rgba(255, 255, 255, hi_alpha),
            inset: true,
        },
        // Bottom-right soft inner reflection
        BoxShadow {
            offset_x: px(-1.0),
            offset_y: px(-1.0),
            blur: px(1.0),
            spread: px(-0.5),
            color: Color::rgba(255, 255, 255, lo_alpha),
            inset: true,
        },
        // Crisp 0.5px outer edge definition
        BoxShadow {
            offset_x: px(0.0),
            offset_y: px(0.0),
            blur: px(0.0),
            spread: px(0.5),
            color: if cfg.is_dark {
                Color::rgba(0, 0, 0, 88)
            } else {
                Color::rgba(20, 20, 24, 16)
            },
            inset: false,
        },
        // Ambient depth shadow
        BoxShadow {
            offset_x: px(0.0),
            offset_y: px(blur_y),
            blur: px(blur_r),
            spread: px(0.0),
            color: Color::rgba(0, 0, 0, outer_alpha),
            inset: false,
        },
    ]
}

/// Applies the Atelier Liquid Glass optical surface treatment to any NSH styled element.
/// Falls back cleanly to solid high-contrast surface when `reduce_transparency` is enabled.
pub fn apply_liquid_glass<E: Styled>(el: E, kind: GlassKind, cfg: GlassConfig) -> E {
    let cfg = cfg.clamped();
    let el = el
        .border_curve(BorderCurve::Continuous)
        .bg(glass_tint(kind, cfg))
        .border_1()
        .border_color(glass_border(kind, cfg));

    if cfg.reduce_transparency {
        return el.backdrop_filter_none().shadow_none();
    }

    let blur_px = match kind {
        GlassKind::Modal => 28.0,
        GlassKind::Toast | GlassKind::Hud => 22.0,
        GlassKind::Sidebar => 20.0,
        GlassKind::Chrome | GlassKind::Panel => 16.0,
        GlassKind::Badge => 10.0,
    };
    let saturate = if cfg.is_dark { 1.55 } else { 1.75 };
    let brightness = if cfg.is_dark {
        0.78 + 0.14 * cfg.intensity.min(1.0)
    } else {
        1.0 + 0.08 * cfg.intensity.min(1.0)
    };
    let glass_effect = match kind {
        GlassKind::Badge | GlassKind::Toast => GlassEffect::Clear,
        _ => GlassEffect::Regular,
    };

    el.glass_effect(glass_effect)
        .backdrop_blur(px(blur_px))
        .backdrop_saturate(saturate)
        .backdrop_brightness(brightness)
        .shadow(glass_shadows(kind, cfg))
}

/// Applies macOS native `NSVisualEffectView` sidebar backdrop material when transparency is enabled.
pub fn apply_native_sidebar_backdrop<E: Interactive + Styled>(
    el: E,
    reduce_transparency: bool,
) -> E {
    if reduce_transparency {
        el.macos_backdrop(None)
    } else {
        let mut backdrop = MacOsBackdrop::default();
        backdrop.material = MacOsBackdropMaterial::Sidebar;
        backdrop.blending = MacOsBackdropBlending::WithinWindow;
        backdrop.state = MacOsBackdropState::FollowsWindowActiveState;
        el.macos_backdrop(Some(backdrop))
    }
}

/// Flat high-contrast TV surface builder (Milestone 2 ready):
/// **STRICTLY 0 blur, 0 shadow** — uses crisp solid surfaces, 1px hairline border,
/// and a bold 2.5px Cinema Amber outer outline + `1.06x` scale on D-Pad focus.
pub fn apply_flat_tv_surface<E: Styled>(el: E, focused: bool) -> E {
    let base = el
        .rounded(px(Radius::CARD))
        .border_curve(BorderCurve::Continuous)
        .bg(move || {
            if focused {
                surface_elevated()
            } else {
                theme().card
            }
        })
        .border_1()
        .border_color(move || {
            if focused {
                theme().primary
            } else {
                theme().border
            }
        })
        .backdrop_filter_none()
        .shadow_none();

    let ease = crate::design::tokens::Motion::EASE_OUT_STRONG;
    let dur = crate::design::tokens::Motion::DUR_FAST;
    if focused {
        base.outline(px(2.5))
            .outline_color(move || theme().primary)
            .outline_offset(px(4.0))
            .transition_transform()
            .duration(dur)
            .ease_bezier(ease.0, ease.1, ease.2, ease.3)
            .scale(1.06)
    } else {
        base.transition_transform()
            .duration(dur)
            .ease_bezier(ease.0, ease.1, ease.2, ease.3)
            .scale(1.0)
    }
}

/// Subtle multi-stop ambient cinema glow rendered behind floating glass chrome
/// so Liquid Glass genuinely refracts rich amber/slate depth instead of flat gray (Kubai 010 §0).
pub fn cinema_backdrop_layer() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .overflow_hidden()
        .child(
            // Top-left warm Cinema Amber projector wash
            view()
                .absolute()
                .top(px(-140.0))
                .left(px(-80.0))
                .w(px(620.0))
                .h(px(460.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0xe5a93c28), rgba(0xe5a93c22)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
        .child(
            // Top-right cool theater slate/sapphire wash
            view()
                .absolute()
                .top(px(-120.0))
                .right(px(-100.0))
                .w(px(580.0))
                .h(px(440.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0x3e8ede1f), rgba(0x3e8ede1c)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
        .child(
            // Lower subtle crimson/amber horizon glow
            view()
                .absolute()
                .bottom(px(-160.0))
                .left(px(280.0))
                .w(px(680.0))
                .h(px(420.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0xb87d1418), rgba(0x7c51071a)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
}
