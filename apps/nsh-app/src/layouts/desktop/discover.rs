//! Desktop Discover view (spec §2.2):
//! - Onboarding empty state with official 3D `brand_logo(72)` and single primary CTA.
//! - Direct horizontal site strip (`site-chip-{key}`) with friendly Chinese names & Refresh.
//! - 16:9 widescreen Hero Spotlight (`C×248`, `R=20`) with dark left scrim & content-hugging actions.
//! - Conditional Continue Watching horizontal row (`desktop-continue-row`, real progress bar, `btn-hero-resume`).
//! - Category underline tabs + responsive 5-col / 6-col `media_poster_card` poster wall.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, brand_logo};
use crate::components::media_art::{
    content_badge, friendly_site, is_site_playable, media_art_frame, media_poster_card_with_menu,
    site_protocol_short,
};
use crate::design::{Motion, Radius, is_store_dark, shortcut_badge, ui_tooltip};
use crate::layouts::desktop::desktop_content_width;
use crate::router::Route;
use crate::state::{AppStore, format_duration_ms};

pub fn discover_view(store: AppStore) -> impl IntoElement {
    let scroll_ref = element_ref();
    store.active_scroll_ref.set(Some(scroll_ref));

    scroll().element_ref(&scroll_ref).flex_1().child(
        view()
            .px(px(24.0))
            .pt(px(80.0))
            .pb(px(32.0))
            .gap(px(20.0))
            .items_center()
            .child(dynamic(move || {
                let content_w = desktop_content_width(store);
                let is_dark = is_store_dark(store);

                if store.active_repo.with(Option::is_none) {
                    return view()
                        .w(px(content_w))
                        .pt(px(80.0))
                        .items_center()
                        .child(
                            view()
                                .max_w(px(560.0))
                                .items_center()
                                .gap(px(16.0))
                                .child(brand_logo(72.0))
                                .child(
                                    text("欢迎使用 Dragonfly（蜻蜓）桌面端")
                                        .text_size(px(28.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("导入 TVBox / CatVod 订阅，或先载入内置测试订阅体验完整点播、聚合搜索与直播。")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    view()
                                        .pt_2()
                                        .flex_row()
                                        .gap(px(12.0))
                                        .child(
                                            button()
                                                .test_id("btn-empty-load-demo")
                                                .h(px(40.0))
                                                .px_5()
                                                .rounded(px(Radius::CONTROL))
                                                .border_curve(BorderCurve::Continuous)
                                                .bg(move || {
                                                    if is_dark {
                                                        theme().primary
                                                    } else {
                                                        theme().accent_foreground
                                                    }
                                                })
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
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
                                                .test_id("btn-empty-open-repo")
                                                .h(px(40.0))
                                                .px_5()
                                                .rounded(px(Radius::CONTROL))
                                                .border_curve(BorderCurve::Continuous)
                                                .bg(move || theme().secondary)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    store.app_push_modal_open.set(false);
                                                    store.repo_modal_open.set(true);
                                                })
                                                .child(
                                                    text("输入订阅链接")
                                                        .text_sm()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().secondary_foreground),
                                                ),
                                        ),
                                ),
                        )
                        .into_element();
                }

                view()
                    .w(px(content_w))
                    .gap(px(14.0))
                    // 1. Direct horizontal site strip (keeps `site-chip-{key}` directly clickable!)
                    .child(site_strip(store, is_dark))
                    // 2. Widescreen 16:9 Cinema Hero Spotlight (proportioned so posters stay visible above the fold!)
                    .child(hero_spotlight(store, content_w, is_dark))
                    // 3. Conditional Continue Watching compact horizontal row
                    .child(continue_watching_row(store, is_dark))
                    // 4. Category underline tabs
                    .child(category_bar(store))
                    // 5. Responsive 2:3 Poster Wall (or actionable fallback when repo has no runnable VOD sites)
                    .child(poster_wall(store, content_w))
                    .into_element()
            })),
    )
}

fn site_strip(store: AppStore, is_dark: bool) -> impl IntoElement {
    dynamic(move || {
        let sites = store.sites.get();
        if sites.is_empty() {
            return None;
        }
        let active_key = store.active_site_key.get();
        let all_sites = sites.clone();
        Some(
            view()
                .h(px(40.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(scroll().horizontal().flex_1().child(
                    view().flex_row().items_center().gap(px(8.0)).children(
                        sites.into_iter().filter(is_site_playable).map(move |site| {
                            let key = site.key.clone();
                            let display = friendly_site(&all_sites, &key);
                            let proto = site_protocol_short(&site);
                            let is_active = active_key.as_deref() == Some(key.as_str());
                            let tid = format!("site-chip-{key}");
                            button()
                                .test_id(&tid)
                                .h(px(34.0))
                                .max_w(px(220.0))
                                .px_3()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .flex_row()
                                .items_center()
                                .overflow_hidden()
                                .rounded(px(Radius::PILL))
                                .border_1()
                                .border_color(move || {
                                    if is_active {
                                        theme().primary.opacity(0.45)
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .bg(move || {
                                    if is_active {
                                        theme().accent
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .hover(|s| s.bg(move || theme().secondary))
                                .cursor_pointer()
                                .transition_colors()
                                .duration(Motion::dur(Motion::DUR_FAST))
                                .on_press(move || store.select_site(key.clone()))
                                .child(is_active.then(|| {
                                    view().flex_shrink_0().child(app_icon(
                                        AppIcon::Shared(TvIcon::Check),
                                        13.0,
                                        IconColors::accent_fg(is_dark),
                                    ))
                                }))
                                .child(
                                    text(display)
                                        .min_w(px(0.0))
                                        .text_xs()
                                        .font_weight(if is_active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .number_of_lines(1)
                                        .text_color(move || {
                                            if is_active {
                                                theme().accent_foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                                .child(view().flex_shrink_0().child(
                                    text(proto).text_xs().number_of_lines(1).text_color(
                                        move || {
                                            if is_active {
                                                theme().accent_foreground.opacity(0.72)
                                            } else {
                                                theme().muted_foreground.opacity(0.7)
                                            }
                                        },
                                    ),
                                ))
                        }),
                    ),
                ))
                .child(
                    button()
                        .accessibility_label("刷新当前站点")
                        .tooltip(ui_tooltip(format!(
                            "刷新当前站点 ({})",
                            shortcut_badge("mod+r")
                        )))
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex_shrink_0()
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .transition_all()
                        .duration(Motion::dur(Motion::DUR_FAST))
                        .ease_bezier(
                            Motion::EASE_OUT_STRONG.0,
                            Motion::EASE_OUT_STRONG.1,
                            Motion::EASE_OUT_STRONG.2,
                            Motion::EASE_OUT_STRONG.3,
                        )
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.scale(0.94).opacity(0.86))
                        .on_press(move || store.refresh_active_site())
                        .child(app_icon(
                            AppIcon::Shared(TvIcon::Refresh),
                            15.0,
                            IconColors::muted(is_dark),
                        )),
                ),
        )
    })
}

fn hero_spotlight(store: AppStore, content_w: f32, is_dark: bool) -> impl IntoElement {
    dynamic(move || {
        let vod = store.poster_items.with(|list| list.first().cloned())?;
        let sk_play = vod.site_key.clone();
        let vid_play = vod.vod_id.clone();
        let sk_detail = vod.site_key.clone();
        let vid_detail = vod.vod_id.clone();
        let title = vod.title.clone();
        let meta = [vod.year.clone().unwrap_or_default(), vod.remarks.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let hero_h = 196.0;

        Some(
            view()
                .relative()
                .w(px(content_w))
                .h(px(hero_h))
                .rounded(px(Radius::DOCK))
                .border_curve(BorderCurve::Continuous)
                .overflow_hidden()
                .border_1()
                .border_color(move || theme().border)
                .bg(rgb(0x0b0e17))
                // Full-bleed widescreen 16:9 cover artwork (falls back gracefully to theatrical SVG)
                .child(view().absolute().inset_0().child(media_art_frame(
                    &title,
                    Some(vod.poster.as_str()),
                    content_w,
                    hero_h,
                    Radius::DOCK,
                    true,
                )))
                // Dark left-to-right gradient scrim for crisp >= 68% contrast on hero typography
                .child(
                    view()
                        .absolute()
                        .inset_0()
                        .bg_linear_to_r()
                        .gradient_from(rgba(0x080a0fe6))
                        .gradient_to(rgba(0x080a0f26)),
                )
                // Content column (capped at ~56% width)
                .child(
                    view()
                        .relative()
                        .h_full()
                        .max_w(px((content_w * 0.56).max(320.0)))
                        .p(px(20.0))
                        .justify_center()
                        .gap(px(8.0))
                        .child(content_badge(
                            "今日放映",
                            AdaptiveColor::new(rgba(0x4a9eff30), rgba(0x4a9eff30)),
                            AdaptiveColor::rgb(0x80c2ff, 0x80c2ff),
                            Some(AdaptiveColor::new(rgba(0x4a9eff66), rgba(0x4a9eff66))),
                            Radius::PILL,
                        ))
                        .child(
                            text(title)
                                .text_size(px(28.0))
                                .line_height(px(34.0))
                                .font_weight(FontWeight::BOLD)
                                .number_of_lines(1)
                                .text_color(white()),
                        )
                        .child(
                            text(meta)
                                .text_sm()
                                .tabular_nums()
                                .number_of_lines(1)
                                .text_color(rgb(0xd4dde9)),
                        )
                        .child(
                            view()
                                .pt_1()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    button()
                                        .test_id("btn-hero-play")
                                        .self_start()
                                        .h(px(38.0))
                                        .px_4()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(move || theme().primary)
                                        .cursor_pointer()
                                        .active(|s| s.opacity(0.86).scale(0.97))
                                        .on_press(move || {
                                            store.quick_play_vod(
                                                sk_play.clone(),
                                                vid_play.clone(),
                                            );
                                        })
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::Play),
                                            15.0,
                                            IconColors::primary_fg(is_dark),
                                        ))
                                        .child(
                                            text("立即播放")
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(move || theme().primary_foreground),
                                        ),
                                )
                                .child({
                                    let solid = store.reduce_transparency.get();
                                    let detail_bg = if solid {
                                        AdaptiveColor::rgb(0x262832, 0x262832)
                                    } else {
                                        AdaptiveColor::new(rgba(0xffffff1f), rgba(0xffffff1f))
                                    };
                                    let detail_border = if solid {
                                        AdaptiveColor::rgb(0x3a3d4c, 0x3a3d4c)
                                    } else {
                                        AdaptiveColor::new(rgba(0xffffff38), rgba(0xffffff38))
                                    };
                                    button()
                                        .h(px(38.0))
                                        .px_4()
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(detail_bg)
                                        .border_1()
                                        .border_color(detail_border)
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_press(move || {
                                            store
                                                .open_detail(sk_detail.clone(), vid_detail.clone());
                                        })
                                        .child(
                                            text("查看详情")
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(white()),
                                        )
                                }),
                        ),
                ),
        )
    })
}

fn continue_watching_row(store: AppStore, is_dark: bool) -> impl IntoElement {
    dynamic(move || {
        let items = store.history_items.get();
        if items.is_empty() {
            return None;
        }
        Some(
            view()
                .test_id("desktop-continue-row")
                .gap(px(8.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text("继续观看")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            button()
                                .on_press(move || {
                                    store.refresh_library();
                                    store.navigate_root(Route::History);
                                })
                                .child(
                                    text("全部记录")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().accent_foreground),
                                ),
                        ),
                )
                .child(
                    scroll().horizontal().child(
                        view().flex_row().gap(px(12.0)).children(
                            items
                                .into_iter()
                                .take(10)
                                .enumerate()
                                .map(move |(idx, hist)| {
                                    let sk = hist.site_key.clone();
                                    let vid = hist.vod_id.clone();
                                    let sk_play = hist.site_key.clone();
                                    let vid_play = hist.vod_id.clone();
                                    let pos = hist.position_ms.max(0) as u64;
                                    let dur = hist.duration_ms.max(0) as u64;
                                    let pct = if dur > 0 {
                                        (pos as f32 / dur as f32).clamp(0.0, 1.0)
                                    } else {
                                        0.0
                                    };
                                    let tid = format!(
                                        "desktop-continue-{}-{}",
                                        hist.site_key, hist.vod_id
                                    );
                                    let play_tid = if idx == 0 {
                                        "btn-hero-resume".to_string()
                                    } else {
                                        format!("desktop-continue-play-{idx}")
                                    };

                                    view()
                                        .test_id(&tid)
                                        .w(px(272.0))
                                        .h(px(74.0))
                                        .p(px(8.0))
                                        .flex_row()
                                        .items_center()
                                        .gap(px(10.0))
                                        .flex_shrink_0()
                                        .rounded(px(Radius::CONTROL))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .cursor_pointer()
                                        .on_press(move || {
                                            store.open_detail(sk.clone(), vid.clone());
                                        })
                                        .child(
                                            view()
                                                .relative()
                                                .w(px(102.0))
                                                .h(px(58.0))
                                                .flex_shrink_0()
                                                .rounded(px(Radius::BADGE))
                                                .border_curve(BorderCurve::Continuous)
                                                .overflow_hidden()
                                                .child(media_art_frame(
                                                    &hist.title,
                                                    hist.poster.as_deref(),
                                                    102.0,
                                                    58.0,
                                                    Radius::BADGE,
                                                    true,
                                                ))
                                                .child((dur > 0).then(|| {
                                                    view()
                                                        .absolute()
                                                        .left_0()
                                                        .right_0()
                                                        .bottom_0()
                                                        .h(px(3.0))
                                                        .bg(rgba(0xffffff38))
                                                        .child(
                                                            view()
                                                                .h_full()
                                                                .w(relative(pct))
                                                                .bg(move || theme().primary),
                                                        )
                                                })),
                                        )
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap(px(3.0))
                                                .child(
                                                    text(hist.title.clone())
                                                        .text_sm()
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
                                                ),
                                        )
                                        .child(
                                            button()
                                                .test_id(&play_tid)
                                                .accessibility_label(format!(
                                                    "继续播放 {}",
                                                    hist.title
                                                ))
                                                .w(px(32.0))
                                                .h(px(32.0))
                                                .flex_shrink_0()
                                                .rounded(px(Radius::PILL))
                                                .bg(move || theme().primary)
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    // R6-HIG-09 + R7-HIG-01: Pure resume intent resolved
                                                    // strictly via `resolve_detail_resume_target`!
                                                    store.quick_play_vod(
                                                        sk_play.clone(),
                                                        vid_play.clone(),
                                                    );
                                                })
                                                .child(app_icon(
                                                    AppIcon::Shared(TvIcon::Play),
                                                    13.0,
                                                    if is_dark { "#06111E" } else { "#FFFFFF" },
                                                )),
                                        )
                                }),
                        ),
                    ),
                ),
        )
    })
}

fn category_bar(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let cats = store.categories.get();
        if cats.is_empty() {
            return None;
        }
        let active_cat = store.active_category_id.get();
        let all_active = active_cat.is_none();
        Some(
            scroll().horizontal().child(
                view()
                    .h(px(40.0))
                    .flex_row()
                    .items_center()
                    .gap(px(16.0))
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(cat_tab(
                        "cat-tab-all",
                        "全部推荐",
                        all_active,
                        move || {
                            store.select_category(None);
                        },
                    ))
                    .children(cats.into_iter().map(move |cat| {
                        let tid_val = cat.type_id.clone();
                        let label = cat.type_name.clone();
                        let selected = active_cat.as_deref() == Some(tid_val.as_str());
                        let test_id = format!("cat-tab-{tid_val}");
                        cat_tab(&test_id, label, selected, move || {
                            store.select_category(Some(tid_val.clone()));
                        })
                    })),
            ),
        )
    })
}

fn cat_tab<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    label: L,
    selected: bool,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .test_id(tid)
        .h(px(40.0))
        .px_1()
        .justify_between()
        .items_center()
        .cursor_pointer()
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

fn poster_wall(store: AppStore, content_w: f32) -> impl IntoElement {
    dynamic(move || {
        let items = store.poster_items.get();
        let gap_x = 16.0;
        let cols = ((content_w + gap_x) / 176.0).floor().clamp(2.0, 8.0) as usize;
        let card_w = ((content_w - gap_x * (cols as f32 - 1.0)) / cols as f32).floor();

        if items.is_empty() {
            if store.discover_loading.get() || store.loading.get() {
                let reduced = reduce_motion();
                return Some(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(gap_x))
                        .children((0..cols.max(5)).map(move |_| {
                            let skel = view()
                                .w(px(card_w))
                                .gap(px(8.0))
                                .child(
                                    view()
                                        .w(px(card_w))
                                        .h(px((card_w * 1.5).round()))
                                        .rounded(px(Radius::CARD))
                                        .bg(move || theme().muted),
                                )
                                .child(
                                    view()
                                        .h(px(14.0))
                                        .w(px(card_w * 0.72))
                                        .rounded(px(4.0))
                                        .bg(move || theme().muted),
                                );
                            if reduced { skel } else { skel.animate_pulse() }
                        }))
                        .into_element(),
                );
            }
            let no_runnable_site = store.active_site_key.with(Option::is_none);
            let load_err = store.discover_load_error.get();
            let has_load_err = load_err.is_some();
            return Some(
                view()
                    .py_8()
                    .px_6()
                    .items_center()
                    .gap_3()
                    .rounded(px(Radius::CARD))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(if no_runnable_site {
                            "当前订阅仓不包含可直接运行的 CMS / QuickJS / T4 点播源（可能均为安卓 JAR 源或纯直播源）".to_string()
                        } else if let Some(err) = load_err.clone() {
                            format!("片单加载失败：{err}")
                        } else {
                            "当前分类暂无影片".to_string()
                        })
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .child(if no_runnable_site {
                                button()
                                    .h(px(36.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().primary)
                                    .on_press(move || store.navigate_root(Route::Live))
                                    .child(
                                        text("前往电视直播")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().primary_foreground),
                                    )
                            } else {
                                button()
                                    .test_id(if has_load_err {
                                        "desktop-discover-retry-load"
                                    } else {
                                        "desktop-discover-back-all"
                                    })
                                    .h(px(36.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .on_press(move || {
                                        if has_load_err {
                                            // R2-HIG-14: Retry the exact failed category & site instead of wiping category to home
                                            store.retry_discover_load();
                                        } else {
                                            store.select_category(None);
                                        }
                                    })
                                    .child(
                                        text(if has_load_err {
                                            "重新加载"
                                        } else {
                                            "返回全部推荐"
                                        })
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || theme().secondary_foreground),
                                    )
                            })
                            .child(
                                (has_load_err
                                    && (store.active_category_id.with(Option::is_some)
                                        || store.failed_discover_category.with(Option::is_some)))
                                    .then(|| {
                                        button()
                                            .test_id("desktop-discover-back-all")
                                            .h(px(36.0))
                                            .px_4()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .on_press(move || store.select_category(None))
                                            .child(
                                                text("全部推荐")
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        theme().secondary_foreground
                                                    }),
                                            )
                                    }),
                            )
                            .child(no_runnable_site.then(|| {
                                button()
                                    .h(px(36.0))
                                    .px_4()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(Radius::CONTROL))
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .on_press(move || {
                                        store.app_push_modal_open.set(false);
                                        store.repo_modal_open.set(true);
                                    })
                                    .child(
                                        text("更换订阅源")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .number_of_lines(1)
                                            .text_color(move || theme().secondary_foreground),
                                    )
                            })),
                    )
                    .into_element(),
            );
        }

        let reduce_tx = store.reduce_transparency.get();
        let sites = store.sites.get();
        let has_more = store.category_has_more.get();
        let page = store.category_page.get();
        Some(
            view()
                .gap(px(16.0))
                .child(view().flex_row().flex_wrap().gap(px(gap_x)).children(
                    items.into_iter().map(move |vod| {
                        let tid = format!("vod-card-{}", vod.vod_id);
                        media_poster_card_with_menu(
                            store,
                            vod,
                            &sites,
                            tid,
                            card_w,
                            Radius::CARD,
                            false,
                            reduce_tx,
                            false,
                            move |site_key, vod_id| {
                                store.open_detail(site_key, vod_id);
                            },
                        )
                    }),
                ))
                .child(has_more.then(|| {
                    view().items_center().pt_2().child(
                        button()
                            .test_id("btn-load-more-posters")
                            .h(px(38.0))
                            .px_5()
                            .rounded(px(Radius::CONTROL))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || store.load_next_category_page())
                            .child(
                                text(format!("加载更多（第 {} 页）", page + 1))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    )
                }))
                .into_element(),
        )
    })
}
