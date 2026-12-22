//! Reusable cinema poster card wrapper using `media_art::media_poster_card`
//! (real cover images + theatrical vector SVG artwork, zero single-character placeholders).

use core_model::{SiteConfig, VodSummary};
use nsh_core::prelude::*;

use crate::components::media_art::media_poster_card;
use crate::design::Radius;

/// Renders a pressable 2:3 cinema poster card backed by theatrical vector artwork / real cover.
pub fn poster_card(
    vod: VodSummary,
    test_id_str: String,
    show_site_badge: bool,
    reduce_transparency: bool,
    on_open: impl Fn(String, String) + 'static,
) -> impl IntoElement {
    let sites: &[SiteConfig] = &[];
    media_poster_card(
        vod,
        sites,
        test_id_str,
        186.0,
        Radius::CARD,
        show_site_badge,
        reduce_transparency,
        false,
        on_open,
    )
}
