//! Unified "Nocturne Cinema" design system for OmniBox across Desktop, TV, and Mobile.

pub mod platform;
pub mod primitives;
pub mod surface;
pub mod tokens;

pub use platform::{FormFactor, resolve_form_factor};
pub use primitives::{
    ButtonVariant, EmptySize, StatusBadgeKind, app_button, app_button_content, app_button_touch,
    empty_state, floating_toast, floating_toast_bottom, middle_truncate, segmented_control,
    segmented_control_enabled, segmented_control_full_width, skeleton_poster_grid, skeleton_rows,
    status_badge, toggle_switch,
};
pub use surface::{
    GlassKind, apply_flat_tv_surface, apply_liquid_glass, apply_native_sidebar_backdrop,
    cinema_backdrop_layer,
};
pub use tokens::{
    GlassConfig, Motion, Radius, Spacing, hit_slop_touch, inner_radius, is_store_dark,
    shortcut_badge, signal_info, signal_live, signal_success, signal_warning, surface_elevated,
    trigger_haptic, ui_tooltip,
};
