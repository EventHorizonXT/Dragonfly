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
    /// Ultra-translucent Apple TV Clear Liquid Glass pills floating directly over live video.
    MediaGlass,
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
    // HIG-27: MediaGlass floats over video with crisp white transport controls, so it ALWAYS uses
    // a dedicated dark cinema backing in BOTH Light and Dark appearances (including Reduce Transparency).
    if matches!(kind, GlassKind::MediaGlass) {
        if cfg.reduce_transparency {
            return AdaptiveColor::rgb(0x141926, 0x141926);
        }
        let scale = 0.45 + 0.55 * cfg.intensity;
        let alpha = (0.62 * scale).clamp(0.48, 0.92);
        let dark_media = rgb(0x0c111d).to_hsla().alpha(alpha);
        return AdaptiveColor::new(dark_media, dark_media);
    }
    if cfg.reduce_transparency {
        return match kind {
            GlassKind::Sidebar => theme().sidebar,
            GlassKind::Modal => theme().popover,
            GlassKind::Toast | GlassKind::Hud => surface_elevated(),
            GlassKind::MediaGlass => AdaptiveColor::rgb(0x141926, 0x141926),
            GlassKind::Badge => theme().card,
            GlassKind::Chrome | GlassKind::Panel => theme().card,
        };
    }

    let base_dark_alpha = match kind {
        GlassKind::Chrome => 0.72,
        GlassKind::Sidebar => 0.78,
        GlassKind::Panel => 0.68,
        GlassKind::Hud => 0.66,
        GlassKind::MediaGlass => 0.24,
        GlassKind::Modal => 0.84,
        GlassKind::Toast => 0.82,
        GlassKind::Badge => 0.62,
    };
    let base_light_alpha = match kind {
        GlassKind::Chrome => 0.74,
        GlassKind::Sidebar => 0.80,
        GlassKind::Panel => 0.76,
        GlassKind::Hud => 0.78,
        GlassKind::MediaGlass => 0.30,
        GlassKind::Modal => 0.90,
        GlassKind::Toast => 0.88,
        GlassKind::Badge => 0.72,
    };

    // Scale tint by user intensity (0.0 -> almost clear lens, 1.0 -> calibrated, 1.5 -> richer tint)
    let scale = 0.25 + 0.75 * cfg.intensity;
    let dark_a = (base_dark_alpha * scale).clamp(0.08, 0.96);
    let light_a = (base_light_alpha * scale).clamp(0.10, 0.96);

    let (dark_base, light_base) = match kind {
        GlassKind::Sidebar => (0x0b0e16u32, 0xe8edf5u32),
        GlassKind::Modal => (0x121826u32, 0xffffffu32),
        GlassKind::Toast => (0x141b2bu32, 0xffffffu32),
        GlassKind::Hud | GlassKind::MediaGlass => (0x0c111du32, 0xf8fafdu32),
        GlassKind::Badge => (0x0a0e18u32, 0xffffffu32),
        GlassKind::Chrome | GlassKind::Panel => (0x101522u32, 0xffffffu32),
    };

    let light_hsla = rgb(light_base).to_hsla().alpha(light_a);
    let dark_hsla = rgb(dark_base).to_hsla().alpha(dark_a);
    AdaptiveColor::new(light_hsla, dark_hsla)
}

/// Computes the crisp rim border color for a glass element.
pub fn glass_border(kind: GlassKind, cfg: GlassConfig) -> AdaptiveColor {
    if matches!(kind, GlassKind::MediaGlass) {
        let rim = Hsla::from(Rgba::from(Color::rgba(
            0xff,
            0xff,
            0xff,
            if cfg.reduce_transparency { 0x48 } else { 0x3d },
        )));
        return AdaptiveColor::new(rim, rim);
    }
    if cfg.reduce_transparency {
        return match kind {
            GlassKind::Sidebar => theme().sidebar_border,
            _ => theme().border,
        };
    }

    let (light_a, dark_a) = match kind {
        GlassKind::Toast | GlassKind::Modal | GlassKind::Hud => (0x24u8, 0x26u8),
        GlassKind::MediaGlass => (0x34u8, 0x3du8),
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
            (30.0 * rim_scale) as u8,
            (10.0 * rim_scale) as u8,
            match kind {
                GlassKind::Modal => 92u8,
                GlassKind::Toast | GlassKind::Hud => 72u8,
                GlassKind::MediaGlass => 44u8,
                GlassKind::Panel | GlassKind::Chrome => 44u8,
                GlassKind::Sidebar | GlassKind::Badge => 28u8,
            },
        )
    } else {
        (
            (175.0 * rim_scale) as u8,
            (80.0 * rim_scale) as u8,
            match kind {
                GlassKind::Modal => 30u8,
                GlassKind::Toast | GlassKind::Hud => 22u8,
                GlassKind::MediaGlass => 16u8,
                GlassKind::Panel | GlassKind::Chrome => 14u8,
                GlassKind::Sidebar | GlassKind::Badge => 10u8,
            },
        )
    };

    let (blur_y, blur_r) = match kind {
        GlassKind::Modal => (12.0, 28.0),
        GlassKind::Toast => (8.0, 20.0),
        GlassKind::Hud => (6.0, 18.0),
        GlassKind::MediaGlass => (6.0, 16.0),
        GlassKind::Panel | GlassKind::Chrome => (4.0, 14.0),
        GlassKind::Sidebar | GlassKind::Badge => (2.0, 8.0),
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
        GlassKind::MediaGlass => 26.0,
        GlassKind::Toast | GlassKind::Hud => 22.0,
        GlassKind::Sidebar => 20.0,
        GlassKind::Chrome | GlassKind::Panel => 16.0,
        GlassKind::Badge => 10.0,
    };
    let saturate = if matches!(kind, GlassKind::MediaGlass) {
        1.85
    } else if cfg.is_dark {
        1.55
    } else {
        1.75
    };
    let brightness = if matches!(kind, GlassKind::MediaGlass) {
        1.06
    } else if cfg.is_dark {
        0.78 + 0.14 * cfg.intensity.min(1.0)
    } else {
        1.0 + 0.08 * cfg.intensity.min(1.0)
    };
    let glass_effect: nsh_core::Glass = match kind {
        GlassKind::MediaGlass => GlassEffect::Clear.interactive(),
        GlassKind::Badge | GlassKind::Toast => GlassEffect::Clear.into(),
        _ => GlassEffect::Regular.into(),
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
    let dur = crate::design::tokens::Motion::dur(crate::design::tokens::Motion::DUR_FAST);
    let focus_scale = if reduce_motion() { 1.0 } else { 1.06 };
    if focused {
        base.outline(px(2.5))
            .outline_color(move || theme().primary)
            .outline_offset(px(4.0))
            .transition_transform()
            .duration(dur)
            .ease_bezier(ease.0, ease.1, ease.2, ease.3)
            .scale(focus_scale)
    } else {
        base.transition_transform()
            .duration(dur)
            .ease_bezier(ease.0, ease.1, ease.2, ease.3)
            .scale(1.0)
    }
}

/// Subtle multi-stop iridescent Dragonfly aurora backdrop behind floating glass chrome
/// so Apple Liquid Glass refracts Arctic Sapphire & Dragonfly Teal depth instead of flat gray (Kubai 010 §0).
pub fn cinema_backdrop_layer() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .overflow_hidden()
        .child(
            // Top-left Apple Arctic Sapphire optical wash
            view()
                .absolute()
                .top(px(-150.0))
                .left(px(-90.0))
                .w(px(640.0))
                .h(px(460.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0x0071e326), rgba(0x4a9eff26)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
        .child(
            // Top-right Dragonfly wing Teal iridescent glint
            view()
                .absolute()
                .top(px(-110.0))
                .right(px(-110.0))
                .w(px(560.0))
                .h(px(420.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0x0e9f8b1f), rgba(0x38d9c01e)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
        .child(
            // Lower subtle deep sapphire horizon bloom
            view()
                .absolute()
                .bottom(px(-180.0))
                .left(px(260.0))
                .w(px(680.0))
                .h(px(420.0))
                .rounded(px(Radius::PILL))
                .bg_radial()
                .gradient_from(AdaptiveColor::new(rgba(0x3b82f614), rgba(0x2563eb1a)))
                .gradient_to(AdaptiveColor::TRANSPARENT),
        )
}
