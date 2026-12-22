//! Crisp vector SVG icon kit, bundled Dragonfly brand logo, and real scannable QR code renderer.
//! Replaces placeholder characters with genuine 24x24 vector iconography across TV (and shared) views.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use qrcode::QrCode;

/// All vector icons used across the TV Leanback UI and shared controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvIcon {
    Vod,
    Live,
    Search,
    History,
    Favorite,
    FavoriteFilled,
    PushQr,
    Settings,
    Play,
    Pause,
    Rewind,
    FastForward,
    SkipPrev,
    SkipNext,
    Maximize,
    Back,
    ChevronLeft,
    ChevronRight,
    Refresh,
    SwitchSource,
    SortOrder,
    Trash,
    Backspace,
    Wifi,
    Volume,
    Menu,
    Check,
    Sliders,
    Clock,
    Folder,
    Sparkles,
}

impl TvIcon {
    fn body(self, color: &str) -> String {
        match self {
            Self::Vod => format!(
                r#"<rect x="2" y="3" width="20" height="18" rx="3" stroke="{color}" stroke-width="2" fill="none"/><path d="M7 3v18M17 3v18M2 9h5M2 15h5M17 9h5M17 15h5" stroke="{color}" stroke-width="1.8" stroke-linecap="round"/><polygon points="10.5,9.2 15,12 10.5,14.8" fill="{color}"/>"#
            ),
            Self::Live => format!(
                r#"<rect x="2" y="6" width="20" height="14" rx="2.5" stroke="{color}" stroke-width="2" fill="none"/><path d="M8.5 2.5L12 6l3.5-3.5M8 22h8" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="7.5" cy="11.5" r="1.6" fill="{color}"/><path d="M11.5 11.5h5M11.5 15h3.5" stroke="{color}" stroke-width="1.8" stroke-linecap="round"/>"#
            ),
            Self::Search => format!(
                r#"<circle cx="11" cy="11" r="7" stroke="{color}" stroke-width="2.2" fill="none"/><path d="M20 20l-3.8-3.8" stroke="{color}" stroke-width="2.2" stroke-linecap="round"/>"#
            ),
            Self::History => format!(
                r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3 3v5h5M12 7v5l3.2 2" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Favorite => format!(
                r#"<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3 6.4 20.2l1.1-6.2L3 9.6l6.2-.9L12 3z" stroke="{color}" stroke-width="2" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::FavoriteFilled => format!(
                r#"<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3 6.4 20.2l1.1-6.2L3 9.6l6.2-.9L12 3z" stroke="{color}" stroke-width="1.8" stroke-linejoin="round" fill="{color}"/>"#
            ),
            Self::PushQr => format!(
                r#"<rect x="3" y="3" width="7" height="7" rx="1.2" stroke="{color}" stroke-width="2" fill="none"/><rect x="14" y="3" width="7" height="7" rx="1.2" stroke="{color}" stroke-width="2" fill="none"/><rect x="3" y="14" width="7" height="7" rx="1.2" stroke="{color}" stroke-width="2" fill="none"/><rect x="5.5" y="5.5" width="2" height="2" fill="{color}"/><rect x="16.5" y="5.5" width="2" height="2" fill="{color}"/><rect x="5.5" y="16.5" width="2" height="2" fill="{color}"/><path d="M14 14h3v3h-3zM19 14h2v2h-2zM14 19h2v2h-2zM18 18h3v3h-3z" fill="{color}"/>"#
            ),
            Self::Settings => format!(
                r#"<circle cx="12" cy="12" r="3" stroke="{color}" stroke-width="2" fill="none"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Play => format!(
                r#"<polygon points="6,4 20,12 6,20" fill="{color}" stroke="{color}" stroke-width="1.5" stroke-linejoin="round"/>"#
            ),
            Self::Pause => format!(
                r#"<rect x="6" y="4" width="4" height="16" rx="1" fill="{color}"/><rect x="14" y="4" width="4" height="16" rx="1" fill="{color}"/>"#
            ),
            Self::Rewind => format!(
                r#"<polygon points="11,6 3,12 11,18" fill="{color}"/><polygon points="21,6 13,12 21,18" fill="{color}"/>"#
            ),
            Self::FastForward => format!(
                r#"<polygon points="13,6 21,12 13,18" fill="{color}"/><polygon points="3,6 11,12 3,18" fill="{color}"/>"#
            ),
            Self::SkipPrev => format!(
                r#"<path d="M6 5v14" stroke="{color}" stroke-width="2.2" stroke-linecap="round"/><polygon points="19,5 9,12 19,19" fill="{color}"/>"#
            ),
            Self::SkipNext => format!(
                r#"<path d="M18 5v14" stroke="{color}" stroke-width="2.2" stroke-linecap="round"/><polygon points="5,5 15,12 5,19" fill="{color}"/>"#
            ),
            Self::Maximize => format!(
                r#"<path d="M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Back => format!(
                r#"<path d="M19 12H5M12 19l-7-7 7-7" stroke="{color}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::ChevronLeft => format!(
                r#"<path d="M15 18l-6-6 6-6" stroke="{color}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::ChevronRight => format!(
                r#"<path d="M9 18l6-6-6-6" stroke="{color}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Refresh => format!(
                r#"<path d="M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::SwitchSource => format!(
                r#"<path d="M16 3l4 4-4 4M20 7H4M8 21l-4-4 4-4M4 17h16" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::SortOrder => format!(
                r#"<path d="M3 8l4-4 4 4M7 4v16M21 16l-4 4-4-4M17 20V4" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Trash => format!(
                r#"<path d="M3 6h18M8 6V4h8v2M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6M10 11v6M14 11v6" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Backspace => format!(
                r#"<path d="M21 5H9l-6 7 6 7h12a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2zM18 9l-6 6M12 9l6 6" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Wifi => format!(
                r#"<path d="M5 12.55a11 11 0 0 1 14.08 0M8.53 16.11a6 6 0 0 1 6.95 0M1.42 9a16 16 0 0 1 21.16 0" stroke="{color}" stroke-width="2" stroke-linecap="round" fill="none"/><circle cx="12" cy="20" r="1.4" fill="{color}"/>"#
            ),
            Self::Volume => format!(
                r#"<polygon points="11,5 6,9 2,9 2,15 6,15 11,19" stroke="{color}" stroke-width="2" stroke-linejoin="round" fill="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7M19 5a9.5 9.5 0 0 1 0 14" stroke="{color}" stroke-width="2" stroke-linecap="round" fill="none"/>"#
            ),
            Self::Menu => format!(
                r#"<path d="M4 6h16M4 12h16M4 18h16" stroke="{color}" stroke-width="2.2" stroke-linecap="round"/>"#
            ),
            Self::Check => format!(
                r#"<path d="M20 6L9 17l-5-5" stroke="{color}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Sliders => format!(
                r#"<path d="M4 6h16M4 12h16M4 18h16" stroke="{color}" stroke-width="1.8" stroke-linecap="round"/><circle cx="9" cy="6" r="2.2" fill="{color}"/><circle cx="16" cy="12" r="2.2" fill="{color}"/><circle cx="11" cy="18" r="2.2" fill="{color}"/>"#
            ),
            Self::Clock => format!(
                r#"<circle cx="12" cy="12" r="9" stroke="{color}" stroke-width="2" fill="none"/><path d="M12 7v5l3 2" stroke="{color}" stroke-width="2" stroke-linecap="round"/>"#
            ),
            Self::Folder => format!(
                r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" stroke="{color}" stroke-width="2" stroke-linejoin="round" fill="none"/>"#
            ),
            Self::Sparkles => format!(
                r#"<path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z" stroke="{color}" stroke-width="1.8" stroke-linejoin="round" fill="{color}"/>"#
            ),
        }
    }
}

/// Renders a crisp 24x24 vector SVG icon at `size` points with explicit hex `color` (e.g. `"#FFFFFF"`).
pub fn tv_icon(icon: TvIcon, size: f32, color: &str) -> AnyElement {
    let markup = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="{s}" height="{s}" fill="none">{body}</svg>"#,
        s = size as u32,
        body = icon.body(color)
    );
    svg(ImageSrc::svg_markup(&markup))
        .w(px(size))
        .h(px(size))
        .into_element()
}

/// Renders our official 3D Liquid Glass Dragonfly app icon inside a continuous-corner frame.
pub fn brand_logo(size: f32) -> AnyElement {
    let radius = (size * 0.23).round();
    view()
        .w(px(size))
        .h(px(size))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(rgb(0x0b1022))
        .child(
            image(asset!("icon.png"))
                .w(px(size))
                .h(px(size))
                .object_fit(ResizeMode::Cover),
        )
        .into_element()
}

/// Renders a real scannable vector QR code SVG for the given URL/content on a crisp white card.
pub fn qr_code_view(content: &str, size: f32) -> AnyElement {
    let markup = build_qr_svg(content, size as u32);
    view()
        .w(px(size))
        .h(px(size))
        .rounded(px(14.0))
        .bg(white())
        .p(px(10.0))
        .items_center()
        .justify_center()
        .child(
            svg(ImageSrc::svg_markup(&markup))
                .w(px(size - 20.0))
                .h(px(size - 20.0)),
        )
        .into_element()
}

fn build_qr_svg(content: &str, pixel_size: u32) -> String {
    let Ok(code) = QrCode::new(content.as_bytes()) else {
        return format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="{pixel_size}" height="{pixel_size}"><rect width="24" height="24" fill="#FFFFFF"/><rect x="4" y="4" width="16" height="16" stroke="#111827" stroke-width="2" fill="none"/></svg>"##
        );
    };
    let width = code.width();
    let quiet = 2usize;
    let total = width + quiet * 2;
    let mut path = String::with_capacity(width * width * 8);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                use std::fmt::Write;
                let _ = write!(path, "M{} {}h1v1h-1z", x + quiet, y + quiet);
            }
        }
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {total}" width="{pixel_size}" height="{pixel_size}" shape-rendering="crispEdges"><rect width="{total}" height="{total}" fill="#FFFFFF"/><path d="{path}" fill="#0B0F19"/></svg>"##
    )
}
