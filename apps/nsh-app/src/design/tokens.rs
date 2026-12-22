//! Design tokens on a strict 4px grid with concentric radii (Kubai 004),
//! calibrated motion curves (Kubai 011), and semantic Nocturne Cinema colors.

use nsh_base::theme;
use nsh_core::prelude::{AdaptiveColor, rgba};

use crate::state::AppStore;

/// 4px grid spacing scale shared across all layouts and components.
pub struct Spacing;

impl Spacing {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const TV_SAFE: f32 = 32.0;
}

/// Concentric corner radii (Kubai 004: `r = max(4, R - p)`).
pub struct Radius;

impl Radius {
    /// Dialogs and modals (padding 16 -> inner 8, or padding 12 -> inner 12).
    pub const MODAL: f32 = 24.0;
    /// Floating docks, player HUD overlays, and hero cards.
    pub const DOCK: f32 = 20.0;
    /// Standard poster cards, grouped settings panels, floating toasts.
    pub const CARD: f32 = 16.0;
    /// Inputs, primary controls, segmented tracks, list rows.
    pub const CONTROL: f32 = 12.0;
    /// Inner badges, chips, episode pills nested inside cards/controls.
    pub const BADGE: f32 = 8.0;
    /// Full capsule / circular pills.
    pub const PILL: f32 = 999.0;
}

/// Computes the concentric inner corner radius from outer radius and padding (Kubai 004).
/// Never drops below `4.0`.
#[inline]
pub const fn inner_radius(outer: f32, padding: f32) -> f32 {
    let r = outer - padding;
    if r < 4.0 { 4.0 } else { r }
}

/// Motion timing and cubic-bezier curves (Kubai 011).
pub struct Motion;

impl Motion {
    /// Anything entering (toasts, dialogs, drawers, menus).
    pub const EASE_OUT: (f32, f32, f32, f32) = (0.0, 0.0, 0.58, 1.0);
    /// Small parts settling right after click (icons, labels, selected pills).
    pub const EASE_OUT_STRONG: (f32, f32, f32, f32) = (0.22, 1.0, 0.36, 1.0);
    /// Anything leaving (exits only).
    pub const EASE_IN: (f32, f32, f32, f32) = (0.42, 0.0, 1.0, 1.0);
    /// On-screen repositioning (tab indicator, sidebar width, segmented thumb).
    pub const EASE_IN_OUT: (f32, f32, f32, f32) = (0.42, 0.0, 0.58, 1.0);
    /// Small playful confirmations (toggle knob, favorite star pop).
    pub const EASE_OVERSHOOT: (f32, f32, f32, f32) = (0.34, 1.56, 0.64, 1.0);

    pub const DUR_FAST: f32 = 140.0;
    pub const DUR_SM: f32 = 180.0;
    pub const DUR_MD: f32 = 260.0;
    pub const DUR_LG: f32 = 360.0;
}

/// Live on-air crimson semantic color from `theme.json`.
pub fn signal_live() -> AdaptiveColor {
    theme()
        .color("signal-live")
        .unwrap_or_else(|| AdaptiveColor::rgb(0xdc2626, 0xe5484d))
}

/// Emerald success / low-latency semantic color from `theme.json`.
pub fn signal_success() -> AdaptiveColor {
    theme()
        .color("signal-success")
        .unwrap_or_else(|| AdaptiveColor::rgb(0x15803d, 0x30a46c))
}

/// Amber warning / medium-latency semantic color from `theme.json`.
pub fn signal_warning() -> AdaptiveColor {
    theme()
        .color("signal-warning")
        .unwrap_or_else(|| AdaptiveColor::rgb(0xb45309, 0xf5a623))
}

/// Blue informational semantic color from `theme.json`.
pub fn signal_info() -> AdaptiveColor {
    theme()
        .color("signal-info")
        .unwrap_or_else(|| AdaptiveColor::rgb(0x1d4ed8, 0x3e8ede))
}

/// Elevated panel surface semantic color from `theme.json`.
pub fn surface_elevated() -> AdaptiveColor {
    theme()
        .color("surface-elevated")
        .unwrap_or_else(|| AdaptiveColor::rgb(0xfaf9f6, 0x1e1f26))
}

/// Subtle hairline border color tuned for dark/light cinema surfaces.
pub fn hairline_border() -> AdaptiveColor {
    AdaptiveColor::new(rgba(0x1414181a), rgba(0xffffff1a))
}

/// Runtime parameters driving Liquid Glass optical rendering and accessibility fallback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassConfig {
    /// Tint intensity multiplier in `0.0..=1.5` (`1.0` is calibrated default).
    pub intensity: f32,
    /// Accessibility fallback: solid surface with crisp 1px border, zero blur/translucency.
    pub reduce_transparency: bool,
    /// Whether the active appearance is dark mode.
    pub is_dark: bool,
}

impl Default for GlassConfig {
    fn default() -> Self {
        Self {
            intensity: 1.0,
            reduce_transparency: false,
            is_dark: true,
        }
    }
}

impl GlassConfig {
    /// Clamps intensity into the valid Kubai 010 range `0.0..=1.5`.
    pub fn clamped(mut self) -> Self {
        self.intensity = self.intensity.clamp(0.0, 1.5);
        self
    }

    /// Reads the live reactive `GlassConfig` from `AppStore`.
    pub fn from_store(store: AppStore) -> Self {
        let is_dark = store.appearance_mode.with(|m| m != "light");
        Self {
            intensity: store.glass_intensity.get().clamp(0.0, 1.5),
            reduce_transparency: store.reduce_transparency.get(),
            is_dark,
        }
    }
}
