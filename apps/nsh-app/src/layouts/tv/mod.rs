//! FongMi TV-inspired 10-foot Leanback Shell.
//!
//! Strictly 0 blur and 0 shadow for 60fps TV box performance, with complete D-Pad remote
//! keybindings, Android `on_back_press` interception, live `HH:MM` clock, and focus-trapped modals.

pub mod detail;
pub mod discover;
pub mod focus;
pub mod library;
pub mod live;
pub mod menu_overlay;
pub mod player;
pub mod poster;
pub mod push_modal;
pub mod repo_modal;
pub mod search;
pub mod settings;
pub mod site_picker;
pub mod top_rail;
pub mod update_modal;

use std::time::Duration;

use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing};
use crate::router::Route;
use crate::state::AppStore;

use self::focus::TvFocus;

/// Renders the complete FongMi-style TV shell with full remote bindings and modals.
pub fn tv_shell(store: AppStore) -> impl IntoElement {
    let focus = TvFocus::new(store);
    bind_tv_keys(store, focus);

    // Keep live HH:MM clock fresh on the FongMi home toolbar
    store.refresh_tv_clock();
    set_interval(Duration::from_secs(15), move || {
        store.refresh_tv_clock();
    });

    // Android TV hardware Back key interception (closes modals -> OSD -> drawer -> pops route -> double-Back guard)
    on_back_press(move || focus.handle_system_back(store));

    // Auto-dismiss transient TV status toast after 2.6s so it never lingers over videos/modals
    let toast_nonce = signal(0u64);
    effect(move || {
        if store.status_banner.get().is_some() {
            let n = toast_nonce.get_untracked().wrapping_add(1);
            toast_nonce.set(n);
            set_timeout(Duration::from_millis(2600), move || {
                if toast_nonce.get_untracked() == n {
                    store.status_banner.set(None);
                }
            });
        }
    });

    view()
        .test_id("tv-root")
        .relative()
        .flex_1()
        .bg(rgb(0x080a0f))
        .text_color(rgb(0xf4f6fb))
        .overflow_hidden()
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
        // Flat floating status toast anchored bottom-center (clear of Home toolbar & Detail title, zero blur)
        .child(
            view()
                .absolute()
                .bottom(px(Spacing::XXL))
                .left_0()
                .right_0()
                .z_index(80)
                .items_center()
                .pointer_events(PointerEvents::BoxNone)
                .child(dynamic(move || {
                    let msg = store.status_banner.get()?;
                    Some(
                        view()
                            .test_id("status-banner")
                            .max_w(px(720.0))
                            .px_5()
                            .py_2()
                            .rounded(px(Radius::PILL))
                            .bg(rgb(0x131926))
                            .border_1()
                            .border_color(rgb(0x4a9eff))
                            .child(
                                text(msg)
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(2)
                                    .text_color(rgb(0xf8fafc)),
                            ),
                    )
                })),
        )
        .child(site_picker::tv_site_picker_modal(store, focus))
        .child(push_modal::tv_push_modal(store, focus))
        .child(menu_overlay::tv_menu_overlay(store, focus))
        .child(repo_modal::tv_repo_modal(store, focus))
        .child(update_modal::tv_update_modal(store, focus))
}

fn bind_tv_keys(store: AppStore, focus: TvFocus) {
    let dir_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };
    let action_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::NotEditing,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Never,
    };

    on_key_with("left", dir_opts, move |_| focus.move_dir(store, -1, 0));
    on_key_with("right", dir_opts, move |_| focus.move_dir(store, 1, 0));
    on_key_with("up", dir_opts, move |_| focus.move_dir(store, 0, -1));
    on_key_with("down", dir_opts, move |_| focus.move_dir(store, 0, 1));
    on_key_with("enter", action_opts, move |_| focus.activate(store));
    on_key_with("space", action_opts, move |_| {
        if matches!(store.route.get_untracked(), Route::Player | Route::Live) {
            store.toggle_play_pause();
        } else {
            focus.activate(store);
        }
    });
    on_key_with("escape", action_opts, move |_| focus.back(store));
    on_key_with("backspace", action_opts, move |_| focus.back(store));

    // Hardware channel up/down keys (`PageUp`/`PageDown`) and `Home` key
    on_key_with("pageup", action_opts, move |_| {
        if store.route.get_untracked() == Route::Live {
            store.step_live_channel(-1);
        } else {
            focus.move_dir(store, 0, -1);
        }
    });
    on_key_with("pagedown", action_opts, move |_| {
        if store.route.get_untracked() == Route::Live {
            store.step_live_channel(1);
        } else {
            focus.move_dir(store, 0, 1);
        }
    });
    on_key_with("home", action_opts, move |_| {
        store.tv_site_picker_open.set(false);
        store.tv_push_modal_open.set(false);
        store.tv_menu_open.set(false);
        store.repo_modal_open.set(false);
        store.update_modal_open.set(false);
        store.navigate_root(Route::Discover);
        focus.sync_route_focus(store, &Route::Discover);
    });

    // Menu button (`m` / `f1`)
    on_key_with("m", action_opts, move |_| {
        if store.tv_menu_open.get_untracked() {
            focus.close_menu(store);
        } else {
            focus.open_menu(store);
        }
    });
    on_key_with("f1", action_opts, move |_| {
        if store.tv_menu_open.get_untracked() {
            focus.close_menu(store);
        } else {
            focus.open_menu(store);
        }
    });

    // Direct 0-9 remote digits: Live TV zapping (or direct digit entry in Search!)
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
        on_key_with(key_name, action_opts, move |_| {
            match store.route.get_untracked() {
                Route::Live => store.push_tv_digit(digit),
                Route::Search => store.search_query.update(|q| q.push(digit)),
                _ => {}
            }
        });
    }
}
