//! TV Discover view: asymmetric 2-column Editorial Hero Stage, horizontal category rail,
//! and 4-column flat zero-blur poster grid with unmistakable D-Pad focus outlines.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    Radius, Spacing, StatusBadgeKind, apply_flat_tv_surface, status_badge, surface_elevated,
};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone};

pub fn tv_discover_view(store: AppStore, focus: TvFocus) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p(px(Spacing::TV_SAFE))
            .gap(px(Spacing::XXL))
            .child(when(
                move || store.active_repo.with(Option::is_none),
                move || {
                    let f_load = move || {
                        focus.zone.get() == TvZone::Hero && focus.hero_idx.get() == 0
                    };
                    let f_repo = move || {
                        focus.zone.get() == TvZone::Hero && focus.hero_idx.get() == 1
                    };
                    view()
                        .p(px(Spacing::TV_SAFE))
                        .gap(px(Spacing::XL))
                        .rounded(px(Radius::DOCK))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            text("欢迎进入 Dragonfly（蜻蜓）TV 大屏影院")
                                .text_size(px(34.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("全程支持遥控器方向键、确认、返回、菜单 (M) 与数字键直达换台。零模糊纯平面高对比渲染。")
                                .text_base()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap(px(Spacing::LG))
                                .child(
                                    button()
                                        .test_id("tv-btn-load-demo")
                                        .px_6()
                                        .py_3()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().primary)
                                        .outline(px(2.5))
                                        .outline_color(move || {
                                            if f_load() {
                                                theme().foreground
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .outline_offset(px(4.0))
                                        .on_press(move || store.load_demo_subscription())
                                        .child(
                                            text("载入测试订阅")
                                                .text_base()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || theme().primary_foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("tv-btn-open-repo")
                                        .px_6()
                                        .py_3()
                                        .rounded(px(Radius::CONTROL))
                                        .bg(move || theme().secondary)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .outline(px(2.5))
                                        .outline_color(move || {
                                            if f_repo() {
                                                theme().primary
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .outline_offset(px(4.0))
                                        .on_press(move || store.repo_modal_open.set(true))
                                        .child(
                                            text("配置订阅仓库")
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                ),
                        )
                },
            ))
            .child(
                // Asymmetric 2-column Editorial Hero Stage
                dynamic(move || {
                    if store.active_repo.with(Option::is_none) {
                        return None;
                    }
                    let vod = store.poster_items.with(|l| l.first().cloned())?;
                    let hero_focused = focus.zone.get() == TvZone::Hero;
                    let cta_idx = focus.hero_idx.get();
                    let sk_play = vod.site_key.clone();
                    let vid_play = vod.vod_id.clone();
                    let sk_detail = vod.site_key.clone();
                    let vid_detail = vod.vod_id.clone();
                    let initial = vod.title.chars().next().unwrap_or('影').to_string();
                    let meta = [vod.year.clone().unwrap_or_default(), vod.remarks.clone()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let live_epg = store
                        .live_epg_current
                        .with(|p| p.as_ref().map(|e| e.title.clone()))
                        .unwrap_or_else(|| "按直播切换频道与 EPG".to_string());

                    Some(
                        view()
                            .flex_row()
                            .gap(px(Spacing::XL))
                            .child(
                                // Left editorial hero column
                                view()
                                    .flex_1()
                                    .p(px(Spacing::XXL))
                                    .gap(px(Spacing::LG))
                                    .justify_between()
                                    .rounded(px(Radius::DOCK))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        view()
                                            .gap(px(Spacing::SM))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(Spacing::SM))
                                                    .child(status_badge(StatusBadgeKind::Quality(
                                                        "TV 精选放映".to_string(),
                                                    )))
                                                    .child(
                                                        text(meta)
                                                            .text_sm()
                                                            .tabular_nums()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                text(vod.title)
                                                    .text_size(px(36.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().foreground),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap(px(Spacing::MD))
                                            .child(
                                                button()
                                                    .test_id("tv-hero-play")
                                                    .px_6()
                                                    .py_3()
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().primary)
                                                    .outline(px(2.5))
                                                    .outline_color(move || {
                                                        if hero_focused && cta_idx == 0 {
                                                            theme().foreground
                                                        } else {
                                                            AdaptiveColor::TRANSPARENT
                                                        }
                                                    })
                                                    .outline_offset(px(4.0))
                                                    .on_press(move || {
                                                        store.open_detail(
                                                            sk_play.clone(),
                                                            vid_play.clone(),
                                                        );
                                                        focus.set_zone(
                                                            store,
                                                            TvZone::DetailEpisodes,
                                                        );
                                                    })
                                                    .child(
                                                        text("立即播放")
                                                            .text_base()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(move || {
                                                                theme().primary_foreground
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .test_id("tv-hero-detail")
                                                    .px_6()
                                                    .py_3()
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .outline(px(2.5))
                                                    .outline_color(move || {
                                                        if hero_focused && cta_idx == 1 {
                                                            theme().primary
                                                        } else {
                                                            AdaptiveColor::TRANSPARENT
                                                        }
                                                    })
                                                    .outline_offset(px(4.0))
                                                    .on_press(move || {
                                                        store.open_detail(
                                                            sk_detail.clone(),
                                                            vid_detail.clone(),
                                                        );
                                                        focus.set_zone(
                                                            store,
                                                            TvZone::DetailEpisodes,
                                                        );
                                                    })
                                                    .child(
                                                        text("详情选集")
                                                            .text_base()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                // Right 16:9 spotlight panel + live EPG strip
                                view()
                                    .w(px(360.0))
                                    .h(px(204.0))
                                    .p(px(Spacing::LG))
                                    .justify_between()
                                    .rounded(px(Radius::DOCK))
                                    .bg(surface_elevated)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        view()
                                            .flex_row()
                                            .justify_between()
                                            .items_center()
                                            .child(status_badge(StatusBadgeKind::Live))
                                            .child(
                                                text("焦点位置记忆")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        view().items_center().justify_center().child(
                                            text(initial)
                                                .text_size(px(48.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || theme().primary),
                                        ),
                                    )
                                    .child(
                                        view()
                                            .px_3()
                                            .py_2()
                                            .rounded(px(Radius::BADGE))
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                text(format!("正在直播：{live_epg}"))
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().foreground),
                                            ),
                                    ),
                            ),
                    )
                }),
            )
            .child(
                // Horizontal Category Rail
                dynamic(move || {
                    let cats = store.categories.get();
                    if cats.is_empty() {
                        return None;
                    }
                    let in_cats = focus.zone.get() == TvZone::Categories;
                    let f_idx = focus.cat_idx.get();
                    let active_cat = store.active_category_id.get();

                    Some(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(Spacing::MD))
                            .child(tv_cat_chip(
                                "tv-cat-0",
                                "全部推荐".to_string(),
                                active_cat.is_none(),
                                in_cats && f_idx == 0,
                                move || {
                                    focus.cat_idx.set(0);
                                    store.select_category(None);
                                },
                            ))
                            .children(cats.into_iter().enumerate().map(move |(i, cat)| {
                                let idx = i + 1;
                                let tid_val = cat.type_id.clone();
                                let selected = active_cat.as_deref() == Some(tid_val.as_str());
                                let tid = format!("tv-cat-{idx}");
                                tv_cat_chip(
                                    &tid,
                                    cat.type_name,
                                    selected,
                                    in_cats && f_idx == idx,
                                    move || {
                                        focus.cat_idx.set(idx);
                                        store.select_category(Some(tid_val.clone()));
                                    },
                                )
                            })),
                    )
                }),
            )
            .child(
                // 4-Column Flat Poster Grid
                dynamic(move || {
                    let items = store.poster_items.get();
                    if items.is_empty() {
                        return None;
                    }
                    let in_grid = focus.zone.get() == TvZone::Grid;
                    let f_idx = focus.grid_idx.get();

                    Some(
                        view()
                            .gap(px(Spacing::MD))
                            .child(
                                text("推荐片库")
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(Spacing::XL))
                                    .children(items.into_iter().enumerate().map(move |(idx, vod)| {
                                        let focused = in_grid && f_idx == idx;
                                        let tid = format!("tv-poster-{idx}");
                                        let sk = vod.site_key.clone();
                                        let vid = vod.vod_id.clone();
                                        let initial =
                                            vod.title.chars().next().unwrap_or('影').to_string();
                                        let card = view()
                                            .test_id(&tid)
                                            .w(px(270.0))
                                            .p(px(Spacing::LG))
                                            .gap(px(Spacing::MD))
                                            .cursor_pointer()
                                            .on_press(move || {
                                                focus.grid_idx.set(idx);
                                                store.open_detail(sk.clone(), vid.clone());
                                                focus.set_zone(store, TvZone::DetailEpisodes);
                                            })
                                            .child(
                                                view()
                                                    .h(px(148.0))
                                                    .rounded(px(Radius::CONTROL))
                                                    .bg(move || theme().muted)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        text(initial)
                                                            .text_size(px(40.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(move || theme().primary),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .gap(px(4.0))
                                                    .child(
                                                        text(vod.title)
                                                            .text_base()
                                                            .font_weight(FontWeight::BOLD)
                                                            .number_of_lines(1)
                                                            .text_color(move || theme().foreground),
                                                    )
                                                    .child(
                                                        text(vod.remarks)
                                                            .text_xs()
                                                            .number_of_lines(1)
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            );
                                        apply_flat_tv_surface(card, focused)
                                    })),
                            ),
                    )
                }),
            ),
    )
}

fn tv_cat_chip<F: Fn() + 'static>(
    tid: &str,
    label: String,
    selected: bool,
    focused: bool,
    on_press: F,
) -> impl IntoElement + use<F> {
    button()
        .test_id(tid)
        .px_5()
        .py_2()
        .rounded(px(Radius::PILL))
        .bg(move || {
            if selected {
                theme().primary
            } else if focused {
                surface_elevated()
            } else {
                theme().card
            }
        })
        .border_1()
        .border_color(move || {
            if focused || selected {
                theme().primary
            } else {
                theme().border
            }
        })
        .outline(px(2.0))
        .outline_color(move || {
            if focused {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .outline_offset(px(2.0))
        .on_press(on_press)
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if selected {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}
