//! Mobile "Pocket Liquid Glass" layout shell (Infuse / VidHub style):
//! ambient cinema glow, floating top toast, bottom 4-tab interactive Liquid Glass dock,
//! gesture-driven portrait/landscape playback, and unified "我的" hub.

pub mod detail;
pub mod discover;
pub mod dock;
pub mod live;
pub mod mine;
pub mod player;
pub mod repo_modal;
pub mod search;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::design::{cinema_backdrop_layer, floating_toast_bottom};
use crate::router::Route;
use crate::state::AppStore;

/// Renders the complete Mobile shell (iOS / Android / manual `"mobile"` override).
pub fn mobile_shell(store: AppStore) -> impl IntoElement {
    view()
        .test_id("mobile-root")
        .relative()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .overflow_hidden()
        .child(cinema_backdrop_layer())
        .child(
            view()
                .flex_1()
                .child(dynamic(move || match store.route.get() {
                    Route::Discover => discover::mobile_discover_view(store).into_element(),
                    Route::Search => search::mobile_search_view(store).into_element(),
                    Route::Detail { .. } => detail::mobile_detail_view(store).into_element(),
                    Route::Player => player::mobile_player_view(store).into_element(),
                    Route::Live => live::mobile_live_view(store).into_element(),
                    Route::History | Route::Favorites | Route::Settings => {
                        mine::mobile_mine_view(store).into_element()
                    }
                })),
        )
        .child(floating_toast_bottom(store, 80.0))
        .child(dock::mobile_dock(store))
        .child(repo_modal::mobile_repo_modal(store))
}
