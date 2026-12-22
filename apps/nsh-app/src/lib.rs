//! OmniBox NSH application root crate (macOS / Windows / Linux desktop MVP + shared design system).

pub mod components;
pub mod design;
pub mod layouts;
pub mod router;
pub mod state;

use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

use crate::layouts::root_shell;
use crate::state::AppStore;

/// Exports OmniBox components to NSH runners & test harnesses.
#[native_module("omnibox/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    registry.assets(assets!());
}

/// Root OmniBox component mounted by `nsh run`, `nsh package`, `nsh test`, and `cargo run`.
#[component]
pub fn App() -> impl IntoElement {
    let store = AppStore::new();
    app_window()
        .id("main")
        .title("Dragonfly · 蜻蜓")
        .content(move || root_shell(store))
}
