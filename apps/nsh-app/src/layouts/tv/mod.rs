//! FongMi TV-inspired 10-foot Leanback Shell.
//!
//! Strictly 0 blur and 0 shadow for 60fps TV box performance, with complete D-Pad remote
//! keybindings, overscan-safe 5% margins (HIG-15), reactive focus reconciliation (HIG-04/05),
//! focus-trapped confirmation & JAR QR modals (HIG-01/02/10/13), and Android `on_back_press`.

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

use crate::components::icons::{TvIcon, tv_icon};
use crate::design::{Radius, Spacing};
use crate::router::Route;
use crate::state::AppStore;

use self::focus::{TvFocus, TvZone, tv_focus_ref};

/// HIG-15 & HIG-71: Computes 5% TV overscan-safe padding (min 48px horizontal / 36px vertical on
/// standard >=960×540 TV screens, scaling proportionally on smaller preview windows without clipping).
pub fn tv_safe_insets(store: AppStore) -> (f32, f32) {
    let w = store.desktop_window_width.get().max(1.0);
    let h = store.window_height.get().max(1.0);
    let pad_x = if w >= 960.0 {
        (w * 0.05).max(48.0)
    } else {
        (w * 0.05).clamp(10.0, 48.0)
    };
    let pad_y = if h >= 540.0 {
        (h * 0.05).max(36.0)
    } else {
        (h * 0.05).clamp(10.0, 36.0)
    };
    (pad_x, pad_y)
}

/// HIG-71: Computes TV modal card bounds directly from actual viewport inner bounds without forcing
/// a 640×480 floor so narrow TV-preview windows never clip modal cards or action bars.
pub fn tv_modal_bounds(store: AppStore, max_w: f32, max_h: f32) -> (f32, f32) {
    let w = store.desktop_window_width.get().max(1.0);
    let h = store.window_height.get().max(1.0);
    let (safe_x, safe_y) = tv_safe_insets(store);
    let cw = (w - safe_x * 2.0).max(0.0).min(max_w);
    let ch = (h - safe_y * 2.0).max(0.0).min(max_h);
    (cw, ch)
}

/// Renders the complete FongMi-style TV shell with full remote bindings and modals.
pub fn tv_shell(store: AppStore) -> impl IntoElement {
    let focus = TvFocus::new(store);
    bind_tv_keys(store, focus);

    // Keep live HH:MM clock fresh on the FongMi home toolbar
    store.refresh_tv_clock();
    set_interval(Duration::from_secs(15), move || {
        store.refresh_tv_clock();
    });

    // Android TV hardware Back key interception
    on_back_press(move || focus.handle_system_back(store));

    // HIG-04 / HIG-05 / HIG-09 / HIG-10: Reconcile D-Pad focus reactively on every route, modal,
    // detail load/error, playback error, or async completion event so focus is never stranded!
    effect(move || {
        let _gen = store.tv_focus_generation.get();
        let _route = store.route.get();
        let _detail = store.current_detail.with(Option::is_some);
        let _detail_err = store.detail_load_error.with(Option::is_some);
        let _player_err = store.player_error_message.with(Option::is_some);
        let _jar_qr = store.pending_jar_qr.with(Option::is_some);
        let _confirm_hist = store.confirm_clear_history_open.get();
        let _confirm_repo = store.confirm_delete_repo.with(Option::is_some);
        let _site_picker = store.tv_site_picker_open.get();
        let _push = store.tv_push_modal_open.get();
        let _repo = store.repo_modal_open.get();
        let _menu = store.tv_menu_open.get();
        let _upd = store.update_modal_open.get();
        let _editing = store.editing_repo_id.with(Option::is_some);
        // R2-HIG-15, R2-HIG-16, HIG-14, HIG-74: Subscribe to dynamic library, push, and danmaku state changes
        let _hist_len = store.history_items.with(Vec::len);
        let _fav_len = store.favorite_items.with(Vec::len);
        let _poster_len = store.poster_items.with(Vec::len);
        let _search_len = store.search_results.with(Vec::len);
        let _hist_err = store.history_load_error.with(Option::is_some);
        let _unsaved_hist = store.pending_unsaved_histories.with(Vec::len);
        let _fav_err = store.favorites_load_error.with(Option::is_some);
        let _push_starting = store.tv_lan_push_starting.get();
        let _push_err = store.tv_lan_push_error.with(Option::is_some);
        let _push_url = store.tv_lan_push_url.with(Option::is_some);
        let _dm_sources = store.player_danmaku_sources.with(Vec::len);
        let _dm_comments = store.player_danmaku_comments.with(Vec::len);
        let _osd = store.tv_player_osd_visible.get();
        let _drawer = store.tv_live_drawer_open.get();
        focus.reconcile(store);
    });

    // HIG-32: Any transient `player_notice` update in TV resets its 2.6s monotonic auto-clear timer
    effect(move || {
        let notice = store.player_notice.get();
        if !notice.is_empty() {
            store.schedule_clear_tv_notice(notice);
        }
    });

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
                .bottom(px(Spacing::XXL + 12.0))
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
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(2)
                                    .text_color(rgb(0xf8fafc)),
                            ),
                    )
                })),
        )
        .child(site_picker::tv_site_picker_modal(store, focus))
        .child(push_modal::tv_push_modal(store, focus))
        .child(repo_modal::tv_repo_modal(store, focus))
        .child(menu_overlay::tv_menu_overlay(store, focus))
        .child(update_modal::tv_update_modal(store, focus))
        .child(tv_jar_qr_modal(store, focus))
        .child(tv_confirm_dialog(store, focus))
}

/// HIG-10: Focus-trapped TV JAR QR authorization overlay (zero blur, viewport-clamped).
fn tv_jar_qr_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    dynamic(move || {
        let qr = store.pending_jar_qr.get()?;
        let (card_w, card_h) = tv_modal_bounds(store, 680.0, 520.0);
        let r0 = tv_focus_ref(move || focus.is(TvZone::JarQrModal, 0));
        let r1 = tv_focus_ref(move || focus.is(TvZone::JarQrModal, 1));
        let img_src = if !qr.image_url.trim().is_empty() {
            qr.image_url.clone()
        } else {
            qr.data_uri.clone()
        };
        let title = if qr.title.trim().is_empty() {
            "网盘 / 站点扫码授权".to_string()
        } else {
            qr.title.clone()
        };
        let hint = if qr.message.trim().is_empty() {
            "请使用手机 App 扫描下方二维码完成登录授权，完成后点击「关闭并重试」继续播放。"
                .to_string()
        } else {
            qr.message.clone()
        };

        Some(
            view()
                .test_id("tv-jar-qr-modal")
                .absolute()
                .inset_0()
                .z_index(76)
                .bg(rgba(0x05070be0))
                .items_center()
                .justify_center()
                .child(
                    view()
                        .w(px(card_w))
                        .max_h(px(card_h))
                        .rounded(px(22.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x283147))
                        .p(px(26.0))
                        .gap(px(18.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(12.0))
                                .child(tv_icon(TvIcon::PushQr, 24.0, "#38BDF8"))
                                .child(
                                    text(title)
                                        .text_size(px(22.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff)),
                                ),
                        )
                        .child(
                            scroll().flex_1().child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(24.0))
                                    .child(
                                        view()
                                            .w(px(212.0))
                                            .h(px(212.0))
                                            .p(px(10.0))
                                            .rounded(px(14.0))
                                            .bg(rgb(0xffffff))
                                            .items_center()
                                            .justify_center()
                                            .child(image(img_src).w(px(192.0)).h(px(192.0))),
                                    )
                                    .child(
                                        view().flex_1().gap(px(10.0)).child(
                                            text(hint)
                                                .text_size(px(15.0))
                                                .line_height(px(22.0))
                                                .text_color(rgb(0xe2e8f0)),
                                        ),
                                    ),
                            ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(14.0))
                                .child(
                                    view()
                                        .test_id("tv-jar-qr-retry")
                                        .element_ref(&r0)
                                        .flex_1()
                                        .py(px(13.0))
                                        .rounded(px(12.0))
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(rgb(0x4a9eff))
                                        .border_2()
                                        .border_color(move || {
                                            if focus.is(TvZone::JarQrModal, 0) {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .on_press(move || focus.close_jar_qr_modal(store, true))
                                        .child(
                                            text("关闭并重试")
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(0x06111e)),
                                        ),
                                )
                                .child(
                                    view()
                                        .test_id("tv-jar-qr-close")
                                        .element_ref(&r1)
                                        .w(px(160.0))
                                        .py(px(13.0))
                                        .rounded(px(12.0))
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(rgb(0x1b2234))
                                        .border_2()
                                        .border_color(move || {
                                            if focus.is(TvZone::JarQrModal, 1) {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                            }
                                        })
                                        .on_press(move || focus.close_jar_qr_modal(store, false))
                                        .child(
                                            text("关闭")
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xe2e8f0)),
                                        ),
                                ),
                        ),
                ),
        )
    })
}

/// HIG-01 & HIG-02: Focus-trapped destructive confirmation modal for Clear History & Delete Repo.
/// Always defaults focus to index `0` ("取消") with ≥5.7:1 `#c81e2b` destructive action button.
fn tv_confirm_dialog(store: AppStore, focus: TvFocus) -> impl IntoElement {
    dynamic(move || {
        let clear_hist = store.confirm_clear_history_open.get();
        let delete_repo = store.confirm_delete_repo.get();
        if !clear_hist && delete_repo.is_none() {
            return None;
        }
        let (card_w, card_h) = tv_modal_bounds(store, 560.0, 360.0);
        let r0 = tv_focus_ref(move || focus.is(TvZone::ConfirmDialog, 0));
        let r1 = tv_focus_ref(move || focus.is(TvZone::ConfirmDialog, 1));

        let (title, body, confirm_label, confirm_tid) = if clear_hist {
            let count = store.history_items.with(Vec::len);
            let has_more = store.history_has_more.get();
            // R2-HIG-01: Never misreport the loaded page size as the total deleted count when older pages exist!
            let body = if has_more {
                format!(
                    "将永久清空全部观看历史（含未加载的更早记录，当前已载入 {count} 条）及所有影片的续播进度，此操作不可撤销。"
                )
            } else {
                format!(
                    "即将永久清除共 {count} 条观看记录及所有影片的续播进度，此操作不可撤销。"
                )
            };
            (
                "确认清空全部观看历史？".to_string(),
                body,
                "确认清空".to_string(),
                "tv-confirm-clear-history",
            )
        } else if let Some((_, ref name, is_active)) = delete_repo {
            let impact = if is_active {
                "该仓库为当前生效源，删除后将自动切换至其他已保存仓库或清空当前站点列表，此操作不可撤销。"
            } else {
                "删除后该订阅仓库配置将从本地移除，此操作不可撤销。"
            };
            (
                format!("确认删除订阅仓库「{name}」？"),
                impact.to_string(),
                "确认删除".to_string(),
                "tv-confirm-delete-repo",
            )
        } else {
            return None;
        };

        Some(
            view()
                .test_id("tv-confirm-dialog")
                .absolute()
                .inset_0()
                .z_index(78)
                .bg(rgba(0x05070be6))
                .items_center()
                .justify_center()
                .child(
                    view()
                        .w(px(card_w))
                        .max_h(px(card_h))
                        .rounded(px(20.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x3a2630))
                        .p(px(28.0))
                        .gap(px(18.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(12.0))
                                .child(tv_icon(TvIcon::Trash, 24.0, "#FB7185"))
                                .child(
                                    text(title)
                                        .flex_1()
                                        .text_size(px(21.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff)),
                                ),
                        )
                        .child(
                            text(body)
                                .text_size(px(16.0))
                                .line_height(px(24.0))
                                .text_color(rgb(0xcbd5e1)),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap(px(14.0))
                                .pt(px(6.0))
                                .child(
                                    view()
                                        .test_id("tv-confirm-cancel")
                                        .element_ref(&r0)
                                        .flex_1()
                                        .py(px(13.0))
                                        .rounded(px(12.0))
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(move || {
                                            if focus.is(TvZone::ConfirmDialog, 0) {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::rgb(0x1c2334, 0x1c2334)
                                            }
                                        })
                                        .border_2()
                                        .border_color(move || {
                                            if focus.is(TvZone::ConfirmDialog, 0) {
                                                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                            } else {
                                                AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                            }
                                        })
                                        .on_press(move || focus.close_confirm_dialog(store))
                                        .child(
                                            text("取消")
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || {
                                                    if focus.is(TvZone::ConfirmDialog, 0) {
                                                        AdaptiveColor::rgb(0x06111e, 0x06111e)
                                                    } else {
                                                        AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                                                    }
                                                }),
                                        ),
                                )
                                .child(
                                    view()
                                        .test_id(confirm_tid)
                                        .element_ref(&r1)
                                        .flex_1()
                                        .py(px(13.0))
                                        .rounded(px(12.0))
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        // HIG-28: #c81e2b against #ffffff >= 5.7:1 contrast
                                        .bg(rgb(0xc81e2b))
                                        .border_2()
                                        .border_color(move || {
                                            if focus.is(TvZone::ConfirmDialog, 1) {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .on_press(move || {
                                            focus.confirm_idx.set(1);
                                            focus.activate(store);
                                        })
                                        .child(
                                            text(confirm_label)
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(0xffffff)),
                                        ),
                                ),
                        ),
                ),
        )
    })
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
    // Esc closes modals even if an `<input>` inside RepoModal has text focus
    let esc_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::Always,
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
    // HIG-13: Space MUST NOT toggle background playback while any modal is open!
    on_key_with("space", action_opts, move |_| {
        if focus.has_blocking_modal(store) {
            focus.activate(store);
            return;
        }
        if matches!(store.route.get_untracked(), Route::Player | Route::Live) {
            store.toggle_play_pause();
        } else {
            focus.activate(store);
        }
    });
    on_key_with("escape", esc_opts, move |_| focus.back(store));
    on_key_with("backspace", action_opts, move |_| focus.back(store));

    // HIG-13: PageUp/PageDown MUST NOT zap background Live channels while a modal is open!
    on_key_with("pageup", action_opts, move |_| {
        if focus.has_blocking_modal(store) {
            focus.move_dir(store, 0, -1);
            return;
        }
        if store.route.get_untracked() == Route::Live {
            store.step_live_channel(-1);
        } else {
            focus.move_dir(store, 0, -1);
        }
    });
    on_key_with("pagedown", action_opts, move |_| {
        if focus.has_blocking_modal(store) {
            focus.move_dir(store, 0, 1);
            return;
        }
        if store.route.get_untracked() == Route::Live {
            store.step_live_channel(1);
        } else {
            focus.move_dir(store, 0, 1);
        }
    });
    // HIG-13: Dispatch Home to the topmost blocking modal first so ConfirmDialog cancels safely
    // and unsaved Repo edits are preserved instead of being silently wiped.
    on_key_with("home", action_opts, move |_| {
        if let Some(modal) = focus.topmost_open_modal(store) {
            match modal {
                TvZone::ConfirmDialog => focus.close_confirm_dialog(store),
                TvZone::JarQrModal => focus.close_jar_qr_modal(store, false),
                TvZone::UpdateModal => focus.close_update_modal(store),
                TvZone::MenuOverlay => focus.close_menu(store),
                TvZone::SitePicker => focus.close_site_picker(store),
                TvZone::PushModal => focus.close_push_modal(store),
                TvZone::RepoModal if !focus.exit_repo_text_edit(store) => {
                    focus.close_repo_modal_preserving_draft(store);
                }
                _ => {}
            }
            return;
        }
        store.clear_tv_digit_buffer();
        store.navigate_root(Route::Discover);
        focus.sync_route_focus(store, &Route::Discover);
    });

    // HIG-13: Menu button (`m` / `f1`) never stacks over another open modal
    on_key_with("m", action_opts, move |_| {
        if store.tv_menu_open.get_untracked() {
            focus.close_menu(store);
        } else if !focus.has_blocking_modal(store) {
            focus.open_menu(store);
        }
    });
    on_key_with("f1", action_opts, move |_| {
        if store.tv_menu_open.get_untracked() {
            focus.close_menu(store);
        } else if !focus.has_blocking_modal(store) {
            focus.open_menu(store);
        }
    });

    // HIG-13 & HIG-33 & R2-HIG-10: Direct 0-9 remote digits are gated on unified blocking check
    // (`is_live_digit_blocked` covers every modal AND `tv_live_drawer_open`!).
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
                Route::Live if !focus.is_live_digit_blocked(store) => store.push_tv_digit(digit),
                Route::Search if !focus.has_blocking_modal(store) => {
                    store.search_query.update(|q| q.push(digit))
                }
                _ => {}
            }
        });
    }
}
