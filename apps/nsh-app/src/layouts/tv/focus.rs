//! D-Pad focus state machine with per-row focus memory for OmniBox TV layout.

use nsh_core::prelude::*;

use crate::router::Route;
use crate::state::AppStore;

/// Active focus zone on TV screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvZone {
    TopRail,
    Hero,
    Categories,
    Grid,
    SearchGrid,
    DetailActions,
    DetailSources,
    DetailEpisodes,
    PlayerControls,
    LiveGroups,
    LiveChannels,
    LibraryList,
    SettingsList,
    Menu,
}

impl TvZone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopRail => "top_rail",
            Self::Hero => "hero",
            Self::Categories => "categories",
            Self::Grid => "grid",
            Self::SearchGrid => "search_grid",
            Self::DetailActions => "detail_actions",
            Self::DetailSources => "detail_sources",
            Self::DetailEpisodes => "detail_episodes",
            Self::PlayerControls => "player_controls",
            Self::LiveGroups => "live_groups",
            Self::LiveChannels => "live_channels",
            Self::LibraryList => "library_list",
            Self::SettingsList => "settings_list",
            Self::Menu => "menu",
        }
    }
}

/// Top rail routes in exact horizontal D-Pad order.
pub const TOP_RAIL_ROUTES: [Route; 6] = [
    Route::Discover,
    Route::Search,
    Route::Live,
    Route::History,
    Route::Favorites,
    Route::Settings,
];

/// Reactive D-Pad focus controller with per-row position memory.
#[derive(Clone, Copy)]
pub struct TvFocus {
    pub zone: Signal<TvZone>,
    pub top_idx: Signal<usize>,
    pub hero_idx: Signal<usize>,
    pub cat_idx: Signal<usize>,
    pub grid_idx: Signal<usize>,
    pub search_idx: Signal<usize>,
    pub detail_action_idx: Signal<usize>,
    pub detail_src_idx: Signal<usize>,
    pub detail_ep_idx: Signal<usize>,
    pub player_idx: Signal<usize>,
    pub live_group_idx: Signal<usize>,
    pub live_ch_idx: Signal<usize>,
    pub library_idx: Signal<usize>,
    pub settings_idx: Signal<usize>,
    pub menu_idx: Signal<usize>,
    prev_zone_before_menu: Signal<TvZone>,
}

impl TvFocus {
    pub fn new(store: AppStore) -> Self {
        let initial_zone = match store.route.get_untracked() {
            Route::Discover => TvZone::TopRail,
            Route::Search => TvZone::SearchGrid,
            Route::Detail { .. } => TvZone::DetailEpisodes,
            Route::Player => TvZone::PlayerControls,
            Route::Live => TvZone::LiveChannels,
            Route::History | Route::Favorites => TvZone::LibraryList,
            Route::Settings => TvZone::SettingsList,
        };
        store.tv_focused_zone.set(initial_zone.as_str().to_string());
        Self {
            zone: signal(initial_zone),
            top_idx: signal(0),
            hero_idx: signal(0),
            cat_idx: signal(0),
            grid_idx: signal(0),
            search_idx: signal(0),
            detail_action_idx: signal(0),
            detail_src_idx: signal(0),
            detail_ep_idx: signal(0),
            player_idx: signal(0),
            live_group_idx: signal(0),
            live_ch_idx: signal(0),
            library_idx: signal(0),
            settings_idx: signal(0),
            menu_idx: signal(0),
            prev_zone_before_menu: signal(TvZone::TopRail),
        }
    }

    pub fn set_zone(&self, store: AppStore, next: TvZone) {
        self.zone.set(next);
        store.tv_focused_zone.set(next.as_str().to_string());
        let row_idx = match next {
            TvZone::TopRail => self.top_idx.get_untracked(),
            TvZone::Hero => self.hero_idx.get_untracked(),
            TvZone::Categories => self.cat_idx.get_untracked(),
            TvZone::Grid => self.grid_idx.get_untracked(),
            TvZone::SearchGrid => self.search_idx.get_untracked(),
            TvZone::DetailActions => self.detail_action_idx.get_untracked(),
            TvZone::DetailSources => self.detail_src_idx.get_untracked(),
            TvZone::DetailEpisodes => self.detail_ep_idx.get_untracked(),
            TvZone::PlayerControls => self.player_idx.get_untracked(),
            TvZone::LiveGroups => self.live_group_idx.get_untracked(),
            TvZone::LiveChannels => self.live_ch_idx.get_untracked(),
            TvZone::LibraryList => self.library_idx.get_untracked(),
            TvZone::SettingsList => self.settings_idx.get_untracked(),
            TvZone::Menu => self.menu_idx.get_untracked(),
        };
        store.tv_row_focus_index.set(row_idx);
    }

    pub fn open_menu(&self, store: AppStore) {
        let cur = self.zone.get_untracked();
        if cur != TvZone::Menu {
            self.prev_zone_before_menu.set(cur);
        }
        self.menu_idx.set(0);
        store.tv_menu_open.set(true);
        self.set_zone(store, TvZone::Menu);
    }

    pub fn close_menu(&self, store: AppStore) {
        store.tv_menu_open.set(false);
        let prev = self.prev_zone_before_menu.get_untracked();
        self.set_zone(store, prev);
    }

    pub fn sync_route_focus(&self, store: AppStore, route: &Route) {
        let target = match route {
            Route::Discover => TvZone::Hero,
            Route::Search => TvZone::SearchGrid,
            Route::Detail { .. } => TvZone::DetailEpisodes,
            Route::Player => TvZone::PlayerControls,
            Route::Live => TvZone::LiveChannels,
            Route::History | Route::Favorites => TvZone::LibraryList,
            Route::Settings => TvZone::SettingsList,
        };
        self.set_zone(store, target);
    }

    /// Handles `ArrowLeft`, `ArrowRight`, `ArrowUp`, `ArrowDown`.
    pub fn move_dir(&self, store: AppStore, dx: isize, dy: isize) {
        if store.tv_menu_open.get_untracked() {
            let total = menu_item_count(store);
            if total == 0 {
                return;
            }
            if dy != 0 {
                let next = step_clamped(self.menu_idx.get_untracked(), dy, total);
                self.menu_idx.set(next);
                store.tv_row_focus_index.set(next);
            }
            return;
        }

        let zone = self.zone.get_untracked();
        let route = store.route.get_untracked();

        // Fullscreen Live TV with drawer closed: Up/Down zaps channels directly.
        if route == Route::Live && !store.tv_live_drawer_open.get_untracked() {
            if dy < 0 {
                store.step_live_channel(-1);
            } else if dy > 0 {
                store.step_live_channel(1);
            }
            return;
        }

        match zone {
            TvZone::TopRail => {
                if dx != 0 {
                    let next =
                        step_clamped(self.top_idx.get_untracked(), dx, TOP_RAIL_ROUTES.len());
                    self.top_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy > 0 {
                    match route {
                        Route::Discover => self.set_zone(store, TvZone::Hero),
                        Route::Search => self.set_zone(store, TvZone::SearchGrid),
                        Route::Detail { .. } => self.set_zone(store, TvZone::DetailActions),
                        Route::History | Route::Favorites => {
                            self.set_zone(store, TvZone::LibraryList)
                        }
                        Route::Settings => self.set_zone(store, TvZone::SettingsList),
                        _ => {}
                    }
                }
            }
            TvZone::Hero => {
                if dx != 0 {
                    let next = step_clamped(self.hero_idx.get_untracked(), dx, 2);
                    self.hero_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::TopRail);
                } else if dy > 0 {
                    if !store.categories.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::Categories);
                    } else if !store.poster_items.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::Grid);
                    }
                }
            }
            TvZone::Categories => {
                let count = store.categories.with(Vec::len) + 1;
                if dx != 0 {
                    let next = step_clamped(self.cat_idx.get_untracked(), dx, count);
                    self.cat_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::Hero);
                } else if dy > 0 && !store.poster_items.with(Vec::is_empty) {
                    self.set_zone(store, TvZone::Grid);
                }
            }
            TvZone::Grid => {
                let count = store.poster_items.with(Vec::len);
                if count == 0 {
                    self.set_zone(store, TvZone::Hero);
                    return;
                }
                let cols = 4usize;
                let cur = self.grid_idx.get_untracked().min(count.saturating_sub(1));
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= cols {
                        let next = cur - cols;
                        self.grid_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    } else if !store.categories.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::Categories);
                    } else {
                        self.set_zone(store, TvZone::Hero);
                    }
                } else if dy > 0 {
                    let next = (cur + cols).min(count - 1);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
            TvZone::SearchGrid => {
                let count = store.search_results.with(Vec::len);
                if dx != 0 && count > 0 {
                    let next = step_clamped(self.search_idx.get_untracked(), dx, count);
                    self.search_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    let cur = self.search_idx.get_untracked();
                    if cur >= 4 {
                        self.search_idx.set(cur - 4);
                        store.tv_row_focus_index.set(cur - 4);
                    } else {
                        self.set_zone(store, TvZone::TopRail);
                    }
                } else if dy > 0 && count > 0 {
                    let next = (self.search_idx.get_untracked() + 4).min(count - 1);
                    self.search_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
            TvZone::DetailActions => {
                if dx != 0 {
                    let next = step_clamped(self.detail_action_idx.get_untracked(), dx, 2);
                    self.detail_action_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::TopRail);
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
                    self.set_zone(store, TvZone::DetailActions);
                } else if dy > 0 {
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::DetailEpisodes => {
                let count = active_detail_episode_count(store);
                if dx != 0 && count > 0 {
                    let next = step_clamped(self.detail_ep_idx.get_untracked(), dx, count);
                    self.detail_ep_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    self.set_zone(store, TvZone::DetailSources);
                }
            }
            TvZone::PlayerControls => {
                if dx != 0 {
                    let next = step_clamped(self.player_idx.get_untracked(), dx, 5);
                    self.player_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    store.adjust_volume(10);
                } else if dy > 0 {
                    store.adjust_volume(-10);
                }
            }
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
                }
            }
            TvZone::LibraryList => {
                let count = match route {
                    Route::Favorites => store.favorite_items.with(Vec::len),
                    _ => store.history_items.with(Vec::len),
                };
                if dy < 0 {
                    let cur = self.library_idx.get_untracked();
                    if cur == 0 {
                        self.set_zone(store, TvZone::TopRail);
                    } else {
                        self.library_idx.set(cur - 1);
                        store.tv_row_focus_index.set(cur - 1);
                    }
                } else if dy > 0 && count > 0 {
                    let next = (self.library_idx.get_untracked() + 1).min(count - 1);
                    self.library_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
            TvZone::SettingsList => {
                let total = 7usize; // 4 layout modes + 2 appearance + repo
                if dy < 0 {
                    let cur = self.settings_idx.get_untracked();
                    if cur == 0 {
                        self.set_zone(store, TvZone::TopRail);
                    } else {
                        self.settings_idx.set(cur - 1);
                        store.tv_row_focus_index.set(cur - 1);
                    }
                } else if dy > 0 {
                    let next = (self.settings_idx.get_untracked() + 1).min(total - 1);
                    self.settings_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
            TvZone::Menu => {}
        }
    }

    /// Handles `Enter` (OK button on TV remote).
    pub fn activate(&self, store: AppStore) {
        if store.tv_menu_open.get_untracked() {
            activate_menu_item(store, *self, self.menu_idx.get_untracked());
            return;
        }

        let route = store.route.get_untracked();
        if route == Route::Live && !store.tv_live_drawer_open.get_untracked() {
            store.tv_live_drawer_open.set(true);
            self.set_zone(store, TvZone::LiveChannels);
            return;
        }

        match self.zone.get_untracked() {
            TvZone::TopRail => {
                let idx = self.top_idx.get_untracked().min(TOP_RAIL_ROUTES.len() - 1);
                let target = TOP_RAIL_ROUTES[idx].clone();
                if matches!(target, Route::History | Route::Favorites) {
                    store.refresh_library();
                } else if matches!(target, Route::Settings) {
                    store.refresh_logs();
                }
                store.navigate_root(target.clone());
                self.sync_route_focus(store, &target);
            }
            TvZone::Hero => {
                let idx = self.hero_idx.get_untracked();
                if store.active_repo.with(Option::is_none) {
                    if idx == 0 {
                        store.load_demo_subscription();
                    } else {
                        store.repo_modal_open.set(true);
                    }
                } else if let Some(vod) = store.poster_items.with(|list| list.first().cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::Categories => {
                let idx = self.cat_idx.get_untracked();
                if idx == 0 {
                    store.select_category(None);
                } else if let Some(cat) = store.categories.with(|l| l.get(idx - 1).cloned()) {
                    store.select_category(Some(cat.type_id));
                }
                self.grid_idx.set(0);
            }
            TvZone::Grid => {
                let idx = self.grid_idx.get_untracked();
                if let Some(vod) = store.poster_items.with(|l| l.get(idx).cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::SearchGrid => {
                let idx = self.search_idx.get_untracked();
                if let Some(vod) = store.search_results.with(|l| l.get(idx).cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::DetailActions => {
                let idx = self.detail_action_idx.get_untracked();
                if idx == 0 {
                    if let Some((flag, ep)) = first_episode_of_active_source(store) {
                        store.play_episode(flag, 0, ep);
                        self.set_zone(store, TvZone::PlayerControls);
                    }
                } else {
                    store.toggle_favorite();
                }
            }
            TvZone::DetailSources => {
                let idx = self.detail_src_idx.get_untracked();
                if let Some(flag) = store.current_detail.with(|d| {
                    d.as_ref()
                        .and_then(|det| det.play_sources.get(idx))
                        .map(|s| s.flag.clone())
                }) {
                    store.selected_play_flag.set(flag);
                    self.detail_ep_idx.set(0);
                }
            }
            TvZone::DetailEpisodes => {
                let idx = self.detail_ep_idx.get_untracked();
                if let Some((flag, ep)) = episode_at_active_source(store, idx) {
                    store.play_episode(flag, idx, ep);
                    self.set_zone(store, TvZone::PlayerControls);
                }
            }
            TvZone::PlayerControls => match self.player_idx.get_untracked() {
                0 => store.toggle_play_pause(),
                1 => store.seek_relative(-10_000),
                2 => store.seek_relative(30_000),
                3 => {
                    let cur = store.player_rate.get_untracked();
                    let next = if cur < 1.2 {
                        1.5
                    } else if cur < 1.8 {
                        2.0
                    } else {
                        1.0
                    };
                    store.set_playback_rate(next);
                }
                _ => {
                    store.go_back();
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            },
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
                }
            }
            TvZone::LibraryList => {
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
                    self.set_zone(store, TvZone::DetailEpisodes);
                }
            }
            TvZone::SettingsList => match self.settings_idx.get_untracked() {
                0 => store.set_layout_override("auto"),
                1 => store.set_layout_override("desktop"),
                2 => store.set_layout_override("tv"),
                3 => store.set_layout_override("mobile"),
                4 => store.set_appearance_mode("dark"),
                5 => store.set_appearance_mode("light"),
                _ => store.repo_modal_open.set(true),
            },
            TvZone::Menu => {}
        }
    }

    /// Handles `Escape` / `Backspace` (Back button on TV remote).
    pub fn back(&self, store: AppStore) {
        if store.repo_modal_open.get_untracked() {
            store.repo_modal_open.set(false);
            return;
        }
        if store.tv_menu_open.get_untracked() {
            self.close_menu(store);
            return;
        }
        if store.route.get_untracked() == Route::Live && store.tv_live_drawer_open.get_untracked() {
            store.tv_live_drawer_open.set(false);
            return;
        }
        let prev_route = store.route.get_untracked();
        if prev_route != Route::Discover {
            store.go_back();
            let now_route = store.route.get_untracked();
            self.sync_route_focus(store, &now_route);
        } else {
            self.set_zone(store, TvZone::TopRail);
        }
    }
}

fn step_clamped(cur: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let next = cur as isize + delta;
    next.clamp(0, len as isize - 1) as usize
}

pub fn active_live_channels(store: AppStore) -> Vec<core_model::LiveChannel> {
    let groups = store.live_groups.get_untracked();
    let active = store.active_live_group.get_untracked();
    groups
        .into_iter()
        .find(|g| g.name == active)
        .map(|g| g.channels)
        .unwrap_or_default()
}

fn active_detail_episode_count(store: AppStore) -> usize {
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

fn first_episode_of_active_source(store: AppStore) -> Option<(String, core_model::Episode)> {
    episode_at_active_source(store, 0)
}

fn episode_at_active_source(store: AppStore, idx: usize) -> Option<(String, core_model::Episode)> {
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

pub fn menu_item_count(store: AppStore) -> usize {
    let site_count = store.sites.with(Vec::len);
    site_count + 5 // 1 repo modal + 4 layout overrides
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
            store.repo_modal_open.set(true);
        }
        1 => {
            focus.close_menu(store);
            store.set_layout_override("desktop");
        }
        2 => {
            focus.close_menu(store);
            store.set_layout_override("tv");
        }
        3 => {
            focus.close_menu(store);
            store.set_layout_override("mobile");
        }
        _ => {
            focus.close_menu(store);
            store.set_layout_override("auto");
        }
    }
}
