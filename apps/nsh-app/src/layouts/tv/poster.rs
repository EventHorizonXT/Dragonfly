//! FongMi TV 2:3 cinema poster card component.
//!
//! Renders full-bleed real `<image>` covers when a reachable poster URL is available,
//! backed by curated theatrical vector poster artwork (zero single-character AI placeholders,
//! zero blur, zero shadow) with crisp white/amber D-Pad focus rings and automatic scroll reveal.

use core_model::VodSummary;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::design::Motion;

use super::focus::tv_focus_ref;

/// Returns `true` when the poster URL looks like a real fetchable cover (skipping known
/// offline test placeholder hosts like `img.example.com` so bespoke cinema art shines cleanly).
fn has_fetchable_cover(url: &str) -> bool {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return false;
    }
    !trimmed.contains("img.example.com") && !trimmed.contains("example.com/")
}

/// Generates atmospheric theatrical vector poster artwork keyed deterministically to the title.
/// Pass `landscape = true` for 16:9 widescreen cards (Detail preview window & History cards),
/// or `landscape = false` for 2:3 vertical movie posters — always full-bleed (`slice`).
pub fn cinema_poster_art_svg(title: &str, width: u32, height: u32) -> String {
    let landscape = width > height;
    let mut hash: u64 = 14695981039346656037;
    for b in title.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let variant = match title {
        t if t.contains("流浪地球") || t.contains("星际") => 0,
        t if t.contains("三体") => 1,
        t if t.contains("沙丘") => 2,
        t if t.contains("奥本海默") => 3,
        t if t.contains("繁花") => 4,
        t if t.contains("铃芽") || t.contains("漫长") => 5,
        _ => (hash % 6) as u8,
    };

    if landscape {
        return cinema_widescreen_svg(variant, width, height);
    }

    match variant {
        // 0: Deep-space orbital horizon (sci-fi blue/cyan)
        0 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg0" x1="0" y1="0" x2="0.4" y2="1">
      <stop offset="0%" stop-color="#0B1930"/>
      <stop offset="55%" stop-color="#122B4A"/>
      <stop offset="100%" stop-color="#070B14"/>
    </linearGradient>
    <radialGradient id="gl0" cx="50%" cy="62%" r="55%">
      <stop offset="0%" stop-color="#38BDF8" stop-opacity="0.55"/>
      <stop offset="55%" stop-color="#1D4ED8" stop-opacity="0.18"/>
      <stop offset="100%" stop-color="#070B14" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg0)"/>
  <circle cx="100" cy="218" r="108" fill="url(#gl0)"/>
  <circle cx="100" cy="252" r="108" fill="#0A1628" stroke="#38BDF8" stroke-opacity="0.55" stroke-width="1.6"/>
  <ellipse cx="100" cy="148" rx="82" ry="18" fill="none" stroke="#7DD3FC" stroke-opacity="0.32" stroke-width="1.2" transform="rotate(-14 100 148)"/>
  <circle cx="44" cy="64" r="1.5" fill="#E0F2FE" fill-opacity="0.8"/>
  <circle cx="152" cy="48" r="1.8" fill="#BAE6FD" fill-opacity="0.7"/>
  <circle cx="136" cy="96" r="1.2" fill="#FFFFFF" fill-opacity="0.6"/>
  <circle cx="62" cy="112" r="1" fill="#FFFFFF" fill-opacity="0.5"/>
  <path d="M98 62 L100 135 L102 62 Z" fill="#38BDF8" fill-opacity="0.55"/>
</svg>"##
        ),
        // 1: Three-body golden orbital resonance (obsidian & amber gold)
        1 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg1" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#14111B"/>
      <stop offset="50%" stop-color="#1E1829"/>
      <stop offset="100%" stop-color="#09080E"/>
    </linearGradient>
    <radialGradient id="sun1" cx="50%" cy="44%" r="44%">
      <stop offset="0%" stop-color="#F59E0B" stop-opacity="0.55"/>
      <stop offset="60%" stop-color="#B45309" stop-opacity="0.16"/>
      <stop offset="100%" stop-color="#09080E" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg1)"/>
  <rect width="200" height="300" fill="url(#sun1)"/>
  <ellipse cx="100" cy="135" rx="70" ry="30" fill="none" stroke="#FBBF24" stroke-opacity="0.45" stroke-width="1.3" transform="rotate(-28 100 135)"/>
  <ellipse cx="100" cy="135" rx="70" ry="30" fill="none" stroke="#F59E0B" stroke-opacity="0.35" stroke-width="1.2" transform="rotate(32 100 135)"/>
  <ellipse cx="100" cy="135" rx="52" ry="52" fill="none" stroke="#FDE68A" stroke-opacity="0.2" stroke-width="1"/>
  <circle cx="100" cy="135" r="18" fill="#F59E0B" fill-opacity="0.88"/>
  <circle cx="54" cy="96" r="8" fill="#FDE68A" fill-opacity="0.85"/>
  <circle cx="148" cy="166" r="6" fill="#FB923C" fill-opacity="0.8"/>
</svg>"##
        ),
        // 2: Arrakis amber desert dunes & twin moons
        2 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg2" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#2D1A0E"/>
      <stop offset="52%" stop-color="#6B3714"/>
      <stop offset="100%" stop-color="#140B06"/>
    </linearGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg2)"/>
  <circle cx="102" cy="96" r="36" fill="#FDBA74" fill-opacity="0.28"/>
  <circle cx="102" cy="96" r="24" fill="#FED7AA" fill-opacity="0.72"/>
  <circle cx="144" cy="70" r="8" fill="#FDE68A" fill-opacity="0.45"/>
  <path d="M0 184 Q62 152 126 178 T200 168 L200 300 L0 300 Z" fill="#451F0B"/>
  <path d="M0 214 Q86 186 154 206 T200 200 L200 300 L0 300 Z" fill="#291207"/>
  <path d="M0 248 Q70 226 140 242 T200 236 L200 300 L0 300 Z" fill="#130804"/>
</svg>"##
        ),
        // 3: Dramatic crimson & ember theatrical spotlight
        3 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg3" x1="0" y1="0" x2="0.3" y2="1">
      <stop offset="0%" stop-color="#1C0C0E"/>
      <stop offset="55%" stop-color="#4A1714"/>
      <stop offset="100%" stop-color="#0B0708"/>
    </linearGradient>
    <radialGradient id="sp3" cx="50%" cy="46%" r="48%">
      <stop offset="0%" stop-color="#FB923C" stop-opacity="0.65"/>
      <stop offset="48%" stop-color="#DC2626" stop-opacity="0.28"/>
      <stop offset="100%" stop-color="#0B0708" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg3)"/>
  <rect width="200" height="300" fill="url(#sp3)"/>
  <circle cx="100" cy="136" r="44" fill="none" stroke="#FDBA74" stroke-opacity="0.42" stroke-width="1.5"/>
  <circle cx="100" cy="136" r="24" fill="none" stroke="#FED7AA" stroke-opacity="0.5" stroke-width="1.2"/>
  <line x1="22" y1="136" x2="178" y2="136" stroke="#FDBA74" stroke-opacity="0.28" stroke-width="1"/>
  <line x1="100" y1="54" x2="100" y2="218" stroke="#FDBA74" stroke-opacity="0.28" stroke-width="1"/>
</svg>"##
        ),
        // 4: Golden Shanghai neon dusk (emerald / gold drama)
        4 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg4" x1="0" y1="0" x2="0.5" y2="1">
      <stop offset="0%" stop-color="#0D1E22"/>
      <stop offset="55%" stop-color="#163238"/>
      <stop offset="100%" stop-color="#080E12"/>
    </linearGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg4)"/>
  <rect x="26" y="128" width="24" height="120" fill="#0B191E" stroke="#F59E0B" stroke-opacity="0.3"/>
  <rect x="58" y="96" width="32" height="152" fill="#0D2026" stroke="#FBBF24" stroke-opacity="0.38"/>
  <rect x="98" y="76" width="28" height="172" fill="#0A181D" stroke="#34D399" stroke-opacity="0.32"/>
  <rect x="134" y="114" width="38" height="134" fill="#0D2026" stroke="#F59E0B" stroke-opacity="0.28"/>
  <rect x="68" y="112" width="12" height="4" fill="#FDE68A" fill-opacity="0.7"/>
  <rect x="68" y="124" width="12" height="4" fill="#F59E0B" fill-opacity="0.6"/>
  <rect x="106" y="94" width="12" height="4" fill="#6EE7B7" fill-opacity="0.65"/>
  <rect x="144" y="132" width="16" height="4" fill="#FDE68A" fill-opacity="0.65"/>
  <line x1="0" y1="226" x2="200" y2="226" stroke="#F59E0B" stroke-opacity="0.35" stroke-width="1.2"/>
</svg>"##
        ),
        // 5: Twilight indigo mountain arch & aurora sky (anime / suspense)
        _ => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 300" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="bg5" x1="0" y1="0" x2="0.4" y2="1">
      <stop offset="0%" stop-color="#171636"/>
      <stop offset="52%" stop-color="#2A2458"/>
      <stop offset="100%" stop-color="#0B0B18"/>
    </linearGradient>
    <radialGradient id="aur5" cx="55%" cy="32%" r="48%">
      <stop offset="0%" stop-color="#A78BFA" stop-opacity="0.48"/>
      <stop offset="55%" stop-color="#38BDF8" stop-opacity="0.18"/>
      <stop offset="100%" stop-color="#0B0B18" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="200" height="300" fill="url(#bg5)"/>
  <rect width="200" height="300" fill="url(#aur5)"/>
  <path d="M0 212 L58 164 L112 198 L160 156 L200 192 L200 300 L0 300 Z" fill="#111026"/>
  <rect x="86" y="132" width="28" height="48" rx="2" fill="none" stroke="#C4B5FD" stroke-opacity="0.65" stroke-width="2"/>
  <circle cx="144" cy="68" r="14" fill="#E0E7FF" fill-opacity="0.72"/>
</svg>"##
        ),
    }
}

/// Dedicated 16:9 widescreen theatrical backdrop SVG for Detail preview & History cards (zero pillarbox!).
fn cinema_widescreen_svg(variant: u8, width: u32, height: u32) -> String {
    match variant {
        0 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 225" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="wb0" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#0B1930"/><stop offset="55%" stop-color="#133054"/><stop offset="100%" stop-color="#060A12"/></linearGradient>
    <radialGradient id="wg0" cx="50%" cy="72%" r="55%"><stop offset="0%" stop-color="#38BDF8" stop-opacity="0.52"/><stop offset="100%" stop-color="#060A12" stop-opacity="0"/></radialGradient>
  </defs>
  <rect width="400" height="225" fill="url(#wb0)"/>
  <rect width="400" height="225" fill="url(#wg0)"/>
  <circle cx="200" cy="272" r="168" fill="#091526" stroke="#38BDF8" stroke-opacity="0.55" stroke-width="1.6"/>
  <ellipse cx="200" cy="126" rx="164" ry="26" fill="none" stroke="#7DD3FC" stroke-opacity="0.34" stroke-width="1.2" transform="rotate(-8 200 126)"/>
  <circle cx="88" cy="48" r="1.6" fill="#E0F2FE" fill-opacity="0.8"/><circle cx="318" cy="40" r="2" fill="#BAE6FD" fill-opacity="0.7"/><circle cx="268" cy="72" r="1.3" fill="#FFF" fill-opacity="0.6"/>
</svg>"##
        ),
        1 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 225" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="wb1" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#14111E"/><stop offset="55%" stop-color="#221A30"/><stop offset="100%" stop-color="#08070D"/></linearGradient>
    <radialGradient id="wg1" cx="50%" cy="50%" r="48%"><stop offset="0%" stop-color="#F59E0B" stop-opacity="0.48"/><stop offset="65%" stop-color="#B45309" stop-opacity="0.14"/><stop offset="100%" stop-color="#08070D" stop-opacity="0"/></radialGradient>
  </defs>
  <rect width="400" height="225" fill="url(#wb1)"/>
  <rect width="400" height="225" fill="url(#wg1)"/>
  <ellipse cx="200" cy="112" rx="135" ry="44" fill="none" stroke="#FBBF24" stroke-opacity="0.42" stroke-width="1.4" transform="rotate(-18 200 112)"/>
  <ellipse cx="200" cy="112" rx="135" ry="44" fill="none" stroke="#F59E0B" stroke-opacity="0.32" stroke-width="1.2" transform="rotate(20 200 112)"/>
  <circle cx="200" cy="112" r="24" fill="#F59E0B" fill-opacity="0.82"/>
  <circle cx="116" cy="74" r="10" fill="#FDE68A" fill-opacity="0.8"/>
  <circle cx="294" cy="146" r="8" fill="#FB923C" fill-opacity="0.78"/>
</svg>"##
        ),
        2 => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 225" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs><linearGradient id="wb2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#2E1A0E"/><stop offset="55%" stop-color="#6B3714"/><stop offset="100%" stop-color="#140B06"/></linearGradient></defs>
  <rect width="400" height="225" fill="url(#wb2)"/>
  <circle cx="200" cy="76" r="36" fill="#FDBA74" fill-opacity="0.28"/><circle cx="200" cy="76" r="24" fill="#FED7AA" fill-opacity="0.72"/>
  <path d="M0 144 Q115 110 235 138 T400 128 L400 225 L0 225 Z" fill="#451F0B"/>
  <path d="M0 172 Q165 142 290 166 T400 158 L400 225 L0 225 Z" fill="#291207"/>
</svg>"##
        ),
        _ => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 225" preserveAspectRatio="xMidYMid slice" width="{width}" height="{height}">
  <defs>
    <linearGradient id="wb5" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#151430"/><stop offset="55%" stop-color="#272152"/><stop offset="100%" stop-color="#0A0A16"/></linearGradient>
    <radialGradient id="wg5" cx="55%" cy="40%" r="52%"><stop offset="0%" stop-color="#A78BFA" stop-opacity="0.45"/><stop offset="100%" stop-color="#0A0A16" stop-opacity="0"/></radialGradient>
  </defs>
  <rect width="400" height="225" fill="url(#wb5)"/>
  <rect width="400" height="225" fill="url(#wg5)"/>
  <path d="M0 164 L110 116 L220 150 L318 106 L400 144 L400 225 L0 225 Z" fill="#100F24"/>
  <circle cx="290" cy="54" r="16" fill="#E0E7FF" fill-opacity="0.68"/>
</svg>"##
        ),
    }
}

/// Renders a FongMi TV 2:3 vertical poster card with reactive D-Pad focus halo (zero list teardown)
/// and automatic `ElementRef::reveal` scroll-into-view.
pub fn fongmi_poster_card(
    vod: VodSummary,
    width: f32,
    height: f32,
    test_id_str: String,
    site_badge_label: Option<String>,
    is_focused: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let focus_ref = tv_focus_ref(is_focused);
    let art_markup = cinema_poster_art_svg(&vod.title, width as u32, height as u32);
    let fetch_cover = has_fetchable_cover(&vod.poster);
    let cover_url = crate::components::media_art::resolve_cover_url(&vod.poster);
    let title = vod.title.clone();
    let remarks = vod.remarks.clone();
    let year = vod.year.clone().unwrap_or_default();

    let ease = Motion::EASE_OUT_STRONG;
    let dur = Motion::DUR_FAST;

    view()
        .test_id(&test_id_str)
        .element_ref(&focus_ref)
        .w(px(width))
        .gap(px(8.0))
        .cursor_pointer()
        .on_press(on_press)
        .transition_transform()
        .duration(dur)
        .ease_bezier(ease.0, ease.1, ease.2, ease.3)
        .scale(move || if is_focused() { 1.045_f32 } else { 1.0_f32 })
        .child(
            // 2:3 Poster Frame (zero blur, zero shadow; crisp pure-white FongMi focus ring)
            view()
                .relative()
                .w(px(width))
                .h(px(height))
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .overflow_hidden()
                .bg(rgb(0x131620))
                .border_2()
                .border_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                    } else {
                        AdaptiveColor::rgb(0x232838, 0x232838)
                    }
                })
                .outline(px(2.5))
                .outline_color(move || {
                    if is_focused() {
                        AdaptiveColor::rgb(0xf5a524, 0xf5a524)
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .outline_offset(px(2.0))
                .backdrop_filter_none()
                .shadow_none()
                // Layer 1: Art-directed theatrical vector poster backdrop
                .child(
                    svg(ImageSrc::svg_markup(&art_markup))
                        .absolute()
                        .inset_0()
                        .w(px(width))
                        .h(px(height)),
                )
                // Layer 2: Real remote movie poster cover (full-bleed when reachable)
                .child(if fetch_cover {
                    image(cover_url)
                        .absolute()
                        .inset_0()
                        .w(px(width))
                        .h(px(height))
                        .object_fit(ResizeMode::Cover)
                        .into_element()
                } else {
                    view().into_element()
                })
                // Layer 3: Subtle bottom cinema gradient scrim for title readability + top badges
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .p(px(8.0))
                        .justify_between()
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_start()
                                .gap_1()
                                .child(if let Some(badge) = site_badge_label {
                                    view()
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(0xf5a524))
                                        .child(
                                            text(badge)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::BOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0x0b0e14)),
                                        )
                                } else if !year.is_empty() {
                                    view()
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0x0a0d14cc))
                                        .child(
                                            text(year)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(rgb(0xd1d5db)),
                                        )
                                } else {
                                    view()
                                })
                                .child(if !remarks.is_empty() {
                                    view()
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0x0a0d14d9))
                                        .child(
                                            text(remarks)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::BOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0xfbbf24)),
                                        )
                                } else {
                                    view()
                                }),
                        ),
                ),
        )
        .child(
            // Clean FongMi single/two-line poster title below artwork
            view().px(px(2.0)).h(px(36.0)).justify_start().child(
                text(title)
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .number_of_lines(2)
                    .text_color(move || {
                        if is_focused() {
                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                        } else {
                            AdaptiveColor::rgb(0xd6d9e2, 0xd6d9e2)
                        }
                    }),
            ),
        )
}
