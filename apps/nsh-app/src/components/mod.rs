//! Reusable cross-layout native components shared across desktop, TV, and mobile views.

pub mod cloud_qr_modal;
pub mod episode_pill;
pub mod icons;
pub mod jar_qr_modal;
pub mod media_art;
pub mod player_overlay;
pub mod player_panels;
pub mod poster_card;
pub mod update_modal;
pub mod video_surface;

pub use cloud_qr_modal::cloud_qr_login_modal;
pub use episode_pill::episode_pill;
pub use icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo, qr_code_view, tv_icon};
pub use jar_qr_modal::jar_qr_auth_modal;
pub use media_art::{
    content_badge, epg_progress_ratio, episode_range_label, extract_episode_number_strict,
    format_epg_time_range, format_vod_meta, friendly_line_name, friendly_site, icon_empty_box,
    is_fetchable_cover, is_supported_site_type, media_art_frame, media_poster_card, plain_synopsis,
    resolve_live_probe_indices, safe_url_summary, site_protocol_label, site_protocol_short,
    site_type_label, site_type_short,
};
pub use player_overlay::player_overlay;
pub use player_panels::{
    danmaku_panel_section, danmaku_stage_overlay, online_subtitle_search_section,
    styled_subtitle_overlay, subtitle_style_controls,
};
pub use poster_card::poster_card;
pub use update_modal::{
    update_inline_panel, update_modal, update_route_description, update_route_selector,
    update_route_test_id_suffix,
};
pub use video_surface::{native_video_surface, native_video_surface_live};
