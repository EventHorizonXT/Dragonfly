//! Desktop shell layout: ambient cinema glow + collapsible Liquid Glass sidebar
//! + floating glass top bar + floating top-center toast + routed content + repo modal
//! + desktop keyboard shortcuts (`Space`, `←/→`, `↑/↓`, `F`, `Esc`, `Cmd/Ctrl+K`).

pub mod detail;
pub mod discover;
pub mod library;
pub mod live;
pub mod player;
pub mod repo_modal;
pub mod search;
pub mod settings;
pub mod sidebar;
pub mod topbar;

use std::path::PathBuf;

use nsh_base::theme;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::design::{cinema_backdrop_layer, floating_toast};
use crate::router::Route;
use crate::state::AppStore;

/// Renders the Atelier Liquid Glass desktop shell (macOS / Windows / Linux).
pub fn desktop_shell(store: AppStore) -> impl IntoElement {
    bind_desktop_shortcuts(store);

    view()
        .test_id("desktop-root")
        .relative()
        .flex_1()
        .flex_row()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .overflow_hidden()
        .on_file_drop(move |ev: &FileDropEvent| {
            if let Some(uri) = ev.uris.first() {
                let path = uri
                    .strip_prefix("file://")
                    .map(|p| p.replace("%20", " "))
                    .unwrap_or_else(|| uri.clone());
                store.open_local_file(PathBuf::from(path));
            }
        })
        // Ambient multi-stop glow so Liquid Glass refracts warm/cool theater depth
        .child(cinema_backdrop_layer())
        .child(sidebar::desktop_sidebar(store))
        .child(
            view()
                .relative()
                .flex_1()
                .child(topbar::desktop_topbar(store))
                .child(
                    view()
                        .flex_1()
                        .child(dynamic(move || match store.route.get() {
                            Route::Discover => discover::discover_view(store).into_element(),
                            Route::Search => search::search_view(store).into_element(),
                            Route::Detail { .. } => detail::detail_view(store).into_element(),
                            Route::Player => player::player_view(store).into_element(),
                            Route::Live => live::live_view(store).into_element(),
                            Route::History => library::history_view(store).into_element(),
                            Route::Favorites => library::favorites_view(store).into_element(),
                            Route::Settings => settings::settings_view(store).into_element(),
                        })),
                ),
        )
        // Floating top-center Liquid Glass toast (zero layout shift)
        .child(floating_toast(store))
        .child(repo_modal::repo_config_modal(store))
}

fn bind_desktop_shortcuts(store: AppStore) {
    let not_editing = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };

    // Cmd+K (macOS) / Ctrl+K (Windows/Linux): jump directly to aggregate search
    on_key_with(
        "mod+k",
        KeyOptions {
            when: When::Always,
            ..not_editing
        },
        move |_| {
            store.navigate_root(Route::Search);
        },
    );

    // Space: toggle play/pause on Player or Live screens
    on_key_with("space", not_editing, move |_| {
        if matches!(store.route.get_untracked(), Route::Player | Route::Live) {
            store.toggle_play_pause();
        }
    });

    // Left / Right: seek -10s / +10s during VOD playback
    on_key_with("left", not_editing, move |_| {
        if matches!(store.route.get_untracked(), Route::Player) {
            store.seek_relative(-10_000);
        }
    });
    on_key_with("right", not_editing, move |_| {
        if matches!(store.route.get_untracked(), Route::Player) {
            store.seek_relative(10_000);
        }
    });

    // Up / Down: adjust volume in Player, or switch channel in Live
    on_key_with("up", not_editing, move |_| {
        match store.route.get_untracked() {
            Route::Player => store.adjust_volume(10),
            Route::Live => store.step_live_channel(-1),
            _ => {}
        }
    });
    on_key_with("down", not_editing, move |_| {
        match store.route.get_untracked() {
            Route::Player => store.adjust_volume(-10),
            Route::Live => store.step_live_channel(1),
            _ => {}
        }
    });

    // F: toggle fullscreen mode
    on_key_with("f", not_editing, move |_| {
        if matches!(store.route.get_untracked(), Route::Player | Route::Live) {
            store.player_fullscreen.update(|v| *v = !*v);
        }
    });

    // Escape: close modal, exit fullscreen, or navigate back
    on_key_with("escape", not_editing, move |_| {
        if store.repo_modal_open.get_untracked() {
            store.repo_modal_open.set(false);
        } else if store.player_fullscreen.get_untracked() {
            store.player_fullscreen.set(false);
        } else {
            store.go_back();
        }
    });
}
