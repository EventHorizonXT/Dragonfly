//! FongMi TV-inspired 10-foot D-Pad Remote Control Framework.
//!
//! Features:
//! - Complete reactive focus state machine covering Home, Detail (including Error/Loading retry,
//!   20-ep range chunks, measured-column 2D episode grid), Fullscreen VOD Player (8-item OSD with
//!   Subtitle & Danmaku controls + persistent Error recovery), Fullscreen Live TV (debounced 0-9
//!   digit zap with OK commit, backup line switch, 3-column drawer), 2-Pane Remote Keyboard Search
//!   (including zero-hits retry), Library (with Load More & error retry), Settings (including exit
//!   from temporary layout preview + distinct header Back zone), and focus-stack modals
//!   (ConfirmDialog with Cancel default, JarQrModal, UpdateModal, MenuOverlay, RepoModal with
//!   shared action table & TextInput focus, PushModal with stop/background controls, SitePicker).
//! - Reactive focus reconciliation (`reconcile`) so async completions (LAN push, repo import,
//!   playback errors, modal dismissal) never strand D-Pad focus on an invisible zone.
//! - Per-route focus memory so Back restores the triggering item or safe header fallback.

use core_model::{Episode, LiveChannel, UpdateDownloadRoute, UpdateDownloadState};
use nsh_core::prelude::*;

use crate::router::Route;
use crate::state::AppStore;

/// Fallback column counts (overridden live by `.on_layout` measurements in `store.tv_grid_cols_*`).
pub const HOME_GRID_COLS: usize = 5;
pub const DETAIL_EP_COLS: usize = 6;
pub const EPISODE_RANGE_SIZE: usize = 20;
pub const SEARCH_KB_COLS: usize = 6;
pub const SEARCH_KB_KEYS: usize = 42;
pub const SEARCH_RESULT_COLS: usize = 3;
pub const LIBRARY_GRID_COLS: usize = 4;

/// Maximum visible continue-watching cards on Home before the trailing "全部历史" card (HIG-11).
pub const HOME_HISTORY_MAX: usize = 10;

/// Number of vector-icon controls in the TV VOD Player bottom OSD (HIG-74).
pub const PLAYER_OSD_COUNT: usize = 8;

/// Characters on rows 1..=6 of the 6-column FongMi remote keyboard (indices 6..42).
pub const SEARCH_KB_CHARS: [char; 36] = [
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S',
    'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
];

/// Computes real visible column count of a wrapping flex row from measured width (HIG-12).
pub fn compute_grid_cols(container_width: f32, card_width: f32, gap: f32) -> usize {
    if !container_width.is_finite() || container_width <= 0.0 {
        return 1;
    }
    ((container_width + gap) / (card_width + gap))
        .floor()
        .max(1.0) as usize
}

/// Shared ordered action table for `tv/repo_modal.rs` and D-Pad navigation (HIG-06).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvRepoAction {
    InputName,
    InputUrl,
    SaveEdit,
    CancelEdit,
    Import,
    LoadDemo,
    Close,
    SubRepo(usize),
    SwitchRepo(usize),
    EditRepo(usize),
    RefreshRepo(usize),
    DeleteRepo(usize),
}

/// Shared ordered action table for `tv/push_modal.rs` and D-Pad navigation (HIG-52, HIG-61, R2-HIG-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvPushAction {
    RetryStart,
    StopAndClose,
    KeepBgAndClose,
    LoadDemo,
    ManualInput,
}

/// Stable action identity for Library header buttons so disappearing `Retry` NEVER slides focus onto `ClearHistory` (R2-HIG-15, R8-HIG-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvLibraryHeaderAction {
    Back,
    RetrySaveUnsaved,
    Retry,
    ClearHistory,
}

/// Stable action identity for TV VOD Player OSD controls (HIG-74: hides Danmaku toggle when no source exists).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvPlayerOsdAction {
    TogglePlay,
    PrevEp,
    NextEp,
    SwitchSource,
    Rate,
    Subtitle,
    Danmaku,
    Exit,
}

/// Shared ordered action table for `tv/settings.rs` and D-Pad navigation (HIG-03, HIG-69).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvSettingsAction {
    ExitLayoutPreview,
    PushModal,
    RepoModal,
    LoadDemo,
    CheckUpdate,
    UpdateRoute,
    LiveAutoPlay,
    ExportLogs,
    BackHome,
}

/// Builds the exact ordered action list rendered in `tv/repo_modal.rs` (HIG-06).
pub fn tv_repo_actions(store: AppStore) -> Vec<TvRepoAction> {
    let mut actions = vec![TvRepoAction::InputName, TvRepoAction::InputUrl];
    if store.editing_repo_id.with_untracked(Option::is_some) {
        actions.push(TvRepoAction::SaveEdit);
        actions.push(TvRepoAction::CancelEdit);
    } else {
        actions.push(TvRepoAction::Import);
        actions.push(TvRepoAction::LoadDemo);
    }
    actions.push(TvRepoAction::Close);

    let multi_len = store.multi_repo_entries.with_untracked(Vec::len);
    for i in 0..multi_len {
        actions.push(TvRepoAction::SubRepo(i));
    }
    let repo_len = store.repos.with_untracked(Vec::len);
    for i in 0..repo_len {
        actions.push(TvRepoAction::SwitchRepo(i));
        actions.push(TvRepoAction::EditRepo(i));
        actions.push(TvRepoAction::RefreshRepo(i));
        actions.push(TvRepoAction::DeleteRepo(i));
    }
    actions
}

/// Builds the exact ordered action list rendered in `tv/push_modal.rs` (HIG-52, HIG-61, R2-HIG-16).
/// - While starting or errored, `RetryStart` stays anchored in slot 0 (disabled while starting)
///   and `StopAndClose` is always available so slot 0 NEVER morphs into `LoadDemo`.
/// - When ready, safe non-destructive `KeepBgAndClose` and `StopAndClose` occupy the leading slots.
pub fn tv_push_actions(store: AppStore) -> Vec<TvPushAction> {
    let has_url = store.tv_lan_push_url.with_untracked(Option::is_some);
    if has_url {
        vec![
            TvPushAction::KeepBgAndClose,
            TvPushAction::StopAndClose,
            TvPushAction::ManualInput,
            TvPushAction::LoadDemo,
        ]
    } else {
        vec![
            TvPushAction::RetryStart,
            TvPushAction::ManualInput,
            TvPushAction::LoadDemo,
            TvPushAction::StopAndClose,
        ]
    }
}

/// Builds the exact ordered action list rendered in TV VOD Player OSD (HIG-74).
pub fn tv_player_osd_actions(store: AppStore) -> Vec<TvPlayerOsdAction> {
    let mut actions = vec![
        TvPlayerOsdAction::TogglePlay,
        TvPlayerOsdAction::PrevEp,
        TvPlayerOsdAction::NextEp,
        TvPlayerOsdAction::SwitchSource,
        TvPlayerOsdAction::Rate,
        TvPlayerOsdAction::Subtitle,
    ];
    let has_danmaku = !store.player_danmaku_sources.with_untracked(Vec::is_empty)
        || !store.player_danmaku_comments.with_untracked(Vec::is_empty);
    if has_danmaku {
        actions.push(TvPlayerOsdAction::Danmaku);
    }
    actions.push(TvPlayerOsdAction::Exit);
    actions
}

/// Builds the exact ordered Settings list rows rendered in `tv/settings.rs` (HIG-03, HIG-69).
pub fn tv_settings_actions(store: AppStore) -> Vec<TvSettingsAction> {
    let mut rows = Vec::with_capacity(9);
    if store.is_previewing_layout() {
        rows.push(TvSettingsAction::ExitLayoutPreview);
    }
    rows.extend_from_slice(&[
        TvSettingsAction::PushModal,
        TvSettingsAction::RepoModal,
        TvSettingsAction::LoadDemo,
        TvSettingsAction::CheckUpdate,
        TvSettingsAction::UpdateRoute,
        TvSettingsAction::LiveAutoPlay,
        TvSettingsAction::ExportLogs,
        TvSettingsAction::BackHome,
    ]);
    rows
}

/// Returns the exact count of focusable slots in the Home History row (capped at 10 + "全部历史", HIG-11).
pub fn tv_home_history_slot_count(store: AppStore) -> usize {
    let total = store.history_items.with_untracked(Vec::len);
    if total == 0 {
        0
    } else if total > HOME_HISTORY_MAX {
        HOME_HISTORY_MAX + 1
    } else {
        total
    }
}

/// Returns whether the current Library screen shows a trailing focusable "加载更多" card (HIG-31).
pub fn tv_library_has_load_more(store: AppStore, route: &Route) -> bool {
    match route {
        Route::Favorites => store.favorites_has_more.get_untracked(),
        Route::History => store.history_has_more.get_untracked(),
        _ => false,
    }
}

/// Returns ordered stable header actions for History / Favorites (R2-HIG-15, R8-HIG-06).
pub fn tv_library_header_actions(store: AppStore, route: &Route) -> Vec<TvLibraryHeaderAction> {
    let has_unsaved = *route == Route::History
        && !store
            .pending_unsaved_histories
            .with_untracked(Vec::is_empty);
    let has_error = match route {
        Route::Favorites => store.favorites_load_error.with_untracked(Option::is_some),
        Route::History => store.history_load_error.with_untracked(Option::is_some),
        _ => false,
    };
    let has_clear = *route == Route::History && !store.history_items.with_untracked(Vec::is_empty);
    let mut out = vec![TvLibraryHeaderAction::Back];
    if has_unsaved {
        out.push(TvLibraryHeaderAction::RetrySaveUnsaved);
    }
    if has_error {
        out.push(TvLibraryHeaderAction::Retry);
    }
    if has_clear {
        out.push(TvLibraryHeaderAction::ClearHistory);
    }
    out
}

/// Returns header button count for History / Favorites (Back + optional Retry + optional Clear).
pub fn tv_library_header_count(store: AppStore, route: &Route) -> usize {
    tv_library_header_actions(store, route).len()
}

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
    SearchEmptyActions,
    SearchResults,

    // Detail (Route::Detail)
    DetailError,
    DetailPreview,
    DetailActions,
    DetailSources,
    DetailRanges,
    DetailEpisodes,

    // Fullscreen VOD Player (Route::Player)
    PlayerStage,
    PlayerOsd,
    PlayerError,

    // Fullscreen Live TV (Route::Live)
    LiveStage,
    LiveGroups,
    LiveChannels,
    LiveEpg,

    // Sub-pages
    LibraryHeader,
    LibraryGrid,
    SettingsHeader,
    SettingsList,

    // Focus-trapped Modals (ordered bottom -> top)
    SitePicker,
    PushModal,
    RepoModal,
    MenuOverlay,
    UpdateModal,
    JarQrModal,
    ConfirmDialog,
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
            Self::SearchEmptyActions => "search_empty",
            Self::SearchResults => "search_results",
            Self::DetailError => "detail_error",
            Self::DetailPreview => "detail_preview",
            Self::DetailActions => "detail_actions",
            Self::DetailSources => "detail_sources",
            Self::DetailRanges => "detail_ranges",
            Self::DetailEpisodes => "detail_episodes",
            Self::PlayerStage => "player_stage",
            Self::PlayerOsd => "player_osd",
            Self::PlayerError => "player_error",
            Self::LiveStage => "live_stage",
            Self::LiveGroups => "live_groups",
            Self::LiveChannels => "live_channels",
            Self::LiveEpg => "live_epg",
            Self::LibraryHeader => "library_header",
            Self::LibraryGrid => "library_grid",
            Self::SettingsHeader => "settings_header",
            Self::SettingsList => "settings_list",
            Self::SitePicker => "site_picker",
            Self::PushModal => "push_modal",
            Self::RepoModal => "repo_modal",
            Self::MenuOverlay => "menu_overlay",
            Self::UpdateModal => "update_modal",
            Self::JarQrModal => "jar_qr_modal",
            Self::ConfirmDialog => "confirm_dialog",
        }
    }

    pub fn is_modal(self) -> bool {
        matches!(
            self,
            Self::SitePicker
                | Self::PushModal
                | Self::RepoModal
                | Self::MenuOverlay
                | Self::UpdateModal
                | Self::JarQrModal
                | Self::ConfirmDialog
        )
    }

    pub fn belongs_to_route(self, route: &Route) -> bool {
        match route {
            Route::Discover => matches!(
                self,
                Self::HomeSiteBar
                    | Self::HomeFuncTiles
                    | Self::HomeEmptyActions
                    | Self::HomeHistory
                    | Self::HomeCategories
                    | Self::HomeGrid
            ),
            Route::Search => matches!(
                self,
                Self::SearchKeyboard
                    | Self::SearchHistory
                    | Self::SearchEmptyActions
                    | Self::SearchResults
            ),
            Route::Detail { .. } => matches!(
                self,
                Self::DetailError
                    | Self::DetailPreview
                    | Self::DetailActions
                    | Self::DetailSources
                    | Self::DetailRanges
                    | Self::DetailEpisodes
            ),
            Route::Player => matches!(
                self,
                Self::PlayerStage | Self::PlayerOsd | Self::PlayerError
            ),
            Route::Live => matches!(
                self,
                Self::LiveStage | Self::LiveGroups | Self::LiveChannels | Self::LiveEpg
            ),
            Route::History | Route::Favorites => {
                matches!(self, Self::LibraryHeader | Self::LibraryGrid)
            }
            Route::Settings => matches!(self, Self::SettingsHeader | Self::SettingsList),
        }
    }
}

fn route_memory_key(route: &Route) -> String {
    match route {
        Route::Discover => "discover".to_string(),
        Route::Search => "search".to_string(),
        Route::Detail { site_key, vod_id } => format!("detail:{site_key}:{vod_id}"),
        Route::Player => "player".to_string(),
        Route::Live => "live".to_string(),
        Route::History => "history".to_string(),
        Route::Favorites => "favorites".to_string(),
        Route::Settings => "settings".to_string(),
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

type RouteMemoryEntry = (String, TvZone, usize, Option<String>);

/// Reactive D-Pad focus controller with per-route focus memory and stacked modal restoration.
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
    pub search_empty_idx: Signal<usize>,
    pub search_res_idx: Signal<usize>,

    pub detail_err_idx: Signal<usize>,
    pub detail_action_idx: Signal<usize>,
    pub detail_src_idx: Signal<usize>,
    pub detail_range_idx: Signal<usize>,
    pub detail_ep_idx: Signal<usize>,

    pub player_osd_idx: Signal<usize>,
    /// R3-HIG-08: Stable action identity for TV VOD Player OSD so disappearing `Danmaku`
    /// never slides D-Pad focus onto `Exit`.
    pub player_osd_action: Signal<TvPlayerOsdAction>,
    pub player_err_idx: Signal<usize>,

    pub live_group_idx: Signal<usize>,
    pub live_ch_idx: Signal<usize>,
    pub live_epg_idx: Signal<usize>,

    pub library_header_idx: Signal<usize>,
    pub library_header_action: Signal<TvLibraryHeaderAction>,
    pub library_idx: Signal<usize>,
    pub settings_idx: Signal<usize>,

    pub site_picker_idx: Signal<usize>,
    pub push_modal_idx: Signal<usize>,
    pub push_modal_action: Signal<TvPushAction>,
    pub repo_modal_idx: Signal<usize>,
    /// Tracks whether a text input inside TV RepoModal is actively focused for text entry (HIG-06).
    pub repo_editing_input: Signal<Option<u8>>,
    pub menu_idx: Signal<usize>,
    pub update_modal_idx: Signal<usize>,
    pub jar_qr_idx: Signal<usize>,
    pub confirm_idx: Signal<usize>,

    /// References to the real `<input>` elements in `tv/repo_modal.rs` so OK focuses them (HIG-06).
    pub repo_name_input_ref: Signal<Option<ElementRef>>,
    pub repo_url_input_ref: Signal<Option<ElementRef>>,

    /// Stacked modal restoration (HIG-13).
    focus_stack: Signal<Vec<TvZone>>,
    /// Per-route focus memory `(route_key, zone, index, stable_media_id)` for Back restoration (HIG-14).
    route_memory: Signal<Vec<RouteMemoryEntry>>,
    /// HIG-14: Live focused media identity `(zone, "site::vod")` for same-route refresh preservation.
    focused_media_id: Signal<Option<(TvZone, String)>>,
    last_route_key: Signal<String>,
}

impl TvFocus {
    pub fn new(store: AppStore) -> Self {
        let initial_route = store.route.get_untracked();
        let initial_zone = default_zone_for_route_with_store(store, &initial_route);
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
            search_empty_idx: signal(0),
            search_res_idx: signal(0),
            detail_err_idx: signal(0),
            detail_action_idx: signal(0),
            detail_src_idx: signal(0),
            detail_range_idx: signal(0),
            detail_ep_idx: signal(0),
            player_osd_idx: signal(0),
            player_osd_action: signal(TvPlayerOsdAction::TogglePlay),
            player_err_idx: signal(0),
            live_group_idx: signal(0),
            live_ch_idx: signal(0),
            live_epg_idx: signal(0),
            library_header_idx: signal(0),
            library_header_action: signal(TvLibraryHeaderAction::Back),
            library_idx: signal(0),
            settings_idx: signal(0),
            site_picker_idx: signal(0),
            push_modal_idx: signal(0),
            push_modal_action: signal(TvPushAction::StopAndClose),
            repo_modal_idx: signal(0),
            repo_editing_input: signal(None),
            menu_idx: signal(0),
            update_modal_idx: signal(3),
            jar_qr_idx: signal(0),
            confirm_idx: signal(0), // Always default to Cancel (HIG-01, HIG-02)
            repo_name_input_ref: signal(None),
            repo_url_input_ref: signal(None),
            focus_stack: signal(Vec::new()),
            route_memory: signal(Vec::new()),
            focused_media_id: signal(None),
            last_route_key: signal(route_memory_key(&initial_route)),
        }
    }

    /// Returns whether any blocking modal / confirmation / QR overlay is open (HIG-13).
    pub fn has_blocking_modal(&self, store: AppStore) -> bool {
        self.topmost_open_modal(store).is_some()
    }

    /// R2-HIG-10: Unified blocking check for Live TV 0-9 digit zap covering every modal AND the Live drawer.
    pub fn is_live_digit_blocked(&self, store: AppStore) -> bool {
        self.has_blocking_modal(store) || store.has_blocking_tv_modal()
    }

    /// Returns the topmost open modal zone according to visual z-index order.
    pub fn topmost_open_modal(&self, store: AppStore) -> Option<TvZone> {
        if store.confirm_clear_history_open.get_untracked()
            || store.confirm_delete_repo.with_untracked(Option::is_some)
        {
            return Some(TvZone::ConfirmDialog);
        }
        if store.pending_jar_qr.with_untracked(Option::is_some) {
            return Some(TvZone::JarQrModal);
        }
        if store.update_modal_open.get_untracked() {
            return Some(TvZone::UpdateModal);
        }
        if store.tv_menu_open.get_untracked() {
            return Some(TvZone::MenuOverlay);
        }
        if store.repo_modal_open.get_untracked() {
            return Some(TvZone::RepoModal);
        }
        if store.tv_push_modal_open.get_untracked() {
            return Some(TvZone::PushModal);
        }
        if store.tv_site_picker_open.get_untracked() {
            return Some(TvZone::SitePicker);
        }
        None
    }

    /// Returns whether `(zone, idx)` is the exact active D-Pad focus target.
    pub fn is(&self, target_zone: TvZone, idx: usize) -> bool {
        if self.zone.get() != target_zone {
            return false;
        }
        self.index_for(target_zone) == idx
    }

    /// Stable action-identity focus check for Library header buttons (R2-HIG-15).
    pub fn is_library_header_action(&self, action: TvLibraryHeaderAction) -> bool {
        self.zone.get() == TvZone::LibraryHeader && self.library_header_action.get() == action
    }

    /// Stable action-identity focus check for TV Push modal buttons (R2-HIG-16).
    pub fn is_push_modal_action(&self, action: TvPushAction) -> bool {
        self.zone.get() == TvZone::PushModal && self.push_modal_action.get() == action
    }

    /// R3-HIG-08: Stable action-identity focus check for TV VOD Player OSD buttons.
    pub fn is_player_osd_action(&self, action: TvPlayerOsdAction) -> bool {
        self.zone.get() == TvZone::PlayerOsd && self.player_osd_action.get() == action
    }

    /// Returns whether `target_zone` is currently focused (for single-item zones).
    pub fn is_zone(&self, target_zone: TvZone) -> bool {
        self.zone.get() == target_zone
    }

    fn index_for(&self, z: TvZone) -> usize {
        match z {
            TvZone::HomeSiteBar
            | TvZone::DetailPreview
            | TvZone::PlayerStage
            | TvZone::LiveStage
            | TvZone::SettingsHeader => 0,
            TvZone::HomeFuncTiles => self.tile_idx.get(),
            TvZone::HomeEmptyActions => self.empty_idx.get(),
            TvZone::HomeHistory => self.history_idx.get(),
            TvZone::HomeCategories => self.cat_idx.get(),
            TvZone::HomeGrid => self.grid_idx.get(),
            TvZone::SearchKeyboard => self.kb_idx.get(),
            TvZone::SearchHistory => self.search_hist_idx.get(),
            TvZone::SearchEmptyActions => self.search_empty_idx.get(),
            TvZone::SearchResults => self.search_res_idx.get(),
            TvZone::DetailError => self.detail_err_idx.get(),
            TvZone::DetailActions => self.detail_action_idx.get(),
            TvZone::DetailSources => self.detail_src_idx.get(),
            TvZone::DetailRanges => self.detail_range_idx.get(),
            TvZone::DetailEpisodes => self.detail_ep_idx.get(),
            TvZone::PlayerOsd => self.player_osd_idx.get(),
            TvZone::PlayerError => self.player_err_idx.get(),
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
            TvZone::JarQrModal => self.jar_qr_idx.get(),
            TvZone::ConfirmDialog => self.confirm_idx.get(),
        }
    }

    fn index_for_untracked(&self, z: TvZone) -> usize {
        match z {
            TvZone::HomeSiteBar
            | TvZone::DetailPreview
            | TvZone::PlayerStage
            | TvZone::LiveStage
            | TvZone::SettingsHeader => 0,
            TvZone::HomeFuncTiles => self.tile_idx.get_untracked(),
            TvZone::HomeEmptyActions => self.empty_idx.get_untracked(),
            TvZone::HomeHistory => self.history_idx.get_untracked(),
            TvZone::HomeCategories => self.cat_idx.get_untracked(),
            TvZone::HomeGrid => self.grid_idx.get_untracked(),
            TvZone::SearchKeyboard => self.kb_idx.get_untracked(),
            TvZone::SearchHistory => self.search_hist_idx.get_untracked(),
            TvZone::SearchEmptyActions => self.search_empty_idx.get_untracked(),
            TvZone::SearchResults => self.search_res_idx.get_untracked(),
            TvZone::DetailError => self.detail_err_idx.get_untracked(),
            TvZone::DetailActions => self.detail_action_idx.get_untracked(),
            TvZone::DetailSources => self.detail_src_idx.get_untracked(),
            TvZone::DetailRanges => self.detail_range_idx.get_untracked(),
            TvZone::DetailEpisodes => self.detail_ep_idx.get_untracked(),
            TvZone::PlayerOsd => self.player_osd_idx.get_untracked(),
            TvZone::PlayerError => self.player_err_idx.get_untracked(),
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
            TvZone::JarQrModal => self.jar_qr_idx.get_untracked(),
            TvZone::ConfirmDialog => self.confirm_idx.get_untracked(),
        }
    }

    fn set_index_for(&self, z: TvZone, idx: usize) {
        match z {
            TvZone::HomeFuncTiles => self.tile_idx.set(idx),
            TvZone::HomeEmptyActions => self.empty_idx.set(idx),
            TvZone::HomeHistory => self.history_idx.set(idx),
            TvZone::HomeCategories => self.cat_idx.set(idx),
            TvZone::HomeGrid => self.grid_idx.set(idx),
            TvZone::SearchKeyboard => self.kb_idx.set(idx),
            TvZone::SearchHistory => self.search_hist_idx.set(idx),
            TvZone::SearchEmptyActions => self.search_empty_idx.set(idx),
            TvZone::SearchResults => self.search_res_idx.set(idx),
            TvZone::DetailError => self.detail_err_idx.set(idx),
            TvZone::DetailActions => self.detail_action_idx.set(idx),
            TvZone::DetailSources => self.detail_src_idx.set(idx),
            TvZone::DetailRanges => self.detail_range_idx.set(idx),
            TvZone::DetailEpisodes => self.detail_ep_idx.set(idx),
            TvZone::PlayerOsd => self.player_osd_idx.set(idx),
            TvZone::PlayerError => self.player_err_idx.set(idx),
            TvZone::LiveGroups => self.live_group_idx.set(idx),
            TvZone::LiveChannels => self.live_ch_idx.set(idx),
            TvZone::LiveEpg => self.live_epg_idx.set(idx),
            TvZone::LibraryHeader => self.library_header_idx.set(idx),
            TvZone::LibraryGrid => self.library_idx.set(idx),
            TvZone::SettingsList => self.settings_idx.set(idx),
            TvZone::SitePicker => self.site_picker_idx.set(idx),
            TvZone::PushModal => self.push_modal_idx.set(idx),
            TvZone::RepoModal => self.repo_modal_idx.set(idx),
            TvZone::MenuOverlay => self.menu_idx.set(idx),
            TvZone::UpdateModal => self.update_modal_idx.set(idx),
            TvZone::JarQrModal => self.jar_qr_idx.set(idx),
            TvZone::ConfirmDialog => self.confirm_idx.set(idx),
            _ => {}
        }
    }

    pub fn set_zone(&self, store: AppStore, next: TvZone) {
        self.zone.set(next);
        let idx = self.index_for_untracked(next);
        store.tv_focused_zone.set(next.as_str().to_string());
        store.tv_row_focus_index.set(idx);
        let route = store.route.get_untracked();
        self.record_focused_media_id(store, &route, next, idx);
    }

    /// HIG-14: Tracks the focused item's stable `(site_key, vod_id)` whenever focus moves onto a
    /// media card so background refreshes/prepends keep focus anchored on the exact same show.
    fn record_focused_media_id(&self, store: AppStore, route: &Route, z: TvZone, idx: usize) {
        if matches!(
            z,
            TvZone::HomeHistory | TvZone::HomeGrid | TvZone::SearchResults | TvZone::LibraryGrid
        ) {
            let id = self.media_id_at_zone(store, route, z, idx);
            self.focused_media_id.set(id.map(|s| (z, s)));
        } else if !z.is_modal() {
            self.focused_media_id.set(None);
        }
    }

    fn media_id_at_zone(
        &self,
        store: AppStore,
        route: &Route,
        z: TvZone,
        idx: usize,
    ) -> Option<String> {
        match z {
            TvZone::HomeHistory if idx < HOME_HISTORY_MAX => store
                .history_items
                .with_untracked(|l| l.get(idx).map(|h| format!("{}::{}", h.site_key, h.vod_id))),
            TvZone::HomeGrid => store
                .poster_items
                .with_untracked(|l| l.get(idx).map(|v| format!("{}::{}", v.site_key, v.vod_id))),
            TvZone::SearchResults => store
                .search_results
                .with_untracked(|l| l.get(idx).map(|v| format!("{}::{}", v.site_key, v.vod_id))),
            TvZone::LibraryGrid => match route {
                Route::Favorites => store.favorite_items.with_untracked(|l| {
                    l.get(idx).map(|v| format!("{}::{}", v.site_key, v.vod_id))
                }),
                _ => store.history_items.with_untracked(|l| {
                    l.get(idx).map(|v| format!("{}::{}", v.site_key, v.vod_id))
                }),
            },
            _ => None,
        }
    }

    fn resolve_index_by_media_id(
        &self,
        store: AppStore,
        route: &Route,
        z: TvZone,
        saved_id: Option<&str>,
        fallback_idx: usize,
    ) -> usize {
        if let Some(target_id) = saved_id {
            let found = match z {
                TvZone::HomeHistory => store.history_items.with_untracked(|l| {
                    l.iter()
                        .take(HOME_HISTORY_MAX)
                        .position(|h| format!("{}::{}", h.site_key, h.vod_id) == target_id)
                }),
                TvZone::HomeGrid => store.poster_items.with_untracked(|l| {
                    l.iter()
                        .position(|v| format!("{}::{}", v.site_key, v.vod_id) == target_id)
                }),
                TvZone::SearchResults => store.search_results.with_untracked(|l| {
                    l.iter()
                        .position(|v| format!("{}::{}", v.site_key, v.vod_id) == target_id)
                }),
                TvZone::LibraryGrid => match route {
                    Route::Favorites => store.favorite_items.with_untracked(|l| {
                        l.iter()
                            .position(|v| format!("{}::{}", v.site_key, v.vod_id) == target_id)
                    }),
                    _ => store.history_items.with_untracked(|l| {
                        l.iter()
                            .position(|v| format!("{}::{}", v.site_key, v.vod_id) == target_id)
                    }),
                },
                _ => None,
            };
            if let Some(pos) = found {
                return pos;
            }
        }
        self.clamp_index_for_zone(store, route, z, fallback_idx)
    }

    fn save_current_route_focus(&self, store: AppStore, route_key: &str) {
        let cur = self.zone.get_untracked();
        if cur.is_modal() {
            return;
        }
        let idx = self.index_for_untracked(cur);
        let prev_route = match route_key {
            "favorites" => Route::Favorites,
            "history" => Route::History,
            "search" => Route::Search,
            _ => Route::Discover,
        };
        let media_id = self
            .focused_media_id
            .with_untracked(|m| {
                m.as_ref()
                    .filter(|(z, _)| *z == cur)
                    .map(|(_, id)| id.clone())
            })
            .or_else(|| self.media_id_at_zone(store, &prev_route, cur, idx));
        self.route_memory.update(|mem| {
            if let Some(entry) = mem.iter_mut().find(|(k, _, _, _)| k == route_key) {
                entry.1 = cur;
                entry.2 = idx;
                entry.3 = media_id;
            } else {
                mem.push((route_key.to_string(), cur, idx, media_id));
                if mem.len() > 24 {
                    mem.remove(0);
                }
            }
        });
    }

    fn restore_route_focus_or_default(&self, store: AppStore, route: &Route) {
        let key = route_memory_key(route);
        let saved = self.route_memory.with_untracked(|mem| {
            mem.iter()
                .find(|(k, _, _, _)| k == &key)
                .map(|(_, z, i, id)| (*z, *i, id.clone()))
        });

        let target_zone = if let Some((z, idx, saved_id)) = saved
            && z.belongs_to_route(route)
            && self.is_zone_viable(store, route, z)
        {
            let resolved =
                self.resolve_index_by_media_id(store, route, z, saved_id.as_deref(), idx);
            self.set_index_for(z, resolved);
            if z == TvZone::LibraryHeader {
                let acts = tv_library_header_actions(store, route);
                self.library_header_action.set(
                    acts.get(resolved)
                        .copied()
                        .unwrap_or(TvLibraryHeaderAction::Back),
                );
            }
            z
        } else {
            let def = default_zone_for_route_with_store(store, route);
            if def == TvZone::LibraryHeader {
                self.library_header_idx.set(0);
                self.library_header_action.set(TvLibraryHeaderAction::Back);
            }
            def
        };

        if matches!(route, Route::Player) {
            store.tv_player_osd_visible.set(false);
            self.player_osd_idx.set(0);
            self.player_osd_action.set(TvPlayerOsdAction::TogglePlay);
        } else if matches!(route, Route::Live) {
            store.clear_tv_digit_buffer();
            store.tv_live_drawer_open.set(false);
            store.flash_tv_live_info();
        }
        self.set_zone(store, target_zone);
    }

    fn is_zone_viable(&self, store: AppStore, route: &Route, z: TvZone) -> bool {
        match z {
            TvZone::HomeHistory => tv_home_history_slot_count(store) > 0,
            TvZone::HomeCategories => !store.categories.with_untracked(Vec::is_empty),
            TvZone::HomeGrid => !store.poster_items.with_untracked(Vec::is_empty),
            TvZone::HomeEmptyActions => {
                store.active_repo.with_untracked(Option::is_none)
                    && store.poster_items.with_untracked(Vec::is_empty)
            }
            TvZone::SearchHistory => !store.tv_search_history.with_untracked(Vec::is_empty),
            TvZone::SearchResults => !store.search_results.with_untracked(Vec::is_empty),
            TvZone::SearchEmptyActions => {
                store.search_results.with_untracked(Vec::is_empty)
                    && !store.searching.get_untracked()
                    && store
                        .last_submitted_search_query
                        .with_untracked(Option::is_some)
            }
            TvZone::DetailError => store.current_detail.with_untracked(Option::is_none),
            TvZone::DetailPreview
            | TvZone::DetailActions
            | TvZone::DetailSources
            | TvZone::DetailRanges
            | TvZone::DetailEpisodes => store.current_detail.with_untracked(Option::is_some),
            TvZone::PlayerError => store.player_error_message.with_untracked(Option::is_some),
            TvZone::PlayerOsd => store.tv_player_osd_visible.get_untracked(),
            TvZone::LiveGroups | TvZone::LiveChannels | TvZone::LiveEpg => {
                store.tv_live_drawer_open.get_untracked()
            }
            TvZone::LibraryGrid => library_slot_count(store, route) > 0,
            _ => true,
        }
    }

    fn clamp_index_for_zone(&self, store: AppStore, route: &Route, z: TvZone, idx: usize) -> usize {
        let len = match z {
            TvZone::HomeFuncTiles => 7,
            TvZone::HomeEmptyActions => 2,
            TvZone::HomeHistory => tv_home_history_slot_count(store),
            TvZone::HomeCategories => store.categories.with_untracked(Vec::len) + 1,
            TvZone::HomeGrid => store.poster_items.with_untracked(Vec::len),
            TvZone::SearchKeyboard => SEARCH_KB_KEYS,
            TvZone::SearchHistory => store.tv_search_history.with_untracked(Vec::len),
            TvZone::SearchEmptyActions => 2,
            TvZone::SearchResults => store.search_results.with_untracked(Vec::len),
            TvZone::DetailError => 2,
            TvZone::DetailActions => 4,
            TvZone::DetailSources => store
                .current_detail
                .with_untracked(|d| d.as_ref().map(|x| x.play_sources.len()).unwrap_or(0)),
            TvZone::DetailRanges => episode_range_count(active_detail_episode_count(store)),
            TvZone::DetailEpisodes => visible_detail_episodes_untracked(store).len(),
            TvZone::PlayerOsd => tv_player_osd_actions(store).len(),
            TvZone::PlayerError => 2,
            TvZone::LiveGroups => store.live_groups.with_untracked(Vec::len),
            TvZone::LiveChannels => active_live_channels(store).len(),
            TvZone::LiveEpg => {
                store
                    .active_live_channel
                    .with_untracked(|c| c.as_ref().map(|ch| ch.urls.len()).unwrap_or(0))
                    + 1
            }
            TvZone::LibraryHeader => tv_library_header_count(store, route),
            TvZone::LibraryGrid => library_slot_count(store, route),
            TvZone::SettingsList => tv_settings_actions(store).len(),
            TvZone::SitePicker => store.sites.with_untracked(Vec::len) + 1,
            TvZone::PushModal => tv_push_actions(store).len(),
            TvZone::RepoModal => tv_repo_actions(store).len(),
            TvZone::MenuOverlay => menu_item_count(store),
            TvZone::UpdateModal => 6,
            TvZone::JarQrModal => 2,
            TvZone::ConfirmDialog => 2,
            _ => 1,
        };
        if len == 0 { 0 } else { idx.min(len - 1) }
    }

    pub fn sync_route_focus(&self, store: AppStore, route: &Route) {
        let prev_key = self.last_route_key.get_untracked();
        let next_key = route_memory_key(route);
        if prev_key != next_key {
            self.save_current_route_focus(store, &prev_key);
            self.last_route_key.set(next_key);
        }
        if matches!(route, Route::Detail { .. }) {
            self.detail_src_idx.set(0);
            self.detail_range_idx.set(0);
            self.detail_ep_idx.set(0);
            self.detail_action_idx.set(0);
            self.detail_err_idx.set(0);
        } else if matches!(route, Route::Player) {
            store.tv_player_osd_visible.set(false);
            self.player_osd_idx.set(0);
            self.player_osd_action.set(TvPlayerOsdAction::TogglePlay);
            self.player_err_idx.set(0);
        } else if matches!(route, Route::Live) {
            store.clear_tv_digit_buffer();
            store.tv_live_drawer_open.set(false);
            store.flash_tv_live_info();
        } else if matches!(route, Route::History | Route::Favorites) {
            self.library_idx.set(0);
            self.library_header_idx.set(0);
            self.library_header_action.set(TvLibraryHeaderAction::Back);
        }
        let target = default_zone_for_route_with_store(store, route);
        self.set_zone(store, target);
    }

    /// Reactive focus reconciliation called whenever route, modals, Detail/Player errors, or
    /// `tv_focus_generation` changes (HIG-04, HIG-05, HIG-09, HIG-10, HIG-14).
    pub fn reconcile(&self, store: AppStore) {
        let route = store.route.get_untracked();
        let prev_key = self.last_route_key.get_untracked();
        let next_key = route_memory_key(&route);
        let route_changed = prev_key != next_key;
        if route_changed {
            self.save_current_route_focus(store, &prev_key);
            self.last_route_key.set(next_key);
        }

        // 1. Topmost open modal always owns focus (and ConfirmDialog always defaults to Cancel!).
        if let Some(modal_zone) = self.topmost_open_modal(store) {
            // R2-HIG-10: Any blocking modal cancels pending Live TV digit-zap timers immediately.
            if !store.tv_digit_buffer.with_untracked(String::is_empty) {
                store.clear_tv_digit_buffer();
            }
            let cur = self.zone.get_untracked();
            if cur != modal_zone {
                if !cur.is_modal() || cur != modal_zone {
                    self.push_focus_stack(cur);
                }
                if modal_zone == TvZone::ConfirmDialog {
                    self.confirm_idx.set(0);
                } else if modal_zone == TvZone::JarQrModal {
                    self.jar_qr_idx.set(0);
                } else if modal_zone == TvZone::PushModal {
                    let actions = tv_push_actions(store);
                    let safe_act = self.resolve_safe_push_action(store, &actions);
                    let pos = actions.iter().position(|&a| a == safe_act).unwrap_or(0);
                    self.push_modal_action.set(safe_act);
                    self.push_modal_idx.set(pos);
                }
                let clamped = self.clamp_index_for_zone(
                    store,
                    &route,
                    modal_zone,
                    self.index_for_untracked(modal_zone),
                );
                self.set_index_for(modal_zone, clamped);
                self.set_zone(store, modal_zone);
            } else if modal_zone == TvZone::PushModal {
                // R2-HIG-16: Preserve focus by stable action identity across Starting / Error / Ready transitions!
                let actions = tv_push_actions(store);
                let cur_act = self.push_modal_action.get_untracked();
                let next_act = if actions.contains(&cur_act) {
                    cur_act
                } else {
                    self.resolve_safe_push_action(store, &actions)
                };
                let pos = actions.iter().position(|&a| a == next_act).unwrap_or(0);
                self.push_modal_action.set(next_act);
                self.push_modal_idx.set(pos);
                store.tv_row_focus_index.set(pos);
            } else {
                let clamped = self.clamp_index_for_zone(
                    store,
                    &route,
                    modal_zone,
                    self.index_for_untracked(modal_zone),
                );
                self.set_index_for(modal_zone, clamped);
                store.tv_row_focus_index.set(clamped);
            }
            return;
        }

        // 2. No modal is open: clear stale modal focus stack.
        self.focus_stack.set(Vec::new());

        let cur = self.zone.get_untracked();
        // 3. Handle route changes or Detail/Player error transitions cleanly.
        if route_changed {
            if matches!(route, Route::Player) {
                store.tv_player_osd_visible.set(false);
                self.player_osd_idx.set(0);
                self.player_osd_action.set(TvPlayerOsdAction::TogglePlay);
                self.player_err_idx.set(0);
                let target = if store.player_error_message.with_untracked(Option::is_some) {
                    TvZone::PlayerError
                } else {
                    TvZone::PlayerStage
                };
                self.set_zone(store, target);
            } else if matches!(route, Route::Detail { .. }) {
                self.detail_src_idx.set(0);
                self.detail_range_idx.set(0);
                self.detail_ep_idx.set(0);
                self.detail_action_idx.set(0);
                self.detail_err_idx.set(0);
                self.restore_route_focus_or_default(store, &route);
            } else {
                self.restore_route_focus_or_default(store, &route);
            }
            return;
        }

        // 4. Same route, but Detail finished loading or errored, or Player errored, or modal just closed!
        if matches!(route, Route::Detail { .. }) {
            let has_detail = store.current_detail.with_untracked(Option::is_some);
            if !has_detail && cur != TvZone::DetailError {
                self.detail_err_idx.set(0);
                self.set_zone(store, TvZone::DetailError);
                return;
            }
            if has_detail && cur == TvZone::DetailError {
                self.set_zone(store, TvZone::DetailPreview);
                return;
            }
        }
        if matches!(route, Route::Player) {
            let has_err = store.player_error_message.with_untracked(Option::is_some);
            if has_err && cur != TvZone::PlayerError {
                self.player_err_idx.set(0);
                self.set_zone(store, TvZone::PlayerError);
                return;
            }
            if !has_err && cur == TvZone::PlayerError {
                self.set_zone(store, TvZone::PlayerStage);
                return;
            }
        }

        if cur.is_modal()
            || !cur.belongs_to_route(&route)
            || !self.is_zone_viable(store, &route, cur)
        {
            self.restore_route_focus_or_default(store, &route);
            return;
        }

        // R2-HIG-15: Reconcile LibraryHeader by stable action identity so when `Retry` disappears
        // after a successful refresh, focus moves to the first media item (or `Back`), NEVER sliding onto `ClearHistory`!
        if cur == TvZone::LibraryHeader && matches!(route, Route::History | Route::Favorites) {
            let actions = tv_library_header_actions(store, &route);
            let cur_act = self.library_header_action.get_untracked();
            if let Some(pos) = actions.iter().position(|&a| a == cur_act) {
                self.library_header_idx.set(pos);
                store.tv_row_focus_index.set(pos);
            } else if library_slot_count(store, &route) > 0 {
                self.library_header_action.set(TvLibraryHeaderAction::Back);
                self.library_header_idx.set(0);
                self.library_idx.set(0);
                self.set_zone(store, TvZone::LibraryGrid);
            } else {
                self.library_header_action.set(TvLibraryHeaderAction::Back);
                self.library_header_idx.set(0);
                store.tv_row_focus_index.set(0);
            }
            return;
        }

        // R3-HIG-08: Reconcile TV VOD Player OSD by stable action identity so when `Danmaku`
        // disappears on a new stream, focus moves safely to `Subtitle` (or `TogglePlay`), NEVER `Exit`!
        if cur == TvZone::PlayerOsd && matches!(route, Route::Player) {
            let actions = tv_player_osd_actions(store);
            let cur_act = self.player_osd_action.get_untracked();
            let next_act = if actions.contains(&cur_act) {
                cur_act
            } else if actions.contains(&TvPlayerOsdAction::Subtitle) {
                TvPlayerOsdAction::Subtitle
            } else {
                actions
                    .first()
                    .copied()
                    .unwrap_or(TvPlayerOsdAction::TogglePlay)
            };
            let pos = actions.iter().position(|&a| a == next_act).unwrap_or(0);
            self.player_osd_action.set(next_act);
            self.player_osd_idx.set(pos);
            store.tv_row_focus_index.set(pos);
            return;
        }

        // HIG-14: On same-route list updates (e.g. background history/catalog prepend), resolve
        // focus by stable media ID FIRST so focus stays anchored on the exact show and scrolls into view!
        if matches!(
            cur,
            TvZone::HomeHistory | TvZone::HomeGrid | TvZone::SearchResults | TvZone::LibraryGrid
        ) {
            let saved_id = self.focused_media_id.with_untracked(|m| {
                m.as_ref()
                    .filter(|(z, _)| *z == cur)
                    .map(|(_, id)| id.clone())
            });
            let resolved = self.resolve_index_by_media_id(
                store,
                &route,
                cur,
                saved_id.as_deref(),
                self.index_for_untracked(cur),
            );
            self.set_index_for(cur, resolved);
            store.tv_row_focus_index.set(resolved);
            self.record_focused_media_id(store, &route, cur, resolved);
            return;
        }

        let clamped = self.clamp_index_for_zone(store, &route, cur, self.index_for_untracked(cur));
        self.set_index_for(cur, clamped);
        store.tv_row_focus_index.set(clamped);
    }

    // -------------------------------------------------------------------------
    // Focus-trapped Modal Lifecycles (Stacked, HIG-13)
    // -------------------------------------------------------------------------

    fn push_focus_stack(&self, prev: TvZone) {
        self.focus_stack.update(|stack| {
            if stack.last().copied() != Some(prev) {
                stack.push(prev);
            }
        });
    }

    fn restore_after_modal(&self, store: AppStore) {
        // If another modal is still open underneath, focus that modal first (HIG-13).
        if let Some(next_modal) = self.topmost_open_modal(store) {
            self.focus_stack.update(|stack| {
                while let Some(top) = stack.last().copied() {
                    if top == next_modal {
                        stack.pop();
                        break;
                    }
                    if top.is_modal() {
                        stack.pop();
                    } else {
                        break;
                    }
                }
            });
            let route = store.route.get_untracked();
            let clamped = self.clamp_index_for_zone(
                store,
                &route,
                next_modal,
                self.index_for_untracked(next_modal),
            );
            self.set_index_for(next_modal, clamped);
            self.set_zone(store, next_modal);
            return;
        }

        let route = store.route.get_untracked();
        let popped = self.focus_stack.with_untracked(|stack| {
            stack
                .iter()
                .rev()
                .copied()
                .find(|z| !z.is_modal() && z.belongs_to_route(&route))
        });
        self.focus_stack.set(Vec::new());
        if let Some(prev) = popped
            && self.is_zone_viable(store, &route, prev)
        {
            let clamped =
                self.clamp_index_for_zone(store, &route, prev, self.index_for_untracked(prev));
            self.set_index_for(prev, clamped);
            self.set_zone(store, prev);
        } else {
            self.restore_route_focus_or_default(store, &route);
        }
    }

    fn resolve_safe_push_action(&self, store: AppStore, actions: &[TvPushAction]) -> TvPushAction {
        if store.tv_lan_push_error.with_untracked(Option::is_some)
            && actions.contains(&TvPushAction::RetryStart)
        {
            return TvPushAction::RetryStart;
        }
        if actions.contains(&TvPushAction::KeepBgAndClose) {
            return TvPushAction::KeepBgAndClose;
        }
        if actions.contains(&TvPushAction::StopAndClose) {
            return TvPushAction::StopAndClose;
        }
        actions
            .first()
            .copied()
            .unwrap_or(TvPushAction::StopAndClose)
    }

    pub fn open_confirm_clear_history(&self, store: AppStore) {
        store.clear_tv_digit_buffer();
        self.push_focus_stack(self.zone.get_untracked());
        self.confirm_idx.set(0); // Default to Cancel (HIG-01)
        store.confirm_clear_history_open.set(true);
        self.set_zone(store, TvZone::ConfirmDialog);
    }

    pub fn open_confirm_delete_repo(
        &self,
        store: AppStore,
        repo_id: String,
        repo_name: String,
        is_active: bool,
    ) {
        store.clear_tv_digit_buffer();
        self.push_focus_stack(self.zone.get_untracked());
        self.confirm_idx.set(0); // Default to Cancel (HIG-02)
        store
            .confirm_delete_repo
            .set(Some((repo_id, repo_name, is_active)));
        self.set_zone(store, TvZone::ConfirmDialog);
    }

    pub fn close_confirm_dialog(&self, store: AppStore) {
        store.confirm_clear_history_open.set(false);
        store.confirm_delete_repo.set(None);
        self.restore_after_modal(store);
    }

    pub fn close_jar_qr_modal(&self, store: AppStore, retry: bool) {
        // HIG-10 & R2-HIG-05: Always clear `pending_jar_qr` FIRST so modal closes and focus restores cleanly!
        if retry {
            store.dismiss_and_retry_jar_qr();
        } else {
            store.dismiss_jar_qr();
        }
        self.restore_after_modal(store);
    }

    pub fn open_site_picker(&self, store: AppStore) {
        store.clear_tv_digit_buffer();
        self.push_focus_stack(self.zone.get_untracked());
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
        store.clear_tv_digit_buffer();
        // HIG-61 + R4-HIG-10: Always require explicit user opt-in per modal session before persisting in background
        store.set_lan_push_keep_background(false);
        self.push_focus_stack(self.zone.get_untracked());
        store.ensure_lan_push_server();
        let actions = tv_push_actions(store);
        let safe_act = self.resolve_safe_push_action(store, &actions);
        let pos = actions.iter().position(|&a| a == safe_act).unwrap_or(0);
        self.push_modal_action.set(safe_act);
        self.push_modal_idx.set(pos);
        store.tv_push_modal_open.set(true);
        self.set_zone(store, TvZone::PushModal);
    }

    /// Closes TV Push modal and stops the LAN listener unless user explicitly chose background mode (HIG-61).
    pub fn close_push_modal(&self, store: AppStore) {
        store.stop_lan_push_server();
        store.tv_push_modal_open.set(false);
        self.restore_after_modal(store);
    }

    /// Explicitly closes TV Push modal while keeping the already-ready LAN listener running in background (HIG-61 + R4-HIG-10).
    pub fn close_push_modal_keep_background(&self, store: AppStore) {
        store.set_lan_push_keep_background(true);
        store.tv_push_modal_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_repo_modal(&self, store: AppStore) {
        store.clear_tv_digit_buffer();
        self.push_focus_stack(self.zone.get_untracked());
        self.repo_editing_input.set(None);
        self.repo_modal_idx.set(0);
        store.repo_modal_open.set(true);
        self.set_zone(store, TvZone::RepoModal);
    }

    /// HIG-06: Exits active text-input editing inside TV Repo modal, blurring the input and restoring the slot focus.
    pub fn exit_repo_text_edit(&self, store: AppStore) -> bool {
        let Some(slot) = self.repo_editing_input.get_untracked() else {
            return false;
        };
        if slot == 0 {
            if let Some(el) = self.repo_name_input_ref.get_untracked() {
                el.blur();
            }
        } else if let Some(el) = self.repo_url_input_ref.get_untracked() {
            el.blur();
        }
        self.repo_editing_input.set(None);
        self.repo_modal_idx.set(slot as usize);
        self.set_zone(store, TvZone::RepoModal);
        true
    }

    pub fn close_repo_modal(&self, store: AppStore) {
        let _ = self.exit_repo_text_edit(store);
        store.editing_repo_id.set(None);
        store.repo_modal_open.set(false);
        self.restore_after_modal(store);
    }

    /// HIG-13: Closes Repo modal without wiping unsaved edit/draft state (used when Home is pressed).
    pub fn close_repo_modal_preserving_draft(&self, store: AppStore) {
        let _ = self.exit_repo_text_edit(store);
        let has_draft = store.editing_repo_id.with_untracked(Option::is_some)
            || !store
                .repo_input_name
                .with_untracked(|s| s.trim().is_empty())
            || !store.repo_input_url.with_untracked(|s| s.trim().is_empty());
        store.repo_modal_open.set(false);
        if has_draft {
            store.show_toast("已保留未保存的仓库草稿，可随时重新打开继续编辑");
        }
        self.restore_after_modal(store);
    }

    pub fn open_menu(&self, store: AppStore) {
        // HIG-13: Never stack Quick Menu on top of another open modal
        if self.has_blocking_modal(store) {
            return;
        }
        // R2-HIG-10: Cancel pending Live TV digit zap buffer before opening Menu!
        store.clear_tv_digit_buffer();
        self.push_focus_stack(self.zone.get_untracked());
        self.menu_idx.set(0);
        store.tv_menu_open.set(true);
        self.set_zone(store, TvZone::MenuOverlay);
    }

    pub fn close_menu(&self, store: AppStore) {
        store.tv_menu_open.set(false);
        self.restore_after_modal(store);
    }

    pub fn open_update_modal(&self, store: AppStore) {
        store.clear_tv_digit_buffer();
        self.update_modal_idx.set(3);
        let has_download_task = store.update_download_progress.with(Option::is_some);
        let has_error = store.update_error.with(Option::is_some);
        let has_update = !has_error
            && store
                .update_check_result
                .with(|r| r.as_ref().is_some_and(|x| x.has_update));
        if has_download_task || has_update {
            self.push_focus_stack(self.zone.get_untracked());
            store.open_update_modal();
            self.set_zone(store, TvZone::UpdateModal);
        } else if !store.update_checking.get_untracked() {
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
        // 1. Focus-trapped topmost modal always wins
        if let Some(modal) = self.topmost_open_modal(store) {
            match modal {
                TvZone::ConfirmDialog => {
                    let delta = if dx != 0 { dx } else { dy };
                    if delta != 0 {
                        let next = step_clamped(self.confirm_idx.get_untracked(), delta, 2);
                        self.confirm_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                }
                TvZone::JarQrModal => {
                    let delta = if dx != 0 { dx } else { dy };
                    if delta != 0 {
                        let next = step_clamped(self.jar_qr_idx.get_untracked(), delta, 2);
                        self.jar_qr_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                }
                TvZone::UpdateModal => {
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
                }
                TvZone::MenuOverlay => {
                    let total = menu_item_count(store);
                    if dy != 0 && total > 0 {
                        let next = step_clamped(self.menu_idx.get_untracked(), dy, total);
                        self.menu_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                }
                TvZone::RepoModal => {
                    let total = tv_repo_actions(store).len();
                    let delta = if dy != 0 { dy } else { dx };
                    if delta != 0 && total > 0 {
                        let next = step_clamped(self.repo_modal_idx.get_untracked(), delta, total);
                        self.repo_modal_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                }
                TvZone::PushModal => {
                    let actions = tv_push_actions(store);
                    let total = actions.len();
                    let delta = if dx != 0 { dx } else { dy };
                    if delta != 0 && total > 0 {
                        let cur = actions
                            .iter()
                            .position(|&a| a == self.push_modal_action.get_untracked())
                            .unwrap_or_else(|| self.push_modal_idx.get_untracked().min(total - 1));
                        let next = step_clamped(cur, delta, total);
                        self.push_modal_idx.set(next);
                        self.push_modal_action.set(actions[next]);
                        store.tv_row_focus_index.set(next);
                    }
                }
                TvZone::SitePicker => {
                    let total = store.sites.with(Vec::len) + 1;
                    if dy != 0 && total > 0 {
                        let next = step_clamped(self.site_picker_idx.get_untracked(), dy, total);
                        self.site_picker_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    }
                }
                _ => {}
            }
            return;
        }

        let route = store.route.get_untracked();
        let zone = self.zone.get_untracked();

        // 2. Fullscreen VOD Player special routing
        if route == Route::Player {
            if zone == TvZone::PlayerError
                || store.player_error_message.with_untracked(Option::is_some)
            {
                let delta = if dx != 0 { dx } else { dy };
                if delta != 0 {
                    let next = step_clamped(self.player_err_idx.get_untracked(), delta, 2);
                    self.player_err_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
                return;
            }
            if !store.tv_player_osd_visible.get_untracked() {
                if dx < 0 {
                    store.seek_relative(-10_000);
                } else if dx > 0 {
                    store.seek_relative(30_000);
                } else if dy != 0 {
                    let actions = tv_player_osd_actions(store);
                    let cur_act = self.player_osd_action.get_untracked();
                    let safe_act = if actions.contains(&cur_act) {
                        cur_act
                    } else if actions.contains(&TvPlayerOsdAction::Subtitle) {
                        TvPlayerOsdAction::Subtitle
                    } else {
                        TvPlayerOsdAction::TogglePlay
                    };
                    let pos = actions.iter().position(|&a| a == safe_act).unwrap_or(0);
                    self.player_osd_action.set(safe_act);
                    self.player_osd_idx.set(pos);
                    store.flash_tv_player_osd(true);
                    self.set_zone(store, TvZone::PlayerOsd);
                }
            } else if dx != 0 {
                let actions = tv_player_osd_actions(store);
                let count = actions.len();
                if count > 0 {
                    let cur = actions
                        .iter()
                        .position(|&a| a == self.player_osd_action.get_untracked())
                        .unwrap_or_else(|| self.player_osd_idx.get_untracked().min(count - 1));
                    let next = step_clamped(cur, dx, count);
                    self.player_osd_idx.set(next);
                    self.player_osd_action.set(actions[next]);
                    store.tv_row_focus_index.set(next);
                }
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

        // 4. Zone-specific Leanback 2D navigation (using live measured column counts, HIG-12)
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
                let count = tv_home_history_slot_count(store);
                if dx != 0 && count > 0 {
                    let next = step_clamped(self.history_idx.get_untracked(), dx, count);
                    self.history_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::HomeHistory, next);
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
                    if tv_home_history_slot_count(store) > 0 {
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
                let cols = store.tv_grid_cols_discover.get_untracked().max(1);
                let cur = self.grid_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::HomeGrid, next);
                } else if dy < 0 {
                    if cur >= cols {
                        let next = cur - cols;
                        self.grid_idx.set(next);
                        store.tv_row_focus_index.set(next);
                        self.record_focused_media_id(store, &route, TvZone::HomeGrid, next);
                    } else if !store.categories.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::HomeCategories);
                    } else if tv_home_history_slot_count(store) > 0 {
                        self.set_zone(store, TvZone::HomeHistory);
                    } else {
                        self.set_zone(store, TvZone::HomeFuncTiles);
                    }
                } else if dy > 0 {
                    let next = (cur + cols).min(count - 1);
                    self.grid_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::HomeGrid, next);
                }
            }

            // --- 2-PANE REMOTE SEARCH ---
            TvZone::SearchKeyboard => {
                let cur = self.kb_idx.get_untracked().min(SEARCH_KB_KEYS - 1);
                let col = cur % SEARCH_KB_COLS;
                if dx > 0 {
                    if col == SEARCH_KB_COLS - 1 {
                        if !store.search_results.with(Vec::is_empty) {
                            self.set_zone(store, TvZone::SearchResults);
                        } else if !store.tv_search_history.with(Vec::is_empty) {
                            self.set_zone(store, TvZone::SearchHistory);
                        } else if !store.searching.get_untracked()
                            && store
                                .last_submitted_search_query
                                .with_untracked(Option::is_some)
                        {
                            self.search_empty_idx.set(0);
                            self.set_zone(store, TvZone::SearchEmptyActions);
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
                    } else if !store.searching.get_untracked()
                        && store
                            .last_submitted_search_query
                            .with_untracked(Option::is_some)
                    {
                        self.search_empty_idx.set(0);
                        self.set_zone(store, TvZone::SearchEmptyActions);
                    }
                }
            }
            TvZone::SearchEmptyActions => {
                let cur = self.search_empty_idx.get_untracked().min(1);
                if dx < 0 {
                    if cur == 0 {
                        self.set_zone(store, TvZone::SearchKeyboard);
                    } else {
                        self.search_empty_idx.set(0);
                        store.tv_row_focus_index.set(0);
                    }
                } else if dx > 0 {
                    self.search_empty_idx.set(1);
                    store.tv_row_focus_index.set(1);
                } else if dy < 0 && !store.tv_search_history.with(Vec::is_empty) {
                    self.set_zone(store, TvZone::SearchHistory);
                }
            }
            TvZone::SearchResults => {
                let count = store.search_results.with(Vec::len);
                if count == 0 {
                    self.set_zone(store, TvZone::SearchKeyboard);
                    return;
                }
                let cols = store.tv_grid_cols_search.get_untracked().max(1);
                let cur = self.search_res_idx.get_untracked().min(count - 1);
                let col = cur % cols;
                if dx < 0 {
                    if col == 0 {
                        self.set_zone(store, TvZone::SearchKeyboard);
                    } else {
                        let next = cur - 1;
                        self.search_res_idx.set(next);
                        store.tv_row_focus_index.set(next);
                        self.record_focused_media_id(store, &route, TvZone::SearchResults, next);
                    }
                } else if dx > 0 {
                    let next = (cur + 1).min(count - 1);
                    self.search_res_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::SearchResults, next);
                } else if dy < 0 {
                    if cur >= cols {
                        let next = cur - cols;
                        self.search_res_idx.set(next);
                        store.tv_row_focus_index.set(next);
                        self.record_focused_media_id(store, &route, TvZone::SearchResults, next);
                    } else if !store.tv_search_history.with(Vec::is_empty) {
                        self.set_zone(store, TvZone::SearchHistory);
                    }
                } else if dy > 0 {
                    let next = (cur + cols).min(count - 1);
                    self.search_res_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::SearchResults, next);
                }
            }

            // --- DETAIL ---
            TvZone::DetailError => {
                let delta = if dx != 0 { dx } else { dy };
                if delta != 0 {
                    let next = step_clamped(self.detail_err_idx.get_untracked(), delta, 2);
                    self.detail_err_idx.set(next);
                    store.tv_row_focus_index.set(next);
                }
            }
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
                    } else if !visible_detail_episodes_untracked(store).is_empty() {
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
                let count = visible_detail_episodes_untracked(store).len();
                if count == 0 {
                    self.set_zone(store, TvZone::DetailSources);
                    return;
                }
                let cols = store.tv_grid_cols_episodes.get_untracked().max(1);
                let cur = self.detail_ep_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.detail_ep_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dy < 0 {
                    if cur >= cols {
                        let next = cur - cols;
                        self.detail_ep_idx.set(next);
                        store.tv_row_focus_index.set(next);
                    } else if active_detail_episode_count(store) > EPISODE_RANGE_SIZE {
                        self.set_zone(store, TvZone::DetailRanges);
                    } else {
                        self.set_zone(store, TvZone::DetailSources);
                    }
                } else if dy > 0 {
                    let next = (cur + cols).min(count - 1);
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
                let total = line_count + 1;
                if dy != 0 && total > 0 {
                    let next = step_clamped(self.live_epg_idx.get_untracked(), dy, total);
                    self.live_epg_idx.set(next);
                    store.tv_row_focus_index.set(next);
                } else if dx < 0 {
                    self.set_zone(store, TvZone::LiveChannels);
                }
            }

            // --- LIBRARY (History / Favorites, R2-HIG-15 + R9-HIG-08 narrow 2-row visual nav) ---
            TvZone::LibraryHeader => {
                let actions = tv_library_header_actions(store, &route);
                let max_btns = actions.len();
                let is_narrow = store.desktop_window_width.get_untracked().max(1.0) < 720.0;
                let cur = actions
                    .iter()
                    .position(|&a| a == self.library_header_action.get_untracked())
                    .unwrap_or(0);
                if dx != 0 && max_btns > 0 {
                    let next = step_clamped(cur, dx, max_btns);
                    self.library_header_idx.set(next);
                    self.library_header_action.set(actions[next]);
                    store.tv_row_focus_index.set(next);
                } else if dy > 0 {
                    if is_narrow && cur == 0 && max_btns > 1 {
                        self.library_header_idx.set(1);
                        self.library_header_action.set(actions[1]);
                        store.tv_row_focus_index.set(1);
                    } else {
                        let count = library_slot_count(store, &route);
                        if count > 0 {
                            self.set_zone(store, TvZone::LibraryGrid);
                        }
                    }
                } else if dy < 0 && is_narrow && cur > 0 && max_btns > 0 {
                    self.library_header_idx.set(0);
                    self.library_header_action.set(actions[0]);
                    store.tv_row_focus_index.set(0);
                }
            }
            TvZone::LibraryGrid => {
                let count = library_slot_count(store, &route);
                if count == 0 {
                    self.set_zone(store, TvZone::LibraryHeader);
                    return;
                }
                let cols = store.tv_grid_cols_library.get_untracked().max(1);
                let cur = self.library_idx.get_untracked().min(count - 1);
                if dx != 0 {
                    let next = step_clamped(cur, dx, count);
                    self.library_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::LibraryGrid, next);
                } else if dy < 0 {
                    if cur >= cols {
                        let next = cur - cols;
                        self.library_idx.set(next);
                        store.tv_row_focus_index.set(next);
                        self.record_focused_media_id(store, &route, TvZone::LibraryGrid, next);
                    } else {
                        self.set_zone(store, TvZone::LibraryHeader);
                    }
                } else if dy > 0 {
                    let next = (cur + cols).min(count - 1);
                    self.library_idx.set(next);
                    store.tv_row_focus_index.set(next);
                    self.record_focused_media_id(store, &route, TvZone::LibraryGrid, next);
                }
            }

            // --- SETTINGS (distinct Header Back vs List, HIG-69) ---
            TvZone::SettingsHeader => {
                if dy > 0 {
                    self.set_zone(store, TvZone::SettingsList);
                }
            }
            TvZone::SettingsList => {
                let actions = tv_settings_actions(store);
                let total = actions.len();
                if total == 0 {
                    self.set_zone(store, TvZone::SettingsHeader);
                    return;
                }
                let cur = self.settings_idx.get_untracked().min(total - 1);
                let action = actions[cur];
                if action == TvSettingsAction::UpdateRoute && dx != 0 {
                    let cur_route = store.update_prefs.with(|p| p.download_route);
                    let pos = UpdateDownloadRoute::ALL
                        .iter()
                        .position(|&r| r == cur_route)
                        .unwrap_or(0);
                    let next_pos = step_clamped(pos, dx, UpdateDownloadRoute::ALL.len());
                    if next_pos != pos {
                        store.set_update_download_route(UpdateDownloadRoute::ALL[next_pos]);
                    }
                } else if action == TvSettingsAction::LiveAutoPlay && dx != 0 {
                    store.set_live_auto_play(dx > 0);
                } else if dy < 0 && cur == 0 {
                    self.set_zone(store, TvZone::SettingsHeader);
                } else if dy != 0 {
                    let next = step_clamped(cur, dy, total);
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
        } else if tv_home_history_slot_count(store) > 0 {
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
        // 1. Topmost modal always owns OK
        if let Some(modal) = self.topmost_open_modal(store) {
            match modal {
                TvZone::ConfirmDialog => {
                    let idx = self.confirm_idx.get_untracked();
                    if idx == 0 {
                        // Cancel (default focus!)
                        self.close_confirm_dialog(store);
                    } else if store.confirm_clear_history_open.get_untracked() {
                        store.confirm_clear_history_open.set(false);
                        store.clear_history();
                        self.restore_after_modal(store);
                    } else if let Some((repo_id, _, _)) = store.confirm_delete_repo.get_untracked()
                    {
                        store.confirm_delete_repo.set(None);
                        store.delete_saved_repo(repo_id);
                        self.restore_after_modal(store);
                    }
                }
                TvZone::JarQrModal => {
                    let retry = self.jar_qr_idx.get_untracked() == 0;
                    self.close_jar_qr_modal(store, retry);
                }
                TvZone::UpdateModal => {
                    self.activate_update_modal_item(store, self.update_modal_idx.get_untracked());
                }
                TvZone::MenuOverlay => {
                    activate_menu_item(store, *self, self.menu_idx.get_untracked());
                }
                TvZone::RepoModal => {
                    self.activate_repo_modal_item(store, self.repo_modal_idx.get_untracked());
                }
                TvZone::PushModal => {
                    self.activate_push_modal_item(store, self.push_modal_idx.get_untracked());
                }
                TvZone::SitePicker => {
                    let idx = self.site_picker_idx.get_untracked();
                    let sites = store.sites.get_untracked();
                    if let Some(site) = sites.get(idx) {
                        store.select_site(site.key.clone());
                        self.close_site_picker(store);
                    } else {
                        self.close_site_picker(store);
                        self.open_push_modal(store);
                    }
                }
                _ => {}
            }
            return;
        }

        let route = store.route.get_untracked();

        // 2. Fullscreen VOD Player
        if route == Route::Player {
            if self.zone.get_untracked() == TvZone::PlayerError
                || store.player_error_message.with_untracked(Option::is_some)
            {
                if self.player_err_idx.get_untracked() == 0 {
                    // Retry current episode (R10-HIG-12: clamp out-of-bounds index to 0 cleanly)
                    store.player_error_message.set(None);
                    if let Some((flag, resolved_idx, ep)) = resolve_tv_detail_primary_episode(store)
                    {
                        store.play_episode(flag, resolved_idx, ep);
                    } else {
                        store.go_back();
                        let now = store.route.get_untracked();
                        self.restore_route_focus_or_default(store, &now);
                    }
                } else {
                    store.player_error_message.set(None);
                    store.go_back();
                    let now = store.route.get_untracked();
                    self.restore_route_focus_or_default(store, &now);
                }
                return;
            }
            if !store.tv_player_osd_visible.get_untracked() {
                store.toggle_play_pause();
            } else {
                self.activate_player_osd_action(store, self.player_osd_action.get_untracked());
            }
            return;
        }

        // 3. Fullscreen Live TV with drawer hidden: commit pending digit buffer first (HIG-33), else open drawer
        if route == Route::Live && !store.tv_live_drawer_open.get_untracked() {
            if !store.tv_digit_buffer.with_untracked(String::is_empty) {
                let _ = store.commit_tv_digit_buffer();
                return;
            }
            store.clear_tv_digit_buffer();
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
                let total = store.history_items.with_untracked(Vec::len);
                if total > HOME_HISTORY_MAX && idx == HOME_HISTORY_MAX {
                    // Trailing "全部历史" card (HIG-11)
                    store.refresh_library();
                    store.navigate(Route::History);
                    self.sync_route_focus(store, &Route::History);
                } else if idx < HOME_HISTORY_MAX
                    && let Some((sk, vid)) = store
                        .history_items
                        .with(|l| l.get(idx).map(|h| (h.site_key.clone(), h.vod_id.clone())))
                {
                    store.open_detail(sk, vid);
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
            TvZone::SearchEmptyActions => match self.search_empty_idx.get_untracked() {
                0 => {
                    let q = store.search_query.get_untracked();
                    if !q.trim().is_empty() {
                        store.run_aggregate_search(q);
                    }
                }
                _ => {
                    store.clear_search_input();
                    self.set_zone(store, TvZone::SearchKeyboard);
                }
            },
            TvZone::SearchResults => {
                let idx = self.search_res_idx.get_untracked();
                if let Some(vod) = store.search_results.with(|l| l.get(idx).cloned()) {
                    store.open_detail(vod.site_key, vod.vod_id);
                }
            }

            // --- Detail (HIG-05: NEVER move focus to PlayerStage eagerly; route effect handles success!) ---
            TvZone::DetailError => match self.detail_err_idx.get_untracked() {
                0 => {
                    if let Route::Detail { site_key, vod_id } = store.route.get_untracked() {
                        store.open_detail(site_key, vod_id);
                    } else {
                        self.back(store);
                    }
                }
                _ => self.back(store),
            },
            TvZone::DetailPreview => {
                if let Some((flag, actual_idx, ep)) = resolve_tv_detail_primary_episode(store) {
                    store.play_episode(flag, actual_idx, ep);
                }
            }
            TvZone::DetailActions => match self.detail_action_idx.get_untracked() {
                0 => {
                    if let Some((flag, actual_idx, ep)) = resolve_tv_detail_primary_episode(store) {
                        store.play_episode(flag, actual_idx, ep);
                    }
                }
                1 => store.toggle_favorite(),
                2 => {
                    if let Some(title) = store
                        .current_detail
                        .with(|d| d.as_ref().map(|x| x.summary.title.clone()))
                    {
                        store.run_aggregate_search(title);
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
                    store.select_detail_play_flag(flag);
                    self.detail_range_idx.set(0);
                    self.detail_ep_idx.set(0);
                }
            }
            TvZone::DetailRanges => {
                let idx = self.detail_range_idx.get_untracked();
                store.select_detail_episode_range(idx);
                self.detail_ep_idx.set(0);
                self.set_zone(store, TvZone::DetailEpisodes);
            }
            TvZone::DetailEpisodes => {
                let idx = self.detail_ep_idx.get_untracked();
                let visible = visible_detail_episodes_untracked(store);
                if let Some((real_idx, ep)) = visible.get(idx).cloned() {
                    let flag = active_play_flag(store);
                    store.play_episode(flag, real_idx, ep);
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
                    // R2-HIG-10: Clear any pending digit zap buffer whenever confirming a channel from drawer
                    store.clear_tv_digit_buffer();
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

            // --- Library (R2-HIG-15: dispatch strictly by stable action identity) ---
            TvZone::LibraryHeader => {
                let actions = tv_library_header_actions(store, &route);
                let act = self.library_header_action.get_untracked();
                if !actions.contains(&act) {
                    self.reconcile(store);
                    return;
                }
                match act {
                    TvLibraryHeaderAction::Back => store.go_back(),
                    TvLibraryHeaderAction::RetrySaveUnsaved => {
                        store.retry_save_pending_history(None)
                    }
                    TvLibraryHeaderAction::Retry => store.refresh_library(),
                    TvLibraryHeaderAction::ClearHistory => {
                        if route == Route::History {
                            // HIG-01: Never clear directly; open confirmation dialog with Cancel focused!
                            self.open_confirm_clear_history(store);
                        }
                    }
                }
            }
            TvZone::LibraryGrid => {
                let idx = self.library_idx.get_untracked();
                let items_len = library_item_count(store, &route);
                if idx == items_len && tv_library_has_load_more(store, &route) {
                    // HIG-31: Load more page
                    if route == Route::Favorites {
                        store.load_more_favorites();
                    } else {
                        store.load_more_history();
                    }
                    return;
                }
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
                }
            }

            // --- Settings ---
            TvZone::SettingsHeader => {
                store.go_back();
            }
            TvZone::SettingsList => {
                self.activate_settings_item(store, self.settings_idx.get_untracked());
            }

            _ => {}
        }
    }

    pub fn activate_repo_modal_item(&self, store: AppStore, idx: usize) {
        let actions = tv_repo_actions(store);
        let Some(action) = actions.get(idx).cloned() else {
            return;
        };
        self.repo_modal_idx.set(idx);
        match action {
            TvRepoAction::InputName => {
                self.repo_editing_input.set(Some(0));
                if let Some(el) = self.repo_name_input_ref.get_untracked() {
                    el.focus();
                }
            }
            TvRepoAction::InputUrl => {
                self.repo_editing_input.set(Some(1));
                if let Some(el) = self.repo_url_input_ref.get_untracked() {
                    el.focus();
                }
            }
            TvRepoAction::SaveEdit => store.save_repo_edit(),
            TvRepoAction::CancelEdit => store.cancel_edit_repo(),
            TvRepoAction::Import => {
                let url = store.repo_input_url.get_untracked();
                store.import_repo_url(url, None);
            }
            TvRepoAction::LoadDemo => {
                self.close_repo_modal(store);
                store.load_demo_subscription();
            }
            TvRepoAction::Close => self.close_repo_modal(store),
            TvRepoAction::SubRepo(sub_idx) => {
                if let Some(entry) = store
                    .multi_repo_entries
                    .with_untracked(|list| list.get(sub_idx).cloned())
                {
                    store.select_sub_repo(entry);
                }
            }
            TvRepoAction::SwitchRepo(r_idx) => {
                if let Some(rid) = store
                    .repos
                    .with_untracked(|list| list.get(r_idx).map(|r| r.id.clone()))
                {
                    store.switch_saved_repo(rid);
                }
            }
            TvRepoAction::EditRepo(r_idx) => {
                if let Some(repo) = store.repos.with_untracked(|list| list.get(r_idx).cloned()) {
                    store.start_edit_repo(repo);
                    self.repo_modal_idx.set(2); // Jump focus cleanly to "保存修改"
                }
            }
            TvRepoAction::RefreshRepo(r_idx) => {
                if let Some(rid) = store
                    .repos
                    .with_untracked(|list| list.get(r_idx).map(|r| r.id.clone()))
                {
                    store.refresh_saved_repo(rid);
                }
            }
            TvRepoAction::DeleteRepo(r_idx) => {
                if let Some(repo) = store.repos.with_untracked(|list| list.get(r_idx).cloned()) {
                    self.open_confirm_delete_repo(store, repo.id, repo.name, repo.is_active);
                }
            }
        }
    }

    pub fn activate_push_modal_item(&self, store: AppStore, _idx: usize) {
        let action = self.push_modal_action.get_untracked();
        self.activate_push_modal_action(store, action);
    }

    /// Stable action-identity activation for TV Push Modal (R2-HIG-16, HIG-52, HIG-61).
    pub fn activate_push_modal_action(&self, store: AppStore, action: TvPushAction) {
        let actions = tv_push_actions(store);
        let Some(pos) = actions.iter().position(|&a| a == action) else {
            return;
        };
        self.push_modal_action.set(action);
        self.push_modal_idx.set(pos);
        match action {
            TvPushAction::RetryStart => {
                // R2-HIG-16: Prevent duplicate submissions while startup is already in flight
                if store.tv_lan_push_starting.get_untracked() {
                    return;
                }
                store.tv_lan_push_error.set(None);
                store.ensure_lan_push_server();
            }
            TvPushAction::StopAndClose => {
                store.stop_lan_push_server();
                store.show_toast("已停止局域网推送服务");
                store.tv_push_modal_open.set(false);
                self.restore_after_modal(store);
            }
            TvPushAction::KeepBgAndClose => {
                store.show_toast("推送服务保持后台运行，可在设置中停止");
                self.close_push_modal_keep_background(store);
            }
            TvPushAction::LoadDemo => {
                self.close_push_modal(store);
                store.load_demo_subscription();
            }
            TvPushAction::ManualInput => {
                self.close_push_modal(store);
                self.open_repo_modal(store);
            }
        }
    }

    pub fn activate_home_tile(&self, store: AppStore, idx: usize) {
        self.tile_idx.set(idx);
        match idx {
            0 => {
                if store.sites.with(Vec::is_empty) {
                    self.open_push_modal(store);
                } else {
                    self.open_site_picker(store);
                }
            }
            1 => {
                store.navigate(Route::Live);
                store.ensure_live_session_started();
                self.sync_route_focus(store, &Route::Live);
            }
            2 => {
                store.navigate(Route::Search);
                self.sync_route_focus(store, &Route::Search);
            }
            3 => {
                store.refresh_library();
                store.navigate(Route::History);
                self.sync_route_focus(store, &Route::History);
            }
            4 => {
                store.refresh_library();
                store.navigate(Route::Favorites);
                self.sync_route_focus(store, &Route::Favorites);
            }
            5 => self.open_push_modal(store),
            _ => {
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
                // HIG-29: Cancel in-flight search & clear results atomically
                store.clear_search_input();
            }
            3 => {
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
                    store.show_toast("请先拼写片名或选择右侧热词");
                }
            }
            5 => {
                store.go_back();
            }
            k if (6..SEARCH_KB_KEYS).contains(&k) => {
                let ch = SEARCH_KB_CHARS[k - 6];
                store.search_query.update(|q| q.push(ch));
            }
            _ => {}
        }
    }

    /// R3-HIG-08: Activates a TV VOD Player OSD button strictly by stable action identity so a
    /// vanishing `Danmaku` button can never turn OK into `Exit`.
    pub fn activate_player_osd_action(&self, store: AppStore, act: TvPlayerOsdAction) {
        let actions = tv_player_osd_actions(store);
        let Some(pos) = actions.iter().position(|&a| a == act) else {
            self.reconcile(store);
            return;
        };
        self.player_osd_action.set(act);
        self.player_osd_idx.set(pos);
        store.flash_tv_player_osd(true);
        match act {
            TvPlayerOsdAction::TogglePlay => store.toggle_play_pause(),
            TvPlayerOsdAction::PrevEp => store.step_vod_episode(-1),
            TvPlayerOsdAction::NextEp => store.step_vod_episode(1),
            TvPlayerOsdAction::SwitchSource => {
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
                    // HIG-37: Match the exact current episode across sources instead of jumping to ep 0!
                    store.switch_player_source_preserve_episode(flag);
                } else {
                    store.set_tv_transient_notice("当前影片暂无其他备用线路");
                }
            }
            TvPlayerOsdAction::Rate => {
                // Unified 5-step Apple rate palette (0.75x..2.0x)
                const STEPS: [f32; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];
                let cur = store.player_rate.get_untracked();
                let pos = STEPS
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
                    .map(|(i, _)| i)
                    .unwrap_or(1);
                store.set_playback_rate(STEPS[(pos + 1) % STEPS.len()]);
            }
            TvPlayerOsdAction::Subtitle => {
                // HIG-74: Cycle subtitle tracks (Track 0 -> ... -> Off)
                let count = store.player_subtitles.with_untracked(Vec::len);
                if count == 0 {
                    store.set_tv_transient_notice("当前影片暂无可选字幕轨");
                } else {
                    let next = match store.player_active_subtitle_index.get_untracked() {
                        None => Some(0),
                        Some(i) if i + 1 < count => Some(i + 1),
                        Some(_) => None,
                    };
                    store.select_subtitle_track(next);
                }
            }
            TvPlayerOsdAction::Danmaku => {
                // HIG-74: Toggle real Danmaku overlay on TV stage
                store.toggle_danmaku();
            }
            TvPlayerOsdAction::Exit => {
                store.tv_player_osd_visible.set(false);
                store.go_back();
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
        let actions = tv_settings_actions(store);
        let Some(&action) = actions.get(idx) else {
            return;
        };
        self.settings_idx.set(idx);
        match action {
            TvSettingsAction::ExitLayoutPreview => {
                // HIG-03: Exit temporary TV layout preview back to host default layout
                store.set_layout_override("auto");
            }
            TvSettingsAction::PushModal => self.open_push_modal(store),
            TvSettingsAction::RepoModal => self.open_repo_modal(store),
            TvSettingsAction::LoadDemo => store.load_demo_subscription(),
            TvSettingsAction::CheckUpdate => self.open_update_modal(store),
            TvSettingsAction::UpdateRoute => {
                let cur = store.update_prefs.with(|p| p.download_route);
                let pos = UpdateDownloadRoute::ALL
                    .iter()
                    .position(|&r| r == cur)
                    .unwrap_or(0);
                let next = UpdateDownloadRoute::ALL[(pos + 1) % UpdateDownloadRoute::ALL.len()];
                store.set_update_download_route(next);
            }
            TvSettingsAction::LiveAutoPlay => {
                store.set_live_auto_play(!store.live_auto_play.get_untracked());
            }
            TvSettingsAction::ExportLogs => store.export_logs(),
            TvSettingsAction::BackHome => {
                store.go_back();
            }
        }
    }

    // -------------------------------------------------------------------------
    // Back Button (`Escape` / `Backspace` / Android `on_back_press`)
    // -------------------------------------------------------------------------

    /// Handles Back key press. Returns `true` if consumed internally, or `false` if OS may exit.
    pub fn handle_system_back(&self, store: AppStore) -> bool {
        if let Some(modal) = self.topmost_open_modal(store) {
            match modal {
                TvZone::ConfirmDialog => self.close_confirm_dialog(store),
                TvZone::JarQrModal => self.close_jar_qr_modal(store, false),
                TvZone::UpdateModal => self.close_update_modal(store),
                TvZone::MenuOverlay => self.close_menu(store),
                TvZone::RepoModal => {
                    // HIG-06: Back exits text editing first, restoring slot focus before closing modal.
                    if !self.exit_repo_text_edit(store) {
                        self.close_repo_modal(store);
                    }
                }
                TvZone::PushModal => self.close_push_modal(store),
                TvZone::SitePicker => self.close_site_picker(store),
                _ => {}
            }
            return true;
        }

        let route = store.route.get_untracked();
        if route == Route::Player {
            if store.player_error_message.with_untracked(Option::is_some) {
                store.player_error_message.set(None);
                store.go_back();
                return true;
            }
            if store.tv_player_osd_visible.get_untracked() {
                store.tv_player_osd_visible.set(false);
                self.set_zone(store, TvZone::PlayerStage);
                return true;
            }
        }
        if route == Route::Live {
            if !store.tv_digit_buffer.with_untracked(String::is_empty) {
                store.clear_tv_digit_buffer();
                return true;
            }
            if store.tv_live_drawer_open.get_untracked() {
                store.clear_tv_digit_buffer();
                store.tv_live_drawer_open.set(false);
                self.set_zone(store, TvZone::LiveStage);
                return true;
            }
        }

        if route != Route::Discover {
            store.go_back();
            return true;
        }

        let zone = self.zone.get_untracked();
        if !matches!(zone, TvZone::HomeFuncTiles | TvZone::HomeSiteBar) {
            self.set_zone(store, TvZone::HomeFuncTiles);
            return true;
        }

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
        Route::History | Route::Favorites => TvZone::LibraryHeader,
        Route::Settings => TvZone::SettingsList,
    }
}

/// Store-aware default focus zone (avoids landing on empty LibraryGrid or unloaded Detail, HIG-09, HIG-14).
pub fn default_zone_for_route_with_store(store: AppStore, route: &Route) -> TvZone {
    match route {
        Route::History | Route::Favorites => {
            if library_slot_count(store, route) > 0 {
                TvZone::LibraryGrid
            } else {
                TvZone::LibraryHeader
            }
        }
        Route::Detail { .. } => {
            if store.current_detail.with_untracked(Option::is_some) {
                TvZone::DetailPreview
            } else {
                TvZone::DetailError
            }
        }
        Route::Player => {
            if store.player_error_message.with_untracked(Option::is_some) {
                TvZone::PlayerError
            } else {
                TvZone::PlayerStage
            }
        }
        other => default_zone_for_route(other),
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

fn visible_detail_episodes_untracked(store: AppStore) -> Vec<(usize, Episode)> {
    let active_flag = store.selected_play_flag.get_untracked();
    let reverse = store.tv_episode_reverse.get_untracked();
    let range_idx = store.tv_episode_range_idx.get_untracked();

    let all: Vec<(usize, Episode)> = store.current_detail.with_untracked(|d| {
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

/// R10-HIG-12: Resolves `(flag, actual_index, episode)` atomically from the active detail play
/// source so switching from a longer line (e.g. index 7) to a shorter line (e.g. 3 episodes)
/// falls back cleanly to `(flag, 0, first_ep)` instead of passing an out-of-bounds index!
pub fn resolve_tv_detail_primary_episode(store: AppStore) -> Option<(String, usize, Episode)> {
    let active_flag = store.selected_play_flag.get_untracked();
    let wanted_idx = store.active_episode_index.get_untracked();
    store.current_detail.with(|d| {
        let det = d.as_ref()?;
        let src = det
            .play_sources
            .iter()
            .find(|s| s.flag == active_flag)
            .or_else(|| det.play_sources.first())?;
        if let Some(ep) = src.episodes.get(wanted_idx).cloned() {
            Some((src.flag.clone(), wanted_idx, ep))
        } else {
            let ep = src.episodes.first()?.clone();
            Some((src.flag.clone(), 0, ep))
        }
    })
}

fn library_item_count(store: AppStore, route: &Route) -> usize {
    match route {
        Route::Favorites => store.favorite_items.with_untracked(Vec::len),
        _ => store.history_items.with_untracked(Vec::len),
    }
}

fn library_slot_count(store: AppStore, route: &Route) -> usize {
    let base = library_item_count(store, route);
    if base > 0 && tv_library_has_load_more(store, route) {
        base + 1
    } else {
        base
    }
}

pub fn menu_item_count(store: AppStore) -> usize {
    store.sites.with(Vec::len) + 2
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
