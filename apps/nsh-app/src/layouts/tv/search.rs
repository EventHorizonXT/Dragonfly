//! Authentic FongMi TV 2-Pane Remote Search Screen.
//!
//! - Left Pane (`432px`): Large keyword readout + symmetric 6×7 FongMi Remote Keyboard
//!   (Row 0 = 6 crisp vector icon keys: QR Push / Backspace / Clear / Hot Search / Search / Back;
//!   Rows 1–6 = 36 alphanumeric keys `A–Z` & `0–9`, 100% D-Pad navigable without any mouse).
//! - Right Pane: Recent / Hot search chips (`SearchHistory`) + 3-column aggregated 2:3 poster
//!   results grid (`SearchResults`) with per-card source site badges.
//! - Seamless cross-pane focus: pressing `→` at the keyboard right edge moves focus to results
//!   or hot chips; pressing `←` from column 0 of results returns straight to the keyboard!

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::AppStore;

use super::focus::{SEARCH_KB_CHARS, TvFocus, TvZone, tv_focus_ref};
use super::poster::fongmi_poster_card;

struct ActionKeySpec {
    test_id: &'static str,
    icon: TvIcon,
    icon_hex: &'static str,
    accent: bool,
}

const KB_ACTION_KEYS: [ActionKeySpec; 6] = [
    ActionKeySpec {
        test_id: "tv-kb-push",
        icon: TvIcon::PushQr,
        icon_hex: "#22D3EE",
        accent: false,
    },
    ActionKeySpec {
        test_id: "tv-kb-backspace",
        icon: TvIcon::Backspace,
        icon_hex: "#F8FAFC",
        accent: false,
    },
    ActionKeySpec {
        test_id: "tv-kb-clear",
        icon: TvIcon::Trash,
        icon_hex: "#FB7185",
        accent: false,
    },
    ActionKeySpec {
        test_id: "tv-kb-hot",
        icon: TvIcon::Sparkles,
        icon_hex: "#7CC0FF",
        accent: false,
    },
    ActionKeySpec {
        test_id: "tv-kb-search",
        icon: TvIcon::Search,
        icon_hex: "#06111E",
        accent: true,
    },
    ActionKeySpec {
        test_id: "tv-kb-back",
        icon: TvIcon::Back,
        icon_hex: "#CBD5E1",
        accent: false,
    },
];

pub fn tv_search_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-search-root")
        .flex_1()
        .flex_row()
        .px(px(36.0))
        .py(px(28.0))
        .gap(px(30.0))
        .child(fongmi_keyboard_pane(store, focus))
        .child(fongmi_results_pane(store, focus))
}

/// Left Pane: Keyword Display + 6x7 FongMi Remote Keyboard.
fn fongmi_keyboard_pane(store: AppStore, focus: TvFocus) -> impl IntoElement {
    view()
        .test_id("tv-search-keyboard-pane")
        .w(px(424.0))
        .gap(px(16.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(tv_icon(TvIcon::Search, 22.0, "#C084FC"))
                .child(
                    text("全站聚合搜片")
                        .text_size(px(22.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff)),
                ),
        )
        // Keyword Readout Box
        .child(
            view()
                .h(px(54.0))
                .px(px(16.0))
                .rounded(px(12.0))
                .bg(rgb(0x141824))
                .border_1()
                .border_color(rgb(0x28324a))
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        let q = store.search_query.get();
                        if q.is_empty() {
                            "遥控器拼写片名或扫码搜中文...".to_string()
                        } else {
                            q
                        }
                    })
                    .test_id("tv-search-query-display")
                    .text_size(px(19.0))
                    .font_weight(FontWeight::BOLD)
                    .number_of_lines(1)
                    .text_color(move || {
                        if store.search_query.with(String::is_empty) {
                            AdaptiveColor::rgb(0x64748b, 0x64748b)
                        } else {
                            AdaptiveColor::rgb(0x7cc0ff, 0x7cc0ff)
                        }
                    }),
                )
                .child(
                    view()
                        .w(px(3.0))
                        .h(px(22.0))
                        .rounded(px(2.0))
                        .bg(rgb(0x4a9eff)),
                ),
        )
        // Row 0: 6 Vector Icon Action Keys
        .child(
            view()
                .flex_row()
                .gap(px(8.0))
                .children(KB_ACTION_KEYS.iter().enumerate().map(move |(idx, spec)| {
                    let is_focused = move || focus.is(TvZone::SearchKeyboard, idx);
                    let key_ref = tv_focus_ref(is_focused);

                    view()
                        .test_id(spec.test_id)
                        .element_ref(&key_ref)
                        .w(px(64.0))
                        .h(px(50.0))
                        .rounded(px(10.0))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .bg(move || {
                            if is_focused() {
                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                            } else if spec.accent {
                                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                            } else {
                                AdaptiveColor::rgb(0x161c2b, 0x161c2b)
                            }
                        })
                        .border_2()
                        .border_color(move || {
                            if is_focused() {
                                AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                            } else {
                                AdaptiveColor::rgb(0x252f45, 0x252f45)
                            }
                        })
                        .on_press(move || {
                            focus.set_zone(store, TvZone::SearchKeyboard);
                            focus.activate_search_key(store, idx);
                        })
                        .child(dynamic(move || {
                            let color = if is_focused() {
                                "#0B0E14"
                            } else {
                                spec.icon_hex
                            };
                            tv_icon(spec.icon, 20.0, color)
                        }))
                })),
        )
        // Rows 1..=6: 6×6 Alphanumeric Grid (A-Z, 0-9)
        .child(
            view()
                .test_id("tv-search-alnum-grid")
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .children(
                    SEARCH_KB_CHARS
                        .iter()
                        .enumerate()
                        .map(move |(offset, &ch)| {
                            let key_idx = offset + 6;
                            let is_focused = move || focus.is(TvZone::SearchKeyboard, key_idx);
                            let key_ref = tv_focus_ref(is_focused);
                            let label = ch.to_string();

                            view()
                                .test_id(&format!("tv-kb-char-{ch}"))
                                .element_ref(&key_ref)
                                .w(px(64.0))
                                .h(px(50.0))
                                .rounded(px(10.0))
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else {
                                        AdaptiveColor::rgb(0x141926, 0x141926)
                                    }
                                })
                                .border_2()
                                .border_color(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                    } else {
                                        AdaptiveColor::rgb(0x222a3d, 0x222a3d)
                                    }
                                })
                                .on_press(move || {
                                    focus.set_zone(store, TvZone::SearchKeyboard);
                                    focus.activate_search_key(store, key_idx);
                                })
                                .child(
                                    text(label)
                                        .text_size(px(19.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || {
                                            if is_focused() {
                                                AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                            } else {
                                                AdaptiveColor::rgb(0xe2e8f0, 0xe2e8f0)
                                            }
                                        }),
                                )
                        }),
                ),
        )
        .child(
            text("提示：按 → 直达右侧热词与结果，按左上角二维码可手机推送中文片名")
                .text_xs()
                .text_color(rgb(0x64748b)),
        )
}

/// Right Pane: Recent / Hot Keywords + 3-Column Aggregated Results Poster Grid.
fn fongmi_results_pane(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .gap(px(20.0))
            .pb(px(36.0))
            // Search status bar
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        text(move || store.search_status.get())
                            .test_id("tv-search-status")
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0x94a3b8)),
                    )
                    .child(when(store.searching, move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(tv_icon(TvIcon::Refresh, 15.0, "#4A9EFF"))
                            .child(
                                text("并发查询中")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x7cc0ff)),
                            )
                    })),
            )
            // Recent / Hot Search Keyword Chips
            .child(dynamic(move || {
                let history = store.tv_search_history.get();
                if history.is_empty() {
                    return None;
                }
                Some(
                    view()
                        .gap(px(10.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(tv_icon(TvIcon::Sparkles, 16.0, "#7CC0FF"))
                                .child(
                                    text("热门与最近搜索（按 OK 一键聚合搜片）")
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xe2e8f0)),
                                ),
                        )
                        .child(view().flex_row().flex_wrap().gap(px(10.0)).children(
                            history.into_iter().enumerate().map(move |(idx, kw)| {
                                let is_focused = move || focus.is(TvZone::SearchHistory, idx);
                                let chip_ref = tv_focus_ref(is_focused);
                                let kw_press = kw.clone();

                                view()
                                    .test_id(&format!("tv-search-hot-{idx}"))
                                    .element_ref(&chip_ref)
                                    .px(px(18.0))
                                    .py(px(9.0))
                                    .rounded(px(10.0))
                                    .cursor_pointer()
                                    .bg(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x161c2a, 0x161c2a)
                                        }
                                    })
                                    .border_2()
                                    .border_color(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                        } else {
                                            AdaptiveColor::rgb(0x263047, 0x263047)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.search_hist_idx.set(idx);
                                        store.run_aggregate_search(kw_press.clone());
                                        focus.search_res_idx.set(0);
                                        focus.set_zone(store, TvZone::SearchResults);
                                    })
                                    .child(
                                        text(kw)
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || {
                                                if is_focused() {
                                                    AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                                } else {
                                                    AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                                                }
                                            }),
                                    )
                            }),
                        )),
                )
            }))
            // 3-Column Aggregated Poster Results Grid
            .child(dynamic(move || {
                let items = store.search_results.get();
                if items.is_empty() {
                    return view()
                        .py(px(40.0))
                        .items_center()
                        .gap(px(10.0))
                        .child(tv_icon(TvIcon::Vod, 36.0, "#334155"))
                        .child(
                            text("选择上方热门词或左侧拼写后按放大镜搜索")
                                .text_size(px(15.0))
                                .text_color(rgb(0x64748b)),
                        )
                        .into_element();
                }

                let site_names = store.sites.get();
                view()
                    .test_id("tv-search-results-grid")
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    .children(items.into_iter().enumerate().map(move |(idx, vod)| {
                        let sk = vod.site_key.clone();
                        let vid = vod.vod_id.clone();
                        let friendly_site = site_names
                            .iter()
                            .find(|s| s.key == sk)
                            .map(|s| s.name.clone())
                            .unwrap_or_else(|| sk.clone());
                        let tid = format!("tv-search-card-{}-{}", vod.site_key, vod.vod_id);
                        let is_focused = move || focus.is(TvZone::SearchResults, idx);
                        fongmi_poster_card(
                            vod,
                            212.0,
                            286.0,
                            tid,
                            Some(friendly_site),
                            is_focused,
                            move || {
                                focus.search_res_idx.set(idx);
                                store.open_detail(sk.clone(), vid.clone());
                                focus.set_zone(store, TvZone::DetailPreview);
                            },
                        )
                    }))
                    .into_element()
            })),
    )
}
