//! Unified route definitions for OmniBox across desktop, TV, and mobile layouts.

/// Application screen routes shared across all device layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Home / Discover poster wall with category tabs and site switcher.
    Discover,
    /// Multi-site concurrent aggregate search results.
    Search,
    /// VOD detail view with synopsis, play source lines, and episode grid.
    Detail { site_key: String, vod_id: String },
    /// Dedicated VOD playback screen with overlay controls and shortcuts.
    Player,
    /// IPTV live player + collapsible channel & EPG sidebar.
    Live,
    /// Watch history with saved resume progress.
    History,
    /// User favorites collection.
    Favorites,
    /// App settings: repo config, layout override, player diagnostics, log export.
    Settings,
}

impl Route {
    /// Returns a stable identifier used for sidebar active state highlighting.
    pub fn nav_key(&self) -> &'static str {
        match self {
            Self::Discover | Self::Detail { .. } | Self::Player => "discover",
            Self::Search => "search",
            Self::Live => "live",
            Self::History => "history",
            Self::Favorites => "favorites",
            Self::Settings => "settings",
        }
    }

    /// Returns a localized display title for window headers or breadcrumbs.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Discover => "发现",
            Self::Search => "聚合搜索",
            Self::Detail { .. } => "影片详情",
            Self::Player => "正在播放",
            Self::Live => "电视直播",
            Self::History => "观看历史",
            Self::Favorites => "我的收藏",
            Self::Settings => "设置",
        }
    }
}
