//! TV 10-foot Cinema Editorial Flat layout shell.
//! Strictly flat surfaces with crisp hairlines and amber D-Pad focus outlines.

pub mod detail;
pub mod discover;
pub mod focus;
pub mod library;
pub mod live;
pub mod menu_overlay;
pub mod player;
pub mod repo_modal;
pub mod search;
pub mod settings;
pub mod top_rail;

use nsh_base::theme;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing};
use crate::router::Route;
use crate::state::AppStore;

use self::focus::TvFocus;

/// Renders the complete TV shell with D-Pad remote bindings, flat chrome,
/// quick menu overlay (`m`), flat status banner, and flat repo modal.
pub fn tv_shell(store: AppStore) -> impl IntoElement {
    let focus = TvFocus::new(store);
    bind_tv_keys(store, focus);

    view()
        .test_id("tv-root")
        .relative()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .overflow_hidden()
        .child(when(
            move || {
                !matches!(store.route.get(), Route::Live | Route::Player)
                    || store.tv_menu_open.get()
            },
            move || top_rail::tv_top_rail(store, focus),
        ))
        .child(
            view()
                .flex_1()
                .child(dynamic(move || match store.route.get() {
                    Route::Discover => discover::tv_discover_view(store, focus).into_element(),
                    Route::Search => search::tv_search_view(store, focus).into_element(),
                    Route::Detail { .. } => detail::tv_detail_view(store, focus).into_element(),
                    Route::Player => player::tv_player_view(store, focus).into_element(),
                    Route::Live => live::tv_live_view(store, focus).into_element(),
                    Route::History => library::tv_history_view(store, focus).into_element(),
                    Route::Favorites => library::tv_favorites_view(store, focus).into_element(),
                    Route::Settings => settings::tv_settings_view(store, focus).into_element(),
                })),
        )
        // Flat floating status banner anchored bottom-center (clear of top rail, zero layout shift)
        .child(
            view()
                .absolute()
                .bottom(px(Spacing::TV_SAFE))
                .left_0()
                .right_0()
                .z_index(60)
                .items_center()
                .pointer_events(PointerEvents::BoxNone)
                .child(dynamic(move || {
                    let msg = store.status_banner.get()?;
                    Some(
                        view()
                            .test_id("status-banner")
                            .px_5()
                            .py_2()
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().popover)
                            .border_1()
                            .border_color(move || theme().primary)
                            .child(
                                text(msg)
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                })),
        )
        .child(menu_overlay::tv_menu_overlay(store, focus))
        .child(repo_modal::tv_repo_modal(store))
}

fn bind_tv_keys(store: AppStore, focus: TvFocus) {
    let nav_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };

    on_key_with("left", nav_opts, move |_| focus.move_dir(store, -1, 0));
    on_key_with("right", nav_opts, move |_| focus.move_dir(store, 1, 0));
    on_key_with("up", nav_opts, move |_| focus.move_dir(store, 0, -1));
    on_key_with("down", nav_opts, move |_| focus.move_dir(store, 0, 1));
    on_key_with("enter", nav_opts, move |_| focus.activate(store));
    on_key_with("space", nav_opts, move |_| {
        if matches!(store.route.get_untracked(), Route::Player | Route::Live) {
            store.toggle_play_pause();
        } else {
            focus.activate(store);
        }
    });
    on_key_with("escape", nav_opts, move |_| focus.back(store));
    on_key_with("backspace", nav_opts, move |_| focus.back(store));
    on_key_with("m", nav_opts, move |_| {
        if store.tv_menu_open.get_untracked() {
            focus.close_menu(store);
        } else {
            focus.open_menu(store);
        }
    });

    // Direct 0-9 channel zapping when in Live TV (zero allocations / no Box::leak)
    const DIGIT_KEYS: [(&str, char); 10] = [
        ("0", '0'),
        ("1", '1'),
        ("2", '2'),
        ("3", '3'),
        ("4", '4'),
        ("5", '5'),
        ("6", '6'),
        ("7", '7'),
        ("8", '8'),
        ("9", '9'),
    ];
    for (key_name, digit) in DIGIT_KEYS {
        on_key_with(key_name, nav_opts, move |_| {
            if store.route.get_untracked() == Route::Live {
                store.push_tv_digit(digit);
            }
        });
    }
}
