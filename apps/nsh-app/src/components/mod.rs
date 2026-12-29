//! Reusable cross-layout native components shared across desktop, TV, and mobile views.

pub mod cloud_qr_modal;
pub mod episode_pill;
pub mod icons;
pub mod jar_qr_modal;
pub mod media_art;
pub mod player_overlay;
pub mod player_panels;
pub mod poster_card;
pub mod privacy;
pub mod update_modal;
pub mod video_surface;

pub use cloud_qr_modal::cloud_qr_login_modal;
pub use episode_pill::episode_pill;
pub use icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo, qr_code_view, tv_icon};
pub use jar_qr_modal::jar_qr_auth_modal;
pub use media_art::{
    content_badge, epg_progress_ratio, episode_range_label, extract_episode_number_strict,
    format_epg_time_range, format_vod_meta, friendly_line_name, friendly_site, icon_empty_box,
    is_fetchable_cover, is_supported_site_type, match_episode_across_sources, media_art_frame,
    media_poster_card, plain_synopsis, resolve_live_probe_indices, safe_url_summary,
    site_protocol_label, site_protocol_short, site_type_label, site_type_short,
};

/// HIG-78: Shared visible modal rect subtracting OS safe areas AND active soft keyboard height
/// so Repo, Cloud QR, and JAR QR modals never place close/action controls behind the keyboard
/// or home indicator on portrait/landscape iOS & iPadOS viewports.
#[derive(Debug, Clone, Copy)]
pub struct ModalVisibleBounds {
    pub avail_w: f32,
    pub avail_h: f32,
    pub pad_top: f32,
    pub pad_bottom: f32,
    pub pad_left: f32,
    pub pad_right: f32,
}

pub fn modal_visible_bounds(
    store: crate::state::AppStore,
    max_w: f32,
    max_h: f32,
) -> ModalVisibleBounds {
    let insets = nsh_core::prelude::safe_area();
    let kb_h = nsh_core::prelude::keyboard_height().0.max(0.0);
    let win_w = store.desktop_window_width.get().max(1.0);
    let win_h = store.window_height.get().max(1.0);
    let pad_left = insets.left.0.max(0.0) + 12.0;
    let pad_right = insets.right.0.max(0.0) + 12.0;
    let pad_top = insets.top.0.max(0.0) + 10.0;
    let pad_bottom = insets.bottom.0.max(0.0) + kb_h + 10.0;
    let avail_w = (win_w - pad_left - pad_right).max(0.0).min(max_w);
    let avail_h = (win_h - pad_top - pad_bottom).max(0.0).min(max_h);
    ModalVisibleBounds {
        avail_w,
        avail_h,
        pad_top,
        pad_bottom,
        pad_left,
        pad_right,
    }
}

/// HIG-78: Layout mode & exact bounded QR geometry shared by Cloud QR and JAR QR modals so
/// BOTH narrow (`319×140`) and wide (`320×140`, `520×140`, `< 88px`) short viewports keep the
/// COMPLETE QR code + quiet zone scannable inside ONE single frame without clipping or overflow!
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrModalMode {
    /// Compact horizontal single-frame row for ANY viewport with `avail_h < 200.0`:
    /// QR box gets full usable height on the left; header/actions scroll on the right (or compact
    /// close button on ultra-narrow viewports).
    UltraShortRow,
    /// Two-column landscape layout (`200 <= avail_h < 460 && avail_w >= 420`).
    SideBySide,
    /// Portrait / tall desktop layout (`avail_h >= 460` or tall narrow portrait).
    StandardVertical,
}

#[derive(Debug, Clone, Copy)]
pub struct QrModalLayout {
    pub mode: QrModalMode,
    pub card_w: f32,
    pub card_pad: f32,
    pub gap: f32,
    pub qr_box_size: f32,
    pub qr_quiet_pad: f32,
    pub qr_inner_size: f32,
    pub body_h: f32,
}

pub fn compute_qr_modal_layout(avail_w: f32, avail_h: f32, max_card_w: f32) -> QrModalLayout {
    let aw = avail_w.max(80.0);
    let ah = avail_h.max(48.0);
    let card_w = aw.min(max_card_w);

    if ah < 200.0 {
        let card_pad = if ah < 88.0 { 4.0 } else { 6.0 };
        let gap = if aw < 320.0 { 6.0 } else { 10.0 };
        let inner_h = (ah - card_pad * 2.0).max(32.0);
        // Reserve at least 48pt for close/controls column on narrow viewports so QR never clips right edge
        let min_right_w = if aw < 240.0 {
            44.0
        } else if aw < 320.0 {
            112.0
        } else {
            176.0
        };
        let max_qr_w = (card_w - card_pad * 2.0 - gap - min_right_w).max(36.0);
        let qr_box_size = inner_h.min(max_qr_w).min(168.0);
        let qr_quiet_pad = if qr_box_size >= 104.0 {
            6.0
        } else if qr_box_size >= 64.0 {
            4.0
        } else {
            2.0
        };
        let qr_inner_size = (qr_box_size - qr_quiet_pad * 2.0).max(24.0);
        return QrModalLayout {
            mode: QrModalMode::UltraShortRow,
            card_w,
            card_pad,
            gap,
            qr_box_size,
            qr_quiet_pad,
            qr_inner_size,
            body_h: inner_h,
        };
    }

    let body_h = (ah - 28.0 - 44.0 - 10.0).max(0.0);
    if ah < 460.0 && aw >= 420.0 && body_h >= 120.0 {
        let qr_box_size = body_h.clamp(92.0, 168.0).min((card_w * 0.36).max(92.0));
        let qr_quiet_pad = 10.0;
        let qr_inner_size = (qr_box_size - qr_quiet_pad * 2.0).max(64.0);
        return QrModalLayout {
            mode: QrModalMode::SideBySide,
            card_w,
            card_pad: 14.0,
            gap: 14.0,
            qr_box_size,
            qr_quiet_pad,
            qr_inner_size,
            body_h,
        };
    }

    let qr_box_size = (card_w - 56.0)
        .min((ah - 190.0).max(112.0))
        .clamp(112.0, 216.0);
    let qr_quiet_pad = 10.0;
    let qr_inner_size = (qr_box_size - qr_quiet_pad * 2.0).max(64.0);
    QrModalLayout {
        mode: QrModalMode::StandardVertical,
        card_w,
        card_pad: 16.0,
        gap: 10.0,
        qr_box_size,
        qr_quiet_pad,
        qr_inner_size,
        body_h,
    }
}

pub use player_overlay::{player_overlay, player_overlay_with_stage_h};
pub use player_panels::{
    compose_paginated_subtitles, danmaku_panel_section, danmaku_stage_overlay,
    online_subtitle_search_section, paginate_subtitle_text, styled_subtitle_overlay,
    styled_subtitle_overlay_cues, styled_subtitle_overlay_timed, subtitle_style_controls,
};
pub use poster_card::poster_card;
pub use update_modal::{
    update_inline_panel, update_modal, update_route_description, update_route_selector,
    update_route_test_id_suffix,
};
pub use video_surface::{native_video_surface, native_video_surface_live};

#[cfg(test)]
mod qr_layout_tests {
    use super::*;

    #[test]
    fn hig_78_qr_modal_fits_complete_code_and_quiet_zone_across_breakpoints() {
        for (w, h) in [
            (520.0, 140.0),
            (320.0, 140.0),
            (319.0, 140.0),
            (320.0, 80.0),
            (220.0, 140.0),
        ] {
            let lay = compute_qr_modal_layout(w, h, 560.0);
            assert_eq!(lay.mode, QrModalMode::UltraShortRow, "({w}x{h})");
            assert!(
                lay.qr_box_size + lay.card_pad * 2.0 <= h + 0.01,
                "QR box {} + pad {} exceeded avail_h {h}",
                lay.qr_box_size,
                lay.card_pad * 2.0
            );
            assert!(
                lay.qr_box_size + lay.card_pad * 2.0 + lay.gap + 44.0 <= lay.card_w + 0.01,
                "QR box {} + close col exceeded card_w {} on ({w}x{h})",
                lay.qr_box_size,
                lay.card_w
            );
            assert!(lay.qr_quiet_pad >= 2.0);
            assert!(
                lay.qr_inner_size >= 40.0,
                "inner {} too small on ({w}x{h})",
                lay.qr_inner_size
            );
        }
        // Standard tall portrait remains vertical with generous QR size
        let portrait = compute_qr_modal_layout(366.0, 620.0, 560.0);
        assert_eq!(portrait.mode, QrModalMode::StandardVertical);
        assert!(portrait.qr_box_size >= 180.0);
    }
}
