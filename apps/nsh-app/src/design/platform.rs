//! Form factor detection and override routing across Desktop, TV, and Mobile layouts.

use nsh_core::platform::Os;

/// Device UI layout morphology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFactor {
    /// macOS / Windows / Linux: Atelier Liquid Glass sidebar + topbar + keyboard/mouse.
    Desktop,
    /// Android TV / 10-foot UI: flat high-contrast D-Pad focus grid (0 blur, 0 shadow).
    Tv,
    /// iOS / Android phones & tablets: bottom tabs + touch gestures.
    Mobile,
}

/// Resolves the active `FormFactor` from the persisted user override string
/// (`"auto"`, `"desktop"`, `"tv"`, `"mobile"`), falling back to any compile-time
/// packaging default (`DRAGONFLY_DEFAULT_FORM_FACTOR`) and then runtime OS detection.
pub fn resolve_form_factor(override_mode: &str) -> FormFactor {
    match override_mode {
        "desktop" => FormFactor::Desktop,
        "tv" => FormFactor::Tv,
        "mobile" => FormFactor::Mobile,
        _ => match option_env!("DRAGONFLY_DEFAULT_FORM_FACTOR") {
            Some("tv") => FormFactor::Tv,
            Some("mobile") => FormFactor::Mobile,
            Some("desktop") => FormFactor::Desktop,
            _ => match nsh_core::element::try_os() {
                Some(Os::Ios | Os::Android) => FormFactor::Mobile,
                _ => FormFactor::Desktop,
            },
        },
    }
}
