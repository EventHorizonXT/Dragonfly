//! Lightweight FongMi TV sub-page header with Back icon button and page title.
//! Used by History, Favorites, and Settings sub-pages (Home uses its own FongMi toolbar).

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};

/// Renders a crisp flat sub-page header bar with back button and optional right action.
pub fn tv_subpage_header(
    store: AppStore,
    focus: TvFocus,
    icon: TvIcon,
    icon_hex: &'static str,
    title: &'static str,
    back_zone: TvZone,
    back_idx: usize,
) -> impl IntoElement {
    let is_focused = move || focus.is(back_zone, back_idx);
    let back_ref = tv_focus_ref(is_focused);

    view()
        .flex_row()
        .items_center()
        .gap(px(16.0))
        .child(
            view()
                .test_id("tv-subpage-back")
                .element_ref(&back_ref)
                .w(px(44.0))
                .h(px(44.0))
                .rounded(px(12.0))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0x252f44, 0x252f44)
                    } else {
                        AdaptiveColor::rgb(0x161b28, 0x161b28)
                    }
                })
                .border_2()
                .border_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                    } else {
                        AdaptiveColor::rgb(0x242c3f, 0x242c3f)
                    }
                })
                .on_press(move || focus.back(store))
                .child(tv_icon(TvIcon::Back, 20.0, "#F8FAFC")),
        )
        .child(tv_icon(icon, 24.0, icon_hex))
        .child(
            text(title)
                .text_size(px(24.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xffffff)),
        )
}
