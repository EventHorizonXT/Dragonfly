//! FongMi TV-inspired 10-foot D-Pad Remote Control Framework.
//!
//! Features:
//! - Complete reactive focus state machine covering Home, Detail (with 20-ep range chunks & 6-col
//!   2D episode grid), Fullscreen VOD Player (auto-hiding OSD + direct ←/→ seek), Fullscreen Live
//!   TV (↑/↓/PgUp/PgDn zap, ←/→ backup stream line switch, 3-column drawer), 2-Pane Remote
//!   Keyboard Search (6x7 grid with seamless cross-pane →/← focus), Library, Settings, and focus-
//!   trapped modals (SitePicker, PushModal, RepoModal, QuickMenu).
//! - Automatic scroll-into-view via `tv_focus_ref(...)` (`ElementRef::reveal` with
//!   `ScrollAlignment::Nearest`) without tearing down list nodes on D-Pad navigation.
//! - Android hardware `on_back_press` integration with Home double-Back exit guard.

use core_model::{Episode, LiveChannel, UpdateDownloadRoute, UpdateDownloadState};
use nsh_core::prelude::*;

use crate::router::Route;
use crate::state::AppStore;

/// Number of columns in the FongMi Home 2:3 poster wall.
pub const HOME_GRID_COLS: usize = 5;
/// Number of columns in the Detail 2D episode grid.
pub const DETAIL_EP_COLS: usize = 6;
/// Number of episodes per range tab (`1-20`, `21-40`, ...).
pub const EPISODE_RANGE_SIZE: usize = 20;
/// Number of columns in the remote Search keyboard (`6` icon keys + `6x6` A-Z/0-9).
pub const SEARCH_KB_COLS: usize = 6;
/// Total keys on the remote Search keyboard (`6` action icons + `26` letters + `10` digits = 42).
pub const SEARCH_KB_KEYS: usize = 42;
/// Number of columns in the Search results right pane.
pub const SEARCH_RESULT_COLS: usize = 3;
/// Number of columns in History / Favorites grid.
pub const LIBRARY_GRID_COLS: usize = 4;

/// Characters on rows 1..=6 of the 6-column FongMi remote keyboard (indices 6..42).
pub const SEARCH_KB_CHARS: [char; 36] = [
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S',
    'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
];

/// Active D-Pad focus zone across all FongMi TV screens and modals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvZone {
    // Home (Route::Discover)
    HomeSiteBar,
    HomeFuncTiles,
    HomeEmptyActions,
    HomeHistory,
    HomeCategories,
    HomeGrid,

    // 2-Pane Remote Search (Route::Search)
    SearchKeyboard,
    SearchHistory,
    SearchResults,

    // Detail (Route::Detail)
    DetailPreview,
    DetailActions,
    DetailSources,
    DetailRanges,
    DetailEpisodes,

    // Fullscreen VOD Player (Route::Player)
    PlayerStage,
    PlayerOsd,

    // Fullscreen Live TV (Route::Live)
    LiveStage,
    LiveGroups,
    LiveChannels,
    LiveEpg,

    // Sub-pages
    LibraryHeader,
    LibraryGrid,
    SettingsList,

    // Focus-trapped Modals
    SitePicker,
    PushModal,
    RepoModal,
    MenuOverlay,
    UpdateModal,
}

impl TvZone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HomeSiteBar => "home_site_bar",
            Self::HomeFuncTiles => "home_tiles",
            Self::HomeEmptyActions => "home_empty",
            Self::HomeHistory => "home_history",
            Self::HomeCategories => "home_categories",
            Self::HomeGrid => "home_grid",
            Self::SearchKeyboard => "search_keyboard",
            Self::SearchHistory => "search_history",
            Self::SearchResults => "search_results",
            Self::DetailPreview => "detail_preview",
            Self::DetailActions => "detail_actions",
            Self::DetailSources => "detail_sources",
            Self::DetailRanges => "detail_ranges",
            Self::DetailEpisodes => "detail_episodes",
            Self::PlayerStage => "player_stage",
            Self::PlayerOsd => "player_osd",
            Self::LiveStage => "live_stage",
            Self::LiveGroups => "live_groups",
            Self::LiveChannels => "live_channels",
            Self::LiveEpg => "live_epg",
            Self::LibraryHeader => "library_header",
            Self::LibraryGrid => "library_grid",
            Self::SettingsList => "settings_list",
            Self::SitePicker => "site_picker",
            Self::PushModal => "push_modal",
            Self::RepoModal => "repo_modal",
            Self::MenuOverlay => "menu_overlay",
            Self::UpdateModal => "update_modal",
        }
    }
}

/// Attaches an `ElementRef` that automatically reveals itself inside any ancestor `scroll()`
/// container whenever `is_focused()` transitions to `true`.
pub fn tv_focus_ref(is_focused: impl Fn() -> bool + 'static) -> ElementRef {
    let el = element_ref();
    effect(move || {
        if is_focused() {
            el.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest));
        }
    });
    el
}

/// Reactive D-Pad focus controller with per-zone position memory and modal focus restoration.
#[derive(Clone, Copy)]
pub struct TvFocus {
    pub zone: Signal<TvZone>,
    pub tile_idx: Signal<usize>,
    pub empty_idx: Signal<usize>,
    pub history_idx: Signal<usize>,
    pub cat_idx: Signal<usize>,
    pub grid_idx: Signal<usize>,

    pub kb_idx: Signal<usize>,
    pub search_hist_idx: Signal<usize>,
    pub search_res_idx: Signal<usize>,

    pub detail_action_idx: Signal<usize>,
    pub detail_src_idx: Signal<usize>,
    pub detail_range_idx: Signal<usize>,
    pub detail_ep_idx: Signal<usize>,

    pub player_osd_idx: Signal<usize>,

    pub live_group_idx: Signal<usize>,
    pub live_ch_idx: Signal<usize>,
    pub live_epg_idx: Signal<usize>,

    pub library_header_idx: Signal<usize>,
    pub library_idx: Signal<usize>,
    pub settings_idx: Signal<usize>,

    pub site_picker_idx: Signal<usize>,
    pub push_modal_idx: Signal<usize>,
    pub repo_modal_idx: Signal<usize>,
    pub menu_idx: Signal<usize>,
    pub update_modal_idx: Signal<usize>,

    prev_zone_before_modal: Signal<TvZone>,
}

impl TvFocus {
    pub fn new(store: AppStore) -> Self {
        let initial_zone = default_zone_for_route(&store.route.get_untracked());
        store.tv_focused_zone.set(initial_zone.as_str().to_string());
        Self {
            zone: signal(initial_zone),
            tile_idx: signal(0),
            empty_idx: signal(0),
            history_idx: signal(0),
            cat_idx: signal(0),
            grid_idx: signal(0),
            kb_idx: signal(6), // 'A' by default so OK immediately types
            search_hist_idx: signal(0),
            search_res_idx: signal(0),
            detail_action_idx: signal(0),
            detail_src_idx: signal(0),
            detail_range_idx: signal(0),
            detail_ep_idx: signal(0),
            player_osd_idx: signal(0),
            live_group_idx: signal(0),
            live_ch_idx: signal(0),
            live_epg_idx: signal(0),
            library_header_idx: signal(0),
            library_idx: signal(0),
            settings_idx: signal(0),
            site_picker_idx: signal(0),
            push_modal_idx: signal(0),
            repo_modal_idx: signal(0),
            menu_idx: signal(0),
            update_modal_idx: signal(3),
            prev_zone_before_modal: signal(TvZone::HomeFuncTiles),
        }
    }

    /// Returns whether `(zone, idx)` is the exact active D-Pad focus target.
    pub fn is(&self, target_zone: TvZone, idx: usize) -> bool {
        if self.zone.get() != target_zone {
            return false;
        }
        self.index_for(target_zone) == idx
    }

    /// Returns whether `target_zone` is currently focused (for single-item zones like `HomeSiteBar`).
    pub fn is_zone(&self, target_zone: TvZone) -> bool {
        self.zone.get() == target_zone
    }

    fn index_for(&self, z: TvZone) -> usize {
        match z {
            TvZone::HomeSiteBar
            | TvZone::DetailPreview
            | TvZone::PlayerStage
            | TvZone::LiveStage => 0,
            TvZone::HomeFuncTiles => self.tile_idx.get(),
            TvZone::HomeEmptyActions => self.empty_idx.get(),
            TvZone::HomeHistory => self.history_idx.get(),
            TvZone::HomeCategories => self.cat_idx.get(),
            TvZone::HomeGrid => self.grid_idx.get(),
            TvZone::SearchKeyboard => self.kb_idx.get(),
            TvZone::SearchHistory => self.search_hist_idx.get(),
            TvZone::SearchResults => self.search_res_idx.get(),
            TvZone::DetailActions => self.detail_action_idx.get(),
            TvZone::DetailSources => self.detail_src_idx.get(),
            TvZone::DetailRanges => self.detail_range_idx.get(),
            TvZone::DetailEpisodes => self.detail_ep_idx.get(),
            TvZone::PlayerOsd => self.player_osd_idx.get(),
            TvZone::LiveGroups => self.live_group_idx.get(),
            TvZone::LiveChannels => self.live_ch_idx.get(),
            TvZone::LiveEpg => self.live_epg_idx.get(),
            TvZone::LibraryHeader => self.library_header_idx.get(),
            TvZone::LibraryGrid => self.library_idx.get(),
            TvZone::SettingsList => self.settings_idx.get(),
            TvZone::SitePicker => self.site_picker_idx.get(),
            TvZone::PushModal => self.push_modal_idx.get(),
            TvZone::RepoModal => self.repo_modal_idx.get(),
            TvZone::MenuOverlay => self.menu_idx.get(),
            TvZone::UpdateModal => self.update_modal_idx.get(),
        }
    }

    fn index_for_untracked(&self, z: TvZone) -> usize {
        match z {
            TvZone::HomeSiteBar
            | TvZone::DetailPreview
            | TvZone::PlayerStage
            | TvZone::LiveStage => 0,
            TvZone::HomeFuncTiles => self.tile_idx.get_untracked(),
            TvZone::HomeEmptyActions => self.empty_idx.get_untracked(),
            TvZone::HomeHistory => self.history_idx.get_untracked(),
            TvZone::HomeCategories => self.cat_idx.get_untracked(),
            TvZone::HomeGrid => self.grid_idx.get_untracked(),
            TvZone::SearchKeyboard => self.kb_idx.get_untracked(),
            TvZone::SearchHistory => self.search_hist_idx.get_untracked(),
            TvZone::SearchResults => self.search_res_idx.get_untracked(),
            TvZone::DetailActions => self.detail_action_idx.get_untracked(),
            TvZone::DetailSources => self.detail_src_idx.get_untracked(),
            TvZone::DetailRanges => self.detail_range_idx.get_untracked(),
            TvZone::DetailEpisodes => self.detail_ep_idx.get_untracked(),
            TvZone::PlayerOsd => self.player_osd_idx.get_untracked(),
            TvZone::LiveGroups => self.live_group_idx.get_untracked(),
            TvZone::LiveChannels => self.live_ch_idx.get_untracked(),
            TvZone::LiveEpg => self.live_epg_idx.get_untracked(),
            TvZone::LibraryHeader => self.library_header_idx.get_untracked(),
            TvZone::LibraryGrid => self.library_idx.get_untracked(),
            TvZone::SettingsList => self.settings_idx.get_untracked(),
            TvZone::SitePicker => self.site_picker_idx.get_untracked(),
            TvZone::PushModal => self.push_modal_idx.get_untracked(),
            TvZone::RepoModal => self.repo_modal_idx.get_untracked(),
            TvZone::MenuOverlay => self.menu_idx.get_untracked(),
            TvZone::UpdateModal => self.update_modal_idx.get_untracked(),
        }
    }

    pub fn set_zone(&self, store: AppStore, next: TvZone) {
        self.zone.set(next);
        store.tv_focused_zone.set(next.as_str().to_string());
        store.tv_row_focus_index.set(self.index_for_untracked(next));
    }

    pub fn sync_route_focus(&self, store: AppStore, route: &Route) {
        let target = default_zone_for_route(route);
        if matches!(route, Route::Detail { .. }) {
            self.detail_src_idx.set(0);
            self.detail_range_idx.set(0);
            self.detail_ep_idx.set(0);
            self.detail_action_idx.set(0);
        } else if matches!(route, Route::Player) {
            store.tv_player_osd_visible.set(false);
            self.player_osd_idx.set(0);
        } else if matches!(route, Route::Live) {
            store.tv_live_drawer_open.set(false);
            store.flash_tv_live_info();
        } else if matches!(route, Route::History | Route::Favorites) {
            self.library_idx.set(0);
            self.library_header_idx.set(0);
        }
        self.set_zone(store, target);
    }

    // -------------------------------------------------------------------------
    // Focus-trapped Modal Lifecycles
    // -------------------------------------------------------------------------

    fn remember_before_modal(&self) {
        let cur = self.zone.get_untracked();
        if !matches!(
            cur,
            TvZone::SitePicker
                | TvZone::PushModal
                | TvZone::RepoModal
                | TvZone::MenuOverlay
                | TvZone::UpdateModal
        ) {
            self.prev_zone_before_modal.set(cur);
        }
    }

    fn restore_after_modal(&self, store: AppStore) {
        let prev = self.prev_zone_before_modal.get_untracked();
        self.set_zone(store, prev);
    }

    pub fn open_site_picker(&self, store: AppStore) {
        self.remember_before_modal();
        let active_idx = store
            .active_site_key
            .get_untracked()
            .and_then(|k| store.sites.with(|s| s.iter().position(|x| x.key == k)))
            .unwrap_or(0);
        self.site_picker_idx.set(active_idx);
        store.tv_site_picker_open.set(true);
        self.set_zone(store, TvZone::SitePicker);
    }

    pub fn close_site_picker(&self, store: AppStore) {
        store.tv_site_picker_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_push_modal(&self, store: AppStore) {
        self.remember_before_modal();
        store.ensure_lan_push_server();
        self.push_modal_idx.set(0);
        store.tv_push_modal_open.set(true);
        self.set_zone(store, TvZone::PushModal);
    }

    pub fn close_push_modal(&self, store: AppStore) {
        store.tv_push_modal_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_repo_modal(&self, store: AppStore) {
        self.remember_before_modal();
        self.repo_modal_idx.set(0);
        store.repo_modal_open.set(true);
        self.set_zone(store, TvZone::RepoModal);
    }

    pub fn close_repo_modal(&self, store: AppStore) {
        store.repo_modal_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_menu(&self, store: AppStore) {
        self.remember_before_modal();
        self.menu_idx.set(0);
        store.tv_menu_open.set(true);
        self.set_zone(store, TvZone::MenuOverlay);
    }

    pub fn close_menu(&self, store: AppStore) {
        store.tv_menu_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_update_modal(&self, store: AppStore) {
        self.remember_before_modal();
        self.update_modal_idx.set(3);
        let has_download_task = store.update_download_progress.with(Option::is_some);
        let has_error = store.update_error.with(Option::is_some);
        let has_update = !has_error
            && store
                .update_check_result
                .with(|r| r.as_ref().is_some_and(|x| x.has_update));
        if has_download_task || has_update {
            store.open_update_modal();
            self.set_zone(store, TvZone::UpdateModal);
        } else if !store.update_checking.get_untracked() {
            // Apple HIG & H05: Retry failed check or check inline without opening stale details!
            store.check_for_updates(true);
        }
    }

    pub fn close_update_modal(&self, store: AppStore) {
        store.close_update_modal();
        self.restore_after_modal(store);
    }

    // -------------------------------------------------------------------------
    // D-Pad Movement (`ArrowLeft`, `ArrowRight`, `ArrowUp`, `ArrowDown`)
    // -------------------------------------------------------------------------

    pub fn move_dir(&self, store: AppStore, dx: isize, dy: isize) {
        // 1. Focus-trapped modals always win
        if store.update_modal_open.get_untracked() {
            let cur = self.update_modal_idx.get_untracked().min(5);
            let next = if dy < 0 {
                if cur >= 3 { cur - 3 } else { cur }
            } else if dy > 0 {
                if cur < 3 { cur + 3 } else { cur }
            } else if dx != 0 {
                let row_start = if cur < 3 { 0 } else { 3 };
                let col = step_clamped(cur - row_start, dx, 3);
                row_start + col
            } else {
                cur
            };
            self.update_modal_idx.set(next);
            store.tv_row_focus_index.set(next);
            return;
        }
        if store.tv_site_picker_open.get_untracked() {
            let total = store.sites.with(Vec::len) + 1;
            if dy != 0 && total > 0 {
                let next = step_clamped(self.site_picker_idx.get_untracked(), dy, total);
                self.site_picker_idx.set(next);
                store.tv_row_focus_index.set(next);
            }
            return;
        }
        if store.tv_push_modal_open.get_untracked() {
            if dx != 0 || dy != 0 {
                let delta = if dx != 0 { dx } else { dy };
                let next = step_clamped(self.push_modal_idx.get_untracked(), delta, 3);
                self.push_modal_idx.set(next);
                store.tv_row_focus_index.set(next);
            }
            return;
        }
        if store.repo_modal_open.get_untracked() {
            let total = 3 + store.multi_repo_entries.with(Vec::len) + store.repos.with(Vec::len);
            let delta = if dy != 0 { dy } else { dx };
            if delta != 0 {
                let next = step_clamped(self.repo_modal_idx.get_untracked(), delta, total);
                self.repo_modal_idx.set(next);
                store.tv_row_focus_index.set(next);
            }
            return;
        }
        if store.tv_menu_open.get_untracked() {
            let total = menu_item_count(store);
            if dy != 0 && total > 0 {
                let next = step_clamped(self.menu_idx.get_untracked(), dy, total);
                self.menu_idx.set(next);
                store.tv_row_focus_index.set(next);
            }
            return;
        }

        let route = store.route.get_untracked();
        let zone = self.zone.get_untracked();

        // 2. Fullscreen VOD Player special routing
        if route == Route::Player {
            if !store.tv_player_osd_visible.get_untracked() {
                if dx < 0 {
                    store.seek_relative(-10_000);
                } else if dx > 0 {
                    store.seek_relative(30_000);
                } else if dy != 0 {
                    store.flash_tv_player_osd(true);
                    self.set_zone(store, TvZone::PlayerOsd);
                }
            } else if dx != 0 {
                let next = step_clamped(self.player_osd_idx.get_untracked(), dx, 6);
                self.player_osd_idx.set(next);
                store.tv_row_focus_index.set(next);
                store.flash_tv_player_osd(true);
            } else if dy < 0 {
                store.tv_player_osd_visible.set(false);
                self.set_zone(store, TvZone::PlayerStage);
            }
            return;
        }

        // 3. Fullscreen Live TV special routing
        if route == Route::Live && !store.tv_live_drawer_open.get_untracked() {
            if dy < 0 {
                store.step_live_channel(-1);
            } else if dy > 0 {
                store.step_live_channel(1);
            } else if dx < 0 {
                store.step_live_line(-1);
            } else if dx > 0 {
                store.step_live_line(1);
            }
            return;
        }

        // 4. Zone-specific Leanback 2D navigation
        match zone {
            // --- HOME (FongMi TV) ---
            TvZone::HomeSiteBar => {
                if dx != 0 {
                    store.step_site(dx);
                } else if dy < 0 {
                    store.refresh_active_site();
                } else if dy > 0 {
                    self.set_zone(store, TvZone::HomeFuncTiles);
                }
            }
            TvZone::HomeFuncTiles => {
                if dx != 0 {
                    let next = step_clamped(self.tile_idx.get_untracked(), dx, 7);
                    self.tile_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::HomeSiteBar);
                } else if dy > 0 {
                    self.move_down_from_home_tiles(store);
                }
            }
            TvZone::HomeEmptyActions => {
                if dx != 0 {
                    let next = step_clamped(self.empty_idx.get_untracked(), dx, 2);
                    self.empty_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::HomeFuncTiles);
                }
            }
            TvZone::HomeHistory => {
                let count = store.history_items.with(Vec::len);
                if dx != 0 && count > 0 {
                    let next = step_clamped(self.history_idx.get_untracked(), dx, count);
                    self.history_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::HomeFuncTiles);
                } else if dy > 0 {
                    if !store.categories.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeCategories);
                    } else if !store.poster_items.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeGrid);
                    }
                }
            }
            TvZone::HomeCategories => {
                let count = store.categories.with(Vec::len) + 1;
                if dx != 0 {
                    let next = step_clamped(self.cat_idx.get_untracked(), dx, count);
                    self.cat_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if !store.history_items.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeHistory);
                    } else {
                        self.set_zone(store, TvZone::HomeFuncTiles);
                    }
                } else if dy > 0 && !store.poster_items.with(Vec::is_empty) {
                    self.set_zone(store, TvZone::HomeGrid);
                }
            }
            TvZone::HomeGrid => {
                let count = store.poster_items.with(Vec::len);
                if count == 0 {
                    self.set_zone(store, TvZone::HomeFuncTiles);
                    return;
                }
                let cur = self.grid_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= HOME_GRID_COLS {
                        let next = cur - HOME_GRID_COLS;
                        self.grid_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    } else if !store.categories.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeCategories);
                    } else if !store.history_items.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeHistory);
                    } else {
                        self.set_zone(store, TvZone::HomeFuncTiles);
                    }
                } else if dy > 0 {
                    let next = (cur + HOME_GRID_COLS).min(count - 1);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }

            // --- 2-PANE REMOTE SEARCH ---
            TvZone::SearchKeyboard => {
                let cur = self.kb_idx.get_untracked().min(SEARCH_KB_KEYS - 1);
                let col = cur % SEARCH_KB_COLS;
                if dx > 0 {
                    if col == SEARCH_KB_COLS - 1 {
                        // Seamlessly cross to right pane
                        if !store.search_results.with(Vec::is_empty) {
                            self.set_zone(store, TvZone::SearchResults);
                        } else if !store.tv_search_history.with(Vec::is_empty) {
                            self.set_zone(store, TvZone::SearchHistory);
                        }
                    } else {
                        let next = (cur + 1).min(SEARCH_KB_KEYS - 1);
                        self.kb_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                } else if dx < 0 {
                    if col > 0 {
                        let next = cur - 1;
                        self.kb_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                } else if dy < 0 {
                    if cur >= SEARCH_KB_COLS {
                        let next = cur - SEARCH_KB_COLS;
                        self.kb_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                } else if dy > 0 && cur + SEARCH_KB_COLS < SEARCH_KB_KEYS {
                    let next = cur + SEARCH_KB_COLS;
                    self.kb_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
            TvZone::SearchHistory => {
                let count = store.tv_search_history.with(Vec::len);
                if count == 0 {
                    self.set_zone(store, TvZone::SearchKeyboard);
                    return;
                }
                let cur = self.search_hist_idx.get_untracked().min(count - 1);
                if dx < 0 {
                    if cur.is_multiple_of(3) {
                        self.set_zone(store, TvZone::SearchKeyboard);
                    } else {
                        self.search_hist_idx.set(cur - 1);
                        store.tv_row_focus_index.set(cur - 1);
                    }
                } else if dx > 0 {
                    let next = (cur + 1).min(count - 1);
                    self.search_hist_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= 3 {
                        self.search_hist_idx.set(cur - 3);
                        store.tv_row_focus_index.set(cur - 3);
                    }
                } else if dy > 0 {
                    if cur + 3 < count {
                        self.search_hist_idx.set(cur + 3);
                        store.tv_row_focus_index.set(cur + 3);
                    } else if !store.search_results.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::SearchResults);
                    }
                }
            }
            TvZone::SearchResults => {
                let count = store.search_results.with(Vec::len);
                if count == 0 {
                    self.set_zone(store, TvZone::SearchKeyboard);
                    return;
                }
                let cur = self.search_res_idx.get_untracked().min(count - 1);
                let col = cur % SEARCH_RESULT_COLS;
                if dx < 0 {
                    if col == 0 {
                        self.set_zone(store, TvZone::SearchKeyboard);
                    } else {
                        self.search_res_idx.set(cur - 1);
                        store.tv_row_focus_index.set(cur - 1);
                    }
                } else if dx > 0 {
                    let next = (cur + 1).min(count - 1);
                    self.search_res_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= SEARCH_RESULT_COLS {
                        self.search_res_idx.set(cur - SEARCH_RESULT_COLS);
                        store.tv_row_focus_index.set(cur - SEARCH_RESULT_COLS);
                    } else if !store.tv_search_history.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::SearchHistory);
                    }
                } else if dy > 0 {
                    let next = (cur + SEARCH_RESULT_COLS).min(count - 1);
                    self.search_res_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }

            // --- DETAIL (FongMi Preview + 20-ep Ranges + 6-col 2D Episodes) ---
            TvZone::DetailPreview => {
                if dx > 0 {
                    self.set_zone(store, TvZone::DetailActions);
                } else if dy > 0 {
                    self.set_zone(store, TvZone::DetailSources);
                }
            }
            TvZone::DetailActions => {
                let cur = self.detail_action_idx.get_untracked();
                if dx < 0 {
                    if cur == 0 {
                        self.set_zone(store, TvZone::DetailPreview);
                    } else {
                        self.detail_action_idx.set(cur - 1);
                        store.tv_row_focus_index.set(cur - 1);
                    }
                } else if dx > 0 {
                    let next = (cur + 1).min(3);
                    self.detail_action_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy > 0 {
                    self.set_zone(store, TvZone::DetailSources);
                }
            }
            TvZone::DetailSources => {
                let count = store
                    .current_detail
                    .with(|d| d.as_ref().map(|x| x.play_sources.len()).unwrap_or(0));
                if dx != 0 && count > 0 {
                    let next = step_clamped(self.detail_src_idx.get_untracked(), dx, count);
                    self.detail_src_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::DetailPreview);
                } else if dy > 0 {
                    if active_detail_episode_count(store) > EPISODE_RANGE_SIZE {
                        self.set_zone(store, TvZone::DetailRanges);
                    } else {
                        self.set_zone(store, TvZone::DetailEpisodes);
                    }
                }
            }
            TvZone::DetailRanges => {
                let ranges = episode_range_count(active_detail_episode_count(store));
                if dx != 0 && ranges > 0 {
                    let next = step_clamped(self.detail_range_idx.get_untracked(), dx, ranges);
                    self.detail_range_idx.set(next);
                    store.tv_episode_range_idx.set(next);
                    self.detail_ep_idx.set(0);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::DetailSources);
                } else if dy > 0 {
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::DetailEpisodes => {
                let count = visible_detail_episodes(store).len();
                if count == 0 {
                    self.set_zone(store, TvZone::DetailSources);
                    return;
                }
                let cur = self.detail_ep_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.detail_ep_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= DETAIL_EP_COLS {
                        let next = cur - DETAIL_EP_COLS;
                        self.detail_ep_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    } else if active_detail_episode_count(store) > EPISODE_RANGE_SIZE {
                        self.set_zone(store, TvZone::DetailRanges);
                    } else {
                        self.set_zone(store, TvZone::DetailSources);
                    }
                } else if dy > 0 {
                    let next = (cur + DETAIL_EP_COLS).min(count - 1);
                    self.detail_ep_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }

            // --- LIVE TV 3-COLUMN DRAWER ---
            TvZone::LiveGroups => {
                let count = store.live_groups.with(Vec::len);
                if dy != 0 && count > 0 {
                    let next = step_clamped(self.live_group_idx.get_untracked(), dy, count);
                    self.live_group_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    if let Some(g) = store.live_groups.with(|list| list.get(next).cloned()) {
                        store.select_live_group(g.name);
                        self.live_ch_idx.set(0);
                    }
                } else if dx > 0 {
                    self.set_zone(store, TvZone::LiveChannels);
                }
            }
            TvZone::LiveChannels => {
                let count = active_live_channels(store).len();
                if dy != 0 && count > 0 {
                    let next = step_clamped(self.live_ch_idx.get_untracked(), dy, count);
                    self.live_ch_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dx < 0 {
                    self.set_zone(store, TvZone::LiveGroups);
                } else if dx > 0 {
                    self.live_epg_idx.set(0);
                    self.set_zone(store, TvZone::LiveEpg);
                }
            }
            TvZone::LiveEpg => {
                let line_count = store
                    .active_live_channel
                    .with(|c| c.as_ref().map(|ch| ch.urls.len()).unwrap_or(0));
                let total = line_count + 1; // backup lines + probe button
                if dy != 0 && total > 0 {
                    let next = step_clamped(self.live_epg_idx.get_untracked(), dy, total);
                    self.live_epg_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dx < 0 {
                    self.set_zone(store, TvZone::LiveChannels);
                }
            }

            // --- LIBRARY (History / Favorites) ---
            TvZone::LibraryHeader => {
                let max_btns = if route == Route::History { 2 } else { 1 };
                if dx != 0 {
                    let next = step_clamped(self.library_header_idx.get_untracked(), dx, max_btns);
                    self.library_header_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy > 0 {
                    let count = library_item_count(store, &route);
                    if count > 0 {
                        self.set_zone(store, TvZone::LibraryGrid);
                    }
                }
            }
            TvZone::LibraryGrid => {
                let count = library_item_count(store, &route);
                if count == 0 {
                    self.set_zone(store, TvZone::LibraryHeader);
                    return;
                }
                let cur = self.library_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.library_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= LIBRARY_GRID_COLS {
                        self.library_idx.set(cur - LIBRARY_GRID_COLS);
                        store.tv_row_focus_index.set(cur - LIBRARY_GRID_COLS);
                    } else {
                        self.set_zone(store, TvZone::LibraryHeader);
                    }
                } else if dy > 0 {
                    let next = (cur + LIBRARY_GRID_COLS).min(count - 1);
                    self.library_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }

            // --- SETTINGS ---
            TvZone::SettingsList => {
                const SETTINGS_TOTAL: usize = 8;
                let cur = self.settings_idx.get_untracked();
                if cur == 4 && dx != 0 {
                    let cur_route = store.update_prefs.with(|p| p.download_route);
                    let pos = UpdateDownloadRoute::ALL
                        .iter()
                        .position(|&r| r == cur_route)
                        .unwrap_or(0);
                    let next_pos = step_clamped(pos, dx, UpdateDownloadRoute::ALL.len());
                    if next_pos != pos {
                        store.set_update_download_route(UpdateDownloadRoute::ALL[next_pos]);
                    }
                } else if cur == 5 && dx != 0 {
                    store.set_live_auto_play(dx > 0);
                } else if dy != 0 {
                    let next = step_clamped(cur, dy, SETTINGS_TOTAL);
                    self.settings_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }

            _ => {}
        }
    }

    fn move_down_from_home_tiles(&self, store: AppStore) {
        if store.active_repo.with(Option::is_none) && store.poster_items.with(Vec::is_empty) {
            self.set_zone(store, TvZone::HomeEmptyActions);
        } else if !store.history_items.with(Vec::is_empty) {
            self.set_zone(store, TvZone::HomeHistory);
        } else if !store.categories.with(Vec::is_empty) {
            self.set_zone(store, TvZone::HomeCategories);
        } else if !store.poster_items.with(Vec::is_empty) {
            self.set_zone(store, TvZone::HomeGrid);
        }
    }

    // -------------------------------------------------------------------------
    // OK / Enter Activation
    // -------------------------------------------------------------------------

    pub fn activate(&self, store: AppStore) {
        // 1. Modals
        if store.update_modal_open.get_untracked() {
            self.activate_update_modal_item(store, self.update_modal_idx.get_untracked());
            return;
        }
        if store.tv_site_picker_open.get_untracked() {
            let idx = self.site_picker_idx.get_untracked();
            let sites = store.sites.get_untracked();
            if let Some(site) = sites.get(idx) {
                store.select_site(site.key.clone());
                self.close_site_picker(store);
            } else {
                self.close_site_picker(store);
                self.open_push_modal(store);
            }
            return;
        }
        if store.tv_push_modal_open.get_untracked() {
            match self.push_modal_idx.get_untracked() {
                0 => {
                    self.close_push_modal(store);
                    store.load_demo_subscription();
                }
                1 => {
                    self.close_push_modal(store);
                    self.open_repo_modal(store);
                }
                _ => self.close_push_modal(store),
            }
            return;
        }
        if store.repo_modal_open.get_untracked() {
            match self.repo_modal_idx.get_untracked() {
                0 => {
                    let url = store.repo_input_url.get_untracked();
                    store.import_repo_url(url, None);
                }
                1 => {
                    self.close_repo_modal(store);
                    store.load_demo_subscription();
                }
                2 => self.close_repo_modal(store),
                i => {
                    let multi_len = store.multi_repo_entries.with(Vec::len);
                    if i < 3 + multi_len {
                        if let Some(entry) = store
                            .multi_repo_entries
                            .with(|list| list.get(i - 3).cloned())
                        {
                            store.select_sub_repo(entry);
                        }
                    } else if let Some(repo_id) = store
                        .repos
                        .with(|list| list.get(i - 3 - multi_len).map(|r| r.id.clone()))
                    {
                        store.switch_saved_repo(repo_id);
                    }
                }
            }
            return;
        }
        if store.tv_menu_open.get_untracked() {
            activate_menu_item(store, *self, self.menu_idx.get_untracked());
            return;
        }

        let route = store.route.get_untracked();

        // 2. Fullscreen VOD Player
        if route == Route::Player {
            if !store.tv_player_osd_visible.get_untracked() {
                store.toggle_play_pause();
            } else {
                self.activate_player_osd(store, self.player_osd_idx.get_untracked());
            }
            return;
        }

        // 3. Fullscreen Live TV with drawer hidden -> OK opens 3-column drawer
        if route == Route::Live && !store.tv_live_drawer_open.get_untracked() {
            store.tv_live_drawer_open.set(true);
            self.set_zone(store, TvZone::LiveChannels);
            return;
        }

        // 4. Zone dispatch
        match self.zone.get_untracked() {
            TvZone::HomeSiteBar => {
                if store.sites.with(Vec::is_empty) {
                    self.open_push_modal(store);
                } else {
                    self.open_site_picker(store);
                }
            }
            TvZone::HomeFuncTiles => self.activate_home_tile(store, self.tile_idx.get_untracked()),
            TvZone::HomeEmptyActions => match self.empty_idx.get_untracked() {
                0 => self.open_push_modal(store),
                _ => {
                    store.load_demo_subscription();
                    self.set_zone(store, TvZone::HomeFuncTiles);
                }
            },
            TvZone::HomeHistory => {
                let idx = self.history_idx.get_untracked();
                if let Some((sk, vid)) = store
                    .history_items
                    .with(|l| l.get(idx).map(|h| (h.site_key.clone(), h.vod_id.clone())))
                {
                    store.open_detail(sk, vid);
                    self.sync_route_focus(
                        store,
                        &Route::Detail {
                            site_key: String::new(),
                            vod_id: String::new(),
                        },
                    );
                }
            }
            TvZone::HomeCategories => {
                let idx = self.cat_idx.get_untracked();
                if idx == 0 {
                    store.select_category(None);
                } else if let Some(cat) = store.categories.with(|l| l.get(idx - 1).cloned()) {
                    store.select_category(Some(cat.type_id));
                }
                self.grid_idx.set(0);
            }
            TvZone::HomeGrid => {
                let idx = self.grid_idx.get_untracked();
                if let Some(vod) = store.poster_items.with(|l| l.get(idx).cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                    self.set_zone(store, TvZone::DetailPreview);
                }
            }

            // --- Search ---
            TvZone::SearchKeyboard => self.activate_search_key(store, self.kb_idx.get_untracked()),
            TvZone::SearchHistory => {
                let idx = self.search_hist_idx.get_untracked();
                if let Some(kw) = store.tv_search_history.with(|l| l.get(idx).cloned()) {
                    store.run_aggregate_search(kw);
                    self.search_res_idx.set(0);
                }
            }
            TvZone::SearchResults => {
                let idx = self.search_res_idx.get_untracked();
                if let Some(vod) = store.search_results.with(|l| l.get(idx).cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                    self.set_zone(store, TvZone::DetailPreview);
                }
            }

            // --- Detail ---
            TvZone::DetailPreview => {
                let resume_idx = store.active_episode_index.get_untracked();
                if let Some((flag, ep)) = episode_at_active_source(store, resume_idx)
                    .or_else(|| episode_at_active_source(store, 0))
                {
                    store.play_episode(flag, resume_idx, ep);
                    self.set_zone(store, TvZone::PlayerStage);
                }
            }
            TvZone::DetailActions => match self.detail_action_idx.get_untracked() {
                0 => {
                    let resume_idx = store.active_episode_index.get_untracked();
                    if let Some((flag, ep)) = episode_at_active_source(store, resume_idx)
                        .or_else(|| episode_at_active_source(store, 0))
                    {
                        store.play_episode(flag, resume_idx, ep);
                        self.set_zone(store, TvZone::PlayerStage);
                    }
                }
                1 => store.toggle_favorite(),
                2 => {
                    if let Some(title) = store
                        .current_detail
                        .with(|d| d.as_ref().map(|x| x.summary.title.clone()))
                    {
                        store.run_aggregate_search(title);
                        self.set_zone(store, TvZone::SearchResults);
                    }
                }
                _ => {
                    store.toggle_episode_reverse();
                    self.detail_range_idx.set(0);
                    self.detail_ep_idx.set(0);
                }
            },
            TvZone::DetailSources => {
                let idx = self.detail_src_idx.get_untracked();
                if let Some(flag) = store.current_detail.with(|d| {
                    d.as_ref()
                        .and_then(|det| det.play_sources.get(idx))
                        .map(|s| s.flag.clone())
                }) {
                    store.selected_play_flag.set(flag);
                    store.tv_episode_range_idx.set(0);
                    self.detail_range_idx.set(0);
                    self.detail_ep_idx.set(0);
                }
            }
            TvZone::DetailRanges => {
                let idx = self.detail_range_idx.get_untracked();
                store.tv_episode_range_idx.set(idx);
                self.detail_ep_idx.set(0);
                self.set_zone(store, TvZone::DetailEpisodes);
            }
            TvZone::DetailEpisodes => {
                let idx = self.detail_ep_idx.get_untracked();
                let visible = visible_detail_episodes(store);
                if let Some((real_idx, ep)) = visible.get(idx).cloned() {
                    let flag = active_play_flag(store);
                    store.play_episode(flag, real_idx, ep);
                    self.set_zone(store, TvZone::PlayerStage);
                }
            }

            // --- Live Drawer ---
            TvZone::LiveGroups => {
                let idx = self.live_group_idx.get_untracked();
                if let Some(g) = store.live_groups.with(|l| l.get(idx).cloned()) {
                    store.select_live_group(g.name);
                    self.live_ch_idx.set(0);
                    self.set_zone(store, TvZone::LiveChannels);
                }
            }
            TvZone::LiveChannels => {
                let channels = active_live_channels(store);
                let idx = self.live_ch_idx.get_untracked();
                if let Some(ch) = channels.get(idx).cloned() {
                    store.select_live_channel(ch);
                    store.tv_live_drawer_open.set(false);
                    self.set_zone(store, TvZone::LiveStage);
                }
            }
            TvZone::LiveEpg => {
                let line_count = store
                    .active_live_channel
                    .with(|c| c.as_ref().map(|ch| ch.urls.len()).unwrap_or(0));
                let idx = self.live_epg_idx.get_untracked();
                if idx < line_count {
                    store.switch_live_line_to(idx);
                } else {
                    store.probe_active_live_channel();
                }
            }

            // --- Library ---
            TvZone::LibraryHeader => match self.library_header_idx.get_untracked() {
                0 => {
                    store.go_back();
                    let now = store.route.get_untracked();
                    self.sync_route_focus(store, &now);
                }
                _ => store.clear_history(),
            },
            TvZone::LibraryGrid => {
                let idx = self.library_idx.get_untracked();
                let target = match route {
                    Route::Favorites => store
                        .favorite_items
                        .with(|l| l.get(idx).map(|x| (x.site_key.clone(), x.vod_id.clone()))),
                    _ => store
                        .history_items
                        .with(|l| l.get(idx).map(|x| (x.site_key.clone(), x.vod_id.clone()))),
                };
                if let Some((sk, vid)) = target {
                    store.open_detail(sk, vid);
                    self.set_zone(store, TvZone::DetailPreview);
                }
            }

            // --- Settings ---
            TvZone::SettingsList => {
                self.activate_settings_item(store, self.settings_idx.get_untracked())
            }

            _ => {}
        }
    }

    pub fn activate_home_tile(&self, store: AppStore, idx: usize) {
        self.tile_idx.set(idx);
        match idx {
            0 => {
                // 点播 / 切换站源
                if store.sites.with(Vec::is_empty) {
                    self.open_push_modal(store);
                } else {
                    self.open_site_picker(store);
                }
            }
            1 => {
                // 直播
                store.navigate(Route::Live);
                store.ensure_live_session_started();
                self.sync_route_focus(store, &Route::Live);
            }
            2 => {
                // 搜索
                store.navigate(Route::Search);
                self.sync_route_focus(store, &Route::Search);
            }
            3 => {
                // 历史
                store.refresh_library();
                store.navigate(Route::History);
                self.sync_route_focus(store, &Route::History);
            }
            4 => {
                // 收藏
                store.refresh_library();
                store.navigate(Route::Favorites);
                self.sync_route_focus(store, &Route::Favorites);
            }
            5 => {
                // 手机扫码推送
                self.open_push_modal(store);
            }
            _ => {
                // 设置
                store.refresh_logs();
                store.navigate(Route::Settings);
                self.sync_route_focus(store, &Route::Settings);
            }
        }
    }

    pub fn activate_search_key(&self, store: AppStore, idx: usize) {
        self.kb_idx.set(idx);
        match idx {
            0 => self.open_push_modal(store),
            1 => {
                store.search_query.update(|q| {
                    q.pop();
                });
            }
            2 => {
                store.search_query.set(String::new());
                store.search_results.set(Vec::new());
            }
            3 => {
                // Quick-fill hot keyword "三体" for 1-click remote demo
                let next_hot = store
                    .tv_search_history
                    .with(|h| h.first().cloned())
                    .unwrap_or_else(|| "三体".to_string());
                store.run_aggregate_search(next_hot);
                self.search_res_idx.set(0);
            }
            4 => {
                let q = store.search_query.get_untracked();
                if !q.trim().is_empty() {
                    store.run_aggregate_search(q);
                    self.search_res_idx.set(0);
                } else {
                    store
                        .status_banner
                        .set(Some("请先拼写片名或选择右侧热词".to_string()));
                }
            }
            5 => {
                store.go_back();
                let now = store.route.get_untracked();
                self.sync_route_focus(store, &now);
            }
            k if (6..SEARCH_KB_KEYS).contains(&k) => {
                let ch = SEARCH_KB_CHARS[k - 6];
                store.search_query.update(|q| q.push(ch));
            }
            _ => {}
        }
    }

    pub fn activate_player_osd(&self, store: AppStore, idx: usize) {
        self.player_osd_idx.set(idx);
        store.flash_tv_player_osd(true);
        match idx {
            0 => store.toggle_play_pause(),
            1 => store.step_vod_episode(-1),
            2 => store.step_vod_episode(1),
            3 => {
                // Cycle to next play source smoothly with progress preservation
                let cur_flag = store.selected_play_flag.get_untracked();
                let next_flag = store.current_detail.with(|d| {
                    let sources = &d.as_ref()?.play_sources;
                    if sources.len() <= 1 {
                        return None;
                    }
                    let pos = sources.iter().position(|s| s.flag == cur_flag).unwrap_or(0);
                    Some(sources[(pos + 1) % sources.len()].flag.clone())
                });
                if let Some(flag) = next_flag {
                    store.switch_player_source(flag);
                } else {
                    store
                        .status_banner
                        .set(Some("当前影片暂无其他备用线路".to_string()));
                }
            }
            4 => {
                let cur = store.player_rate.get_untracked();
                let next = if cur < 1.15 {
                    1.25
                } else if cur < 1.4 {
                    1.5
                } else if cur < 1.8 {
                    2.0
                } else {
                    1.0
                };
                store.set_playback_rate(next);
            }
            _ => {
                store.tv_player_osd_visible.set(false);
                store.go_back();
                let now = store.route.get_untracked();
                self.sync_route_focus(store, &now);
            }
        }
    }

    pub fn activate_update_modal_item(&self, store: AppStore, idx: usize) {
        self.update_modal_idx.set(idx);
        match idx {
            0..=2 => {
                if let Some(&route) = UpdateDownloadRoute::ALL.get(idx) {
                    store.set_update_download_route(route);
                }
            }
            3 => {
                if store.is_update_download_active() {
                    store.cancel_update_download();
                } else if store.update_download_progress.with(|p| {
                    p.as_ref().is_some_and(|x| {
                        x.state == UpdateDownloadState::Completed && x.verified_sha256.is_some()
                    })
                }) {
                    store.open_downloaded_update();
                } else if store.update_download_progress.with(|p| {
                    p.as_ref().is_some_and(|x| {
                        x.state == UpdateDownloadState::Completed && x.verified_sha256.is_none()
                    })
                }) {
                    store.open_update_release_page();
                } else if store.update_error.with(Option::is_some) {
                    if !store.update_checking.get_untracked() {
                        store.check_for_updates(true);
                    }
                } else if store.update_check_result.with(|r| {
                    r.as_ref()
                        .is_some_and(|x| x.has_update && x.can_direct_download && x.asset.is_some())
                }) {
                    store.start_update_download();
                } else if store
                    .update_check_result
                    .with(|r| r.as_ref().is_some_and(|x| x.has_update))
                {
                    store.open_update_release_page();
                } else if !store.update_checking.get_untracked() {
                    store.check_for_updates(true);
                }
            }
            4 => {
                if store.is_update_download_active() {
                    self.close_update_modal(store);
                } else if store.update_download_progress.with(|p| {
                    p.as_ref()
                        .is_some_and(|x| x.state == UpdateDownloadState::Completed)
                }) {
                    store.reveal_downloaded_update();
                } else if store
                    .update_check_result
                    .with(|r| r.as_ref().is_some_and(|x| x.has_update))
                {
                    store.skip_latest_update_version();
                    self.restore_after_modal(store);
                } else {
                    store.open_update_release_page();
                }
            }
            _ => self.close_update_modal(store),
        }
    }

    pub fn activate_settings_item(&self, store: AppStore, idx: usize) {
        self.settings_idx.set(idx);
        match idx {
            0 => self.open_push_modal(store),
            1 => self.open_repo_modal(store),
            2 => store.load_demo_subscription(),
            3 => self.open_update_modal(store),
            4 => {
                let cur = store.update_prefs.with(|p| p.download_route);
                let pos = UpdateDownloadRoute::ALL
                    .iter()
                    .position(|&r| r == cur)
                    .unwrap_or(0);
                let next = UpdateDownloadRoute::ALL[(pos + 1) % UpdateDownloadRoute::ALL.len()];
                store.set_update_download_route(next);
            }
            5 => store.set_live_auto_play(!store.live_auto_play.get_untracked()),
            6 => store.export_logs(),
            _ => {
                store.go_back();
                let now = store.route.get_untracked();
                self.sync_route_focus(store, &now);
            }
        }
    }

    // -------------------------------------------------------------------------
    // Back Button (`Escape` / `Backspace` / Android `on_back_press`)
    // -------------------------------------------------------------------------

    /// Handles Back key press. Returns `true` if consumed internally, or `false` if OS may exit.
    pub fn handle_system_back(&self, store: AppStore) -> bool {
        if store.update_modal_open.get_untracked() {
            self.close_update_modal(store);
            return true;
        }
        if store.tv_site_picker_open.get_untracked() {
            self.close_site_picker(store);
            return true;
        }
        if store.tv_push_modal_open.get_untracked() {
            self.close_push_modal(store);
            return true;
        }
        if store.repo_modal_open.get_untracked() {
            self.close_repo_modal(store);
            return true;
        }
        if store.tv_menu_open.get_untracked() {
            self.close_menu(store);
            return true;
        }

        let route = store.route.get_untracked();
        if route == Route::Player && store.tv_player_osd_visible.get_untracked() {
            store.tv_player_osd_visible.set(false);
            self.set_zone(store, TvZone::PlayerStage);
            return true;
        }
        if route == Route::Live && store.tv_live_drawer_open.get_untracked() {
            store.tv_live_drawer_open.set(false);
            self.set_zone(store, TvZone::LiveStage);
            return true;
        }

        if route != Route::Discover {
            store.go_back();
            let now = store.route.get_untracked();
            self.sync_route_focus(store, &now);
            return true;
        }

        // On Home: if scrolled down into history/categories/grid, first jump back up to tiles!
        let zone = self.zone.get_untracked();
        if !matches!(zone, TvZone::HomeFuncTiles | TvZone::HomeSiteBar) {
            self.set_zone(store, TvZone::HomeFuncTiles);
            return true;
        }

        // FongMi Home double-Back exit guard
        store.handle_tv_home_back_guard()
    }

    pub fn back(&self, store: AppStore) {
        let _ = self.handle_system_back(store);
    }
}

// =============================================================================
// Shared Pure Helpers for TV Views
// =============================================================================

pub fn default_zone_for_route(route: &Route) -> TvZone {
    match route {
        Route::Discover => TvZone::HomeFuncTiles,
        Route::Search => TvZone::SearchKeyboard,
        Route::Detail { .. } => TvZone::DetailPreview,
        Route::Player => TvZone::PlayerStage,
        Route::Live => TvZone::LiveStage,
        Route::History | Route::Favorites => TvZone::LibraryGrid,
        Route::Settings => TvZone::SettingsList,
    }
}

fn step_clamped(cur: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (cur as isize + delta).clamp(0, len as isize - 1) as usize
}

pub fn active_live_channels(store: AppStore) -> Vec<LiveChannel> {
    let groups = store.live_groups.get_untracked();
    let active = store.active_live_group.get_untracked();
    groups
        .into_iter()
        .find(|g| g.name == active)
        .map(|g| g.channels)
        .unwrap_or_default()
}

pub fn active_play_flag(store: AppStore) -> String {
    let selected = store.selected_play_flag.get_untracked();
    store.current_detail.with(|d| {
        d.as_ref()
            .and_then(|det| {
                det.play_sources
                    .iter()
                    .find(|s| s.flag == selected)
                    .or_else(|| det.play_sources.first())
            })
            .map(|s| s.flag.clone())
            .unwrap_or(selected)
    })
}

pub fn active_detail_episode_count(store: AppStore) -> usize {
    let active_flag = store.selected_play_flag.get_untracked();
    store.current_detail.with(|d| {
        d.as_ref()
            .and_then(|det| {
                det.play_sources
                    .iter()
                    .find(|s| s.flag == active_flag)
                    .or_else(|| det.play_sources.first())
            })
            .map(|s| s.episodes.len())
            .unwrap_or(0)
    })
}

pub fn episode_range_count(total_eps: usize) -> usize {
    if total_eps == 0 {
        return 0;
    }
    total_eps.div_ceil(EPISODE_RANGE_SIZE)
}

/// Returns `(original_index, Episode)` pairs for the active 20-episode chunk, honoring reverse order.
pub fn visible_detail_episodes(store: AppStore) -> Vec<(usize, Episode)> {
    let active_flag = store.selected_play_flag.get();
    let reverse = store.tv_episode_reverse.get();
    let range_idx = store.tv_episode_range_idx.get();

    let all: Vec<(usize, Episode)> = store.current_detail.with(|d| {
        let Some(src) = d.as_ref().and_then(|det| {
            det.play_sources
                .iter()
                .find(|s| s.flag == active_flag)
                .or_else(|| det.play_sources.first())
        }) else {
            return Vec::new();
        };
        let mut indexed: Vec<(usize, Episode)> = src.episodes.iter().cloned().enumerate().collect();
        if reverse {
            indexed.reverse();
        }
        indexed
    });

    if all.is_empty() {
        return Vec::new();
    }
    let start = (range_idx * EPISODE_RANGE_SIZE).min(all.len().saturating_sub(1));
    let end = (start + EPISODE_RANGE_SIZE).min(all.len());
    all[start..end].to_vec()
}

pub fn episode_at_active_source(store: AppStore, idx: usize) -> Option<(String, Episode)> {
    let active_flag = store.selected_play_flag.get_untracked();
    store.current_detail.with(|d| {
        let src = d
            .as_ref()?
            .play_sources
            .iter()
            .find(|s| s.flag == active_flag)
            .or_else(|| d.as_ref()?.play_sources.first())?;
        let ep = src.episodes.get(idx)?.clone();
        Some((src.flag.clone(), ep))
    })
}

fn library_item_count(store: AppStore, route: &Route) -> usize {
    match route {
        Route::Favorites => store.favorite_items.with(Vec::len),
        _ => store.history_items.with(Vec::len),
    }
}

pub fn menu_item_count(store: AppStore) -> usize {
    store.sites.with(Vec::len) + 2 // Push + Repo
}

fn activate_menu_item(store: AppStore, focus: TvFocus, idx: usize) {
    let sites = store.sites.get_untracked();
    if let Some(site) = sites.get(idx) {
        store.select_site(site.key.clone());
        focus.close_menu(store);
        return;
    }
    let offset = idx.saturating_sub(sites.len());
    match offset {
        0 => {
            focus.close_menu(store);
            focus.open_push_modal(store);
        }
        _ => {
            focus.close_menu(store);
            focus.open_repo_modal(store);
        }
    }
}
