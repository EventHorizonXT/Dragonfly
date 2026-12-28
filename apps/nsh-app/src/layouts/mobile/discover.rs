//! Mobile Discover view (spec §3.2):
//! - Header: 3D `brand_logo(32)` + "发现" + friendly Site Picker trigger + Repo folder button.
//! - Full-bleed 16:9 Hero carousel with content-hugging `"精选推荐"` badge & `"立即播放"` CTA.
//! - Conditional Continue Watching horizontal row (`mobile-continue-row`, real progress bar, `mobile-hero-resume`).
//! - Category underline tabs + 2/3 col density toggle (`mobile-grid-density`).
//! - Responsive 2/3-col `media_poster_card` grid (zero single-char placeholders, zero stretched pills!).

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo};
use crate::components::media_art::{
    content_badge, friendly_site, is_site_playable, media_art_frame, media_poster_card_with_menu,
    site_protocol_label,
};
use crate::design::{
    GlassConfig, GlassKind, Radius, apply_liquid_glass, hit_slop_touch, is_store_dark,
};
use crate::layouts::mobile::is_ipad_top_tabs_layout;
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_discover_view(store: AppStore) -> impl IntoElement {
    let win_w = signal(390.0f32);
    let scroll_ref = element_ref();
    store.active_scroll_ref.set(Some(scroll_ref));

    scroll()
        .element_ref(&scroll_ref)
        .flex_1()
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            if w > 120.0 {
                win_w.set(w);
            }
        })
        .child(dynamic(move || {
            let top_inset = safe_area().top.0;
            let bottom_inset = safe_area().bottom.0;
            let w = win_w.get().max(280.0);
            let h = store.window_height.get().max(280.0);
            let is_ipad_tabs = is_ipad_top_tabs_layout(w, h);
            let is_tablet = is_ipad_tabs;
            let content_w = if is_tablet { w.min(1180.0) } else { w };
            let side_pad = if is_tablet {
                ((w - content_w) * 0.5).max(24.0).floor()
            } else {
                16.0
            };
            let is_dark = is_store_dark(store);
            // Reserve top clearance on portrait iPad (<960pt) so centered floating top tabs NEVER overlap header pills!
            let top_pad = top_inset
                + if is_ipad_tabs && w < 960.0 {
                    62.0
                } else if is_ipad_tabs {
                    7.0
                } else {
                    4.0
                };

            view()
                .pt(px(top_pad))
                .pb(px(bottom_inset
                    + if is_ipad_tabs {
                        28.0
                    } else {
                        12.0 + 64.0 + 20.0
                    }))
                .gap(px(16.0))
                // 1. Header bar (h=52)
                .child(
                    view()
                        .h(px(52.0))
                        .px(px(side_pad))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(brand_logo(32.0))
                                .child(
                                    text("发现")
                                        .text_size(px(24.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(dynamic(move || {
                                    let sites = store.sites.get();
                                    let active_key = store.active_site_key.get();
                                    if sites.is_empty() {
                                        return view().into_element();
                                    }
                                    let label = active_key
                                        .as_deref()
                                        .map(|k| friendly_site(&sites, k))
                                        .unwrap_or_else(|| "切换站点".to_string());
                                    button()
                                        .test_id("mobile-site-picker")
                                        .accessibility_label(format!("切换站点：{label}"))
                                        .h(px(44.0))
                                        .max_w(px(164.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.0))
                                        .overflow_hidden()
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .on_press(move || store.mobile_site_picker_open.set(true))
                                        .child(
                                            text(label)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(view().flex_shrink_0().child(app_icon(
                                            AppIcon::ChevronDown,
                                            14.0,
                                            IconColors::muted(is_dark),
                                        )))
                                        .into_element()
                                }))
                                .child(
                                    button()
                                        .test_id("mobile-btn-repo")
                                        .accessibility_label("管理订阅仓库")
                                        .w(px(44.0))
                                        .h(px(44.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || {
                                            store.app_push_modal_open.set(false);
                                            store.repo_modal_open.set(true);
                                        })
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::Folder),
                                            18.0,
                                            IconColors::fg(is_dark),
                                        )),
                                ),
                        ),
                )
                // 2. Empty Onboarding State
                .child(when(
                    move || store.active_repo.with(Option::is_none),
                    move || {
                        view()
                            .px(px(24.0))
                            .pt(px(56.0))
                            .items_center()
                            .gap(px(14.0))
                            .child(brand_logo(64.0))
                            .child(
                                text("欢迎使用 Dragonfly（蜻蜓）移动端")
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text("导入 TVBox / CatVod 订阅，或载入测试源立即体验点播与直播。")
                                    .text_sm()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .pt_2()
                                    .flex_row()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap(px(12.0))
                                    .child(
                                        button()
                                            .test_id("mobile-btn-load-demo")
                                            .self_start()
                                            .h(px(44.0))
                                            .px_5()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || {
                                                if is_dark {
                                                    theme().primary
                                                } else {
                                                    theme().accent_foreground
                                                }
                                            })
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || store.load_demo_subscription())
                                            .child(
                                                text("载入测试订阅")
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || {
                                                        if is_dark {
                                                            theme().primary_foreground
                                                        } else {
                                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                        }
                                                    }),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("mobile-btn-open-repo")
                                            .self_start()
                                            .h(px(44.0))
                                            .px_5()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.app_push_modal_open.set(false);
                                                store.repo_modal_open.set(true);
                                            })
                                            .child(
                                                text("输入订阅链接")
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().foreground),
                                            ),
                                    ),
                            )
                    },
                ))
                // 3. Responsive 16:9 Hero banner (full-bleed on phone, framed showcase card on iPad)
                .child(dynamic(move || {
                    if store.active_repo.with(Option::is_none) {
                        return None;
                    }
                    let vod = store.poster_items.with(|l| l.first().cloned())?;
                    let sk = vod.site_key.clone();
                    let vid = vod.vod_id.clone();
                    let sk_play = vod.site_key.clone();
                    let vid_play = vod.vod_id.clone();
                    let hero_w = if is_tablet {
                        (w - side_pad * 2.0).max(280.0)
                    } else {
                        w
                    };
                    let hero_h = if is_tablet {
                        (hero_w * 0.22).clamp(196.0, 224.0).round()
                    } else {
                        (w * 0.48).clamp(176.0, 212.0).round()
                    };
                    let hero_r = if is_tablet { Radius::MODAL } else { 0.0 };
                    let meta = [vod.year.clone().unwrap_or_default(), vod.remarks.clone()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");

                    let banner = view()
                        .relative()
                        .w(px(hero_w))
                        .h(px(hero_h))
                        .rounded(px(hero_r))
                        .overflow_hidden()
                        .bg(rgb(0x0b0e17))
                        .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                        .child(view().absolute().inset_0().child(media_art_frame(
                            &vod.title,
                            Some(vod.poster.as_str()),
                            hero_w,
                            hero_h,
                            hero_r,
                            true,
                        )))
                        .child(
                            view()
                                .absolute()
                                .inset_0()
                                .bg_linear_to_b()
                                .gradient_from(rgba(0x080a0f22))
                                .gradient_to(rgba(0x080a0feb)),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(if is_tablet { 24.0 } else { 16.0 }))
                                .right(px(if is_tablet { 24.0 } else { 16.0 }))
                                .bottom(px(if is_tablet { 20.0 } else { 14.0 }))
                                .items_start()
                                .gap(px(6.0))
                                .child(content_badge(
                                    "精选推荐",
                                    AdaptiveColor::new(rgba(0x4a9eff33), rgba(0x4a9eff33)),
                                    AdaptiveColor::rgb(0x80c2ff, 0x80c2ff),
                                    Some(AdaptiveColor::new(rgba(0x4a9eff66), rgba(0x4a9eff66))),
                                    Radius::PILL,
                                ))
                                .child(
                                    text(vod.title)
                                        .text_size(px(if is_tablet { 32.0 } else { 26.0 }))
                                        .line_height(px(if is_tablet { 38.0 } else { 32.0 }))
                                        .font_weight(FontWeight::BOLD)
                                        .number_of_lines(2)
                                        .text_color(white()),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(12.0))
                                        .child(
                                            button()
                                                .test_id("mobile-hero-play")
                                                .self_start()
                                                .h(px(44.0))
                                                .px_4()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .rounded(px(Radius::PILL))
                                                .bg(move || theme().primary)
                                                .active(|s| s.opacity(0.86).scale(0.97))
                                                .on_press(move || {
                                                    store.quick_play_vod(
                                                        sk_play.clone(),
                                                        vid_play.clone(),
                                                    );
                                                })
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::Play),
                                                    14.0,
                                                    IconColors::primary_fg(is_dark),
                                                ))
                                                .child(
                                                    text("立即播放")
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            theme().primary_foreground
                                                        }),
                                                ),
                                        )
                                        .child((!meta.is_empty()).then(|| {
                                            text(meta)
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(rgb(0xd4d4dc))
                                        })),
                                ),
                        );

                    Some(if is_tablet {
                        view()
                            .px(px(side_pad))
                            .child(banner.border_1().border_color(rgba(0xffffff1c)))
                    } else {
                        banner
                    })
                }))
                // 4. Conditional Continue Watching horizontal row
                .child(dynamic(move || {
                    let items = store.history_items.get();
                    if items.is_empty() {
                        return None;
                    }
                    let cw_w = if is_tablet { 192.0 } else { 160.0 };
                    let cw_h = if is_tablet { 108.0 } else { 90.0 };
                    Some(
                        view()
                            .test_id("mobile-continue-row")
                            .gap(px(10.0))
                            .child(
                                view()
                                    .px(px(side_pad))
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        text("继续观看")
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        button()
                                            .min_h(px(44.0))
                                            .px_2()
                                            .items_center()
                                            .justify_center()
                                            .on_press(move || {
                                                store.refresh_library();
                                                store.navigate_root(Route::History);
                                            })
                                            .child(
                                                text("全部")
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().accent_foreground),
                                            ),
                                    ),
                            )
                            .child(scroll().horizontal().child(
                                view().px(px(side_pad)).flex_row().gap(px(12.0)).children(
                                    items.into_iter().take(10).enumerate().map(
                                        move |(idx, hist)| {
                                            let sk = hist.site_key.clone();
                                            let vid = hist.vod_id.clone();
                                            let sk_p = hist.site_key.clone();
                                            let vid_p = hist.vod_id.clone();
                                            let pos = hist.position_ms.max(0) as u64;
                                            let dur = hist.duration_ms.max(0) as u64;
                                            let pct = if dur > 0 {
                                                (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                            } else {
                                                0.0
                                            };
                                            let tid = format!(
                                                "mobile-continue-{}-{}",
                                                hist.site_key, hist.vod_id
                                            );
                                            let play_tid = if idx == 0 {
                                                "mobile-hero-resume".to_string()
                                            } else {
                                                format!("mobile-continue-play-{idx}")
                                            };
                                            view()
                                                .test_id(&tid)
                                                .w(px(cw_w))
                                                .gap(px(5.0))
                                                .flex_shrink_0()
                                                .on_press(move || {
                                                    store.open_detail(sk.clone(), vid.clone())
                                                })
                                                .child(
                                                    view()
                                                        .relative()
                                                        .w(px(cw_w))
                                                        .h(px(cw_h))
                                                        .rounded(px(Radius::CONTROL))
                                                        .overflow_hidden()
                                                        .child(media_art_frame(
                                                            &hist.title,
                                                            hist.poster.as_deref(),
                                                            cw_w,
                                                            cw_h,
                                                            Radius::CONTROL,
                                                            true,
                                                        ))
                                                        .child(
                                                            button()
                                                                .test_id(&play_tid)
                                                                .accessibility_label(format!(
                                                                    "继续播放 {}",
                                                                    hist.title
                                                                ))
                                                                .absolute()
                                                                .right(px(4.0))
                                                                .bottom(px(6.0))
                                                                .w(px(44.0))
                                                                .h(px(44.0))
                                                                .rounded(px(Radius::PILL))
                                                                .bg(AdaptiveColor::TRANSPARENT)
                                                                .items_center()
                                                                .justify_center()
                                                                .on_press(move || {
                                                                    if sk_p == "local_file" {
                                                                        store.open_detail(
                                                                            sk_p.clone(),
                                                                            vid_p.clone(),
                                                                        );
                                                                    } else {
                                                                        // R6-HIG-09 + R7-HIG-01: Resolve resume target strictly in `open_detail`!
                                                                        store.quick_play_vod(
                                                                            sk_p.clone(),
                                                                            vid_p.clone(),
                                                                        );
                                                                    }
                                                                })
                                                                .child(
                                                                    view()
                                                                        .w(px(30.0))
                                                                        .h(px(30.0))
                                                                        .rounded(px(Radius::PILL))
                                                                        .bg(rgb(0x4a9eff))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(app_icon(
                                                                            AppIcon::Shared(
                                                                                TvIcon::Play,
                                                                            ),
                                                                            13.0,
                                                                            "#06111E",
                                                                        )),
                                                                ),
                                                        )
                                                        .child((dur > 0).then(|| {
                                                            view()
                                                                .absolute()
                                                                .left_0()
                                                                .right_0()
                                                                .bottom_0()
                                                                .h(px(4.0))
                                                                .bg(rgba(0xffffff38))
                                                                .child(
                                                                    view()
                                                                        .h_full()
                                                                        .w(relative(pct))
                                                                        .bg(rgb(0x4a9eff)),
                                                                )
                                                        })),
                                                )
                                                .child(
                                                    text(hist.title)
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .number_of_lines(1)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    text(format!(
                                                        "{} · {}",
                                                        hist.episode_name,
                                                        format_duration_ms(pos)
                                                    ))
                                                    .text_xs()
                                                    .tabular_nums()
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().muted_foreground),
                                                )
                                        },
                                    ),
                                ),
                            )),
                    )
                }))
                // 5. Category chips + 2/3 col density toggle
                .child(dynamic(move || {
                    let cats = store.categories.get();
                    if cats.is_empty() {
                        return None;
                    }
                    let active = store.active_category_id.get();
                    let all_selected = active.is_none();
                    let cols = store.mobile_grid_cols.get();
                    Some(
                        view()
                            .h(px(48.0))
                            .px(px(side_pad))
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                scroll().horizontal().flex_1().child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(14.0))
                                        .child(mobile_cat_tab(
                                            "mobile-cat-all",
                                            "全部",
                                            all_selected,
                                            move || store.select_category(None),
                                        ))
                                        .children(cats.into_iter().map(move |c| {
                                            let tid = c.type_id.clone();
                                            let selected = active.as_deref() == Some(tid.as_str());
                                            mobile_cat_tab(
                                                &format!("mobile-cat-{tid}"),
                                                c.type_name,
                                                selected,
                                                move || store.select_category(Some(tid.clone())),
                                            )
                                        })),
                                ),
                            )
                            .child(
                                button()
                                    .test_id("mobile-grid-density")
                                    .accessibility_label(if cols == 3 {
                                        "切换为双列"
                                    } else {
                                        "切换为三列"
                                    })
                                    .w(px(44.0))
                                    .h(px(44.0))
                                    .flex_shrink_0()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .items_center()
                                    .justify_center()
                                    .on_press(move || {
                                        store
                                            .mobile_grid_cols
                                            .update(|c| *c = if *c == 3 { 2 } else { 3 });
                                    })
                                    .child(app_icon(
                                        if cols == 3 {
                                            AppIcon::Grid3
                                        } else {
                                            AppIcon::Grid2
                                        },
                                        18.0,
                                        IconColors::fg(is_dark),
                                    )),
                            ),
                    )
                }))
                // 6. Responsive phone (2/3-col) & iPad (4-6-col) poster wall (with loading skeleton & empty/retry fallback)
                .child(dynamic(move || {
                    let items = store.poster_items.get();
                    let u = (w - side_pad * 2.0).max(240.0);
                    let gap = if is_tablet { 16.0 } else { 12.0 };
                    let cols = if u < 280.0 {
                        1
                    } else if is_tablet {
                        let base = ((u / 188.0).floor() as usize).clamp(4, 6);
                        if store.mobile_grid_cols.get() == 3 {
                            (base + 1).min(6)
                        } else {
                            base
                        }
                    } else {
                        store.mobile_grid_cols.get().clamp(2, 3)
                    };
                    let card_w = ((u - gap * (cols as f32 - 1.0)) / cols as f32).floor();

                    if items.is_empty() {
                        if store.active_repo.with(Option::is_none) {
                            return None;
                        }
                        let sites = store.sites.get();
                        let active_key = store.active_site_key.get();
                        let site_label = active_key
                            .as_deref()
                            .map(|k| friendly_site(&sites, k))
                            .unwrap_or_else(|| "当前数据源".to_string());

                        let load_err = store.discover_load_error.get();
                        if store.discover_loading.get() || store.loading.get() {
                            let reduced = reduce_motion();
                            let skel_count = (cols * 2).max(4);
                            return Some(
                                view()
                                    .test_id("mobile-discover-loading")
                                    .px(px(side_pad))
                                    .gap(px(14.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px(px(14.0))
                                            .py(px(10.0))
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                text(format!("正在加载「{site_label}」片单..."))
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap(px(gap))
                                            .children((0..skel_count).map(move |_| {
                                                let skel = view()
                                                    .w(px(card_w))
                                                    .gap(px(6.0))
                                                    .child(
                                                        view()
                                                            .w(px(card_w))
                                                            .h(px((card_w * 1.48).round()))
                                                            .rounded(px(Radius::CONTROL))
                                                            .bg(move || theme().muted),
                                                    )
                                                    .child(
                                                        view()
                                                            .h(px(12.0))
                                                            .w(px((card_w * 0.74).round()))
                                                            .rounded(px(4.0))
                                                            .bg(move || theme().muted),
                                                    );
                                                if reduced { skel } else { skel.animate_pulse() }
                                            })),
                                    ),
                            );
                        }

                        let no_runnable_site = active_key.is_none();
                        return Some(
                            view()
                                .test_id("mobile-discover-empty")
                                .px(px(side_pad))
                                .pt(px(12.0))
                                .child(
                                    view()
                                        .p(px(20.0))
                                        .items_center()
                                        .gap(px(12.0))
                                        .rounded(px(Radius::CARD))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .child(
                                            text(if no_runnable_site {
                                                "当前订阅仓暂无可直接运行的点播数据源".to_string()
                                            } else if load_err.is_some() {
                                                format!("「{site_label}」加载失败")
                                            } else {
                                                format!("「{site_label}」暂无可加载片单")
                                            })
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(if no_runnable_site {
                                                "可前往直播频道观看，或在订阅管理中导入其他配置。".to_string()
                                            } else if let Some(err) = load_err {
                                                err
                                            } else {
                                                "源站可能暂时超时或无推荐列表，可尝试重新加载或切换其他数据源。".to_string()
                                            })
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            view()
                                                .pt(px(4.0))
                                                .flex_row()
                                                .flex_wrap()
                                                .justify_center()
                                                .gap(px(10.0))
                                                .child(if no_runnable_site {
                                                    button()
                                                        .test_id("mobile-discover-go-live")
                                                        .hit_slop(hit_slop_touch())
                                                        .h(px(44.0))
                                                        .px_4()
                                                        .rounded(px(Radius::CONTROL))
                                                        .bg(move || theme().primary)
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            store.navigate_root(Route::Live)
                                                        })
                                                        .child(
                                                            text("前往电视直播")
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().primary_foreground
                                                                }),
                                                        )
                                                } else {
                                                    button()
                                                        .test_id("mobile-discover-retry")
                                                        .hit_slop(hit_slop_touch())
                                                        .h(px(44.0))
                                                        .px_4()
                                                        .rounded(px(Radius::CONTROL))
                                                        .bg(move || theme().primary)
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            store.refresh_active_site()
                                                        })
                                                        .child(
                                                            text("重新加载")
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().primary_foreground
                                                                }),
                                                        )
                                                })
                                                .child(
                                                    button()
                                                        .test_id("mobile-discover-switch-site")
                                                        .hit_slop(hit_slop_touch())
                                                        .h(px(44.0))
                                                        .px_4()
                                                        .rounded(px(Radius::CONTROL))
                                                        .bg(move || theme().secondary)
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(move || {
                                                            if no_runnable_site {
                                                                store
                                                                    .app_push_modal_open
                                                                    .set(false);
                                                                store.repo_modal_open.set(true);
                                                            } else {
                                                                store
                                                                    .mobile_site_picker_open
                                                                    .set(true);
                                                            }
                                                        })
                                                        .child(
                                                            text(if no_runnable_site {
                                                                "管理订阅源"
                                                            } else {
                                                                "切换数据源"
                                                            })
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                theme().secondary_foreground
                                                            }),
                                                        ),
                                                ),
                                        ),
                                ),
                        );
                    }

                    let reduce_tx = store.reduce_transparency.get();
                    let sites = store.sites.get();

                    let has_more = store.category_has_more.get();
                    let active_cat = store.active_category_id.get();
                    let page = store.category_page.get();

                    Some(
                        view()
                            .gap(px(14.0))
                            .child(
                                view()
                                    .px(px(side_pad))
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(gap))
                                    .children(items.into_iter().map(move |vod| {
                                        let tid = format!("mobile-vod-{}", vod.vod_id);
                                        media_poster_card_with_menu(
                                            store,
                                            vod,
                                            &sites,
                                            tid,
                                            card_w,
                                            Radius::CONTROL,
                                            false,
                                            reduce_tx,
                                            false,
                                            move |sk, vid| store.open_detail(sk, vid),
                                        )
                                    })),
                            )
                            .child((active_cat.is_some() && has_more).then(|| {
                                view().px(px(16.0)).items_center().child(
                                    button()
                                        .test_id("mobile-btn-load-more")
                                        .h(px(44.0))
                                        .px(px(24.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || store.load_next_category_page())
                                        .child(
                                            text(format!("加载更多（第 {} 页）", page + 1))
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                            })),
                    )
                }))
        }))
}

fn mobile_cat_tab<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    label: L,
    selected: bool,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .test_id(tid)
        .selected(selected)
        .min_w(px(44.0))
        .h(px(44.0))
        .px_2()
        .justify_between()
        .items_center()
        .on_press(on_press)
        .child(view().h(px(2.0)))
        .child(
            text(label)
                .text_sm()
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(move || {
                    if selected {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
        .child(
            view()
                .w_full()
                .h(px(2.0))
                .rounded(px(Radius::PILL))
                .bg(move || {
                    if selected {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                }),
        )
}

/// Bottom sheet displaying all sites with friendly Chinese names, protocols, and checkmarks.
pub fn mobile_site_picker_sheet(store: AppStore) -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(70)
        .bg(rgba(0x00000066))
        .justify_end()
        .items_center()
        .on_press(move || store.mobile_site_picker_open.set(false))
        .child(dynamic(move || {
            let cfg = GlassConfig::from_store(store);
            let is_dark = cfg.is_dark;
            let sites = store.sites.get();
            let active_key = store.active_site_key.get();
            let bottom_inset = safe_area().bottom.0;
            let win_h = store.window_height.get().max(280.0);
            let sheet_max_h = (win_h - 40.0).clamp(240.0, 460.0);
            let list_max_h = (sheet_max_h - 104.0).max(140.0);

            let sheet = view()
                .w_full()
                .max_w(px(560.0))
                .max_h(px(sheet_max_h))
                .px(px(16.0))
                .pt(px(14.0))
                .pb(px(bottom_inset + 16.0))
                .gap(px(10.0))
                .rounded_t(px(Radius::MODAL))
                .on_press(|| {})
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text("切换首页数据源")
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            button()
                                .accessibility_label("关闭")
                                .w(px(44.0))
                                .h(px(44.0))
                                .rounded(px(Radius::PILL))
                                .bg(move || theme().secondary)
                                .items_center()
                                .justify_center()
                                .on_press(move || store.mobile_site_picker_open.set(false))
                                .child(app_icon(AppIcon::Close, 16.0, IconColors::fg(is_dark))),
                        ),
                )
                .child(
                    scroll()
                        .max_h(px(list_max_h))
                        .child(view().gap_2().children(sites.clone().into_iter().map(
                            move |site| {
                                let key = site.key.clone();
                                let display = friendly_site(&sites, &key);
                                let proto = site_protocol_label(&site);
                                let supported = is_site_playable(&site);
                                let selected = active_key.as_deref() == Some(key.as_str());
                                button()
                                    .test_id(&format!("mobile-site-{key}"))
                                    .disabled(!supported)
                                    .h(px(52.0))
                                    .px_4()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || {
                                        if selected {
                                            theme().accent
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if selected {
                                            theme().primary.opacity(0.5)
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .opacity(if supported { 1.0 } else { 0.45 })
                                    .on_press(move || {
                                        store.mobile_site_picker_open.set(false);
                                        store.set_home_site(key.clone());
                                    })
                                    .child(
                                        view()
                                            .gap(px(2.0))
                                            .child(
                                                text(display)
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || {
                                                        if selected {
                                                            theme().accent_foreground
                                                        } else {
                                                            theme().card_foreground
                                                        }
                                                    }),
                                            )
                                            .child(
                                                text(proto)
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(if selected {
                                        app_icon(
                                            AppIcon::Shared(TvIcon::Check),
                                            16.0,
                                            IconColors::primary(is_dark),
                                        )
                                        .into_element()
                                    } else if !supported {
                                        text("需连安卓局域网桥")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground)
                                            .into_element()
                                    } else {
                                        view().into_element()
                                    })
                            },
                        ))),
                );

            apply_liquid_glass(sheet, GlassKind::Modal, cfg)
        }))
}
