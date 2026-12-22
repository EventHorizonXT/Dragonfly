//! Device-specific layout modules and `FormFactor` dispatch across Desktop, TV, and Mobile.

pub mod desktop;
pub mod mobile;
pub mod tv;

use nsh_core::prelude::*;

use crate::design::{FormFactor, resolve_form_factor};
use crate::state::AppStore;

/// Dispatches to the active device layout shell based on `layout_override` and host OS.
pub fn root_shell(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let mode = store.layout_override.get();
        match resolve_form_factor(&mode) {
            FormFactor::Desktop => desktop::desktop_shell(store).into_element(),
            FormFactor::Tv => tv::tv_shell(store).into_element(),
            FormFactor::Mobile => mobile::mobile_shell(store).into_element(),
        }
    })
}
