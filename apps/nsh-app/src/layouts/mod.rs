//! Device-specific layout modules and `FormFactor` dispatch across Desktop, TV, and Mobile.

pub mod desktop;
pub mod mobile;
pub mod tv;

use nsh_core::prelude::*;

use crate::design::{FormFactor, resolve_form_factor};
use crate::state::AppStore;

/// Dispatches to the active device layout shell based on `layout_override` and host OS,
/// measuring window geometry at root for all shells (including TV) while keeping the
/// shell-independent iOS orientation/status-bar controller mounted at root (H10).
pub fn root_shell(store: AppStore) -> impl IntoElement {
    view()
        .size_full()
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            let h = bounds.size.height.0;
            if w > 100.0 {
                store.desktop_window_width.set(w);
            }
            if h > 100.0 {
                store.window_height.set(h);
            }
        })
        .child(dynamic(move || {
            let mode = store.layout_override.get();
            match resolve_form_factor(&mode) {
                FormFactor::Desktop => desktop::desktop_shell(store).into_element(),
                FormFactor::Tv => tv::tv_shell(store).into_element(),
                FormFactor::Mobile => mobile::mobile_shell(store).into_element(),
            }
        }))
        // H10: Mounted at shell root so switching layouts while in landscape still completes
        // Portrait + visible status bar restoration cleanly!
        .child(mobile::ios_orientation_guard_overlay(store))
}
